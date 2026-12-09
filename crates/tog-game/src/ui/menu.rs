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
//! 两页是**子状态**（[`MenuState`]），一屏一实体树，退回去靠 ESC（判据在 [`crate::esc`]）。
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
// `FreelyMutableState` 不在 prelude 里（它只被 `SubStates` 当作 supertrait 用），
// 而手写 `SubStates` 必须同时声明它。
use bevy::state::state::FreelyMutableState;
use bevy::ui::GlobalZIndex;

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

/// 按钮悬停底色：同一个暖色提亮两档。
///
/// 只提亮不换色相：换色相会让"悬停"读作"另一个按钮"，
/// 而它只是同一个按钮的另一种状态。
fn button_hot_bg() -> Color {
    Color::srgba(0.20, 0.16, 0.08, 0.98)
}

/// 灰掉的按钮底色：更冷，饱和度更低。
fn disabled_bg() -> Color {
    Color::srgba(0.07, 0.07, 0.08, 0.95)
}

/// 灰按钮的悬停底色：仍然冷，只亮一档。
///
/// 它必须**有**变化：那个按钮点下去会给"没有存档"的理由，
/// 而"点了没反应"和"没有反馈的灰按钮"是同一种病。
fn disabled_hot_bg() -> Color {
    Color::srgba(0.12, 0.12, 0.14, 0.95)
}

/// 灰字。
fn ink_disabled() -> Color {
    Color::srgb(0.34, 0.34, 0.36)
}

/// 灰字悬停：亮一档，仍然读作"不可用"。
fn ink_disabled_hot() -> Color {
    Color::srgb(0.48, 0.48, 0.50)
}

/// 设置页行与行之间的分隔线。
const ROW_LINE: Color = Color::srgba(0.20, 0.18, 0.14, 0.8);

/// 强调按钮（「新游戏」/「返回」）：暖金边框，悬停更亮。
fn skin_emphasis() -> ButtonSkin {
    ButtonSkin {
        bg: button_bg(),
        border: INK_HOT,
        hot_bg: button_hot_bg(),
        hot_border: INK_HOT,
    }
}

/// 普通按钮：暗边框，悬停转暖。
fn skin_normal() -> ButtonSkin {
    ButtonSkin {
        bg: button_bg(),
        border: INK,
        hot_bg: button_hot_bg(),
        hot_border: INK_HOT,
    }
}

