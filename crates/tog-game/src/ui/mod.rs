//! UI 层。
//!
//! 只做"把资源投影成界面"与"把点击翻译成请求"，不改规则数据本身：
//! 按钮的 observer 发请求，真正的写入由 `systems/` 里的域系统完成。
//! 这条分工让同一份规则能被键盘、鼠标与自动演示三条入口复用。
//!
//! # 布局与状态分离
//!
//! 常驻面板用「根节点 + `Display` 切换」，动态列表用「重建子树」。
//! 两者不要混：常驻面板重建会丢 picking 连击计数（见 `cards::CardBorder` 的注释）。

pub(crate) mod board_view;
pub(crate) mod card_text;
pub(crate) mod cards;
pub(crate) mod enemy_view;
pub(crate) mod gear_ui;
pub(crate) mod hud;
pub(crate) mod inspect;
pub(crate) mod intro;
pub(crate) mod menu;
pub(crate) mod settings;
pub(crate) mod unit_plate;
