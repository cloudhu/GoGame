//! 战斗视觉特效：把规则层的 `BattleEvent` 翻译成看得见的打击感。
//!
//! # 为什么要有事件层
//!
//! `tog_core::combat` 一帧可以打好几次（ATB 满了就出手），而人眼一次只跟得上
//! 一个飘字。直接每事件生成特效会得到一团糊在网点上的数字。这里把战报当
//! **事件源**，按固定节拍投放：逻辑照旧确定性推进，表现慢慢播。
//!
//! # 坐标口径
//!
//! 飘字走 UI 层，用与 `unit_plate` 同一个 `world_to_viewport` 投影；
//! 动作 / 粒子 / 消散走 3D。二者不互相抄坐标——各用各的原生坐标系。
//!
//! # 尺寸与配色的两个硬约束
//!
//! 1. **光球必须小于被指示的单位**。它是"打中这里"，不是主角。
//!    膨胀以 `Flash::base` 为基准（不是从 1.0 起算），否则 spawn 传的缩放是死参数。
//! 2. **颜色编码归属，字形编码轻重**。飘字、光球、粒子都读 `units.tint(attacker)`，
//!    玩家按上阵槽位取色、敌人统一赤红——这样才能回答"这一下是谁打的"。
//!
//! # 为什么不改共享材质做闪白
//!
//! 敌方躯干材质是所有敌人共用的一个 handle。改它的自发光会让**全场**
//! 敌人一起闪。受击反馈因此用独立的半透明闪光球，不碰共享资源。

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use std::collections::VecDeque;
use tog_core::combat::{BattleEvent, Side};

use crate::board::{BoardShape, GodRoot, March, Roster};
use crate::enemy_preview::EnemyMarker;
use crate::hud::text_style;
use crate::state::{AppState, BattleSession};

// ── 视觉事件 ────────────────────────────────────────────────────────────

/// 一条可播放的视觉事件。规则层不认识它，只由战报翻译而来。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum VisualEvent {
    Hit {
        attacker: u32,
        target: u32,
        damage: f32,
        crit: bool,
        crushed: bool,
    },
    Death {
        unit: u32,
        side: Side,
    },
    /// 朝目标推进一步。位置是规则层给的，这里只负责把模型挪过去。
    Advance {
        unit: u32,
        from: i16,
        to: i16,
    },
    /// 词条连携：谁的词条亮了、加了多少。
    ///
    /// 做成一枚小飘字而不是光球：连携是"属性层面的变化"，
    /// 用打击感的表现（球 + 粒子）会把它读成一次伤害。
    Synergy {
        unit: u32,
        tag: tog_core::Tag,
        pct: f32,
    },
    /// 一次元素附着或反应。
    ///
    /// # 为什么它要单独成一条视觉事件
    ///
    /// 反应发生在**伤害结算之内**（蒸发折算进主伤害）或**紧随其后**
    /// （爆发补一段）。若只靠 `Hit` 播，玩家看到的是"伤害数字变大了"，
    /// 而说不出"为什么变大"——那正是元素反应这条机制最该被读懂的地方。
    Reaction {
        attacker: u32,
        target: u32,
        kind: tog_core::combat::ReactionKind,
        element: tog_core::Element,
        amount: f32,
    },
}

/// 从新增战报里抽视觉事件。`cursor` 是已经消费到的下标，只前进不回退。
///
/// 纯函数，单测可以直接喂一段战报验证「不重放、不漏放」。
#[must_use]
pub(crate) fn drain_events(log: &[BattleEvent], cursor: &mut usize) -> Vec<VisualEvent> {
    let start = (*cursor).min(log.len());
    let mut out = Vec::new();
    for event in &log[start..] {
        match *event {
            BattleEvent::Attack {
                attacker,
                target,
                damage,
                crit,
                crushed,
                ..
            } => out.push(VisualEvent::Hit {
                attacker,
                target,
                damage,
                crit,
                crushed,
            }),
            BattleEvent::Death { unit, side, .. } => out.push(VisualEvent::Death { unit, side }),
            BattleEvent::Advance { unit, from, to, .. } => {
                out.push(VisualEvent::Advance { unit, from, to })
            }
            BattleEvent::Synergy { unit, tag, pct, .. } => {
                out.push(VisualEvent::Synergy { unit, tag, pct })
            }
            BattleEvent::Reaction {
                attacker,
                target,
                kind,
                element,
                amount,
                ..
            } => out.push(VisualEvent::Reaction {
                attacker,
                target,
                kind,
                element,
                amount,
            }),
            BattleEvent::Timeout { .. } => {}
        }
    }
    *cursor = log.len();
    out
}

// ── 配色：颜色说"谁打的"，字形说"多重" ────────────────────────────

/// 我方上阵槽位的配色。**按槽位固定，不按阵营**。
///
/// # 为什么不用阵营色（`board::pantheon_color`）
///
/// 那一套颜色回答的是"这张卡属于哪一行"，是**卡面**的分类依据。
/// 但当前只启用一行（`ROSTER_PANTHEONS = ["Metal"]`），六尊上阵全是赭白——
/// 用阵营色画特效，六个人打出来的粒子一模一样，而这正是要修的那件事。
///
/// 所以特效配色按槽位取一张**可分辨**的六色板：同一个人每一击同色，
/// 不同人不同色。玩家读到的是"这一下是谁打的"，不是"这是哪一行"。
const PLAYER_TINTS: [fn() -> Color; 6] = [
    || Color::srgb(0.46, 0.86, 1.00), // 青蓝（棋盘是深蓝紫，这一色要提亮才浮得出来）
    || Color::srgb(0.45, 0.88, 0.56), // 亮绿
    || Color::srgb(1.00, 0.80, 0.36), // 金橙
    || Color::srgb(0.76, 0.58, 1.00), // 淡紫
    || Color::srgb(0.94, 0.96, 0.92), // 素白
    || Color::srgb(1.00, 0.58, 0.74), // 桃红
];

