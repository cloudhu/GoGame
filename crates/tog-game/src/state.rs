//! 单局流程状态机：`AppState` 管大阶段，`TurnPhase` 管一次战斗内部的阶段。
//!
//! # 为什么分两层
//! `docs/07 §2` 要求"四阶段流转"（整备 → 交战 → 结算 → 下一房）。四阶段是**玩家可见**的，
//! 但战斗本身还有"未开始 / 推进中 / 已出结果"三个内部状态，玩家不关心却决定系统行为。
//! 塞进同一个枚举会让"整备"和"战斗推进中"这两个毫不相干的检查出现在同一个 match 里。
//!
//! 所以用 Bevy 的 `States` + `SubStates`：`TurnPhase` 只在 `AppState::Battle` 存在，
//! 离开战斗时自动作废，不需要手写清理。
//!
//! # 战斗状态为什么放在 Resource 而不是组件
//! 与 `board.rs` 同一条理由：战斗是确定性的，而 ECS 调度并行、顺序靠显式约束维持。
//! 把 ATB 累加拆进多个系统会让确定性"运行时才成立"。这里只保留一个 `BattleSession`，
//! 推进逻辑在一个系统里跑完。

use bevy::prelude::*;
use std::collections::VecDeque;
use tog_config::party::{PartyFile, UnitSnap};
use tog_core::PowerModel;
use tog_core::combat::{Battle, BattleEvent, BattleResult, BoardPos, Side, Unit};
use tog_core::run::{Outcome, WaveSpec};

use crate::board::{BoardShape, GOD_BASE_SCALE, GodEntry, GodRoot, March, Roster};
use crate::ctx::{Sources, Table};
use crate::data::GameData;
use crate::gear::GearPool;
use crate::pilot::Pilot;
use crate::run::Session;

/// 单局的大阶段。
#[derive(States, Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AppState {
    /// 主菜单：还一局都没开。
    ///
    /// # 为什么默认是它，而不是 `Ready`
    ///
    /// 2026-12-03 之前启动即开局：窗口一开，玩家已经站在第 1 房第 1 波的
    /// 整备页上。那时"运行第一局"不是一个可做的选择，而是一件已经发生的事——
    /// 于是棋手没有入口可换、开场白只打在 `stdout`、也没有地方说"这是一局新的"。
    ///
    /// 把默认值挪到这里，等于让"开局"重新变成一个**动作**。
    ///
    /// # 它为什么是 `AppState` 而不是一个覆盖在 `Ready` 上的浮层
    ///
    /// 浮层的做法（`Ready` 照常跑 + 上面盖一层）会让整备期的所有系统在菜单
    /// 背后继续整备：`auto_deploy` 会布阵、`auto_forge` 会铸件、`auto_advance`
    /// 会开战。玩家在菜单上停留 3 秒，回来时已经打完一房了。
    /// 状态机是唯一能让"这一局还没开始"在系统层面成立的东西。
    #[default]
    Menu,
    /// 整备：看棋盘、调等级、选神。
    Ready,
    /// 交战：跑真实战斗。
    Battle,
    /// 结算：展示战果，等待确认。
    Reward,
    /// 一局结束：通关或止步。按 `R` 重开。
    ///
    /// 单独一个状态而不是"在 Reward 上挂个标记"：结束态与结算态的可用操作
    /// 完全不同（前者只能重开、后者只能继续），塞进同一个状态会让
    /// 每个系统都要多查一次标记，而"漏查一次"的后果是玩家在结束界面上
    /// 按空格又开了一场不存在的战斗。
    RunOver,
}

/// 一次战斗内部的阶段。只在 [`AppState::Battle`] 下存在。
#[derive(SubStates, Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[source(AppState = AppState::Battle)]
pub enum TurnPhase {
    /// 已布好阵，等待第一帧推进。
    #[default]
    Intro,
    /// 战斗推进中。
    Running,
    /// 已出结果，等待结算。
    Resolved,
}

/// 输入与派生状态的执行顺序。
///
/// # 为什么要成集，而不是各插件自己 `.after()`
///
/// `sync_roster_capacity` 写 `Roster.capacity`，而 `handle_input`
/// （`board.rs`）与 `handle_play_requests`（`deploy.rs`）读 `Roster`。
/// 它们都在 `Update`：冲突访问让调度器必须串行执行，但**顺序由它自己决定**，
/// 编译期不报、运行期看心情。症状是"升级那一刻点第 4 个格子偶尔没反应"——
/// 容量刷新输给了那一帧的点击，再点一次又好了。
///
/// `.chain()` 把"派生 → 消费"变成一条显式事实，而不是一条概率。
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// 从配置 / 棋手 / 等级**派生**出来的状态：人口、刷新价、每波香火。
    Derive,
    /// 读玩家输入，消费 `Derive` 的结果。
    Input,
    /// 按**布阵结果**补装备：`TOG_AUTO_EQUIP` 只给已经上场的神穿。
    ///
    /// 必须有这一集，不能塞回 `Input`：`auto_deploy` 与 `auto_equip` 都写
    /// `Roster` / `GearPool` 的同一个"当前阵容"，调度器可以随意排序。
    /// 排在后面时，同一帧里布出去的那一尊这一帧就能穿上装备；
    /// 排在前面时它会等到下一帧——而 `auto_advance` 只等 1 秒就开战，
    /// 那种"晚一帧"在 4 倍速下会变成"最后上场的那尊裸装进 BOSS 战"。
    Equip,
}

/// 战斗推进的时间尺度。
///
/// 逻辑帧是 60Hz（`combat.ron` 的 `tick_hz`），实时播放一局要十几秒。
/// 演示阶段用 4 倍速，让"看战斗"变成几秒钟的事；接入特效后应降到 1.0。
const PLAYBACK_SPEED: f32 = 4.0;

/// 已完成的战斗与战报缓冲。
///
/// 战报是 `docs/08 P2` 的验收线：「让失败可归因」。所以这里存的是**已翻译成人话**的行，
/// 不是 `BattleEvent` 原样——UI 层不该知道 `attacker: 27` 是谁。
#[derive(Resource, Default)]
pub struct BattleLog {
    /// 最近的若干行，新的在前。
    pub lines: VecDeque<String>,
    /// 已结算的场次。
    pub fights: u32,
    /// 玩家赢下的场次。
    pub wins: u32,
}

impl BattleLog {
    /// 最多保留的行数。再多屏幕放不下，也没有人会往上翻。
    pub const CAP: usize = 9;

