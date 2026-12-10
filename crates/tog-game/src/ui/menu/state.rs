//! 菜单的子状态与初始页。
//!
//! [`MenuState`] 是从 [`AppState::Menu`] 派生的子状态，两页各自一个变体。
//! 初始页由 [`initial_page`] 决定（存档 / 设置各一个环境变量），
//! 而"要不要跳过菜单"是 [`skip_menu_for_script`]——两者都在这里，
//! 因为它们是同一个问题的两面：**这一局从哪一屏开始**。

use bevy::prelude::*;

use crate::state::AppState;
use bevy::state::state::FreelyMutableState;

/// 菜单里的哪一页。
///
/// # 为什么是子状态，而不是一个 `Resource`
///
/// 它一度是 `Resource`，理由是"两页的差别只在画面上，没有系统需要按页决定跑不跑"。
/// 那句话只对了一半：没有系统**需要**按页跑，但有四个地方**忍不住**要看它——
///
/// | 位置 | 当时的写法 |
/// |---|---|
/// | 建屏 | `display: show(*page == Main)` 预先算好 |
/// | 切页 | `*page = Settings`，等别的系统把 `display` 改掉 |
/// | 键盘 | `if *page != Main { return }` |
/// | ESC | `back_layer` 里 `match page` |
///
/// 四处里漏掉一处，症状都是"点了没反应"且不报错。改子状态之后：
/// 建屏不用判（`OnEnter` 就是判据）、切页写 `NextState`、键盘与 ESC 各一行
/// `in_state`。**"当前在哪一页"从四份副本变成一个值。**
///
/// 顺带修掉一条更隐蔽的：原来靠 `OnEnter(AppState::Menu)` 里一个匿名系统把
/// 页重置回主页（否则下一局会看到上一局留着的设置页）。子状态退出时资源被
/// 移除、再进时重新 `should_exist`，**重置是状态机的固有行为**，不用谁记着做。
///
/// # 为什么手写 `SubStates` 而不 `derive`
///
/// `TOG_MENU_PAGE=settings` 要**一进来就落在设置页**（截图用，这个环境点不了鼠标）。
/// derive 的 `should_exist` 恒返回 `Default`，于是只能"先进主页、下一帧再跳"——
/// 那会建一次主页再拆掉，实机上是一闪，截图里可能正好拍到闪的那一帧。
/// 手写之后初始值就是 `should_exist` 的返回值，没有中间那一帧。
#[derive(Clone, Copy, Default, Eq, PartialEq, Debug, Hash)]
pub(crate) enum MenuState {
    /// 主页：四项。
    #[default]
    Main,
    /// 设置页：常规设置。
    Settings,
}

impl SubStates for MenuState {
    type SourceStates = AppState;

    fn should_exist(sources: Self::SourceStates) -> Option<Self> {
        match sources {
            // 初始页读环境变量是这一屏唯一的非纯逻辑，它被压进 `initial_page`
            // 这个纯函数里，于是"认不出的值怎么办"仍然可以单测。
            AppState::Menu => Some(initial_page(std::env::var("TOG_MENU_PAGE").ok().as_deref())),
            _ => None,
        }
    }
}

impl States for MenuState {
    const DEPENDENCY_DEPTH: usize =
        <MenuState as SubStates>::SourceStates::SET_DEPENDENCY_DEPTH + 1;
}

impl FreelyMutableState for MenuState {}

/// 自动路径如何通过菜单。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuRoute {
    /// 停下来等玩家点「新游戏」。
    Wait,
    /// 停 `AUTO_PRESS_DELAY` 秒后**自动按下**那个按钮（`TOG_AUTOPLAY`）。
    AutoPress,
    /// 一帧都不等，直接进整备（`TOG_SIM_INPUT`）。
    Skip,
}

/// 判据：这条路径该怎么过菜单。
///
/// 抽成纯函数，是为了让三条分支可以被直接断言，而不必跑三个脚本才知道
/// "哪个开关会绕过菜单"。`TOG_AUTOBATTLE` 不在这里：它由
/// `state::autostart_battle` 在 `Startup` 直接推到战斗，与菜单无关。
#[must_use]
pub(crate) fn menu_route(autoplay: bool, sim_input: bool) -> MenuRoute {
    if sim_input {
        MenuRoute::Skip
    } else if autoplay {
        MenuRoute::AutoPress
    } else {
        MenuRoute::Wait
    }
}

/// 自动路径的实际设置：`TOG_SIM_INPUT` 直达，`TOG_AUTOPLAY` 自动按按钮。
pub(crate) fn route_now() -> MenuRoute {
    menu_route(
        crate::flags::get().autoplay,
        std::env::var("TOG_SIM_INPUT").is_ok(),
    )
}

/// 开发期：启动时直接落在哪一页（`TOG_MENU_PAGE=settings`）。
///
/// # 为什么留这么一条开关
///
/// 这个环境里没法用鼠标点，而"设置页的排版对不对"只有截图能回答。
/// 不这么做就得写一段指针模拟脚本先点开设置页——那条脚本验证的是
/// "点击生效"，而截图要回答的是"这一页长什么样"，两件事。
///
/// 认不出的值一律回落主页：错值的后果是"看到主页"，不是"看不到界面"。
#[must_use]
pub(crate) fn initial_page(raw: Option<&str>) -> MenuState {
    match raw.map(str::trim) {
        Some("settings" | "设置") => MenuState::Settings,
        _ => MenuState::Main,
    }
}

/// `Startup`：`TOG_SIM_INPUT` 一帧都不等。
///
/// 单独一个系统而不是并进 `auto_press_new_game`：那条路径要 `Table`、
/// `Commands`、`Query` 一整套，而这里只需要推一下状态。
/// 更要紧的是**时机**——脚本从第一帧就开始点，晚一帧就少一次点击。
pub(crate) fn skip_menu_for_script(mut next: ResMut<NextState<AppState>>) {
    if route_now() == MenuRoute::Skip {
        println!("▶ TOG_SIM_INPUT：跳过主菜单（脚本按帧推进，等不了）");
        next.set(AppState::Ready);
        return;
    }
    // 截图用：直接落在序章，且**不**走自动跳过。
    // `TOG_CAPTURE` 只能拍一张，靠"启动后第 2 秒正好点过新游戏"去撞帧
    // 等于没验——序章的字幕到底逐不逐字，只有稳定停在第 N 秒才能回答。
    if std::env::var("TOG_INTRO").is_ok() {
        println!("▶ TOG_INTRO：跳过主菜单，停在序章打字");
        next.set(AppState::Intro);
    }
}
