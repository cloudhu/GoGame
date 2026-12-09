//! 角色生命周期：整备 → 战斗 → 阵亡 → 下一波重生。
//!
//! # 谁在管什么
//!
//! | 系统 | 职责 | 写什么 |
//! |---|---|---|
//! | [`sync_god_lifecycle`] | 把规则层的 `alive` 翻译成实体上的状态组件 | `PrepareState` / `WarState` / `DiedState` |
//! | [`march`] | 行军靠近目标 | `Transform.translation` |
//! | [`animate_deaths`] | 倒下 / 化掉 / 复活 | `Transform`、`Visibility`、`DeadGod` |
//! | [`march_home`] | 收兵瞬移回阵位 | `Transform.translation` |
//!
//! 四个系统都碰 `Transform`，所以必须**串行**：`march` 把人往前推，
//! `animate_deaths` 把死者放倒，`march_home` 把活人拉回阵位。并行执行时
//! 谁最后写谁生效，症状是"偶尔有人死在不同位置"。
//!
//! # 状态为什么从规则层派生，而不是各自维护
//!
//! 规则层的 `BattleSession.battle.units[].alive` 是唯一判据。表现层若自己
//! 记一份"我死了"，两份数据一旦错位，就会出现"规则说活着、画面躺着"。
//! 这里每帧只做一次投影，代价是几次线性查找（场上最多 9 个单位），
//! 换来的是**不可能不一致**。

use bevy::prelude::*;

use tog_core::combat::Side;

use crate::components::god::{DeadGod, DiedState, Fallen, GodRoot, March, PrepareState, WarState};
use crate::data::GameData;
use crate::resources::board::{BoardShape, Roster};
use crate::state::{AppState, BattleSession};

/// 倒下速度（每秒插值比例）。
///
/// 7.0 是"0.15 秒倒下去"的手感：比一次出手（约 1 秒）短得多，
/// 但长到能看见过程——瞬间归位的话，玩家会分不清"倒下了"和"掉帧了"。
const DOWN_SPEED: f32 = 7.0;

/// 倒下阶段时长（秒）。到点才开始化掉。
const FALL_SECS: f32 = 0.22;

/// 化掉阶段时长（秒）。
const GONE_SECS: f32 = 0.34;

/// 化掉时下沉的深度（世界单位）。
///
/// 0.45 略小于一格（1.3）的三分之一：看得见"沉下去"，又不会穿过棋盘。
const SINK_DEPTH: f32 = 0.45;

/// 行军速度（世界单位/秒）。一格 1.3 单位，约 0.4 秒一格——
/// 足够让玩家看清"他们冲出去了"，又不至于等它走完才开打。
const MARCH_SPEED: f32 = 3.2;

/// 角色在表现层的三种状态。
///
/// 组件是真相，这个枚举只用于**日志与测试**：把三个 `Option<&…>` 折成
/// 一个可比较的值，断言才写得出来。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GodPhase {
    /// 整备：可布阵、可查看。
    Prepare,
    /// 战斗：可出手、可被击。
    War,
    /// 本波阵亡：不出手、不被选靶。
    Died,
}

impl GodPhase {
    fn label(self) -> &'static str {
        match self {
            Self::Prepare => "整备",
            Self::War => "战斗",
            Self::Died => "阵亡",
        }
    }
}

/// 规则层判据 → 表现层状态。纯函数，可脱开 Bevy 单测。
///
/// # 三种输入各自的含义
///
/// - 没有 `BattleSession`：还没开打（或已收兵），一律整备；
/// - 有会话但查不到这一尊：**算战斗中**。查不到只可能是装配映射缺失，
///   把它当"死了"会让一尊活人躺下，当"整备"会让它不倒下却也不出手；
/// - 查到且 `alive == false`：阵亡。
#[must_use]
pub(crate) fn phase_of(session: Option<&BattleSession>, roster: &Roster, id: u32) -> GodPhase {
    let Some(session) = session else {
        return phase_from(false, None);
    };
    let alive = roster
        .find(id)
        .and_then(|i| session.player_ids.get(i).copied())
        .and_then(|uid| session.battle.units.iter().find(|u| u.id == uid))
        .map(|u| u.alive);
    phase_from(true, alive)
}

/// 判据的三值折叠：会话在不在 × 单位活没活。
///
/// 单独抽出来是为了让三个分支都能被单测覆盖——`BattleSession` 有私有字段，
/// 在测试里造一个完整的会话要跨模块改可见性，而这段逻辑本来就不需要它。
#[must_use]
pub(crate) fn phase_from(session_present: bool, alive: Option<bool>) -> GodPhase {
    if !session_present {
        return GodPhase::Prepare;
    }
    match alive {
        Some(false) => GodPhase::Died,
        // 查不到这一尊算战斗中：映射缺失不该让一个活人躺下。
        Some(true) | None => GodPhase::War,
    }
}

/// 阵亡表现还没播完时，状态机必须让路。
///
/// # 判据为什么是 `Fallen` 而不是一个计时器
///
/// `DeadGod` 说"这具尸体有动画在播"，`Fallen` 说"它已经演完、退出了视野"。
/// 两者同时为真才是"动画播完"——这正是 `animate_deaths` 在 `gone` 之后
/// 那两步的终点（见 [`gone_step`]），所以不存在"计时器到点了但画面还没完"
/// 的第三种状态。
///
/// # 为什么必须有这道闸
///
/// 规则层的"这一波结束了"会把会话整个移除，于是 `phase_of` 立刻从
/// `Died` 翻回 `Prepare`。没有闸的话，一波在 0.56 秒内结束时，倒下动画
/// 会被"复活"截在半路——而当年正是为了绕开这件事，才把 `Fallen` 提前到
/// 阵亡那一帧（见 `Fallen` 的文档）。那道闸换回来的是**动画能播完**，
/// 代价只是"尸体多留在默认查询里 0.56 秒"，而 0.56 秒内没有任何系统
/// 会因为多看见一具尸体而算错——战斗判据全在规则层（`battle.units[].alive`）。
#[must_use]
pub(crate) fn holds_pose(dead: bool, fallen: bool) -> bool {
    dead && !fallen
}

