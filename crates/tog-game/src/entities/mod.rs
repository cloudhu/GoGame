//! 实体（Entity）装配层。
//!
//! 这里的模块回答一个问题：**一尊神 / 一个敌人 / 一块棋盘，由哪些组件拼出来**。
//! 它们负责 `spawn` 与"把配置投影成实体"，不负责每帧推进规则。
//!
//! # 边界
//!
//! - 可以读 `Config` / `Rules`，可以在 `spawn` 时一次性算好派生字段；
//! - 不写每帧逻辑，不读输入，不做 UI 布局；
//! - 需要持续变化的量（等级、位置、存活）一律留给 `systems/`。
//!
//! 当前 `board` 仍带着一批系统（`setup_board` / `handle_input` 等），
//! 这是迁移期的已知债务，见 `docs/32-ECS代码规范.md` §5。

pub(crate) mod board;
pub(crate) mod card;
pub(crate) mod enemy_preview;
