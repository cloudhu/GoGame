//! ESC：每一层界面都往回退一级。
//!
//! # 为什么需要一张"层表"而不是在每个界面里各写一遍
//!
//! 「ESC 返回上一级」听起来是一个键，实际上是**一个栈**。散在各处实现时，
//! 每个界面都只知道"我上面有没有东西"，而不知道"我下面还有没有东西"——
//! 于是同一帧里按一次 ESC 可能退两层，也可能一层都不退（两处都以为
//! 对方会处理）。症状是"有时候按一下直接回到主菜单"。
//!
//! 所以这里只放一张表：[`back_layer`]。它是纯函数，输入是"现在在哪一页、
//! 哪个面板开着"，输出是"这一下该退哪一层"。加一层新界面时改这张表，
//! 而不是去改五个地方的分支。
//!
//! # 为什么不是所有状态都退到主菜单
//!
//! 在战斗、地图、结算里按 ESC 退回主菜单，等于**扔掉一局**。本仓库还没有
//! 存档系统（`docs/18` 的「主菜单」一节），扔掉就是真没了。
//! 所以这几层的上一级是"根"：`Root` 就是"什么都不做"。
//! 玩家想离开一局，走的是结束态的 ESC（见下表 `RunOver` 一行）——
//! 那一局已经打完了，退出去不损失任何东西。
//!
//! | 现在在哪 | ESC 去哪 |
//! |---|---|
//! | 主菜单 · 设置页 | 主菜单主页 |
//! | 序章 | 主菜单（片头还没开局，退回去不丢东西） |
//! | 整备期 · 商店面板开着 | 关掉面板（局不变） |
//! | 结束态 | 主菜单（这一局已经完了） |
//! | 其余 | 根，无动作 |

use bevy::prelude::*;

use crate::cards::Shop;
use crate::menu::MenuState;
use crate::sfx::{Sfx, SfxQueue};
use crate::state::AppState;

/// 一次 ESC 该退到的那一层。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackLayer {
    /// 设置页 → 菜单主页。
    MenuSettings,
    /// 关掉商店面板。
    Shop,
    /// 结束态 → 主菜单。
    RunOver,
    /// 序章 → 主菜单（尚未开局，退回去没有损失）。
    Intro,
    /// 已经在根上，无动作。
    Root,
}

/// 判据：这一下 ESC 退哪一层。
///
/// 优先级是**页面高于面板**：设置页是一整屏（盖住了主页），
/// 而商店只是棋盘旁边的一块——先退掉盖得更高的那个。
///
/// 商店只在整备期有意义（`OnEnter(Battle)` 会把它关掉），所以战斗里
/// `shop.open` 即使为真也不认——否则会变成"战斗中的 ESC 去关一个看不见的面板"，
/// 玩家按了没反应，还以为键坏了。
#[must_use]
pub(crate) fn back_layer(state: AppState, menu: MenuState, shop_open: bool) -> BackLayer {
    match state {
        AppState::Menu => match menu {
            MenuState::Settings => BackLayer::MenuSettings,
            MenuState::Main => BackLayer::Root,
        },
        AppState::Intro => BackLayer::Intro,
        AppState::Ready if shop_open => BackLayer::Shop,
        AppState::RunOver => BackLayer::RunOver,
        _ => BackLayer::Root,
    }
}

/// ESC 插件。
pub(crate) struct EscPlugin;

impl Plugin for EscPlugin {
    fn build(&self, app: &mut App) {
        // 这里曾经还有一个 `OnEnter(AppState::Menu)` 系统，负责"回主菜单时
        // 把页重置回主页"——否则下一局开始前会看到上一局留着的设置页。
        // `MenuState` 改成子状态之后它是多余的：离开 `Menu` 时子状态资源被
        // 移除，再进来时重新走 `should_exist`，默认值就是主页。
        // **重置从"谁记得做"变成了状态机的固有行为。**
        app.add_systems(Update, esc_back);
    }
}

