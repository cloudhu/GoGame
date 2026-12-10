//! HUD：把规则层的数字搬上屏幕。**门面**。
//!
//! # 四个问题，四个文件
//!
//! 这个模块原来是一个 1474 行的文件，里面住着四件事（`docs/39`）：
//!
//! | 文件 | 一句话 |
//! |---|---|
//! | [`bar`] | 顶栏 / 侧栏 / 战报上的每一个数 |
//! | [`talent`] | 天赋三选一（模态面板、键选、自动选） |
//! | [`roadmap`] | 右下角那条路线图 |
//! | [`probe`] | `TOG_UI=probe` 时的版面量具 |
//!
//! 本文件只留**共享样式**（配色、字号、面板底）与插件装配——
//! 这四个子模块画的是同一套视觉，样式分开写就会开始漂移。
//!
//! # 为什么先做文字 HUD
//! `docs/13 I5` 记的是"等级、倍率、档位只打到控制台"。控制台的问题不是不好看，
//! 是**没法在同一个画面里对照**：想比较两尊神的倍率，要在滚动的日志里上下翻。
//! 文字 HUD 把"当前选中 / 全队 / 战报"三块固定在一屏上，这一步就够验证"数值可读"了。
//!
//! 图标、血条、动画都留到美术阶段——它们解决的是"好看"，不是"读得懂"。
//!
//! # 布局为什么全是绝对定位
//! 参考图（`docs/17`）的 UI 是"浮在战场上"的：四角各挂一块，中间整块留给棋盘。
//! 用 flex 布局会让面板互相挤压，棋盘的可视面积随文字长短变化——
//! 而棋盘是这个游戏唯一需要盯的东西。绝对定位把"面板占哪儿"写死，
//! 文字变长只会换行，不会把棋盘顶掉。
//!
//! # 字体
//! Bevy 0.20 的文字走 Parley，`TextFont::font` 可以是**字体族名**而不是资源句柄。
//! 所以中文不需要往仓库里塞字体文件：直接点名系统字体，由 Parley 的字体数据库解析。
//! 没装任何一款的机器会回落到 `sans-serif`，此时中文会缺字形——这是可接受的降级。

use bevy::prelude::*;
use bevy::text::TextLayoutInfo;
use tog_core::Rules;
use tog_core::combat::Side;

use crate::ctx::HudWorld;
use crate::data::GameData;
use crate::gear::GearPool;
use crate::resources::board::{GodEntry, Roster};
use crate::state::{AppState, BattleLog, BattleSession, TurnPhase};

/// 中文字体族回退链。前两款 Windows 自带，后两款覆盖 macOS / Linux 常见发行版。
const FONT_FAMILIES: &str = "Microsoft YaHei, SimHei, PingFang SC, Noto Sans CJK SC, sans-serif";

/// 面板底色。半透明深色：既压住 3D 背景的辉光，又不至于把棋盘全挡住。
pub(crate) const PANEL: Color = Color::srgba(0.03, 0.04, 0.07, 0.78);

/// 面板描边。比底色亮一档，勾出"这是一块面板"，但不抢视线。
pub(crate) const LINE: Color = Color::srgba(0.55, 0.60, 0.78, 0.35);

/// 正文色。
pub(crate) const INK: Color = Color::srgb(0.86, 0.88, 0.93);

/// 次要信息色。
pub(crate) const INK_DIM: Color = Color::srgb(0.55, 0.60, 0.70);

/// 强调色（选中的神名、体力）。
pub(crate) const INK_HOT: Color = Color::srgb(1.00, 0.82, 0.42);

/// 面板圆角。
const RADIUS: f32 = 6.0;

/// 模态面板底色。比 `PANEL` 更不透明：它盖在棋盘正中，
/// 0.78 会让底下的神像透上来，三行字直接读不清。
const MODAL: Color = Color::srgba(0.03, 0.04, 0.07, 0.96);

// ── 子模块 ────────────────────────────────────────────────────────────

mod bar;
mod probe;
mod roadmap;
mod talent;

