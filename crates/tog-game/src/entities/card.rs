//! 卡牌与手牌的实体数据。
//!
//! # 这里是"模板"，不是"这一局手里的那张牌"
//!
//! [`Card`] 是 `factions.ron` 投影出来的招募入口：名字、阵营、阶位、战技。
//! 它是**配置的只读视图**，不随战局变化。一张牌真正进入手牌 / 商店时，
//! `ui/cards.rs` 会把它 spawn 成实体并挂上 `CardRoot` / `InHand` / `InShop`——
//! 模板回答"这张牌是什么"，实体回答"它现在在哪"。
//!
//! 两者分开的收益不是分层好看，而是**同一尊神可以同时有多张牌**：
//! 手牌里两张同名英雄牌是两次合成机会，而模板只有一份。
//!
//! # 为什么 `Hand` 也在这里
//!
//! 手牌是"定长槽位 + 四态牌"的实体集合。槽位是规则（能不能再拿一张），
//! 卡面是表现。把它和 `Shop` 分开，是为了让"手里有什么"与"货架上有什么"
//! 不再共享一份可变状态——两者的生命周期与判据都不同。

use bevy::prelude::*;
use tog_config::combat::ProtoKeyCfg;

/// 一张可招募的神祇卡。
///
/// 字段全是**卡面要显示的东西**，不是规则数据：等级、血量、倍率都不在这里，
/// 那些在 `tog-core` 与 `config/*.ron`。卡是"招募入口"，不是单位快照。
#[derive(Clone, Debug)]
pub struct Card {
    /// 神名。
    pub name: String,
    /// 行 id（`Metal` / `Wood` / `Water` / `Fire` / `Earth`）。
    ///
    /// 卡面显示的是单字名，但"打出到棋盘"要构造 `PantheonView`（需要 id 查配色），
    /// 单字名反查会撞名——8 个阵营的单字在改动后不一定唯一。
    pub pantheon_id: String,
    /// 阵营单字名（儒 / 释 / 道 …）。
    pub pantheon: String,
    /// 阵营全名（礼乐·儒门）——底部色带用。
    pub pantheon_full: String,
    /// 角色（核心 / 辅助 / 战术）。
    pub role: String,
    /// 属性原型（战士/法师/坦克/刺客/游侠/辅助）。
    ///
    /// 这是**卡面要写的第二个身份**，也是唯一一个会进战斗的身份：
    /// 角色（核心/辅助/战术）决定它在阵营里的位置，原型决定它怎么打。
    pub proto: ProtoKeyCfg,
    /// 原型的展示名，形如 `法师 · 法术`。
    ///
    /// 伤害类型目前在原型表里（`combat.ron` 的 `damage`），不在这里再存一份枚举：
    /// 卡面只需要一句话，存成渲染好的字符串比存两个字段少一次同步。
    pub proto_label: String,
    /// 本命词条名（礼序 / 轮转 / 丹成 …）。
    pub tag: String,
    /// 机制说明（一句话，来自配置的 `note`）。
    pub note: String,
    /// 所属共鸣名。没有配对时为空串。
    pub resonance: String,
    /// 立绘底色（跟随阵营）。
    pub color: Color,
    /// 战技（`tog_core::Art`）：这尊神"什么时候来一下"。
    ///
    /// 它进战斗、也上卡面。在它之前，同阶同原型的两尊神在战斗中逐位可互换：
    /// 卡面写着两个名字、两句不同的机制说明，打起来是一个人。
    /// 这里存**运行时类型**而不是配置枚举：卡是给玩家看的东西，
    /// 它上面的每一句文案都要能直接从同一个值生成（`Art::label`），
    /// 另存一份字符串就等于允许卡面与战斗各说一套。
    pub art: tog_core::Art,
    /// 商店阶位 1..=6（`docs/16 §4.2`）。
    ///
    /// 阶位是**门**，不是坡：它只决定"这个等级能不能刷到"，
    /// 不参与战力换算，也不改价格（一律 3 体力）。
    /// 卡面必须写出来——否则玩家升到 Lv5 看到 OODIN 与看到海姆达尔
    /// 的反应是一样的，而这两张牌的稀缺度差 20 倍。
    pub rank: u8,
    /// 价格（体力）。
    pub cost: u32,
    /// 是否中立（「江湖客」）。
    ///
    /// 这张卡打出棋盘后要变成 `PantheonView`，而中立的所有特殊结算
    /// （不吃相克、不计羁绊、借势吃最高档）都以这一位为开关。
    /// 在这里存一份而不是打出时再回查配置：卡池构造已经握有
    /// `pantheon.is_neutral`，回查只多一次可能查空的 id 匹配。
    pub is_neutral: bool,
    /// 是不是本行的「核心」。
    ///
    /// 与 `role` 那一行同时算出来，因为它们是同一个 `god.role` 的两种表达：
    /// `role` 给人看（"核心"两个字），`is_core` 给规则用（薪火加成、
    /// 将来的"核心阵亡全队崩溃"）。只存字符串的话，每个要判断它的地方
    /// 都得自己比中文字面量——那种代码第一次改文案就会静默失效。
    pub is_core: bool,
    /// 这尊英雄**在场**时，棋手每升一级额外返还多少经验（`docs/29 §7`）。
    ///
    /// 0 = 没有这条被动（108 尊里绝大多数）。在场判定按名字查
    /// [`Roster`](crate::board::Roster)——与 `CardPool::by_name` 同一条口径，
    /// 不为它另建一张"谁有被动"的表。
    ///
    /// 为什么是**在场**而不是**持有**：手牌是暂存区，玩家随时会卖掉它。
    /// 让一张躺在手里的牌持续给经验，等于"买了不用的牌也在打工"，
    /// 那条规则没法向玩家解释，也没法在界面上表示。
    pub xp_on_level_up: u32,
}

