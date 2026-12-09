//! 卡牌域的运行期状态：卡池、手牌。
//!
//! # 模板在这里，实体不在这里
//!
//! [`CardPool`] 是配置投影出的**模板集合**，一局里只有一份。
//! 一张牌真正进入手牌 / 货架时，`ui::cards` 会 spawn 一个实体并挂上
//! `CardRoot` / `InHand` / `InShop` + 一个 Face 组件——**那才是“这一张牌”**。
//!
//! [`Hand`] 是 `InHand` 实体的投影，每帧由 `systems::card_view` 重算，
//! 供不碰 World 的纯规则函数读取（见 `docs/33` 判据 2）。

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
/// 空槽不上屏（见 [`spawn_hand_row`]），这是表现层的选择，不是规则层的。
///
/// # 手牌从左到右
///
/// 槽位顺序就是玩家看到的左右顺序（[`fill_hand`] 从小到大铺）。
/// 新牌一律追加到**现有最右一张的右边**，而不是去填左边刚打出去留下的洞——
/// 否则"打掉第一张、买一张"会让新牌闪到最左边，玩家以为货架顺序乱了。
/// 只有右边已经顶到上限时才回退填最早的空位（此时画面仍然是从左到右连续的一排）。
#[derive(Resource)]
pub struct Hand {
    /// 槽位。四态见 [`HandCard`]。
    ///
    /// # 这是**投影**，不是真源
    ///
    /// 真源是 World 里挂着 `InHand` + `SlotIndex` + `HeroFace` 的实体
    /// （见 `components::card`）。这个字段每帧由
    /// `systems::card_view::project_hand_view` 从实体重算，供**不碰 World 的
    /// 纯规则函数**（`deploy::play_card`、`Shop` 的保底判定）读取。
    ///
    /// 方向是单向的：**实体 → 视图**。任何地方直接写它，下一秒就会被覆盖——
    /// 这正是"真源只有一个"的代价，也是它的保证。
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
