//! 顶栏 / 侧栏 / 战报：把规则层的数字搬上屏幕。
//!
//! # 五个文件各管一件事
//!
//! | 文件 | 管什么 | 一句话判据 |
//! |---|---|---|
//! | `slot` | 有哪几格、每格的缓存位 | 只有它知道 `COUNT` |
//! | `build` | 开局把六格建出来（只跑一次） | 只有它 `spawn` 文本节点 |
//! | `refresh` | 什么时候刷、怎么刷 | 只有它写 `Text` |
//! | `click` | 「开战」按钮按下之后 | 只有它碰 `AppState` |
//! | `text` | 一段数字怎么排成字 | 纯函数，无 `Query` |
//!
//! # 为什么「建」与「刷」必须分开
//!
//! 建是一次性的，刷是每帧的。混在一起时最常见的错是**每帧重建**——
//! 而症状不是变慢，是"点了没反应"：实体被换掉，picking 与拖拽都断了。
//! 分开之后，"每帧只写 `Text` 组件"是一条可以看图检查的规矩。
//!
//! # 缓存是这一块的性能来源
//!
//! [`HudCache`] 一比"变了才写"。没有它，17 个 `format!` 每帧各拼一遍——
//! 那是本项目里唯一一处"每帧分配"会随波次线性增长的地方
//! （波次数字一位数变两位数时最明显）。

/// HUD 插件。
mod build;
mod click;
mod refresh;
mod slot;
mod text;

pub(crate) use build::*;
pub(crate) use click::*;
pub(crate) use refresh::*;
pub(crate) use slot::*;
pub(crate) use text::*;

use super::*;

pub struct HudPlugin;
