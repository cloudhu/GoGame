//! 棋盘几何：格多大、河多宽、格心在哪、点到了哪一格。
//!
//! 这里是**唯一**知道 `CELL` 的模块。摆模型、画格子、拾取三者都往下问它，
//! 于是“点右边格子、人站到左边”这类错只可能出自这一个文件。

use bevy::prelude::*;
use tog_config::Config;
use tog_core::combat::Side;

/// 单格世界单位。
///
/// 2.2 → 1.30：棋盘从九宫 3×3 扩到 8×8，格数涨到 7 倍，
/// 但**屏幕只有这么大**。格子必须缩到"一屏装得下 8×8"的量级，
/// 神像才不会被放大成贴图——角色高度仍是格宽的 0.45 倍，
/// 这个比例才是参考图里那个"人比格小一半"的手感，与格子的绝对值无关。
pub const CELL: f32 = 1.30;

/// 河界（楚河汉界）的宽度，世界单位。
///
/// 它不是一行格子，是两个半场之间的**间隙**——所以 `rooms.ron` 的 `rows` 必须是偶数，
/// 河宽也进不了配置：它不是平衡数值，是构图参数。
pub const RIVER: f32 = 0.70;

/// 棋盘形状（来自 `rooms.ron` 的 `board` 段）。
#[derive(Resource, Clone, Copy)]
pub struct BoardShape {
    /// 行数（**含双方**，河界夹在中间，不算一行）。
    pub rows: u8,
    /// 列数。
    pub cols: u8,
}

impl BoardShape {
    pub(crate) fn from_config(config: &Config) -> Self {
        Self {
            rows: config.rooms.board.rows,
            cols: config.rooms.board.cols,
        }
    }

    /// 单边行数。`rows` 是奇数时向下取整，多出来的那一行算远端。
    pub fn rows_per_side(&self) -> u8 {
        (self.rows / 2).max(1)
    }

    /// 棋盘总宽（世界单位）。
    pub fn width(&self) -> f32 {
        f32::from(self.cols) * CELL
    }

    /// 棋盘总深：两条边线之间含河界的距离。
    pub fn depth(&self) -> f32 {
        f32::from(self.rows) * CELL + RIVER
    }

    /// 世界行号的格心。`world_row` 0 = 远端（蓝方底线），`rows-1` = 近端。
    ///
    /// 上下半场各按自己的边线往里推 `(r + 0.5)` 格，中间自然是河界那条缝，
    /// 不需要把河宽摊进每一行——摊进去之后行距就不再等于 `CELL`，
    /// 摆模型和画格子会用两套加法，迟早对不上。
    pub fn cell_center(&self, world_row: u8, col: u8) -> Vec3 {
        let per_side = self.rows_per_side();
        let half_depth = self.depth() * 0.5;
        let world_row = world_row.min(self.rows.saturating_sub(1));
        let z = if world_row < per_side {
            -half_depth + (f32::from(world_row) + 0.5) * CELL
        } else {
            half_depth - (f32::from(self.rows - 1 - world_row) + 0.5) * CELL
        };
        let half_col = (f32::from(self.cols) - 1.0) * 0.5;
        Vec3::new((f32::from(col) - half_col) * CELL, 0.0, z)
    }

    /// 相对行号（0 = 该方最前排）→ 世界行号。
    ///
    /// 红方在下半场（z 为正，靠近相机），蓝方在上半场，两边都以"贴着河"为第 0 行。
    pub fn world_row(&self, side: Side, row: u8) -> u8 {
        let per_side = self.rows_per_side();
        let row = row.min(per_side.saturating_sub(1));
        match side {
            Side::Player => (per_side + row).min(self.rows.saturating_sub(1)),
            Side::Enemy => per_side.saturating_sub(1).saturating_sub(row),
        }
    }

    /// 站位（整备时）。`row` 是相对行号，与 `BoardPos` 同一套。
    pub fn seat(&self, side: Side, row: u8, col: u8) -> Vec3 {
        self.cell_center(
            self.world_row(side, row),
            col.min(self.cols.saturating_sub(1)),
        )
    }

