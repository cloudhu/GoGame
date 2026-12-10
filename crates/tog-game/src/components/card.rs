//! 卡牌实体与卡牌界面的组件。
//!
//! # 一张牌的组成（`docs/33` 判据 2：集合归 World）
//!
//! ```text
//! CardRoot(Entity)           一张牌（手牌 / 商店候选）
//! ├─ HeroFace(Card)          「是什么」：四选一，由挂哪个 Face 决定
//! │  或 GearFace(GearCard)
//! │  或 EffectFace(EffectCard)
//! │  或 TrickFace
//! ├─ InShop / InHand          「在哪」：二选一，由卡牌系统迁移
//! ├─ SlotIndex(usize)        「哪一格」：手牌栏 / 货架通用
//! ├─ CardBorder(Color)       表现：描边色（选中态原地改，不重建实体）
//! └─ CardUi::*               表现：卡面上的文字槽位
//! ```
//!
//! **牌的种类用组件组合表达，不用 enum 分叉。**
//! `HandCard` 那个四态枚举仍然存在，但它的角色是**投影的容器**：
//! 给不碰 World 的纯规则函数用（`deploy::play_card`、`Shop` 的保底判定），
//! 以及给"这一格有没有牌"的规则状态（`Hand.slots` / `Shop.offers`）当值类型。
//!
//! # 真相只有一个方向
//!
//! ```text
//! Hand.slots / Shop.offers  ──sync_*_entities──▶  实体（Face + SlotIndex）
//!        （规则真源，可被规则写）                    （投影，只被上面这条写）
//! ```
//!
//! 曾经这里是**双向**的：`systems::card_view` 每帧从实体重算 `Hand.slots`，
//! 于是"买下 → 先记账等界面补建"这条路径需要一条「只增不删」的守卫，
//! 而守卫本身又要靠"投影跑在最后"来保证不打架。反向投影删掉之后
//! （见 `docs/37`），那张守卫、那份 `compose`、以及"谁的帧序说了算"
//! 一起消失——**同一个事实只有一个写者**，这是 ECS 里最贵也最值的一条。
//!
//! 实体侧仍然是查询的唯一入口：`Query<&HeroFace, With<InHand>>` 筛选的是
//! archetype，不是 `match`。这一点与 diplopod 的 `Food` + `Query<&Position, With<Food>>`
//! 完全同形——**组件回答"这是什么"，资源回答"规则上它属于谁"**，
//! 两者靠一条单向同步连起来。
//!
//! 迁移路线见 `docs/33-ECS编程模式.md`。

use bevy::prelude::*;

use tog_config::combat::ProtoKeyCfg;

/// 一张卡牌实体的根。
///
/// 模板是 [`Card`]，实体是"这一局手里 / 货架上的那一张"。
/// 同一尊神可以同时存在多张实体（两次合成机会），而模板只有一份。
#[derive(Component)]
pub(crate) struct CardRoot;

// ── 「是什么」：四个 Face 组件，互斥 ──────────────────────────────────
//
// 为什么不是 `#[derive(Component)] struct CardFace(HandCard)`：
// 那样只是把 enum 换了个壳，查询仍然只能靠 `match`。拆成四个组件之后，
// "货架上还有几张英雄牌"是 `Query<&HeroFace, With<InShop>>`，
// "手里有没有锦囊"是 `Query<Entity, (With<TrickFace>, With<InHand>)>`——
// 筛选交给 Bevy 的 archetype，不用在系统里写 match。

/// 英雄牌：上阵或同名转化。
#[derive(Component)]
pub(crate) struct HeroFace(pub(crate) Card);

/// 装备牌：打出即到手，并尝试穿给点中的那尊神。
#[derive(Component)]
pub(crate) struct GearFace(pub(crate) GearCard);

/// 效果牌：打出立即结算。
#[derive(Component)]
pub(crate) struct EffectFace(pub(crate) EffectCard);

/// 锦囊牌：零尺寸。「开出什么」由开的那一刻的玩家等级决定，
/// 所以实体上不该存任何档位数据——存了就会有一个"发牌时定的档"和
/// "开牌时算的档"两份，二者迟早不一致。
#[derive(Component)]
pub(crate) struct TrickFace;

// ── 「拨它一下会怎样」：消费者声明的抽象 ──────────────────────────────