/// 化完之后还要做什么：**先藏一帧，再退出业务查询**。
///
/// # 为什么不能一步做完
///
/// `Fallen` 是禁用组件，被禁用的实体连**可见性传播**都进不去——
/// `visibility_propagate_system` 的 `changed` 查询与 `visibility_query`
/// 都是默认过滤（对比 `propagate_transforms_for::<Allow<Fallen>>`，那条至少
/// 还有 `Allow` 可用，这里连参数都没有）。于是同帧"写 Hidden + 挂 Fallen"
/// 的结局是：Hidden 停在根节点上，三层子实体的 `InheritedVisibility`
/// 还是上一帧的 `true`，它们照旧画——只不过 `GlobalTransform` 也冻住了。
/// 症状和"尸体站着不动"是同一个病根：**禁用跑在了传播前面**。
///
/// 分成两步之后，中间那一帧的 PostUpdate 会把 `false` 铺满整棵子树，
/// 下一帧再禁用就只是"从所有业务查询里消失"，不再承担"让人看不见"这件事。
///
/// # 为什么用 `Visibility` 而不是再插一个标记组件
///
/// `Hidden` 本身就是"已经藏过了"的证据，多插一个组件就多一处可能不同步的状态。
#[must_use]
pub(crate) fn gone_step(hidden: bool, fallen: bool) -> GoneStep {
    match (hidden, fallen) {
        (_, true) => GoneStep::Done,
        (true, false) => GoneStep::Disable,
        (false, false) => GoneStep::Hide,
    }
}

/// [`gone_step`] 的三种落点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoneStep {
    /// 这一帧只写 `Visibility::Hidden`，留给传播系统一帧。
    Hide,
    /// 已经藏过一帧，可以挂 `Fallen` 退出所有业务查询了。
    Disable,
    /// 已经禁用，什么都不用做。
    Done,
}

/// 把规则层的存活判据投影成三个互斥的状态组件。
///
/// 只在状态真正变化时改组件：每帧先 `remove` 再 `insert` 会让 Archetype
/// 每帧搬一次实体，几百帧下来就是一次可观测的卡顿。
// 查询元组有 5 项、且三个 `Option<&…State>` 是"同一实体的三选一"，
// 抽成 SystemParam 反而会把互斥关系藏起来。与 `animate_deaths` 同一处理。
#[allow(clippy::type_complexity)]
fn sync_god_lifecycle(
    session: Option<Res<BattleSession>>,
    roster: Res<Roster>,
    mut commands: Commands,
    gods: Query<
        (
            Entity,
            &GodRoot,
            Option<&PrepareState>,
            Option<&WarState>,
            Option<&DiedState>,
            // 读 `Fallen` 只为了知道"它现在是不是被禁用着"，
            // **不足以让查询看见它**——见下面 `Allow<Fallen>`。
            Option<&Fallen>,
            // 阵亡表现播到哪儿了。见下面 `holds_pose`。
            Option<&DeadGod>,
        ),
        // 这一条是**必须的**，不是保险。
        //
        // `FilteredAccess::contains` 的文档原话：*"notably excludes `EntityRef` and
        // `EntityMut` along with anything inside `Option<T>`"*。也就是说
        // `Option<&Fallen>` **不算**"显式提及这个组件"，默认查询过滤器照样会给
        // 本查询加上 `Without<Fallen>`。
        //
        // 症状极具迷惑性：`With<Fallen>` 能数到实体，`Option<&Fallen>` 却看不见它，
        // 于是"复活"这段代码永远等不到执行，角色在阵亡后**永久卡死**。
        // `Allow<T>` 才是"我允许被禁用的实体也进来"的正解。
        Allow<Fallen>,
    >,
) {
    for (entity, root, prepare, war, died, fallen, dead) in &gods {
        // 阵亡动画正在播：这一帧什么都不许改。
        //
        // 见 [`holds_pose`]。原先这里没有这道闸，症状是**一波在 0.56 秒内
        // 结束时，倒下动画被"复活"截在半路**——所以当初的修法是把 `Fallen`
        // 提前到阵亡那一帧挂上，让状态机看不见它。那个修法把渲染也一起关了
        // （见 `Fallen` 的文档），于是动画根本没画出来。
        if holds_pose(dead.is_some(), fallen.is_some()) {
            continue;
        }
        let want = phase_of(session.as_deref(), &roster, root.id);
        let have = if died.is_some() {
            GodPhase::Died
        } else if war.is_some() {
            GodPhase::War
        } else if prepare.is_some() {
            GodPhase::Prepare
        } else {
            // 刚 spawn、还没挂任何状态：按"待补 Prepare"处理。
            GodPhase::Prepare
        };
        let bare = prepare.is_none() && war.is_none() && died.is_none();
        if want == have && !bare {
            continue;
        }

        commands
            .entity(entity)
            .remove::<PrepareState>()
            .remove::<WarState>()
            .remove::<DiedState>();
        if fallen.is_some() {
            // 复活的第一动作是"重新进入视野"，第二动作才是切状态。
            // 顺序反了没有意义：`Fallen` 没摘掉，本查询下一帧就看不见它了，
            // 状态切换会卡在"想改却找不到实体"的半途。
            //
            // 只在真挂着时才发命令：`remove` 对不存在的组件是 no-op，
            // 但每个实体每帧都白记一笔命令进 `CommandQueue` 也没必要。
            commands.entity(entity).remove::<Fallen>();
        }
        match want {
            GodPhase::Prepare => {
                commands.entity(entity).insert(PrepareState);
            }
            GodPhase::War => {
                commands.entity(entity).insert(WarState);
            }
            // 阵亡只挂状态，**不挂 `Fallen`**。
            //
            // `Fallen` 是禁用组件，它会让渲染也看不见这具尸体——不是"看不见
            // 语义"，是 `Transform` / `Visibility` 的传播系统直接跳过被禁用的
            // 实体，于是三层子实体（冠/身/底）**冻在原地继续画**：英雄不死、
            // 也不倒，就那么直挺挺站着。实机症状正是"我方阵亡没有死亡动画"。
            //
            // 所以 `Fallen` 的时机只能由动画决定，见 `animate_deaths` 的
            // `gone` 分支：**演完再退出视野**。状态机这边只需要在动画期间
            // 站住不动（`holds_pose`），别把半路的尸体翻回"整备"。
            GodPhase::Died => {
                commands.entity(entity).insert(DiedState);
            }
        };

        // 状态切换是这一轮唯一的可观测面之一。只在真的变了时打一行：
        // 刚 spawn 的那一帧 `have` 也是 Prepare，打出来会是"整备 → 整备"。
        if have != want {
            println!(
                "▶ 状态：{} {} → {}",
                god_name(&roster, root.id),
                have.label(),
                want.label()
            );
        }
    }
}

