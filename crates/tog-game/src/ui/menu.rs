//! 主菜单：一局开始之前的那几屏。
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
//! # 两页：主页与设置
//!
//! 主页四项：新游戏 / 读取存档 / 设置 / 退出。设置页放常规设置。
//! 两页之间用 [`MenuPage`] 切换，退回去靠 ESC（判据在 [`crate::esc`]）。
//!
//! ## 「读取存档」为什么是灰的
//!
//! 本仓库**没有存档系统**。`docs/18` 的「主菜单」一节已经把这件事写清楚：
//! 「全新的存档」当下能兑现的确切含义只是"把整局拉回 `Startup` 造出来的状态"；
//! 真去写一个存档文件，等于提前实现一个不存在的局外成长系统的一部分。
//!
//! 但这个按钮不能凭空消失：它是这一屏的四个承诺之一，删掉之后玩家会问
//! "这游戏能不能存"。所以它**在**，灰着，并且**点下去会说清为什么**
//! ——一条"没有反馈的灰按钮"和"点了没反应"是同一种病。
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

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::ui::{Display, GlobalZIndex};

use crate::components::god::GodRoot;
use crate::ctx::Table;
use crate::data::GameData;
use crate::hud::{INK, INK_DIM, INK_HOT, text_style};
use crate::settings::Settings;
use crate::sfx::{Sfx, SfxBank, SfxQueue};
use crate::state::{AppState, start_first_room};

/// 主页按钮宽度。
const BUTTON_W: f32 = 248.0;
/// 主页按钮高度。
const BUTTON_H: f32 = 52.0;
/// 设置页一行的高度。
const ROW_H: f32 = 38.0;
/// 设置页整块的宽度。
const ROW_W: f32 = 392.0;
/// 设置页正文字号。
const ROW_FONT: f32 = 15.0;
/// 主页按钮字号。
const BUTTON_FONT: f32 = 19.0;

/// 按钮底色：与棋盘格子的暗色同族，但更暖一点（黄褐），
/// 让它在一屏冷色底盘上读作"可以按"。
fn button_bg() -> Color {
    Color::srgba(0.11, 0.09, 0.05, 0.95)
}

/// 灰掉的按钮底色：更冷，饱和度更低。
fn disabled_bg() -> Color {
    Color::srgba(0.07, 0.07, 0.08, 0.95)
}

/// 灰字。
fn ink_disabled() -> Color {
    Color::srgb(0.34, 0.34, 0.36)
}

/// 设置在主页 / 设置页之间。
///
/// 一个 `Resource` 而不是 `SubStates`：这两页的差别**只在画面上**
/// ——主页和设置页背后都是"这一局还没开始"，没有任何系统需要按页决定
/// 跑不跑。做成子状态会给所有 `in_state(AppState::Menu)` 加一层
/// "要不要再判页"的负担，而那是纯噪音。
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MenuPage {
    /// 主页：四项。
    #[default]
    Main,
    /// 设置页：常规设置。
    Settings,
}

/// 菜单里的哪一块。显隐由状态与页共同决定（见 [`sync_menu_visibility`]）。
///
/// 合成一个枚举而不是四个标记组件：四个标记会逼出四个各自带 `Without`
/// 的 `Query<&mut Node>`（否则 Bevy 认为它们可能命中同一实体会 panic），
/// 而这一处真正关心的只是"这一块该不该显示"。
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    /// 整屏底板。
    Root,
    /// 主页的四项。
    Main,
    /// 设置页。
    Settings,
    /// 开场白（只有主页有）。
    Intro,
}

/// 「新游戏」按钮。也是 `input_sim` 需要定位时的锚点。
#[derive(Component)]
pub(crate) struct NewGameButton;