/// 敌方统一赤红。
///
/// 敌人**不**按槽位分色：敌方是"对面那一片"，三个单位用三种颜色会让
/// "我打的是谁"和"谁打的我"混成同一类问题。敌我靠色相区分，敌内靠位置区分。
const ENEMY_TINT: Color = Color::srgb(1.00, 0.42, 0.30);

// ── 五行粒子 ────────────────────────────────────────────────────────────

/// 五行的粒子形态。**粒子按元素走，不按阵营走。**
///
/// # 为什么这五种不是同一种球换个颜色
///
/// 换颜色只能回答"这一下是什么属性"，而玩家真正需要读出来的是
/// "这一下是怎么打上去的"。金属是**锐利碎片**（直线、几乎不落地）、
/// 木是**飘叶**（左右摆、缓慢下坠）、水是**水珠**（下坠快、落地即散）、
/// 火是**火苗**（向上窜、越升越暗）、土是**土块**（重、旋转、砸下来）。
/// 五种运动里三种重力的方向与大小都不同，混战里不看颜色也能分辨。
///
/// # 与槽位色的关系
///
/// 槽位色（[`PLAYER_TINTS`]）回答的是"哪一尊打的"——那是**归属**。
/// 元素色回答"用的什么属性"——那是**成因**。两者都要，所以粒子的
/// 颜色归元素、飘字的颜色仍归槽位（见 `damage_label` 的说明）。
/// 没有五行的一方（旧夹具、基础向量敌人）继续走槽位色与旧的圆球粒子，
/// 于是"接线前是什么样"在画面上仍然看得见。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grain {
    /// 金：金光碎片。直线迸射、几乎不受重力、收得慢。
    Metal,
    /// 木：绿叶。水平速度小、左右摇摆着缓缓落下。
    Wood,
    /// 水：水珠。下坠快、收得快。
    Water,
    /// 火：火焰。向上窜、边升边暗。
    Fire,
    /// 土：土块。重、旋转、砸在地上。
    Earth,
}

impl Grain {
    /// 元素 → 形态。`None` 表示"没有五行"，调用方回到旧口径。
    #[must_use]
    pub(crate) fn of(element: tog_core::Element) -> Self {
        match element {
            tog_core::Element::Metal => Self::Metal,
            tog_core::Element::Wood => Self::Wood,
            tog_core::Element::Water => Self::Water,
            tog_core::Element::Fire => Self::Fire,
            tog_core::Element::Earth => Self::Earth,
        }
    }

    /// 粒子配色。**这是五种元素在画面上唯一的定义处**：光球、粒子、飘字、
    /// 附着标记都从这里取色，否则"金系打出来是橙色"这种事只会在一处发生。
    #[must_use]
    pub(crate) fn color(self) -> Color {
        match self {
            // 金要偏白一点：纯黄在深蓝紫棋盘上会读成"土"。
            Self::Metal => Color::srgb(1.00, 0.90, 0.55),
            Self::Wood => Color::srgb(0.42, 0.86, 0.38),
            Self::Water => Color::srgb(0.36, 0.72, 1.00),
            Self::Fire => Color::srgb(1.00, 0.45, 0.14),
            Self::Earth => Color::srgb(0.76, 0.58, 0.32),
        }
    }

    /// 自发光强度。火最亮、土最暗——土块不该像灯泡。
    #[must_use]
    fn glow(self) -> f32 {
        match self {
            Self::Metal => 0.75,
            Self::Wood => 0.45,
            Self::Water => 0.50,
            Self::Fire => 0.95,
            Self::Earth => 0.18,
        }
    }

    /// 每帧的重力加速度（负值 = 向上飘）。
    #[must_use]
    fn gravity(self) -> f32 {
        match self {
            Self::Metal => 0.6,
            Self::Wood => 0.9,
            Self::Water => 8.5,
            Self::Fire => -1.6,
            Self::Earth => 9.5,
        }
    }

    /// 存活时长。
    #[must_use]
    fn life(self) -> f32 {
        match self {
            Self::Metal => 0.34,
            Self::Wood => 1.05,
            Self::Water => 0.55,
            Self::Fire => 0.50,
            Self::Earth => 0.70,
        }
    }

    /// 尺寸。
    ///
    /// 金属最薄、土块最厚：尺寸本身也是形态的一部分，
    /// 一味缩小会让五种粒子在小屏幕上长成同一类像素点。
    #[must_use]
    fn size(self) -> Vec3 {
        match self {
            Self::Metal => Vec3::new(0.075, 0.018, 0.045),
            Self::Wood => Vec3::new(0.10, 0.016, 0.055),
            Self::Water => Vec3::splat(0.052),
            Self::Fire => Vec3::new(0.065, 0.085, 0.065),
            Self::Earth => Vec3::splat(0.068),
        }
    }
}

/// 元素 → 配色。给光球与附着标记用；没有五行时由调用方回落到槽位色。
#[must_use]
pub(crate) fn element_color(element: tog_core::Element) -> Color {
    Grain::of(element).color()
}

/// 槽位 → 配色。越界钳到最后一色（宁可撞色，也不要 panic 或透明）。
#[must_use]
pub(crate) fn slot_tint(slot: usize) -> Color {
    PLAYER_TINTS[slot.min(PLAYER_TINTS.len() - 1)]()
}

/// 把颜色往白里拉 `k`（0 = 原色，1 = 纯白）。
///
/// 光球与飘字需要"比本体亮一点"，否则深色阵营的特效在暗背景上看不见。
/// 写成纯函数而不是用 `Color::mix`：混合在哪个色空间里做会改变结果，
/// 而这里要的只是"提亮"，`srgb` 上线性插值到白就是它。
#[must_use]
pub(crate) fn lighten(tint: Color, k: f32) -> Color {
    let c = tint.to_srgba();
    let k = k.clamp(0.0, 1.0);
    Color::srgb(
        c.red + (1.0 - c.red) * k,
        c.green + (1.0 - c.green) * k,
        c.blue + (1.0 - c.blue) * k,
    )
}

