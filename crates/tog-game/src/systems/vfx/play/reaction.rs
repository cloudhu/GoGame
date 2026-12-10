//! 一次元素附着或反应。
//!
//! # 为什么它不是 `Hit` 的一个参数
//!
//! 反应发生在**伤害结算之内**（蒸发折算进主伤害）或**紧随其后**（爆发补一段）。
//! 若只靠命中播，玩家看到的是"伤害数字变大了"，而说不出"为什么变大"——
//! 那正是元素反应这条机制最该被读懂的地方。
//!
//! # 四种反应的画法各自不同，因为它们在规则里的地位不同
//!
//! | 反应 | 飘字 | 粒子 | 挂在哪 |
//! |---|---|---|---|
//! | 附着 | 无 | 4 颗 | 目标（要看得见但不抢戏） |
//! | 爆发 | 有，带数值 | 16 颗 + 震屏 | 目标（它是独立一段伤害） |
//! | 蒸发 | 有，没数值 | 10 颗 | 目标（伤害已折进主伤害） |
//! | 滋生 | 有，带数值 | 8 颗 | **攻击者**（回血落在攻方） |

use bevy::prelude::*;
use tog_core::combat::ReactionKind;

use super::Canvas;
use crate::vfx::{element_color, format_amount, lighten, spawn_float_text, spawn_sparks};

pub(super) fn play(
    attacker: u32,
    target: u32,
    kind: ReactionKind,
    element: tog_core::Element,
    amount: f32,
    canvas: &mut Canvas,
) {
    let grain = Some(crate::vfx::Grain::of(element));
    let color = element_color(element);
    // 声音先响：哪怕是"目标已经不在场"这种边角情况，
    // 反应也确实发生过——静音会让玩家以为规则没跑。
    if let Some(sound) = crate::sfx::reaction_sound(kind) {
        canvas.sfx.push(sound);
    }
    let Some(t) = canvas
        .units
        .entity(target)
        .and_then(|e| canvas.transforms.get(e).ok())
    else {
        return;
    };
    let at = t.translation + Vec3::Y * 0.9;
    let layer = canvas.layer();
    let target_top = t.translation + Vec3::Y * 2.4;

    match kind {
        // 附着：一小圈元素粒子。它要"看得见但不抢戏"——
        // 附着每两次命中就有一次，做大了整场都在放烟花。
        ReactionKind::Attach => {
            spawn_sparks(
                &mut canvas.commands,
                &mut canvas.meshes,
                &mut canvas.materials,
                at,
                color,
                4,
                grain,
            );
        }
        // 爆发：一段独立的伤害，所以给足粒子与震屏。
        // 飘字用元素色而不是归属色：这条信息说的是"什么属性炸了"。
        ReactionKind::Burst => {
            spawn_sparks(
                &mut canvas.commands,
                &mut canvas.meshes,
                &mut canvas.materials,
                at,
                color,
                16,
                grain,
            );
            if let Some(layer) = layer {
                spawn_float_text(
                    &mut canvas.commands,
                    layer,
                    target_top,
                    format!("{} · {}", kind.name(), format_amount(amount)),
                    lighten(color, 0.15),
                    15.0,
                );
            }
            canvas.vfx.request_shake(0.12);
        }
        // 蒸发：伤害已经折进主伤害，所以这里只报一句"为什么更疼"。
        ReactionKind::Vaporize => {
            spawn_sparks(
                &mut canvas.commands,
                &mut canvas.meshes,
                &mut canvas.materials,
                at,
                color,
                10,
                grain,
            );
            if let Some(layer) = layer {
                spawn_float_text(
                    &mut canvas.commands,
                    layer,
                    target_top,
                    kind.name().to_string(),
                    lighten(color, 0.2),
                    13.0,
                );
            }
        }
        // 滋生：回血落在**攻击者**身上，所以粒子挂攻方。
        ReactionKind::Nurture => {
            let (pos, on_attacker) = canvas
                .units
                .entity(attacker)
                .and_then(|e| canvas.transforms.get(e).ok())
                .map_or((at, false), |a| (a.translation + Vec3::Y * 0.9, true));
            spawn_sparks(
                &mut canvas.commands,
                &mut canvas.meshes,
                &mut canvas.materials,
                pos,
                color,
                8,
                grain,
            );
            if on_attacker && let Some(layer) = layer {
                spawn_float_text(
                    &mut canvas.commands,
                    layer,
                    pos + Vec3::Y * 1.6,
                    format!("{} +{}", kind.name(), format_amount(amount)),
                    lighten(color, 0.2),
                    12.0,
                );
            }
        }
    }
}