    /// 追加一行，超出上限时丢弃最旧的。
    pub fn push(&mut self, line: impl Into<String>) {
        self.lines.push_front(line.into());
        while self.lines.len() > Self::CAP {
            self.lines.pop_back();
        }
    }
}

/// 当前这一场战斗。
#[derive(Resource)]
pub struct BattleSession {
    /// 规则层战斗实例。
    pub battle: Battle,
    /// 帧累加器：把渲染帧的零碎 delta 攒成逻辑帧。
    acc: f32,
    /// 敌方来源房间号（来自 `enemies.ron`），战报里要报出来。
    pub room: u8,
    /// 这一场的**全局波次号**（1 起），开战那一刻就记死。
    ///
    /// # 为什么要存，而不是结算时再算
    ///
    /// 战报的"第 N 波"原来读 `run.cleared_waves()`（= 已清波数），
    /// 而 `开始战斗` 那一行读 `run.wave_no()`（= 已清 + 1）。两者在**赢**的
    /// 那一场恰好相等，输了就差一 —— 于是幕二 BOSS 那一场，控制台写的是
    /// `开始战斗：第 18 波` / `战斗结果：[败] 第 17 波`，同一次战斗两个编号。
    ///
    /// 结算会推进游标（赢则 +1、输则不动），所以"结算时再算"永远要
    /// 分胜败两种情况各加一个数，而那个 if 就是第二个真源。
    /// 开战时算一次、存下来，两边读同一个值——这是唯一不会漂的口径。
    pub wave_no: usize,
    /// 敌方总战力，用于战报对比。
    pub enemy_pv: f32,
    /// 玩家总战力。
    pub player_pv: f32,
    /// 己方单位 id，**按 `Roster.gods` 的顺序**排列。
    ///
    /// 为什么单存一张表：单位牌要按"第几尊神"去查血量，而
    /// `begin_battle` 给玩家单位编号用的是 `下标 + 1` —— 那是个隐式约定，
    /// 一旦哪天改成全局递增（或混入敌人 id），这张牌会安静地显示错人的血。
    /// 存一份显式映射，代价是一个 `Vec<u32>`，换来的是"改编号不会错人"。
    pub player_ids: Vec<u32>,
}

impl BattleSession {
    /// 己方第 `slot` 尊（`Roster.gods` 的下标）的（血量比, 行动条比）。
    ///
    /// 行动条就是玩家眼里的"蓝条"：它是这个游戏里唯一一条"正在积累、
    /// 满了就出手"的资源。技能系统落地后如果引入真正的法力，
    /// 换的是这个函数的数据来源，调用方一行都不用改。
    #[must_use]
    pub fn player_bars(&self, slot: usize) -> Option<(f32, f32)> {
        let id = *self.player_ids.get(slot)?;
        let unit = self.battle.units.iter().find(|u| u.id == id)?;
        let hp = (unit.hp / unit.stats.max_hp.max(1e-6)).clamp(0.0, 1.0);
        // 行动条上限是 100（`tog-core::combat` 的出手阈值），不是 1.0。
        Some((hp, (unit.atb / 100.0).clamp(0.0, 1.0)))
    }
}

/// 开发期自动流转：结算页停 2.5 秒后自动回到整备。
///
/// 为什么需要它：体力恢复挂在「离开结算」上，而"结算页停留"必须有人按空格。
/// 没有这个开关，"打完一场 → 回整备 → 体力 +3 → 卡牌栏还在"这条闭环
/// 只能靠人手验证，截图（这个环境里唯一的眼睛）拍不到。
#[derive(Resource)]
struct AutoFlow(Timer);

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
        app.init_state::<AppState>()
            .add_sub_state::<TurnPhase>()
            .init_resource::<BattleLog>()
            .init_resource::<AutoFlow>()
            // 派生状态一律先于输入结算。这一行是全局唯一的顺序声明，
            // 各插件只负责把自己的系统放进正确的集合里。
            .configure_sets(
                Update,
                (SimSet::Derive, SimSet::Input, SimSet::Equip).chain(),
            )
            // `fill_gear` 必须在 `begin_battle` 之前：后者读装备只读一次，
            // 补在它后面等于这一场白补。两处都不用 `SimSet`——这里是 `OnEnter`，
            // 而 `SimSet` 只配在 `Update` 上。
            .add_systems(
                OnEnter(AppState::Battle),
                (crate::gear::fill_gear, begin_battle).chain(),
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
fn autostart_battle(mut next: ResMut<NextState<AppState>>) {
    if std::env::var("TOG_AUTOBATTLE").is_ok() {
        println!("▶ TOG_AUTOBATTLE：跳过整备，直接开战");
        next.set(AppState::Battle);
    }
}

/// 整备/结算阶段的按键：空格推进一个阶段。
fn flow_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    roster: Res<Roster>,
    pilot: Res<crate::pilot::Pilot>,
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
            if roster.gods.is_empty() {
                toast.warn("先把手里的人打到场上：点手牌，再点己方格");
                return;
            }
            next.set(AppState::Battle);
        }
        AppState::Reward => next.set(AppState::Ready),
        // 菜单里的空格归 `menu` 模块，那里有它自己的「新游戏」入口。
        // 这里若也开战，玩家在菜单上按一下空格就会掉进第 1 房——
        // 而那一房他还没决定要不要开。这正是加主菜单要修的那件事。
        AppState::Menu => {}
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
fn restart_run(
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
    let mut run = crate::run::build_run(&table.session.plan, &data.rules);
    // 重开一局必须重算神火上限：`build_run` 只照抄 `plan`，而棋手的修正
    // 是建局之后落的。少了这一行，第二局起上限会退回 5，而第一局是 6——
    // "只在第二局出现"的漏项，本项目已经栽过一次（重开没重置棋手）。
    table.pilot.apply_flame_max(&mut run, &data.config);
    table.session.run = run;
    // 背水每局一次：重置的是"这一局用过没有"，不是"这一局还剩几次"。
    // 漏掉这一行，第二局起就再也拿不到那次补满——而症状只在"第二局打输"时出现。
    table.session.rallied = false;

    // 模型要显式清：`Roster` 只是数据，画面上的 `GodRoot` 不会因为
    // "数组被清空"而消失。漏了这一步，新一局开局就是"空阵容 + 六个模型"。
    for entity in roots {
        commands.entity(entity).despawn();
    }
    table.roster.gods.clear();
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

/// `TOG_AUTOFLOW`：结算页停留 2.5 秒后自动回整备。
///
/// 与 `TOG_AUTOBATTLE`（跳过整备直接开战）配套，两条一起用就是一个
/// 无人值守的"整备 → 交战 → 结算 → 下一回合"循环，用来验证体力按回合恢复。
///
/// `TOG_AUTOPLAY`：整备页也自动开战。只有它能让一局**连着打完**——
/// 没有它，验证"9 波推进到 BOSS"就得人手按 9 次空格，而这个环境里没有手。
/// 结束态**不自动重开**：重开会把"打到第几波"刷掉，而那正是要观测的东西。
///
/// # 为什么要等自动布阵
/// 整备只等 1 秒，而 `auto_deploy` 每 0.6 秒布一张：不等就会"布到一半开打"，
/// 少上几尊。这个偏差会直接污染"自动布阵能不能通关"这个验收项——
/// 而那个验收项本来就是用来判断曲线松紧的。判据读 `auto_deploy_step` 一份，
/// 不在这里另写一套"还能不能布"的规则。
fn auto_advance(
    time: Res<Time>,
    state: Res<State<AppState>>,
    roster: Res<Roster>,
    hand: Res<crate::cards::Hand>,
    shape: Res<BoardShape>,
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
            AppState::Reward => AppState::Ready,
            _ => AppState::Battle,
        });
    }
}

