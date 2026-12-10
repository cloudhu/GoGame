//! 阵亡消散：缩到零再销毁实体。
//!
//! # 谁该消散，不是一个画面喜好
//!
//! 敌人的模型每场都重新生成（`spawn_ready_enemies`），死了就该溶解消失；
//! 玩家的 `GodRoot` 属于**局内状态**，跨波复用，销毁就再也回不来。
//! 判据（`play::death::disposes_on_death`）因此被单测钉住——
//! 它此前只是某个 `if` 的隐含语义，改错了没有任何报错。

use bevy::prelude::*;

use crate::components::god::March;

/// 死亡消散：缩到零再销毁实体。战斗结束的清理仍会兜底。
#[derive(Component)]
pub(crate) struct Dissolve {
    age: f32,
    dur: f32,
    base: f32,
}

/// 让一个实体开始消散。
///
/// 顺手摘掉 `March`：行军每帧都在写 `Transform`，与这里的缩小叠在一起
/// 会让"消散"读成"一边缩一边被推着走"。
pub(crate) fn spawn_dissolve(commands: &mut Commands, entity: Entity, base: f32) {
    commands.entity(entity).remove::<March>().insert(Dissolve {
        age: 0.0,
        dur: 0.45,
        base,
    });
}

pub(crate) fn tick_dissolves(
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