/// 设置页上某个值的文本槽。
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct SettingsValue(&'static str);

/// 菜单底部那行会变的说明字。
///
/// 点「读取存档」时它被换成"为什么不行"——一处让玩家能读到原因的地方，
/// 而不是一个点了没反应的按钮。
#[derive(Component)]
struct MenuHint;

/// 「读取存档」按钮（灰的）。
#[derive(Component)]
struct LoadButton;

/// 「设置」按钮。
#[derive(Component)]
struct SettingsButton;

/// 「退出」按钮。
#[derive(Component)]
struct QuitButton;

/// 设置页的「返回」按钮。
#[derive(Component)]
struct BackButton;

/// 设置页的音效开关行。
#[derive(Component)]
struct SfxToggle;

/// 设置页的音量减小 / 增大按钮。
#[derive(Component)]
struct VolumeDown;

/// 见 [`VolumeDown`]。
#[derive(Component)]
struct VolumeUp;

/// 设置页的倍速行。
#[derive(Component)]
struct SpeedCycle;

/// 设置页的显示模式行。
#[derive(Component)]
struct WindowCycle;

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
            .init_resource::<MenuPage>()
            .add_systems(Startup, (setup_menu, skip_menu_for_script).chain())
            // 显隐每帧对一次账。
            //
            // 原来挂在 `resource_changed::<State<AppState>>` 上，为了省这次
            // 遍历。加了第二页之后就不成立了：切页改的是 `MenuPage`，
            // 状态一动没动——条件不成立，设置页点下去**画面不变**。
            // 而 `SystemCondition::or_else` 那条路一旦漏掉一个来源，
            // 症状同样是"某个入口点了没反应"，且不报错。
            //
            // 代价是每帧遍历 6 个节点，且**内容没变就不写**（写 `display`
            // 才会触发重排）。这条账比"猜哪些资源会变"便宜。
            .add_systems(Update, sync_menu_visibility)
            // 设置页的值每帧对一次账：改动来自按钮回调，而回调写不了
            // "别的实体上的文本"。这里只做"内容没变就不写"的比对。
            .add_systems(Update, sync_settings_text.run_if(in_state(AppState::Menu)))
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
fn initial_page(raw: Option<&str>) -> MenuPage {
    match raw.map(str::trim) {
        Some("settings" | "设置") => MenuPage::Settings,
        _ => MenuPage::Main,
    }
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

/// `Startup`：搭菜单。
///
/// 全部文案来自配置（`pilot.ron` 的 `desc` / `intro`），不在这里写死：
/// 文案写死的症状是"改了配置，界面上没变"，而它不会报错。
fn setup_menu(
    mut commands: Commands,
    data: Res<GameData>,
    state: Res<State<AppState>>,
    mut page: ResMut<MenuPage>,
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

    // 开发期可以直接落在某一页（见 `initial_page`）。
    let raw = std::env::var("TOG_MENU_PAGE").ok();
    *page = initial_page(raw.as_deref());

    let cfg = &data.config.pilot;
    // 用完整路径而不是 `crate::pilot::PilotId`：后者是 `pilot.rs` 里的
    // 私有 `use`，借道它会依赖"那个模块恰好把它导进来了"。
    let id = tog_config::pilot::PilotId::default_pilot();
    let Some(pilot) = cfg.pilot(id) else {
        // 默认棋手不在配置里是 `check_pilot` 的活，轮不到界面兜底。
        return;
    };
    let footer = format!("棋手 {} · {}", pilot.name, pilot.desc);
    let intro = pilot.intro.clone().unwrap_or_default();

    // 启动时若已经不在菜单（`TOG_AUTOBATTLE` 先推了状态），直接不显示。
    let in_menu = *state.get() == AppState::Menu;
    let show = |on: bool| {
        if in_menu && on {
            Display::Flex
        } else {
            Display::None
        }
    };
    let main_shown = show(*page == MenuPage::Main);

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
                row_gap: Val::Px(14.0),
                padding: UiRect::all(Val::Px(32.0)),
                display: show(true),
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
            Pane::Root,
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
            // 设置页上不显示：那一页要读的是数值，不是故事。
            if !intro.is_empty() {
                root.spawn((
                    Node {
                        max_width: Val::Px(660.0),
                        margin: UiRect::vertical(Val::Px(6.0)),
                        display: main_shown,
                        ..default()
                    },
                    Pickable::IGNORE,
                    Pane::Intro,
                ))
                .with_children(|box_| {
                    box_.spawn((Text::new(intro), text_style(13.5, INK), Pickable::IGNORE));
                });
            }

            // ---- 主页 ----
            root.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(10.0),
                    display: main_shown,
                    ..default()
                },
                Pane::Main,
            ))
            .with_children(|main| {
                // 「新游戏」
                main.spawn((
                    Node {
                        width: Val::Px(BUTTON_W),
                        height: Val::Px(BUTTON_H),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(6.0)),
                        ..default()
                    },
                    BackgroundColor(button_bg()),
                    BorderColor::all(INK_HOT),
                    Pickable::default(),
                    NewGameButton,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("新 游 戏"),
                        text_style(BUTTON_FONT, INK_HOT),
                        // 文字退出去：命中的应当是按钮本体。
                        // 与 HUD 的「开战」同一条理由——"我停的是不是那个按钮"
                        // 需要一个确定的答案，而不是靠冒泡。
                        Pickable::IGNORE,
                    ));
                })
                .observe(click_new_game)
                .observe(crate::sfx::hover_sfx);

                // 「读取存档」：灰的，点下去给理由（见模块文档）。
                main.spawn((
                    Node {
                        width: Val::Px(BUTTON_W),
                        height: Val::Px(BUTTON_H),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(6.0)),
                        ..default()
                    },
                    BackgroundColor(disabled_bg()),
                    BorderColor::all(ink_disabled()),
                    Pickable::default(),
                    LoadButton,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("读 取 存 档"),
                        text_style(BUTTON_FONT, ink_disabled()),
                        Pickable::IGNORE,
                    ));
                })
                .observe(click_load)
                .observe(crate::sfx::hover_sfx);

                // 「设置」
                main.spawn((
                    Node {
                        width: Val::Px(BUTTON_W),
                        height: Val::Px(BUTTON_H),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(6.0)),
                        ..default()
                    },
                    BackgroundColor(button_bg()),
                    BorderColor::all(INK),
                    Pickable::default(),
                    SettingsButton,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("设 置"),
                        text_style(BUTTON_FONT, INK),
                        Pickable::IGNORE,
                    ));
                })
                .observe(click_settings)
                .observe(crate::sfx::hover_sfx);

                // 「退出」
                main.spawn((
                    Node {
                        width: Val::Px(BUTTON_W),
                        height: Val::Px(BUTTON_H),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(6.0)),
                        ..default()
                    },
                    BackgroundColor(button_bg()),
                    BorderColor::all(INK),
                    Pickable::default(),
                    QuitButton,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("退 出"),
                        text_style(BUTTON_FONT, INK),
                        Pickable::IGNORE,
                    ));
                })
                .observe(click_quit)
                .observe(crate::sfx::hover_sfx);
            });

            // ---- 设置页 ----
            root.spawn((
                Node {
                    width: Val::Px(ROW_W),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    row_gap: Val::Px(2.0),
                    display: show(*page == MenuPage::Settings),
                    ..default()
                },
                Pane::Settings,
            ))
            .with_children(|page| {
                page.spawn((
                    Text::new("常 规 设 置"),
                    text_style(20.0, INK_HOT),
                    Node {
                        margin: UiRect::bottom(Val::Px(8.0)),
                        ..default()
                    },
                    Pickable::IGNORE,
                ));

                // 音效开关：整行可点。
                page.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(ROW_H),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(Val::Px(10.0)),
                        border: UiRect::bottom(Val::Px(1.0)),
                        ..default()
                    },
                    BorderColor::all(Color::srgba(0.20, 0.18, 0.14, 0.8)),
                    Pickable::default(),
                    SfxToggle,
                ))
                .with_children(|row| {
                    row.spawn((
                        Text::new("音效"),
                        text_style(ROW_FONT, INK),
                        Pickable::IGNORE,
                    ));
                    row.spawn((
                        Text::new(""),
                        text_style(ROW_FONT, INK_HOT),
                        Pickable::IGNORE,
                        SettingsValue("sfx"),
                    ));
                })
                .observe(click_sfx_toggle)
                .observe(crate::sfx::hover_sfx);

                // 主音量：◀ 数值 ▶，两头各自可点。
                page.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(ROW_H),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(Val::Px(10.0)),
                        border: UiRect::bottom(Val::Px(1.0)),
                        ..default()
                    },
                    BorderColor::all(Color::srgba(0.20, 0.18, 0.14, 0.8)),
                    // 行本身不做可拾取：它中间有两条缝，缝隙里的点击应当落到
                    // 底板而不是某个隐藏的整行按钮上。
                    Pickable::IGNORE,
                ))
                .with_children(|row| {
                    row.spawn((
                        Text::new("主音量"),
                        text_style(ROW_FONT, INK),
                        Pickable::IGNORE,
                    ));
                    row.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    })
                    .with_children(|group| {
                        group
                            .spawn((arrow_button(), VolumeDown))
                            .with_children(|b| {
                                b.spawn((
                                    // ASCII 的 `-` / `+` 而不是 `◀`/`▶`：
                                    // 后者（U+25C0/25B6）不在 `FONT_FAMILIES` 的
                                    // 那几套字体里，渲染出来是两个**蓝色空方块**
                                    // （缺字形的占位），而"渲染成功但没有字形"
                                    // 不会报错，只会让按钮看起来像坏了。
                                    Text::new("-"),
                                    text_style(16.0, INK_HOT),
                                    Pickable::IGNORE,
                                ));
                            })
                            .observe(click_volume_down)
                            .observe(crate::sfx::hover_sfx);
                        group.spawn((
                            Text::new(""),
                            text_style(ROW_FONT, INK_HOT),
                            // 定宽：音量从 9% 走到 100% 时数字位数会变，
                            // 不定宽会让两边的箭头跟着左右跳。
                            Node {
                                width: Val::Px(44.0),
                                justify_content: JustifyContent::Center,
                                ..default()
                            },
                            Pickable::IGNORE,
                            SettingsValue("volume"),
                        ));
                        group
                            .spawn((arrow_button(), VolumeUp))
                            .with_children(|b| {
                                b.spawn((
                                    // 同上：`+` 是 ASCII。
                                    Text::new("+"),
                                    text_style(16.0, INK_HOT),
                                    Pickable::IGNORE,
                                ));
                            })
                            .observe(click_volume_up)
                            .observe(crate::sfx::hover_sfx);
                    });
                });

                // 战斗倍速：整行可点，循环切换。
                page.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(ROW_H),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(Val::Px(10.0)),
                        border: UiRect::bottom(Val::Px(1.0)),
                        ..default()
                    },
                    BorderColor::all(Color::srgba(0.20, 0.18, 0.14, 0.8)),
                    Pickable::default(),
                    SpeedCycle,
                ))
                .with_children(|row| {
                    row.spawn((
                        Text::new("战斗倍速"),
                        text_style(ROW_FONT, INK),
                        Pickable::IGNORE,
                    ));
                    row.spawn((
                        Text::new(""),
                        text_style(ROW_FONT, INK_HOT),
                        Pickable::IGNORE,
                        SettingsValue("speed"),
                    ));
                })
                .observe(click_speed)
                .observe(crate::sfx::hover_sfx);

                // 显示模式：整行可点。
                page.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(ROW_H),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(Val::Px(10.0)),
                        border: UiRect::bottom(Val::Px(1.0)),
                        ..default()
                    },
                    BorderColor::all(Color::srgba(0.20, 0.18, 0.14, 0.8)),
                    Pickable::default(),
                    WindowCycle,
                ))
                .with_children(|row| {
                    row.spawn((
                        Text::new("显示模式"),
                        text_style(ROW_FONT, INK),
                        Pickable::IGNORE,
                    ));
                    row.spawn((
                        Text::new(""),
                        text_style(ROW_FONT, INK_HOT),
                        Pickable::IGNORE,
                        SettingsValue("window"),
                    ));
                })
                .observe(click_window)
                .observe(crate::sfx::hover_sfx);

                // 「返回」
                page.spawn((
                    Node {
                        width: Val::Px(112.0),
                        height: Val::Px(38.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(6.0)),
                        margin: UiRect::top(Val::Px(14.0)),
                        align_self: AlignSelf::Center,
                        ..default()
                    },
                    BackgroundColor(button_bg()),
                    BorderColor::all(INK_HOT),
                    Pickable::default(),
                    BackButton,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("返 回  ESC"),
                        text_style(14.0, INK_HOT),
                        Pickable::IGNORE,
                    ));
                })
                .observe(click_back)
                .observe(crate::sfx::hover_sfx);
            });

            // ---- 页脚（两页共用）----
            root.spawn((
                Text::new(footer),
                text_style(12.0, INK_DIM),
                Pickable::IGNORE,
            ));
            root.spawn((
                Text::new("空格 / 回车 开局 · 设置里可改音量与倍速"),
                text_style(11.0, INK_DIM),
                Pickable::IGNORE,
                MenuHint,
            ));
        });
}

