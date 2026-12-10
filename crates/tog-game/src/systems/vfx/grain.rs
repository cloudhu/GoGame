//! 五行形态：这一下是**什么属性**打上去的。
//!
//! 粒子按元素走（形状 / 重力 / 寿命 / 尺寸 / 自发光），不按阵营走。
//! 这是五种元素在画面上唯一的定义处——光球、粒子、飘字、附着标记都从这里取色，
//! 否则"金系打出来是橙色"这种事只会在一处发生。

use bevy::prelude::*;

/// 五行的粒子形态。**粒子按元素走，不按阵营走。**
///
/// # 为什么这五种不是同一种球换个颜色
///
/// 换颜色只能回答"这一下是什么属性"，而玩家真正需要读出来的是
/// "这一下是怎么打上去的"。金属是**锐利碎片**（直线、几乎不落地）、
/// 木是**飘叶**（左右摆、缓慢下坠）、水是**水珠**（下坠快、落地即散）、
/// 火是**火苗**（向上窜、越升越暗）、土是**土块**（重、旋转、砸下来）。
/// 五种运动里三种重力的方向与大小都不同，混战里不看颜色也能分辨。
///
/// # 与槽位色的关系
///
/// 槽位色（`palette::PLAYER_TINTS`）回答的是"哪一尊打的"——那是**归属**。
/// 元素色回答"用的什么属性"——那是**成因**。两者都要，所以粒子的
/// 颜色归元素、飘字的颜色仍归槽位（见 `label::damage_label` 的说明）。
/// 没有五行的一方（旧夹具、基础向量敌人）继续走槽位色与旧的圆球粒子，
/// 于是"接线前是什么样"在画面上仍然看得见。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grain {
    /// 金：金光碎片。直线迸射、几乎不受重力、收得慢。
    Metal,
    /// 木：绿叶。水平速度小、左右摇摆着缓缓落下。
    Wood,
    /// 水：水珠。下坠快、收得快。
    Water,
    /// 火：火焰。向上窜、边升边暗。
    Fire,
    /// 土：土块。重、旋转、砸在地上。
    Earth,
}

impl Grain {
    /// 元素 → 形态。`None` 表示"没有五行"，调用方回到旧口径。
    #[must_use]
    pub(crate) fn of(element: tog_core::Element) -> Self {
        match element {
            tog_core::Element::Metal => Self::Metal,
            tog_core::Element::Wood => Self::Wood,
            tog_core::Element::Water => Self::Water,
            tog_core::Element::Fire => Self::Fire,
            tog_core::Element::Earth => Self::Earth,
        }
    }

    /// 粒子配色。**这是五种元素在画面上唯一的定义处**：光球、粒子、飘字、
    /// 附着标记都从这里取色，否则"金系打出来是橙色"这种事只会在一处发生。
    #[must_use]
    pub(crate) fn color(self) -> Color {
        match self {
            // 金要偏白一点：纯黄在深蓝紫棋盘上会读成"土"。
            Self::Metal => Color::srgb(1.00, 0.90, 0.55),
            Self::Wood => Color::srgb(0.42, 0.86, 0.38),
            Self::Water => Color::srgb(0.36, 0.72, 1.00),
            Self::Fire => Color::srgb(1.00, 0.45, 0.14),
            Self::Earth => Color::srgb(0.76, 0.58, 0.32),
        }
    }

    /// 自发光强度。火最亮、土最暗——土块不该像灯泡。
    #[must_use]
    pub(crate) fn glow(self) -> f32 {
        match self {
            Self::Metal => 0.75,
            Self::Wood => 0.45,
            Self::Water => 0.50,
            Self::Fire => 0.95,
            Self::Earth => 0.18,
        }
    }

    /// 每帧的重力加速度（负值 = 向上飘）。
    #[must_use]
    pub(crate) fn gravity(self) -> f32 {
        match self {
            Self::Metal => 0.6,
            Self::Wood => 0.9,
            Self::Water => 8.5,
            Self::Fire => -1.6,
            Self::Earth => 9.5,
        }
    }

    /// 存活时长。
    #[must_use]
    pub(crate) fn life(self) -> f32 {
        match self {
            Self::Metal => 0.34,
            Self::Wood => 1.05,
            Self::Water => 0.55,
            Self::Fire => 0.50,
            Self::Earth => 0.70,
        }
    }

    /// 尺寸。
    ///
    /// 金属最薄、土块最厚：尺寸本身也是形态的一部分，
    /// 一味缩小会让五种粒子在小屏幕上长成同一类像素点。
    #[must_use]
    pub(crate) fn size(self) -> Vec3 {
        match self {
            Self::Metal => Vec3::new(0.075, 0.018, 0.045),
            Self::Wood => Vec3::new(0.10, 0.016, 0.055),
            Self::Water => Vec3::splat(0.052),
            Self::Fire => Vec3::new(0.065, 0.085, 0.065),
            Self::Earth => Vec3::splat(0.068),
        }
    }
}

/// 元素 → 配色。给光球与附着标记用；没有五行时由调用方回落到槽位色。
#[must_use]
pub(crate) fn element_color(element: tog_core::Element) -> Color {
    Grain::of(element).color()
}