/// 一尊己方单位的最终属性：**原型 → 战技切出 → 装备 → 觉醒 → 天赋**。
///
/// # 为什么收成一个函数
///
/// 五道乘区的先后决定了"谁先把谁抬高"，而顺序写错的症状只是数值偏一点——
/// 没人会在战报里发现。收成函数之后它才**可测**：`属性五道乘区一道都不许漏`
/// 直接调它，而不是启动一整个 Bevy 世界去打一场。
///
/// # 顺序为什么是这个顺序
///
/// - **战技切出在装备之前**：切的是*原型的属性*，不是装备的。反过来的话，
///   "每 3 击 ×1.6"会把玩家花体力买来的那件装备一起削一截，
///   而卡面上写的是"每 3 击"，没人会读出"顺便削弱装备"这层意思。
/// - **觉醒在装备之后**：等于"金身让你身上的每一件装备都更值钱"。
/// - **天赋在最后**：它的语义是"把你现在这套整体抬高 x%"。
///   放在前面会被装备与觉醒摊薄——银档是最先抽到的两张，
///   却变成越到后期越不值钱，而卡面上写着固定的 +10%。
///
/// 前四道都是"乘在同一个数上"，所以它们的先后在**数值上**可交换；
/// 真正会变的是将来某一道改成加法（例如"固定 +50 攻"）的时候。
/// 那时候顺序就是结论，而这个函数是唯一要改的地方。
///
/// # 为什么输入收成一个结构体
///
/// 九个参数排成一行时，"谁喂给哪一道"只能靠位置去数——而位置正是这段代码
/// 唯一会写错的地方（把 `awake_mult` 和 `carve_ratio` 换个位置，编译器不会报，
/// 只会安静地算出另一组数）。字段名把这件事说清，而且字段的**书写顺序**
/// 就是乘区顺序，读一遍等于读了一遍流程。
struct StatLayers<'a> {
    /// 战技：切谁、往哪个方向切。
    art: tog_core::Art,
    kind: tog_core::combat::DamageKind,
    /// 切出比例，来自 `factions.ron` 的 `arts.carve_ratio`。
    carve_ratio: f32,
    /// 装备：这一尊身上穿的那几件。
    standing: &'a [tog_core::gear::Standing],
    /// 是否觉醒（金身）。
    awake: bool,
    /// 觉醒倍率，来自单局进度（神火会影响它）。
    awake_mult: f32,
    /// 天赋：整场一份，逐尊共用。
    talent: &'a tog_config::pilot::TalentBonus,
    /// 是否前排。天赋里有只对前排生效的条目（`StatScope`）。
    is_front: bool,
}

fn layered_stats(base: tog_core::combat::Stats, l: &StatLayers<'_>) -> tog_core::combat::Stats {
    let stats = match l.art.carve(l.kind, l.carve_ratio) {
        Some(cut) => cut.apply(base),
        None => base,
    };
    let stats = tog_core::gear::apply_standing(stats, l.standing);
    let stats = if l.awake {
        tog_core::gear::awaken(stats, l.awake_mult)
    } else {
        stats
    };
    let mut stats = stats;
    l.talent.apply(&mut stats, l.is_front);
    stats
}

/// 整备期给检查面板用的属性预览。**必须与 [`begin_battle`] 走同一条链**——
/// 面板上显示的攻防血若与开战后真正装配出来的数不同，玩家会照着面板
/// 做决策，然后在战斗里得到一个说不通的结果。这属于"量的和玩的
/// 是两个游戏"，`docs/18` 记过三次同型偏差，不能再加第四次。
///
/// 唯一刻意的区别：这里不取 `god_pv`（那是逐人分摊后的战力），
/// 而是取**该原型的基准向量** `proto.stats(100)`。理由：尚未开战时，
/// 一尊神分到多少 PV 取决于最终阵容（人数、共鸣），面板若显示一个
/// 随别人上阵而跳动的数字，玩家没法比较两张牌。基准向量是配平锚点，
/// 稳定、可对照——卡面说"这是谁"，面板说"它裸体时什么形状"。
///
/// 装备 / 觉醒 / 天赋这三道照旧生效：它们是已经落到这尊神身上的、确定的东西。
#[must_use]
pub(crate) fn preview_stats(
    god: &GodEntry,
    data: &crate::data::GameData,
    shape: &crate::board::BoardShape,
    gear: &GearPool,
    session: &Session,
    pilot: &Pilot,
) -> Option<tog_core::combat::Stats> {
    let model = data.config.combat.prototype_model(god.proto)?;
    let standing = gear.white_for_god(god.id);
    let talent = pilot.talent_bonus(&data.config);
    let front_rows = shape.rows_per_side() / 2;
    Some(layered_stats(
        model.stats(100.0),
        &StatLayers {
            art: god.art,
            kind: model.kind(),
            carve_ratio: data.config.factions.arts.carve_ratio,
            standing: &standing,
            awake: god.awake,
            awake_mult: session.awake_mult,
            talent: &talent,
            is_front: god.row < front_rows,
        },
    ))
}

