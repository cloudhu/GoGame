//! 卡牌实体 → 只读视图的投影。
//!
//! # 这个文件存在的唯一理由
//!
//! 真源搬到 World 之后，还有一批**不碰 World 的纯函数**要读手牌与货架：
//! `deploy::play_card`（能不能打）、`Shop` 的保底判定、`pilot` 的同名统计。
//! 它们不该为了读一眼"第 3 格有没有牌"去开 `Query`——那会把纯函数变成系统，
//! 而纯函数正是这些规则**唯一好测**的地方。
//!
//! 于是保留一份投影：每帧从实体重算 `Hand.slots` / `Shop.offers`。
//!
//! ```text
//! 实体（真源）  ──project──▶  Hand.slots / Shop.offers（只读视图）
//!      ▲                              │
//!      └────────── 纯函数只读 ─────────┘
//! ```
//!
//! **方向是单向的。** 谁写视图，谁的数据下一秒就被覆盖——这不是缺陷，是
//! "真源只有一个"的全部含义。生产代码写手牌只有一条路：`deploy::apply_hand_ops`。
//!
//! # 为什么投影不删除视图里的牌
//!
//! 见 [`project_hand_view`] 里的"只增不删"守卫。

use bevy::prelude::*;

use crate::cards::{Hand, HandCard, Shop};
use crate::components::card::{
    EffectFace, GearFace, HeroFace, InHand, InShop, SlotIndex, TrickFace,
};

/// 从四个 Face 组件还原一张牌。
///
/// 四个都缺席 → `None`。这不是"出错"，是正常情况：货架上的空格子
/// （已购入的占位）只有 `SlotIndex`，没有 Face。
fn compose(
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

/// 手牌实体 → `Hand.slots`。
///
/// # 只增不删的守卫
///
/// 有一条路径会**先写视图、后建实体**：`buy` 成交那一刻，牌进手牌栏是
/// 先记账（视图）再等界面重建（实体）。如果投影看到"这个槽位没有实体"
/// 就把它清成 `None`，那张刚买到的牌会在下一帧消失——而玩家看到的是
/// "钱扣了，牌没了"。
///
/// 所以投影只覆盖"实体确实存在"的槽位，缺席的槽位保留视图原值。
/// 等 `fill_hand` 把实体补上，下一帧两者自然一致。
///
/// 这个守卫是**迁移期的补丁**，不是设计。等 `buy` 改成直接操作实体
/// （见 `docs/33` §4 第 2 步）之后，它可以删掉，投影变成严格覆盖。
///
/// # 为什么先问一遍"有没有不同"
///
/// `ResMut<Hand>` 一旦解引用就置脏。无条件写一遍的话：**每帧**克隆整排牌
/// （`Card` 里有六个 `String`），并且 `Hand` 的变更标记永远为真——将来任何
/// `resource_changed::<Hand>` / `Changed<Hand>` 都会失效，而那种失效是静默的。
///
/// 先扫一遍"有没有一格不同"，没有就**一次都不碰** `ResMut`。牌最多 8 张，
/// 这一遍是八次比较，比一次克隆便宜得多。
#[allow(clippy::type_complexity)]
// 五个元组不是"懒得抽类型"，而是查询本身：槽位 + 四个互斥的 Face。
// 抽成一个 `CardFaceQuery` 别名只是把同样的五元组挪到别处，反而让
// "这里在按组件组合筛选"这件事变得不明显。
fn project_hand_view(
    cards: Query<
        (
            &SlotIndex,
            Option<&HeroFace>,
            Option<&GearFace>,
            Option<&EffectFace>,
            Has<TrickFace>,
        ),
        With<InHand>,
    >,
    mut hand: ResMut<Hand>,
) {
    // 越界的槽位两遍都不管：`Hand` 是定长槽位，而实体上的 `SlotIndex`
    // 是表现层自己写的，出现越界时"看不见"比"写崩"好。
    let stale = cards.iter().any(|(slot, hero, gear, effect, trick)| {
        let want = compose(hero, gear, effect, trick);
        hand.slots.get(slot.0).is_some_and(|cur| *cur != want)
    });
    if !stale {
        return;
    }

    for (slot, hero, gear, effect, trick) in &cards {
        let Some(cell) = hand.slots.get_mut(slot.0) else {
            continue;
        };
        *cell = compose(hero, gear, effect, trick);
    }
}

/// 货架实体 → `Shop.offers`。
///
/// 与手牌同一条守卫：只覆盖实体存在的槽位。货架的空格子（`None`）
/// 由 `sync_shop_entities` 的占位实体表达，投影不需要也不应该替它决定。
///
/// 同样先问一遍"有没有不同"：理由与手牌那份逐字相同，见上。
fn project_shop_view(offers: Query<(&SlotIndex, &HeroFace), With<InShop>>, mut shop: ResMut<Shop>) {
    let stale = offers.iter().any(|(slot, hero)| {
        shop.offers
            .get(slot.0)
            .is_some_and(|cur| cur.as_ref() != Some(&hero.0))
    });
    if !stale {
        return;
    }

    for (slot, hero) in &offers {
        let Some(cell) = shop.offers.get_mut(slot.0) else {
            continue;
        };
        *cell = Some(hero.0.clone());
    }
}

/// 卡牌视图的投影插件。
pub(crate) struct CardViewPlugin;

impl Plugin for CardViewPlugin {
    fn build(&self, app: &mut App) {
        // `PostUpdate`：所有规则与界面都已经跑完，此时实体状态是本帧的终值。
        // 投影写的是"下一帧读到的视图"，所以它必须排在最后——
        // 放在 `Update` 里会让"本帧后半段的系统读到半新半旧的视图"。
        app.add_systems(PostUpdate, (project_hand_view, project_shop_view));
    }
}
