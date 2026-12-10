//! 几何：格心间距、红蓝镜像、反算回自己、河带不落格。
//!
//! 这一组断言守的是同一条不变量——**摆模型与拾取同源**。
//! 两边各写一套公式的症状不是 panic，而是"点右边的格子，人站到左边"，
//! 且只在河界附近偏、越靠边越明显。

use super::shape;
use crate::board::{CELL, RIVER};
use tog_core::combat::{Side, Unit};

#[test]
fn 每方三十二格() {
    let s = shape();
    assert_eq!(s.rows_per_side(), 4);
    assert_eq!(s.rows_per_side() * s.cols, 32);
}

/// 河界只在两个半场交界处撑开一格，别处行距必须严格等于 `CELL`。
/// 这条断言守的是"格心不能靠累加算"：一旦有人把行距写成
/// `(depth - RIVER) / rows`，河界那一段就会被均摊成微小偏移，
/// 摆模型和画格子会开始差几毫米——肉眼看不出来，但拾取会错格。
#[test]
fn 河界只在一处撑开() {
    let s = shape();
    for row in 0..s.rows - 1 {
        let dz = (s.cell_center(row + 1, 0).z - s.cell_center(row, 0).z).abs();
        let expect = if row + 1 == s.rows_per_side() {
            CELL + RIVER
        } else {
            CELL
        };
        assert!(
            (dz - expect).abs() < 1e-4,
            "第 {row} 与 {} 行的间距是 {dz}，应为 {expect}",
            row + 1
        );
    }
}

#[test]
fn 红蓝关于河心对称() {
    let s = shape();
    for row in 0..s.rows_per_side() {
        for col in 0..s.cols {
            let player = s.seat(Side::Player, row, col);
            let enemy = s.seat(Side::Enemy, row, col);
            assert!((player.x - enemy.x).abs() < 1e-6, "同相对行应在同一列");
            assert!(
                (player.z + enemy.z).abs() < 1e-6,
                "同相对行应关于河心镜像：{player:?} vs {enemy:?}"
            );
        }
    }
}

/// 前排（相对行 0）的格子边缘正好压在河岸上。
#[test]
fn 双方前排贴着河岸() {
    let s = shape();
    let gap = RIVER * 0.5 + CELL * 0.5;
    assert!((s.seat(Side::Player, 0, 0).z - gap).abs() < 1e-4);
    assert!((s.seat(Side::Enemy, 0, 0).z + gap).abs() < 1e-4);
}

/// **规则位置的起点必须是座位本身**。
///
/// 这条是"画面与规则只有一套位置"的守门测试：`front` 由 `row` 推出，
/// 再换回世界坐标必须正好落回 `seat`。差一点点都不会报错，
/// 只会让每个单位在开战瞬间"抖一下"或"站错半格"。
#[test]
fn 纵深起点与座位重合() {
    let s = shape();
    for row in 0..s.rows_per_side() {
        for col in 0..s.cols {
            let p = s.front_seat(Unit::front_of(Side::Player, row), col);
            let e = s.front_seat(Unit::front_of(Side::Enemy, row), col);
            assert!(
                p.distance(s.seat(Side::Player, row, col)) < 1e-4,
                "红方 row {row} col {col}"
            );
            assert!(
                e.distance(s.seat(Side::Enemy, row, col)) < 1e-4,
                "蓝方 row {row} col {col}"
            );
        }
    }
}

/// 推进一格 = 世界坐标正好走一格，方向朝对面。
#[test]
fn 推进一格正好一格深() {
    let s = shape();
    for row in 0..s.rows_per_side() {
        let seat = s.seat(Side::Player, row, 3);
        let front = Unit::front_of(Side::Player, row);
        let next = s.front_seat(front + Side::Player.forward(), 3);
        assert!(next.z < seat.z, "红方应朝 z 减小的方向推进");
        // 跨河的那一步是 `CELL + RIVER`：河界是格与格之间的**间隙**，
        // 不是一格（见 `cell_center` 的注释）。这不是误差，是地形。
        let step = seat.z - next.z;
        let cross = front == 0;
        let want = if cross { CELL + RIVER } else { CELL };
        assert!(
            (step - want).abs() < 1e-4,
            "row {row} 推进一格实际差 {step}，应为 {want}（跨河多一个河宽）"
        );
    }
}

