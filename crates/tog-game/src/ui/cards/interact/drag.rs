//! drag —— 指针拖拽：按下、移动、松手三段。

use crate::cards::*;

/// 按住一张牌开始拖。
///
/// `cards` 只带 `With<InHand>`：这一条 observer 唯一要回答的问题是
/// "这个实体是不是手牌里的一张"，而那是 archetype 的问题，不是
/// `Hand.slots` 的问题（同 [`click_hand_card`] 的理由）。
///
/// # 为什么把 `PlayKind` 记进拖拽状态
///
/// 拖拽的生命周期比实体身份长：`start_drag` 记下槽位，中间可能过好几帧，
/// 期间实体完全可能被 `sync_hand_entities` 换掉（内容变了就换实体）。
/// 那时候 `event.entity` 已经指向一个死实体，查不到组件——
/// 而"这一手拖的是哪一类牌"必须还有答案。
///
/// 记下来的那一刻是**唯一还拿得到实体的时刻**，所以类型在这里落到状态里，
/// 松手时按状态分派，不需要回头问 `Hand` 这个模型。
pub(crate) fn start_drag(
    event: On<PointerDragStart>,
    cards: Query<(&SlotIndex, &PlayKind), With<InHand>>,
    state: Res<State<AppState>>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    mut transforms: Query<&mut UiTransform>,
) {
    if *state.get() != AppState::Ready || event.button != PointerButton::Primary {
        return;
    }
    let Ok((card, kind)) = cards.get(event.entity) else {
        return;
    };
    // 上一把若在拖拽中途被打断（切状态、窗口失焦），偏移会留在卡上。
    // 开局清一次，牌就不会"自己飘着"。
    if let Ok(mut transform) = transforms.get_mut(event.entity) {
        transform.translation = Val2::ZERO;
    }
    deploy.begin_drag(card.0, *kind);
    toast.show("拖到己方格子松手（同名英雄则直接升级）");
}

/// 拖拽中：只负责判断"这次到底算不算拖"。
///
/// 阈值判定放在这里而不是 `PointerDragStart` 里：那个事件在第一次移动就发，
/// 此时 `distance` 还是 0。用 `PointerDrag` 的累计位移，
/// 玩家手抖 2px 不会被当成拖拽——否则"想点一下"和"想拖一下"会混成同一件事。
pub(crate) fn update_drag(
    event: On<PointerDrag>,
    state: Res<State<AppState>>,
    mut deploy: ResMut<Deploy>,
    mut transforms: Query<&mut UiTransform>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    // 不管有没有超过阈值都跟手：玩家按住那一刻就该看到"这张牌被我拿起来了"。
    // 阈值只决定**松手时算拖拽还是算点击**，不决定视觉要不要动。
    if let Ok(mut transform) = transforms.get_mut(event.entity) {
        let (x, y) = match (transform.translation.x, transform.translation.y) {
            (Val::Px(x), Val::Px(y)) => (x, y),
            _ => (0.0, 0.0),
        };
        transform.translation = Val2::px(x + event.delta.x, y + event.delta.y);
    }
    if !deploy.drag_moved() && event.distance.length() >= DRAG_SLOP {
        deploy.mark_drag_moved();
        trace(format!(
            "drag：位移 {:.1}px 超过阈值",
            event.distance.length()
        ));
    }
}

/// 拖拽收尾要动的东西。
///
/// 这四样只有拖拽这条路径会用，且必须**一起**用：拿了状态就得给结果
/// （发请求或给出拒绝理由），四样里单拿一样都会漏掉一条反馈路径。
#[derive(SystemParam)]
pub(crate) struct DragEnd<'w, 's> {
    /// 拖拽状态（取出起点槽位与牌的种类）。
    deploy: ResMut<'w, Deploy>,
    /// 拒绝时的提示。
    toast: ResMut<'w, Toast>,
    /// 松手后把牌弹回原位。
    transforms: Query<'w, 's, &'static mut UiTransform>,
    /// 这一下要发出去的请求。
    intents: Intents<'w>,
    /// 阵容：装备牌必须落在**有英雄的格子**上。
    roster: Res<'w, Roster>,
}

