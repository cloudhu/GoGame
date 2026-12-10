//! 选牌那一刻发生**一次**的效果（赊账）。
//!
//! # 为什么单独一条路径，而不是塞进 `TalentBonus`
//!
//! `TalentBonus` 的语义是"本局持续生效的修正"：属性、暴击、香火/波。
//! 它们的消费点是每帧或每次结算。赊账不是——它是一次交换，
//! 若混进那本账，任何一个"每次读账就应用一次"的消费点都会让它
//! **每帧 +20 体力**，而症状是"体力怎么花不完"。
//!
//! 所以即时效果显式走这个函数，且**只有选牌这一个入口**。

use tog_config::pilot::TalentEffect;
use tog_core::run::Run;

/// 结算一条**即时**天赋效果。返回值是给界面的一行结果说明：
/// 交换发生了多少，要报出来。
pub fn apply_instant(
    effect: TalentEffect,
    stamina: &mut crate::cards::Stamina,
    run: &mut Run,
) -> Option<String> {
    let TalentEffect::BorrowStamina { amount, flame_cost } = effect else {
        return None;
    };
    let lost = run.shrink_flame_max(flame_cost);
    // 饱和加而不是夹到 `max`：这张牌的卖点就是"本回合能多花"，
    // 夹到上限等于把 20 体力在 8/12 的局里削成 4 点。
    // 多出来的部分在下一回合 `start_round` 时被上限夹回——那是
    // "本回合内花掉"这句说明的实现，不是 bug。
    stamina.current = stamina.current.saturating_add(u32::from(amount));
    Some(format!(
        "体力 +{amount}（本回合花掉）· 神火上限 -{flame_cost}（收走 {lost} 点）"
    ))
}
