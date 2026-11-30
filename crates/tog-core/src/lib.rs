//! 万神黄昏 · 核心规则层。
//!
//! # 分层原则
//! 这个 crate **不依赖 Bevy，也不依赖任何外部 crate**。
//! 它是游戏规则的唯一真理源；Bevy 只负责把它的状态画出来、把它的决策接进来。
//!
//! 这么分层的实际理由：
//! - 单测秒级完成，数值改动可以立刻验证（前两轮已经证明推演不可靠）
//! - 同一个引擎可以被 `tools/sim` 这类无界面模拟器复用，模拟与实机不会两套逻辑
//! - 规则层无法"偷偷"依赖渲染顺序或帧率，确定性问题在编译期就被挡住
//!
//! # 模块
//! - [`level`]：等级倍率分段、质变节点、XP 曲线
//! - [`combat`]：确定性战斗（零随机、ATB 行动条、血量维度判定）

#![forbid(unsafe_code)]
// 模块与公开类型均有文档；字段级 missing_docs 在原型阶段只会淹没真实警告，
// 故不开启。等 API 面稳定、准备对外复用时可重新打开。

pub mod combat;
pub mod level;

pub use combat::{Battle, BattleResult, BoardPos, Side, Stats, Unit};
pub use level::{Grade, MAX_LEVEL, MIN_LEVEL, cumulative_xp, level_mult};
