//! 代理（Delegate）层。
//!
//! 把"外部事件"翻译成"世界内的意图"：键盘、鼠标、ESC、调试注入、截图命令。
//! 它们可以读世界状态来决定**要不要**转发，但不直接改规则数据——
//! 改数据必须经过 `systems/` 的域入口，否则同一条规则会有两份实现。
//!
//! # 为什么输入单独一层
//!
//! 自动演示（`TOG_AUTOPLAY`）与真人操作必须走同一条路径。把按键处理塞回
//! 各业务模块，就会出现"手动能买、自动买不了"这类只在一条路径上复现的 bug。

pub(crate) mod board_input;
pub(crate) mod esc;
pub(crate) mod flags;
pub(crate) mod input_sim;
pub(crate) mod inspector;
