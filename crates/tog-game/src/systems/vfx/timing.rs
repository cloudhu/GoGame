//! 播放节拍：多快播、播到哪了、还剩多少没播。
//!
//! 特效长什么样不在这里。这个文件只回答「什么时候轮到你」，
//! 以及一句全局口径：`TOG_VFX_HOLD` 让所有寿命同比拉长（[`hold`]）。

use bevy::prelude::*;
use std::collections::VecDeque;

use super::VisualEvent;

/// 两条事件之间的间隔。0.07s 既有连击感，又能逐个读清数字。
pub(crate) const PLAY_GAP: f32 = 0.07;

/// 一帧最多播几条。
///
/// 不封顶会让"掉一帧之后补偿式连播"变成一屏同时在跳的飘字；
/// 3 是「看得出连击」与「还数得清」之间的取值。
pub(crate) const MAX_PER_FRAME: usize = 3;

/// 震屏每秒衰减多少。
const SHAKE_DECAY: f32 = 0.55;

/// 播放节拍与全局状态。
#[derive(Resource)]
pub(crate) struct VfxState {
    /// 已经消费到战报的哪个下标。只前进不回退。
    pub(crate) cursor: usize,
    /// 翻译好、还没播的视觉事件。
    pub(crate) pending: VecDeque<VisualEvent>,
    /// 距离上一次投放积攒的时间。
    pub(crate) acc: f32,
    /// 震屏幅度。唯一的抬高入口是 [`VfxState::request_shake`]。
    shake: f32,
}

impl VfxState {
    /// 请求一次震屏。
    ///
    /// 取最大值而不是累加：同一帧里三连击各请求一次，
    /// 累加会让画面抖到连伤害数字都读不出来。
    pub(crate) fn request_shake(&mut self, amp: f32) {
        self.shake = self.shake.max(amp);
    }

    /// 这一帧要不要抖。`None` 表示不抖，调用方顺手把相机扶回原位。
    pub(crate) fn shake_amp(&self) -> Option<f32> {
        (self.shake > 0.0).then_some(self.shake)
    }

    /// 按帧时间衰减，返回衰减后的幅度。
    pub(crate) fn decay_shake(&mut self, dt: f32) -> f32 {
        self.shake = (self.shake - dt * SHAKE_DECAY).max(0.0);
        self.shake
    }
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

/// 一场新的战斗从零开始，不能接着播上一场的尾巴。
pub(crate) fn reset_vfx(mut vfx: ResMut<VfxState>) {
    *vfx = VfxState::default();
}

/// `TOG_VFX_HOLD` 时把存活时间拉长 8 倍（**只**为截图，不改尺寸与颜色）。
///
/// 8 倍是"够 `TOG_CAPTURE` 撞上"与"帧率不因此变慢"之间的取值：
/// 一次战斗里同时存在的闪光从个位数涨到几十个，再多就会拖慢 render。
pub(crate) fn hold(secs: f32) -> f32 {
    if crate::flags::get().vfx_hold {
        secs * 8.0
    } else {
        secs
    }
}