/// 伤害飘字的文本、颜色与字号。
///
/// # 颜色编码的是**归属**，不是轻重（2026-12-07 改）
///
/// 上一版用颜色区分暴击/碾压（橙 / 红 / 白）。问题是同一击里颜色只能
/// 表达一件事，而"这一下是谁打的"在六人混战里更有用——轻重已经由
/// `暴` / `碾` 前缀和字号说清了，颜色再说一遍就是浪费一个通道。
///
/// 所以这里接 `tint`（攻击者的配色），暴击 / 碾压仅把字提亮一档：
/// 提亮让它在视觉上"跳"出来，但**不改变色相**——色相始终指向出手的人。
#[must_use]
pub(crate) fn damage_label(
    damage: f32,
    crit: bool,
    crushed: bool,
    tint: Color,
) -> (String, Color, f32) {
    let n = if damage.fract() < 0.05 {
        format!("{damage:.0}")
    } else {
        format!("{damage:.1}")
    };
    let color = if crit || crushed {
        lighten(tint, 0.35)
    } else {
        tint
    };
    if crushed {
        (format!("碾 {n}"), color, 20.0)
    } else if crit {
        (format!("暴 {n}"), color, 18.0)
    } else {
        (format!("-{n}"), color, 14.0)
    }
}

/// 反应数值的展示：整数值不带小数点，否则保留一位。
///
/// 与 [`damage_label`] 里那段同一个口径，抽出来共用：反应飘字写 `+4.0`
/// 而伤害写 `-4` 会让同一场战斗里两种数字看起来不是一回事。
#[must_use]
fn format_amount(v: f32) -> String {
    if v.fract() < 0.05 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

/// 播放节拍与全局状态。
#[derive(Resource)]
pub(crate) struct VfxState {
    cursor: usize,
    pending: VecDeque<VisualEvent>,
    acc: f32,
    shake: f32,
}

impl Default for VfxState {
    fn default() -> Self {
        Self {
            cursor: 0,
            pending: VecDeque::new(),
            acc: 0.0,
            shake: 0.0,
        }
    }
}

/// 两条事件之间的间隔。0.07s 既有连击感，又能逐个读清数字。
const PLAY_GAP: f32 = 0.07;

// ── 组件 ────────────────────────────────────────────────────────────────

/// 飘字层根节点。铺满屏幕但不拦点击。
#[derive(Component)]
struct VfxLayer;

/// 一条上浮的伤害数字。
#[derive(Component)]
struct FloatText {
    world: Vec3,
    age: f32,
    life: f32,
}

/// 攻击者前冲。`home` 是冲完要回去的位置，结束时重新挂 `March` 让它继续推进。
#[derive(Component)]
struct Lunge {
    from: Vec3,
    to: Vec3,
    home: Vec3,
    age: f32,
    dur: f32,
}

/// 受击闪光球。独立实体，不改任何共享材质。
#[derive(Component)]
struct Flash {
    age: f32,
    life: f32,
    /// 生成时的基准缩放。**膨胀必须以它为基准**，不能从 1.0 起算——
    /// 从 1.0 起算会把 `spawn_flash` 传进来的 0.30/0.45 整个丢掉，
    /// 于是"半径 0.15 的小球"实际按 1.0~2.1 膨胀，比单位还大一倍。
    /// 症状只是"看起来还是大"，而所有尺寸参数都写着正确的数。
    base: f32,
}

/// 迸射粒子。
///
/// `grain` 为 `None` 表示"没有五行"：走旧的圆球 + 固定重力口径，
/// 于是接线之前的画面在实机上仍然可复现（对账时看得见差别在哪）。
#[derive(Component)]
struct Spark {
    vel: Vec3,
    age: f32,
    life: f32,
    grain: Option<Grain>,
    /// 摆动 / 翻滚的相位。用序号算而不是随机数：同一场战斗重放时
    /// 粒子的轨迹一致，截图与录屏才对得上。
    seed: f32,
    /// 出生时的缩放。
    base: f32,
}

/// 死亡消散：缩到零再销毁实体。战斗结束的清理仍会兜底。
#[derive(Component)]
struct Dissolve {
    age: f32,
    dur: f32,
    base: f32,
}

/// 阵亡时这一方的模型是否要销毁。
///
/// 敌人的模型每场都重新生成（`spawn_ready_enemies`），死了就该溶解消失；
/// 玩家的 `GodRoot` 属于**局内状态**，跨波复用，销毁就再也回不来。
/// 抽成纯函数是为了让"玩家永不因阵亡掉模型"这条能被单测钉住——
/// 它此前只是 `play_events` 里一个 `if` 的隐含语义，改错了没有任何报错。
#[must_use]
fn disposes_on_death(side: Side) -> bool {
    match side {
        Side::Player => false,
        Side::Enemy => true,
    }
}

// ── 插件 ────────────────────────────────────────────────────────────────

pub(crate) struct VfxPlugin;

impl Plugin for VfxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VfxState>()
            .add_systems(Startup, setup_layer)
            .add_systems(OnEnter(AppState::Battle), reset_vfx)
            .add_systems(
                Update,
                (
                    collect_events,
                    play_events,
                    tick_float_texts,
                    tick_lunges,
                    tick_flashes,
                    tick_sparks,
                    tick_dissolves,
                    tick_shake,
                )
                    .chain(),
            );
    }
}

/// 一场新的战斗从零开始，不能接着播上一场的尾巴。
fn reset_vfx(mut vfx: ResMut<VfxState>) {
    *vfx = VfxState::default();
}

fn setup_layer(mut commands: Commands) {
    commands.spawn((
        VfxLayer,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        Pickable::IGNORE,
    ));
}

