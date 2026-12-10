//! hand —— 由 ui/cards.rs 拆分而来。

use super::*;
use crate::components::card::compose_card;

/// 从手牌删掉某一格的实体。
///
/// **视图要一起清**：`sync_hand_entities` 单向对齐（视图 → 实体），
/// 只 despawn 实体而留着视图的话，下一帧同步会认为"这一格还有牌"，
/// 于是把牌又建回来——玩家看到的是"牌打出去了又弹回来"。
pub(crate) fn drop_hand_entity(
    commands: &mut Commands,
    cards: &Query<(Entity, &SlotIndex), With<InHand>>,
    slot: usize,
) {
    if let Some((entity, _)) = cards.iter().find(|(_, s)| s.0 == slot) {
        commands.entity(entity).despawn();
    }
}

/// 建一张手牌实体：**只声明"这是哪张牌、在第几格"**。
///
/// 卡面由 `on_*_face_added` 那组 observer 建——spawn 点不知道版式，
/// 与 diplopod 的 `commands.spawn((Food, position))` 同形。
///
/// # 为什么按槽位插，而不是 `ChildOf`
///
/// 手牌是 `FlexDirection::Row`，子实体顺序就是左右顺序。补第 1 格
/// 完全可能发生（右手边顶到头之后 `append_slot` 会回头填空），
/// 追加到末尾的话牌会跑到最右边，而 `sync_hand_layout` 的负边距
/// 仍按槽位算——于是间距与位置各说一套，牌叠错。
fn spawn_hand_card(
    commands: &mut Commands,
    root: Entity,
    placed: &mut Vec<(usize, Entity)>,
    slot: usize,
    card: &HandCard,
) -> Entity {
    // 插在"槽位比它小的那些牌"之后。`placed` 不必有序：数的是个数。
    let index = placed.iter().filter(|(s, _)| *s < slot).count();
    let entity = commands
        .spawn((CardRoot, SlotIndex(slot), InHand, UiTransform::IDENTITY))
        .id();
    commands.entity(root).insert_children(index, &[entity]);
    commands
        .entity(entity)
        // 三条手势挂在同一张卡上。分开挂是因为它们回答三个不同的问题：
        // 点了几下（click）、有没有按住拖走（drag）、拖到哪儿松手（drag end）。
        .observe(click_hand_card)
        .observe(start_drag)
        .observe(update_drag)
        .observe(end_drag);
    attach_face(&mut commands.entity(entity), card);
    crate::inspect::attach(
        &mut commands.entity(entity),
        crate::inspect::Target::Hand(slot),
    );
    placed.push((slot, entity));
    entity
}

