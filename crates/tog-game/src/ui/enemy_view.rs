//! 敌方阵列的表现：按 [`EnemyPreview`] 摆模型。
//!
//! `marching = false` 用于整备期（原地站着），`true` 用于开战（走向河岸）。
//! 两条路径共用这一个函数，否则“整备期看到的站位”与“开战时的起点”
//! 会各由一处代码决定，改了一处就对不上。

use bevy::prelude::*;

use crate::components::enemy::{EnemyMarker, EnemyView};
use crate::resources::enemy::EnemyPreview;

/// 生成敌方阵列。
///
/// `marching = false` 用于整备期（原地站着），`true` 用于开战（走向河岸）。
/// 两条路径共用这一个函数，否则「整备期看到的站位」和「开战时的起点」
/// 会各由一处代码决定，改了一处就对不上。
pub(crate) fn spawn_enemy_views(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    preview: &EnemyPreview,
    shape: &crate::board::BoardShape,
    marching: bool,
) {
    let body = meshes.add(Cylinder::new(0.36, 1.3));
    let head = meshes.add(Sphere::new(0.28));
    // 敌方配色：低饱和灰紫 + 暗红余烬。敌我识别的第一信号是**饱和度**，
    // 不是色相：亮酒红会和火行的饱和红在俯视下混成一片。
    let body_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.17, 0.15, 0.18),
        emissive: LinearRgba::rgb(0.07, 0.008, 0.015),
        perceptual_roughness: 0.85,
        ..default()
    });
    let head_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.30, 0.28, 0.30),
        perceptual_roughness: 0.90,
        ..default()
    });

    for unit in &preview.units {
        let base = shape.seat(tog_core::combat::Side::Enemy, unit.row, unit.col);
        let mut root = commands.spawn((
            EnemyView,
            EnemyMarker(unit.id),
            Transform::from_translation(base)
                .with_scale(Vec3::splat(crate::components::god::GOD_BASE_SCALE)),
            Visibility::default(),
        ));
        if marching {
            // 位置取自**规则层**的纵深，不再本地推一格。
            // 开战瞬间两者是同一个点，所以这一步等于"别动"——但写成
            // `front_seat` 而不是删掉，是为了让"位置只有一个来源"在代码里看得见。
            root.insert(crate::components::god::March(shape.front_seat(
                tog_core::combat::Unit::front_of(tog_core::combat::Side::Enemy, unit.row),
                unit.col,
            )));
        }
        // 悬停预览 + 单击钉住，与手牌 / 头顶牌走同一条通路。
        crate::inspect::attach(&mut root, crate::inspect::Target::Enemy(unit.id));
        root.with_children(|r| {
            r.spawn((
                Mesh3d(body.clone()),
                MeshMaterial3d(body_mat.clone()),
                Transform::from_xyz(0.0, 0.65, 0.0),
            ));
            r.spawn((
                Mesh3d(head.clone()),
                MeshMaterial3d(head_mat.clone()),
                Transform::from_xyz(0.0, 1.58, 0.0),
            ));
        });
    }
}
