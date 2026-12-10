//! 上浮的数字：UI 层，跟着世界坐标走。
//!
//! 它是唯一走 UI 而不走 3D 的特效——数字要清晰可读，透视缩放会让近处的字
//! 比远处大一圈，"这一下有多疼"就变成了"这一下离镜头多近"。
//! 代价是每帧一次 `world_to_viewport`，所以生命周期很短（0.85s）。

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::hud::text_style;

/// 飘字层根节点。铺满屏幕但不拦点击。
#[derive(Component)]
pub(crate) struct VfxLayer;

/// 一条上浮的伤害数字。
#[derive(Component)]
pub(crate) struct FloatText {
    world: Vec3,
    age: f32,
    life: f32,
}

pub(crate) fn setup_layer(mut commands: Commands) {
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

pub(crate) fn spawn_float_text(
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

pub(crate) fn tick_float_texts(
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