/// 整备 → 交战：把**单局推进给出的那一波**造成一场战斗。
///
/// **打法**：队伍战力 = `基准 × 平均倍率 × 余量（enemies.ron）`，
/// 按各自倍率与阵营共鸣分摊到个人；敌人取 `Session` 当前波次的 `enemy_pv`。
///
/// 这里曾经是"按战力挑一间 `need` 最接近的房"。那套打法有个致命后果：
/// 玩家变强，敌人跟着变强，于是永远势均力敌、永远不会输——
/// **"再打一场"和"刚才那场"是同一件事，也就没有"局"这个东西。**
fn begin_battle(
    mut commands: Commands,
    src: Sources,
    mut log: ResMut<BattleLog>,
    mut phase: ResMut<NextState<TurnPhase>>,
    mut next: ResMut<NextState<AppState>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // 拆开只读包：下面的读取路径因此一行不用改。
    // 这**不是第二份状态**——`Res` 是 Copy 的借用句柄，拆出来的每一项
    // 与 `src` 里的那一项指向同一个资源（见 `ctx.rs` 的说明）。
    let Sources {
        data,
        shape,
        session,
        roster,
        gear,
        pilot,
    } = src;

    // 空阵容不能开战。
    //
    // 这里必须把状态推回 `Ready`：`flow_hotkeys` 已经把状态切成 `Battle`，
    // 直接 `return` 会留下一个"在战斗状态里、但没有 BattleSession"的死局，
    // 空格按不出任何东西，玩家只能关窗口。
    if roster.gods.is_empty() {
        log.push("! 阵容为空：先点击手牌，再点己方格布阵");
        next.set(AppState::Ready);
        return;
    }

    let rules = &data.rules;
    // 逐人战力，**含阵营共鸣**。与整备面板上那个"我 XXX"共用 `run::god_pv`：
    // 两处各写一遍，迟早会变成"面板说优势、打起来是劣势"。
    let pvs = crate::run::god_pv(&roster, rules, &data.config);
    // 天赋的属性账，整场只算一次：它是十几个枚举的匹配，
    // 逐尊重算不慢，但"每尊各算一次"会让将来加一条带条件的属性加成
    // （比如按人数加）时，漏改某一种单位类型而不自知。
    let talent = pilot.talent_bonus(&data.config);
    // 前线的判据：**本方 row 0 靠河**（`BoardShape::seat` 把 row 0 摆在河岸），
    // 而 `pick_target` 取同列 row 最小者。两处合起来只有一个答案，
    // 所以"前排"= 前半场那几行，不是后半场。写反过一次，见 `StatScope` 的注释。
    let front_rows = shape.rows_per_side() / 2;
    // 战报/日志上那个"我方 N" = 逐人之和。与整备面板的 `run::team_pv`
    // 是同一个数（它就是逐人之和），这里不重新算一遍公式。
    let team_pv: f32 = pvs.iter().sum();

    // 该打哪一波由**单局推进**决定，不再按队伍战力挑"最接近的敌人"。
    //
    // 这一行是整个 Demo 的转折点。原来是 `min_by(|need - team_pv|)`：
    // 玩家变强，敌人跟着变强，于是永远势均力敌、永远不会输，也就永远没有"局"。
    // 改成按波次取之后，敌人的强度是**固定曲线**，玩家必须真的成长才能跟上——
    // "再打一场"终于和"刚才那场"不是同一件事。
    let Some(wave) = session.wave().copied() else {
        // 一局已结束却还进了战斗态：推去结束界面，不要留一个没有会话的死局。
        next.set(AppState::RunOver);
        return;
    };

    // 敌人走基准向量：PV 100 = 无原型的那一组属性。敌人没有"原型"这个概念，
    // 它是按房间数值生成的，给它套原型等于凭空给它性格。
    let model = PowerModel::from_rules(rules);
    let mut units = Vec::with_capacity(6 + 3);
    let mut player_ids = Vec::with_capacity(roster.gods.len());
    let last_local_row = shape.rows_per_side().saturating_sub(1);
    let last_col = shape.cols.saturating_sub(1);

    // 玩家：逐人战力由 `god_pv` 给出（等级倍率 × 阵营共鸣 / 人数）。
    // 集中度在这里变成"一个人打全场"。
    for (i, god) in roster.gods.iter().enumerate() {
        let pv = pvs[i];
        // 每尊神用自己的原型换算：**同一个 PV，不同的形状**。
        // 战士把 PV 摊成攻+血+防，法师全压在法强上——所以"6 尊神数值不同"
        // 不需要 6 套数值表，只需要 6 个原型向量。
        let Some(proto) = data.config.combat.prototype_model(god.proto) else {
            // 走到这里说明 `combat.ron` 与 `factions.ron` 对不上，而
            // `Config::validate` 本应拦住。运行期不 panic：此刻还没 spawn
            // 任何实体（敌人阵列在后面），退回整备是干净的一步。
            // 崩溃会把"少配一个原型"变成"窗口闪退"，而归因信息只剩一行 backtrace。
            let msg = format!("原型 {:?} 不在 combat.ron，本波中止", god.proto);
            log.push(format!("! {msg}"));
            println!("! {msg}");
            next.set(AppState::Ready);
            return;
        };
        // 装备在这一步一次性写进属性，**不进战斗循环**。
        // 整场不变的东西没有理由每帧重算；更重要的是这样 `combat::step` 里
        // 那些 `attacker.stats.atk_speed` 的读取一行都不用改，分流点保持只有一处。
        let standing = gear.white_for_god(god.id);
        // 五道乘区一次性算完，顺序见 `layered_stats` 的注释。
        let stats = layered_stats(
            proto.stats(pv),
            &StatLayers {
                art: god.art,
                kind: proto.kind(),
                carve_ratio: data.config.factions.arts.carve_ratio,
                standing: &standing,
                awake: god.awake,
                awake_mult: session.awake_mult,
                talent: &talent,
                is_front: god.row < front_rows,
            },
        );
        let unit_id = unit_id(PLAYER_ID_BASE, i);
        player_ids.push(unit_id);
        units.push(
            Unit::new(
                unit_id,
                Side::Player,
                god.level,
                stats,
                // 阵位的唯一真相在 `Roster`（`board.rs` 的 `ROSTER_SEATS`）里，
                // 这里不再维护第二张表——两张表迟早有一张忘记改，
                // 症状是"画面上站这儿、战斗里打那儿"，最难查的一类错。
                BoardPos::new(god.row.min(last_local_row), god.col.min(last_col)),
            )
            .with_damage_kind(proto.kind())
            // 五行取自这尊神所属的那一行。**查不到就是 `None`**，不是"随便给一行"：
            // 相克是一个新乘区，默认必须是 1.0，否则一份没配五行的旧数据
            // 会凭空多出一个 ×1.15 或 ×0.90 而没人知道它是哪来的。
            .with_element(data.config.factions.element_of(&god.pantheon.id))
            // 触发器交给单位自己推进：触发判定读的是"这个单位第几次出手"，
            // 天生属于单位，放在 `Battle` 里就得维护一张迟早会不同步的旁表。
            //
            // 战技排在装备之前：两者共用同一个计数器，下标 0 留给"这尊神自己的打法"，
            // 装备的触发器从 1 开始。战报与量具都按下标反查，
            // 混着排的话"这一下是哪来的"要翻两个来源。
            .with_gear({
                let mut t = vec![god.art.trigger()];
                t.extend(gear.triggers_for_god(god.id));
                t
            }),
        );
    }

    // 敌方：三只，等级由自身 PV 反查，保证"神威碾压"按等级判定而不是另造字段。
    // 用 `run.enemy_pv()` 而不是 `wave.enemy_pv`：重打时敌人有折扣（"神火庇佑"），
    // 而 `WaveSpec` 里那个是**设计强度**。取错了，重打会按原强度打，
    // 神火就白烧了——同一个数在三个地方（面板/装配/量具）必须同源。
    let enemy_pv = session.run.enemy_pv().unwrap_or(wave.enemy_pv) as f32;
    let per = enemy_pv / ENEMY_SEATS.len() as f32;
    // 整波共用一个五行：五行挂在**房**上（`enemies.ron`），不是挂在每只敌兵上。
    // 理由与 `EnemiesFile::room_element` 的注释同源——`enemies.ron` 里没有"这只敌兵"，
    // 它是按 `composition` 摊出来的一坨数值；编造个体性格比按房打标签更容易骗自己。
    let enemy_element = data.config.enemies.room_element(wave.room);
    let body = meshes.add(Cylinder::new(0.36, 1.3));
    let head = meshes.add(Sphere::new(0.28));
    // 敌方配色：低饱和的灰紫 + 暗红自发光。
    // 第一版用了亮酒红，结果和火行（0.82, 0.30, 0.24）在俯视下一眼分不出敌我——
    // 敌我识别的第一信号是**饱和度**，不是色相：己方全是饱和色，敌方一律去色。
    let body_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.17, 0.15, 0.18),
        // 自发光只做"暗红余烬"，不要真的发红：第一版给了 0.42，
        // 在 Bloom 下比火行的饱和红还亮，敌我识别彻底反了。
        emissive: LinearRgba::rgb(0.07, 0.008, 0.015),
        perceptual_roughness: 0.85,
        ..default()
    });
    let head_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.30, 0.28, 0.30),
        perceptual_roughness: 0.90,
        ..default()
    });

    for (j, (row, col)) in ENEMY_SEATS.iter().copied().enumerate() {
        let level = rules
            .level
            .level_for_mult(per / rules.base_stats.atk.max(1.0));
        units.push(
            Unit::new(
                unit_id(ENEMY_ID_BASE, j),
                Side::Enemy,
                level,
                model.stats(per),
                BoardPos::new(row.min(last_local_row), col.min(last_col)),
            )
            .with_element(enemy_element),
        );

        // 敌方阵列。为什么必须在画面上：顶栏写着"敌 722"而棋盘上一片空旷，
        // 玩家没有办法确认战斗真的发生了——数值可信度是 UI 的责任，不是日志的。
        //
        // 生成即行军：敌人不是"本来就在那儿"，是**打过来的**。
        // 从自家阵地走到河岸，和己方的推进同时发生，两边在河上会师。
        let base = shape.seat(Side::Enemy, row, col);
        let target = shape.march_target(Side::Enemy, row, col);
        commands
            .spawn((
                EnemyView,
                Transform::from_translation(base).with_scale(Vec3::splat(GOD_BASE_SCALE)),
                Visibility::default(),
                March(target),
            ))
            .with_children(|root| {
                // 不给敌方挂 `GodPart`：那是"质变发光"的锚点，
                // 敌人没有等级视觉，挂上去只会让 `apply_level_visuals` 每帧多遍历两个实体。
                root.spawn((
                    Mesh3d(body.clone()),
                    MeshMaterial3d(body_mat.clone()),
                    Transform::from_xyz(0.0, 0.65, 0.0),
                ));
                root.spawn((
                    Mesh3d(head.clone()),
                    MeshMaterial3d(head_mat.clone()),
                    Transform::from_xyz(0.0, 1.58, 0.0),
                ));
            });
    }

    log.push(format!(
        "> 房 {} {} · 第 {}/{} 波：我方 {:.0} 对敌 {:.0}",
        wave.room,
        wave.kind.name(),
        wave.index,
        wave.total,
        team_pv,
        enemy_pv
    ));
    // 战报里必须能看出"这局穿了装备"。不写这一行的话，穿与不穿的区别
    // 只剩血线上的几个百分点，玩家没法把它归因给装备——`docs/08 P2`
    // 要的是"让失败可归因"，这条同样适用于成功。
    if gear.total_worn() > 0 {
        let who: Vec<String> = roster
            .gods
            .iter()
            .map(|g| format!("{}:{}", g.name, gear.describe(g.id)))
            .filter(|s| !s.ends_with('—'))
            .collect();
        log.push(format!(
            "> 装备 {} 件 · {}",
            gear.total_worn(),
            who.join("  ")
        ));
    }
    println!(
        "开始战斗：第 {} 波（房 {}·{}）我方 {:.0} / 敌方 {:.0}",
        session.run.wave_no(),
        wave.room,
        wave.kind.name(),
        team_pv,
        enemy_pv
    );

    let battle = Battle::new(units, rules.battle);
    // 对账导出（`TOG_EXPORT_PARTY`）：**装配完成之后、开战之前**。
    //
    // 时点是这件事的全部：单位已经拿到最终属性与触发器，但血量还是满的、
    // 计数器还是零。晚一步（开战中）导出，量具读到的是一支已经挨过打、
    // 触发过几次的队伍——那正是"重放结果对不上"的经典来源。
    export_party(&battle, &roster, &wave, team_pv, enemy_pv, &mut log);

    commands.insert_resource(BattleSession {
        battle,
        acc: 0.0,
        room: wave.room,
        // 开战这一刻的波号。结算会推进游标，之后再算就对不上了——见字段文档。
        wave_no: session.run.wave_no(),
        enemy_pv,
        player_pv: team_pv,
        player_ids,
    });
    phase.set(TurnPhase::Running);
}