/// 灰掉的按钮：可点，但一眼看得出"这条路暂时不通"。
fn skin_disabled() -> ButtonSkin {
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
fn skin_row() -> ButtonSkin {
    ButtonSkin {
        bg: Color::NONE,
        border: ROW_LINE,
        hot_bg: Color::srgba(0.16, 0.13, 0.07, 0.55),
        hot_border: INK,
    }
}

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

/// 设置页的音量按钮：`up == true` 是「+」，`false` 是「-」。
///
/// 一个带载荷的组件，而不是两个零字段标记（原来是 `VolumeDown` / `VolumeUp`）。
/// 两个标记意味着两个组件类型、两个回调、两处只差一个布尔的实现；
/// 带载荷之后"方向"是数据，将来加"静音"只是多一个变体，不是多一个类型。
#[derive(Component)]
struct VolumeStep {
    up: bool,
}

/// 设置页的倍速行。
#[derive(Component)]
struct SpeedCycle;

/// 设置页的显示模式行。
#[derive(Component)]
struct WindowCycle;

/// 底板里给"页内容"留的空槽。
///
/// 底板是居中的纵向流：标题 → **这个槽** → 页脚。页内容由子状态的 `OnEnter`
/// 建，必须插在中间而不是追加到末尾——否则会跑到页脚下面。
#[derive(Component)]
struct MenuBody;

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
struct ButtonSkin {
    /// 常态底色。`Color::NONE` 表示不画底色（设置页的整行可点区就是这种）。
    bg: Color,
    /// 常态边框色。
    border: Color,
    /// 悬停底色。
    hot_bg: Color,
    /// 悬停边框色。
    hot_border: Color,
}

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
            .add_sub_state::<MenuState>()
            // `Startup` 里只做"要不要跳过菜单"这一件事：它是**时机**问题
            // （脚本第一帧就开点），不能等状态转换。
            .add_systems(Startup, skip_menu_for_script)
            // 建屏：三层，各管各的寿命。
            //
            // 这里没有"每帧把状态投影到 display 上"的系统了。曾经有——
            // `sync_menu_visibility` 遍历所有 `Pane` 改 `display`，理由是
            // "切页只改画面"。它的真实代价不是那次遍历，而是**它必须存在**：
            // 一旦"当前在哪一页"是资源，画面就得靠有人不停地把资源抄过来。
            // 改成子状态之后，抄写这一步没有存在的必要了。
            .add_systems(OnEnter(AppState::Menu), setup_menu_shell)
            .add_systems(OnEnter(MenuState::Main), setup_main_page)
            .add_systems(OnEnter(MenuState::Settings), setup_settings_page)
            // 值刷新只在设置页跑：别的页面上没有 `SettingsValue`，跑了也是空转。
            .add_systems(
                Update,
                sync_settings_text.run_if(in_state(MenuState::Settings)),
            )
            // 空格 / 回车开局只在主页生效。原来那句 `if *page != Main` 搬到了
            // 这里——`run_if` 是声明，函数体里的 `return` 是约定，前者删不掉。
            .add_systems(
                Update,
                (menu_keys, auto_press_new_game).run_if(in_state(MenuState::Main)),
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
fn initial_page(raw: Option<&str>) -> MenuState {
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
fn setup_menu_shell(mut commands: Commands, data: Res<GameData>, mut timer: ResMut<MenuAutoTimer>) {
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

/// `OnEnter(MenuState::Main)`：开场白与四项。
fn setup_main_page(
    mut commands: Commands,
    data: Res<GameData>,
    bodies: Query<Entity, With<MenuBody>>,
) {
    // 底板没建（`Skip` 路径）或建失败：没有地方可挂，直接不建。
    // 这不是错误分支——`Skip` 路径上本来就不该有菜单。
    let Ok(body) = bodies.single() else {
        return;
    };

    // 开场白：只有配置里写了 `intro` 的棋手才有（当前只有穿越者）。
    // 它是这个设定在**窗口里**第一次出现——此前只打在 `stdout`。
    let id = tog_config::pilot::PilotId::default_pilot();
    let intro = data
        .config
        .pilot
        .pilot(id)
        .and_then(|p| p.intro.clone())
        .unwrap_or_default();
    if !intro.is_empty() {
        let box_ = commands
            .spawn((
                Node {
                    max_width: Val::Px(660.0),
                    margin: UiRect::vertical(Val::Px(6.0)),
                    ..default()
                },
                Pickable::IGNORE,
                ChildOf(body),
            ))
            .id();
        commands.spawn((
            Text::new(intro),
            text_style(13.5, INK),
            Pickable::IGNORE,
            ChildOf(box_),
        ));
    }

    spawn_menu_button(
        &mut commands,
        body,
        "新 游 戏",
        skin_emphasis(),
        INK_HOT,
        (),
    )
    .observe(click_new_game);
    // 「读取存档」：灰的，点下去给理由（见模块文档）。
    // 它仍然可点——"没有反馈的灰按钮"和"点了没反应"是同一种病。
    spawn_menu_button(
        &mut commands,
        body,
        "读 取 存 档",
        skin_disabled(),
        ink_disabled(),
        LoadButton,
    )
    .observe(click_load);
    spawn_menu_button(
        &mut commands,
        body,
        "设 置",
        skin_normal(),
        INK,
        SettingsButton,
    )
    .observe(click_settings);
    spawn_menu_button(&mut commands, body, "退 出", skin_normal(), INK, QuitButton)
        .observe(click_quit);
}

/// `OnEnter(MenuState::Settings)`：常规设置。
///
/// 值不在这里写（这里放的是空串），由 [`sync_settings_text`] 刷成当前状态。
/// 理由见那条系统的文档：**回调只改状态，界面只读状态。**
fn setup_settings_page(mut commands: Commands, bodies: Query<Entity, With<MenuBody>>) {
    let Ok(body) = bodies.single() else {
        return;
    };

    // 定宽容器：设置行是"名字靠左、值靠右"，宽度必须稳定。
    let panel = commands
        .spawn((
            Node {
                width: Val::Px(ROW_W),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                row_gap: Val::Px(2.0),
                ..default()
            },
            ChildOf(body),
        ))
        .id();

    commands.spawn((
        Text::new("常 规 设 置"),
        text_style(20.0, INK_HOT),
        Node {
            margin: UiRect::bottom(Val::Px(8.0)),
            ..default()
        },
        Pickable::IGNORE,
        ChildOf(panel),
    ));

    // 音效开关：整行可点。
    let row = spawn_setting_row(&mut commands, panel, "音效", skin_row(), SfxToggle);
    spawn_value_slot(&mut commands, row, "sfx");
    commands
        .entity(row)
        .observe(hover_in)
        .observe(hover_out)
        .observe(click_sfx_toggle);

    // 主音量：`- 值 +`，两头各自可点，中间的缝不响应。
    let row = spawn_setting_row(&mut commands, panel, "主音量", skin_row(), ());
    let group = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                ..default()
            },
            ChildOf(row),
        ))
        .id();
    spawn_arrow(&mut commands, group, "-", false).observe(click_volume_step);
    commands.spawn((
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
        ChildOf(group),
    ));
    spawn_arrow(&mut commands, group, "+", true).observe(click_volume_step);

    // 战斗倍速：整行可点，循环切换。
    let row = spawn_setting_row(&mut commands, panel, "战斗倍速", skin_row(), SpeedCycle);
    spawn_value_slot(&mut commands, row, "speed");
    commands
        .entity(row)
        .observe(hover_in)
        .observe(hover_out)
        .observe(click_speed);

    // 显示模式：整行可点。
    let row = spawn_setting_row(&mut commands, panel, "显示模式", skin_row(), WindowCycle);
    spawn_value_slot(&mut commands, row, "window");
    commands
        .entity(row)
        .observe(hover_in)
        .observe(hover_out)
        .observe(click_window);

    // 「返回」
    let back = spawn_menu_button(
        &mut commands,
        panel,
        "返 回  ESC",
        skin_emphasis(),
        INK_HOT,
        BackButton,
    );
    // 返回按钮比主页那四个小一圈，宽度靠覆写 `Node` 而不是再造一个函数。
    let back_id = back.id();
    commands
        .entity(back_id)
        .insert((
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
            ChildOf(panel),
        ))
        .observe(click_back);
}

/// 主页 / 返回那种"整块可点"的按钮。
///
/// 悬停的两个观察者也在这里挂：**"悬停该有什么反应"是一个决定**，
/// 写在一处比在每个 spawn 点各挂三次 `.observe()` 稳。
fn spawn_menu_button<'a>(
    commands: &'a mut Commands,
    parent: Entity,
    label: &str,
    skin: ButtonSkin,
    ink: Color,
    mark: impl Bundle,
) -> EntityCommands<'a> {
    let e = commands
        .spawn((
            Node {
                width: Val::Px(BUTTON_W),
                height: Val::Px(BUTTON_H),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(skin.bg),
            BorderColor::all(skin.border),
            skin,
            mark,
            ChildOf(parent),
        ))
        .id();
    commands.spawn((
        Text::new(label),
        text_style(BUTTON_FONT, ink),
        // 文字退出去：命中的应当是按钮本体。
        // 与 HUD 的「开战」同一条理由——"我停的是不是那个按钮"
        // 需要一个确定的答案，而不是靠冒泡。
        Pickable::IGNORE,
        ChildOf(e),
    ));
    // `observe` 返回 `&mut EntityCommands`，而调用方要接着挂点击观察者，
    // 所以先声明再链，最后把值交回去。
    let mut ec = commands.entity(e);
    ec.observe(hover_in).observe(hover_out);
    ec
}

