//! 近战前冲：朝目标探身一记，再回原位。
//!
//! # 为什么它必须能被外部取消
//!
//! `Lunge` 每一帧都直接写 `Transform.translation`，而收兵走的是 `March` 的
//! `move_towards`。两者并存时，`tick_lunges` 会把刚扶回阵位的模型又拉回
//! 战斗中的位置；而它结束时还会 `insert(March(lunge.home))`，把那条**过期的**
//! 行军目标重新挂上。战斗已经结束，模型却停在河对岸——没有任何日志，
//! 只有玩家看见"回合都换了，人还没回来"。所以离开战斗时必须调 [`cancel_motion`]。

use bevy::prelude::*;

use crate::components::god::March;

/// 攻击者前冲。`home` 是冲完要回去的位置，结束时重新挂 `March` 让它继续推进。
#[derive(Component)]
pub(crate) struct Lunge {
    from: Vec3,
    to: Vec3,
    home: Vec3,
    age: f32,
    dur: f32,
}

/// 取消一条还在播的攻击前冲。
///
/// 调用点只有战斗退出的清理路径（`lifecycle`）：它必须在收兵系统写
/// `March` **之后**跑，否则刚挂上的行军目标会被这里留下的位置覆盖。
pub(crate) fn cancel_motion(commands: &mut Commands, entity: Entity) {
    commands.entity(entity).remove::<Lunge>();
}

pub(crate) fn spawn_lunge(commands: &mut Commands, entity: Entity, from: Vec3, target: Vec3) {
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

pub(crate) fn tick_lunges(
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