/// 把这一波的双方单位写成对账文件（`TOG_EXPORT_PARTY=<path>`）。
///
/// 开关没设时是一个 `Option` 的判空，比调用方写 `if` 少一处"两个出口各判一次"。
///
/// # 为什么失败只写日志、不中止
///
/// 导出是**旁路**：它服务于对账，不参与玩法。一个写不进去的路径（目录只读、
/// 磁盘满）不该让玩家输掉这一局——那会把"量具不能用"变成"游戏不能玩"。
/// 但也不能静默：不写战报就没人知道这次跑出来的结论没有对账文件支撑。
fn export_party(
    battle: &Battle,
    roster: &Roster,
    wave: &WaveSpec,
    team_pv: f32,
    enemy_pv: f32,
    log: &mut BattleLog,
) {
    let Some(path) = crate::flags::get().export_party.as_deref() else {
        return;
    };
    let units = battle
        .units
        .iter()
        .map(|unit| {
            let label = match unit.side {
                // 己方单位编号是 `1..=n`，与 `roster.gods` 的下标一一对应
                // （`unit_id` 是唯一构造点）。查不到就给编号，不编一个名字。
                Side::Player => unit
                    .id
                    .checked_sub(PLAYER_ID_BASE)
                    .and_then(|i| roster.gods.get(i as usize))
                    .map_or_else(|| format!("#{}", unit.id), |god| god.name.clone()),
                Side::Enemy => format!("敌兵{}", unit.id.saturating_sub(ENEMY_ID_BASE)),
            };
            UnitSnap::capture(label, unit)
        })
        .collect();
    let file = PartyFile {
        writer: format!("tog-game {}", env!("CARGO_PKG_VERSION")),
        room: wave.room,
        kind: wave.kind.name().to_string(),
        index: wave.index,
        total: wave.total,
        team_pv,
        enemy_pv,
        units,
    };
    match file.save(std::path::Path::new(path)) {
        Ok(()) => {
            let msg = format!(
                "对账导出：{path}（房 {}·{} 第 {}/{} 波 · 我方 {team_pv:.0} 对敌 {enemy_pv:.0}）",
                wave.room,
                wave.kind.name(),
                wave.index,
                wave.total
            );
            log.push(format!("> {msg}"));
            println!("{msg}");
        }
        Err(e) => {
            let msg = format!("! 对账导出失败：{e}");
            log.push(msg.clone());
            println!("{msg}");
        }
    }
}

