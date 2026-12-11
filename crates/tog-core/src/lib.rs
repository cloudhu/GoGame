//! 水浒108 · 核心规则层。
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
//! # 数值从哪来
//! 本 crate **不含任何平衡数值**。等级曲线、减免系数、帧率、超时、碾压参数
//! 都由 `crates/tog-config` 从 `config/*.ron` 读出后构造注入
//! （[`level::LevelCurve`] / [`level::Grades`] / [`level::XpCurve`] / [`combat::BattleRules`]）。
//!
//! 这是 `docs/07 §7` 的红线：「代码里不写死任何数值常数」。
//! 早先规则层持有 `const` 展开的倍率表与战斗常数，结果改一段斜率要同时改配置和代码，
//! 两份真理源必然漂移——哪怕它们当时相等，也没有任何机制阻止它们下次不等。
//!
//! # 模块
//! - [`level`]：等级倍率分段、质变节点、XP 曲线
//! - [`combat`]：确定性战斗（零随机、ATB 行动条、血量维度判定）
//! - [`rules`]：把上述参数打成一个可注入的 [`Rules`]
//! - [`power`]：战力（PV）与战斗属性的线性换算
//! - [`pilot`]：棋手 1–6 级的经验与天赋抽取（不含数值，曲线由配置注入）
//! - [`shop`]：商店抽取（阶位 → 类别 → 内容），随机源由调用方注入
//! - [`gear`]：装备运行时（整场加成 + 条件触发），把"每 N 次攻击"变成引擎执行的东西
//! - [`arts`]：战技（每尊神自带的一门条件触发），把"32 尊神只有 6 种打法"补上第三样东西
//! - [`run`]：单局推进（房 → 波 → 香火 → 全队等级），把"再打一场"变成"打到下一房"
//! - [`synergy`]：战斗内的词条连携（开战那一刻谁点亮谁）
//! - [`reversal`]：整备阶段的倒转链（跨回合滚等级，对标「三分倒转」）

#![forbid(unsafe_code)]
// 模块与公开类型均有文档；字段级 missing_docs 在原型阶段只会淹没真实警告，
// 故不开启。等 API 面稳定、准备对外复用时可重新打开。

pub mod arts;
pub mod combat;
pub mod enemy_ai;
pub mod gear;
pub mod level;
pub mod pilot;
pub mod power;
pub mod reversal;
pub mod role;
pub mod rules;
pub mod run;
pub mod shop;
pub mod synergy;

pub use arts::Art;
pub use combat::{
    Battle, BattleEvent, BattleResult, BattleRules, BoardPos, Crushing, DamageKind, Element,
    Elements, Mitigation, Side, Stats, Unit, element_mult,
};
pub use enemy_ai::{AiCard, AiCardKind, AiLevel, AiPlan, AiRole, AiSituation, AiTactic, AiWeights};
pub use gear::{Burst, GearStat, GearState, GearTrigger, Proc, Standing, Trigger};
pub use level::{
    CurveError, GradeGrant, GradeTier, Grades, LevelCurve, LevelRange, LevelSegment, XpCurve,
    personal_level,
};
pub use pilot::{Draft, LevelUp, MAX_LEVEL, PilotError, PilotProgress};
pub use power::PowerModel;
pub use reversal::{
    ChainRole, ChainRoles, ChainUnit, ReversalError, ReversalEvent, ReversalOutcome, ReversalRules,
};
pub use role::{BattleRole, Func, Reach};
pub use rules::Rules;
pub use run::{Outcome, RoomKind, Run, RunError, Step, WaveSpec, resonance_mult};
pub use shop::{CardKind, Picked, PityCfg, PityStreak, Request, ShopTable, Source};
pub use synergy::{SynergyEvent, SynergyRules, Tag, TagRule, TagSlot, TagStat, TagTarget, TagWhen};
