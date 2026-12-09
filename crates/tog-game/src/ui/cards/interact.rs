//! interact —— 由 ui/cards.rs 拆分而来。

use super::*;

// ── 输入 ──────────────────────────────────────────────────────────────

/// 快捷键：B 开关 / F 刷新 / A 买。只在 `Ready` 生效。
///
/// `wallet` 是 [`CardWallet`]：这里要改的四样（商店、手牌、体力、提示）
/// 加上要读的四样（牌池、配置、棋手、阵容）。收成一份不是"把字段换个地方写"——
/// 它让"一次按键能改什么"变成签名上的一句话，而不再靠数参数。
pub(crate) fn card_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    mut wallet: CardWallet,
    mut book: Query<&mut Node, With<PilotBookRoot>>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    // 三选一优先：面板挂着时，B/F/A 都先不响应。
    if crate::pilot::talent_locked(&wallet.pilot) {
        return;
    }
    if keys.just_pressed(KeyCode::KeyB) {
        toggle_shop(&mut wallet.shop, &mut wallet.toast);
        if wallet.shop.open {
            close_talent_book(&mut book, "与商店互斥");
        }
        return;
    }
    if !wallet.shop.open {
        return;
    }
    if keys.just_pressed(KeyCode::KeyF) {
        let ctx = reroll_ctx(
            &wallet.data.config,
            &wallet.shop,
            &wallet.roster,
            &wallet.pool.0,
            &wallet.pilot,
        );
        reroll(
            &mut wallet.shop,
            &wallet.pool.0,
            &mut wallet.stamina,
            &mut wallet.toast,
            &ctx,
        );
    }
    if keys.just_pressed(KeyCode::KeyA)
        && let Some(i) = wallet.shop.affordable(wallet.stamina.current)
    {
        buy(
            &mut wallet.shop,
            &mut wallet.hand,
            &mut wallet.stamina,
            &mut wallet.toast,
            i,
        );
    }
}

/// 点手牌：**双击直接出牌，单击选中**。
///
/// 单选是两段式（选牌 → 点格子），双击是"系统替 you 挑一格"。
/// 两者都要：两段式是精确布阵，双击是快——一局要打 9 波、每波可能买牌，
/// 每次布阵都点两下会让整备阶段变成操作负担。
///
/// # 双击从哪来
/// picking 已经内置了连击计数：`PointerClick::count` 是"连续第几次点击"，
/// 间隔阈值由 `PickingSettings::multi_click_interval` 决定（默认 500ms）。
/// 自己开一个计时器记"上次点这张牌是什么时候"会与引擎的判定不一致——
/// 玩家在 480ms 内点了两下，引擎认为是双击，自制的计时器可能认为是两次单击。
///
/// # 拖拽的时候这里什么都不做
/// `PointerDragStart` 在**第一次指针移动**时就触发（没有距离阈值），
/// 所以每次点击都可能顺带触发一次拖拽。真正区分"拖"和"按着抖了一下"的
/// 是 `PointerDrag` 里累计的距离（见 [`update_drag`]），在这里表现为
/// `drag_moved()`。已经拖动了就交给 [`end_drag`] 处理落点，
/// 否则松手这一刻会有两条规则同时想处理同一张牌。
// 八个参数是三个入口（单击 / 拖拽结束 / 双击）共用一份"认出非英雄牌"的判断
// 换来的：把 `special` 换成在 observer 里直接结算，就要把
// `GearPool`/`Forge`/`Session`/`Stamina` 四个 `ResMut` 再抄两遍。
#[allow(clippy::too_many_arguments)]
pub(crate) fn click_hand_card(
    event: On<PointerClick>,
    cards: Query<&SlotIndex>,
    state: Res<State<AppState>>,
    hand: Res<Hand>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    mut play: MessageWriter<PlayRequest>,
    mut special: MessageWriter<SpecialPlay>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    let Ok(card) = cards.get(event.entity) else {
        return;
    };
    // 重建之后旧实体的 observer 已经随实体消失，这里再验一次槽位，
    // 防止"点了一张已经被打出去的牌"把选中态指回空槽。
    if hand.slots.get(card.0).and_then(Option::as_ref).is_none() {
        return;
    }
    if deploy.drag_moved() {
        return;
    }

    // 非英雄牌：点一下就结算，不需要选格子。
    //
    // 放在双击判断**之前**，因为对它们来说"单击 / 双击"没有区别：
    // 双击不会是"打出两次"——第一次结算后槽位已空，第二次在函数开头
    // 就被挡掉了。而锦囊是**同格替换**，双击会顺手把开出的效果牌也用掉，
    // 那正是玩家的本意（连点两下 = 打开并使用）。
    if !matches!(
        hand.slots.get(card.0).and_then(Option::as_ref),
        Some(HandCard::Hero(_))
    ) {
        deploy.selected = None;
        trace(format!("click：槽 {} 非英雄牌 → 直接结算", card.0));
        special.write(SpecialPlay { slot: card.0 });
        return;
    }

    if event.count >= 2 {
        deploy.selected = None;
        trace(format!("click：槽 {} 双击（count=2）→ 出牌", card.0));
        play.write(PlayRequest {
            slot: card.0,
            at: DropAt::Anywhere,
        });
        return;
    }

    trace(format!(
        "click：实体 {} 槽 {} 单击（count={}）→ 选中切换",
        event.entity, card.0, event.count
    ));
    deploy.selected = if deploy.selected == Some(card.0) {
        None
    } else {
        Some(card.0)
    };
    toast.show(if deploy.selected.is_some() {
        "已选中 · 点格子精确布阵，或双击直接打出"
    } else {
        "已取消选择"
    });
}