/// 敌方阵位：`(相对行, 列)`，0 = 该方最前排（贴河）。
///
/// **列 2、5，不要用 3、4**。第一版让敌人正对己方（列 3、4），结果开战后
/// 双方前沿同时停在河岸，两排人马的 x 完全重合——48° 俯视下敌人被己方
/// 整排遮住，画面上只看得到一个灰点。错开一列之后两军是"咬合"的，
/// 谁在哪一格一眼能数清。侧翼两列同时也是对称的（8 列的中轴在 3.5）。
const ENEMY_SEATS: [(u8, u8); 3] = [(0, 2), (0, 5), (1, 3)];

/// 己方单位编号的基址。敌方从 [`ENEMY_ID_BASE`] 起，两段不重叠。
///
/// 中间留出的空档（7–99）不是随手取的：将来加召唤物、图腾一类的东西会插在这里，
/// 而不是在 1..=6 里挑一个空号——后者只要有人调了上阵人数就会撞。
const PLAYER_ID_BASE: u32 = 1;
const ENEMY_ID_BASE: u32 = 100;

/// 给第 `i` 个单位编号。
///
/// # 为什么不是 `unwrap_or(0)`
///
/// 原写法是 `u32::try_from(i).unwrap_or(0) + 1`。它在越界时**不报错**，
/// 而是把第 0 号当成默认值——于是第一尊和第 N 尊共用一个 id。
/// 症状不是崩溃，是"血条打错人"：`player_ids` 记录的是 id，
/// 战报里的"最重一击打在单位 1"会指向两个实体，而没有任何东西会报错。
///
/// `i` 的上界是棋盘几何上限（32，见 `rooms.ron` 的 `geometric_capacity`），
/// 所以这条 `expect` 在构造上永远不会触发。它留在这里是为了让"不可能"这件事
/// 有一个可执行的说法——真到了那一天，报错会直接指到这一行。
fn unit_id(base: u32, i: usize) -> u32 {
    base + u32::try_from(i).expect("单位编号超出 u32：棋盘几何上限只有 32")
}

/// 推进战斗。一个系统负责全部推进，保证确定性。
fn advance_battle(
    time: Res<Time>,
    data: Res<GameData>,
    mut session: ResMut<BattleSession>,
    mut phase: ResMut<NextState<TurnPhase>>,
) {
    let hz = data.rules.battle.tick_hz.max(1.0);
    let fixed = 1.0 / hz;
    session.acc += time.delta_secs() * PLAYBACK_SPEED;
    // 上限防掉帧后瞬间追帧：一帧最多补 4 个逻辑帧，否则一次卡顿会跳过整场
    let mut budget = 4;
    while session.acc >= fixed && budget > 0 {
        session.battle.step(fixed);
        session.acc -= fixed;
        budget -= 1;
        if session.battle.result.is_some() {
            break;
        }
    }
    if session.battle.result.is_some() {
        phase.set(TurnPhase::Resolved);
    }
}

