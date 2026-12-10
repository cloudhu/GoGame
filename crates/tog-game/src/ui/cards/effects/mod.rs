//! effects —— 七种效果载荷，各一个文件。
//!
//! # 一条判据
//!
//! 每个文件回答一个问题：**「这条载荷落在哪本账上，怎么落」**。
//! 它们之间没有共享状态——一个只碰香火，一个只碰石料，一个只碰体力……
//! 唯一的共同点是入参 [`EffectTable`]，而它们各自只取自己那几项。
//!
//! # 为什么不分派到七条系统
//!
//! 因为**分派依据是配置里的数据，不是实体的种类**。`EffectKind` 是
//! `shop.ron` 写的东西，七种效果共用同一条消费路径（同样地清账、
//! 同样地打日志、同样地给 toast）。拆成七条系统就要七条同构的
//! "清账 + 记日志"，而它们唯一的差别是一行 `match`。
//!
//! Shader 与规则的分界线在这里：**实体种类变化 → 拆系统；数据枚举变化 →
//! 拆函数。** 前者让调度器替你做分派，后者只是把一个长函数切成七段。

mod faith;
mod gear_drop;
mod hand_slot;
mod recruit;
mod stamina;
mod stone;
mod xp;

use super::*;

/// 把一条载荷落到它该落的账上，返回一行给玩家看的说明。
///
/// 返回 `String` 而不是直接写 toast：这一行同时进 toast 与控制台日志，
/// 而"写到哪里"由调用方决定——`effects/` 里的文件不需要知道 UI 存在。
pub(super) fn apply(kind: EffectKind, t: &mut EffectTable) -> String {
    match kind {
        EffectKind::Faith(n) => faith::apply(n, t),
        EffectKind::Stone(n) => stone::apply(n, t),
        EffectKind::Stamina(n) => stamina::apply(n, t),
        EffectKind::HandSlot(n) => hand_slot::apply(n, t),
        EffectKind::Gear(tier) => gear_drop::apply(tier, t),
        EffectKind::Xp(n) => xp::apply(n, t),
        EffectKind::RecruitHero => recruit::apply(t),
    }
}
