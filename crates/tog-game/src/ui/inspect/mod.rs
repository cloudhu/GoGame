//! 左上的检查面板：把指针下面那件东西讲清楚。
//!
//! # 五个文件各管一件事
//!
//! | 文件 | 管什么 | 一句话判据 |
//! |---|---|---|
//! | `target` | 什么能被指着看、怎么挂上去 | 只有它认识 `Inspectable` |
//! | `select` | 谁被悬停、谁被钉住 | 只有它能改 `Inspector` 的两个位 |
//! | `panel` | 面板的节点与每帧刷新 | 只有它 `Query` 到 `PanelText` |
//! | `dock` | 右侧装备栏 | 它不随悬停变，只看钉住 |
//! | `text` | 这段话该怎么说 | 没有 `Query`，输入 → `String` |
//!
//! # 为什么“刷新”和“文案”必须分开
//!
//! 这两件事的**变更频率**差了两个数量级，而耦合起来会互相拖：
//! 改一次措辞要重读一遍 145 行的刷新逻辑（里面全是 `Query` 与缓存），
//! 而改一次排版布局又要在中文长句里找光标。分开之后，`text/` 全是纯函数，
//! 可以在单测里直接断言字符串；`panel.rs` 只负责“第几行写什么”。
//!
//! # 依赖方向
//!
//! ```text
//! dock ─┐
//!       ├─▶ panel ─▶ text ─▶ (各目标一类文件)
//! target┘        ▲
//!                │
//!             select
//! ```
//!
//! `select` 不认识 `panel`：它只把“现在该看谁”算出来（[`Inspector::shown`]），
//! 至于那块面板长什么样、写几行字，是 `panel` 自己的事。

mod dock;
mod panel;
mod select;
mod target;
mod text;

pub(crate) use dock::*;
pub(crate) use panel::*;
pub(crate) use select::*;
pub(crate) use target::*;
pub(crate) use text::*;

#[cfg(test)]
mod tests;

use bevy::prelude::*;

use crate::run::Session;
use crate::state::SimSet;

// ── 插件 ────────────────────────────────────────────────────────────────

pub(crate) struct InspectPlugin;

impl Plugin for InspectPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Inspector>()
            .add_systems(Startup, (setup_panel, setup_gear_dock))
            .add_systems(Update, (refresh_panel.in_set(SimSet::Input), log_changes))
            // 局间重置：钉住上一局的天赋 / 手牌槽会指向新局不存在的东西。
            .add_systems(
                Update,
                clear_on_restart
                    .run_if(resource_changed::<Session>)
                    .in_set(SimSet::Input),
            );
    }
}