/// 设置页的一行：左标签 + 右侧留给调用者填。
fn spawn_setting_row(
    commands: &mut Commands,
    panel: Entity,
    label: &str,
    skin: ButtonSkin,
    mark: impl Bundle,
) -> Entity {
    let row = commands
        .spawn((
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
            BackgroundColor(skin.bg),
            BorderColor::all(skin.border),
            skin,
            mark,
            ChildOf(panel),
        ))
        .id();
    commands.spawn((
        Text::new(label),
        text_style(ROW_FONT, INK),
        Pickable::IGNORE,
        ChildOf(row),
    ));
    row
}

/// 设置页右侧的值槽。内容是空串，由 [`sync_settings_text`] 填。
fn spawn_value_slot(commands: &mut Commands, row: Entity, key: &'static str) {
    commands.spawn((
        Text::new(""),
        text_style(ROW_FONT, INK_HOT),
        Pickable::IGNORE,
        SettingsValue(key),
        ChildOf(row),
    ));
}

/// 音量的小方块箭头。
///
/// `-` / `+` 用 ASCII 而不是 `◀`/`▶`：后者（U+25C0/25B6）不在
/// `FONT_FAMILIES` 的那几套字体里，渲染出来是两个**蓝色空方块**
/// （缺字形的占位），而"渲染成功但没有字形"不会报错，只会让按钮看起来像坏了。
fn spawn_arrow<'a>(
    commands: &'a mut Commands,
    parent: Entity,
    glyph: &str,
    up: bool,
) -> EntityCommands<'a> {
    let skin = skin_emphasis();
    let e = commands
        .spawn((
            Node {
                width: Val::Px(22.0),
                height: Val::Px(22.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(skin.bg),
            BorderColor::all(skin.border),
            skin,
            VolumeStep { up },
            ChildOf(parent),
        ))
        .id();
    commands.spawn((
        Text::new(glyph),
        text_style(16.0, INK_HOT),
        Pickable::IGNORE,
        ChildOf(e),
    ));
    // `observe` 返回 `&mut EntityCommands`，而调用方要接着挂点击观察者，
    // 所以先声明再链，最后把值交回去。
    let mut ec = commands.entity(e);
    ec.observe(hover_in).observe(hover_out);
    ec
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
///
/// 切页是**一次状态转换**，不是改一个字段：`OnExit(MenuState::Main)` 拆掉主页，
/// `OnEnter(MenuState::Settings)` 建设置页，两个 `DespawnOnExit` 各自收尾。
/// 这里因此只有一行，不需要"改完再通知谁去刷新画面"。
fn click_settings(
    _: On<PointerClick>,
    mut next: ResMut<NextState<MenuState>>,
    mut sfx: ResMut<SfxQueue>,
) {
    sfx.push(Sfx::Click);
    next.set(MenuState::Settings);
}

/// 点「退出」。
fn click_quit(_: On<PointerClick>, mut exit: MessageWriter<AppExit>, mut sfx: ResMut<SfxQueue>) {
    sfx.push(Sfx::Click);
    println!("▶ 退出（主菜单）");
    exit.write(AppExit::Success);
}

/// 点「返回」。
fn click_back(
    _: On<PointerClick>,
    mut next: ResMut<NextState<MenuState>>,
    mut sfx: ResMut<SfxQueue>,
) {
    sfx.push(Sfx::Click);
    next.set(MenuState::Main);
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

/// 点音量箭头：按组件上的方向走一格。
///
/// 一个回调服务两个按钮。原来是 `click_volume_down` / `click_volume_up`
/// 两段只差一个布尔的实现——那种重复不会出错，但会让"加一个静音键"
/// 变成再抄一段。
fn click_volume_step(
    event: On<PointerClick>,
    steps: Query<&VolumeStep>,
    mut bank: ResMut<SfxBank>,
    mut sfx: ResMut<SfxQueue>,
) {
    // 事件落在箭头本身（文字挂 `Pickable::IGNORE` 退出了命中）。
    let Ok(step) = steps.get(event.entity) else {
        return;
    };
    let v = bank.step_master(step.up);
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
/// 与按钮走同一条 `start_first_room`：这里**不**再判"状态是不是 Menu"，
/// 由 `run_if(in_state(MenuState::Main))` 保证——两处都判的话，将来改菜单
/// 的可见条件时会出现"看得见但按不了"。
///
/// "只在主页生效"也从函数体里搬到了装配处：原来是一句
/// `if *page != Main { return }`，而设置页上按空格开一局，正是玩家调音量时
/// 误触就能中新局的那种 bug。现在那条规则由 `in_state` 承担，删不掉也漏不掉。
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
fn hover_in(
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
fn hover_out(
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

/// 把设置页的值刷成当前状态。
///
/// # 为什么按钮回调不自己写文本
///
/// 回调能拿到 `ResMut`，但拿不到"别的实体上的 `Text`"——那需要一条
/// 带过滤的 `Query`，而每个回调各写一份过滤条件是四份要同步维护的
/// 字符串键。这里反过来：回调只改状态，这一处负责"状态长什么样"。
///
/// # 为什么仍然每帧对账
///
/// 它只在设置页跑（`run_if(in_state(MenuState::Settings))`），
/// 而这一页上"值变了"的唯一来源就是那四个按钮——四个字符串比较比
/// 维护一份"哪个资源变了"的条件便宜。**进页第一帧也要刷**，而
/// "刚进这一页"在 `Update` 里没有一个干净的表达（`Added<SettingsValue>`
/// 能表达，但它与"值变了"是两条独立的触发路径，合成一个系统反而更绕）。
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
}
