//! 设置页：四行设置项与它们的左右箭头。
//!
//! 每一行都是"标签 + 值槽 + 两个箭头"，值槽里的文字由 [`sync_settings_text`]
//! 单向往回刷。**改值只走点击**：没有双向绑定，就没有"我改了但界面没跟上"。

use bevy::prelude::*;

use super::*;

use crate::hud::{INK, INK_HOT, text_style};
use crate::settings::Settings;
use crate::sfx::{Sfx, SfxBank, SfxQueue};

/// 设置页上某个值的文本槽。
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SettingsValue(&'static str);

/// 设置页的「返回」按钮。
#[derive(Component)]
pub(crate) struct BackButton;

/// 设置页的音效开关行。
#[derive(Component)]
pub(crate) struct SfxToggle;

/// 设置页的音量按钮：`up == true` 是「+」，`false` 是「-」。
///
/// 一个带载荷的组件，而不是两个零字段标记（原来是 `VolumeDown` / `VolumeUp`）。
/// 两个标记意味着两个组件类型、两个回调、两处只差一个布尔的实现；
/// 带载荷之后"方向"是数据，将来加"静音"只是多一个变体，不是多一个类型。
#[derive(Component)]
pub(crate) struct VolumeStep {
    up: bool,
}

/// 设置页的倍速行。
#[derive(Component)]
pub(crate) struct SpeedCycle;

/// 设置页的显示模式行。
#[derive(Component)]
pub(crate) struct WindowCycle;

/// `OnEnter(MenuState::Settings)`：常规设置。
///
/// 值不在这里写（这里放的是空串），由 [`sync_settings_text`] 刷成当前状态。
/// 理由见那条系统的文档：**回调只改状态，界面只读状态。**
pub(crate) fn setup_settings_page(mut commands: Commands, bodies: Query<Entity, With<MenuBody>>) {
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

/// 设置页的一行：左标签 + 右侧留给调用者填。
pub(crate) fn spawn_setting_row(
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
pub(crate) fn spawn_value_slot(commands: &mut Commands, row: Entity, key: &'static str) {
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
pub(crate) fn spawn_arrow<'a>(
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

/// 点「返回」。
pub(crate) fn click_back(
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
pub(crate) fn click_sfx_toggle(
    _: On<PointerClick>,
    mut bank: ResMut<SfxBank>,
    mut sfx: ResMut<SfxQueue>,
) {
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
pub(crate) fn click_volume_step(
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
pub(crate) fn click_speed(
    _: On<PointerClick>,
    mut settings: ResMut<Settings>,
    mut sfx: ResMut<SfxQueue>,
) {
    let speed = settings.cycle_speed();
    sfx.push(Sfx::Click);
    println!("▶ 战斗倍速 {speed:.0}×");
}

/// 点「显示模式」：窗口 / 全屏。
///
/// 只改 `Settings`，真正落到窗口上的是 `settings::apply_window_mode`：
/// 一个写入口，就不会出现"按钮改了、窗口没变"这种两处不一致。
pub(crate) fn click_window(
    _: On<PointerClick>,
    mut settings: ResMut<Settings>,
    mut sfx: ResMut<SfxQueue>,
) {
    let full = settings.toggle_window();
    sfx.push(Sfx::Click);
    println!("▶ 显示模式：{}", if full { "全屏" } else { "窗口" });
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
pub(crate) fn sync_settings_text(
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