/// 战斗单位 id → 模型实体。玩家 id 是 `player_ids` 里的槽位号，
/// 模型按英雄稳定 id 标记；两者靠 `Roster.gods` 的顺序对齐，
/// 不靠「第几个实体」猜。
#[derive(SystemParam)]
struct Units<'w, 's> {
    session: Option<Res<'w, BattleSession>>,
    roster: Res<'w, Roster>,
    gods: Query<'w, 's, (Entity, &'static GodRoot)>,
    enemies: Query<'w, 's, (Entity, &'static EnemyMarker)>,
}

impl Units<'_, '_> {
    fn entity(&self, unit_id: u32) -> Option<Entity> {
        if let Some((entity, _)) = self.enemies.iter().find(|(_, m)| m.0 == unit_id) {
            return Some(entity);
        }
        let slot = self
            .session
            .as_ref()?
            .player_ids
            .iter()
            .position(|&id| id == unit_id)?;
        let god = self.roster.gods.get(slot)?;
        self.gods
            .iter()
            .find(|(_, root)| root.id == god.id)
            .map(|(entity, _)| entity)
    }

    /// 这个单位出手时用什么颜色。
    ///
    /// 玩家按**上阵槽位**取色（见 [`PLAYER_TINTS`] 上关于"为什么不用阵营色"的说明），
    /// 敌人一律赤红。查不到槽位时回落成敌方色而不是透明：
    /// 透明会让"这条特效没画出来"和"这个单位没配色"变成同一个画面。
    fn tint(&self, unit_id: u32) -> Color {
        if self.enemies.iter().any(|(_, m)| m.0 == unit_id) {
            return ENEMY_TINT;
        }
        self.session
            .as_ref()
            .and_then(|s| s.player_ids.iter().position(|&id| id == unit_id))
            .map_or(ENEMY_TINT, slot_tint)
    }

    /// 这个单位的五行。`None` = 没有属性（旧夹具、基础向量敌人）。
    ///
    /// 只查 `battle.units`：敌我都在里面，不需要按阵营分支——
    /// 按阵营分支会得到"敌人有五行、我方要另查一份"的两条路，
    /// 而两条路里忘一条的症状是"我方水系打出白光"。
    fn element(&self, unit_id: u32) -> Option<tog_core::Element> {
        let s = self.session.as_ref()?;
        let idx = s.battle.index_of(unit_id)?;
        s.battle.units.get(idx).and_then(|u| u.element)
    }

    /// 粒子形态：有五行就按五行，没有就回落到旧口径。
    fn grain(&self, unit_id: u32) -> Option<Grain> {
        self.element(unit_id).map(Grain::of)
    }
}

// ── 系统 ────────────────────────────────────────────────────────────────

fn collect_events(session: Option<Res<BattleSession>>, mut vfx: ResMut<VfxState>) {
    let Some(session) = session else { return };
    let events = drain_events(&session.battle.log, &mut vfx.cursor);
    vfx.pending.extend(events);
}

#[allow(clippy::too_many_arguments)]
fn play_events(
    time: Res<Time>,
    mut vfx: ResMut<VfxState>,
    mut commands: Commands,
    units: Units,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    transforms: Query<&Transform>,
    layers: Query<Entity, With<VfxLayer>>,
    shape: Res<BoardShape>,
    mut sfx: ResMut<crate::sfx::SfxQueue>,
) {
    vfx.acc += time.delta_secs();
    let Ok(layer) = layers.single() else { return };
    let mut count = 0;
    while vfx.acc >= PLAY_GAP && count < 3 {
        let Some(event) = vfx.pending.pop_front() else {
            break;
        };
        vfx.acc -= PLAY_GAP;
        count += 1;

        match event {
            VisualEvent::Hit {
                attacker,
                target,
                damage,
                crit,
                crushed,
            } => {
                // 配色先取：飘字、光球、粒子、前冲都用同一份，
                // 分开取会让"飘字是青色、粒子是红色"（改了一处忘另一处）。
                let tint = units.tint(attacker);
                let (label, color, size) = damage_label(damage, crit, crushed, tint);
                // 粒子的形态与配色跟着**攻击者的五行**走；没有就拿旧口径。
                let grain = units.grain(attacker);
                let hit_color = units.element(attacker).map_or(tint, element_color);
                // 两个锚点，不是同一个：
                // - `label_at` 要高（飘字得让开单位名与血条）
                // - `hit_at` 要贴在躯干上（光球是"打中这里"的指示）
                //
                // 上一版共用一个 `+Y 2.0`，于是光球悬在头顶一截高，
                // 读起来像"这个人头上冒了个泡"，而不是"这一下打在身上"。
                let (label_at, hit_at) = units
                    .entity(target)
                    .and_then(|e| transforms.get(e).ok())
                    .map_or((Vec3::ZERO, Vec3::ZERO), |t| {
                        (t.translation + Vec3::Y * 1.9, t.translation + Vec3::Y * 0.5)
                    });
                spawn_float_text(&mut commands, layer, label_at, label, color, size);

                if let Some(a) = units.entity(attacker)
                    && let (Ok(from), Some(t)) = (transforms.get(a), units.entity(target))
                    && let Ok(to) = transforms.get(t)
                {
                    spawn_lunge(&mut commands, a, from.translation, to.translation);
                }
                if let Some(t) = units.entity(target) {
                    spawn_flash(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        t,
                        hit_at,
                        hit_color,
                        crit || crushed,
                    );
                    spawn_sparks(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        hit_at,
                        hit_color,
                        if crit || crushed { 12 } else { 6 },
                        grain,
                    );
                }
                // 命中音按**攻击者的五行**取。没有五行就不响——
                // 兜底成某一个元素会让"这场没有五行"听不出来。
                if let Some(sound) = crate::sfx::hit_sound(units.element(attacker)) {
                    sfx.push(sound);
                }
                if crit || crushed {
                    vfx.shake = vfx.shake.max(if crushed { 0.16 } else { 0.09 });
                }
            }
            VisualEvent::Death { unit, side } => {
                if let Some(entity) = units.entity(unit)
                    && let Ok(t) = transforms.get(entity)
                {
                    let at = t.translation + Vec3::Y;
                    let tint = if side == Side::Player {
                        units.tint(unit)
                    } else {
                        ENEMY_TINT
                    };
                    // 只有敌人溶解消失。玩家的 `GodRoot` 是**局内实体**：
                    // 它只在 `setup_board`（开局）与 `play_card`（上阵）里生成，
                    // 撤离只发生在出售与觉醒回手两条**玩家主动**的路径上。
                    // 早先这里对双方都插 `Dissolve`，0.45 秒后 `despawn`：
                    // 战斗单位每波从 `Roster` 重建，模型却没人重建——
                    // 于是"战死后不来下一波"的玩家看到的是棋盘上永久少一个人，
                    // 更没法把同名卡拖上去合成升级。规则层明明是对的，
                    // 症状却长得像"复活机制坏了"，而报错一行都没有。
                    // 玩家阵亡的可观测面由 `board::animate_downs` 负责：
                    // 倒下 90°，下一波开战自动扶正，实体始终留在棋盘上。
                    if disposes_on_death(side) {
                        commands.entity(entity).remove::<March>().insert(Dissolve {
                            age: 0.0,
                            dur: 0.45,
                            base: t.scale.x,
                        });
                    }
                    spawn_sparks(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        at,
                        tint,
                        14,
                        units.grain(unit),
                    );
                    sfx.push(crate::sfx::Sfx::Death);
                }
            }
            VisualEvent::Synergy { unit, tag, pct } => {
                if let Some(entity) = units.entity(unit)
                    && let Ok(t) = transforms.get(entity)
                {
                    // 连携飘字用**金色**（不按阵营）：它表示"规则层刚刚给它加了东西"，
                    // 与"谁打的"是两条信息，混用槽位色会让玩家以为这是一次攻击。
                    spawn_float_text(
                        &mut commands,
                        layer,
                        t.translation + Vec3::Y * 2.5,
                        format!("{} +{:.0}%", tag.name(), pct),
                        Color::srgb(1.00, 0.88, 0.55),
                        9.0,
                    );
                }
            }
            VisualEvent::Reaction {
                attacker,
                target,
                kind,
                element,
                amount,
            } => {
                let grain = Some(Grain::of(element));
                let color = element_color(element);
                if let Some(sound) = crate::sfx::reaction_sound(kind) {
                    sfx.push(sound);
                }
                let Some(t) = units.entity(target).and_then(|e| transforms.get(e).ok()) else {
                    continue;
                };
                let at = t.translation + Vec3::Y * 0.9;
                match kind {
                    // 附着：一小圈元素粒子。它要"看得见但不抢戏"——
                    // 附着每两次命中就有一次，做大了整场都在放烟花。
                    tog_core::combat::ReactionKind::Attach => {
                        spawn_sparks(
                            &mut commands,
                            &mut meshes,
                            &mut materials,
                            at,
                            color,
                            4,
                            grain,
                        );
                    }
                    // 爆发：一段独立的伤害，所以给足粒子与震屏。
                    // 飘字用元素色而不是归属色：这条信息说的是"什么属性炸了"。
                    tog_core::combat::ReactionKind::Burst => {
                        spawn_sparks(
                            &mut commands,
                            &mut meshes,
                            &mut materials,
                            at,
                            color,
                            16,
                            grain,
                        );
                        spawn_float_text(
                            &mut commands,
                            layer,
                            t.translation + Vec3::Y * 2.4,
                            format!("{} · {}", kind.name(), format_amount(amount)),
                            lighten(color, 0.15),
                            15.0,
                        );
                        vfx.shake = vfx.shake.max(0.12);
                    }
                    // 蒸发：伤害已经折进主伤害，所以这里只报一句"为什么更疼"。
                    tog_core::combat::ReactionKind::Vaporize => {
                        spawn_sparks(
                            &mut commands,
                            &mut meshes,
                            &mut materials,
                            at,
                            color,
                            10,
                            grain,
                        );
                        spawn_float_text(
                            &mut commands,
                            layer,
                            t.translation + Vec3::Y * 2.4,
                            kind.name().to_string(),
                            lighten(color, 0.2),
                            13.0,
                        );
                    }
                    // 滋生：回血落在**攻击者**身上，所以粒子挂攻方。
                    tog_core::combat::ReactionKind::Nurture => {
                        let (pos, on_attacker) = units
                            .entity(attacker)
                            .and_then(|e| transforms.get(e).ok())
                            .map_or((at, false), |a| (a.translation + Vec3::Y * 0.9, true));
                        spawn_sparks(
                            &mut commands,
                            &mut meshes,
                            &mut materials,
                            pos,
                            color,
                            8,
                            grain,
                        );
                        if on_attacker {
                            spawn_float_text(
                                &mut commands,
                                layer,
                                pos + Vec3::Y * 1.6,
                                format!("{} +{}", kind.name(), format_amount(amount)),
                                lighten(color, 0.2),
                                12.0,
                            );
                        }
                    }
                }
            }
            VisualEvent::Advance { unit, from, to } => {
                // 位置**只**来自规则层：`to` 是纵深，换算成世界坐标交给 `March`，
                // 由 `board::march` 匀速走过去。表现层不自己算"走一步有多远"。
                let _ = from;
                if let (Some(entity), Some(session)) = (units.entity(unit), units.session.as_ref())
                    && let Some(idx) = session.battle.index_of(unit)
                {
                    let u = &session.battle.units[idx];
                    let target = shape.front_seat(to, u.pos.col);
                    commands.entity(entity).insert(March(target));
                    // 脚下扬一点尘：否则"走过去"在两个出手之间几乎没有可读性，
                    // 玩家只会觉得"这个单位怎么忽然换了个位置"。
                    spawn_sparks(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        target + Vec3::Y * 0.25,
                        units.tint(unit),
                        3,
                        // 走位扬的是尘土，不是"他是什么元素"——
                        // 用元素粒子会让"走过去"和"打了一下"看起来同一种事。
                        None,
                    );
                }
            }
        }
    }
}

fn spawn_float_text(
    commands: &mut Commands,
    layer: Entity,
    world: Vec3,
    label: String,
    color: Color,
    size: f32,
) {
    commands.entity(layer).with_children(|p| {
        p.spawn((
            FloatText {
                world,
                age: 0.0,
                life: 0.85,
            },
            Node {
                position_type: PositionType::Absolute,
                ..default()
            },
            Text::new(label),
            text_style(size, color),
            Pickable::IGNORE,
        ));
    });
}

fn spawn_lunge(commands: &mut Commands, entity: Entity, from: Vec3, target: Vec3) {
    let dir = (target - from).normalize_or_zero();
    // 只冲一小段，够看清「是他打的」即可；整段冲过去会和行军目标打架。
    let to = from + dir * 0.55;
    commands.entity(entity).remove::<March>().insert(Lunge {
        from,
        to,
        home: from,
        age: 0.0,
        dur: 0.20,
    });
}

/// `TOG_VFX_HOLD` 时把存活时间拉长 8 倍（**只**为截图，不改尺寸与颜色）。
///
/// 8 倍是"够 `TOG_CAPTURE` 撞上"与"帧率不因此变慢"之间的取值：
/// 一次战斗里同时存在的闪光从个位数涨到几十个，再多就会拖慢 render。
fn hold(secs: f32) -> f32 {
    if crate::flags::get().vfx_hold {
        secs * 8.0
    } else {
        secs
    }
}

/// 受击闪光球。`tint` 是**攻击者**的颜色——被谁打中就是谁的颜色。
///
/// # 尺寸（2026-12-07 缩小）
///
/// 上一版直径 `0.42 × 0.5~0.8` 再一路涨到 2.8 倍，实机是一个把单位整个
/// 盖住的黄球：它既挡住了"打的是谁"，也把"谁的伤害"糊成一片。
/// 现在半径 0.22、终态只放到 2.1 倍，光球退回"被打中的那一下"该有的尺寸——
/// 它是指示，不是主角。
fn spawn_flash(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    _entity: Entity,
    at: Vec3,
    tint: Color,
    strong: bool,
) {
    // 半径 0.15 × 起始缩放 0.32~0.5 × 膨胀上限 2.1 ≈ 0.10~0.14 世界半径，
    // 而单位躯干半径是 0.162（`Cylinder(0.36) × GOD_BASE_SCALE`）。
    // 也就是说扩散到最大时**仍略小于单位**——指示不该盖住被指示的东西。
    let mesh = meshes.add(Sphere::new(0.15));
    // 芯子偏白（看得见），光晕跟攻击者走（认得出是谁）。
    // 纯白会丢掉归属信息，纯彩色在暗底上又太闷。
    let glow = tint.to_linear();
    let material = materials.add(StandardMaterial {
        // 0.10 而不是 0.5：提亮是为了"在暗底上看得见"，不是为了把它变成白球。
        // 拉得太白，色相就没了——而色相正是这轮要让人读出来的东西。
        base_color: lighten(tint, 0.10),
        emissive: LinearRgba::new(glow.red * 0.85, glow.green * 0.85, glow.blue * 0.85, 1.0),
        alpha_mode: AlphaMode::Blend,
        ..default()
    });
    commands.spawn((
        Flash {
            age: 0.0,
            life: hold(if strong { 0.24 } else { 0.15 }),
            base: if strong { 0.45 } else { 0.30 },
        },
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::from_translation(at).with_scale(Vec3::splat(if strong { 0.45 } else { 0.30 })),
        // 注：真正的缩放由 `tick_flashes` 以 `Flash::base` 为基准逐帧写，
        // 这里给的是同一份初值——两者不一致会让第一帧"跳"一下。
    ));
}

/// 迸射一组粒子。
///
/// `grain` 决定"像什么"（形状 / 重力 / 颜色 / 寿命），`tint` 只在
/// `grain == None` 时被读到——没有五行的单位继续按槽位色画圆球。
///
/// # 为什么元素粒子不用 `tint`
///
/// 元素色回答"用的什么属性"，槽位色回答"哪一尊打的"。命中时两者都该出现，
/// 但它们落在**不同的通道**上：粒子用元素色（成因），飘字用槽位色（归属）。
/// 粒子若也按槽位色，同一尊英雄换了个五行就等于换了个粒子形状却同色，
/// 而"五行的差异"正是这一轮要让人看见的东西。
fn spawn_sparks(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    at: Vec3,
    tint: Color,
    n: usize,
    grain: Option<Grain>,
) {
    // 形状按形态取：碎片/叶片/水珠/火苗/土块。
    // 一个球体 mesh 分五份材质也能做，但那样"金属是碎片"就只剩颜色——
    // 而颜色在小尺寸粒子上几乎读不出来。
    let shape = match grain {
        Some(Grain::Metal) => meshes.add(Cuboid::new(1.0, 0.28, 0.62)),
        Some(Grain::Wood) => meshes.add(Cuboid::new(1.0, 0.16, 0.55)),
        Some(Grain::Water) => meshes.add(Sphere::new(0.5)),
        Some(Grain::Fire) => meshes.add(Sphere::new(0.5)),
        Some(Grain::Earth) => meshes.add(Cuboid::new(1.0, 1.0, 1.0)),
        None => meshes.add(Sphere::new(0.055)),
    };
    let color = grain.map_or(tint, Grain::color);
    // 粒子的自发光跟着底色走：写死一个暖黄会让蓝色阵营的碎片看起来像"掉了别人的血"。
    let glow = lighten(color, 0.25).to_linear();
    let k = grain.map_or(0.45, Grain::glow);
    let material = materials.add(StandardMaterial {
        base_color: color,
        emissive: LinearRgba::new(glow.red * k, glow.green * k, glow.blue * k, 1.0),
        alpha_mode: AlphaMode::Blend,
        ..default()
    });
    let base = grain.map_or(1.0, |g| {
        g.size().x.max(g.size().y).max(g.size().z).max(0.001)
    });
    for i in 0..n {
        let a = (i as f32 / n as f32) * std::f32::consts::TAU;
        // 初速按形态给：金属快而平、水珠慢而散、火苗几乎不向外、土块带一点上抛。
        let (speed, up) = match grain {
            Some(Grain::Metal) => (2.6, 0.15),
            Some(Grain::Wood) => (1.1, 1.0),
            Some(Grain::Water) => (1.5, 1.1),
            Some(Grain::Fire) => (0.55, 1.9),
            Some(Grain::Earth) => (1.3, 1.4),
            None => (1.9, 1.2 + (i % 3) as f32 * 0.5),
        };
        let vel = Vec3::new(a.cos() * speed, up, a.sin() * speed);
        let life = hold(grain.map_or(0.42, Grain::life));
        commands.spawn((
            Spark {
                vel,
                age: 0.0,
                life,
                grain,
                seed: i as f32 * 0.7,
                base,
            },
            Mesh3d(shape.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(at).with_scale(match grain {
                Some(g) => g.size(),
                None => Vec3::splat(1.0),
            }),
        ));
    }
}

fn tick_float_texts(
    time: Res<Time>,
    mut commands: Commands,
    mut texts: Query<(Entity, &mut FloatText, &mut Node)>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let Some((camera, cam_transform)) = cameras.iter().next() else {
        return;
    };
    let Ok(window) = windows.single() else { return };
    for (entity, mut float, mut node) in &mut texts {
        float.age += time.delta_secs();
        if float.age >= float.life {
            commands.entity(entity).despawn();
            continue;
        }
        let t = float.age / float.life;
        let point = float.world + Vec3::Y * (1.5 * t);
        if let Ok(screen) = camera.world_to_viewport(cam_transform, point) {
            node.left = Val::Px(screen.x - 24.0);
            node.top = Val::Px(screen.y - 24.0 + 28.0 * t);
        }
        // 视口高度只用来确认窗口有效，避免无人值守时相机还没建好就写 NaN。
        let _ = window.height();
    }
}

fn tick_lunges(
    time: Res<Time>,
    mut commands: Commands,
    mut units: Query<(Entity, &mut Lunge, &mut Transform)>,
) {
    for (entity, mut lunge, mut transform) in &mut units {
        lunge.age += time.delta_secs();
        let t = (lunge.age / lunge.dur).clamp(0.0, 1.0);
        // 去程快、回程慢：正弦一个拱形，读起来像「探身一击」而不是滑步。
        let arc = (t * std::f32::consts::PI).sin();
        transform.translation = lunge.from.lerp(lunge.to, arc);
        if t >= 1.0 {
            transform.translation = lunge.home;
            commands
                .entity(entity)
                .remove::<Lunge>()
                .insert(March(lunge.home));
        }
    }
}

fn tick_flashes(
    time: Res<Time>,
    mut commands: Commands,
    mut flashes: Query<(Entity, &mut Flash, &mut Transform)>,
) {
    for (entity, mut flash, mut transform) in &mut flashes {
        flash.age += time.delta_secs();
        let t = (flash.age / flash.life).clamp(0.0, 1.0);
        let s = flash.base * (1.0 + t * 1.1);
        transform.scale = Vec3::splat(s);
        if t >= 1.0 {
            commands.entity(entity).despawn();
        }
    }
}

fn tick_sparks(
    time: Res<Time>,
    mut commands: Commands,
    mut sparks: Query<(Entity, &mut Spark, &mut Transform)>,
) {
    let dt = time.delta_secs();
    for (entity, mut spark, mut transform) in &mut sparks {
        spark.age += dt;
        let t = (spark.age / spark.life).clamp(0.0, 1.0);
        match spark.grain {
            // 金属：直线飞散，几乎不落。飞的是**碎片**，不是灰。
            Some(Grain::Metal) => {
                transform.translation += spark.vel * dt;
                spark.vel.y -= Grain::Metal.gravity() * dt;
                let s = spark.base * (1.0 - 0.55 * t);
                transform.scale = Grain::Metal.size() * (s / spark.base).max(0.05);
                transform.rotate_local_z(dt * 9.0 * if spark.seed < 3.0 { 1.0 } else { -1.0 });
            }
            // 木：左右摇摆着缓缓落下。摆动是这一种唯一的"活物感"来源。
            Some(Grain::Wood) => {
                let sway = (spark.age * 7.0 + spark.seed).sin() * 0.55;
                transform.translation += (spark.vel + Vec3::X * sway) * dt;
                spark.vel.y -= Grain::Wood.gravity() * dt;
                let s = (1.0 - 0.35 * t).max(0.15);
                transform.scale = Grain::Wood.size() * s;
                transform.rotate_local_z(dt * 3.5 * sway.signum().max(-1.0));
            }
            // 水：直着坠，落地就收——水滴没有多少姿态。
            Some(Grain::Water) => {
                transform.translation += spark.vel * dt;
                spark.vel.y -= Grain::Water.gravity() * dt;
                transform.scale = Grain::Water.size() * (1.0 - 0.75 * t).max(0.05);
            }
            // 火：向上窜，越升越小（负重力），所以不是"落下来的火"。
            Some(Grain::Fire) => {
                transform.translation += spark.vel * dt;
                spark.vel.y -= Grain::Fire.gravity() * dt;
                // 横向微微摇摆，火苗才不是一排直线上升的光点。
                transform.translation.x += (spark.age * 11.0 + spark.seed).sin() * dt * 0.35;
                let s = (1.0 - 0.8 * t).max(0.05);
                transform.scale = Grain::Fire.size() * s;
            }
            // 土：最重、翻滚着砸下来。
            Some(Grain::Earth) => {
                transform.translation += spark.vel * dt;
                spark.vel.y -= Grain::Earth.gravity() * dt;
                transform.rotate_local_x(dt * 7.0);
                transform.rotate_local_z(dt * 4.0);
                transform.scale = Grain::Earth.size() * (1.0 - 0.2 * t);
            }
            // 旧口径：圆球 + 固定重力，与接线之前逐字相同。
            None => {
                transform.translation += spark.vel * dt;
                spark.vel.y -= 5.5 * dt;
                transform.scale = Vec3::splat(1.0 - t);
            }
        }
        if t >= 1.0 {
            commands.entity(entity).despawn();
        }
    }
}

fn tick_dissolves(
    time: Res<Time>,
    mut commands: Commands,
    mut dying: Query<(Entity, &mut Dissolve, &mut Transform)>,
) {
    for (entity, mut dissolve, mut transform) in &mut dying {
        dissolve.age += time.delta_secs();
        let t = (dissolve.age / dissolve.dur).clamp(0.0, 1.0);
        transform.scale = Vec3::splat(dissolve.base * (1.0 - t));
        transform.translation.y += time.delta_secs() * 0.5;
        if t >= 1.0 {
            commands.entity(entity).despawn();
        }
    }
}

fn tick_shake(
    time: Res<Time>,
    mut vfx: ResMut<VfxState>,
    mut cameras: Query<&mut Transform, With<Camera>>,
    mut base: Local<Option<Vec3>>,
) {
    if vfx.shake <= 0.0 {
        if let Some(home) = *base {
            for mut transform in &mut cameras {
                if transform.translation.distance_squared(home) > 1e-8 {
                    transform.translation = home;
                }
            }
            *base = None;
        }
        return;
    }
    if base.is_none() {
        *base = cameras.iter().next().map(|t| t.translation);
    }
    vfx.shake = (vfx.shake - time.delta_secs() * 0.55).max(0.0);
    let Some(home) = *base else { return };
    let amp = vfx.shake;
    // 用时间相位而不是随机数：同一种子下每次重放抖动一致，便于对账。
    let phase = time.elapsed_secs() * 61.0;
    let offset = Vec3::new((phase * 1.7).sin(), (phase * 2.3).cos(), 0.0) * amp;
    for mut transform in &mut cameras {
        transform.translation = home + offset;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attack(tick: u32) -> BattleEvent {
        BattleEvent::Attack {
            tick,
            attacker: 1,
            target: 100,
            damage: 42.0,
            crit: false,
            crushed: false,
            target_hp_left: 10.0,
        }
    }

    #[test]
    fn 同一段战报只翻一次() {
        let log = vec![attack(1), attack(2)];
        let mut cursor = 0;
        let first = drain_events(&log, &mut cursor);
        assert_eq!(first.len(), 2);
        assert_eq!(cursor, 2);
        assert!(
            drain_events(&log, &mut cursor).is_empty(),
            "光标不动会让同一个飘字播两遍"
        );
    }

    #[test]
    fn 新增战报接着上次的光标播() {
        let mut log = vec![attack(1)];
        let mut cursor = 0;
        assert_eq!(drain_events(&log, &mut cursor).len(), 1);
        log.push(BattleEvent::Death {
            tick: 2,
            unit: 100,
            side: Side::Enemy,
        });
        let next = drain_events(&log, &mut cursor);
        assert_eq!(next.len(), 1, "只该播新加的那条");
        assert!(matches!(next[0], VisualEvent::Death { unit: 100, .. }));
    }

    #[test]
    fn 暴击与碾压各有独立信号() {
        let tint = slot_tint(0);
        let (plain, _, s0) = damage_label(12.0, false, false, tint);
        let (crit, _, s1) = damage_label(12.0, true, false, tint);
        let (crush, _, s2) = damage_label(12.0, false, true, tint);
        assert_eq!(plain, "-12");
        assert!(crit.starts_with('暴'));
        assert!(crush.starts_with('碾'));
        assert!(s2 > s1 && s1 > s0, "越重的击打字号越大");
    }

    /// 六个槽位的配色必须**两两不同**：同色等于没解决"谁打的"。
    #[test]
    fn 六个槽位配色互不相同() {
        let tints: Vec<Color> = (0..PLAYER_TINTS.len()).map(slot_tint).collect();
        for i in 0..tints.len() {
            for j in (i + 1)..tints.len() {
                let (a, b) = (tints[i].to_srgba(), tints[j].to_srgba());
                let d = (a.red - b.red).abs() + (a.green - b.green).abs() + (a.blue - b.blue).abs();
                assert!(
                    d > 0.15,
                    "槽位 {i} 与 {j} 的颜色太接近（差 {d:.3}），混战里读不出是谁"
                );
            }
        }
    }

    /// 越界槽位钳到最后一色，不 panic、不透明。
    #[test]
    fn 槽位越界不透明() {
        let c = slot_tint(99).to_srgba();
        assert!(
            c.alpha > 0.99,
            "兜底色不能是透明的：那会让「没画出来」和「没配色」变成同一帧"
        );
        assert_eq!(c.red, slot_tint(5).to_srgba().red);
    }

    /// 提亮：0 是原色，1 是白；单调。
    #[test]
    fn 提亮端点单调() {
        let base = slot_tint(0);
        let none = lighten(base, 0.0).to_srgba();
        let b = base.to_srgba();
        assert!((none.red - b.red).abs() < 1e-5 && (none.green - b.green).abs() < 1e-5);
        let full = lighten(base, 1.0).to_srgba();
        assert!(
            (full.red - 1.0).abs() < 1e-5 && (full.blue - 1.0).abs() < 1e-5,
            "k=1 应为纯白"
        );
        let half = lighten(base, 0.5).to_srgba();
        assert!(
            half.red > b.red && half.red < 1.0,
            "中间值应严格介于两者之间"
        );
    }

    /// 颜色编码归属：同一击里暴击只改亮度，不改色相。
    ///
    /// 这条钉的是"颜色说谁打的、字形说多重"这个分工。若有人把暴击改回
    /// 固定红色，六人混战里"这一下是谁打的"就又要靠数飘字的位置去猜。
    #[test]
    fn 谁打的不因暴击而变() {
        let tint = slot_tint(3);
        let plain = damage_label(10.0, false, false, tint).1.to_srgba();
        let crit = damage_label(10.0, true, false, tint).1.to_srgba();
        // 提亮只往白靠，不改变相对关系：红的占比高、蓝的低的格局保持
        assert!(crit.red >= plain.red - 1e-5, "提亮不该让任一通道变暗");
        assert!(crit.blue >= plain.blue - 1e-5);
        // 换一个人打，颜色必须变
        let other = damage_label(10.0, false, false, slot_tint(1)).1.to_srgba();
        let d = (plain.red - other.red).abs() + (plain.blue - other.blue).abs();
        assert!(d > 0.1, "换个人出手，颜色应该换");
    }

    /// 这一条钉的是"棋盘上人没了"那次事故：玩家阵亡走溶解 → `despawn`，
    /// 下一波 `begin_battle` 重建了战斗单位却没重建模型，于是那尊神永久消失，
    /// 同名卡也没法拖上去合成。规则层从头到尾是对的，错的是表现层。
    #[test]
    fn 玩家阵亡不销毁模型敌人阵亡才销毁() {
        assert!(!disposes_on_death(Side::Player));
        assert!(disposes_on_death(Side::Enemy));
    }
}
