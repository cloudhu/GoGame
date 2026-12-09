//! 组件（Component）层。
//!
//! 组件只描述"这个实体现在是什么样"，**不含行为**。任何"该做什么"都写在
//! `systems/` 里。**实体之间的差别全部在这里**：`Entity(u64)` 只是个编号，
//! 挂 `HeroFace` 还是 `GearFace`，才决定它是英雄牌还是装备牌。
//!
//! # 命名
//!
//! - 数据组件用名词：`GodRoot`、`March`、`DeadGod`；
//! - 状态组件用 `XxxState`：`PrepareState` / `WarState` / `DiedState`；
//! - 纯标记用短名词，不加 `Component` 后缀（Bevy 生态惯例）。
//!
//! 一个实体同一时刻只应命中一个状态组件。这条不变量由
//! `systems::lifecycle::sync_god_lifecycle` 独家维护，别处只读。

pub(crate) mod card;
pub(crate) mod enemy;
pub(crate) mod god;