/// 按住一张牌开始拖。
pub(crate) fn start_drag(
    event: On<PointerDragStart>,
    cards: Query<&SlotIndex>,
    state: Res<State<AppState>>,
    hand: Res<Hand>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    mut transforms: Query<&mut UiTransform>,
) {
    if *state.get() != AppState::Ready || event.button != PointerButton::Primary {
        return;
    }
    let Ok(card) = cards.get(event.entity) else {
        return;
    };
    if hand.slots.get(card.0).and_then(Option::as_ref).is_none() {
        return;
    }
    // 上一把若在拖拽中途被打断（切状态、窗口失焦），偏移会留在卡上。
    // 开局清一次，牌就不会"自己飘着"。
    if let Ok(mut transform) = transforms.get_mut(event.entity) {
        transform.translation = Val2::ZERO;
    }
    deploy.begin_drag(card.0);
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

/// 拖拽松手：把**松手处的屏幕坐标**换成格子，交给布阵逻辑。
///
/// 落点用 `event.pointer.position` 而不是当前鼠标位置：两者在松手这一帧通常相同，
/// 但事件里带的是**这次拖拽结束时的**位置，语义更准，也不受帧序影响。
/// 拖拽收尾要动的东西：拖拽状态、提示、牌的位置、以及这一下要发出去的出牌请求。
///
/// 这四样只有拖拽这条路径会用，且必须**一起**用：拿了状态就得给结果
/// （发请求或给出拒绝理由），四样里单拿一样都会漏掉一条反馈路径。
#[derive(SystemParam)]
pub(crate) struct DragEnd<'w, 's> {
    /// 拖拽状态（取出起点槽位）。
    deploy: ResMut<'w, Deploy>,
    /// 拒绝时的提示。
    toast: ResMut<'w, Toast>,
    /// 松手后把牌弹回原位。
    transforms: Query<'w, 's, &'static mut UiTransform>,
    /// 落点合法时发给出牌系统。
    play: MessageWriter<'w, PlayRequest>,
    /// 手牌（判断拖的是不是非英雄牌）。
    hand: Res<'w, Hand>,
    /// 非英雄牌改为"松开就结算"，不看落点。
    special: MessageWriter<'w, SpecialPlay>,
    /// 阵容：装备牌必须落在**有英雄的格子**上。
    roster: Res<'w, Roster>,
    /// 装备牌的落点请求。
    equip: MessageWriter<'w, EquipRequest>,
}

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
    let Some(slot) = end.deploy.end_drag() else {
        trace("drag end：没超过阈值，按点击处理");
        return;
    };
    if *state.get() != AppState::Ready {
        trace(format!("drag end：不在整备阶段（{:?}），丢弃", state.get()));
        return;
    }
    // 装备牌：**有落点**。拖到哪个英雄身上就穿给谁（2026-12-04）。
    //
    // 这里必须先算落点，不能沿用下面"非英雄牌松手就结算"那条：
    // 装备的语义是"给这尊神穿"，没有对象就没有意义。
    if matches!(
        end.hand.slots.get(slot).and_then(Option::as_ref),
        Some(HandCard::Gear(_))
    ) {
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
        end.equip.write(EquipRequest {
            slot,
            god_id: Some(god_id),
        });
        return;
    }
    // 其余非英雄牌（锦囊 / 效果）：拖到哪儿都一样，松手就算"用了它"。
    //
    // 放在"算落点"之前，因为它没有落点可言——而先算落点会得到
    // "没有落在己方格子"这种**错误的劝退**：玩家拖的是锦囊牌，
    // 提示却说他的位置不对。
    if !matches!(
        end.hand.slots.get(slot).and_then(Option::as_ref),
        Some(HandCard::Hero(_))
    ) {
        trace(format!("drag end：槽 {slot} 非英雄牌 → 直接结算"));
        end.special.write(SpecialPlay { slot });
        return;
    }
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
    end.play.write(PlayRequest {
        slot,
        at: DropAt::Cell(row, col),
    });
}

