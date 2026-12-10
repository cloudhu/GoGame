//! 菜单的输入：键盘、自动按键、悬停高亮。
//!
//! 三条来路（真人按键 / 脚本自动 / 指针悬停）在这里合流，两页共用。
//! `TOG_AUTOPLAY` 的自动按键不是测试专用代码：它和真人按键走同一条
//! `request_new_game`，所以"自动能过、手动不能过"这类偏差不会出现。

use bevy::prelude::*;

use super::*;

use crate::components::god::GodRoot;
use crate::ctx::Table;
use crate::data::GameData;
use crate::sfx::{Sfx, SfxQueue};
use crate::state::AppState;

/// 自动开局前在菜单上停留的时间。
///
/// 1 秒是为了让窗口里的菜单在自动局日志里"存在过"：截图与录屏会拍到它，
/// 而 0 秒会让这一屏在自动路径上等于从未出现。
pub(crate) const AUTO_PRESS_DELAY: f32 = 1.0;

/// 键盘开局。
///
/// 与按钮走同一条 `start_first_room`：这里**不**再判"状态是不是 Menu"，
/// 由 `run_if(in_state(MenuState::Main))` 保证——两处都判的话，将来改菜单
/// 的可见条件时会出现"看得见但按不了"。
///
/// "只在主页生效"也从函数体里搬到了装配处：原来是一句
/// `if *page != Main { return }`，而设置页上按空格开一局，正是玩家调音量时
/// 误触就能中新局的那种 bug。现在那条规则由 `in_state` 承担，删不掉也漏不掉。
pub(crate) fn menu_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    data: Res<GameData>,
    mut table: Table,
    roots: Query<Entity, With<GodRoot>>,
    mut next: ResMut<NextState<AppState>>,
) {
    if !keys.just_pressed(KeyCode::Space) && !keys.just_pressed(KeyCode::Enter) {
        return;
    }
    request_new_game(&data, &mut table, &roots, &mut commands, &mut next, "键盘");
}

/// `TOG_AUTOPLAY`：在菜单上停 1 秒，然后**按下那个按钮**。
///
/// # 为什么不用 `next.set(Ready)` 直接过去
///
/// 那样 `start_first_room` 在自动路径上永远不会被执行，而它正是玩家点
/// 「新游戏」时会跑的代码。绕过它等于把这条路径的验证交给"看起来对"。
///
/// 8 个形参触发了 clippy 的默认阈值：Bevy 系统的形参**就是它的依赖声明**，
/// 收进 `SystemParam` 只是把同样几行挪到别处，外加一层要单独维护的样板。
#[allow(clippy::too_many_arguments)]
pub(crate) fn auto_press_new_game(
    time: Res<Time>,
    mut timer: ResMut<MenuAutoTimer>,
    mut commands: Commands,
    data: Res<GameData>,
    mut table: Table,
    roots: Query<Entity, With<GodRoot>>,
    mut next: ResMut<NextState<AppState>>,
) {
    if route_now() != MenuRoute::AutoPress {
        return;
    }
    if !timer.0.tick(time.delta()).just_finished() {
        return;
    }
    request_new_game(
        &data,
        &mut table,
        &roots,
        &mut commands,
        &mut next,
        "TOG_AUTOPLAY",
    );
}

/// 指针进入按钮：出声，并换成悬停配色。
///
/// # 为什么"声音"和"颜色"是一个观察者
///
/// 它们一度只有声音（`sfx::hover_sfx`）。缺视觉的后果是：**音效一关，
/// 鼠标划过按钮就完全没有反馈**——而关音效是设置页里一个正常操作。
/// "悬停该有什么反应"是一个决定，写在一处；拆成两个观察者只是让每个按钮
/// 多挂一次 `.observe()`，还多出一处"加按钮时忘挂视觉"的机会。
///
/// 配色从实体自己的 [`ButtonSkin`] 读，不看标记：菜单里有三种原色，
/// 按标记查表就得维护一张与 spawn 点无任何同步保证的映射。
pub(crate) fn hover_in(
    event: On<PointerOver>,
    skins: Query<&ButtonSkin>,
    mut bgs: Query<&mut BackgroundColor>,
    mut borders: Query<&mut BorderColor>,
    mut queue: ResMut<SfxQueue>,
) {
    let Ok(skin) = skins.get(event.entity) else {
        return;
    };
    queue.push(Sfx::Hover);
    if let Ok(mut bg) = bgs.get_mut(event.entity) {
        bg.0 = skin.hot_bg;
    }
    if let Ok(mut border) = borders.get_mut(event.entity) {
        *border = BorderColor::all(skin.hot_border);
    }
}

/// 指针离开按钮：恢复常态配色。
///
/// 恢复成什么色**不靠常量**，而是 spawn 时挂在实体上的那一对（[`ButtonSkin`]）。
/// 这是这套写法的全部理由：颜色是实体数据，所以"恢复"与"设置"读的是同一份。
pub(crate) fn hover_out(
    event: On<PointerOut>,
    skins: Query<&ButtonSkin>,
    mut bgs: Query<&mut BackgroundColor>,
    mut borders: Query<&mut BorderColor>,
) {
    let Ok(skin) = skins.get(event.entity) else {
        return;
    };
    if let Ok(mut bg) = bgs.get_mut(event.entity) {
        bg.0 = skin.bg;
    }
    if let Ok(mut border) = borders.get_mut(event.entity) {
        *border = BorderColor::all(skin.border);
    }
}