/// 把模型放倒或扶正。用 `slerp` 而不是按欧拉角插值：后者在 ±π 附近会绕一圈，
/// 模型原地转一整圈才站起，看起来像卡住了。
///
/// `dt` 而不是 `&Time`：把"过了多久"变成入参，这条动画就能脱开 Bevy 单测——
/// 而"倒下必须恰好 90°"是一个可以直接断言的事实，不该只能靠截图认。
pub(crate) fn tilt(t: &mut Transform, down: bool, dt: f32) {
    let target = if down {
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
    } else {
        Quat::IDENTITY
    };
    let step = (dt * DOWN_SPEED).clamp(0.0, 1.0);
    t.rotation = t.rotation.slerp(target, step);
}

/// 阵亡表现第 `age` 秒的姿态：`(位置, 缩放, 是否已消失)`。
///
/// 抽成纯函数是为了让"到点必须消失"能被直接断言。这条动画只活
/// `FALL_SECS + GONE_SECS`（0.56 秒），截图撞不到，而"死了不消失"、
/// "尸体沉到棋盘外"这两个症状都只在实机上半秒内可见。
///
/// `base` 是倒下瞬间的位置与缩放。**不读 `Transform` 的当前值**：
/// 每帧按当前值再插一次会逐帧累积，最后模型沉到棋盘外面去。
#[must_use]
pub(crate) fn death_pose(age: f32, base: Vec3, base_scale: f32) -> (Vec3, Vec3, bool) {
    if age <= FALL_SECS {
        return (base, Vec3::splat(base_scale), false);
    }
    let p = ((age - FALL_SECS) / GONE_SECS).clamp(0.0, 1.0);
    (
        base - Vec3::Y * (SINK_DEPTH * p),
        Vec3::splat(base_scale * (1.0 - p)),
        p >= 1.0,
    )
}

/// 一尊神在布阵表里的家。**收兵与复活时唯一的位置来源**。
///
/// 不读战斗单位的位置：规则层允许它为了够不着目标往前推，那是这一场的事；
/// 布阵表里的 `row/col` 才是玩家亲手摆出来的阵型，跨回合不该被战斗改写。
#[must_use]
pub(crate) fn home_seat(roster: &Roster, shape: &BoardShape, id: u32) -> Option<Vec3> {
    let god = roster.find(id).and_then(|i| roster.gods.get(i))?;
    Some(shape.seat(Side::Player, god.row, god.col))
}

/// 神祇的显示名。查不到就报编号。
///
/// 日志里宁可见一个 `#7`，也不要因为少一个名字而整行不打印——
/// "阵亡/复活"这两行是这一轮唯一的验收面。
fn god_name(roster: &Roster, id: u32) -> String {
    roster
        .find(id)
        .and_then(|i| roster.gods.get(i))
        .map_or_else(|| format!("#{id}"), |g| g.name.clone())
}

/// 朝目标匀速靠近。用 `move_towards` 而不是 `lerp`：
/// 后者每帧按比例逼近，帧率一变速度就变，而且永远到不了终点。
fn march(time: Res<Time>, mut units: Query<(&March, &mut Transform)>) {
    let step = MARCH_SPEED * time.delta_secs();
    for (target, mut transform) in &mut units {
        transform.translation = transform.translation.move_towards(target.0, step);
    }
}

