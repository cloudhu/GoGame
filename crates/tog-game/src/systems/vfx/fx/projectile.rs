//! 远程弹道：一枚飞过去的东西，加它身后的一串光点。
//!
//! # 它只负责"看起来怎么飞"，不负责"打没打中"
//!
//! 伤害在规则层已经结算完了；这条飞行物是**回放**，不是延迟结算。
//! 若让它决定命中时机，就得让规则层等表现层，而 `combat` 是零依赖纯函数——
//! 那会把整条确定性链路换成"看帧率"。所以飞行时间刻意压得很短（0.10–0.22s），
//! 让"看见箭"与"看见伤害"落在同一个知觉瞬间里。
//!
//! # 为什么光有弹体不够，还得有尾迹
//!
//! 这张棋盘的长轴正对镜头，弓手打对面一排时箭几乎是**朝着摄像机飞**：
//! 一枚 0.75 长、0.10 粗的箭在屏幕上只剩两三个像素的一个点，
//! 玩家看到的不是"箭飞过去了"，是"闪了一下"。
//! 加粗救不了这件事——正对镜头的东西，再粗也只是个更粗的点。
//! 尾迹把这件"发生过的事"留在原地，于是"从哪打到哪"重新变得可读。

use bevy::prelude::*;

use super::super::{Ballistic, ballistic_point, ballistic_spec, hold, lighten};

/// 一枚在飞的远程弹道。
#[derive(Component)]
pub(crate) struct Projectile {
    from: Vec3,
    to: Vec3,
    /// 中段抬升高度（弓手最大，直射最小）。
    arc: f32,
    /// 侧向弯曲幅度（法师专用）。
    lateral: f32,
    age: f32,
    dur: f32,
    /// 尾迹落点的间隔（秒）。
    gap: f32,
    /// 距上一次落点过了多久。
    since_dot: f32,
    /// 尾迹光点的网格与材质。整条弹道共用一份，
    /// 不是每颗光点各建一份——一枚箭 0.2 秒要落十几颗，
    /// 逐颗新建网格等于每场战斗往 `Assets` 里塞几百个只用一次的资源。
    dot: Handle<Mesh>,
    dot_mat: Handle<StandardMaterial>,
}

/// 弹道尾迹上的一颗光点。
///
/// # 为什么不复用 `Spark`
///
/// 那颗粒子带重力（`5.5 m/s²`），正常寿命 0.13 秒时下坠 5 厘米，看不出来；
/// 但 `TOG_VFX_HOLD` 把寿命拉到一秒，于是同一串尾迹会坠掉三个世界单位——
/// 本该是"刚才有东西从这里经过"，看起来却像"天上掉下来一串东西"。
/// 尾迹的语义是**留在原地**，所以它不该有速度，也不该有重力：
/// 它只做一件事，慢慢缩小直到消失。
#[derive(Component)]
pub(crate) struct TrailDot {
    age: f32,
    life: f32,
    base: f32,
}

/// 生成一枚弹道。形状与轨迹都由 [`Ballistic`] 决定。
///
/// 弓手用细长箭杆、枪手用更短的亮线、法师用发光的球——
/// **形状先于颜色**：把三种都做成球，玩家只能靠颜色区分，
/// 而战场上同时有十几个光球时，颜色是最先糊掉的那一维。
pub(crate) fn spawn_projectile(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    from: Vec3,
    to: Vec3,
    tint: Color,
    style: Ballistic,
) {
    // 网格与颜色要 `Assets`，数值在 `ballistic_spec` 里。
    let Some(spec) = ballistic_spec(style) else {
        return;
    };
    let (mesh, color) = match style {
        Ballistic::Melee => return,
        Ballistic::Arrow => (
            meshes.add(Cuboid::new(0.10, 0.10, 0.75)),
            lighten(tint, 0.25),
        ),
        Ballistic::Bolt => (
            meshes.add(Cuboid::new(0.085, 0.085, 0.60)),
            lighten(tint, 0.45),
        ),
        Ballistic::Spell => (meshes.add(Sphere::new(0.19)), lighten(tint, 0.15)),
    };
    let glow = color.to_linear();
    let material = materials.add(StandardMaterial {
        base_color: color,
        emissive: LinearRgba::new(glow.red * 0.9, glow.green * 0.9, glow.blue * 0.9, 1.0),
        alpha_mode: AlphaMode::Blend,
        ..default()
    });
    // 尾迹比弹体更亮、而不是更暗：它画的是"路"，而路要读成**光**。
    //
    // 这里踩过一个坑：一开始尾迹取 `lighten(color, 0.10)`、自发光压到 0.55，
    // 结果敌方弓手（躯干本来就是暖橙色）射出的那一串点和他自己的模型同色，
    // 在截图里像一根"脊椎"长在身上，而不是一条飞过去的路。
    // 提亮到接近白、自发光跟着提亮后的颜色走，它才回到"光点"这一档。
    let dot = meshes.add(Sphere::new(spec.dot_r));
    let core = lighten(color, 0.45);
    let core_lin = core.to_linear();
    let dot_mat = materials.add(StandardMaterial {
        base_color: core,
        emissive: LinearRgba::new(
            core_lin.red * 0.9,
            core_lin.green * 0.9,
            core_lin.blue * 0.9,
            1.0,
        ),
        alpha_mode: AlphaMode::Blend,
        ..default()
    });
    let start = ballistic_point(from, to, spec.arc, spec.lateral, 0.0);
    commands.spawn((
        Projectile {
            from,
            to,
            arc: spec.arc,
            lateral: spec.lateral,
            age: 0.0,
            dur: hold(spec.dur),
            // 间隔也跟着 `hold` 拉长：`TOG_VFX_HOLD` 只该让同一段飞行变慢，
            // 不该让它多落十倍的尾迹点——两者同比放大，落点间距才是原样。
            gap: hold(spec.gap),
            since_dot: 0.0,
            dot,
            dot_mat,
        },
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::from_translation(start),
    ));
}

