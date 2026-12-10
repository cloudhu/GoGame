//! 菜单的单测。

use super::*;

/// 三条路径各自该怎么过菜单。
///
/// 这条测试守的是一次真实的翻车风险：菜单一旦挡住 `TOG_AUTOPLAY`，
/// 过去所有实机读数都跑不出来，而症状是超时 + 空日志——看起来像挂了，
/// 其实在等一次点击。
///
/// 同时它钉住第二件事：`TOG_AUTOPLAY` **不许**走 `Skip`。
/// 走 `Skip` 就是绕开 `start_first_room`，而那是玩家点按钮时唯一会跑的路径。
#[test]
fn 三条路径过菜单的方式各不相同() {
    assert_eq!(
        menu_route(false, false),
        MenuRoute::Wait,
        "手动启动必须停在菜单上，否则这一屏永远不会被看见"
    );
    assert_eq!(
        menu_route(true, false),
        MenuRoute::AutoPress,
        "TOG_AUTOPLAY 要真按一次「新游戏」，不能绕过它"
    );
    assert_eq!(
        menu_route(false, true),
        MenuRoute::Skip,
        "TOG_SIM_INPUT 的脚本按帧推进，等一秒就把脚本喂给了菜单"
    );
    assert_eq!(
        menu_route(true, true),
        MenuRoute::Skip,
        "两个开关同时在场时以脚本为准：它等不了"
    );
}

/// 默认落在主页。
///
/// 这一条看着像废话，但它钉住的是"进入游戏第一屏是不是主页"：
/// 默认值改成 `Settings` 的话，每一局都会从设置页开始，
/// 而那不是 bug 崩溃，是一条没人会写进回归清单的体验问题。
#[test]
fn 菜单默认落在主页() {
    assert_eq!(MenuState::default(), MenuState::Main);
}

/// 开发期的起始页开关：认得的才切，其余一律主页。
#[test]
fn 起始页开关只认设置页() {
    assert_eq!(initial_page(None), MenuState::Main);
    assert_eq!(initial_page(Some("")), MenuState::Main);
    assert_eq!(
        initial_page(Some("settings")),
        MenuState::Settings,
        "截图要靠这一条直接落在设置页上"
    );
    assert_eq!(initial_page(Some(" 设置 ")), MenuState::Settings);
    assert_eq!(
        initial_page(Some("Settings")),
        MenuState::Main,
        "大小写不对就回落：错值的后果应当是看到主页，不是黑屏"
    );
}

/// 每种皮肤的悬停配色都必须与常态**可辨**。
///
/// 这条钉的是这轮改动的全部目的：悬停要有视觉反馈。
/// 一个"hot 与常态相同"的皮肤不会报错、不会警告，只会让那个按钮
/// 在鼠标划过时一声不响也不变色——而那正是改动前的样子。
///
/// 四项分开断言而不是"全部一样"，是为了让失败信息直接指出是哪一种。
#[test]
fn 每种皮肤的悬停都与常态可辨() {
    for (name, skin) in [
        ("emphasis", skin_emphasis()),
        ("normal", skin_normal()),
        ("disabled", skin_disabled()),
        ("row", skin_row()),
    ] {
        assert!(
            skin.hot_bg != skin.bg || skin.hot_border != skin.border,
            "{name} 的悬停配色与常态完全相同：鼠标划过时不会有任何视觉反馈"
        );
    }
}

/// 设置页的行常态**不画底色**。
///
/// 整行可点时，一个常驻底色会让"这一行是个按钮"和"这一行是个分隔线"
/// 看起来一样。悬停时才给底色，那一下才说明"这里能点"。
#[test]
fn 设置行常态不画底色() {
    assert_eq!(
        skin_row().bg,
        Color::NONE,
        "常态有底色的话，整行可点区看起来会像一块面板而不是一行设置"
    );
    assert_ne!(skin_row().hot_bg, Color::NONE, "悬停必须给底色");
}
