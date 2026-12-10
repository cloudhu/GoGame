//! 朝一个点匀速走：开战去程与收兵回位。
//!
//! 两条路共用一条判据——**用 `move_towards` 而不是 `lerp`**：后者每帧按比例逼近，
//! 帧率一变速度就变，而且永远到不了终点。收兵更极端：它是**状态切换**，
//! 一步到位，否则“回家”与“探身”最终停在哪取决于时序。

use bevy::prelude::*;

use super::*;

use crate::components::god::{DeadGod, GodRoot, March};
use crate::resources::board::{BoardShape, Roster};

/// 行军速度（世界单位/秒）。一格 1.3 单位，约 0.4 秒一格——
/// 足够让玩家看清"他们冲出去了"，又不至于等它走完才开打。
pub(crate) const MARCH_SPEED: f32 = 3.2;

/// 朝目标匀速靠近。用 `move_towards` 而不是 `lerp`：
/// 后者每帧按比例逼近，帧率一变速度就变，而且永远到不了终点。
pub(crate) fn march(time: Res<Time>, mut units: Query<(&March, &mut Transform)>) {
    let step = MARCH_SPEED * time.delta_secs();
    for (target, mut transform) in &mut units {
        transform.translation = transform.translation.move_towards(target.0, step);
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
pub(crate) fn march_home(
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
