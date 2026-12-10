//! 远程弹道的轨迹数学。
//!
//! 纯函数，一个实体都不碰：三种轨迹的形状由这里决定，单测直接钉三类曲线。

use bevy::prelude::*;

/// 远程攻击的弹道形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ballistic {
    /// 近战：没有飞行物，只有前冲。
    Melee,
    /// 弓手：抛物线，中段最高。
    Arrow,
    /// 枪手 / 弩手：接近直射，只有一点下坠。
    Bolt,
    /// 法师：侧向弧线，像被引导过去。
    Spell,
}

/// 原型 + 伤害腿 + 射程 → 弹道。纯函数，单测直接钉三类轨迹。
///
/// # 为什么不用"打了多远"决定
///
/// 同一个人打远打近都是同一种武器。按距离算的话，弓手贴脸时会突然
/// 改成直射，而玩家看到的是"这个弓手换枪了"——攻击方式是**角色属性**，
/// 不是这一次的距离。
#[must_use]
pub(crate) fn ballistic_of(
    proto: tog_config::combat::ProtoKeyCfg,
    kind: tog_core::combat::DamageKind,
    range: u8,
) -> Ballistic {
    use tog_config::combat::ProtoKeyCfg;
    if kind == tog_core::combat::DamageKind::Magical {
        return Ballistic::Spell;
    }
    if proto == ProtoKeyCfg::Ranger {
        return Ballistic::Arrow;
    }
    if range >= 2 {
        return Ballistic::Bolt;
    }
    Ballistic::Melee
}

/// 一种弹道的数值参数。
///
/// **不含网格与材质**：那两个要 `Assets`，不是纯数据，也测不了。
/// 把数字单独拎出来，是为了让"弓手比枪手抛得高""尾迹别稀到只剩两点"
/// 这类性质能被单测直接钉住——它们此前埋在 `spawn_projectile` 的
/// 一个七元组里，改错任何一个都只有肉眼能发现。
#[derive(Debug, Clone, Copy)]
pub(crate) struct BallisticSpec {
    /// 中段抬升高度。
    pub arc: f32,
    /// 侧向弯曲幅度。
    pub lateral: f32,
    /// 飞完全程用多久（秒）。
    pub dur: f32,
    /// 尾迹落点的间隔（秒）。
    pub gap: f32,
    /// 尾迹光点的半径。
    pub dot_r: f32,
}

/// 弹道参数。近战没有飞行物，返回 `None`。
#[must_use]
pub(crate) fn ballistic_spec(style: Ballistic) -> Option<BallisticSpec> {
    match style {
        Ballistic::Melee => None,
        Ballistic::Arrow => Some(BallisticSpec {
            arc: 1.05,
            lateral: 0.0,
            dur: 0.20,
            gap: 0.016,
            dot_r: 0.055,
        }),
        Ballistic::Bolt => Some(BallisticSpec {
            arc: 0.10,
            lateral: 0.0,
            dur: 0.10,
            gap: 0.012,
            dot_r: 0.050,
        }),
        Ballistic::Spell => Some(BallisticSpec {
            arc: 0.45,
            lateral: 0.55,
            dur: 0.22,
            gap: 0.020,
            dot_r: 0.110,
        }),
    }
}

/// 弹道上的一点。`t` 在 0..=1。
///
/// 用"起点到终点的直线 + 竖直抛物线 + 侧向正弦"三条叠加：
/// 三者互相独立，所以"弓手更高一点"与"法师更弯一点"不会互相影响。
#[must_use]
pub(crate) fn ballistic_point(from: Vec3, to: Vec3, arc: f32, lateral: f32, t: f32) -> Vec3 {
    let base = from.lerp(to, t);
    let lift = Vec3::Y * (arc * 4.0 * t * (1.0 - t));
    let right = (to - from).cross(Vec3::Y).normalize_or_zero();
    let side = right * (lateral * (std::f32::consts::PI * t).sin());
    base + lift + side
}
