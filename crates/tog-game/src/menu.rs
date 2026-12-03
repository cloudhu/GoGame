//! 主菜单：一局开始之前的那一屏。
//!
//! # 它解决的不是"少一个按钮"
//!
//! 2026-12-03 之前，启动即开局：窗口一开，玩家已经站在第 1 房第 1 波的整备页。
//! 那时「运行第一局」不是一个可做的选择，而是一件已经发生的事。连带三个症状：
//!
//! | 症状 | 根因 |
//! |---|---|
//! | 换不了棋手 | 没有"选谁下"这一步，默认值只能靠环境变量改 |
//! | 开场白只打在 `stdout` | 没有可承载它的界面 |
//! | 分不清"新的一局"和"接着打" | 没有"开始"这个动作，也就没有"重新开始" |
//!
//! 所以这一屏的职责是把「开局」恢复成一个**动作**，而不只是多一个入口。
//!
//! # 为什么不覆盖在 `Ready` 上
//!
//! 浮层方案（`Ready` 照常跑 + 上面盖一层）会让整备期的所有系统在菜单背后
//! 继续工作：`auto_deploy` 会布阵、`auto_forge` 会铸件、`auto_advance`
//! 会在 1 秒后开战。玩家在菜单上停留三秒，回来时已经打完一房。
//! 这就是 `AppState::Menu` 存在的理由——**"这一局还没开始"必须在系统层面成立**。
//!
//! # 自动路径怎么过这一屏
//!
//! 这里最容易做错的一件事，是给 `TOG_AUTOPLAY` 开一条"悄悄跳过菜单"的
//! 后门。它会让 `start_first_room`（真正的开局重置）**在自动验证里永远不执行**——
//! 于是单测和实机都说没问题，而玩家点的那个按钮第一次跑就炸。
//! 本项目已经两次栽在"量的和玩的是两个游戏"上（薪火接线、助燃接线）。
//!
//! 所以默认的无人值守路径走的是**和玩家同一个按钮**：在菜单上停 1 秒，
//! 然后自动按下「新游戏」。只有两条路径真的不等：
//!
//! | 路径 | 做法 | 为什么必须不等 |
//! |---|---|---|
//! | `TOG_SIM_INPUT` | 直接进整备 | 它的脚本按**帧**推进，等一秒就把脚本喂给了菜单 |
//! | `TOG_AUTOBATTLE` | 直接进战斗 | 由 `state::autostart_battle` 处理，与菜单无关 |

use bevy::prelude::*;
use bevy::ui::{Display, GlobalZIndex};

use crate::board::GodRoot;
use crate::ctx::Table;
use crate::data::GameData;
use crate::hud::{INK, INK_DIM, INK_HOT, text_style};
use crate::state::{AppState, start_first_room};

/// 菜单根节点。显隐由状态驱动，不销毁重建。
///
/// 不 `despawn` 而是改 `Display`：菜单里没有随时间变化的内容，
/// 重建它只是每局都多分配一批实体，而 `Display::None` 的代价是零。
#[derive(Component)]
struct MenuRoot;

/// 「新游戏」按钮。也是 `input_sim` 需要定位时的锚点。
#[derive(Component)]
pub(crate) struct NewGameButton;

/// 自动开局前在菜单上停留的时间。
///
/// 1 秒是为了让窗口里的菜单在自动局日志里"存在过"：截图与录屏会拍到它，
/// 而 0 秒会让这一屏在自动路径上等于从未出现。
const AUTO_PRESS_DELAY: f32 = 1.0;

/// 自动路径如何通过菜单。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuRoute {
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
fn menu_route(autoplay: bool, sim_input: bool) -> MenuRoute {
    if sim_input {
        MenuRoute::Skip
    } else if autoplay {
        MenuRoute::AutoPress
    } else {
        MenuRoute::Wait
    }
}