// 卡面文案（`subtitle`）不在这里。它曾经是 `impl Card` 的一个方法，
// 现在住在 `ui/card_text.rs`——理由是"副行怎么拼"属于界面，不属于实体。
// 见 `docs/33-ECS编程模式.md` 判据 1。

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

/// 一张装备牌。
///
/// # 它不复制装备数据，只指向库存里的下标
///
/// 卡面要写的名字、适配原型、适配神系，`GearPool` 里那一条全都有。
/// 存一份副本就等于允许"牌上写着破军、打出来给的是天书"——
/// 而这种错不会报错，它只会让玩家觉得"我记错了"。
#[derive(Clone, Debug)]
pub struct GearCard {
    /// `GearPool.entries` 的下标。
    pub idx: usize,
    /// 装备名（从配置抄一份，只为了不必每次都查库存）。
    pub name: String,
    /// 淬炼阶。起手一律 T1：给 T2 等于让开局白送一次淬炼。
    pub tier: u8,
    /// 适配原型：卡面要回答"给谁穿"。
    pub target_proto: ProtoKeyCfg,
    /// 适配神系（`factions.ron` 的 pantheon id）。
    pub pantheon: String,
}

// `GearCard::subtitle` 同样搬到了 `ui/card_text.rs`。

/// 一张效果牌。**只装已经有落点的那些**（见 `EffectKind`）。
#[derive(Clone, Debug)]
pub struct EffectCard {
    /// 配置 id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 一句话说明（卡面用）。
    pub desc: String,
    /// 真正会做的事。
    pub kind: tog_config::shop::EffectKind,
}

/// 手牌上的一张牌。四态。
///
/// # 为什么不是一个带 `kind` 字段的大结构体
///
/// `Card` 有 15 个字段（名字、阵营、原型、战技、阶位……），装备牌要的是
/// 另一组（指向库存哪一件、适配原型），锦囊**一个字段都不需要**。
/// 塞进同一个结构体就必须给每一组都写 `Option`，于是"英雄牌没有 idx"
/// 这种事只能靠 `expect` 或注释保证——而那正是本项目已经推翻过两次的形状
/// （`PilotEffect` 的 7 个空转变体）。
///
/// # 锦囊为什么是 unit 变体
///
/// 它不带任何字段，因为"开出什么"由**开的那一刻的玩家等级**决定
/// （1–2 阶 / 3–4 阶 / 5–6 阶对应三档效果牌）。若在发出时就定死档位，
/// 玩家攒到 Lv5 才开的锦囊会退化成一张 Lv1 的牌——
/// 而攒着不开本来就是"策略"，不该被惩罚。
#[derive(Clone, Debug)]
pub enum HandCard {
    /// 英雄牌：上阵或同名转化。
    Hero(Card),
    /// 装备牌：打出即到手，并尝试穿给点中的那尊神。
    Gear(GearCard),
    /// 锦囊牌：打出翻成一张随机效果牌（同格替换，不消耗手牌位）。
    Trick,
    /// 效果牌：打出立即结算。
    Effect(EffectCard),
}

impl HandCard {
    /// 名字。手牌指纹与提示文案共用。
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Hero(c) => &c.name,
            Self::Gear(g) => &g.name,
            Self::Trick => "锦囊",
            Self::Effect(e) => &e.name,
        }
    }

    /// 英雄牌就取出它，其余返回 `None`。
    pub(crate) fn as_hero(&self) -> Option<&Card> {
        match self {
            Self::Hero(c) => Some(c),
            _ => None,
        }
    }

    /// 这一类牌的名字（提示文案用）。
    pub(crate) fn kind_label(&self) -> &'static str {
        match self {
            Self::Hero(_) => "英雄",
            Self::Gear(_) => "装备",
            Self::Trick => "锦囊",
            Self::Effect(_) => "效果",
        }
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
