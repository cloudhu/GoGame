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
use tog_core::PowerModel;
use tog_core::combat::{Battle, BattleEvent, BattleResult, BoardPos, Side, Unit};

use crate::board::{BoardShape, GOD_BASE_SCALE, March, Roster};
use crate::data::GameData;
use crate::gear::GearPool;

/// 单局的大阶段。
#[derive(States, Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AppState {
    /// 整备：看棋盘、调等级、选神。
    #[default]
    Ready,
    /// 交战：跑真实战斗。
    Battle,
    /// 结算：展示战果，等待确认。
    Reward,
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
    /// 敌方总战力，用于战报对比。
    pub enemy_pv: f32,
    /// 玩家总战力。
    pub player_pv: f32,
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
            .add_systems(OnEnter(AppState::Battle), begin_battle)
            .add_systems(OnEnter(TurnPhase::Resolved), settle_battle)
            .add_systems(OnExit(AppState::Battle), cleanup_battle)
            .add_systems(Update, advance_battle.run_if(in_state(TurnPhase::Running)))
            // 不挂 run_if：`in_state(A).or(in_state(B))` 需要一个组合子，
            // 而"在系统里查一次状态"的成本比维持两条运行条件更低、更难写错。
            .add_systems(Update, (flow_hotkeys, auto_advance))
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
    mut next: ResMut<NextState<AppState>>,
) {
    if !keys.just_pressed(KeyCode::Space) {
        return;
    }
    match state.get() {
        AppState::Ready => next.set(AppState::Battle),
        AppState::Reward => next.set(AppState::Ready),
        AppState::Battle => {}
    }
}

/// `TOG_AUTOFLOW`：结算页停留 2.5 秒后自动回整备。
///
/// 与 `TOG_AUTOBATTLE`（跳过整备直接开战）配套，两条一起用就是一个
/// 无人值守的"整备 → 交战 → 结算 → 下一回合"循环，用来验证体力按回合恢复。
fn auto_advance(
    time: Res<Time>,
    state: Res<State<AppState>>,
    mut timer: ResMut<AutoFlow>,
    mut next: ResMut<NextState<AppState>>,
) {
    if std::env::var("TOG_AUTOFLOW").is_err() {
        return;
    }
    if *state.get() != AppState::Reward {
        timer.0.reset();
        return;
    }
    if timer.0.tick(time.delta()).just_finished() {
        next.set(AppState::Ready);
    }
}

/// 整备 → 交战：按队伍当前等级造一场与该战力匹配的战斗。
///
/// **打法**：队伍战力 = `100 × 平均倍率 × 协同`，然后去 `enemies.ron` 里找
/// `need` 最接近的房间。这样"调高等级"会真的换成更强的敌人，
/// 而不是把同一个沙包越打越碎——后者看不出等级有什么用。
#[allow(clippy::too_many_arguments)]
fn begin_battle(
    mut commands: Commands,
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    data: Res<GameData>,
    gear: Res<GearPool>,
    mut log: ResMut<BattleLog>,
    mut phase: ResMut<NextState<TurnPhase>>,
    mut next: ResMut<NextState<AppState>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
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
    let mults: Vec<f32> = roster
        .gods
        .iter()
        .map(|g| rules.level.mult(g.level))
        .collect();
    let avg = mults.iter().sum::<f32>() / mults.len().max(1) as f32;
    let team_pv = rules.base_stats.atk * avg * 1.15;

    // 找最接近的房间：|need − team_pv| 最小的一间战斗/精英房
    let target = data
        .config
        .enemies
        .rooms
        .iter()
        .filter(|r| r.kind != "none")
        .min_by(|a, b| {
            (a.need as f32 - team_pv)
                .abs()
                .total_cmp(&(b.need as f32 - team_pv).abs())
        });
    let Some(room) = target else {
        log.push("! 配置里没有可用的战斗房（检查 enemies.ron）");
        return;
    };

    // 敌人走基准向量：PV 100 = 无原型的那一组属性。敌人没有"原型"这个概念，
    // 它是按房间数值生成的，给它套原型等于凭空给它性格。
    let model = PowerModel::new(rules.base_stats);
    let mut units = Vec::with_capacity(6 + 3);
    let last_local_row = shape.rows_per_side().saturating_sub(1);
    let last_col = shape.cols.saturating_sub(1);

    // 玩家：战力按等级倍率分摊到个人。集中度在这里变成"一个人打全场"。
    let sum: f32 = mults.iter().sum::<f32>().max(1e-6);
    for (i, god) in roster.gods.iter().enumerate() {
        let pv = team_pv * mults[i] / sum;
        // 每尊神用自己的原型换算：**同一个 PV，不同的形状**。
        // 战士把 PV 摊成攻+血+防，法师全压在法强上——所以"6 尊神数值不同"
        // 不需要 6 套数值表，只需要 6 个原型向量。
        let proto = data
            .config
            .combat
            .prototype_model(god.proto)
            .unwrap_or_else(|| panic!("原型 {:?} 不在 combat.ron", god.proto));
        // 装备在这一步一次性写进属性，**不进战斗循环**。
        // 整场不变的东西没有理由每帧重算；更重要的是这样 `combat::step` 里
        // 那些 `attacker.stats.atk_speed` 的读取一行都不用改，分流点保持只有一处。
        let standing = gear.standing_for_god(god.id);
        let stats = tog_core::gear::apply_standing(proto.stats(pv), &standing);
        units.push(
            Unit::new(
                u32::try_from(i).unwrap_or(0) + 1,
                Side::Player,
                god.level,
                stats,
                // 阵位的唯一真相在 `Roster`（`board.rs` 的 `ROSTER_SEATS`）里，
                // 这里不再维护第二张表——两张表迟早有一张忘记改，
                // 症状是"画面上站这儿、战斗里打那儿"，最难查的一类错。
                BoardPos::new(god.row.min(last_local_row), god.col.min(last_col)),
            )
            .with_damage_kind(proto.kind())
            // 触发器交给单位自己推进：触发判定读的是"这个单位第几次出手"，
            // 天生属于单位，放在 `Battle` 里就得维护一张迟早会不同步的旁表。
            .with_gear(gear.triggers_for_god(god.id)),
        );
    }

    // 敌方：三只，等级由自身 PV 反查，保证"神威碾压"按等级判定而不是另造字段。
    let enemy_pv = room.pv as f32;
    let per = enemy_pv / ENEMY_SEATS.len() as f32;
    let body = meshes.add(Cylinder::new(0.36, 1.3));
    let head = meshes.add(Sphere::new(0.28));
    // 敌方配色：低饱和的灰紫 + 暗红自发光。
    // 第一版用了亮酒红，结果和儒系（0.78, 0.26, 0.22）在俯视下一眼分不出敌我——
    // 敌我识别的第一信号是**饱和度**，不是色相：己方全是饱和色，敌方一律去色。
    let body_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.17, 0.15, 0.18),
        // 自发光只做"暗红余烬"，不要真的发红：第一版给了 0.42，
        // 在 Bloom 下比儒系的饱和红还亮，敌我识别彻底反了。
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
        units.push(Unit::new(
            u32::try_from(j).unwrap_or(0) + 100,
            Side::Enemy,
            level,
            model.stats(per),
            BoardPos::new(row.min(last_local_row), col.min(last_col)),
        ));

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
        "> 房 {} {}：我方 {:.0} 对敌 {:.0}",
        room.room,
        match room.kind.as_str() {
            "boss" => "BOSS",
            "elite" => "精英",
            _ => "战斗",
        },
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
        "开始战斗：房 {}（{}）我方 {:.0} / 敌方 {:.0}",
        room.room, room.kind, team_pv, enemy_pv
    );

    commands.insert_resource(BattleSession {
        battle: Battle::new(units, rules.battle),
        acc: 0.0,
        room: room.room,
        enemy_pv,
        player_pv: team_pv,
    });
    phase.set(TurnPhase::Running);
}