/// 点商店按钮 = 按 B。
pub(crate) fn click_shop_button(
    _: On<PointerClick>,
    mut shop: ResMut<Shop>,
    mut toast: ResMut<Toast>,
    mut book: Query<&mut Node, With<PilotBookRoot>>,
    pilot: Res<Pilot>,
) {
    // 三选一挂着时不开商店：面板在屏幕正中，商店在它上方，
    // 两块同时出现时货架会压住天赋标题。规则已经在 `card_hotkeys` 里
    // 锁过一次，按钮必须走同一条判据——否则"键盘不让开、鼠标能开"。
    if crate::pilot::talent_locked(&pilot) {
        toast.warn("先选完这张天赋（1 / 2 / 3），再开商店");
        return;
    }
    toggle_shop(&mut shop, &mut toast);
    if shop.open {
        close_talent_book(&mut book, "与商店互斥");
    }
}

/// 点候选卡 = 买那一张。
///
/// `PointerClick` 是实体事件，`event.entity` 就是被点中的实体。
/// 这里用 `Query<&OfferBg>` 反查下标——不把下标塞进 `PointerClick` 里，
/// 因为那是引擎类型，塞不进去。
pub(crate) fn click_offer(
    event: On<PointerClick>,
    offers: Query<&OfferBg>,
    mut shop: ResMut<Shop>,
    mut hand: ResMut<Hand>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<Toast>,
) {
    let Ok(bg) = offers.get(event.entity) else {
        return;
    };
    buy(&mut shop, &mut hand, &mut stamina, &mut toast, bg.0);
}

/// 把选中态与「已上阵」高光写到描边上——**原地改，不重建**。
///
/// # 为什么这两件事合成一个系统
///
/// 它们写的是**同一对组件**（`BorderColor` + `Node.border`），而且优先级交叉：
/// 选中 > 已上阵 > 阵营色。分成两个系统就变成两个写者，谁后跑谁说了算——
/// 而"后跑"取决于注册顺序，那种顺序没有任何一处声明。
///
/// # 为什么「已上阵」以前是重建触发的
///
/// 旧实现把它烤进卡面（`build_hero_face` 的 `deployed` 参数），于是"阵容变了"
/// 只能靠"内容指纹里塞一份阵容名单"来触发整排重建。那条路有两个代价：
/// 每帧拼两个 `String`，以及**重建换掉实体**——货架卡的双击与拖拽全部失效
/// （手牌早就没有这个问题，因为它先改成了增量）。
///
/// 现在它只是边框的一个取值，每帧算一遍：卡最多 11 张、阵容最多 8 尊，
/// 一次名字比较，比拼字符串便宜，也不会碰实体树。
///
/// # 只在相关数据变过时跑
///
/// `Deploy` 里还有 `hover`（鼠标划格子也会改它），所以"值不同才写"这条守卫
/// 必须保留：无脑写 `Node.border` 会把整棵 UI 树每帧标脏。
#[allow(clippy::type_complexity)]
// 六元组不是"懒得抽类型"：槽位 + 底色 + 是否在货架 + 卡面 + 两个要写的组件。
// 抽成别名只是把同样的六项挪到别处，反而让"这里在按组件组合筛选"变得不明显
// （与 `card_view::project_hand_view` 同一条理由）。
pub(crate) fn sync_card_edges(
    deploy: Res<Deploy>,
    roster: Res<Roster>,
    mut cards: Query<(
        &SlotIndex,
        &CardBorder,
        Has<InShop>,
        Option<&HeroFace>,
        &mut BorderColor,
        &mut Node,
    )>,
) {
    if !deploy.is_changed() && !roster.is_changed() {
        return;
    }
    for (slot, base, in_shop, hero, mut border, mut node) in &mut cards {
        let selected = deploy.selected == Some(slot.0);
        // 「已上阵」只对货架有意义：手牌里的同名卡不算"买它就能合"。
        let deployed = in_shop && hero.is_some_and(|h| offer_is_deployed(&h.0, &roster));
        let (want, width) = edge_style(selected, deployed, base.0);
        // `BorderColor` 是四边分开存的（四边同色时 `left` 就是代表色）。
        // 比较 `left` 而不是整块相等，是为了让"值没变就不写"这条守卫成立。
        if border.left != want {
            *border = BorderColor::all(want);
        }
        let next = UiRect::all(Val::Px(width));
        if node.border != next {
            node.border = next;
        }
    }
}

/// 描边的取值规则：**选中 > 已上阵 > 阵营色**。
///
/// 抽成纯函数只为了能单测这条优先级：它是"操作态压过提示态"的全部实现，
/// 而写错它的症状很难归因——玩家看到的只是"我点过的那张卡没有金边"，
/// 或者"拖到一半金边没了"。
#[must_use]
pub(crate) fn edge_style(selected: bool, deployed: bool, base: Color) -> (Color, f32) {
    if selected {
        (INK_HOT, 2.0)
    } else if deployed {
        (DEPLOYED_EDGE, DEPLOYED_EDGE_W)
    } else {
        (base, 1.0)
    }
}