/// 阵亡 → 化掉 → 下一波原位重生。
///
/// # 为什么表现层要单独做这件事
///
/// 规则层每波都从 `Roster` 重建单位（等级、觉醒、装备、词条全部保留），
/// 所以"死亡"在数据上只属于一场战斗——下一波就是满血重生。
/// 但如果画面上什么都不发生，玩家读到的信息是"我的人明明还站着，
/// 却打不出伤害"，那会被归因成数值 bug，而不是"这一波打输了"。
/// **倒下 + 消失 + 复活是这个机制唯一的可观测面**。
///
/// # 死亡瞬间先掐掉动作
///
/// `March`（开战行军）与 `Lunge`（出手前冲）都会每帧直接写 `Transform`。
/// 不掐的话，一个死在半路上的单位会继续朝对面走——画面上就是
/// "尸体还在往前冲"，玩家会以为死亡判定没生效。规则层早在
/// `Battle::step` 里把死者从选靶与出手里剔掉了（`alive` 过滤），
/// 所以这里要做的只是**让表现跟上规则**。
///
/// # 为什么不改缩放以外的任何东西
/// `apply_level_visuals` 按 `roster.is_changed()` 管缩放（等级越高越大）。
/// 这里只在化掉阶段动 `scale`，复活时按等级重算一次再交还给它——
/// 两个系统同时改同一个字段，症状是"人一会儿大一会儿小"。
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn animate_deaths(
    session: Option<Res<BattleSession>>,
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    data: Res<GameData>,
    time: Res<Time>,
    mut commands: Commands,
    mut gods: Query<
        (
            Entity,
            &GodRoot,
            &mut Transform,
            &mut Visibility,
            Option<&DiedState>,
            Option<&mut DeadGod>,
            // 只为了"演完之后不再每帧重复插一次"。
            Option<&Fallen>,
        ),
        (
            Without<crate::components::enemy::EnemyMarker>,
            // `Fallen` 是禁用组件，默认查询会跳过挂了它的实体。
            // 本系统是**唯一**该看见"已退出战场"角色的系统——它负责演完死亡、
            // 以及下一波把角色扶起来。不加这一条，阵亡瞬间就看不见了，
            // 动画卡在第一帧，复活也不会发生。
            Allow<Fallen>,
        ),
    >,
    mut enemies: Query<
        (&crate::components::enemy::EnemyMarker, &mut Transform),
        (Without<GodRoot>, Without<DeadGod>),
    >,
) {
    let dt = time.delta_secs();
    let max_level = f32::from(data.rules.level.range().max).max(1.0);

    for (entity, root, mut t, mut vis, died, dead, fallen) in &mut gods {
        if died.is_some() {
            let (age, base, base_scale) = match dead {
                Some(mut d) => {
                    d.age += dt;
                    (d.age, d.base, d.base_scale)
                }
                None => {
                    // 第一次发现阵亡：掐掉行军与前冲，从当前站姿开始倒。
                    // `base` 记的是**这一刻**的位置——之后所有插值都以它为锚。
                    crate::vfx::cancel_motion(&mut commands, entity);
                    commands.entity(entity).remove::<March>();
                    let base = t.translation;
                    let base_scale = t.scale.x;
                    commands.entity(entity).insert(DeadGod {
                        age: 0.0,
                        base,
                        base_scale,
                    });
                    // 这一行是**验收面**：倒下的动画只有 0.5 秒，截图撞不到，
                    // 而"死了还站着"正是这一轮用户报的症状。日志能 grep。
                    println!(
                        "▶ 阵亡：{} 倒下 · {:.2}s 后消失 · 下一波原位复活",
                        god_name(&roster, root.id),
                        FALL_SECS + GONE_SECS
                    );
                    (0.0, base, base_scale)
                }
            };

            // ① 倒下：`tilt` 自己收敛到 90°，不需要按进度手算角度。
            tilt(&mut t, true, dt);

            // ② 化掉：缩小 + 下沉。姿态由 `death_pose` 这个纯函数给出，
            //    以 `base` 为锚而不是读当前值——否则每帧再乘一次 (1-p)，
            //    模型会指数级塌陷，最后一帧直接从棋盘上"弹"没。
            let (at, scale, gone) = death_pose(age, base, base_scale);
            t.translation = at;
            t.scale = scale;
            if gone {
                // 化完了：藏起来，并**在这一帧**才挂 `Fallen`。
                //
                // # 为什么 `Fallen` 必须等到这里（2026-12-09 用户报的 bug）
                //
                // `Fallen` 是禁用组件，而禁用不只挡查询：`TransformSystems::Propagate`
                // 与可见性传播用的也是默认查询，被禁用的根实体连同整棵子树
                // **一起被跳过**。于是三层子实体（冠/身/底）保留着最后一份
                // `GlobalTransform`，继续按原样画在棋盘上——英雄既不倒下、
                // 也不消失，只是站着不动。而 `animate_deaths` 明明每帧都在写
                // `Transform`，日志也照打"倒下"，只有画面是死的。
                //
                // 所以时序只能是：**先演完，再退出视野**。阵亡那一刻只挂
                // `DiedState`（见 `sync_god_lifecycle`），`Fallen` 由这里补。
                // 动画期间状态机让路（`holds_pose`），所以"一波 0.56s 内结束
                // 会把动画截断"那个老问题不会再回来。
                //
                // `Visibility::Hidden` 沿 `ChildOf` 继承：父节点一隐藏，
                // 三层子实体一起不可见。但它**也**要等一帧——传播系统
                // （`visibility_propagate_system`）的 `changed` 查询与
                // `visibility_query` 都是默认过滤，禁用之后这棵树同样进不去，
                // Hidden 就停在根节点上，子实体仍按 `Inherited` 继续画。
                //
                // 所以分两步落（见 [`gone_step`]）：这一帧只写 Hidden，让传播
                // 系统在 PostUpdate 里把三层子实体的 `InheritedVisibility` 翻成
                // false；下一帧才挂 `Fallen` 退出所有业务查询。一帧的代价换掉
                // "尸体隐身失败"这种只在某些帧序下复现的 bug。
                match gone_step(matches!(*vis, Visibility::Hidden), fallen.is_some()) {
                    GoneStep::Hide => *vis = Visibility::Hidden,
                    GoneStep::Disable => {
                        commands.entity(entity).insert(Fallen);
                    }
                    GoneStep::Done => {}
                }
            }
            continue;
        }

        // ── 活着（或整备期）──
        if dead.is_some() {
            // 复活：**下一波开战前**回到阵位、站直、按等级重新定尺寸。
            //
            // 位置不读"死在哪"，读布阵表（`home_seat`）——战斗里推进到哪、
            // 前冲到哪，都是这一场的事，跨回合不该继承。
            commands.entity(entity).remove::<DeadGod>();
            if let Some(home) = home_seat(&roster, &shape, root.id) {
                t.translation = home;
            }
            t.rotation = Quat::IDENTITY;
            let level = roster
                .find(root.id)
                .and_then(|i| roster.gods.get(i))
                .map_or(1.0, |g| f32::from(g.level));
            t.scale = Vec3::splat(
                crate::components::god::GOD_BASE_SCALE * (1.0 + level / max_level * 0.35),
            );
            println!(
                "▶ 复活：{} 站回阵位（Lv{:.0} · 满血）",
                god_name(&roster, root.id),
                level
            );
        } else {
            // 没死过也不该歪：收兵、复活、换阵容都走这一条，
            // 保证"只有 `DiedState` 才允许躺着"。
            tilt(&mut t, false, dt);
        }
        *vis = Visibility::Visible;
    }

    // 敌方模型每场重新生成（`spawn_ready_enemies`），死亡由 `vfx` 的
    // `Dissolve` 收尾；这里只管"倒下"，不管销毁。
    let is_down = |uid: u32| {
        session.as_ref().is_some_and(|s| {
            s.battle
                .units
                .iter()
                .find(|u| u.id == uid)
                .is_some_and(|u| !u.alive)
        })
    };
    for (mark, mut t) in &mut enemies {
        tilt(&mut t, is_down(mark.0), dt);
    }
}

