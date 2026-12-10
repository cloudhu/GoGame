//! panel —— 地图面板：标题、三张路线卡、按键与点击。
//!
//! 它只读 [`super::model`]，把"现在有哪三个选择"画成实体；
//! 玩家选完写回 `Route`，下一帧面板跟着刷新。

use super::*;
// ── 地图面板 ────────────────────────────────────────────────

/// 地图面板根节点。
#[derive(Component)]
pub(crate) struct MapRoot;

/// 地图面板里的一块文本。
///
/// 用一个枚举而不是四个标记组件：同一个系统要写四块 `Text`，而 Bevy 要求
/// 多条 `&mut Text` 查询**两两**可证不相交——四个标记就得写三条 `Without`
/// 链，少写一条是运行时 `B0001`（编译期一个字都不说）。枚举 + 单查询
/// 把互斥关系变成"一个组件只能有一个值"，不需要证明。
///
/// 这条判据先在 `hud.rs` 的 `HudSlot` 上确立（见那里的注释），这里与它对齐；
/// 十轮官方案例与源码精读都没推翻它。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MapText {
    /// 标题行（第几站 + 还剩几血几点火）。
    Title,
    /// 路线概览那一行。
    Overview,
    /// 底部提示。
    Hint,
    /// 一个可选去向的行。
    Offer(usize),
}

/// 一个可选去向的行。
#[derive(Component)]
pub(crate) struct OfferRow(usize);

/// 搭一屏地图。常驻 + 切 `Display`，与天赋面板同一条路子。
pub(crate) fn setup_map_panel(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            },
            // 根节点不挡点击：挡的是中间那块面板。铺满全屏的根若可拾取，
            // 玩家点画面边缘都会被它吃掉——症状是"某些格子点不动"。
            Pickable::IGNORE,
            GlobalZIndex(40),
            MapRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(660.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(INK_HOT),
            ))
            .with_children(|panel| {
                panel.spawn((Text::new(""), text_style(15.0, INK_HOT), MapText::Title));
                panel.spawn((Text::new(""), text_style(13.0, INK), MapText::Overview));
                panel.spawn((Text::new(""), text_style(11.0, INK_DIM), MapText::Hint));
                for i in 0..3 {
                    panel
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::all(Val::Px(6.0)),
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.10, 0.12, 0.18, 0.85)),
                            BorderColor::all(Color::srgba(0.55, 0.60, 0.78, 0.22)),
                            // 这里不挂 `Pickable`：`bevy_ui` 的 picking backend
                            // 对没有该组件的节点按"接收事件 + 阻挡下层"处理，
                            // 正是这一行要的。**别照着旧注释补回去**——
                            // 那条注释说"不挂就收不到点击"，是 0.14 的语义。
                            OfferRow(i),
                        ))
                        .observe(click_offer)
                        .with_children(|row| {
                            row.spawn((
                                Text::new(""),
                                text_style(12.5, INK),
                                Pickable::IGNORE,
                                MapText::Offer(i),
                            ));
                        });
                }
            });
        });
}

/// 地图面板的重画条件。
///
/// 三个输入任一变化才需要重画：进出 `Map`（`state`）、走了一站（`route`）、
/// 血量 / 神火变了（`session`）。
///
/// # 为什么不直接 `run_if(in_state(AppState::Map))`
///
/// 那样"离开地图"那一刻系统就被挡住了，而**收起面板也是它的职责**——
/// 于是整备页上会一直压着上一次的选路面板。把 `state.is_changed()` 也算进来，
/// 进出两个方向都能跑到。
///
/// # 为什么 `session` 不会每帧为真
///
/// 变更检测只在 `ResMut` 的 `DerefMut` 上置脏（`change_detection/traits.rs`
/// 的 `change_detection_mut_impl!`），只读访问一个字节都不写；而地图界面不写
/// `Session`。这条判据 2026-12-10 用源码核实过，别按"借过就算变"的旧印象改。
pub(crate) fn map_dirty(
    state: Res<State<AppState>>,
    route: Res<Route>,
    session: Option<Res<Session>>,
) -> bool {
    state.is_changed() || route.is_changed() || session.as_ref().is_some_and(|s| s.is_changed())
}

