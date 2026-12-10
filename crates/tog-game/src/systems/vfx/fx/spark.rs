//! 迸射粒子：一次打击溅出来的东西。
//!
//! # 五种形态靠运动区分，不靠颜色
//!
//! 一个球体 mesh 分五份材质也能做，但那样"金属是碎片"就只剩颜色——
//! 而颜色在小尺寸粒子上几乎读不出来。所以这里每种形态有自己的网格、
//! 自己的重力、自己的缩放曲线（见 `grain::Grain`）。
//!
//! # 为什么元素粒子不用槽位色
//!
//! 元素色回答"用的什么属性"，槽位色回答"哪一尊打的"。命中时两者都该出现，
//! 但它们落在**不同的通道**上：粒子用元素色（成因），飘字用槽位色（归属）。
//! 粒子若也按槽位色，同一尊英雄换了个五行就等于换了个粒子形状却同色，
//! 而"五行的差异"正是这一轮要让人看见的东西。

use bevy::prelude::*;

use super::super::{Grain, hold, lighten};

/// 迸射粒子。
///
/// `grain` 为 `None` 表示"没有五行"：走旧的圆球 + 固定重力口径，
/// 于是接线之前的画面在实机上仍然可复现（对账时看得见差别在哪）。
#[derive(Component)]
pub(crate) struct Spark {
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

/// 迸射一组粒子。
///
/// `grain` 决定"像什么"（形状 / 重力 / 颜色 / 寿命），`tint` 只在
/// `grain == None` 时被读到——没有五行的单位继续按槽位色画圆球。
pub(crate) fn spawn_sparks(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    at: Vec3,
    tint: Color,
    n: usize,
    grain: Option<Grain>,
) {
    // 形状按形态取：碎片/叶片/水珠/火苗/土块。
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

/// 推进所有粒子。
///
/// 六种运动写在一个 `match` 里而不是拆成六个系统：这里没有"实体种类"的差异
/// （组件集合完全一样），差异只在**算这一帧的位置**上。拆成六个系统等于用
/// 调度表去表达一张参数表，还让"改一个重力值"要跨文件确认。
pub(crate) fn tick_sparks(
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
