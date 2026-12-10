//! 一次命中：飘字 + 前冲或弹道 + 光球 + 粒子 + 音效 + 震屏。
//!
//! 一臂里有六件事，但它们读的是**同一份配色**（`tint` / `grain` / `hit_color`）。
//! 拆成六个系统会让"飘字是青色、粒子是红色"重新变成可能——那是这个文件
//! 按事件分而不是按表现件分的理由。

use bevy::prelude::*;

use super::Canvas;
use crate::vfx::{
    Ballistic, damage_label, element_color, spawn_flash, spawn_float_text, spawn_lunge,
    spawn_projectile, spawn_sparks,
};

pub(super) fn play(
    attacker: u32,
    target: u32,
    damage: f32,
    crit: bool,
    crushed: bool,
    canvas: &mut Canvas,
) {
    // 配色先取：飘字、光球、粒子、前冲都用同一份，
    // 分开取会让"飘字是青色、粒子是红色"（改了一处忘另一处）。
    let tint = canvas.units.tint(attacker);
    let (label, color, size) = damage_label(damage, crit, crushed, tint);
    // 粒子的形态与配色跟着**攻击者的五行**走；没有就拿旧口径。
    let grain = canvas.units.grain(attacker);
    let hit_color = canvas.units.element(attacker).map_or(tint, element_color);

    // 两个锚点，不是同一个：
    // - `label_at` 要高（飘字得让开单位名与血条）
    // - `hit_at` 要贴在躯干上（光球是"打中这里"的指示）
    //
    // 上一版共用一个 `+Y 2.0`，于是光球悬在头顶一截高，
    // 读起来像"这个人头上冒了个泡"，而不是"这一下打在身上"。
    let attacker_entity = canvas.units.entity(attacker);
    let target_entity = canvas.units.entity(target);
    let (label_at, hit_at) = target_entity
        .and_then(|e| canvas.transforms.get(e).ok())
        .map_or((Vec3::ZERO, Vec3::ZERO), |t| {
            (t.translation + Vec3::Y * 1.9, t.translation + Vec3::Y * 0.5)
        });

    if let Some(layer) = canvas.layer() {
        spawn_float_text(&mut canvas.commands, layer, label_at, label, color, size);
    }

    // 近战前冲，远程走弹道。**二选一**：远程也前冲的话，
    // 玩家会看到"弓手冲到对方面前，箭才从原地飞出去"——
    // 两个动作各说一套，而它们本来只该有一件正在发生。
    let style = canvas.units.ballistic(attacker);
    if let (Some(a), Some(t)) = (attacker_entity, target_entity)
        && let (Ok(from), Ok(to)) = (canvas.transforms.get(a), canvas.transforms.get(t))
    {
        if style == Ballistic::Melee {
            spawn_lunge(&mut canvas.commands, a, from.translation, to.translation);
        } else {
            spawn_projectile(
                &mut canvas.commands,
                &mut canvas.meshes,
                &mut canvas.materials,
                from.translation + Vec3::Y,
                to.translation + Vec3::Y * 0.6,
                tint,
                style,
            );
        }
    }

    if target_entity.is_some() {
        spawn_flash(
            &mut canvas.commands,
            &mut canvas.meshes,
            &mut canvas.materials,
            hit_at,
            hit_color,
            crit || crushed,
        );
        spawn_sparks(
            &mut canvas.commands,
            &mut canvas.meshes,
            &mut canvas.materials,
            hit_at,
            hit_color,
            if crit || crushed { 12 } else { 6 },
            grain,
        );
    }

    // 命中音按**攻击者的五行**取。没有五行就不响——
    // 兜底成某一个元素会让"这场没有五行"听不出来。
    if let Some(sound) = crate::sfx::hit_sound(canvas.units.element(attacker)) {
        canvas.sfx.push(sound);
    }
    if crit || crushed {
        canvas.vfx.request_shake(if crushed { 0.16 } else { 0.09 });
    }
}