/// 敌方阵位：`(相对行, 列)`，0 = 该方最前排（贴河）。
///
/// **列 2、5，不要用 3、4**。第一版让敌人正对己方（列 3、4），结果开战后
/// 双方前沿同时停在河岸，两排人马的 x 完全重合——48° 俯视下敌人被己方
/// 整排遮住，画面上只看得到一个灰点。错开一列之后两军是"咬合"的，
/// 谁在哪一格一眼能数清。侧翼两列同时也是对称的（8 列的中轴在 3.5）。
const ENEMY_SEATS: [(u8, u8); 3] = [(0, 2), (0, 5), (1, 3)];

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

/// 战斗出结果：写战报、记账，转入结算阶段。
fn settle_battle(
    session: Res<BattleSession>,
    mut log: ResMut<BattleLog>,
    mut next: ResMut<NextState<AppState>>,
) {
    let Some(result) = session.battle.result else {
        return;
    };
    let won = session.battle.player_won();
    let hp = session.battle.hp_ratio(Side::Player) * 100.0;
    let secs = session.battle.elapsed;

    log.fights += 1;
    if won {
        log.wins += 1;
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
    let (victim, dmg) = heaviest_hit(&session.battle.log);
    log.push(format!(
        "{} 房 {} · {} · {:.1}s · 血线 {:.0}% · 最重一击 {:.0} 打在单位 {}",
        // 不用 ✔ / ✖ / ▶：U+2714 这一类会被系统按彩色 emoji 渲染，
        // 一块蓝底白勾贴在深色面板上非常刺眼。ASCII 记号没有这个问题。
        if won { "[胜]" } else { "[败]" },
        session.room,
        how,
        secs,
        hp,
        dmg,
        victim
    ));

    // 装备触发次数。条件效果的强度全靠"一局触发几次"，而这个数在战报里
    // 看不到的话，玩家只会觉得"这件装备好像有点用"——
    // 那和"它其实一次没触发"是两种完全不同的体验，长得却一模一样。
    let procs: u32 = session
        .battle
        .units
        .iter()
        .filter(|u| u.side == Side::Player)
        .map(|u| u.gear.total_fired())
        .sum();
    if procs > 0 {
        log.push(format!("> 装备触发 {procs} 次"));
    }
    // 控制台也打一行。截图里看得到战报，但无头环境（`TOG_AUTOBATTLE` +
    // `TOG_AUTO_EQUIP` 的对照实验）里没有眼睛，只有 stdout——
    // "穿了装备的那场血线更高"这个结论必须能被 diff 出来。
    println!(
        "战斗结果：{} 房 {} · {how} · 血线 {hp:.0}% · 装备触发 {procs} 次",
        if won { "[胜]" } else { "[败]" },
        session.room
    );

    next.set(AppState::Reward);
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
