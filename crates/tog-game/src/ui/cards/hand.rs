//! hand —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 从手牌删掉某一格的实体。
///
/// 视图要**同时**清掉（或换成新牌）：投影的守卫是"只覆盖实体存在的槽位"，
/// 所以视图与实体必须在同一个系统里一起改，否则会出现
/// "实体没了、视图还在"（下一帧被投影保留，牌幽灵般留在手牌里）。
pub(crate) fn drop_hand_entity(
    commands: &mut Commands,
    cards: &Query<(Entity, &SlotIndex), With<InHand>>,
    slot: usize,
) {
    if let Some((entity, _)) = cards.iter().find(|(_, s)| s.0 == slot) {
        commands.entity(entity).despawn();
    }
}

/// 手牌实体与 `Hand.slots` 对齐：**多退少补，不动已经对的那几张**。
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
/// 现在只有"视图里多了一张 / 少了一张"才动实体，而且**只动那一张**。
/// 这是 `docs/33` 判据 5 的落地：变化由数据本身表达，不靠序列化后比字符串。
pub(crate) fn sync_hand_entities(
    mut commands: Commands,
    hand: Res<Hand>,
    root: Query<Entity, With<HandRoot>>,
    existing: Query<(Entity, &SlotIndex), With<InHand>>,
    mut hints: Query<&mut Node, With<HandEmptyHint>>,
) {
    let Some(root) = root.iter().next() else {
        return;
    };
    let mut occupied: Vec<Option<Entity>> = vec![None; hand.slots.len()];
    // 已就位的（槽位, 实体），含**本帧刚 spawn 的**。
    //
    // `existing` 看不到本帧的 `Commands`——只按它算插入下标的话，
    // "同一帧补两张牌"会把两张都插到同一个位置，顺序反过来。
    let mut placed: Vec<(usize, Entity)> = Vec::with_capacity(existing.iter().len());
    for (entity, slot) in &existing {
        if let Some(cell) = occupied.get_mut(slot.0) {
            *cell = Some(entity);
        }
        placed.push((slot.0, entity));
    }

    let mut has_card = false;
    for (slot, want) in hand.slots.iter().enumerate() {
        match (want, occupied.get(slot).copied().flatten()) {
            // 视图有、实体没有：补一张。初始 margin 交给 `sync_hand_layout`，
            // 这里给 0 而不是算好的值——布局是"这一排有几张"的函数，
            // 而"这一排有几张"要等这一帧的补建都做完才知道。
            (Some(card), None) => {
                has_card = true;
                // 只声明"这是哪张牌、在第几格"。卡面由 `on_*_face_added`
                // 这组 observer 建——spawn 点不再知道版式（diplopod 的
                // `commands.spawn((Food, position))` 同形）。
                //
                // **不挂 `ChildOf`**：那会把它追加到末尾。手牌是 Row，
                // 子实体顺序就是左右顺序，而"补第 1 格"在买回一张牌时
                // 完全可能发生（右手边顶到头之后 `append_slot` 会回头填空）。
                // 追加的话牌会跑到最右边，而 `sync_hand_layout` 的负边距
                // 仍按槽位算——于是间距与位置各说一套，牌叠错。
                let entity = commands
                    .spawn((CardRoot, SlotIndex(slot), InHand, UiTransform::IDENTITY))
                    .id();
                // 插在"槽位比它小的那些牌"之后。空提示没有 `SlotIndex`，
                // 不参与计数——它会因此被挤到牌后面，而它在有牌时是
                // `Display::None`，位置不影响任何东西。
                let index = placed.iter().filter(|(s, _)| *s < slot).count();
                commands.entity(root).insert_children(index, &[entity]);
                placed.push((slot, entity));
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
            }
            // 实体有、视图没有：牌被打出 / 卖掉 / 替换。只删这一张。
            (None, Some(entity)) => {
                commands.entity(entity).despawn();
            }
            (Some(_), Some(_)) => has_card = true,
            (None, None) => {}
        }
    }

    // 空提示是一个常驻实体，只切显隐。不建/不删它，是为了让
    // "手牌区有没有牌"只由这一处回答。
    let want = if has_card {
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
