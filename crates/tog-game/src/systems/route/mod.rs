//! 地图路线：三幕十五位次，玩家在分叉口选下一条路。**门面**。
//!
//! # 三个问题，三个文件
//!
//! 这个模块原来是一个 1023 行的文件，里面住着三件事（`docs/39`）：
//!
//! | 文件 | 一句话 |
//! |---|---|
//! | [`model`] | 走过哪几站、下一站给三个什么选择（纯数据 + 规则） |
//! | [`panel`] | 把三个选择画成实体，收按键与点击 |
//! | [`autopick`] | 自动选路（`TOG_AUTOFLOW`） |
//!
//! 边界只有一条：`panel / auto → model`，反过来没有。
//! 这条边界让"换掉地图的表达方式"不必动选路规则。
//!
//! # 它解决的是什么
//!
//! 在此之前，一局的形状在开跑那一刻就定死了：`full_run()` 把三幕的波次
//! 一次装完，门位次**静默取第一个候选**（`tog_config::run` 的模块文档写着这条约定）。
//! 于是"路线"这东西在实机上不存在——玩家从来没有面对过一张图。
//!
//! 现在装配下沉到**一位**：玩家在分叉口选哪条路，那一段的波次才被追加进
//! [`Run`]（[`Run::append`]）。整局装配与逐位装配共用同一个 `slot_waves`，
//! 所以"走默认路线会得到和以前一模一样的局"是构造上成立的
//! （`逐位选路与整局装配一致` 钉着它）。
//!
//! # 为什么路线要单独成资源，而不是塞进 `Run`
//!
//! `Run` 在规则层，它只认识"波次序列 + 游标"。哪一站是战斗房、哪一站是
//! 分叉口、还剩几个位次——这些是**地图**的事，而地图的形状来自
//! `rooms.ron` 的 `acts`。`Run` 看不到配置，也不该看到：它是能被量具
//! 直接驱动的那一层，里面多一个 `Config` 字段，量具就得跟着造一份配置。
//!
//! # 非战斗房怎么办
//!
//! 选了非战斗房（事件 / 商店 / 献祭 / 神谕）**不打架**：那一段不产生波次，
//! 产出直接按 `room_types[].reward` 结算，然后留在图上接着选下一站。
//! 这样"绕开一场硬仗去换一笔资源"是一个真选择——代价是少了一段波次香火，
//! 收益是 [房间奖励](crate::route::Offer::gains)。
//!
//! 三个非战斗房（商店/献祭/神谕）当前都是**空房**：配置里奖励为 0、
//! 对应的 `grants` 也还没接线。界面上直接写"未实装"，不假装它有内容——
//! 与天赋里那些标 `Pending` 的卡同一条规矩。

use bevy::prelude::*;
use bevy::ui::{Display, GlobalZIndex};
use tog_config::Config;
use tog_core::run::{Outcome, WaveSpec};
use tog_core::{Run, rules::Rules};

use crate::ctx::Table;
use crate::hud::{INK, INK_DIM, INK_HOT, PANEL, text_style};
use crate::run::Session;
use crate::state::AppState;

// ── 子模块 ────────────────────────────────────────────────────────────

mod autopick;
mod model;
mod panel;

#[cfg(test)]
mod tests;

// 与 `ui/cards.rs` 同一条约定：子模块统一 `use super::*;`，这里把它们的项
// 收回门面，于是 `crate::route::X` 的历史路径全部照旧。
pub(crate) use autopick::*;
pub(crate) use model::*;
pub(crate) use panel::*;

/// 地图插件。
pub struct RoutePlugin;

impl Plugin for RoutePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Route>()
            .init_resource::<MapAutoTimer>()
            .add_systems(Startup, setup_map_panel)
            .add_systems(
                Update,
                (
                    // 与前两屏同一条纪律：**不挂** `in_state(Map)`，
                    // 因为"离开地图时把面板收起来"也是它的职责，挂上去就没人做了。
                    // 挂的是 `map_dirty`：它把 `state.is_changed()` 也算进来，
                    // 进出两个方向都能跑到，而地图里静止的那几百帧一次都不跑。
                    refresh_map.run_if(map_dirty),
                    map_keys
                        .in_set(crate::state::SimSet::Input)
                        .run_if(in_state(AppState::Map)),
                    auto_pick.run_if(in_state(AppState::Map)),
                ),
            );
    }
}