/// 推进所有弹道；到终点的销毁。
///
/// 朝向用**下一帧的位置**反推，而不是起点到终点的直线：
/// 抛射物的速度方向一直在变，用直线定向会让箭"斜着平移"，
/// 看起来像一根被推着走的棍子。
pub(crate) fn tick_projectiles(
    time: Res<Time>,
    mut commands: Commands,
    mut flying: Query<(Entity, &mut Projectile, &mut Transform)>,
) {
    let dt = time.delta_secs();
    for (entity, mut p, mut transform) in &mut flying {
        p.age += dt;
        let t = (p.age / p.dur.max(1e-4)).min(1.0);
        let at = ballistic_point(p.from, p.to, p.arc, p.lateral, t);
        let next = ballistic_point(p.from, p.to, p.arc, p.lateral, (t + 0.04).min(1.0));
        let dir = (next - at).normalize_or_zero();
        transform.translation = at;
        if dir != Vec3::ZERO {
            transform.rotation = Quat::from_rotation_arc(Vec3::Z, dir);
        }
        // 尾迹：每过 `gap` 秒在当前位置留一颗会自己缩没的光点。
        //
        // 用 `TrailDot` 而不是 `Spark`：尾迹该**停在落下的地方**，
        // 而粒子带重力（见 `TrailDot` 的说明）。
        //
        // 累积量封顶 `gap × 12`：掉一帧（加载、切窗口）会让 `dt` 跳到几百毫秒，
        // 不封顶就会在同一位置一次堆出几十颗完全重合的光点——
        // 画面上没有任何区别，只是白白多出几十个实体。
        let gap = p.gap.max(1e-3);
        p.since_dot = (p.since_dot + dt).min(gap * 12.0);
        while p.since_dot >= gap {
            p.since_dot -= gap;
            commands.spawn((
                TrailDot {
                    age: 0.0,
                    life: hold(0.15),
                    base: 1.0,
                },
                Mesh3d(p.dot.clone()),
                MeshMaterial3d(p.dot_mat.clone()),
                Transform::from_translation(at),
            ));
        }
        if p.age >= p.dur {
            commands.entity(entity).despawn();
        }
    }
}

/// 推进尾迹光点：只缩小，不移动。
///
/// 缩小曲线用 `1 - t²` 而不是 `1 - t`：线性缩小让光点从出生第一帧
/// 就开始变暗，一串尾迹读起来像"越早的越细"的锥子；
/// 而真正要传达的是"刚才这里有过东西"，前段该几乎不掉。
pub(crate) fn tick_trail_dots(
    time: Res<Time>,
    mut commands: Commands,
    mut dots: Query<(Entity, &mut TrailDot, &mut Transform)>,
) {
    let dt = time.delta_secs();
    for (entity, mut dot, mut transform) in &mut dots {
        dot.age += dt;
        let t = (dot.age / dot.life.max(1e-4)).clamp(0.0, 1.0);
        transform.scale = Vec3::splat(dot.base * (1.0 - t * t));
        if t >= 1.0 {
            commands.entity(entity).despawn();
        }
    }
}
