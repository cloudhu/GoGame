//! 一次阵亡：粒子散开，敌人消散，我方只是倒下。
//!
//! # 为什么"谁该消散"要写成纯函数
//!
//! 玩家的 `GodRoot` 是**局内实体**：它只在 `setup_board`（开局）与 `play_card`
//! （上阵）里生成，撤离只发生在出售与觉醒回手两条**玩家主动**的路径上。
//! 早先这里对双方都插 `Dissolve`，0.45 秒后 `despawn`：战斗单位每波从
//! `Roster` 重建，模型却没人重建——于是"战死后不来下一波"的玩家看到的是
//! 棋盘上永久少一个人，更没法把同名卡拖上去合成升级。规则层明明是对的，
//! 症状却长得像"复活机制坏了"，而报错一行都没有。
//!
//! 玩家阵亡的可观测面由 `board::animate_downs` 负责：倒下 90°，
//! 下一波开战自动扶正，实体始终留在棋盘上。

use bevy::prelude::*;
use tog_core::combat::Side;

use super::Canvas;
use crate::vfx::{ENEMY_TINT, spawn_dissolve, spawn_sparks};

/// 阵亡时这一方的模型是否要销毁。
#[must_use]
pub(crate) fn disposes_on_death(side: Side) -> bool {
    match side {
        Side::Player => false,
        Side::Enemy => true,
    }
}

pub(super) fn play(unit: u32, side: Side, canvas: &mut Canvas) {
    let Some(entity) = canvas.units.entity(unit) else {
        return;
    };
    let Ok(t) = canvas.transforms.get(entity) else {
        return;
    };
    let at = t.translation + Vec3::Y;
    let base = t.scale.x;
    let tint = if side == Side::Player {
        canvas.units.tint(unit)
    } else {
        ENEMY_TINT
    };
    let grain = canvas.units.grain(unit);

    if disposes_on_death(side) {
        spawn_dissolve(&mut canvas.commands, entity, base);
    }
    spawn_sparks(
        &mut canvas.commands,
        &mut canvas.meshes,
        &mut canvas.materials,
        at,
        tint,
        14,
        grain,
    );
    canvas.sfx.push(crate::sfx::Sfx::Death);
}