/// 收兵：全部**立即**退回布阵时的阵位。
///
/// # 为什么排除 `DeadGod`
///
/// 阵亡表现从挂上 `DeadGod` 到挂上 `Fallen` 之间（0.56 秒）是**看得见**的：
/// 那段时间里禁用还没生效，本系统的默认查询会把它也捞进来，于是正在下沉的
/// 尸体被一把拽回阵位——画面上就是"倒下的人忽然弹回家，再在原地化掉"。
/// 尸体不归收兵管：它该在哪倒下就在哪演完，复活由 `animate_deaths` 负责。
///
/// # 为什么是瞬移，不是走回去
///
/// 旧版只插一个 `March` 让模型慢慢走，结果有两处会把它带偏：
/// 尚未播完的 `Lunge` 每帧直接写 `Transform`，结束后还会插回过期的
/// `March(home)`；多个攻击交错时，"回家"与"探身"最终停在哪取决于时序。
/// 收兵是**状态切换**而不是战斗动作，落点必须一步到位：
/// 先掐掉动画，再把位置钉在 `home_seat`，并清空残留行军令。
fn march_home(
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    mut roots: Query<(Entity, &GodRoot, &mut Transform), Without<DeadGod>>,
    mut commands: Commands,
) {
    for (entity, root, mut transform) in &mut roots {
        let Some(home) = home_seat(&roster, &shape, root.id) else {
            continue;
        };
        crate::vfx::cancel_motion(&mut commands, entity);
        commands.entity(entity).remove::<March>();
        transform.translation = home;
    }
}

/// 生命周期插件。
///
/// 注册顺序即执行顺序：先把状态对齐，再行军，最后播倒下/复活。
/// 反过来的话，一帧内刚死的人会先被 `march` 推一步再躺下。
pub struct LifecyclePlugin;

