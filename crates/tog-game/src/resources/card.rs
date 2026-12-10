//! 卡牌域的运行期状态：卡池、手牌。
//!
//! # 模板在这里，实体不在这里
//!
//! [`CardPool`] 是配置投影出的**模板集合**，一局里只有一份。
//! 一张牌真正进入手牌 / 货架时，`ui::cards` 会 spawn 一个实体并挂上
//! `CardRoot` / `InHand` / `InShop` + 一个 Face 组件——**那才是“这一张牌”**。
//!
//! [`Hand`] 是**手牌栏的规则真源**：哪一格有哪张牌，写了就是写了。
//! 实体是它的投影，由 `ui::cards::sync_hand_entities` 单向对齐（内容变了换实体）。
//!
//! # 为什么规则状态不放在实体上
//!
//! 手牌是**定长槽位**（"还能不能再拿一张"必须有确定上限），而槽位号是规则，
//! 不是表现。把"第 3 格是谁"交给实体集合，就得靠"按 `SlotIndex` 排序后数第几个"
//! 来回答，而排序键本身又住在实体上——绕一圈回到同一个问题。
//!
//! 单向是关键：实体侧**不**回写这里。曾经的 `systems::card_view` 每帧从实体
//! 重算 `Hand.slots`，两个写者互相覆盖，谁赢取决于帧序；那段代码连同它的
//! 「只增不删」守卫一起删掉了（见 `docs/37`）。

use bevy::prelude::*;

use crate::components::card::{Card, HandCard};

/// 卡池：配置里全部 8 阵营 × 4 尊神。
///
/// 不预先分池、不按流派过滤——阵营锁定（`factions.ron` 的 `faction_lock`）落地时
/// 再加过滤器，现在多加一层只会让"为什么商店里只有这几张"变成需要解释的问题。
#[derive(Resource)]
pub struct CardPool(
    /// 迁移期对 `ui/cards.rs` 开放：那里仍有大量 `pool.0` 的直接索引。
    /// 新代码请用 [`CardPool::cards`] / [`CardPool::by_name`]。
    pub(crate) Vec<Card>,
);

impl CardPool {
    /// 整池的只读切片。
    ///
    /// `start_round` 要给 `reroll_offers` 一份池子，而它只读——开一个
    /// 只读出口，比把 `Vec` 字段改成 `pub(crate)` 更不容易被误改。
    pub(crate) fn cards(&self) -> &[Card] {
        &self.0
    }

    /// 按神名反查原始卡。
    ///
    /// 下阵要把单位还原成卡，而 `GodEntry` 只留了上阵必需字段（名字/阵营/等级/位置）。
    /// 卡面要显示的词条、共鸣、说明都在卡池里——不在这里查，就得把卡的全部字段
    /// 复制进 `GodEntry`，两处副本迟早不一致。
    pub(crate) fn by_name(&self, name: &str) -> Option<&Card> {
        self.0.iter().find(|c| c.name == name)
    }
}

#[cfg(test)]
impl CardPool {
    pub(crate) fn for_test(cards: Vec<Card>) -> Self {
        Self(cards)
    }
}

/// 手牌栏。固定 `hand_slots` 格，空格用 `None` 表示。
///
/// 存储仍是定长槽位：**槽位是规则，卡面是表现**。玩家看得见的只有手里那几张，
/// 但"还能不能再拿一张"必须有个确定的上限，否则 `buy()` 的判定就没有依据。
/// 空槽不上屏（见 `ui::cards::sync_hand_entities`），这是表现层的选择，不是规则层的。
///
/// # 手牌从左到右
///
/// 槽位顺序就是玩家看到的左右顺序（`ui::cards::sync_hand_layout` 按槽位排）。
/// 新牌一律追加到**现有最右一张的右边**，而不是去填左边刚打出去留下的洞——
/// 否则"打掉第一张、买一张"会让新牌闪到最左边，玩家以为货架顺序乱了。
/// 只有右边已经顶到上限时才回退填最早的空位（此时画面仍然是从左到右连续的一排）。
#[derive(Resource)]
pub struct Hand {
    /// 槽位。四态见 [`HandCard`]。
    ///
    /// # 这是**真源**，不是投影
    ///
    /// 规则写这里（`shop::buy`、`cards::resolve`、`gear_ui` 拆装备、`deck` 发牌），
    /// 实体跟着它走（`ui::cards::sync_hand_entities`）。方向**单向**：
    /// 没有任何系统从实体回写这一格。
    ///
    /// 这一条与旧实现相反——旧实现说"真源是实体，这里每帧重算"，
    /// 于是同一个事实有两个写者，外加一条「只增不删」的守卫来防它们打架。
    /// 判据很简单：**同一事实的写者只能有一个**；是不是实体不在于"看起来更像 ECS"，
    /// 而在于它是否可被纯函数读取与断言（见 `docs/37`）。
    pub slots: Vec<Option<HandCard>>,
}

impl Hand {
    /// 从左往右第一个空槽。**只回答"有没有地方"**，不决定新牌放哪儿。
    pub(crate) fn free_slot(&self) -> Option<usize> {
        self.slots.iter().position(Option::is_none)
    }

    /// 新牌该落的槽位：最右一张之后；右边没位置时再回到最早的空格。
    ///
    /// 与 [`Self::free_slot`] 分开，是因为"能不能放"与"放在哪儿"是两个问题：
    /// 前者关心空位总数，后者关心玩家看到的左右顺序。
    pub(crate) fn append_slot(&self) -> Option<usize> {
        match self.slots.iter().rposition(|s| s.is_some()) {
            // 空手牌从最左格开始，和过去一致。
            None => (!self.slots.is_empty()).then_some(0),
            Some(last) if last + 1 < self.slots.len() => Some(last + 1),
            Some(_) => self.free_slot(),
        }
    }

    /// 手里的全部牌，按槽位顺序。
    pub(crate) fn cards(&self) -> impl Iterator<Item = &HandCard> {
        self.slots.iter().filter_map(Option::as_ref)
    }

    /// 手里的**英雄牌**。
    ///
    /// 手牌指纹与"同名转化"都只关心英雄：装备牌同名不该被当成合成，
    /// 而锦囊连名字都一样（都叫"锦囊"）——把它们的名字放进指纹，
    /// 会让"打出一张锦囊"看起来像"手里的牌没变"。
    pub(crate) fn heroes(&self) -> impl Iterator<Item = &Card> {
        self.cards().filter_map(HandCard::as_hero)
    }

    /// 已占用的格数（含装备牌与锦囊）。
    pub(crate) fn len(&self) -> usize {
        self.cards().count()
    }

    /// 能不能再塞一张。给"发牌前先问一句"的地方用，避免先把牌造出来又丢掉。
    pub(crate) fn has_room(&self) -> bool {
        self.free_slot().is_some()
    }
}
