//! flow —— 单局的流程：开战、结算后去哪、重开、下一房、自动推进。
//!
//! 这一层的判据只有一条：**玩家此刻应该看到哪个阶段**。它不生成敌人、
//! 不结算战斗——那些在 [`super::battle`] 与 [`super::settle`]。

use super::*;
/// 开发期自动流转：结算页停 2.5 秒后自动回到整备。
///
/// 为什么需要它：体力恢复挂在「离开结算」上，而"结算页停留"必须有人按空格。
/// 没有这个开关，"打完一场 → 回整备 → 体力 +3 → 卡牌栏还在"这条闭环
/// 只能靠人手验证，截图（这个环境里唯一的眼睛）拍不到。
#[derive(Resource)]
pub(crate) struct AutoFlow(Timer);

impl Default for AutoFlow {
    fn default() -> Self {
        // 2.5 秒够看清战报，又不至于让截图等太久
        Self(Timer::from_seconds(2.5, TimerMode::Once))
    }
}

/// 流程插件。
pub struct FlowPlugin;

impl Plugin for FlowPlugin {
    fn build(&self, app: &mut App) {
        // `AppState` / `TurnPhase` 不在这里 `init_state`——它们在 `main` 的
        // 装配层注册（`docs/44 §3`）。插件只管系统与资源，状态归装配层，
        // 于是"谁先谁后"不再影响任何插件能不能读到状态。
        app.init_resource::<BattleLog>()
            .init_resource::<AutoFlow>()
            .init_resource::<crate::enemy_preview::EnemyPreview>()
            .init_resource::<crate::enemy_preview::PreviewLog>()
            // 派生状态一律先于输入结算。这一行是全局唯一的顺序声明，
            // 各插件只负责把自己的系统放进正确的集合里。
            .configure_sets(
                Update,
                (
                    SimSet::Derive,
                    SimSet::Input,
                    SimSet::Equip,
                    SimSet::Project,
                )
                    .chain(),
            )
            // `fill_gear` 必须在 `begin_battle` 之前：后者读装备只读一次，
            // 补在它后面等于这一场白补。两处都不用 `SimSet`——这里是 `OnEnter`，
            // 而 `SimSet` 只配在 `Update` 上。
            .add_systems(
                OnEnter(AppState::Battle),
                (
                    crate::systems::enemy_preview::prepare_enemy_preview,
                    crate::gear::fill_gear,
                    begin_battle,
                )
                    .chain(),
            )
            .add_systems(
                OnEnter(AppState::Ready),
                (
                    crate::systems::enemy_preview::prepare_enemy_preview,
                    spawn_ready_enemies,
                )
                    .chain(),
            )
            .add_systems(OnEnter(TurnPhase::Resolved), settle_battle)
            .add_systems(OnExit(AppState::Battle), cleanup_battle)
            .add_systems(Update, advance_battle.run_if(in_state(TurnPhase::Running)))
            // 不挂 run_if：`in_state(A).or(in_state(B))` 需要一个组合子，
            // 而"在系统里查一次状态"的成本比维持两条运行条件更低、更难写错。
            .add_systems(
                Update,
                (
                    flow_hotkeys.in_set(SimSet::Input),
                    auto_advance,
                    restart_run,
                ),
            )
            // 开发期直通：设了 `TOG_AUTOBATTLE` 就跳过整备直接开打。
            // 没有它，截图验证"战斗中的 HUD"就得靠人手按空格——自动化不了。
            .add_systems(Startup, autostart_battle);
    }
}

/// 开发期直通：`TOG_AUTOBATTLE` 存在时绕过整备直接开战。
pub(crate) fn autostart_battle(mut next: ResMut<NextState<AppState>>) {
    if std::env::var("TOG_AUTOBATTLE").is_ok() {
        println!("▶ TOG_AUTOBATTLE：跳过整备，直接开战");
        next.set(AppState::Battle);
    }
}

/// 结算页之后去哪：**本房还有波就继续整备**，本房打完才上地图。
///
/// # 为什么这条判据必须只有一个所有者
///
/// 三个入口（空格、`TOG_AUTOFLOW`、以后的按钮）都要回答同一个问题。
/// 各写一遍的后果不是报错，是"自动路径一房一波、手动路径一房三波"——
/// 两支代码各自都说得通，而玩家一旦交替使用就会看到地图进度跳着走。
///
/// # 判据为什么是 `current()` 而不是"路线走没走完"
///
/// 多波房里地图的游标**先**走完：玩家在图上选了战斗房，地图随即推进到
/// 下一位，而那一段有 3 波。此时"路线没走完"仍然成立，但玩家该做的是
/// 接着打同一房的第 2 波，而不是再选一次路——后者的症状是每一步都要
/// 在图上多点一次，而屏幕上的波次才对到第 1 波。
pub(crate) fn after_reward(session: Option<&Session>) -> AppState {
    match session {
        Some(s) if s.run.current().is_some() => AppState::Ready,
        _ => AppState::Map,
    }
}

