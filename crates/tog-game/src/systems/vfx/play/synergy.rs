//! 一次词条连携：单位头顶冒一行金色小字。
//!
//! 用**金色**（不按阵营）：它表示"规则层刚刚给它加了东西"，
//! 与"谁打的"是两条信息，混用槽位色会让玩家以为这是一次攻击。
//! 也因此不用光球与粒子——打击感的表现会把属性变化读成一次伤害。

use bevy::prelude::*;

use super::Canvas;
use crate::vfx::spawn_float_text;

pub(super) fn play(unit: u32, tag: tog_core::Tag, pct: f32, canvas: &mut Canvas) {
    let Some(entity) = canvas.units.entity(unit) else {
        return;
    };
    let Ok(t) = canvas.transforms.get(entity) else {
        return;
    };
    let at = t.translation + Vec3::Y * 2.5;
    let Some(layer) = canvas.layer() else {
        return;
    };
    spawn_float_text(
        &mut canvas.commands,
        layer,
        at,
        format!("{} +{pct:.0}%", tag.name()),
        Color::srgb(1.00, 0.88, 0.55),
        9.0,
    );
}
