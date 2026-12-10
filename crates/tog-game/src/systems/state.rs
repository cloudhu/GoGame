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
use tog_core::combat::{Battle, BattleEvent, BattleResult, BoardPos, Side, Unit};
use tog_core::run::{Outcome, WaveSpec};

use crate::components::god::{GodRoot, March};
use crate::ctx::{Sources, Table};
use crate::data::GameData;
use crate::gear::GearPool;
use crate::pilot::Pilot;
use crate::resources::board::{BoardShape, GodEntry, Roster};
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
    /// 序章：逐字播放第一局的故事背景，播完按任意键才开局。
    ///
    /// 与 `TurnPhase::Intro` 不是一回事：那个是"战斗第一帧还没跑"，
    /// 这个是"这一局还没开始"。放在 `AppState` 是为了让整备系统在这一段
    /// 一个都不跑——盖浮层的话 `auto_deploy` 会在字幕背后把人布上去。
    Intro,
    /// 整备：看棋盘、调等级、选神。
    Ready,
    /// 交战：跑真实战斗。
    Battle,
    /// 结算：展示战果，等待确认。
    Reward,
    /// 地图：这一房打完了，选下一条路。
    ///
    /// # 为什么它必须是一个独立状态而不是"结算页上的一个按钮"
    ///
    /// 地图要决定的是**下一段波次装什么**（[`crate::route`]），而它同时要
    /// 关掉整备期的全部系统：在图上按 `F` 不该开始铸件，棋盘上的格子也不该
    /// 还能布阵——那会把"我还在选路"变成"我已经在整备了"。
    /// 状态机是唯一能让这件事在系统层面成立的东西，与加主菜单同一条理由。
    Map,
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
    /// 规则状态 → 界面投影：**所有写规则的系统都跑完之后**才执行的收尾。
    ///
    /// 手牌与货架的实体同步、卡面板文本、描边高光都在这里。它们读的是
    /// `Hand` / `Shop` / `Roster` 的**本帧终值**，因此必须排在 `Input` 之后；
    /// 排在前面也不崩，只是永远慢一帧——而"买了一张牌，牌下一帧才出现"
    /// 正是这条顺序没被声明时的症状。曾经这四个系统不在任何集里，
    /// 顺序由注册顺序碰巧决定（见 `docs/37`）。
    Project,
}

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
        self.bars_of(id)
    }

    /// 任意单位的（血量比, 行动条比），不分敌我。
    ///
    /// 敌方 HUD 必须走这一条，而不是在 `unit_plate` 里自己再除一次——
    /// 两处各写一遍除法，会出现"我方血条按自身上限归一见底、敌方按别的口径"
    /// 这种只在残血时才看得出的偏差，而那时玩家已经在下判断了。
    #[must_use]
    pub fn bars_of(&self, unit_id: u32) -> Option<(f32, f32)> {
        let unit = self.battle.units.iter().find(|u| u.id == unit_id)?;
        let hp = (unit.hp / unit.stats.max_hp.max(1e-6)).clamp(0.0, 1.0);
        // 行动条上限是 100（`tog-core::combat` 的出手阈值），不是 1.0。
        Some((hp, (unit.atb / 100.0).clamp(0.0, 1.0)))
    }

    /// 己方第 `slot` 尊（`Roster.gods` 的下标）在本波是否已经阵亡。
    ///
    /// # 为什么要有这一条
    /// 阵亡之后这块头顶牌不该继续挂在半空：模型已经倒下、化掉、隐藏，
    /// 牌却还在原地显示 0 血——玩家看到的是"一具尸体还在被读取"，
    /// 而规则层早就把它从选靶与出手里剔掉了。
    ///
    /// 查不到单位时返回 `false`（没上阵 ≠ 阵亡）：整备期与"刚布阵还没开战"
    /// 都会走这条路，把它们当成阵亡会让牌一闪一闪。
    #[must_use]
    pub fn player_down(&self, slot: usize) -> bool {
        self.player_ids
            .get(slot)
            .and_then(|id| self.battle.units.iter().find(|u| u.id == *id))
            .is_some_and(|u| !u.alive)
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
fn autostart_battle(mut next: ResMut<NextState<AppState>>) {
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
fn after_reward(session: Option<&Session>) -> AppState {
    match session {
        Some(s) if s.run.current().is_some() => AppState::Ready,
        _ => AppState::Map,
    }
}

/// 整备/结算阶段的按键：空格推进一个阶段。
fn flow_hotkeys(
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
            if roster.gods.is_empty() {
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
fn auto_advance(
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
#[allow(clippy::too_many_arguments)]
fn begin_battle(
    mut commands: Commands,
    src: Sources,
    mut log: ResMut<BattleLog>,
    mut phase: ResMut<NextState<TurnPhase>>,
    mut next: ResMut<NextState<AppState>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    enemy: Res<crate::enemy_preview::EnemyPreview>,
    enemies: Query<(Entity, &crate::components::enemy::EnemyMarker)>,
    mut sfx: ResMut<crate::sfx::SfxQueue>,
) {
    // 开战鼓点。放在 `begin_battle` 而不是 `click_battle`：空格键与
    // 自动路径也走这里，放在按钮上会让"键盘开战"没有声音——
    // 而这类"某个入口少一段反馈"的分叉，正是把音效钉在入口上会得到的。
    sfx.push(crate::sfx::Sfx::BattleStart);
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

    // 敌方不再在这里另算：整备期生成的 `EnemyPreview` 是唯一真源，
    // 玩家在面板上读到的和战斗里挨打的是同一组数字。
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
        // 伤害腿：原型给默认值，逐人的 `damage` 覆盖优先。
        // 真伤是"拳脚与内伤"四个人的身份（武松/李逵/燕青/焦挺），
        // 不写在原型上——写上去会让整行二十多尊一起变真伤。
        // 定位与伤害覆盖是配置身份，按名字回查一次（`run::god_def`）。
        // 不把它们塞进 `GodEntry`：那会让十几处与本机制无关的测试夹具一起改。
        let def = crate::run::god_def(&data.config, &god.name);
        let kind = def
            .and_then(|g| g.damage)
            .map_or_else(|| proto.kind(), |d| d.to_kind());
        let stats = layered_stats(
            proto.stats(pv),
            &StatLayers {
                art: god.art,
                kind,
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
        // 射程来自原型：战士/坦克/刺客贴脸，游侠/法师隔排。
        // 这是"坦克顶前排、远程缩后排"能成立的前提——没有它，站位只是画面上的摆放。
        let range = data
            .config
            .combat
            .prototype(god.proto)
            .map_or(0, |p| p.range);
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
            .with_damage_kind(kind)
            // 功能定位：只改选靶偏好（主将收割、法师打最密列），不改数值。
            // `Some(..)` 而不是 `None`：这是配置给的战术身份，不是可选装饰。
            .with_func(def.map(|g| g.func.to_func()))
            // 词条：本命 + Lv100 的相生第二槽（见 `run::god_tags`）。
            .with_tags(crate::run::god_tags(god, rules, &data.config))
            // 五行取自这尊神所属的那一行。**查不到就是 `None`**，不是"随便给一行"：
            // 相克是一个新乘区，默认必须是 1.0，否则一份没配五行的旧数据
            // 会凭空多出一个 ×1.15 或 ×0.90 而没人知道它是哪来的。
            .with_element(data.config.factions.element_of(&god.pantheon.id))
            .with_range(range)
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

    // 敌方：直接搬整备期生成的预览。属性、等级、阵位、id 全来自同一份
    // `EnemyUnit`——这一段不再有任何公式，有公式就会和玩家读到的面板漂移。
    let enemy_pv = enemy.total_pv;
    for unit in &enemy.units {
        units.push(unit.to_battle_unit());
    }

    // 敌方模型：整备期已经站在敌方半场（没有 March），开战时下达行军令；
    // `TOG_AUTOBATTLE` 跳过整备时没有模型，则现生成一批带 March 的。
    // 两条路径共用同一个生成函数，起点就不会出现两套坐标。
    if enemies.is_empty() {
        crate::ui::enemy_view::spawn_enemy_views(
            &mut commands,
            &mut meshes,
            &mut materials,
            &enemy,
            &shape,
            true,
        );
    } else {
        for (entity, marker) in &enemies {
            if let Some(unit) = enemy.find(marker.0) {
                // 开战不额外推一格：位置来自规则层纵深（`front_seat`），
                // 规则层会在够不着时自己推进并把 `Advance` 写进战报。
                commands.entity(entity).insert(March(shape.front_seat(
                    tog_core::combat::Unit::front_of(Side::Enemy, unit.row),
                    unit.col,
                )));
            }
        }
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

    // 开战连携必须走 `open_battle`：直接 `Battle::new` 会让"实机有连携、
    // 量具没有"成为默认状态，而那意味着所有基线都在量一个不存在的游戏。
    let battle = tog_core::synergy::open_battle(units, rules.battle, &rules.synergy);
    // 把连携链写进战报首行。玩家看到的不是"属性 +3%"这种无量纲数字，
    // 而是"哪几条词条串起来了"——这是他下一局要复盘的东西。
    let mut chain: Vec<&str> = Vec::new();
    let mut hops = 0usize;
    for e in &battle.log {
        if let tog_core::BattleEvent::Synergy { tag, depth, .. } = e {
            hops += 1;
            if *depth == 0 && !chain.contains(&tag.name()) {
                chain.push(tag.name());
            }
        }
    }
    if hops > 0 {
        log.push(format!("> 共鸣 {} · 共 {hops} 跳", chain.join("→")));
        println!("共鸣：{}（{hops} 跳）", chain.join("→"));
    }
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
pub(crate) const ENEMY_SEATS: [(u8, u8); 3] = [(0, 2), (0, 5), (1, 3)];

/// 己方单位编号的基址。敌方从 [`ENEMY_ID_BASE`] 起，两段不重叠。
///
/// 中间留出的空档（7–99）不是随手取的：将来加召唤物、图腾一类的东西会插在这里，
/// 而不是在 1..=6 里挑一个空号——后者只要有人调了上阵人数就会撞。
const PLAYER_ID_BASE: u32 = 1;
pub(crate) const ENEMY_ID_BASE: u32 = 100;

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
    settings: Res<crate::settings::Settings>,
    mut session: ResMut<BattleSession>,
    mut phase: ResMut<NextState<TurnPhase>>,
) {
    let hz = data.rules.battle.tick_hz.max(1.0);
    let fixed = 1.0 / hz;
    // 倍速来自常规设置（默认 4.0，与旧常量同值）。
    // 它只改"一帧喂进去多少逻辑时间"，**不改逻辑帧长**——
    // 战斗结果因此与倍速无关，1× 和 4× 打出来的是同一场。
    session.acc += time.delta_secs() * settings.speed;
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

/// 战斗出结果：扣血、写战报、推进单局、写结算单、转入结算/地图/结局。
///
/// # 三个出口，判据各不相同
///
/// | 出口 | 判据 | 屏 |
/// |---|---|---|
/// | `Ready`（重打） | `Step::retried` | 无（直接回整备） |
/// | `Reward` | 赢了且地图后面还有位次 | 战果结算 |
/// | `RunOver` | 血尽 / 路线走完 | 结局结算 |
///
/// **重打不进结算屏**：那一波什么都没换来，让玩家在空账单上按一次空格
/// 等于多收一次过路费。但重打**要写结算单**——血量与神火是"我还能输几次"
/// 的唯一观测面。
fn settle_battle(
    battle: Res<BattleSession>,
    data: Res<GameData>,
    mut table: Table,
    mut settlement: ResMut<crate::settle::Settlement>,
    mut next: ResMut<NextState<AppState>>,
) {
    let Some(result) = battle.battle.result else {
        return;
    };
    let won = battle.battle.player_won();
    let hp = battle.battle.hp_ratio(Side::Player) * 100.0;
    let secs = battle.battle.elapsed;
    // 烧火之前先记一笔：`settle_loss` 只在有火时才烧，
    // 于是"神火 -1"这句话到底成不成立，只能拿结算前后的差去问。
    let flame_before = table.session.run.flame();
    // 这一场的结算单，边算边往里塞。攒在本地而不是直接写资源：
    // 出口有三条（重打 / 战果 / 结局），三条的标题与提示语各不相同，
    // 而明细是同一份——先攒、后按出口补齐另外三样，才不会写出
    // "重打的标题配着战果的明细"那种中间态。
    let mut rows: Vec<String> = Vec::new();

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

    // 走位次数。射程上线后"这一场冲了几步"是一个真实发生的机制，
    // 不留数字的话它只会表现为"输出好像低了一点"——而那个症状
    // 与"这一波敌人更肉"完全无法区分。
    let steps = battle
        .battle
        .log
        .iter()
        .filter(|e| matches!(e, tog_core::combat::BattleEvent::Advance { .. }))
        .count();
    if steps > 0 {
        table.log.push(format!("> 走位 {steps} 次"));
    }

    // 阵亡数。规则层每波从 `Roster` 重建单位（等级/觉醒/装备/词条全保留），
    // 所以"死了"只属于这一场。但这句话必须写在玩家看得见的地方：
    // 下一波英雄满血站回阵位时，没有这一行，玩家只会怀疑是"复活 bug"。
    let down = battle
        .battle
        .units
        .iter()
        .filter(|u| u.side == Side::Player && !u.alive)
        .count();
    if down > 0 {
        table.log.push(format!(
            "> 阵亡 {down} 尊 · 下一波满血复活（等级/装备/词条保留）"
        ));
    }

    // 元素反应。三种分开数：爆发/蒸发是进攻成果，滋生是续航，混成一个数字
    // 会让玩家读到"发生了 7 次反应"却不知道自己赢在哪。
    //
    // 只数**我方出手引出的**反应：敌人之间也会反应，而那与"我的队伍配得怎样"
    // 无关，混进来会让玩家把一场惨败里的敌方内战读成自己的战绩。
    let mut burst = 0usize;
    let mut vapor = 0usize;
    let mut nurture = 0usize;
    for e in &battle.battle.log {
        if let tog_core::combat::BattleEvent::Reaction { side, kind, .. } = e
            && *side == Side::Player
        {
            match kind {
                tog_core::combat::ReactionKind::Burst => burst += 1,
                tog_core::combat::ReactionKind::Vaporize => vapor += 1,
                tog_core::combat::ReactionKind::Nurture => nurture += 1,
                tog_core::combat::ReactionKind::Attach => {}
            }
        }
    }
    if burst + vapor + nurture > 0 {
        table.log.push(format!(
            "> 五行反应：爆发 {burst} · 蒸发 {vapor} · 滋生 {nurture}"
        ));
    }

    // 金身也要留一笔。觉醒是这一局最重的正反馈，而它的表现只有一块金冠和
    // 一条四秒就消失的提示——不留进战报，玩家事后只能记得"好像闪过一下"。
    let awake = table.roster.book.awake_count();
    if awake > 0 {
        table.log.push(format!("> 金身 {awake} 尊"));
    }
    if procs > 0 || awake > 0 || steps > 0 || burst + vapor + nurture > 0 {
        // 这两样写在结算单的同一行：它们都是"这一场我的装备/觉醒有没有在工作"，
        // 分两行会让单子长到玩家不再读第三行。
        let mut parts: Vec<String> = Vec::new();
        if procs > 0 {
            parts.push(format!("装备触发 {procs} 次"));
        }
        if awake > 0 {
            parts.push(format!("金身 {awake} 尊"));
        }
        if steps > 0 {
            parts.push(format!("走位 {steps} 步"));
        }
        // 反应单独一项：它回答的是"我的五行配得对不对"，与前两项不是同一类事。
        let reactions = burst + vapor + nurture;
        if reactions > 0 {
            parts.push(format!("五行反应 {reactions} 次"));
        }
        rows.push(format!("发威　{}", parts.join(" · ")));
    }
    if down > 0 {
        // 与"发威"分开一行：那是收获，这是代价，混在一行会让玩家
        // 把"阵亡 3 尊"读成"这波赚了 3 尊"。
        rows.push(format!("阵亡　{down} 尊 · 下一波满血复活"));
    }

    // ── 挨打先记账 ──
    //
    // 顺序不能反：`settle` 的第一件事就是看 `Run::life`——血尽是止步的唯一判据。
    // 先 settle 再扣血的话，"把血打光的那一场"会先被判成"还能打"，
    // 于是玩家会拿到一次回整备的机会，而血条已经是 0。
    //
    // 伤害量取决于**敌方剩多少血**：被压着打（敌人几乎满血）最重，
    // 险败（敌人也只剩一口气）最轻。两个数写在 `rooms.ron` 的 `life` 段。
    if !won {
        let foe_hp = battle.battle.hp_ratio(Side::Enemy);
        let dmg = data.config.rooms.life.damage_for(foe_hp);
        let applied = table.session.run.hurt(dmg);
        if applied > 0 {
            let line = format!(
                "受创　-{applied} · 棋手血 {}/{}",
                table.session.run.life(),
                table.session.run.life_max()
            );
            table.log.push(format!("> {line}"));
            rows.push(line);
        }
    }

    // ── 推进单局 ──
    //
    // 顺序不能反：先 settle 拿到新等级，再把等级写进阵容。
    // 反过来会让"这一波刚涨的等级"晚一波才生效，而玩家在战报上看到的是
    // 新等级、下一场打的却是旧数值——最难受的一类不一致。
    let step = table.session.run.settle(won);
    crate::run::apply_levels(&mut table.roster, &table.session, &data.rules);

    // 把"下一回合是第几回合"记下来，**就在这一刻**。
    //
    // 为什么必须在这里写：`battle.wave_no` 是开战那一刻记死的波次（见该字段的
    // 注释），+1 就是刚推进到的回合；而 `BattleSession` 会在 `OnExit(Battle)`
    // 被 `cleanup_battle` 删掉，发经验的地方却在 `OnExit(Reward)`——晚了一步。
    // 也不能改读 `Run::wave_no()`：清完房、下一房还没装进来的那一帧，
    // 它被 `min(len)` 钳在最后一波上，过地图的那一回合会静默少发一次经验。
    //
    // 输了（`retried`）写 `None`：重打的是同一波，发经验会让"故意输"变成最优解。
    table.session.round_no = if step.retried {
        None
    } else {
        u8::try_from(battle.wave_no + 1).ok()
    };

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
        // 结算单只报玩家能对账的两个数：香火进账、全队涨了几级。
        // 档位倍率是配平信息，留给战报那一行——它在这张单子上没有决策价值。
        rows.push(format!(
            "收获　香火 +{} · 全队 +{} 级",
            step.faith_gained, step.level_after
        ));
    }
    if let Some(room) = step.room_cleared {
        table.log.push(format!("> 房 {room} 清空"));
        rows.push(format!("房 {room} 清空"));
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
            // 掉落的行自带 "> "（战报的缩进记号）。结算单是一块面板，
            // 把那个记号带上去会让每一行都像是引用——去掉的是记号，不是内容。
            rows.push(line.trim_start_matches("> ").to_string());
            table.log.push(line);
        }
    }

    // 控制台也打一行。截图里看得到战报，但无头环境（`TOG_AUTOBATTLE` +
    // `TOG_AUTO_EQUIP` 的对照实验）里没有眼睛，只有 stdout——
    // "穿了装备的那场血线更高"这个结论必须能被 diff 出来。
    println!(
        "战斗结果：{} 第 {} 波 · {how} · 血线 {hp:.0}% · 装备触发 {procs} 次 · 走位 {steps} 步 · 香火 {} · 全队 +{} 级",
        if won { "[胜]" } else { "[败]" },
        // 读开战时存下的波号，不读 `cleared_waves()`：后者是"已清波数"，
        // 输的那一场会比实际小 1（结算不推进游标）。见 `BattleSession::wave_no`。
        battle.wave_no,
        table.session.run.faith(),
        table.session.run.level()
    );

    // ── 输了：扣血、烧火（有火才有折扣）、退回本房第一波重打 ──
    //
    // 这一支**不能**走 Reward：结算页的全部内容都是"这一波换来了什么"，
    // 而输掉的这一波什么都换不来（香火 0、等级不动）。让玩家在读空战报的
    // 结算页上按一次空格，等于多收一次过路费。
    //
    // 但**仍然要写一张结算单**：血扣了多少、还剩多少，是玩家唯一能在屏幕上
    // 确认"我还能输几次"的地方。写在结算单上而不是只在战报里滚过去，
    // 是因为它决定下一步该谨慎还是该拼。
    if step.retried {
        let room = battle.room;
        let left = step.flame_left;
        // 有没有真的烧掉一点火：血是命、火是折扣，两笔代价必须分开报，
        // 否则"这局已经没火了"会被写成"神火 -1"——而屏幕上那一排圈明明全空。
        let burned = flame_before > step.flame_left;
        table.log.push(if burned {
            format!("[败] 房 {room} · 神火 -1（剩 {left}）· 退回本房第 1 波")
        } else {
            format!("[败] 房 {room} · 无神火可烧（无折扣）· 退回本房第 1 波")
        });
        rows.push(if burned {
            format!("代价　神火 -1（剩 {left}）· 退回房 {room} 第 1 波")
        } else {
            format!("代价　神火已尽（无折扣）· 退回房 {room} 第 1 波")
        });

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
            // `Retry`：背水重打的是**同一波**，体力照给、货架照换，
            // 但自然经验不重复发。否则"故意输"就是刷经验的最优解——
            // 输一波少一波香火，而那一波本来也打不赢，于是刷经验永远划算。
            //
            // 补满体力只给首次失败那一次（`!had_rally`）：给两次同样会
            // 变成"故意输换体力"。
            crate::cards::RoundOpen::Retry { refill: !had_rally },
        );

        // 三句提示合成一句：`burned` 决定"神火 -1"还是"无火可烧"，
        // 背水与体力补给各自挂尾巴。分开三分支写会把这条区别埋进三个地方。
        let cost = if burned {
            format!("神火 -1（剩 {left}）")
        } else {
            "神火已尽（无折扣）".to_string()
        };
        if r.refilled {
            table
                .toast
                .warn(format!("背水：体力补满（本局仅此一次）· {cost}"));
        } else if r.gained > 0 {
            table.toast.warn(format!(
                "{cost} · 体力 +{} · 退回房 {room} 第 1 波",
                r.gained
            ));
        } else {
            table
                .toast
                .warn(format!("{cost} · 退回房 {room} 第 1 波重打"));
        }
        println!(
            "重打{}：房 {room} 第 1 波 · 神火剩 {left} · 棋手血 {}/{} · 体力 {} / {} · 香火 {} · 全队 +{} 级",
            // 背水那一次必须标出来：自动跑时体力本来就常满，
            // "12 / 12"在两次重打里长得一模一样，而"那一次是补满，之后只 +3"
            // 正是这条规则的核心。不标，验证就只能靠读代码。
            if r.refilled {
                "（背水·体力补满）"
            } else {
                ""
            },
            table.session.run.life(),
            table.session.run.life_max(),
            table.stamina.current,
            table.stamina.max,
            table.session.run.faith(),
            table.session.run.level()
        );
        settlement.write(
            format!("第 {} 波 · {how}", battle.wave_no),
            crate::settle::Tone::Loss,
            rows,
            format!("空格 → 回整备（房 {room} 第 1 波重打）"),
        );
        next.set(AppState::Ready);
        return;
    }

    // ── 最后一站的最后一波：这一局通关 ──
    //
    // 判据在 `Route::finish` 里（地图没有下一位 **且** 局没有当前波），
    // 那两件事必须同时成立：多波房里地图的游标总是先走完，只看它会在
    // 第 1 波打完那一刻就封盘。
    //
    // 也不读 `step.outcome`：`Run` 是可延长的局（`with_open`），它**不会**
    // 因为序列见底就判通关——那是 `Route` 唯一的所有权。
    table.route.finish(&mut table.session.run);
    let outcome = table.session.run.outcome();

    match outcome {
        Outcome::Playing => {
            // 赢了才走到这里（输的分支上面已经 return）。
            // 给一张结算单，再决定"继续打本房"还是"上地图"——
            // 那个决定在 `after_reward` 里，只写一次，两个入口共用。
            let more_waves = table.session.run.current().is_some();
            settlement.write(
                format!("第 {} 波 · {how}", battle.wave_no),
                crate::settle::Tone::Win,
                rows,
                if more_waves {
                    format!("空格 → 房 {} 的下一波", battle.room)
                } else {
                    "空格 → 看地图，选下一条路".to_string()
                },
            );
            next.set(AppState::Reward);
        }
        Outcome::Cleared | Outcome::Defeated => {
            table.log.push(match outcome {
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
                "一局结束：{}（棋手血 {}/{} · 神火 {}）",
                match outcome {
                    Outcome::Cleared => "通关",
                    _ => "止步",
                },
                table.session.run.life(),
                table.session.run.life_max(),
                table.session.run.flame()
            );
            // 结局屏不读结算单（它回答的是**整局**，见 `settle` 模块文档），
            // 但这里仍然写一张：RunOver 之后按 R 重开，这张单子会被
            // `OnExit(Reward)` 之外的另一条路清掉——留着它不会有任何一行
            // 被画出来，但"资源里躺着一张写着上一局的单子"本身就是个隐患。
            settlement.write(
                format!("第 {} 波 · {how}", battle.wave_no),
                crate::settle::Tone::End,
                rows,
                "按 R 重开一局",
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

/// 整备期把敌人摆在敌方半场，供玩家悬浮/单击查看。
///
/// 战斗期只给这些实体下达行军令，不重建模型——身份由 `EnemyMarker` 固定。
/// 换房或重打时先清干净，否则上一场的敌人会和新一批叠在一起。
fn spawn_ready_enemies(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    enemy: Res<crate::enemy_preview::EnemyPreview>,
    shape: Res<BoardShape>,
    existing: Query<Entity, With<crate::components::enemy::EnemyView>>,
) {
    for entity in &existing {
        commands.entity(entity).despawn();
    }
    if enemy.units.is_empty() {
        return;
    }
    crate::ui::enemy_view::spawn_enemy_views(
        &mut commands,
        &mut meshes,
        &mut materials,
        &enemy,
        &shape,
        false,
    );
}

/// 离开战斗时把会话与敌方阵列一起清掉。
///
/// 只删资源不删实体会留下"幽灵敌人"：下一场开始时它们还杵在那儿，
/// 玩家会以为敌人数量在累加。实体和状态必须同生同灭。
fn cleanup_battle(
    mut commands: Commands,
    enemies: Query<Entity, With<crate::components::enemy::EnemyView>>,
) {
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

    /// 敌方 HUD 的血条必须与己方走同一条除法。
    ///
    /// 这条守的是"两处各写一遍除法"：己方按自身 `max_hp` 归一、敌方若写成
    /// 绝对值或者别的分母，症状是残血时两边看着死期不同——而那时玩家正在下判断。
    #[test]
    fn 敌方血条与行动条也走同一条除法() {
        let data = crate::data::GameData::load().expect("测试要能读到 config 目录");
        let mut enemy = Unit::new(100, Side::Enemy, 5, base(100.0), BoardPos::new(0, 2));
        // 40% 血、行动条 55/100。
        enemy.hp = enemy.stats.max_hp * 0.40;
        enemy.atb = 55.0;

        let session = BattleSession {
            battle: Battle::new(vec![enemy], data.rules.battle),
            acc: 0.0,
            room: 1,
            wave_no: 1,
            enemy_pv: 0.0,
            player_pv: 0.0,
            player_ids: Vec::new(),
        };

        let (hp, atb) = session.bars_of(100).expect("敌方 id 必须查得到");
        assert!((hp - 0.40).abs() < 1e-3, "血量比按自身上限归一，实得 {hp}");
        assert!((atb - 0.55).abs() < 1e-3, "行动条上限是 100，实得 {atb}");
        assert!(
            session.bars_of(1).is_none(),
            "敌方牌不能顺手查到玩家单位身上"
        );
    }

    /// 结算之后去哪：**本房还有波就整备，本房打完才上地图**。
    ///
    /// 这条钉的是多波房里那个不显然的分叉。判据写成"路线走没走完"看起来
    /// 更自然，但它在地图上永远先把游标推完——于是玩家打完第 1 波就被送回
    /// 图上再选一次路，而这一步在画面上完全说得通（"我在选下一站"），
    /// 只是那一站的第 2、3 波被悄悄排到了后面。
    #[test]
    fn 结算之后按当前波决定去哪() {
        let data = crate::data::GameData::load().expect("测试要能读到 config 目录");
        let plan = data.config.run_plan(1).expect("幕一应能装配");
        let pools = &data.config.shop.pools;
        let mut session = Session {
            run: crate::run::build_run(&plan, &data.rules),
            plan,
            rank_levels: pools.rank_levels,
            merge_levels: pools.same_name_levels,
            merge_max: pools.same_name_max_stacks,
            awake_mult: pools.awake_pv_mult,
            pact_need: pools.pact_need,
            rallied: false,
            round_no: None,
            xp_round: 0,
        };

        // ① 刚建成：还有当前波 → 回整备接着打。
        assert!(session.run.current().is_some(), "幕一建局后必有当前波");
        assert_eq!(after_reward(Some(&session)), AppState::Ready);

        // ② 打光这一段的全部波次：没有当前波 → 上地图。
        let n = session.run.total_waves();
        for _ in 0..n {
            session.run.settle(true);
        }
        assert!(session.run.current().is_none(), "波次打光了");
        assert_eq!(after_reward(Some(&session)), AppState::Map);

        // ③ 没有局（菜单/启动瞬间）也不许留在结算页。
        assert_eq!(after_reward(None), AppState::Map);
    }
}
