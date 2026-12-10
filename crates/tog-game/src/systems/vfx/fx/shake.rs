//! 震屏：暴击与碾压时的相机位移。
//!
//! # 为什么用时间相位而不是随机数
//!
//! 同一场战斗重放时抖动必须一致，否则截图对不上、录屏也剪不齐。
//! 相位从 `time.elapsed_secs()` 来，抖动轨迹是确定的。
//!
//! # 为什么必须记 `home`
//!
//! 这个系统直接写 `Transform.translation`。不记原位的写法会让相机
//! 每帧在"上一次的位置"上继续偏移——抖完停在偏移量上，再也回不来。

use bevy::prelude::*;

use super::super::VfxState;

pub(crate) fn tick_shake(
    time: Res<Time>,
    mut vfx: ResMut<VfxState>,
    mut cameras: Query<&mut Transform, With<Camera>>,
    mut base: Local<Option<Vec3>>,
) {
    if vfx.shake_amp().is_none() {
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
    let amp = vfx.decay_shake(time.delta_secs());
    let Some(home) = *base else { return };
    // 用时间相位而不是随机数：同一种子下每次重放抖动一致，便于对账。
    let phase = time.elapsed_secs() * 61.0;
    let offset = Vec3::new((phase * 1.7).sin(), (phase * 2.3).cos(), 0.0) * amp;
    for mut transform in &mut cameras {
        transform.translation = home + offset;
    }
}
