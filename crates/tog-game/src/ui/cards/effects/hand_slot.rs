//! 手牌槽：+N 格。

use crate::cards::*;

/// 格数是真的变长（`Hand.slots.push`），不是把某一格解锁。
///
/// 因此它**不可逆**：这一局多出来的格子不会回收。重开一局时
/// `reset_run_start` 重建整份手牌，格子数才会退回配置值。
pub(super) fn apply(n: u8, t: &mut EffectTable) -> String {
    for _ in 0..n {
        t.hand.slots.push(None);
    }
    format!("手牌槽 +{n}（现 {} 格）", t.hand.slots.len())
}