/// 手牌实体与 `Hand.slots` 对齐：**只增不减地比对内容**。
///
/// # 单向
///
/// ```text
/// Hand.slots  ──这里──▶  实体
/// （规则真源）            （投影）
/// ```
///
/// 这是 `docs/33` 判据 5 的落地：变化由数据本身表达，不靠序列化后比字符串。
/// 反方向的投影（`systems::card_view` 从实体重算 `Hand.slots`）已经删除——
/// 两个写者互相覆盖时，谁赢取决于帧序，而帧序没有任何一处声明。
///
/// # 为什么不再整排重建
///
/// 旧版 `fill_hand` 每次内容变化都 despawn 整排再铺一遍。三个代价，
/// 前两个已经各修过一次 bug（见 `CardBorder` 的注释）：
///
/// 1. 实体换了 → picking 的连击计数按实体记 → 双击退化成两次单击；
/// 2. 实体换了 → 拖拽中的实体消失 → `PointerDragEnd` 不触发，拖拽丢失；
/// 3. 每次买牌都重新分配一整排节点。
///
/// 现在只有"这一格的内容变了"才动实体，而且**只动那一格**。
///
/// # 内容也要比，不能只比"有没有"
///
/// 只比存在性的话，有一条路径会留下**旧牌面**：重开一局时
/// `reset_run_start` 把 `Hand.slots` 换成新的起手牌，但上一局的实体还在，
/// 槽位又恰好有牌——于是"有牌、内容不同"被当成"对上了"，
/// 屏幕上留着一整排上一局的牌。旧实现靠反方向投影把视图改回去，
/// 症状是"重开之后手牌没变"；现在靠这一行比较换掉实体，症状消失。
#[allow(clippy::type_complexity)]
pub(crate) fn sync_hand_entities(
    mut commands: Commands,
    hand: Res<Hand>,
    root: Query<Entity, With<HandRoot>>,
    existing: Query<
        (
            Entity,
            &SlotIndex,
            Option<&HeroFace>,
            Option<&GearFace>,
            Option<&EffectFace>,
            Has<TrickFace>,
        ),
        With<InHand>,
    >,
    mut hints: Query<&mut Node, With<HandEmptyHint>>,
) {
    let Some(root) = root.iter().next() else {
        return;
    };

    // 槽位 → (实体, 实体上那组 Face 还原出来的牌)。
    //
    // 还原出来的牌是 `Option`：货架的"已购入"占位只有 `SlotIndex`、没有 Face，
    // 手牌这边理论上不该出现，但把它当成"内容对不上"处理比 panic 好。
    let mut occupied: Vec<Option<(Entity, Option<HandCard>)>> = vec![None; hand.slots.len()];
    for (entity, slot, hero, gear, effect, trick) in &existing {
        if let Some(cell) = occupied.get_mut(slot.0) {
            *cell = Some((entity, compose_card(hero, gear, effect, trick)));
        }
    }
    let mut placed: Vec<(usize, Entity)> = occupied
        .iter()
        .enumerate()
        .filter_map(|(slot, cell)| cell.as_ref().map(|(e, _)| (slot, *e)))
        .collect();

    for (slot, want) in hand.slots.iter().enumerate() {
        match (want, occupied.get(slot).and_then(Option::as_ref)) {
            // 内容一致：一格都不动。这是这条系统存在的全部意义。
            (Some(want), Some((_, Some(have)))) if have == want => {}
            // 内容变了：换掉这一格的实体。实体换了会让 picking 的连击
            // 与拖拽状态丢掉——但那是对的，"这是一张不同的牌"。
            (Some(want), Some((old, _))) => {
                commands.entity(*old).despawn();
                placed.retain(|(_, e)| e != old);
                spawn_hand_card(&mut commands, root, &mut placed, slot, want);
            }
            // 视图有、实体没有：补一张。
            (Some(want), None) => {
                spawn_hand_card(&mut commands, root, &mut placed, slot, want);
            }
            // 实体有、视图没有：牌被打出 / 卖掉 / 替换。只删这一张。
            (None, Some((old, _))) => {
                commands.entity(*old).despawn();
            }
            (None, None) => {}
        }
    }

    // 空提示是一个常驻实体，只切显隐。不建/不删它，是为了让
    // "手牌区有没有牌"只由这一处回答。
    let want = if hand.slots.iter().any(Option::is_some) {
        Display::None
    } else {
        Display::Flex
    };
    for mut node in &mut hints {
        if node.display != want {
            node.display = want;
        }
    }
}

/// 手牌横向布局：按槽位顺序算折叠间距。
///
/// 与 [`sync_hand_entities`] 分开，因为触发条件不同：增删看**集合**，
/// 布局看**数量**。一张牌从第 1 格挪到第 3 格，集合没变，布局要重算。
///
/// 折叠的落地方式是**负外边距**，不是把卡缩小：卡宽一致，字就不会
/// 一张大一张小；叠起来只压住右缘，名字仍然露着。
pub(crate) fn sync_hand_layout(mut cards: Query<(Entity, &SlotIndex, &mut Node), With<InHand>>) {
    let mut list: Vec<(usize, Entity)> = cards.iter().map(|(e, s, _)| (s.0, e)).collect();
    if list.is_empty() {
        return;
    }
    list.sort_by_key(|(slot, _)| *slot);
    let step = hand_step(list.len(), HAND_CARD_W);
    for (rank, (_, entity)) in list.iter().enumerate() {
        let margin = if rank == 0 { 0.0 } else { step - HAND_CARD_W };
        if let Ok((_, _, mut node)) = cards.get_mut(*entity) {
            node.margin.left = Val::Px(margin);
        }
    }
}