/// 整备/结算阶段的按键：空格推进一个阶段。
pub(crate) fn flow_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    roster: Res<Roster>,
    pilot: Res<crate::pilot::Pilot>,
    session: Option<Res<Session>>,
    mut toast: ResMut<crate::cards::Toast>,
    mut next: ResMut<NextState<AppState>>,
) {
    if !keys.just_pressed(KeyCode::Space) {
        return;
    }
    // 天赋没选完不许开战：否则这一波在面板底下打完，
    // 而天赋的效果一行都没进战斗。
    if crate::pilot::talent_locked(&pilot) {
        return;
    }
    match state.get() {
        AppState::Ready => {
            // 空阵容在**切状态之前**就挡掉，与「开战」按钮同一个判据。
            //
            // 交给 `begin_battle` 挡当然也安全（它会把状态推回来），
            // 但那一步的代价是先切进战斗、再切回来：玩家看到的是一帧战斗背景，
            // 读到的却是"我按了空格，什么都没发生"。两个入口要给同一种回答。
            if roster.gods().is_empty() {
                toast.warn("先把手里的人打到场上：点手牌，再点己方格");
                return;
            }
            next.set(AppState::Battle);
        }
        AppState::Reward => next.set(after_reward(session.as_deref())),
        // 地图上的按键归 `route` 模块：`1/2/3` 选路，`空格` 只在
        // "路线已经走完但还没收尾"时用得上（正常路径不会到这里，
        // 见 `route::walk` 的最后一个位次）。
        AppState::Map => {}
        // 菜单里的空格归 `menu` 模块，那里有它自己的「新游戏」入口。
        // 这里若也开战，玩家在菜单上按一下空格就会掉进第 1 房——
        // 而那一房他还没决定要不要开。这正是加主菜单要修的那件事。
        AppState::Menu => {}
        // 序章的空格归 `intro` 模块（那里是"按任意键"），不能在这里开战：
        // 否则片头还在播，整备页已经被空格捅开一场战斗。
        AppState::Intro => {}
        // 结束态**只能**按 R 重开。空格在这里什么都不做——
        // 结束界面上的空格如果还能开战，玩家会在"以为已经结束"时又打一场。
        AppState::Battle | AppState::RunOver => {}
    }
}

/// 结束态按 `R`：用同一份波次序列重开一局。
///
/// **不重建 `Session`**，而是重建里面的 `Run`：序列是这一局的地图，
/// 重开换的是走法，不是地图。重建 `Session` 还会让 `plan` 重新装配一次，
/// 而装配读配置——那就成了"重开可能换一局"，没人能预期。
///
/// # 重开 = 回到起手局面
///
/// 不是"清掉一半再接着打"。手牌、体力、商店、阵容、合成账本全部回到
/// `init_cards` / `Roster::from_config` 造出来的状态。
///
/// 只重置其中几项会造出一种**不可能出现**的局面：例如上一局的神还站在场上、
/// 手里却一张牌都没有。那不是新的一局，是 bug——而玩家会以为是"重开坏了"。
/// 起手是空棋盘之后这一点尤其要紧：只清手牌不清阵容，
/// 玩家会带着上一局的成型阵容直接跳过整备。
pub(crate) fn restart_run(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    data: Res<GameData>,
    roots: Query<Entity, With<GodRoot>>,
    mut commands: Commands,
    mut table: Table,
    mut next: ResMut<NextState<AppState>>,
) {
    // 结束态按 `R` 重开。
    //
    // `TOG_AUTO_RESTART` 是给"这一局打完再重开看看"用的：`R` 是键盘，
    // 而 `TOG_SIM_INPUT` 只能合成鼠标事件——重开于是成了唯一没法自动跑到的动作，
    // 而它恰好是最容易"只清了一半"的地方。
    let asked = keys.just_pressed(KeyCode::KeyR) || crate::flags::get().auto_restart;
    if *state.get() != AppState::RunOver || !asked {
        return;
    }
    start_first_room(&mut table, &data, &mut commands, &roots, &mut next);
    println!(
        "重开一局：起点全队 +{} 级 · 香火 {}",
        table.session.run.level(),
        table.session.run.faith()
    );
}

