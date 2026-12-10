//! input —— 四条入口：出牌请求、`Enter`、自动布阵、点格子。
//!
//! 它们只负责"哪一下触发了什么"，规则与选位交给 [`super::rules`] 与
//! [`super::strategy`]。

use super::*;
/// 处理手牌侧发来的出牌请求。
pub(crate) fn handle_play_requests(
    mut requests: MessageReader<PlayRequest>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    session: Res<Session>,
    pilot: Res<crate::pilot::Pilot>,
    mut ex: Deployer,
) {
    // 不在整备阶段就把队列读空：留着的话，下一轮整备会突然补上一张牌，
    // 玩家会看到"我什么都没点，怎么多了一尊"。
    // 三选一没选完时也走"不可用"这条路——但**仍然要把消息读掉**：
    // 留在队列里，选完天赋的那一帧会一次性补上两三次布阵，
    // 而玩家看到的是"我没点，怎么多了两尊"。
    let ready = *state.get() == AppState::Ready && !crate::pilot::talent_locked(&pilot);
    let ctx = session.deploy_ctx();
    for req in requests.read() {
        if !ready {
            continue;
        }
        let outcome = match req.at {
            DropAt::Anywhere => play_card_auto(
                &mut ex.roster,
                &ex.hand,
                &mut ex.deploy,
                &mut ex.rng,
                &shape,
                req.slot,
                ctx,
            ),
            // 拖拽落点：这一支先把那张牌取出来，因为 `play_card` 只收一张牌、
            // 不收整份手牌。取不到就照原话拒绝——与三条入口同一份话术。
            DropAt::Cell(row, col) => match hero_at(&ex.hand, req.slot) {
                Ok(card) => play_card(
                    &mut ex.roster,
                    card,
                    &mut ex.deploy,
                    req.slot,
                    (row, col),
                    ctx,
                ),
                Err(why) => PlayResult::rejected(why),
            },
        };
        trace(format!("请求 {:?} → {:?}", req, outcome));
        apply_outcome(outcome, &mut ex, &shape);
    }
}

/// `Enter`：把手牌第一张随机放到某个空格。
///
/// 这是布阵的**键盘兜底**。鼠标点击依赖 picking 命中 3D 格子，
/// 而命中链路在无头环境里验证不了；如果它哪天因为相机或层级改动而失效，
/// 至少还有一条能走通的路径，不至于"游戏打不开"。
pub(crate) fn hotkey_deploy(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    session: Res<Session>,
    pilot: Res<crate::pilot::Pilot>,
    mut ex: Deployer,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::Enter) {
        return;
    }
    if crate::pilot::talent_locked(&pilot) {
        return;
    }
    let ctx = session.deploy_ctx();
    let outcome = push_card_anywhere(
        &mut ex.roster,
        &ex.hand,
        &mut ex.deploy,
        &mut ex.rng,
        &shape,
        ctx,
    );
    apply_outcome(outcome, &mut ex, &shape);
}

