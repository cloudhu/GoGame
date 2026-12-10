//! 棋手层：局内 1–6 级、人口上限、天赋记录。
//!
//! # 这一层为什么在 game 而不在 core
//!
//! 规则（加经验、连升、抽候选）在 `tog_core::pilot` 里，那里零依赖、可秒级单测。
//! 本模块只做三件事：从配置装配一个 `Pilot`、把等级翻成这一局的上限、
//! 记录已经拿过的天赋。
//!
//! 把它独立成模块而不是塞进 `cards`：体力与棋手共用同一笔预算，
//! 但它们的**规则**不是一个东西。写在一起之后，下一个改体力的人会顺手改到棋手，
//! 而这两处的失败模式完全不同——体力算错是"多买一张牌"，棋手算错是"整局少一个人"。
//!
//! # 等级从哪来
//!
//! 正常路径是经验（每波 +2、花 2 体力买 2 经验）。
//! `TOG_DEMO_PILOT_LV=n` 可强制指定，供截图与"直接从后期开始试"。
//!
//! # 这里没有"已拿的天赋"之外的东西
//!
//! 天赋三选一需要"升级时弹三个候选"的界面与"选了立刻生效"的消费点。
//! 前者要 UI，后者要战斗层的属性乘区——两样都还没有。
//! 所以本资源只记等级与身份，不记天赋效果本身：**记了却没人读的字段，
//! 下一个人会以为它在生效**。等三选一做起来时再加，那时它一加就有消费者。
//!
//! # 文件分工
//!
//! ```text
//! types      值对象：一次加经验的结果、一次三选一、一条人口修正
//! state      资源的形状 / 装配 / 退回开局
//! level      等级表怎么读（人口基础、商店阶位、还差多少经验、补一管要多少体力）
//! capacity   人口这一本账（基础 + 修正 → 有效上限）
//! xp         经验这一本账（返还、连升、排队）
//! talent     天赋这一本账（聚合、候选、选取）
//! economy    棋手的代价与收益怎么落到一局上（体力、神火、淬炼）
//! instant    选牌那一刻发生一次的效果（赊账）
//! env        开发期开关（`TOG_DEMO_PILOT*`）
//! ```
//!
//! 依赖方向：`level ← capacity`、`level + talent ← xp`、`state ← 其余全部`。
//! `economy` 与 `instant` 只读配置与 `Run`，谁都不依赖。

mod capacity;
mod economy;
mod env;
mod instant;
mod level;
mod state;
mod talent;
mod types;
mod xp;

#[cfg(test)]
mod tests;

/// 对外的四个出口。
///
/// `capacity` / `economy` / `xp` 三个文件里只有 `impl Pilot` 块，没有独立条目，
/// 所以它们不出现在这里——**方法的可见性跟着结构体走**，不需要再导出一次。
pub use instant::apply_instant;
pub use level::xp_curve;
pub use state::Pilot;
pub use talent::talent_locked;
pub use types::{CapacityMod, TalentOffer, XpBonus, XpGain};