/// 一张牌被拨动（点击 / 拖拽松手）时该走哪条规则。
///
/// # 为什么要有这一层，而不是让每个消费者 `match` 四个 Face
///
/// 这是 diplopod `Obstacle` 那一角色的对应物（`docs/38 §2.3`）：
///
/// ```text
/// diplopod  enum Obstacle { Food, Poison, Superfood, Antidote, Wall }
///           check_collision: match obstacle { .. }   ← 不认识具体类型
/// 本项目     枚举 PlayKind  { Deploy, Equip, Open, Use }
///           手势层: match kind { .. }                ← 不认识具体 Face
/// ```
///
/// Face 回答"它是什么"（筛选、表现、卡面都靠它），`PlayKind` 回答
/// "拨它一下走哪条规则"（分派）。两者不是重复，是两种职责：
/// Bevy 没有"按组件集合 match"的语法，一个标签配一个分派枚举是它给出的答案。
///
/// # 谁写它
///
/// 只有 [`crate::cards::attach_face`] 的调用点（`cards::spawn_hand_card`）写，
/// 与 Face 同时插入。**加一种牌 = 在 `attach_face` 里加一条 arm**，
/// 而三条消费路径（点击 / 拖拽 / 自动局）一行都不用改。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PlayKind {
    /// 英雄牌：选中待放置，或双击 / 拖到格子出牌。
    Deploy,
    /// 装备牌：必须拖到英雄身上（没有落点就只给提示，不消耗）。
    Equip,
    /// 锦囊牌：拨一下就开，开出的效果牌留在原格。
    Open,
    /// 效果牌：拨一下就生效，牌随即离手。
    Use,
}

// ── 「在哪」 ────────────────────────────────────────────────────────

/// 位置状态：这张牌在商店货架上。
#[derive(Component)]
pub(crate) struct InShop;

/// 位置状态：这张牌在手牌栏里。
#[derive(Component)]
pub(crate) struct InHand;

/// 卡牌 UI 的文本格子。
///
/// 与 `hud.rs` 的 `HudSlot` 同构：一个枚举 + 一次查询，避开 N 个 `Without<…>` 链。
/// 卡面里的字**不在这里**——卡是动态重建的实体树，字随卡走，
/// 不需要每帧比字符串（见 `cards::spawn_card`）。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CardUi {
    /// 体力数字。
    Stamina,
    /// 体力说明（下回合 +N）。
    StaminaHint,
    /// 商店标题右侧的提示行。
    Toast,
    /// 「升级棋手」按钮文字（能量 → 经验）。
    XpButton,
    /// 按钮下方的等级/经验进度。
    XpHint,
}

/// 商店候选卡的背景，随"买得起 / 买不起"变色。
#[derive(Component, Clone, Copy)]
pub(crate) struct OfferBg(pub(crate) usize);

/// 「已购入」占位框。买走一格之后，那一格留一个空框，位置固定不塌缩。
///
/// # 为什么需要一个正面的标记，而不是 `Without<CardRoot>`
///
/// `OfferBg` 有一半是给底色用的（`tint_offer_bg`），于是**卡面与空框都挂它**。
/// 要只找出空框，`Without<CardRoot>` 也能做到——但它定义的是**补集**：
/// "凡是带 `OfferBg` 又不是卡的"。将来任何新实体（比如"锁定格""预售价签"）
/// 只要带了 `OfferBg`，就会被当成空框，而那个错误不会报错，只会删错东西。
///
/// 正面标记说的是**它是谁**："这个实体就是那个空框"。加一种新实体时，
/// 它不会被卷进来，除非有人显式给它挂上这个标记。
///
/// 判据与 diplopod 的 `OnGameScreen` 同源：**要按某件事筛实体，就给它一个
/// 说的是那件事的组件**，不要用一串 `Without` 去逼近它。
#[derive(Component)]
pub(crate) struct EmptyOfferSlot;

/// 商店根节点：只切 `Display`，不重建整棵子树。
///
/// `pub(crate)` 是因为 `sale.rs` 要判断"右键拖到商店面板松手"：
/// 判定读的是这块节点的屏幕矩形，不是重写一份坐标常量。
#[derive(Component)]
pub(crate) struct ShopRoot;

/// 商店候选行。买完/刷新后整行重建——卡面内容变了，改文本没有意义。
#[derive(Component)]
pub(crate) struct ShopRow;

/// 手牌行。有牌才建，牌变了就整行重建。
///
/// 为什么不保留 `hand_slots` 个空槽、只切换显隐：
/// 空槽会把手牌栏撑成一排"还没抽到的位子"，玩家的第一眼是"我缺了 7 张"，
/// 而不是"我手里有 1 张"。参考图里手牌是**按持有量生长**的，不是棋盘格。
#[derive(Component)]
pub(crate) struct HandRoot;

/// 「手牌为空」那行提示。常驻实体，按 `Hand` 是否为空切显隐。
///
/// 以前它是 `fill_hand` 在空手牌时 spawn 的一句 `Text`，非空时不建。
/// 改成常驻 + 切 `Display`，是为了让"手牌区有没有牌"只由**一个系统**回答，
/// 而不是"建不建这个实体"——后者在增量同步里会变成第二套判据。
#[derive(Component)]
pub(crate) struct HandEmptyHint;

