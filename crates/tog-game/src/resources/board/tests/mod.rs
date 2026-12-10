//! 棋盘域的单测，按被测模块分文件。
//!
//! `shape` 全是几何（格心、反算、河带），`roster` 全是阵容与账本
//! （容量、上阵、合成换锦囊）。两者共用的小夹具 [`shape`] 放在这里。

mod roster;
mod shape;

/// 8×8 的标准棋盘，与 `rooms.ron` 一致。
pub(super) fn shape() -> crate::board::BoardShape {
    crate::board::BoardShape { rows: 8, cols: 8 }
}