/// 战斗出结果：写战报、推进单局、转入结算或结束。
fn settle_battle(
    battle: Res<BattleSession>,
    data: Res<GameData>,
    mut table: Table,
    mut next: ResMut<NextState<AppState>>,
) {
    let Some(result) = battle.battle.result else {
        return;
    };
    let won = battle.battle.player_won();
    let hp = battle.battle.hp_ratio(Side::Player) * 100.0;
    let secs = battle.battle.elapsed;

    table.log.fights += 1;
    if won {
        table.log.wins += 1;
    }

    let how = match result {
        BattleResult::Annihilation(side) => match side {
            Side::Player => "全歼敌方",
            Side::Enemy => "我方全灭",
        },
        BattleResult::Timeout(None) => "超时平局",
        BattleResult::Timeout(Some(_)) => "超时判血",
    };
    // 战报要能回答"我为什么输"：谁挨得最重，比一句"失败"有用
    let (victim, dmg) = heaviest_hit(&battle.battle.log);
    table.log.push(format!(
        "{} 房 {} · {} · {:.1}s · 血线 {:.0}% · 最重一击 {:.0} 打在单位 {}",
        // 不用 ✔ / ✖ / ▶：U+2714 这一类会被系统按彩色 emoji 渲染，
        // 一块蓝底白勾贴在深色面板上非常刺眼。ASCII 记号没有这个问题。
        if won { "[胜]" } else { "[败]" },
        battle.room,
        how,
        secs,
        hp,
        dmg,
        victim
    ));

    // 装备触发次数。条件效果的强度全靠"一局触发几次"，而这个数在战报里
    // 看不到的话，玩家只会觉得"这件装备好像有点用"——
    // 那和"它其实一次没触发"是两种完全不同的体验，长得却一模一样。
    //
    // 从下标 1 起算：下标 0 是这尊神自己的战技（见 `with_gear`），
    // 把它算进来，一件装备没穿上时也会报出一个漂亮的数字。**不是**四舍五入的偏差，
    // 是让"装备没生效"彻底没有观测面——这个 bug 就这样躲过了一整局实机。
    let procs: u32 = battle
        .battle
        .units
        .iter()
        .filter(|u| u.side == Side::Player)
        .map(|u| u.gear.fired_since(1))
        .sum();
    if procs > 0 {
        table.log.push(format!("> 装备触发 {procs} 次"));
    }

    // 金身也要留一笔。觉醒是这一局最重的正反馈，而它的表现只有一块金冠和
    // 一条四秒就消失的提示——不留进战报，玩家事后只能记得"好像闪过一下"。
    let awake = table.roster.book.awake_count();
    if awake > 0 {
        table.log.push(format!("> 金身 {awake} 尊"));
    }

    // ── 推进单局 ──
    //
    // 顺序不能反：先 settle 拿到新等级，再把等级写进阵容。
    // 反过来会让"这一波刚涨的等级"晚一波才生效，而玩家在战报上看到的是
    // 新等级、下一场打的却是旧数值——最难受的一类不一致。
    let step = table.session.run.settle(won);
    crate::run::apply_levels(&mut table.roster, &table.session, &data.rules);

    if step.faith_gained > 0 {
        let lv = table.session.run.level();
        // 倍率按**香火档位**查（那是配平量），加成只报"全队 +N 级"。
        // 拿加成去查 mult 会得到 2 级对应的 1.01，而实际英雄是十几级，玩家一对数就发现不对。
        let tier = table.session.run.faith_tier();
        let mut line = format!(
            "> 香火 +{} · 全队 +{lv} 级（档位 Lv{tier} ×{:.2}）",
            step.faith_gained,
            data.rules.level.mult(tier)
        );
        if step.leveled_up() {
            line.push_str(&format!(
                "（加成 +{} 级）",
                step.level_after - step.level_before
            ));
        }
        table.log.push(line);
    }
    if let Some(room) = step.room_cleared {
        table.log.push(format!("> 房 {room} 清空"));
        // 装备产出挂在**整房清空**上，与香火的整房奖励同一个时机。
        // 波次给会让"三波房"给三次、而"一波 BOSS"只给一次——
        // 那让"打长房"变成刷装备的最优解，与 `rooms.ron` 的房型设计无关。
        //
        // 房型决定给什么（`grants`），房号决定给哪一种材质（确定性掉落）。
        let kind = data
            .config
            .enemies
            .rooms
            .iter()
            .find(|r| r.room == room)
            .map(|r| r.kind.clone())
            .unwrap_or_default();
        let drops = crate::forge::grant_room_drops(room, &kind, &data, &mut table.forge);
        for line in drops {
            table.log.push(line);
        }
    }

    // 控制台也打一行。截图里看得到战报，但无头环境（`TOG_AUTOBATTLE` +
    // `TOG_AUTO_EQUIP` 的对照实验）里没有眼睛，只有 stdout——
    // "穿了装备的那场血线更高"这个结论必须能被 diff 出来。
    println!(
        "战斗结果：{} 第 {} 波 · {how} · 血线 {hp:.0}% · 装备触发 {procs} 次 · 香火 {} · 全队 +{} 级",
        if won { "[胜]" } else { "[败]" },
        // 读开战时存下的波号，不读 `cleared_waves()`：后者是"已清波数"，
        // 输的那一场会比实际小 1（结算不推进游标）。见 `BattleSession::wave_no`。
        battle.wave_no,
        table.session.run.faith(),
        table.session.run.level()
    );

    // ── 输了但还有神火：烧一点，退回本房第一波重打 ──
    //
    // 这一支**不能**走 Reward：结算页的全部内容都是"这一波换来了什么"，
    // 而输掉的这一波什么都换不来（香火 0、等级不动）。让玩家在读空战报的
    // 结算页上按一次空格，等于多收一次过路费。
    if step.retried {
        let room = battle.room;
        let left = step.flame_left;
        table.log.push(format!(
            "[败] 房 {room} · 神火 -1（剩 {left}）· 退回本房第 1 波"
        ));

        // 首次失败补满体力，每局一次。
        //
        // 这不是"安慰奖"，是**翻盘手段**：重打若只是重复挨同一顿打，
        // 神火就只是把死亡延后了 3 次。补满的那一次让玩家能真的改阵容
        // （多买 3 张、多合一次），"我上次输在哪"才有机会被推翻。
        //
        // 只给一次同样重要：给两次就变成"故意输换体力"的最优解——
        // 输一波 = 少一波香火，但那一波本来也打不赢，于是刷体力永远划算。
        let had_rally = table.session.rallied;
        if !had_rally {
            table.session.rallied = true;
        }
        let r = crate::cards::start_round(
            &mut table.stamina,
            &mut table.pilot,
            &mut table.shop,
            table.pool.cards(),
            &table.roster,
            &data.config,
            !had_rally,
        );

        if r.refilled {
            table.toast.warn(format!(
                "背水：体力补满（本局仅此一次）· 神火 -1（剩 {left}）"
            ));
        } else if r.gained > 0 {
            table.toast.warn(format!(
                "神火 -1（剩 {left}）· 体力 +{} · 退回房 {room} 第 1 波",
                r.gained
            ));
        } else {
            table
                .toast
                .warn(format!("神火 -1（剩 {left}）· 退回房 {room} 第 1 波重打"));
        }
        println!(
            "重打{}：房 {room} 第 1 波 · 神火剩 {left} · 体力 {} / {} · 香火 {} · 全队 +{} 级",
            // 背水那一次必须标出来：自动跑时体力本来就常满，
            // "12 / 12"在两次重打里长得一模一样，而"那一次是补满，之后只 +3"
            // 正是这条规则的核心。不标，验证就只能靠读代码。
            if r.refilled {
                "（背水·体力补满）"
            } else {
                ""
            },
            table.stamina.current,
            table.stamina.max,
            table.session.run.faith(),
            table.session.run.level()
        );
        next.set(AppState::Ready);
        return;
    }

    match step.outcome {
        Outcome::Playing => next.set(AppState::Reward),
        Outcome::Cleared | Outcome::Defeated => {
            table.log.push(match step.outcome {
                // 文案不能写"幕一全清"：装配改成三幕之后，这一行会在
                // 打完房 15 BOSS 时出现，而它当时的意思已经不是幕一了。
                // 写死幕数的地方每加一幕都要改一次，这次干脆不写。
                Outcome::Cleared => "=== 通关：三幕全清 ===".to_string(),
                _ => format!(
                    "=== 止步：第 {} 波（房 {}）· 按 R 重开 ===",
                    battle.wave_no, battle.room
                ),
            });
            println!(
                "一局结束：{}",
                match step.outcome {
                    Outcome::Cleared => "通关",
                    _ => "止步",
                }
            );
            next.set(AppState::RunOver);
        }
    }
}