impl Plugin for LifecyclePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (sync_god_lifecycle, march, animate_deaths).chain())
            .add_systems(OnExit(AppState::Battle), march_home);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 禁用组件会**冻结整棵子树**的传播——这才是 `Fallen` 不能提前挂的根本原因。
    ///
    /// # 这条测试钉的是"禁用 ≠ 只是查询看不见"
    ///
    /// `register_disabling_component` 的文档说得很轻：*"Disabled entities do not
    /// show up in queries unless the query explicitly mentions them"*。读到这句，
    /// 很容易得出"禁用只影响业务查询"的结论，于是把 `Fallen` 提前到阵亡那一帧
    /// 挂上——毕竟业务判据都在规则层，多看见一具尸体不会算错。
    ///
    /// 但 `TransformSystems::Propagate` 与可见性传播**也是查询**，它们没有显式
    /// 提及 `Fallen`，所以被禁用的根实体连同整棵子树一起被跳过：子实体保留最后
    /// 一份 `GlobalTransform`，继续按原样画在棋盘上。实机症状是"我方阵亡既没有
    /// 倒下动画、也没有消失"——而 `animate_deaths` 每帧都在写 `Transform`，
    /// 日志一行不缺，只有画面是死的。
    ///
    /// # 为什么拆成两次断言
    ///
    /// 只断言"禁用之后不动"会漏掉"本来就不动"这种假通过（比如查询压根没匹配到）。
    /// 所以先证明启用时它会跟着走，再证明禁用时它不动，最后证明 `Allow<Fallen>`
    /// 又能让它走——三步合起来才说明是**禁用**这一个变量在起作用。
    #[test]
    fn 禁用组件冻结子树传播() {
        use bevy::transform::systems::propagate_transforms_for;
        // `run_system_once` 是扩展 trait 提供的，不在 `prelude` 里。
        use bevy::ecs::system::RunSystemOnce;

        let mut world = World::new();
        world.register_disabling_component::<Fallen>();

        let root = world
            .spawn((
                GodRoot { id: 0 },
                Transform::from_xyz(0.0, 0.0, 0.0),
                GlobalTransform::default(),
            ))
            .id();
        let child = world
            .spawn((
                Transform::from_xyz(0.0, 1.0, 0.0),
                GlobalTransform::default(),
                ChildOf(root),
            ))
            .id();
        let at = |world: &World| world.get::<GlobalTransform>(child).unwrap().translation();

        // ① 启用状态：父动，子跟着动。
        world
            .run_system_once(propagate_transforms_for::<()>)
            .unwrap();
        assert_eq!(at(&world), Vec3::new(0.0, 1.0, 0.0));

        world.get_mut::<Transform>(root).unwrap().translation = Vec3::new(5.0, 0.0, 0.0);
        world
            .run_system_once(propagate_transforms_for::<()>)
            .unwrap();
        assert_eq!(
            at(&world),
            Vec3::new(5.0, 1.0, 0.0),
            "没挂 Fallen 时子实体必须跟着父实体走"
        );

        // ② 挂上禁用组件：父再动，子**一动不动**。
        world.entity_mut(root).insert(Fallen);
        world.get_mut::<Transform>(root).unwrap().translation = Vec3::new(9.0, 0.0, 0.0);
        world
            .run_system_once(propagate_transforms_for::<()>)
            .unwrap();
        assert_eq!(
            at(&world),
            Vec3::new(5.0, 1.0, 0.0),
            "禁用之后传播被跳过——子实体冻在上一帧，这正是\"尸体站着不动\"的原因"
        );

        // ③ 连 `Allow<Fallen>` 都救不回来。
        //
        // 这是这条测试最值钱的一半：外层查询写 `Allow` 只让**子实体**进了循环，
        // 而 `TransformHelper::compute_global_transform` 内部还要再查一次父实体
        // 的 `Transform`——那是一个独立的、默认过滤的查询，它照样看不见被禁用的
        // 根。于是 `compute_global_transform` 返回 `Err`，子实体保持原值。
        //
        // 换句话说：**没有任何一条"在业务侧写 `Allow`"的路能救回渲染**。
        // 唯一正确的做法是不在动画期间禁用（见 `animate_deaths` 的 `gone` 分支）。
        world
            .run_system_once(propagate_transforms_for::<Allow<Fallen>>)
            .unwrap();
        assert_eq!(
            at(&world),
            Vec3::new(5.0, 1.0, 0.0),
            "Allow 只放行外层查询；`TransformHelper` 内部那次父实体查询仍然被过滤"
        );
    }

    /// 动画没播完就不许状态机动它。
    ///
    /// 三个组合对应三种真实处境：
    /// - `(false, false)` 活着：状态机照常投影；
    /// - `(true, false)` 正在倒下：让路，否则一波 0.56 秒内结束就会把动画截断；
    /// - `(true, true)` 演完了：让路结束，复活与下一波该由状态机接手。
    #[test]
    fn 阵亡动画期间状态机让路() {
        assert!(!holds_pose(false, false), "活人不该被拦");
        assert!(holds_pose(true, false), "倒下动画还在播，不许翻状态");
        assert!(!holds_pose(true, true), "演完了就该交还给状态机");
    }

    /// 化完之后**先藏一帧，再禁用**，顺序不许反。
    ///
    /// # 这条钉的是"隐身失败"
    ///
    /// `Fallen` 一挂上，`visibility_propagate_system` 就再也看不见这棵树
    /// （它的 `changed` 与 `visibility_query` 都没有 `Allow` 可用）。同帧做完
    /// "写 Hidden + 挂 Fallen"的结局是：根节点写着 Hidden，三层子实体的
    /// `InheritedVisibility` 还停在上一帧的 `true`，照旧画——只是画在一份
    /// 冻住的 `GlobalTransform` 上。这正是"英雄死了却站着"的同一个病根。
    #[test]
    fn 化完先藏一帧再禁用() {
        // 第一帧：还没藏、也还没禁用 → 只藏。
        assert_eq!(gone_step(false, false), GoneStep::Hide);
        // 第二帧：藏过了 → 现在才禁用。
        assert_eq!(gone_step(true, false), GoneStep::Disable);
        // 之后：已经禁用，别再插一次。
        assert_eq!(gone_step(true, true), GoneStep::Done);
        // 不可能出现"没藏就禁用"：禁用由 `Hide` 的后一帧产生，
        // 中间必然经过 `hidden == true`。
        assert_ne!(gone_step(false, false), GoneStep::Disable);
    }

    /// `Fallen` 是禁用组件，但**`Option<&Fallen>` 不足以让查询看见它**。
    ///
    /// # 这条测试钉的是一个实测出来的反直觉行为
    ///
    /// `FilteredAccess::contains` 的文档说它"notably excludes ... anything inside
    /// `Option<T>`"。实测更微妙——`Option<&Fallen>` 是否算"提及"**取决于查询形状**：
    ///
    /// | 查询 | 看得见被禁用实体 |
    /// |---|---|
    /// | `Option<&Fallen>` 单独 | 看得见 |
    /// | `(Entity, Option<&Fallen>)` | 看得见 |
    /// | `(Entity, &GodRoot, Option<&Fallen>)` | **看不见** |
    ///
    /// 也就是说：**一旦查询里有一个必需组件，`Option<&Fallen>` 就失效了。**
    /// 所以 `sync_god_lifecycle` 必须写 `Allow<Fallen>`——那不是保险，是唯一正确写法。
    ///
    /// # 为什么值得专门测
    ///
    /// 漏掉 `Allow` 的症状极其隐蔽：`With<Fallen>` 能数到实体，`Option<&Fallen>`
    /// 却看不见，于是"复活"分支永远等不到执行，角色阵亡后**永久卡死**，
    /// 而日志上一片干净——只有实机连续打两波才看得见。
    ///
    /// 顺带钉住注册时机：`register_disabling_component` 必须早于任何查询初始化。
    #[test]
    fn fallen_多组件查询必须显式allow才看得见被禁用实体() {
        let mut world = World::new();
        // `World::new()` 已初始化 `DefaultQueryFilters`（只含 `Disabled`），
        // 这一步是在它之后追加 `Fallen`。
        world.register_disabling_component::<Fallen>();

        let alive = world.spawn((GodRoot { id: 0 }, PrepareState)).id();
        let fallen = world.spawn((GodRoot { id: 1 }, DiedState, Fallen)).id();

        // ① 默认查询：被禁用的那个不出现。
        let mut plain = world.query_filtered::<Entity, With<GodRoot>>();
        assert_eq!(
            plain.iter(&world).collect::<Vec<_>>(),
            vec![alive],
            "挂了 Fallen 的实体不该出现在默认查询里"
        );

        // ② 关键断言：光有 `Option<&Fallen>` **不够**。
        let mut opt_only = world.query::<(Entity, &GodRoot, Option<&DiedState>, Option<&Fallen>)>();
        assert_eq!(
            opt_only.iter(&world).count(),
            1,
            "`Option<&T>` 在多组件查询里不算显式提及——这就是 sync 必须写 `Allow<Fallen>` 的原因"
        );

        // ③ 加上 `Allow` 才看得见两个。
        let mut allowed = world.query_filtered::<Entity, (With<GodRoot>, Allow<Fallen>)>();
        assert_eq!(
            allowed.iter(&world).count(),
            2,
            "`Allow<Fallen>` 让查询同时包含已禁用与未禁用的实体"
        );

        let _ = fallen;
    }

    /// 探针事件：只用于测观察者，不参与业务。
    #[derive(EntityEvent)]
    struct Probe {
        entity: Entity,
    }

    #[derive(Resource, Default)]
    struct ProbeCount(usize);

    /// 禁用组件**挡不住观察者**。
    ///
    /// # 为什么这条必须钉住
    ///
    /// `Fallen` 的作用是"从默认查询里消失"，而观察者不经 `QueryState`：
    /// `trigger` 按事件键直接找观察者，压根不查 `DefaultQueryFilters`。
    /// 于是上一轮留下的隐患成立——**阵亡并隐藏的角色，照样收得到事件**。
    ///
    /// 现在没出事，靠的是"点角色 = 点脚下的格子"（`click_tile` 只认 `CellTile`），
    /// 不是靠禁用。将来若给 `GodRoot` 直接挂 `On<PointerClick>`，这条测试会提醒：
    /// 禁用挡不住点击，得自己判 `Fallen`。
    #[test]
    fn fallen_挡不住观察者() {
        let mut world = World::new();
        world.register_disabling_component::<Fallen>();
        world.init_resource::<ProbeCount>();

        let fallen = world.spawn((GodRoot { id: 0 }, DiedState, Fallen)).id();

        world.add_observer(|_: On<Probe>, mut n: ResMut<ProbeCount>| n.0 += 1);
        world.trigger(Probe { entity: fallen });

        assert_eq!(
            world.resource::<ProbeCount>().0,
            1,
            "被禁用的实体照样收得到事件——禁用是查询过滤器，不是事件过滤器"
        );

        // 对照：查询确实看不见它。两者不矛盾，是两套机制。
        let mut plain = world.query_filtered::<Entity, With<GodRoot>>();
        assert_eq!(plain.iter(&world).count(), 0, "查询侧仍然看不见");
    }

    /// 传播事件在**每一层**都会跑全局观察者。
    ///
    /// # 为什么项目要在意
    ///
    /// 项目里所有 `On<PointerClick>` / `On<PointerOver>` 都靠传播工作：
    /// picking 的事件是 `#[entity_event(propagate = PointerTraversal, auto_propagate)]`，
    /// 从命中的节点一路冒泡到根，再到 window。
    ///
    /// 这带来一个反直觉的推论：**全局观察者（`add_observer`）会按层数触发多次。**
    /// 如果哪天把"悬停音效"写成全局观察者，鼠标停在一个三层嵌套的卡面上
    /// 就会播三次。项目现在把悬停观察者（`menu::hover_in`）挂在按钮实体上，
    /// 而 `PointerOver` 只在该实体被命中时触发，所以没暴露。
    #[test]
    fn 传播事件每层都跑全局观察者() {
        #[derive(Clone, Component, EntityEvent)]
        #[entity_event(propagate, auto_propagate)]
        struct Bubbles {
            entity: Entity,
        }

        let mut world = World::new();
        world.init_resource::<ProbeCount>();

        let root = world.spawn_empty().id();
        let mid = world.spawn(ChildOf(root)).id();
        let leaf = world.spawn(ChildOf(mid)).id();

        world.add_observer(|_: On<Bubbles>, mut n: ResMut<ProbeCount>| n.0 += 1);
        world.trigger(Bubbles { entity: leaf });

        assert_eq!(
            world.resource::<ProbeCount>().0,
            3,
            "leaf → mid → root，全局观察者跑了三次"
        );
    }

    /// `propagate(false)` 只停**往上**，当前层的其余观察者照样跑完。
    ///
    /// 装备挡伤害就是这个形状：护甲判定挡住了 → 不再传给穿甲的人，
    /// 但护甲自己的观察者（减伤、音效）该跑的还是跑了。
    #[test]
    fn 停止传播不影响当前层() {
        #[derive(Clone, Component, EntityEvent)]
        #[entity_event(propagate, auto_propagate)]
        struct Hit {
            entity: Entity,
        }

        let mut world = World::new();
        world.init_resource::<ProbeCount>();

        let root = world.spawn_empty().id();
        let leaf = world.spawn(ChildOf(root)).id();

        // 第一个观察者挡住传播。
        world.add_observer(|mut hit: On<Hit>| hit.propagate(false));
        // 第二个观察者仍在同一层跑。
        world.add_observer(|_: On<Hit>, mut n: ResMut<ProbeCount>| n.0 += 1);
        world.trigger(Hit { entity: leaf });

        assert_eq!(
            world.resource::<ProbeCount>().0,
            1,
            "挡传播只影响上一层，同层后面的观察者不受影响"
        );
    }

    /// 三个状态组件必须互斥，且由规则层唯一决定。
    ///
    /// 这条钉的是 `phase_from` 的三个分支：没有会话 → 整备；
    /// 有会话且活着 → 战斗；有会话但已死 → 阵亡。
    /// 少一个分支，就会出现"死亡状态永远不触发"这种只有实机才看得出的错。
    #[test]
    fn 状态由规则层唯一决定() {
        assert_eq!(phase_from(false, None), GodPhase::Prepare, "没有会话＝整备");
        assert_eq!(phase_from(true, Some(true)), GodPhase::War, "活着＝战斗");
        assert_eq!(phase_from(true, Some(false)), GodPhase::Died, "死了＝阵亡");
        assert_eq!(
            phase_from(true, None),
            GodPhase::War,
            "查不到单位算战斗中：映射缺失不该让活人躺下"
        );
    }

    /// 倒下 → 化掉 → 消失的边界必须严丝合缝。
    #[test]
    fn 阵亡姿态到点消失() {
        let base = Vec3::ZERO;
        let (_, _, gone) = death_pose(FALL_SECS + GONE_SECS, base, 1.0);
        assert!(gone, "到点必须消失");
        let (_, _, gone) = death_pose(FALL_SECS + GONE_SECS - 0.001, base, 1.0);
        assert!(!gone, "差一毫秒不能提前消失");
    }

    /// 倒下恰好 90°，站起回到原来的朝向。
    ///
    /// 钉两件事：① 角度不是"差不多躺下"，而是绕 Z 轴 π/2；
    /// ② 扶正之后 `rotation` 必须精确回到单位四元数——留一点残余角的话，
    /// 每打一场就多歪一点，十场之后英雄会斜着站在棋盘上。
    #[test]
    fn 倒下九十度且能站直() {
        let mut t = Transform::IDENTITY;
        // dt 给足（10 秒），`slerp` 的步长被 clamp 到 1，一步到位。
        tilt(&mut t, true, 10.0);
        let angle = t.rotation.to_euler(EulerRot::XYZ).2.abs();
        assert!(
            (angle - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "倒下应当是 90°，实际 {angle}"
        );

        tilt(&mut t, false, 10.0);
        assert!(
            t.rotation.angle_between(Quat::IDENTITY) < 1e-4,
            "站起必须回到原朝向，不能留下残余角"
        );
    }

    /// 同一帧连调两次不会越转越多：`slerp` 的目标是绝对朝向，不是增量。
    #[test]
    fn 重复倒下不会转过头() {
        let mut t = Transform::IDENTITY;
        for _ in 0..5 {
            tilt(&mut t, true, 10.0);
        }
        let angle = t.rotation.to_euler(EulerRot::XYZ).2.abs();
        assert!((angle - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    }

    /// 阵亡姿态三段：先倒（位置不动）→ 再沉（缩放到 0）→ 到点消失。
    ///
    /// 这条动画只活 0.56 秒，截图撞不到；而用户报的症状恰恰是
    /// "死了还站着、还在挨打"。把姿态抽成纯函数之后，"到点必须消失"
    /// 才是一个可以直接断言的事实。
    #[test]
    fn 阵亡姿态先倒再沉最后消失() {
        let base = Vec3::new(1.0, 0.0, 2.0);
        let s = 0.45;

        let (at, scale, gone) = death_pose(0.0, base, s);
        assert_eq!(at, base, "刚倒下时位置不该动");
        assert!(!gone, "刚倒下不能立刻消失");
        assert!((scale.x - s).abs() < 1e-6, "还没开始缩");

        let (at, scale, gone) = death_pose(FALL_SECS + GONE_SECS * 0.5, base, s);
        assert!(at.y < base.y, "后半段要往下沉");
        assert!(
            (scale.x - s * 0.5).abs() < 1e-3,
            "半程应当缩到一半，实得 {}",
            scale.x
        );
        assert!(!gone, "半程不能消失");

        let (at, scale, gone) = death_pose(FALL_SECS + GONE_SECS, base, s);
        assert!(gone, "到点必须消失");
        assert!(scale.x.abs() < 1e-6, "消失前要缩到 0");
        assert!(
            (at.y - (base.y - SINK_DEPTH)).abs() < 1e-6,
            "下沉是有限的一小段，不是每帧累加"
        );

        // 超时之后再问一次：姿态必须钉在终点，不能继续往下沉。
        let (late, late_scale, late_gone) = death_pose(FALL_SECS + GONE_SECS * 5.0, base, s);
        assert!(late_gone);
        assert!((late.y - at.y).abs() < 1e-6, "超时后位置必须钉住");
        assert!(late_scale.x.abs() < 1e-6);
    }
}