/// 拖拽松手：把**松手处的屏幕坐标**换成格子，交给对应规则。
///
/// 落点用 `event.pointer.position` 而不是当前鼠标位置：两者在松手这一帧通常相同，
/// 但事件里带的是**这次拖拽结束时的**位置，语义更准，也不受帧序影响。
///
/// # 三个分支读的是同一份 `PlayKind`
///
/// ```text
/// Equip   → 找格子 → 找那位英雄 → EquipRequest（没落点就只提示）
/// Open    → 拖到哪儿都一样，松手就算"开了它"
/// Use     → 同上
/// Deploy  → 找格子 → PlayRequest { Cell }
/// ```
///
/// 装备必须先算落点，不能沿用"松手就结算"那条：装备的语义是"给这尊神穿"，
/// 没有对象就没有意义。而锦囊/效果牌**不能**先算落点——那会得到
/// "没有落在己方格子"这种**错误的劝退**：玩家拖的是锦囊牌，
/// 提示却说他的位置不对。
pub(crate) fn end_drag(
    event: On<PointerDragEnd>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut end: DragEnd,
) {
    // 松手就把牌放回原位——不论这一下算拖拽还是算点击。
    if let Ok(mut transform) = end.transforms.get_mut(event.entity) {
        transform.translation = Val2::ZERO;
    }
    // 先取"是否真的拖了"，再清状态：`end_drag` 一旦拿走状态，就无从判断了。
    let Some((slot, kind)) = end.deploy.end_drag() else {
        trace("drag end：没超过阈值，按点击处理");
        return;
    };
    if *state.get() != AppState::Ready {
        trace(format!("drag end：不在整备阶段（{:?}），丢弃", state.get()));
        return;
    }

    if kind == PlayKind::Equip {
        let Some((camera, cam_transform)) = cameras.iter().next() else {
            trace("drag end：找不到相机");
            return;
        };
        let Some((row, col)) =
            cell_at_screen(event.pointer.position, camera, cam_transform, &shape)
        else {
            trace("drag end：装备牌松手在棋盘外");
            end.toast.warn("装备要拖到英雄身上");
            return;
        };
        let Some(god) = end.roster.occupant(row, col) else {
            trace(format!("drag end：装备牌落在空格 ({row},{col})"));
            end.toast.warn("这一格没有英雄，装备要拖到英雄身上");
            return;
        };
        let god_id = god.id;
        trace(format!("drag end：槽 {slot} 装备 → 神 {god_id}"));
        end.intents.equip.write(EquipRequest {
            slot,
            god_id: Some(god_id),
        });
        return;
    }

    // 锦囊 / 效果牌：拖到哪儿都一样，松手就算"用了它"。
    if end.intents.poke(kind, slot) {
        trace(format!("drag end：槽 {slot} 非布阵牌 → 直接结算"));
        return;
    }

    // 剩下只有布阵（英雄牌）。
    let Some((camera, cam_transform)) = cameras.iter().next() else {
        trace("drag end：找不到相机");
        return;
    };
    let Some((row, col)) = cell_at_screen(event.pointer.position, camera, cam_transform, &shape)
    else {
        // 松手在棋盘之外（包括 UI 面板上）：不发请求，牌留在手里。
        // 这里必须给提示——否则玩家会以为"拖出去了但没反应"，反复尝试。
        trace(format!(
            "drag end：{:?} 不在己方格上",
            event.pointer.position
        ));
        end.toast.warn("没落在己方格子上，牌还在手里");
        return;
    };
    trace(format!("drag end：槽 {slot} → 格 ({row},{col})"));
    end.intents.play.write(PlayRequest {
        slot,
        at: DropAt::Cell(row, col),
    });
}