/// 读一次 ESC，退一层。
fn esc_back(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    // `Option`：`State<MenuState>` 只在 `AppState::Menu` 期间存在，
    // 而这条系统要在所有状态上跑（序章 / 整备 / 结算都要能按 ESC）。
    // 用 `Res` 会在第一个非菜单帧就 panic——而那时离"菜单能用"还差得很远。
    menu: Option<Res<State<MenuState>>>,
    mut shop: ResMut<Shop>,
    mut next: ResMut<NextState<AppState>>,
    // 与 `State<MenuState>` 不同，`NextState<MenuState>` 是常驻资源
    // （`add_sub_state` 里 `init_resource` 插的，不随状态移除）。
    mut next_menu: ResMut<NextState<MenuState>>,
    mut sfx: ResMut<SfxQueue>,
) {
    if !keys.just_pressed(KeyCode::Escape) {
        return;
    }
    let menu = menu.map_or(MenuState::Main, |s| *s.get());
    match back_layer(*state.get(), menu, shop.open) {
        BackLayer::MenuSettings => {
            next_menu.set(MenuState::Main);
            sfx.push(Sfx::Click);
        }
        BackLayer::Shop => {
            shop.open = false;
            // 与按 `B` 关面板同一条提示：否则两处关掉之后玩家看到的反馈不一样。
            println!("▶ 商店已收起（ESC）");
            sfx.push(Sfx::Click);
        }
        BackLayer::RunOver => {
            println!("▶ 返回主菜单（ESC · 本局已结束）");
            next.set(AppState::Menu);
            sfx.push(Sfx::Click);
        }
        BackLayer::Intro => {
            // 片头按 ESC 不会与 intro_input 的"任意键"抢：那边排除了 ESC。
            println!("▶ 返回主菜单（ESC · 序章）");
            next.set(AppState::Menu);
            sfx.push(Sfx::Click);
        }
        // 根层按 ESC 不动：退出的入口是首页的「退出」，不是这个键。
        BackLayer::Root => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 设置页的上一级是主页，主页的上一级是根。
    #[test]
    fn 菜单里按页退() {
        assert_eq!(
            back_layer(AppState::Menu, MenuState::Settings, false),
            BackLayer::MenuSettings
        );
        assert_eq!(
            back_layer(AppState::Menu, MenuState::Main, false),
            BackLayer::Root,
            "主页已经是根：再往上没有东西可退"
        );
    }

    /// 商店面板只是棋盘旁边的一块，退掉它不改局。
    #[test]
    fn 整备期先退商店面板() {
        assert_eq!(
            back_layer(AppState::Ready, MenuState::Main, true),
            BackLayer::Shop
        );
        assert_eq!(
            back_layer(AppState::Ready, MenuState::Main, false),
            BackLayer::Root,
            "没开面板时整备期的上一级是根——退到主菜单等于扔掉这一局"
        );
    }

    /// 正在打的几层不许被 ESC 掀翻。
    ///
    /// 这条守的是"手滑"：战斗中按 ESC 忽然回到主菜单，而本仓库没有存档，
    /// 那一局就是真没了。要让这件事重新变成可能，先做存档。
    #[test]
    fn 交战与结算不会被退回主菜单() {
        for state in [AppState::Battle, AppState::Map, AppState::Reward] {
            assert_eq!(
                back_layer(state, MenuState::Main, false),
                BackLayer::Root,
                "{state:?} 的上一级是根"
            );
        }
    }

    /// 序章还没开局，ESC 退出去没有损失，所以允许退。
    #[test]
    fn 序章退回主菜单() {
        assert_eq!(
            back_layer(AppState::Intro, MenuState::Main, false),
            BackLayer::Intro
        );
    }

    /// 战斗里即使 `shop.open` 还是真（`OnEnter` 的清理没跑到），也不认它。
    ///
    /// 否则玩家会按一下"没反应"的 ESC：面板已经被藏起来，
    /// 而键却被那个看不见的面板吃掉了。
    #[test]
    fn 战斗里不认商店面板() {
        assert_eq!(
            back_layer(AppState::Battle, MenuState::Main, true),
            BackLayer::Root
        );
    }

    /// 结束态可以退出去：这一局已经完了，没有东西可丢。
    #[test]
    fn 结束态退回主菜单() {
        assert_eq!(
            back_layer(AppState::RunOver, MenuState::Main, false),
            BackLayer::RunOver
        );
    }
}