/// 这张牌占第几格。手牌栏与货架共用一种槽位组件。
///
/// 带槽位索引：点击要回写"哪一格被选中"，而卡面是按实牌顺序铺的，
/// 中间可能有空槽，不能用铺排序号当槽位。
///
/// 手牌与货架用同一个类型而不是 `HandSlot` / `OfferSlot` 两个：
/// 牌从货架移动到手牌时，槽位语义要**重算**（货架第 3 格 → 手牌第 1 格），
/// 两个类型会让这一步变成"删一个组件再插另一个"，而同一个类型只是改数值——
/// `Changed<SlotIndex>` 一次就能同时覆盖"换栏"与"换格"。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SlotIndex(pub(crate) usize);

/// 卡牌的"未选中"描边色。
///
/// 选中态以前靠整行重建来换颜色，代价是**实体换了**——而 picking 的连击计数
/// 是按实体记的（`PointerState.clicking: EntityHashMap`）。重建之后第二次点击
/// 落到新实体上，`count` 从 1 重新开始，于是双击永远被当成两次单击：
/// 第一下选中、第二下取消，牌纹丝不动。症状就是"双击没反应"，且没有任何日志。
///
/// 所以描边必须原地改：把底色存进组件，选中/取消只是在两个色值之间来回写。
#[derive(Component)]
pub(crate) struct CardBorder(pub(crate) Color);

/// 商店按钮。也是右键拖拽出售的落点之一（见 `sale.rs`）。
#[derive(Component)]
pub(crate) struct ShopButton;

/// 「升级棋手」按钮。挂标记只为 observer 能挂在同一实体上。
#[derive(Component)]
pub(crate) struct PilotUpgradeButton;

/// 「棋手天赋」按钮。
#[derive(Component)]
pub(crate) struct PilotBookButton;

/// 天赋一览的根节点（全屏居中容器，常驻 + 切 `Display`）。
///
/// `pub(crate)`：`hud.rs` 的"三选一挂起时收起其他浮层"要按它关面板——
/// 而那块面板与三选一抢的是同一片屏幕中央。
#[derive(Component)]
pub(crate) struct PilotBookRoot;

/// 天赋一览的正文容器。每次打开重建，内容随 `Pilot` 变。
#[derive(Component)]
pub(crate) struct PilotBookBody;

/// 一张可招募的神祇卡。
///
/// 字段全是**卡面要显示的东西**，不是规则数据：等级、血量、倍率都不在这里，
/// 那些在 `tog-core` 与 `config/*.ron`。卡是"招募入口"，不是单位快照。
///
/// `PartialEq` 不是给规则用的，是"这一格的内容变没变"的判据：
/// 手牌同步（`ui::cards::sync_hand_entities`）与货架同步
/// （`ui::cards::sync_shop_entities`）都靠它决定要不要换实体。
/// 拿名字当判据会漏掉"同名不同阶"——那正好是货架最需要区分的一种变化。
#[derive(Clone, Debug, PartialEq)]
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

/// 一张装备牌。
///
/// # 它不复制装备数据，只指向库存里的下标
///
/// 卡面要写的名字、适配原型、适配神系，`GearPool` 里那一条全都有。
/// 存一份副本就等于允许"牌上写着破军、打出来给的是天书"——
/// 而这种错不会报错，它只会让玩家觉得"我记错了"。
#[derive(Clone, Debug, PartialEq)]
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
#[derive(Clone, Debug, PartialEq)]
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
#[derive(Clone, Debug, PartialEq)]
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

/// 从四个互斥的 Face 组件还原一张牌。四个都缺席 → `None`。
///
/// # 为什么它住在组件侧，而不是某个投影系统里
///
/// 这是**唯一**一处「组件组合 → 值对象」的反向映射，而它的四个分支必须与
/// [`HandCard`] 的四个变体逐条对应。放在某个系统里的话，下一个需要它的系统
/// 只能再抄一份 `match`——两处一旦漂移，症状是"某类牌在某个界面上变成空白"，
/// 而没有任何日志。放在变体旁边，加一个变体时编译器会指着这里要求补齐。
///
/// `trick` 用 `bool` 而不是 `Option<&TrickFace>`：那个组件没有载荷，
/// `Has<TrickFace>` 是查询侧唯一能拿到的形状。
pub(crate) fn compose_card(
    hero: Option<&HeroFace>,
    gear: Option<&GearFace>,
    effect: Option<&EffectFace>,
    trick: bool,
) -> Option<HandCard> {
    if let Some(h) = hero {
        return Some(HandCard::Hero(h.0.clone()));
    }
    if let Some(g) = gear {
        return Some(HandCard::Gear(g.0.clone()));
    }
    if let Some(e) = effect {
        return Some(HandCard::Effect(e.0.clone()));
    }
    if trick {
        return Some(HandCard::Trick);
    }
    None
}
