//! 主页：标题、三颗按钮、"回车新游戏"。
//!
//! 一颗按钮从建到响应全在这一个文件里：`spawn_menu_button` 建它，
//! `click_*` 响应它。加一颗按钮不需要看别的文件——这正是按屏切的目的。

use bevy::prelude::*;

use super::*;

use crate::components::god::GodRoot;
use crate::ctx::Table;
use crate::data::GameData;
use crate::hud::{INK, INK_HOT, text_style};
use crate::sfx::{Sfx, SfxQueue};
use crate::state::{AppState, start_first_room};
use bevy::app::AppExit;

/// 菜单底部那行会变的说明字。
///
/// 点「读取存档」时它被换成"为什么不行"——一处让玩家能读到原因的地方，
/// 而不是一个点了没反应的按钮。
#[derive(Component)]
pub(crate) struct MenuHint;

/// 「读取存档」按钮（灰的）。
#[derive(Component)]
pub(crate) struct LoadButton;

/// 「设置」按钮。
#[derive(Component)]
pub(crate) struct SettingsButton;

/// 「退出」按钮。
#[derive(Component)]
pub(crate) struct QuitButton;

/// `OnEnter(MenuState::Main)`：开场白与四项。
pub(crate) fn setup_main_page(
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

/// 主页 / 返回那种"整块可点"的按钮。
///
/// 悬停的两个观察者也在这里挂：**"悬停该有什么反应"是一个决定**，
/// 写在一处比在每个 spawn 点各挂三次 `.observe()` 稳。
pub(crate) fn spawn_menu_button<'a>(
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
pub(crate) fn click_new_game(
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
pub(crate) fn request_new_game(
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
pub(crate) fn click_load(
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
pub(crate) fn click_settings(
    _: On<PointerClick>,
    mut next: ResMut<NextState<MenuState>>,
    mut sfx: ResMut<SfxQueue>,
) {
    sfx.push(Sfx::Click);
    next.set(MenuState::Settings);
}

/// 点「退出」。
pub(crate) fn click_quit(
    _: On<PointerClick>,
    mut exit: MessageWriter<AppExit>,
    mut sfx: ResMut<SfxQueue>,
) {
    sfx.push(Sfx::Click);
    println!("▶ 退出（主菜单）");
    exit.write(AppExit::Success);
}
