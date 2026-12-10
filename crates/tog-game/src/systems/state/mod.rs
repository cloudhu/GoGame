//! 单局流程：状态机、一场战斗的记录、推进、结算与预览数值。**门面**。
//!
//! # 六个问题，六个文件
//!
//! 这个模块原来是一个 1796 行的文件，里面住着六件事（`docs/39`）：
//!
//! | 文件 | 一句话 |
//! |---|---|
//! | [`app_state`] | 有哪些阶段、这些阶段里系统按什么顺序串 |
//! | [`session`] | 一场战斗的记录：战报与推进态 |
//! | [`flow`] | 玩家此刻该看到哪个阶段（开战 / 结算后 / 重开 / 下一房） |
//! | [`battle`] | 一场战斗的开与推进：喂单位、按帧推进、清场 |
//! | [`settle`] | 出结果之后：胜负、战利品、装备与香火 |
//! | [`stats`] | 面板上那个"打起来会是多少"的预览 |
//!
//! 依赖是单向的：`flow → battle → settle`，`stats` 谁都不依赖（也不被谁依赖）。
//! `flow` 只回答"去哪个阶段"，不碰敌人也不碰结算；`settle` 一次算完，
//! 中途不读世界。这两条边界是这个模块能被单测的前提。
//!
//! # 为什么状态分两层
//!
//! # 为什么分两层
//! `docs/07 §2` 要求"四阶段流转"（整备 → 交战 → 结算 → 下一房）。四阶段是**玩家可见**的，
//! 但战斗本身还有"未开始 / 推进中 / 已出结果"三个内部状态，玩家不关心却决定系统行为。
//! 塞进同一个枚举会让"整备"和"战斗推进中"这两个毫不相干的检查出现在同一个 match 里。
//!
//! 所以用 Bevy 的 `States` + `SubStates`：`TurnPhase` 只在 `AppState::Battle` 存在，
//! 离开战斗时自动作废，不需要手写清理。
//!
//! # 战斗状态为什么放在 Resource 而不是组件
//! 与 `board.rs` 同一条理由：战斗是确定性的，而 ECS 调度并行、顺序靠显式约束维持。
//! 把 ATB 累加拆进多个系统会让确定性"运行时才成立"。这里只保留一个 `BattleSession`，
//! 推进逻辑在一个系统里跑完。

use bevy::prelude::*;
use std::collections::VecDeque;
use tog_config::party::{PartyFile, UnitSnap};
use tog_core::combat::{Battle, BattleEvent, BattleResult, BoardPos, Side, Unit};
use tog_core::run::{Outcome, WaveSpec};

use crate::components::god::{GodRoot, March};
use crate::ctx::{Sources, Table};
use crate::data::GameData;
use crate::gear::GearPool;
use crate::pilot::Pilot;
use crate::resources::board::{BoardShape, GodEntry, Roster};
use crate::run::Session;

// ── 子模块 ────────────────────────────────────────────────────────────

mod app_state;
mod battle;
mod flow;
mod session;
mod settle;
mod stats;

#[cfg(test)]
mod tests;

// 与 `ui/cards.rs` 同一条约定：子模块统一 `use super::*;`，这里把它们的项
// 收回门面，于是 `crate::state::X` 的历史路径全部照旧。
pub(crate) use app_state::*;
pub(crate) use battle::*;
pub(crate) use flow::*;
pub(crate) use session::*;
pub(crate) use settle::*;
pub(crate) use stats::*;