/// 纵深极端值必须被钳在棋盘内：宁可站错一排，也不能把单位画到棋盘外面。
#[test]
fn 纵深极端值不出棋盘() {
    let s = shape();
    let far = s.front_seat(i16::from(s.rows) + 3, 3);
    assert!(
        (far.z - s.cell_center(0, 3).z).abs() < 1e-4,
        "推得太深应钳到远端底线（实际 z = {}）",
        far.z
    );
    let back = s.front_seat(-99, 3);
    assert!(
        (back.z - s.cell_center(s.rows - 1, 3).z).abs() < 1e-4,
        "退得太远应钳到近端底线（实际 z = {}）",
        back.z
    );
}

/// 拾取必须与摆模型同源：每个格心反算回来必须还是它自己。
/// 一旦两边各写一套公式，症状是"点右边的格子，人站到左边"——
/// 而且只在河界附近偏，越靠边越明显。
#[test]
fn 格心反算回自己() {
    let s = shape();
    for world in 0..s.rows {
        for col in 0..s.cols {
            let p = s.cell_center(world, col);
            assert_eq!(
                s.cell_at(p.x, p.z),
                Some((world, col)),
                "世界行 {world} 列 {col} 反算失败（格心 {p:?}）"
            );
        }
    }
}

/// 布阵只认己方半场；敌方格子在画面上点得到，但不该能往上放人。
#[test]
fn 只有己方半场能被点中() {
    let s = shape();
    for row in 0..s.rows_per_side() {
        for col in 0..s.cols {
            let mine = s.cell_center(s.world_row(Side::Player, row), col);
            assert_eq!(
                s.player_cell_at(mine.x, mine.z),
                Some((row, col)),
                "己方相对行 {row} 列 {col}"
            );
            let theirs = s.cell_center(s.world_row(Side::Enemy, row), col);
            assert_eq!(
                s.player_cell_at(theirs.x, theirs.z),
                None,
                "敌方相对行 {row} 列 {col} 不该可放置"
            );
        }
    }
}

/// 河带不是格子。如果反算用一条直线覆盖整块棋盘，
/// 河心会被算成"第 4 行"，点水面就凭空上阵一尊。
#[test]
fn 河带与棋盘外不落格() {
    let s = shape();
    for z in [-0.30, -0.15, 0.0, 0.15, 0.30] {
        assert_eq!(s.cell_at(0.0, z), None, "河带 z={z} 不该命中");
    }
    let mid = s.cell_center(4, 4);
    assert_eq!(s.cell_at(mid.x, -s.depth()), None, "远端之外");
    assert_eq!(s.cell_at(mid.x, s.depth()), None, "近端之外");
    assert_eq!(s.cell_at(s.width(), mid.z), None, "右侧之外");
    assert_eq!(s.cell_at(-s.width(), mid.z), None, "左侧之外");
}

/// 格内偏移（不到半格）仍归本格——拾取不能要求点得正中。
#[test]
fn 格内偏移仍归属本格() {
    let s = shape();
    let p = s.cell_center(6, 4);
    // CELL = 1.3，半格 0.65；±0.6 还在格内
    for dx in [-0.6f32, -0.2, 0.2, 0.6] {
        for dz in [-0.6f32, 0.2, 0.6] {
            assert_eq!(
                s.cell_at(p.x + dx, p.z + dz),
                Some((6, 4)),
                "偏移 ({dx}, {dz}) 应仍属本格"
            );
        }
    }
}