    /// 世界坐标（XZ 平面）→ 格子。返回**世界行号**与列号。
    ///
    /// 这是 `cell_center` 的逆运算，也是布阵点击的唯一入口。
    /// 两个半场各用一套反算公式：河界是**间隙**而不是格子，用一条直线公式
    /// 统一映射的话，河带附近会算出一行"不存在的格子"，
    /// 点河面就意外上阵一尊——这种错不会 panic，只会让人觉得"点歪了也认"。
    ///
    /// 判定用 `round` 后回验：落在格子边缘 0.5 格内算命中，出界或落在河带返回 `None`。
    #[must_use]
    pub fn cell_at(&self, x: f32, z: f32) -> Option<(u8, u8)> {
        let col_f = x / CELL + (f32::from(self.cols) - 1.0) * 0.5;
        let col = col_f.round();
        if col < 0.0 || col > f32::from(self.cols.saturating_sub(1)) {
            return None;
        }
        if (col_f - col).abs() > 0.5 {
            return None;
        }

        let half_depth = self.depth() * 0.5;
        let per_side = self.rows_per_side();
        let last_row = f32::from(self.rows.saturating_sub(1));

        // 上半场（蓝方，z 为负）：从远端边线往里推 (r + 0.5) 格
        let up = (z + half_depth) / CELL - 0.5;
        let up_r = up.round();
        if up_r >= 0.0 && up_r <= f32::from(per_side.saturating_sub(1)) && (up - up_r).abs() <= 0.5
        {
            return Some((up_r as u8, col as u8));
        }

        // 下半场（红方，z 为正）：从近端边线往里推 (rows-1-r + 0.5) 格
        let down = last_row - ((half_depth - z) / CELL - 0.5);
        let down_r = down.round();
        if down_r >= f32::from(per_side) && down_r <= last_row && (down - down_r).abs() <= 0.5 {
            return Some((down_r as u8, col as u8));
        }

        None
    }

    /// 世界坐标 → **己方**相对行。敌方半场、河带、棋盘外一律 `None`。
    ///
    /// 布阵只能落在自己这半边（`docs/02 §7.1.2` 的整备约束）。
    /// 把"是不是己方"收进这里，点击处理就不必再记一次行号换算。
    #[must_use]
    pub fn player_cell_at(&self, x: f32, z: f32) -> Option<(u8, u8)> {
        let (world, col) = self.cell_at(x, z)?;
        let per_side = self.rows_per_side();
        if world < per_side {
            None
        } else {
            // `world_row` 是 `per_side + row`，所以减回去就是相对行
            Some((world - per_side, col))
        }
    }

    /// **规则层纵深 → 世界坐标**。这是"画面上站在哪"的唯一换算。
    ///
    /// # 为什么统一成 `per_side − front`（2026-12-07）
    ///
    /// `front` 是两根轴拼起来的一根连续轴：我方前排 0、敌方前排 1、敌方后排 3。
    /// 世界行号恰好也是连续的一根（0 = 远端底线 … rows−1 = 近端底线），
    /// 而两者的换算对**两方是同一个公式**：
    ///
    /// ```text
    /// 我方 row 2（front −2） → per_side + 2   （更靠后）
    /// 我方 row 0（front  0） → per_side       （贴河）
    /// 敌方 row 0（front  1） → per_side − 1   （贴河，另一侧）
    /// 敌方 row 2（front  3） → per_side − 3   （更远）
    /// ```
    ///
    /// 所以"近战冲过河"不需要任何特判：`front` 涨到 1 以上，世界行号自然
    /// 落进敌方半场。上一版在表现层模拟"向河推一格"（`march_target`），
    /// 那条路必然会与规则层各说各话——现在位置只有一个来源。
    ///
    /// 参数里没有 `side`：**换算对两方是同一个公式**（见上）。
    /// 留着它会让读者以为两侧有分支，而那个分支在这里不存在。
    pub fn front_seat(&self, front: i16, col: u8) -> Vec3 {
        let per_side = i16::from(self.rows_per_side());
        let last = i16::from(self.rows.saturating_sub(1));
        let world = (per_side - front).clamp(0, last);
        self.cell_center(world as u8, col.min(self.cols.saturating_sub(1)))
    }
}