/// 自动开局计时器。只在 `AutoPress` 路径上有意义。
#[derive(Resource)]
struct MenuAutoTimer(Timer);

impl Default for MenuAutoTimer {
    fn default() -> Self {
        Self(Timer::from_seconds(AUTO_PRESS_DELAY, TimerMode::Once))
    }
}

/// 主菜单插件。
pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MenuAutoTimer>()
            .add_systems(Startup, (setup_menu, skip_menu_for_script).chain())
            // 只在状态真的变过时同步显隐：这个查询每帧跑没有意义，
            // 而 UI 树的写入会触发重排。
            .add_systems(
                Update,
                sync_menu_visibility.run_if(resource_changed::<State<AppState>>),
            )
            .add_systems(
                Update,
                (menu_keys, auto_press_new_game).run_if(in_state(AppState::Menu)),
            );
    }
}

/// 自动路径的实际设置：`TOG_SIM_INPUT` 直达，`TOG_AUTOPLAY` 自动按按钮。
fn route_now() -> MenuRoute {
    menu_route(
        crate::flags::get().autoplay,
        std::env::var("TOG_SIM_INPUT").is_ok(),
    )
}

/// `Startup`：`TOG_SIM_INPUT` 一帧都不等。
///
/// 单独一个系统而不是并进 `auto_press_new_game`：那条路径要 `Table`、
/// `Commands`、`Query` 一整套，而这里只需要推一下状态。
/// 更要紧的是**时机**——脚本从第一帧就开始点，晚一帧就少一次点击。
fn skip_menu_for_script(mut next: ResMut<NextState<AppState>>) {
    if route_now() == MenuRoute::Skip {
        println!("▶ TOG_SIM_INPUT：跳过主菜单（脚本按帧推进，等不了）");
        next.set(AppState::Ready);
    }
}

