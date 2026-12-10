//! 事实出现 → 表现跟上。
//!
//! 四个观察者各盯一个组件（`HeroFace` / `GearFace` / `EffectFace` / `TrickFace`），
//! 在它被 `insert` 的那一帧把脸挂上去。**不做"每帧对账"**：
//! 卡面是投影，投影只在事实出现时需要一次动作。
//!
//! `FaceCtx` 是这四个观察者共用的取数包——它们的第一个参数（触发者）
//! 各不相同，其余依赖完全一致。

use super::*;

/// 建卡面所需的上下文，全部由 observer 从**实体与资源**里推导。
///
/// 这是 diplopod 的 `add_mesh` 在本项目的对应物：spawn 点只说
/// "这是哪张牌、在第几格"，至于画多宽、买不买得起、要不要高亮，
/// 由这里统一回答。以前这些答案是从 `spawn_card` 的七个实参传进去的，
/// 于是每一个 spawn 点都被迫知道卡面版式——`gear_ui` 拆装备时
/// 差点也要知道，上一轮只好退成"只写视图、下一帧补建"。
#[derive(Clone, Copy)]
pub(crate) struct FaceCtx {
    w: f32,
    offer: Option<usize>,
    affordable: bool,
    deployed: bool,
    selected: bool,
}

/// 从实体自身推导卡面参数。推导不出（没挂 `SlotIndex`）就放弃——
/// 卡面是表现，表现层不该因为数据不全而 panic。
pub(crate) fn face_ctx(
    entity: Entity,
    slots: &Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<&Stamina>,
    roster: Option<&Roster>,
    deploy: Option<&Deploy>,
    card: Option<&Card>,
) -> Option<FaceCtx> {
    let (slot, in_shop) = slots.get(entity).ok()?;
    Some(FaceCtx {
        w: if in_shop { SHOP_CARD_W } else { HAND_CARD_W },
        offer: if in_shop { Some(slot.0) } else { None },
        affordable: match (card, stamina) {
            (Some(c), Some(s)) => c.cost <= s.current,
            _ => true,
        },
        deployed: match (card, roster) {
            (Some(c), Some(r)) => in_shop && offer_is_deployed(c, r),
            _ => false,
        },
        selected: matches!(deploy, Some(d) if d.selected == Some(slot.0)),
    })
}

// ── 四个 observer：事实出现 → 表现跟上 ──────────────────────────────
//
// 这四个函数就是 diplopod 的 `food::add_mesh`。注册在 `CardPlugin` 上，
// 于是"往世界里放一张英雄牌"这件事，从**一条 spawn 语句**就完成了，
// 不需要调用方再记得"顺便把卡面建出来"。
//
// 分开写而不是合成一个泛型，是因为 `On<Add<T>>` 的 T 各不相同——
// 泛型 observer 在 Bevy 里要额外包一层，可读性反而更差。

pub(crate) fn on_hero_face_added(
    face: On<Add<HeroFace>>,
    faces: Query<&HeroFace>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) {
    let Ok(hero) = faces.get(face.entity) else {
        return;
    };
    let Some(ctx) = face_ctx(
        face.entity,
        &slots,
        stamina.as_deref(),
        roster.as_deref(),
        deploy.as_deref(),
        Some(&hero.0),
    ) else {
        return;
    };
    build_hero_face(
        &mut commands,
        face.entity,
        &hero.0,
        ctx.w,
        ctx.affordable,
        0.0,
        ctx.offer,
        ctx.deployed,
        ctx.selected,
    );
}

pub(crate) fn on_gear_face_added(
    face: On<Add<GearFace>>,
    faces: Query<&GearFace>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) {
    let Ok(g) = faces.get(face.entity) else {
        return;
    };
    let Some(ctx) = face_ctx(
        face.entity,
        &slots,
        stamina.as_deref(),
        roster.as_deref(),
        deploy.as_deref(),
        None,
    ) else {
        return;
    };
    build_gear_face(&mut commands, face.entity, &g.0, ctx.w, 0.0, ctx.selected);
}

pub(crate) fn on_effect_face_added(
    face: On<Add<EffectFace>>,
    faces: Query<&EffectFace>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) {
    let Ok(e) = faces.get(face.entity) else {
        return;
    };
    let Some(ctx) = face_ctx(
        face.entity,
        &slots,
        stamina.as_deref(),
        roster.as_deref(),
        deploy.as_deref(),
        None,
    ) else {
        return;
    };
    build_effect_face(&mut commands, face.entity, &e.0, ctx.w, 0.0, ctx.selected);
}

pub(crate) fn on_trick_face_added(
    face: On<Add<TrickFace>>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) {
    let Some(ctx) = face_ctx(
        face.entity,
        &slots,
        stamina.as_deref(),
        roster.as_deref(),
        deploy.as_deref(),
        None,
    ) else {
        return;
    };
    build_trick_face(&mut commands, face.entity, ctx.w, 0.0, ctx.selected);
}
