//! 系统（System）层。
//!
//! 每个模块是一个业务域的系统集合，并自带 `Plugin` 负责注册顺序。
//! 系统只通过查询组件 / 读写资源来改变世界，不持有跨帧状态——
//! 跨帧状态必须落成组件或资源，否则热重载与单测都会漏掉它。
//!
//! # 与 `resources/` 的分工
//!
//! `resources/` 持有状态，`systems/` 决定"每一帧变成什么"。
//! 两边都写同一个字段是最常见的 ECS 事故，例如等级缩放：
//! 生成时给初值，之后只允许 `apply_level_visuals` 写。

pub(crate) mod board;
pub(crate) mod card_view;
pub(crate) mod deploy;
pub(crate) mod enemy_ai;
pub(crate) mod enemy_pilot;
pub(crate) mod enemy_preview;
pub(crate) mod forge;
pub(crate) mod gear;
pub(crate) mod lifecycle;
pub(crate) mod params;
pub(crate) mod pilot;
pub(crate) mod route;
pub(crate) mod run;
pub(crate) mod sale;
pub(crate) mod settle;
pub(crate) mod sfx;
pub(crate) mod state;
pub(crate) mod vfx;
