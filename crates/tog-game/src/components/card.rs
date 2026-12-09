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
//! `entities::card::HandCard` 那个四态枚举仍然存在，但它的角色变了：
//! 它是**投影结果的容器**，给不碰 World 的纯规则函数用（`deploy::play_card`）。
//! 真源是这一组 Face 组件——同一张牌，从货架到手牌，是**同一个实体换位置组件**，
//! 不是"从 A 数组删、往 B 数组插"。
//!
//! 迁移路线见 `docs/33-ECS编程模式.md`。

use bevy::prelude::*;

use crate::entities::card::{Card, EffectCard, GearCard};

/// 一张卡牌实体的根。
///
/// 模板是 `entities::card::Card`，实体是"这一局手里 / 货架上的那一张"。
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

/// 上一次铺货架时用的内容指纹。
///
/// # 只剩货架了
///
/// 手牌曾经也有一份 `hand` 指纹，靠"序列化后比字符串"决定要不要整排重建。
/// 那条路已经删掉：手牌的增删由 `ui::cards::sync_hand_entities` 比对
/// 实体集合完成，布局由 `sync_hand_layout` 按数量重算——都不需要指纹
/// （`docs/33` 判据 5）。
///
/// 货架还留着这一份，是迁移中的中间态：`fill_shop` 仍是整排重建。
/// 等它也改成"多退少补"之后，这个资源整个删掉。
#[derive(Resource, Default)]
pub(crate) struct UiSig {
    pub(crate) shop: Option<String>,
}