/// `Startup`：搭一屏静态的菜单。
///
/// 全部内容来自配置（`pilot.ron` 的 `desc` / `intro`），不在这里写死文案：
/// 文案写死的症状是"改了配置，界面上没变"，而它不会报错。
fn setup_menu(
    mut commands: Commands,
    data: Res<GameData>,
    state: Res<State<AppState>>,
    mut timer: ResMut<MenuAutoTimer>,
) {
    // 自动路径不搭这一屏：`Display::None` 的节点仍然占一次生成与一次布局，
    // 而无人值守时它从头到尾没有一帧可见。`Wait` 与 `AutoPress` 都搭。
    let route = route_now();
    if route == MenuRoute::Skip {
        return;
    }
    // `Skip` 之外的路径都不该带着计时器进新局。
    timer.0.reset();

    let cfg = &data.config.pilot;
    // 用完整路径而不是 `crate::pilot::PilotId`：后者是 `pilot.rs` 里的
    // 私有 `use`，借道它会依赖"那个模块恰好把它导进来了"。
    let id = tog_config::pilot::PilotId::default_pilot();
    let Some(pilot) = cfg.pilot(id) else {
        // 默认棋手不在配置里是 `check_pilot` 的活，轮不到界面兜底。
        return;
    };
    // 棋手名与代价说明都从配置读：换默认棋手时这一屏跟着变，
    // 不需要回来改文案。
    let footer = format!("棋手 {} · {}", pilot.name, pilot.desc);
    let intro = pilot.intro.clone().unwrap_or_default();

    // 启动时若已经不在菜单（`TOG_AUTOBATTLE` 先推了状态），直接不显示。
    // 这里不能只依赖 `sync_menu_visibility`：它在 `state.is_changed()` 时才跑，
    // 而首帧的初始值得有人给。
    let display = if *state.get() == AppState::Menu {
        Display::Flex
    } else {
        Display::None
    };

    commands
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
                row_gap: Val::Px(18.0),
                padding: UiRect::all(Val::Px(32.0)),
                display,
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
            // **必须可拾取**：UI 节点的默认行为是不参与拾取，
            // 不挂它的话点击会穿过菜单落到下面的「开战」按钮与棋盘格子上——
            // 玩家在菜单上点一下，背后就开始布阵了。
            Pickable::default(),
            MenuRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Text::new("水浒 108"),
                text_style(46.0, INK_HOT),
                Pickable::IGNORE,
            ));
            root.spawn((
                Text::new("一百零八人，一页书，一局棋"),
                text_style(15.0, INK_DIM),
                Pickable::IGNORE,
            ));

            // 开场白：只有配置里写了 `intro` 的棋手才有（当前只有穿越者）。
            // 它是这个设定在**窗口里**第一次出现——此前只打在 `stdout`。
            if !intro.is_empty() {
                root.spawn((
                    Node {
                        max_width: Val::Px(660.0),
                        margin: UiRect::vertical(Val::Px(10.0)),
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|box_| {
                    box_.spawn((Text::new(intro), text_style(13.5, INK), Pickable::IGNORE));
                });
            }

            // 「新游戏」。
            root.spawn((
                Node {
                    width: Val::Px(248.0),
                    height: Val::Px(54.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    margin: UiRect::vertical(Val::Px(8.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.11, 0.09, 0.05, 0.95)),
                BorderColor::all(INK_HOT),
                Pickable::default(),
                NewGameButton,
            ))
            .with_children(|b| {
                b.spawn((
                    Text::new("新 游 戏"),
                    text_style(19.0, INK_HOT),
                    // 文字退出去：命中的应当是按钮本体。
                    // 与 HUD 的「开战」同一条理由——"我停的是不是那个按钮"
                    // 需要一个确定的答案，而不是靠冒泡。
                    Pickable::IGNORE,
                ));
            })
            .observe(click_new_game);

            root.spawn((
                Text::new(footer),
                text_style(12.0, INK_DIM),
                Pickable::IGNORE,
            ));
            root.spawn((
                Text::new("空格 / 回车 也可以开局"),
                text_style(11.0, INK_DIM),
                Pickable::IGNORE,
            ));
        });
}

/// 点「新游戏」。
///
/// 重置走 `start_first_room`——与结束态的 `R` 是**同一个函数**。
/// 两个入口各自实现一份"清空清单"的话，迟早出现"点新游戏"和"按 R"
/// 起手不一样，而玩家只会觉得其中一个坏了。
fn click_new_game(
    _: On<PointerClick>,
    mut commands: Commands,
    data: Res<GameData>,
    mut table: Table,
    roots: Query<Entity, With<GodRoot>>,
    mut next: ResMut<NextState<AppState>>,
) {
    start_first_room(&mut table, &data, &mut commands, &roots, &mut next);
    println!(
        "▶ 新游戏：从第一局初始默认值开始（棋手 {} · 起手 Lv{}）",
        table.pilot.name(&data.config),
        table.session.run.level()
    );
}

/// 键盘开局。
///
/// 与按钮走同一条 `start_first_room`：这里**不**再判一次"状态是不是 Menu"，
/// 由 `run_if(in_state(AppState::Menu))` 保证——两处都判的话，将来改菜单
/// 的可见条件时会出现"看得见但按不了"。
fn menu_keys(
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
    start_first_room(&mut table, &data, &mut commands, &roots, &mut next);
    println!("▶ 新游戏（键盘）：从第一局初始默认值开始");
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
fn auto_press_new_game(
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
    start_first_room(&mut table, &data, &mut commands, &roots, &mut next);
    println!("▶ TOG_AUTOPLAY：在主菜单上自动按下「新游戏」");
}

/// 按状态同步菜单显隐。
fn sync_menu_visibility(state: Res<State<AppState>>, mut root: Query<&mut Node, With<MenuRoot>>) {
    let show = *state.get() == AppState::Menu;
    for mut node in &mut root {
        node.display = if show { Display::Flex } else { Display::None };
    }
}

#[cfg(test)]
mod tests {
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
}