/// 战报里挑出最重的一击。返回 `(受击单位 id, 伤害)`。
fn heaviest_hit(events: &[BattleEvent]) -> (u32, f32) {
    let mut best = (0u32, 0.0f32);
    for e in events {
        if let BattleEvent::Attack { target, damage, .. } = e
            && *damage > best.1
        {
            best = (*target, *damage);
        }
    }
    best
}

/// 敌方模型标记。战斗结束就清掉，避免上一场的敌人留在棋盘上。
#[derive(Component)]
struct EnemyView;

/// 离开战斗时把会话与敌方阵列一起清掉。
///
/// 只删资源不删实体会留下"幽灵敌人"：下一场开始时它们还杵在那儿，
/// 玩家会以为敌人数量在累加。实体和状态必须同生同灭。
fn cleanup_battle(mut commands: Commands, enemies: Query<Entity, With<EnemyView>>) {
    for entity in &enemies {
        commands.entity(entity).despawn();
    }
    commands.remove_resource::<BattleSession>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use tog_config::pilot::{StatKind, StatScope, TalentBonus, TalentEffect};

    fn base(atk: f32) -> tog_core::combat::Stats {
        tog_core::combat::Stats {
            atk,
            mag: 100.0,
            max_hp: 1000.0,
            def: 100.0,
            res: 100.0,
            atk_speed: 1.0,
            crit_rate: 0.0,
            crit_dmg: 1.5,
            pen: 0.0,
        }
    }

    fn atk_talent(pct: i16, scope: StatScope) -> TalentBonus {
        let mut b = TalentBonus::default();
        b.add(TalentEffect::Stats {
            scope,
            stat: StatKind::Atk,
            pct,
        });
        b
    }

    /// 五道乘区一道都不许漏，且天赋的两个前后排分支都要真的落地。
    ///
    /// `carve_ratio = 0.0` 让战技切出成为恒等（切出比例乘 0），
    /// 于是这条测的只是"装备 + 觉醒 + 天赋三层叠起来等于逐层相乘"，
    /// 而不是某个战技的定价——那是 `tog-core` 的事。
    #[test]
    fn 属性五道乘区一道都不许漏() {
        use tog_core::Art;
        use tog_core::combat::DamageKind;
        use tog_core::gear::{GearStat, Standing};

        let gear = [Standing::new(GearStat::Atk, 0.50)]; // +50%
        let awake_mult = 2.0; // ×2
        let talent = atk_talent(20, StatScope::All); // +20%

        let s = layered_stats(
            base(100.0),
            &StatLayers {
                art: Art::Cleave,
                kind: DamageKind::Physical,
                carve_ratio: 0.0,
                standing: &gear,
                awake: true,
                awake_mult,
                talent: &talent,
                is_front: true,
            },
        );
        // 100 × 1.5 × 2 × 1.2 = 360
        assert!(
            (s.atk - 360.0).abs() < 1e-3,
            "三层应当逐层相乘，实得 {}",
            s.atk
        );
        // 没有战技切出时，别的腿只被觉醒碰（×2），不该被天赋的 ATK 载重影响。
        assert!((s.mag - 200.0).abs() < 1e-3, "天赋的 ATK 不该串到 MAG");
    }

    /// 单位编号两段不重叠。
    ///
    /// 这条钉的是 `unwrap_or(0)` 的老毛病：越界时它把编号变成 1 / 100，
    /// 于是两尊单位共用一个 id——`player_ids` 里记的是 id，战报里
    /// "最重一击打在单位 102"会指向两个实体，而**没有任何东西会报错**。
    /// 现在编号由 `unit_id` 一处给出，己方落在 `1..100`、敌方从 100 起。
    #[test]
    fn 单位编号两段不重叠() {
        // 32 = 棋盘几何上限（`rooms.ron` 的 rows/2 × cols）。
        let player: Vec<u32> = (0..32).map(|i| unit_id(PLAYER_ID_BASE, i)).collect();
        let enemy: Vec<u32> = (0..32).map(|i| unit_id(ENEMY_ID_BASE, i)).collect();

        assert_eq!(player.first(), Some(&1), "己方从 1 号起");
        assert_eq!(player.last(), Some(&32));
        assert_eq!(enemy.first(), Some(&100), "敌方从 100 号起");
        assert!(
            player.iter().all(|id| *id < ENEMY_ID_BASE),
            "己方编号不许侵进敌方的段"
        );

        let mut all = player;
        all.extend(enemy);
        let uniq: std::collections::BTreeSet<u32> = all.iter().copied().collect();
        assert_eq!(uniq.len(), all.len(), "编号必须唯一：撞号的表现是血条错人");
    }

    /// 天赋的前后排分支：同一份账，前排吃到、后排吃不到。
    ///
    /// 这条钉的是 `is_front` 的传参有没有接反——接反的症状是
    /// 「先锋」加给了后排，而所有数值都对、日志也正常。
    #[test]
    fn 天赋的前后排由阵位决定() {
        use tog_core::Art;
        use tog_core::combat::DamageKind;

        let talent = atk_talent(20, StatScope::Front);
        // 两份只差 `is_front` 一个字段——这正是这条测试要的：
        // 除阵位之外一切都相同，差异只能来自阵位。
        let plain = |is_front| StatLayers {
            art: Art::Cleave,
            kind: DamageKind::Physical,
            carve_ratio: 0.0,
            standing: &[],
            awake: false,
            awake_mult: 1.0,
            talent: &talent,
            is_front,
        };
        let front = layered_stats(base(100.0), &plain(true));
        let back = layered_stats(base(100.0), &plain(false));
        assert!((front.atk - 120.0).abs() < 1e-3, "前排应 +20%");
        assert!((back.atk - 100.0).abs() < 1e-3, "后排不该 +20%");
    }
}