/// 音量箭头的小方块。
///
/// 返回一个整束组件而不是单个 `Node`：一个只有 `Node` 和标记的方块
/// **看不见边框、也点不到**（`BorderColor` 缺失意味着 `border` 宽度不画任何东西，
/// `Pickable` 缺失意味着点击穿过去）。这两件事都不会报错，只会"按了没反应"。
fn arrow_button() -> (Node, BackgroundColor, BorderColor, Pickable) {
    (
        Node {
            width: Val::Px(22.0),
            height: Val::Px(22.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            ..default()
        },
        BackgroundColor(button_bg()),
        BorderColor::all(INK_HOT),
        Pickable::default(),
    )
}

/// 点「新游戏」→ 进序章，不再直接开局。
///
/// 初始化（`start_first_room`）挪到序章的"任一 eligible 键"之后：
/// 玩家在片头按 ESC 退回主页时，不该已经有一局被初始化过——
/// 虽然退回主页再点一次会重来，但那意味着"看一眼片头"和"开了两局"
/// 在同一段操作里发生，日志会分不清。
///
/// 自动路径例外：`TOG_AUTOPLAY` / `TOG_SIM_INPUT` 按帧推进，停在片头等
/// 按键会立刻超时。这两条路径直接落到整备，与它们在 `skip_menu_for_script`
/// 里跳过主菜单是同一个理由。
fn click_new_game(
    _: On<PointerClick>,
    mut commands: Commands,
    data: Res<GameData>,
    mut table: Table,
    roots: Query<Entity, With<GodRoot>>,
    mut next: ResMut<NextState<AppState>>,
    mut sfx: ResMut<SfxQueue>,
) {
    sfx.push(Sfx::Click);
    request_new_game(&data, &mut table, &roots, &mut commands, &mut next, "按钮");
}

/// 「开始一局」的唯一去向，供按钮 / 键盘 / 自动三条入口共用。
///
/// 三条入口各写一遍分支的话，"自动路径跳过片头"这条规则迟早只改到其中一处——
/// 症状是脚本跑得好好的，人工按空格却卡在片头。判据只有一份，写在这里。
fn request_new_game(
    data: &GameData,
    table: &mut Table,
    roots: &Query<Entity, With<GodRoot>>,
    commands: &mut Commands,
    next: &mut NextState<AppState>,
    via: &str,
) {
    // 自动路径按帧推进，停在片头等按键必然超时；这两条直接开局。
    if route_now() == MenuRoute::Skip || crate::flags::get().autoplay {
        start_first_room(table, data, commands, roots, next);
        println!(
            "▶ 新游戏（{via} · 自动跳过序章）：棋手 {} · 起手 Lv{}",
            table.pilot.name(&data.config),
            table.session.run.level()
        );
        return;
    }
    next.set(AppState::Intro);
    println!("▶ 新游戏（{via}）：先放序章，播完按任意键开局");
}

/// 点「读取存档」：说清为什么不行。
///
/// 不静默、不假装在读：这条路径上唯一诚实的反馈是"没有存档系统"这个事实。
/// 将来接上存档时，这里换成 `next.set(AppState::Ready)` + 反序列化——
/// 而**按钮的位置和文案不用动**。
fn click_load(
    _: On<PointerClick>,
    mut sfx: ResMut<SfxQueue>,
    mut hint: Query<(&mut Text, &mut TextColor), With<MenuHint>>,
) {
    sfx.push(Sfx::Click);
    let msg = "存档系统尚未接入（依赖局外成长）：「新游戏」即全新开局，进度不保存";
    for (mut text, mut color) in &mut hint {
        text.0 = msg.to_string();
        // 用警告色：这条是"没做成"，与"已进入设置"必须一眼可辨。
        // 取 `cards::WARN` 而不是在这里再写一遍同一个 rgb——
        // "一条没做成的提示长什么样"应当只有一个答案。
        color.0 = crate::cards::WARN;
    }
    println!("▶ 读取存档：本仓库没有存档系统（见 docs/18 §主菜单）");
}

/// 点「设置」。
fn click_settings(_: On<PointerClick>, mut page: ResMut<MenuPage>, mut sfx: ResMut<SfxQueue>) {
    sfx.push(Sfx::Click);
    *page = MenuPage::Settings;
}

/// 点「退出」。
fn click_quit(_: On<PointerClick>, mut exit: MessageWriter<AppExit>, mut sfx: ResMut<SfxQueue>) {
    sfx.push(Sfx::Click);
    println!("▶ 退出（主菜单）");
    exit.write(AppExit::Success);
}

/// 点「返回」。
fn click_back(_: On<PointerClick>, mut page: ResMut<MenuPage>, mut sfx: ResMut<SfxQueue>) {
    sfx.push(Sfx::Click);
    *page = MenuPage::Main;
}

/// 点「音效」：开/关。
///
/// # 为什么关掉时没有点击音
///
/// 关掉这一下本身仍会走队列，但 `flush_queue` 读的是**此刻**的
/// `cfg.enabled`（已经是 `false`），音量算出来是 0——听起来就是"按下去
/// 没声音"。这不是 bug，是唯一说得通的反馈：那一刻声音确实已经关了。
fn click_sfx_toggle(_: On<PointerClick>, mut bank: ResMut<SfxBank>, mut sfx: ResMut<SfxQueue>) {
    if bank.toggle() {
        sfx.push(Sfx::Click);
        println!("▶ 音效：开");
    } else {
        println!("▶ 音效：关（音量仍可调，打开后生效）");
    }
}

/// 点「◀」：音量 -10%。
fn click_volume_down(_: On<PointerClick>, mut bank: ResMut<SfxBank>, mut sfx: ResMut<SfxQueue>) {
    let v = bank.step_master(false);
    sfx.push(Sfx::Click);
    println!("▶ 主音量 {v:.2}");
}

/// 点「▶」：音量 +10%。
fn click_volume_up(_: On<PointerClick>, mut bank: ResMut<SfxBank>, mut sfx: ResMut<SfxQueue>) {
    let v = bank.step_master(true);
    sfx.push(Sfx::Click);
    println!("▶ 主音量 {v:.2}");
}

/// 点「战斗倍速」：下一档。
fn click_speed(_: On<PointerClick>, mut settings: ResMut<Settings>, mut sfx: ResMut<SfxQueue>) {
    let speed = settings.cycle_speed();
    sfx.push(Sfx::Click);
    println!("▶ 战斗倍速 {speed:.0}×");
}

/// 点「显示模式」：窗口 / 全屏。
///
/// 只改 `Settings`，真正落到窗口上的是 `settings::apply_window_mode`：
/// 一个写入口，就不会出现"按钮改了、窗口没变"这种两处不一致。
fn click_window(_: On<PointerClick>, mut settings: ResMut<Settings>, mut sfx: ResMut<SfxQueue>) {
    let full = settings.toggle_window();
    sfx.push(Sfx::Click);
    println!("▶ 显示模式：{}", if full { "全屏" } else { "窗口" });
}

/// 键盘开局。
///
/// 与按钮走同一条 `start_first_room`：这里**不**再判一次"状态是不是 Menu"，
/// 由 `run_if(in_state(AppState::Menu))` 保证——两处都判的话，将来改菜单
/// 的可见条件时会出现"看得见但按不了"。
///
/// 但它必须判**页**：设置页上按空格去开一局，是玩家在调音量时误触
/// 就能中新局的那种 bug。
fn menu_keys(
    keys: Res<ButtonInput<KeyCode>>,
    page: Res<MenuPage>,
    mut commands: Commands,
    data: Res<GameData>,
    mut table: Table,
    roots: Query<Entity, With<GodRoot>>,
    mut next: ResMut<NextState<AppState>>,
) {
    if *page != MenuPage::Main {
        return;
    }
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
    request_new_game(
        &data,
        &mut table,
        &roots,
        &mut commands,
        &mut next,
        "TOG_AUTOPLAY",
    );
}

/// 按状态与页同步菜单显隐。
///
/// 只改 `display`，不生成/销毁实体：菜单里没有随时间变化的内容，
/// 重建只是每局多分配一批实体。
fn sync_menu_visibility(
    state: Res<State<AppState>>,
    page: Res<MenuPage>,
    mut panes: Query<(&Pane, &mut Node)>,
) {
    let in_menu = *state.get() == AppState::Menu;
    for (pane, mut node) in &mut panes {
        let on = match pane {
            Pane::Root => true,
            Pane::Main | Pane::Intro => *page == MenuPage::Main,
            Pane::Settings => *page == MenuPage::Settings,
        };
        let want = if in_menu && on {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != want {
            node.display = want;
        }
    }
}

/// 把设置页的值刷成当前状态。
///
/// # 为什么按钮回调不自己写文本
///
/// 回调能拿到 `ResMut`，但拿不到"别的实体上的 `Text`"——那需要一条
/// 带过滤的 `Query`，而每个回调各写一份过滤条件是四份要同步维护的
/// 字符串键。这里反过来：回调只改状态，这一处负责"状态长什么样"。
fn sync_settings_text(
    bank: Res<SfxBank>,
    settings: Res<Settings>,
    mut values: Query<(&SettingsValue, &mut Text)>,
) {
    for (slot, mut text) in &mut values {
        let want = match slot.0 {
            "sfx" => if bank.enabled() { "开" } else { "关" }.to_string(),
            "volume" => crate::settings::volume_label(bank.master()),
            "speed" => settings.speed_label(),
            "window" => settings.window_label().to_string(),
            // 未知键不写：写一个占位符会把"加了一行但忘了接"变成
            // 看起来正常的一屏。
            _ => continue,
        };
        if text.0 != want {
            text.0 = want;
        }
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

    /// 默认落在主页。
    ///
    /// 这一条看着像废话，但它钉住的是"进入游戏第一屏是不是主页"：
    /// 默认值改成 `Settings` 的话，每一局都会从设置页开始，
    /// 而那不是 bug 崩溃，是一条没人会写进回归清单的体验问题。
    #[test]
    fn 菜单默认落在主页() {
        assert_eq!(MenuPage::default(), MenuPage::Main);
    }

    /// 开发期的起始页开关：认得的才切，其余一律主页。
    #[test]
    fn 起始页开关只认设置页() {
        assert_eq!(initial_page(None), MenuPage::Main);
        assert_eq!(initial_page(Some("")), MenuPage::Main);
        assert_eq!(
            initial_page(Some("settings")),
            MenuPage::Settings,
            "截图要靠这一条直接落在设置页上"
        );
        assert_eq!(initial_page(Some(" 设置 ")), MenuPage::Settings);
        assert_eq!(
            initial_page(Some("Settings")),
            MenuPage::Main,
            "大小写不对就回落：错值的后果应当是看到主页，不是黑屏"
        );
    }
}
