//! 数字怎么写成字：文本、颜色、字号。
//!
//! 伤害与反应共用同一段"整数不带小数点"的口径——同一场战斗里写
//! `+4.0` 和 `-4` 会让两种数字看起来不是一回事。

use bevy::prelude::*;

use super::lighten;

/// 伤害飘字的文本、颜色与字号。
///
/// # 颜色编码的是**归属**，不是轻重（2026-12-07 改）
///
/// 上一版用颜色区分暴击/碾压（橙 / 红 / 白）。问题是同一击里颜色只能
/// 表达一件事，而"这一下是谁打的"在六人混战里更有用——轻重已经由
/// `暴` / `碾` 前缀和字号说清了，颜色再说一遍就是浪费一个通道。
///
/// 所以这里接 `tint`（攻击者的配色），暴击 / 碾压仅把字提亮一档：
/// 提亮让它在视觉上"跳"出来，但**不改变色相**——色相始终指向出手的人。
#[must_use]
pub(crate) fn damage_label(
    damage: f32,
    crit: bool,
    crushed: bool,
    tint: Color,
) -> (String, Color, f32) {
    let n = format_amount(damage);
    let color = if crit || crushed {
        lighten(tint, 0.35)
    } else {
        tint
    };
    if crushed {
        (format!("碾 {n}"), color, 20.0)
    } else if crit {
        (format!("暴 {n}"), color, 18.0)
    } else {
        (format!("-{n}"), color, 14.0)
    }
}

/// 数值的展示：整数值不带小数点，否则保留一位。
///
/// 伤害与反应飘字共用它，否则同一场里两种数字会写出两种精度。
#[must_use]
pub(crate) fn format_amount(v: f32) -> String {
    if v.fract() < 0.05 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}
