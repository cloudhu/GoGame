//! 淬炼石：+N，进铸造台的基础件预算。

use crate::cards::*;

/// 石料用 `saturating_add`：它是个 `u32`，理论上不该溢出，
/// 但"不该"不是"不会"——夹住比回绕成一个小数更接近玩家的直觉。
pub(super) fn apply(n: u8, t: &mut EffectTable) -> String {
    t.forge.stones = t.forge.stones.saturating_add(u32::from(n));
    format!("淬炼石 +{n}（现 {} 块）", t.forge.stones)
}