/// 开发期自动布阵：`TOG_AUTO_DEPLOY=1` 时每隔 0.6 秒把手牌第一张**按原型排位**打出去。
///
/// # 两个用途，一个开关
/// 1. **链路验证**：鼠标事件在无头环境里点不出来，但"手牌减少 → 棋盘多一尊 →
///    全队数 +1"是可以自动验证的。它走的是与真实操作**同一个** [`play_card`]，
///    差别只在"打哪一格"。所以它能证明链路通，证明不了"鼠标能点中"——
///    后者仍然只能人眼确认一次。
/// 2. **量具**：答案是"这套配置能不能打过这一波"时，落点必须可复现，
///    所以这里用 [`planned_free_cell`] 而不是随机（理由见 [`play_card_by_plan`]）。
///
/// 这两件事共用一个开关是有意的：能自动布阵的玩家，才谈得上"自动通关"。
///
/// # 0.6 秒不是随手写的
/// 它要小于 [`crate::state::auto_advance`] 在整备页的等待（1 秒），否则每次整备只来得及布一张。
/// 而"布完才开战"这条约束由 `auto_advance` 读 [`auto_deploy_step`] 保证——
/// 节流只决定**布得多快**，不决定**布几张**。
pub(crate) fn auto_deploy(
    time: Res<Time>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    session: Res<Session>,
    mut timer: Local<f32>,
    mut ex: Deployer,
) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    *timer += time.delta_secs();
    if *timer < 0.6 {
        return;
    }
    *timer = 0.0;

    let Some(slot) = auto_deploy_step(&ex.roster, &ex.hand, &shape) else {
        // 布完了（手牌没有打得出的牌、或到了 `TOG_AUTO_DEPLOY_MAX`）。
        // 这里不写提示：它是"这一波结束"，不是一次失败。
        return;
    };
    let ctx = session.deploy_ctx();
    let outcome = play_card_by_plan(&mut ex.roster, &ex.hand, &mut ex.deploy, &shape, slot, ctx);
    // `TOG_DEBUG_INPUT=1` 时把落点打出来：排位规则是"看得见才敢信"的那一类，
    // 而无声的自动布阵只能靠"结果不对再去查"发现问题。
    if let ClickOutcome::Deployed(god) | ClickOutcome::Awakened { god, .. } = &outcome.outcome {
        trace(format!(
            "自动布阵：{} {:?} → ({}, {})",
            god.name, god.proto, god.row, god.col
        ));
    }
    apply_outcome(outcome, &mut ex, &shape);
}

/// 给新出现的己方格挂点击观察者。
///
/// 不在 `setup_board` 里直接 `.observe(...)`：那会让 `board.rs` 反过来依赖布阵模块，
/// 而棋盘几何本不该知道"点击之后会发生什么"。用 `Added<CellTile>` 统一挂，
/// 以后动态加格子（换房间、换棋盘尺寸）也不用再补一遍。
pub(crate) fn attach_tile_observers(mut commands: Commands, tiles: Query<Entity, Added<CellTile>>) {
    for entity in &tiles {
        commands.entity(entity).observe(click_tile);
    }
}

/// 点击己方格。
///
/// 比其余三个布阵入口多一个 `pool`：只有"撤回"这条路要按牌池反查卡面。
/// 它没有进 [`Deployer`]——那会让另外三个入口凭空依赖牌池（见 `ctx.rs` 的说明）。
pub(crate) fn click_tile(
    event: On<PointerClick>,
    tiles: Query<&CellTile>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    session: Res<Session>,
    pool: Res<CardPool>,
    mut ex: Deployer,
) {
    // 右键交给布阵拖拽（sale.rs），这里只认左键。
    if event.button != PointerButton::Primary || *state.get() != AppState::Ready {
        return;
    }
    let Ok(tile) = tiles.get(event.entity) else {
        return;
    };
    let (row, col) = (tile.row, tile.col);

    trace(format!(
        "tile ({row},{col}) 被点 · 选中 {:?}",
        ex.deploy.selected
    ));
    let ctx = session.deploy_ctx();
    let outcome = click_cell(
        &mut ex.roster,
        &ex.hand,
        &pool,
        &mut ex.deploy,
        row,
        col,
        ctx,
    );
    trace(format!("tile ({row},{col}) → {outcome:?}"));
    // 单击场上英雄 = 钉住属性面板。走 Inspector 的同一条 toggle 通路，
    // 与点头顶牌一致：第二次点同一尊收起，点别人换目标。
    if let ClickOutcome::InspectGod(id) = outcome.outcome {
        let target = crate::inspect::Target::God(id);
        ex.insp.toggle(target);
        if let Some(i) = ex.roster.find(id) {
            ex.roster.selected = i;
        }
        return;
    }
    apply_outcome(outcome, &mut ex, &shape);
}