#[cfg(test)]
mod tests;

// 与 `ui/cards.rs` 同一条约定：子模块统一 `use super::*;`，这里把它们的项
// 收回门面，于是 `crate::hud::X` 的历史路径全部照旧。
pub(crate) use bar::*;
pub(crate) use probe::*;
pub(crate) use roadmap::*;
pub(crate) use talent::*;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, (setup_hud, setup_talent_panel))
            // 三选一的两个系统必须排在 `refresh_hud` 之后：
            // 面板显隐与 HUD 文本在同一帧写，谁先谁后决定玩家看到的是
            // "升级了"还是"升到一半"。显式 `after` 比依赖注册顺序稳。
            .add_systems(
                Update,
                (
                    // 只在与 HUD 有关的数据变过时才重画。交战中例外（见 `hud_dirty`）：
                    // 状态行里挂着实时的 elapsed 与血线。
                    refresh_hud.run_if(hud_dirty),
                    refresh_talent_panel
                        .after(refresh_hud)
                        .run_if(resource_changed::<crate::pilot::Pilot>),
                    // 三选一挂起时，商店与天赋册都必须收起：三块面板都在
                    // 屏幕中央，叠在一起谁都读不全（商店货架压天赋标题）。
                    // 排在上面那条之后：升级那一刻面板先摆出来，再收别人。
                    close_panels_for_talent
                        .after(refresh_talent_panel)
                        .run_if(resource_changed::<crate::pilot::Pilot>),
                    pick_talent_keys
                        .after(refresh_talent_panel)
                        .in_set(crate::state::SimSet::Input),
                    // Roadmap 读的是 `Route`，而它每走一站才变一次。
                    //
                    // # 2026-12-10 修正：这里原先挂着一句错的判据
                    //
                    // 旧注释说"`resource_changed` 在 `Route` 被 `ResMut` 借过之后
                    // 一律判为变过（Bevy 按可变借用记账），挂条件省不下什么"。
                    // 源码不是这样：`change_detection/traits.rs` 的
                    // `change_detection_mut_impl!` 只在 **`DerefMut`** 里调
                    // `set_changed()`，`Deref`（只读）一个字都不写。
                    //
                    // 也就是说 `let r = table.route.clone()` / `table.route.taken()`
                    // 这类只读访问**不置脏**，只有 `*table.route = ...` 才置脏。
                    // 于是这个条件真的能省下每帧 15 个节点的 `stop_state` 重算
                    // 与四次 `to_srgba()` 颜色分支——旧注释凭印象把优化否掉了。
                    refresh_roadmap.run_if(resource_changed::<crate::route::Route>),
                    probe_ui,
                ),
            );
    }
}

/// 文本样式。字号用 `FontSize::Px`，颜色单独给 `TextColor`。
pub(crate) fn text_style(size: f32, color: Color) -> (TextFont, TextColor) {
    (
        // 必须用 `FontSource::families`（CSS 字体族列表）而不是 `with_family`：
        // 后者把整串当成**一个**族名，逗号分隔的列表会一个都匹配不上，
        // 结果是文字整块不渲染——不是缺字形，是什么都不画。
        TextFont {
            font: FontSource::families(FONT_FAMILIES),
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
    )
}

/// 一块**钉在右边**的绝对定位面板：底色 + 描边 + 圆角 + 内边距。
///
/// 为什么钉 `right` 而不是 `left`：面板宽度固定，但窗口不是——写死
/// `left: 1032` 在 1080 宽（DPI 缩放后）会直接出右边界。
/// 左边那一列已经改成 flex 竖排（见 `setup_hud`），所以这里只管右边。
pub(crate) fn panel_right(
    top: f32,
    width: f32,
    padding: f32,
) -> (Node, BackgroundColor, BorderColor) {
    (
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(12.0),
            top: Val::Px(top),
            width: Val::Px(width),
            padding: UiRect::all(Val::Px(padding)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(4.0),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(RADIUS)),
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(LINE),
    )
}
