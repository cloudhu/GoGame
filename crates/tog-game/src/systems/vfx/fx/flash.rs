//! 受击闪光球：一次"打中这里"的指示，不是主角。
//!
//! # 为什么不改共享材质做闪白
//!
//! 敌方躯干材质是所有敌人共用的一个 handle。改它的自发光会让**全场**
//! 敌人一起闪。受击反馈因此用独立的半透明闪光球，不碰共享资源。

use bevy::prelude::*;

use super::super::{hold, lighten};

/// 受击闪光球。独立实体，不改任何共享材质。
#[derive(Component)]
pub(crate) struct Flash {
    age: f32,
    life: f32,
    /// 生成时的基准缩放。**膨胀必须以它为基准**，不能从 1.0 起算——
    /// 从 1.0 起算会把 `spawn_flash` 传进来的 0.30/0.45 整个丢掉，
    /// 于是"半径 0.15 的小球"实际按 1.0~2.1 膨胀，比单位还大一倍。
    /// 症状只是"看起来还是大"，而所有尺寸参数都写着正确的数。
    base: f32,
}

/// 受击闪光球。`tint` 是**攻击者**的颜色——被谁打中就是谁的颜色。
///
/// # 尺寸（2026-12-07 缩小）
///
/// 上一版直径 `0.42 × 0.5~0.8` 再一路涨到 2.8 倍，实机是一个把单位整个
/// 盖住的黄球：它既挡住了"打的是谁"，也把"谁的伤害"糊成一片。
/// 现在半径 0.22、终态只放到 2.1 倍，光球退回"被打中的那一下"该有的尺寸——
/// 它是指示，不是主角。
pub(crate) fn spawn_flash(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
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
    let base = if strong { 0.45 } else { 0.30 };
    commands.spawn((
        Flash {
            age: 0.0,
            life: hold(if strong { 0.24 } else { 0.15 }),
            base,
        },
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::from_translation(at).with_scale(Vec3::splat(base)),
        // 注：真正的缩放由 `tick_flashes` 以 `Flash::base` 为基准逐帧写，
        // 这里给的是同一份初值——两者不一致会让第一帧"跳"一下。
    ));
}

pub(crate) fn tick_flashes(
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