/// 把整局拉回「第 1 房第 1 波之前」。
///
/// # 为什么主菜单的「新游戏」和结束态的 `R` 走同一个函数
///
/// 它们要说的是同一句话：**这一局从头开始**。分开写的话两边迟早分叉，
/// 而分叉的症状是"按 R 重开"与"点新游戏"的起手不一样——玩家无法归因，
/// 只会觉得其中一个坏了。本项目在棋手重置上已经栽过一次：`restart_run`
/// 把阵容、手牌、体力、商店、装备全清了，唯独漏了棋手，于是第二局
/// 带着上一局的等级起手，而那个症状会被归因成"数值问题"。
///
/// 唯一该由调用方决定的只有日志措辞与触发条件，不在这里。
///
/// # 清空清单为什么必须一次写完
///
/// [`Table`] 的文档说它是"重开要清哪些"的清单，这个函数是那份清单的**执行点**：
/// 单局进度、阵容与账本、手牌与体力与商店、装备、铸造篮、棋手与天赋、
/// 战报——八样一起回到 `Startup` 造出来的状态。少清一样都不会崩溃，
/// 只会让"第二局比第一局容易"，而那是最难被怀疑到是 bug 的一类偏差。
///
/// # 为什么连 `plan` 都不重建
///
/// `plan` 是**这一局的地图**，来自配置，与玩到哪一步无关。重建它等于
/// "开新档可能换一张地图"，而地图是配置的确定函数——那只会让两局的
/// 差异多一个无法归因的变量。
pub(crate) fn start_first_room(
    table: &mut Table,
    data: &GameData,
    commands: &mut Commands,
    roots: &Query<'_, '_, Entity, With<GodRoot>>,
    next: &mut NextState<AppState>,
) {
    let mut run = crate::route::blank_run(&table.session.plan, &data.config, &data.rules);
    // 重开一局必须重算神火上限：`blank_run` 只照抄 `plan`，而棋手的修正
    // 是建局之后落的。少了这一行，第二局起上限会退回 5，而第一局是 6——
    // "只在第二局出现"的漏项，本项目已经栽过一次（重开没重置棋手）。
    table.pilot.apply_flame_max(&mut run, &data.config);
    table.session.run = run;
    // 地图也退回第一站，并且**当场**把第一站装进来。
    //
    // 三件事必须同一处做完，否则会留下"路线在第一位、局里没有波次"的一帧：
    // 那一帧里整备页没有当前波次（开战按钮点了没反应），而地图上已经
    // 标着"第 1 站"。`init_session` 走的是同一串调用，两处一致是构造上成立的。
    *table.route = crate::route::Route::start(&data.config);
    crate::route::resolve_first(&data.config, &mut table.session.run, &mut table.route);
    // 背水每局一次：重置的是"这一局用过没有"，不是"这一局还剩几次"。
    // 漏掉这一行，第二局起就再也拿不到那次补满——而症状只在"第二局打输"时出现。
    table.session.rallied = false;
    // 回合号也要清：它描述的是"刚打完那一波推进到第几回合"，
    // 新开一局时上一局的数就是一条假消息——第一次开张会照着它发经验。
    table.session.round_no = None;

    // 模型要显式清：`Roster` 只是数据，画面上的 `GodRoot` 不会因为
    // "数组被清空"而消失。漏了这一步，新一局开局就是"空阵容 + 六个模型"。
    for entity in roots {
        commands.entity(entity).despawn();
    }
    table.roster.clear();
    // 账本是权威：只清镜像会留下"金冠还在、进度已空"的半截状态。
    table.roster.book.clear();
    table.roster.selected = 0;
    // 手上的"待放置"状态也要清：`selected` 是**槽位号**，而下面会把整批手牌
    // 换成起手那三张——留着旧槽位号，玩家点一下格子就会上阵一个他没选过的人。
    table.deploy.cancel_pending();
    crate::run::apply_levels(&mut table.roster, &table.session, &data.rules);

    // 棋手也要退回开局。
    //
    // 顺序放在 `reset_run_start` 之前：后者要把体力/手牌设回起手值，
    // 而 `sync_talent_effects` 会在棋手变动后按"已拿天赋为空"重算这两样。
    // 反过来的话，这一帧内会先按旧天赋算一次，再被重置覆盖——数值对，
    // 但会多打一行自相矛盾的日志。
    table.pilot.reset_for_new_run(&data.config);

    // 敌方棋手也退回开局。
    //
    // 与玩家棋手同一个理由：它的等级、抽到的同名卡、已觉醒的牌全是
    // **这一局**的进度。漏清一样，第二局开局对面就带着上一局的金身起手，
    // 而症状是"第二局怎么这么难"——本项目在"重开漏清棋手"上已经栽过一次。
    table.enemy_pilot.reset();

    // 手牌、体力、商店一起回到起手状态。三者是同一次"开局"的三个面，
    // 分开重置会让第二局的第一次商店刷新用上一局的保底计数。
    crate::cards::reset_run_start(
        &data.config,
        &table.pool,
        &mut table.hand,
        &mut table.stamina,
        &mut table.shop,
        &table.pilot,
    );
    let off = table.gear.reset_run(&data.config.equipment.tiers);
    // 铸造台也要回到起手：基础件与淬炼石都是局内资源，
    // 留着就等于第二局开局白送 500 淬炼石——而"精英房值不值得打"
    // 恰恰是第一局唯一的装备层决策。
    table.forge.reset(data);
    table.log.fights = 0;
    table.log.wins = 0;
    table.log.push(format!(
        "=== 新的一局：起手 Lv{} · 卸下 {off} 件装备 ===",
        table.session.run.level()
    ));
    next.set(AppState::Ready);
}

