//! 菜单的样式表：尺寸、配色、按钮皮肤。
//!
//! 这里只有**参数**，没有一个 `Query`。改"按钮多高、按下变什么色"只开这个文件；
//! 改"按下之后发生什么"去 `main_page` / `settings_page`。
//!
//! 皮肤是数据（[`ButtonSkin`]）而不是三套并行的函数，理由是这三套按钮
//! 在悬停/按下时要互换**同一组**槽位：写成数据之后，"强调按钮禁用时长什么样"
//! 是缺一个值，而不是少写一个分支。

use bevy::prelude::*;

use crate::hud::{INK, INK_HOT};

/// 主页按钮宽度。
pub(crate) const BUTTON_W: f32 = 248.0;

/// 主页按钮高度。
pub(crate) const BUTTON_H: f32 = 52.0;

/// 设置页一行的高度。
pub(crate) const ROW_H: f32 = 38.0;

/// 设置页整块的宽度。
pub(crate) const ROW_W: f32 = 392.0;

/// 设置页正文字号。
pub(crate) const ROW_FONT: f32 = 15.0;

/// 主页按钮字号。
pub(crate) const BUTTON_FONT: f32 = 19.0;

/// 按钮底色：与棋盘格子的暗色同族，但更暖一点（黄褐），
/// 让它在一屏冷色底盘上读作"可以按"。
pub(crate) fn button_bg() -> Color {
    Color::srgba(0.11, 0.09, 0.05, 0.95)
}

/// 按钮悬停底色：同一个暖色提亮两档。
///
/// 只提亮不换色相：换色相会让"悬停"读作"另一个按钮"，
/// 而它只是同一个按钮的另一种状态。
pub(crate) fn button_hot_bg() -> Color {
    Color::srgba(0.20, 0.16, 0.08, 0.98)
}

/// 灰掉的按钮底色：更冷，饱和度更低。
pub(crate) fn disabled_bg() -> Color {
    Color::srgba(0.07, 0.07, 0.08, 0.95)
}

/// 灰按钮的悬停底色：仍然冷，只亮一档。
///
/// 它必须**有**变化：那个按钮点下去会给"没有存档"的理由，
/// 而"点了没反应"和"没有反馈的灰按钮"是同一种病。
pub(crate) fn disabled_hot_bg() -> Color {
    Color::srgba(0.12, 0.12, 0.14, 0.95)
}

/// 灰字。
pub(crate) fn ink_disabled() -> Color {
    Color::srgb(0.34, 0.34, 0.36)
}

/// 灰字悬停：亮一档，仍然读作"不可用"。
pub(crate) fn ink_disabled_hot() -> Color {
    Color::srgb(0.48, 0.48, 0.50)
}

/// 设置页行与行之间的分隔线。
pub(crate) const ROW_LINE: Color = Color::srgba(0.20, 0.18, 0.14, 0.8);

/// 强调按钮（「新游戏」/「返回」）：暖金边框，悬停更亮。
pub(crate) fn skin_emphasis() -> ButtonSkin {
    ButtonSkin {
        bg: button_bg(),
        border: INK_HOT,
        hot_bg: button_hot_bg(),
        hot_border: INK_HOT,
    }
}

/// 普通按钮：暗边框，悬停转暖。
pub(crate) fn skin_normal() -> ButtonSkin {
    ButtonSkin {
        bg: button_bg(),
        border: INK,
        hot_bg: button_hot_bg(),
        hot_border: INK_HOT,
    }
}

/// 灰掉的按钮：可点，但一眼看得出"这条路暂时不通"。
pub(crate) fn skin_disabled() -> ButtonSkin {
    ButtonSkin {
        bg: disabled_bg(),
        border: ink_disabled(),
        hot_bg: disabled_hot_bg(),
        hot_border: ink_disabled_hot(),
    }
}

/// 设置页的一整行：不画底色，只有一条底边线。
///
/// `bg: Color::NONE` 是有意的：整行可点时，一个常驻底色会让
/// "这一行是个按钮"和"这一行是个分隔"看起来一样。悬停时才给底色，
/// 那一下才说明"这里能点"。
pub(crate) fn skin_row() -> ButtonSkin {
    ButtonSkin {
        bg: Color::NONE,
        border: ROW_LINE,
        hot_bg: Color::srgba(0.16, 0.13, 0.07, 0.55),
        hot_border: INK,
    }
}

/// 按钮的配色：常态与悬停各一套。
///
/// # 为什么颜色要挂在实体上，而不是留在常量里
///
/// 悬停反馈需要"离开时恢复成什么色"，而 `PointerOut` 的观察者只看得到实体。
/// 菜单里有三种原色（强调按钮、普通按钮、灰掉的「读取存档」），颜色若只在
/// spawn 点的字面量里，恢复时就只能"按标记查一张表"——那张表和 spawn 点之间
/// 没有任何东西保证同步，加一个按钮就多一处可能对不上。
///
/// 挂上之后 `hover_in` / `hover_out` 都是无分支的：读自己身上的两对颜色，
/// 写其中一对。这也是 ECS 的正统做法——**颜色是实体数据，不是全局常量。**
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ButtonSkin {
    /// 常态底色。`Color::NONE` 表示不画底色（设置页的整行可点区就是这种）。
    pub(crate) bg: Color,
    /// 常态边框色。
    pub(crate) border: Color,
    /// 悬停底色。
    pub(crate) hot_bg: Color,
    /// 悬停边框色。
    pub(crate) hot_border: Color,
}
