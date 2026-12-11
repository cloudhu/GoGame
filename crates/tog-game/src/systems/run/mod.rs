//! 单局推进在游戏层的接线：把 [`tog_config::run::RunPlan`] 变成一个可玩的局。
//!
//! # 这一层负责什么、不负责什么
//! 推进的**判断**全在 `tog_core::run`（纯函数、可单测）；这里只做三件事：
//! 1. 启动时装配一次波次序列并建局（配置只在这一步被读）
//! 2. 在整备与结算两个时机，把"全队等级"这个派生量写回到每尊神身上
//! 3. 给 HUD 提供一句人话（"幕一 · 房 3/5 · 第 1/2 波"）
//!
//! # 等级为什么是派生量
//! 一局里，一尊神的等级 = **全队等级（香火折算）+ 同名卡转化来的额外等级**。
//! 它不独立存储，而是在每次结算后重算——否则"香火涨了但神没涨"和
//! "手改了等级但香火没动"这两种不一致会同时存在，而账面上都说得通。
//!
//! 这条口径还有个副作用：`=` / `Tab` 那两个调试键会被下一次结算覆盖回去。
//! 这正是想要的——调试键不该能污染真实的一局。
//!
//! # 文件分工
//!
//! ```text
//! session     当前这一局是什么（`Session` 资源的形状与几个只读问题）
//! power       战力这一本账：每人多少、全队多少、反过来是几级
//! resonance   羁绊这一本账：某行几个、该显示哪一行字
//! preview     整备阶段的敌情：三档判定 + 相克提示
//! tags        一尊神带进战斗的词条（本命 / 相生）
//! levels      把全队等级写回每尊神
//! reversal    倒转链：整备结束前跑一次，把涨的级记进 `Session`
//! boot        启动时建局（配置唯一被读的地方）
//! ```
//!
//! 依赖方向：`power → resonance`、`preview → power + resonance`、
//! `boot → session + levels`、`reversal → tags + session`。
//! `resonance` 与 `tags` 只读配置，谁都不依赖。

mod boot;
mod levels;
mod power;
mod preview;
mod resonance;
mod reversal;
mod session;
mod tags;

#[cfg(test)]
mod tests;

pub use levels::apply_levels;
pub use power::{god_pv, level_of_team_pv, team_pv};
pub use preview::{EnemyPreview, Verdict};
pub use session::Session;
pub use tags::{god_def, god_tags};

#[cfg(test)]
pub use session::build_run;

use bevy::prelude::*;

/// 单局插件。
pub struct RunPlugin;

impl Plugin for RunPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, boot::init_session)
            .add_systems(OnExit(crate::state::AppState::Reward), levels::sync_levels)
            // 开战前结算一次倒转，**紧接着**把等级写进阵容。
            //
            // 两步必须 `chain`：`resolve_reversal` 只改 `Session` 上的累积量，
            // 真正落到 `GodEntry::level` 的是 `sync_levels`。少这一步，
            // 玩家会在整备页看到"全队 +6 级"的日志，而这一场战斗用的还是旧等级
            // ——症状是"涨了但打起来没变"，且只持续一场。
            .add_systems(
                OnExit(crate::state::AppState::Ready),
                (reversal::resolve_reversal, levels::sync_levels).chain(),
            );
    }
}