/// `TOG_AUTOFLOW`：结算页停留 2.5 秒后自动走到地图，地图再自己选一条路。
///
/// 与 `TOG_AUTOBATTLE`（跳过整备直接开战）配套，两条一起用就是一个
/// 无人值守的"整备 → 交战 → 结算 → 选路 → 下一回合"循环，用来验证体力按回合恢复。
///
/// `TOG_AUTOPLAY`：整备页也自动开战。只有它能让一局**连着打完**——
/// 没有它，验证"9 波推进到 BOSS"就得人手按 9 次空格，而这个环境里没有手。
/// 结束态**不自动重开**：重开会把"打到第几波"刷掉，而那正是要观测的东西。
///
/// # 为什么结算后是地图而不是整备
///
/// 一局现在是一张图（[`crate::route`]）：结算只回答"这一场换来了什么"，
/// "下一场打哪"是另一个决定。直接回整备等于替玩家做了这个决定，
/// 而这套地图的存在意义就是把那个决定交还给他。
///
/// # 为什么要等自动布阵
/// 整备只等 1 秒，而 `auto_deploy` 每 0.6 秒布一张：不等就会"布到一半开打"，
/// 少上几尊。这个偏差会直接污染"自动布阵能不能通关"这个验收项——
/// 而那个验收项本来就是用来判断曲线松紧的。判据读 `auto_deploy_step` 一份，
/// 不在这里另写一套"还能不能布"的规则。
// 8 个形参：前四个是"能不能布完阵"的判据（布到一半开战是这条路径的老毛病），
// 后三个各是"往哪转"的一个来源。收进 `SystemParam` 只是把同样 8 行挪到别处。
#[allow(clippy::too_many_arguments)]
pub(crate) fn auto_advance(
    time: Res<Time>,
    state: Res<State<AppState>>,
    roster: Res<Roster>,
    hand: Res<crate::cards::Hand>,
    shape: Res<BoardShape>,
    session: Option<Res<Session>>,
    mut timer: ResMut<AutoFlow>,
    mut next: ResMut<NextState<AppState>>,
) {
    let flow = crate::flags::get().autoflow;
    let play = crate::flags::get().autoplay;
    if !flow && !play {
        return;
    }
    if play
        && *state.get() == AppState::Ready
        && crate::deploy::auto_deploy_step(&roster, &hand, &shape).is_some()
    {
        timer.0.reset();
        return;
    }
    let wait = match state.get() {
        AppState::Reward if flow => 2.5,
        AppState::Ready if play => 1.0,
        _ => {
            timer.0.reset();
            return;
        }
    };
    // 两个开关的停顿时长不同：结算要看清战报，整备只是走个过场。
    if (timer.0.duration().as_secs_f32() - wait).abs() > f32::EPSILON {
        timer.0 = Timer::from_seconds(wait, TimerMode::Once);
    }
    if timer.0.tick(time.delta()).just_finished() {
        next.set(match state.get() {
            // 与空格走同一条判据（`after_reward`）：自动路径一房一波、
            // 手动一房三波，是那种"两支代码各自都对"却没人能解释的偏差。
            AppState::Reward => after_reward(session.as_deref()),
            _ => AppState::Battle,
        });
    }
}