/// 显隐 + 内容。
///
/// # 一条 `&mut Text` 查询，而不是四条
///
/// 先前这里是四条互斥查询（标题 / 概览 / 提示 / 选项正文），靠三条 `Without`
/// 链让 Bevy 静态证明它们不冲突——少写一条就是运行时 `B0001`。
/// 现在文本槽位是一个枚举（[`MapText`]），单查询天然不冲突，
/// 也不需要 `#[allow(clippy::type_complexity)]`。
///
/// 与 `hud.rs` 的 `HudSlot` 同一条判据：**同一系统写多块同类组件时，
/// 用"值互斥"替代"类型互斥"**。类型互斥要求每新增一块就补一条 `Without`，
/// 而那正是最容易漏、也最难在编译期发现的地方。
pub(crate) fn refresh_map(
    state: Res<State<AppState>>,
    session: Option<Res<Session>>,
    route: Res<Route>,
    data: Res<crate::data::GameData>,
    mut root: Query<&mut Node, With<MapRoot>>,
    mut rows: Query<(&OfferRow, &mut Node), Without<MapRoot>>,
    mut texts: Query<(&MapText, &mut Text)>,
) {
    let show = *state.get() == AppState::Map;
    for mut node in &mut root {
        let want = if show { Display::Flex } else { Display::None };
        if node.display != want {
            node.display = want;
        }
    }
    if !show {
        return;
    }

    let offers = route.offers(&data.config);

    let life = session.as_ref().map_or_else(
        || "血 —".to_string(),
        |s| format!("血 {}/{}", s.run.life(), s.run.life_max()),
    );
    let flame = session.as_ref().map_or_else(String::new, |s| {
        let left = s.run.flame();
        let max = s.run.flame_max();
        if max == 0 {
            String::new()
        } else {
            let marks: String = (0..max).map(|i| if i < left { '●' } else { '○' }).collect();
            format!(" · 神火 {marks}")
        }
    });
    let head = format!(
        "【选路】{} · 第 {} 站　{life}{flame}",
        route.label(),
        route.taken().len() + 1
    );
    let overview = route.overview(&data.config);
    let tip = if offers.len() > 1 {
        format!("按 1/{} 或点击选一条路", offers.len())
    } else {
        "按 1 或点击前进".to_string()
    };

    // 三行：谁 · 打不打 · 为什么。
    // 收益与代价都写，是因为这条选择的价值恰恰在于"你放弃了什么"——
    // 只写收益，玩家会把它当成免费加菜。
    //
    // 先把行文本一次算完再进循环：`MapText::Offer(i)` 最多三格，
    // 但"哪种槽位"和"怎么拼"是两件事，混在循环里会让 match 长出副作用。
    let lines: Vec<String> = offers
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let mut line = format!("{} ▸ {}　{}", i + 1, o.name, o.summary());
            if !o.gains.is_empty() && o.is_fight() {
                line.push_str(&format!("　{}", o.gains.join(" ")));
            }
            line.push_str(&format!("\n     {}　（错过：{}）", o.why, o.miss));
            line
        })
        .collect();

    for (slot, mut t) in &mut texts {
        let want = match *slot {
            MapText::Title => head.as_str(),
            MapText::Overview => overview.as_str(),
            MapText::Hint => tip.as_str(),
            // 多出来的行由下面的 `rows` 负责藏起来，文本留空即可。
            MapText::Offer(i) => lines.get(i).map_or("", String::as_str),
        };
        if t.0 != want {
            // `clear + push_str` 而不是 `clone_from(&want.to_string())`：
            // 复用已有容量，不为换一次字再分配一块。
            t.0.clear();
            t.0.push_str(want);
        }
    }

    for (row, mut node) in &mut rows {
        let want = if row.0 < offers.len() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != want {
            node.display = want;
        }
    }
}

/// `1/2/3` 选路。
///
/// # 为什么路线从 `table.route` 读，而不另写一个 `Res<Route>`
///
/// [`Table`] 里已经有一个 `ResMut<Route>`。再挂一个 `Res<Route>` 就是
/// **同一个资源在同一个系统里被借两次**——Bevy 在系统初始化时直接 panic
/// （`B0002`），而这条 panic 只在运行时露头，编译期一个字都不说。
pub(crate) fn map_keys(
    keys: Res<ButtonInput<KeyCode>>,
    data: Res<crate::data::GameData>,
    mut table: Table,
    mut next: ResMut<NextState<AppState>>,
) {
    let Some(idx) = keys.get_just_pressed().find_map(|k| match k {
        KeyCode::Digit1 | KeyCode::Numpad1 => Some(0),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some(1),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some(2),
        _ => None,
    }) else {
        return;
    };
    let Some(offer) = table.route.offers(&data.config).into_iter().nth(idx) else {
        return;
    };
    walk(&offer, &data, &mut table, &mut next);
}

/// 点一行选路。
///
/// `PointerClick` 是实体事件，`event.entity` 就是被点中的行；
/// 行号只能靠 `OfferRow` 反查——引擎类型里塞不进我们的下标。
pub(crate) fn click_offer(
    event: On<PointerClick>,
    rows: Query<&OfferRow>,
    data: Res<crate::data::GameData>,
    mut table: Table,
    mut next: ResMut<NextState<AppState>>,
) {
    let Ok(row) = rows.get(event.entity) else {
        return;
    };
    let Some(offer) = table.route.offers(&data.config).into_iter().nth(row.0) else {
        return;
    };
    walk(&offer, &data, &mut table, &mut next);
}
