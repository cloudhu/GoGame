//! 主菜单：一屏入口 + 一屏设置。
//!
//! # 七个文件各管一件事
//!
//! | 文件 | 管什么 | 一句话判据 |
//! |---|---|---|
//! | `skin` | 尺寸、配色、按钮皮肤 | 只有参数，没有 `Query` |
//! | `state` | 子状态与初始页 | 决定“从哪一屏开始” |
//! | `shell` | 底板与自动按键计时 | 两页共用，且只有它挂背景 |
//! | `main_page` | 标题 + 三颗按钮 + 它们按下之后 | 加一颗按钮只改这里 |
//! | `settings_page` | 四行设置项 + 箭头 | 同上，只是那一屏 |
//! | `input` | 键盘 / 自动按键 / 悬停 | 三条来路合流处 |
//!
//! # 为什么按屏切，而不是按“布局 / 逻辑”切
//!
//! 菜单是一次性的：一屏建完就不再变，除了值槽里的文字。按“所有布局一个文件、
//! 所有点击一个文件”切，会让“加一颗按钮”永远要开两个文件、并且对不上号——
//! 点下这颗按钮之后发生什么，和它长什么样，本来是同一件事。
//!
//! 所以这里的分法唯一例外是 `skin` 与 `input`：前者的读者是两页（样式必须一致），
//! 后者是三条输入来路（真人与脚本必须走同一条路，否则“自动能过手动不能过”）。

mod input;
mod main_page;
mod settings_page;
mod shell;
mod skin;
mod state;

pub(crate) use input::*;
pub(crate) use main_page::*;
pub(crate) use settings_page::*;
pub(crate) use shell::*;
pub(crate) use skin::*;
pub(crate) use state::*;

#[cfg(test)]
mod tests;

use bevy::prelude::*;

use crate::state::AppState;

/// 主菜单插件。
pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        // `MenuState` 在 `main` 的装配层注册（`docs/44 §3`）：子状态的
        // `should_exist` 依赖父状态，而父状态 `AppState` 也在那里。
        app.init_resource::<MenuAutoTimer>()
            // `Startup` 里只做"要不要跳过菜单"这一件事：它是**时机**问题
            // （脚本第一帧就开点），不能等状态转换。
            .add_systems(Startup, skip_menu_for_script)
            // 建屏：三层，各管各的寿命。
            //
            // 这里没有"每帧把状态投影到 display 上"的系统了。曾经有——
            // `sync_menu_visibility` 遍历所有 `Pane` 改 `display`，理由是
            // "切页只改画面"。它的真实代价不是那次遍历，而是**它必须存在**：
            // 一旦"当前在哪一页"是资源，画面就得靠有人不停地把资源抄过来。
            // 改成子状态之后，抄写这一步没有存在的必要了。
            .add_systems(OnEnter(AppState::Menu), setup_menu_shell)
            .add_systems(OnEnter(MenuState::Main), setup_main_page)
            .add_systems(OnEnter(MenuState::Settings), setup_settings_page)
            // 值刷新只在设置页跑：别的页面上没有 `SettingsValue`，跑了也是空转。
            .add_systems(
                Update,
                sync_settings_text.run_if(in_state(MenuState::Settings)),
            )
            // 空格 / 回车开局只在主页生效。原来那句 `if *page != Main` 搬到了
            // 这里——`run_if` 是声明，函数体里的 `return` 是约定，前者删不掉。
            .add_systems(
                Update,
                (menu_keys, auto_press_new_game).run_if(in_state(MenuState::Main)),
            );
    }
}
