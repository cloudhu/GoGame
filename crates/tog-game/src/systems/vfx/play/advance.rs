//! 一次推进：把规则层给的纵深换成世界坐标，交给 `March` 走过去。
//!
//! # 表现层不自己算"走一步有多远"
//!
//! `to` 是规则层给的纵深格。换算成世界坐标的只有 `BoardShape::front_seat`，
//! 而"怎么走过去"由 `board::march` 匀速处理。这里是两者的转接点，
//! 不是第二套坐标口径——多一套就会在换棋盘尺寸时对不齐，且没有任何报错。

use bevy::prelude::*;

use super::Canvas;
use crate::components::god::March;
use crate::vfx::spawn_sparks;

pub(super) fn play(unit: u32, to: i16, canvas: &mut Canvas) {
    let (Some(entity), Some(session)) = (canvas.units.entity(unit), canvas.units.session.as_ref())
    else {
        return;
    };
    let Some(idx) = session.battle.index_of(unit) else {
        return;
    };
    let col = session.battle.units[idx].pos.col;
    let target = canvas.shape.front_seat(to, col);
    canvas.commands.entity(entity).insert(March(target));
    // 脚下扬一点尘：否则"走过去"在两个出手之间几乎没有可读性，
    // 玩家只会觉得"这个单位怎么忽然换了个位置"。
    spawn_sparks(
        &mut canvas.commands,
        &mut canvas.meshes,
        &mut canvas.materials,
        target + Vec3::Y * 0.25,
        canvas.units.tint(unit),
        3,
        // 走位扬的是尘土，不是"他是什么元素"——
        // 用元素粒子会让"走过去"和"打了一下"看起来同一种事。
        None,
    );
}
