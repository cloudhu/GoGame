//! 菜单的骨架：一块居中面板 + 一个"到点自动按下"的计时器。
//!
//! 两页共用这一块底板（[`MenuBody`] 就是它的标记），切页只换底板里的内容。
//! 重新建整块底板也能工作，但那样每切一次页都要重挂一遍背景、
//! 而背景上有观察者——漏挂一次就是"设置页返回后按钮全都不响应"。

use bevy::prelude::*;

use super::*;

use crate::data::GameData;
use crate::hud::{INK_DIM, INK_HOT, text_style};
use crate::state::AppState;
use bevy::ui::GlobalZIndex;

/// 底板里给"页内容"留的空槽。
///
/// 底板是居中的纵向流：标题 → **这个槽** → 页脚。页内容由子状态的 `OnEnter`
/// 建，必须插在中间而不是追加到末尾——否则会跑到页脚下面。
#[derive(Component)]
pub(crate) struct MenuBody;

/// 自动开局计时器。只在 `AutoPress` 路径上有意义。
#[derive(Resource)]
pub(crate) struct MenuAutoTimer(pub(crate) Timer);

impl Default for MenuAutoTimer {
    fn default() -> Self {
        Self(Timer::from_seconds(AUTO_PRESS_DELAY, TimerMode::Once))
    }
}

/// `OnEnter(AppState::Menu)`：底板与两页共用的框架。
///
/// # 三层寿命，三个 `DespawnOnExit`
///
/// | 这一层 | 谁建 | 活到 |
/// |---|---|---|
/// | 底板 / 标题 / 页脚 | 这里 | 离开 `AppState::Menu` |
/// | 主页四项 | [`setup_main_page`] | 离开 `MenuState::Main` |
/// | 设置页 | [`setup_settings_page`] | 离开 `MenuState::Settings` |
///
/// 三条寿命各由一个 `DespawnOnExit` 表达，代码里没有"谁记得手动删"的位置。
/// 这是从官方 `game_menu` 示例借来的唯一一条结构性做法：
/// **一屏 = 一个状态 = 一棵随状态生灭的实体树。**
///
/// # 页内容为什么挂在一个空槽里
///
/// 底板是居中的纵向流（标题 → 页内容 → 页脚），页内容必须插在中间。
/// 在这里先留一个空容器（[`MenuBody`]），页 setup 往里 spawn 即可，
/// 不需要算 `insert_children` 的下标。
///
/// 这依赖"父状态的 `OnEnter` 先于子状态的 `OnEnter`"。那不是巧合：
/// `SubStates` 的存在性由父状态算出来，父状态没进去就不可能有子状态。
/// `TOG_SIM_INPUT` 那条路径上 `MenuState` 干脆不存在
/// （见 [`MenuState::should_exist`]），所以两个页 setup 根本不会跑。
///
/// # 全部文案来自配置
///
/// `pilot.ron` 的 `name` / `desc` / `intro`，不在这里写死：写死的症状是
/// "改了配置，界面上没变"，而它不会报错。
pub(crate) fn setup_menu_shell(
    mut commands: Commands,
    data: Res<GameData>,
    mut timer: ResMut<MenuAutoTimer>,
) {
    // 自动脚本路径不搭这一屏：它从头到尾没有一帧可见。
    // `Wait` 与 `AutoPress` 都搭（后者要真的"按下那个按钮"）。
    if route_now() == MenuRoute::Skip {
        return;
    }
    // `Skip` 之外的路径都不该带着计时器进新局。
    timer.0.reset();

    let id = tog_config::pilot::PilotId::default_pilot();
    let Some(pilot) = data.config.pilot.pilot(id) else {
        // 默认棋手不在配置里是 `check_pilot` 的活，轮不到界面兜底。
        return;
    };
    let footer = format!("棋手 {} · {}", pilot.name, pilot.desc);

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(0.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(14.0),
                padding: UiRect::all(Val::Px(32.0)),
                ..default()
            },
            // 全屏不透明：挡在 HUD 与棋盘之前。
            //
            // 颜色与 `main.rs` 的 `ClearColor` 同一个值，于是"菜单"和"世界"
            // 之间没有一条能看出 UI 边界的分割线——玩家看到的是场景还没亮起来，
            // 而不是一个盖在场景上的对话框。
            BackgroundColor(Color::srgb(0.04, 0.05, 0.08)),
            // `GlobalZIndex` 而不是 `ZIndex`：后者是相对兄弟节点的偏移，
            // 而 HUD / 手牌栏是另外几条独立的 UI 分支，兄弟关系不成立。
            GlobalZIndex(100),
            // 这里**不挂** `Pickable`：`bevy_ui` 的 picking backend 对没有
            // 这个组件的节点默认就是"接收事件 + 阻挡下层"，正是全屏挡板要的。
            DespawnOnExit(AppState::Menu),
        ))
        .id();

    // 标题与副标题：两页共用，所以建在这里而不是页 setup 里。
    commands.spawn((
        Text::new("水浒 108"),
        text_style(46.0, INK_HOT),
        Pickable::IGNORE,
        ChildOf(root),
    ));
    commands.spawn((
        Text::new("一百零八人，一页书，一局棋"),
        text_style(15.0, INK_DIM),
        Pickable::IGNORE,
        ChildOf(root),
    ));

    // 页内容的槽：自己不画东西，只占住"标题与页脚之间"这个位置。
    //
    // `row_gap` 是主页那几块之间的间距：开场白与第一个按钮之间没有它就会
    // 贴在一起（原来那个间距写在主页容器的 `row_gap` 上，容器拆掉之后
    // 只剩槽能承担它）。
    commands.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: Val::Px(10.0),
            ..default()
        },
        MenuBody,
        ChildOf(root),
    ));

    commands.spawn((
        Text::new(footer),
        text_style(12.0, INK_DIM),
        Pickable::IGNORE,
        ChildOf(root),
    ));
    commands.spawn((
        Text::new("空格 / 回车 开局 · 设置里可改音量与倍速"),
        text_style(11.0, INK_DIM),
        Pickable::IGNORE,
        MenuHint,
        ChildOf(root),
    ));
}
