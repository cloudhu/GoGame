//! 体力：+N，**可超上限**。

use crate::cards::*;

/// # 为什么不夹到上限
///
/// 与 `BorrowStamina` 同一条理由：超上限是一次性窗口，夹住等于
/// "说好给 6 点，实际只到 2 点"，而且不报错。玩家读到的是一句谎话，
/// 而账上没有任何痕迹能说明它为什么少。
pub(super) fn apply(n: u32, t: &mut EffectTable) -> String {
    t.stamina.current = t.stamina.current.saturating_add(n);
    format!("体力 +{n}（现 {}/{}）", t.stamina.current, t.stamina.max)
}
