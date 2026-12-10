//! roadmap —— 右下角那条路线图：走到第几站、下一站是什么。
//!
//! 它读 `Route` 与本局进度，只画圆点与标题，不参与选路（那是 `route.rs`）。

use super::*;
/// Roadmap 上的一个节点。坐标是 `(幕, 位次)`——不是数组下标：
/// 下标会在配置改了幕内位数之后集体错位，而 `(幕, 位次)` 不会。
#[derive(Component)]
pub(crate) struct RoadmapDot {
    pub(crate) act: u8,
    pub(crate) slot: u8,
}

/// Roadmap 上方那一句进度（`第 3/15 站 · 幕一`）。
#[derive(Component)]
pub(crate) struct RoadmapSummary;

/// 一个位次在 Roadmap 上的三种状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StopState {
    /// 已经走过，带着实际选的房型。
    Past(String),
    /// 现在要选。
    Current(Vec<String>),
    /// 还没到。固定位次知道房型，门位次不知道（要看玩家选哪条）。
    Future(Option<String>),
}

/// 算出某个位次的状态。
///
/// 纯函数、只读 `Route` 与配置：Roadmap 是**进度显示**，不能有任何写路径——
/// 一个会改 `Route` 的绘制函数，改错一处的症状是"看一眼地图就把路走了"。
pub(crate) fn stop_state(
    route: &crate::route::Route,
    config: &tog_config::Config,
    act: u8,
    slot: u8,
) -> StopState {
    if let Some(stop) = route
        .taken()
        .iter()
        .find(|s| s.act == act && s.slot == slot)
    {
        return StopState::Past(stop.kind.clone());
    }
    let candidates: Vec<String> = config
        .slot_candidates(act, slot)
        .into_iter()
        .map(str::to_string)
        .collect();
    if route.next() == Some((act, slot)) {
        return StopState::Current(candidates);
    }
    // 固定位次只有一条候选——那就等于"知道下一站是什么房"，
    // 这对规划有用（"第 5 站必是 BOSS"）。门位次给 `None`：它还取决于玩家。
    StopState::Future(if candidates.len() == 1 {
        candidates.first().cloned()
    } else {
        None
    })
}

/// 房型 → 颜色。
///
/// 战斗族用暖色（金/紫/赤），非战斗房用冷色（青/绿/品/蓝）：
/// **冷热比色相更容易在第一眼分清"这一站要不要打"**，而色相在 7px 的点上
/// 几乎读不出来。
pub(crate) fn room_color(kind: &str) -> Color {
    match kind {
        "battle" => Color::srgb(0.93, 0.76, 0.36),
        "elite" => Color::srgb(0.72, 0.52, 0.95),
        "boss" => Color::srgb(0.92, 0.36, 0.32),
        "event" => Color::srgb(0.40, 0.78, 0.82),
        "shop" => Color::srgb(0.48, 0.80, 0.50),
        "altar" => Color::srgb(0.85, 0.44, 0.78),
        "oracle" => Color::srgb(0.45, 0.62, 0.95),
        // 未知房型给中性灰而不是透明：透明会让"没画出来"和"没有配色"
        // 变成同一个画面。
        _ => Color::srgb(0.60, 0.62, 0.68),
    }
}

/// 画 Roadmap：颜色 + 一句进度。
///
/// 只改颜色与文本，不增删实体（理由见 `setup_hud` 里那段注释）。
pub(crate) fn refresh_roadmap(
    route: Res<crate::route::Route>,
    data: Res<crate::data::GameData>,
    mut dots: Query<(
        &RoadmapDot,
        &mut BackgroundColor,
        &mut BorderColor,
        &mut Node,
    )>,
    mut summary: Query<&mut Text, With<RoadmapSummary>>,
) {
    for (dot, mut fill, mut edge, mut node) in &mut dots {
        let state = stop_state(&route, &data.config, dot.act, dot.slot);
        let (color, filled, size) = match &state {
            StopState::Past(kind) => (room_color(kind), true, 7.0),
            StopState::Current(kinds) => {
                // 候选只有一个就用它的色；门位次用白色——"还没定"这件事
                // 本身就是要显示的信息。
                let c = if kinds.len() == 1 {
                    room_color(&kinds[0])
                } else {
                    Color::srgb(0.95, 0.94, 0.88)
                };
                (c, false, 9.0)
            }
            StopState::Future(Some(kind)) => (room_color(kind), false, 7.0),
            StopState::Future(None) => (Color::srgb(0.55, 0.58, 0.66), false, 7.0),
        };
        let want = if filled {
            color
        } else if matches!(state, StopState::Current(_)) {
            // 当前站：底色淡一点、描边亮，读起来像"这里在等一个选择"。
            Color::srgba(
                color.to_srgba().red,
                color.to_srgba().green,
                color.to_srgba().blue,
                0.18,
            )
        } else {
            Color::NONE
        };
        if fill.0 != want {
            fill.0 = want;
        }
        // 未来的节点描边压暗：否则十五个点一样亮，看不出"现在到哪了"。
        let edge_want = if matches!(state, StopState::Future(_)) {
            Color::srgba(
                color.to_srgba().red,
                color.to_srgba().green,
                color.to_srgba().blue,
                0.45,
            )
        } else {
            color
        };
        // `BorderColor` 是四个边各一个颜色（不是元组）——四边同色时
        // 判 `top` 就够，写的时候四边一起写。
        if edge.top != edge_want {
            *edge = BorderColor::all(edge_want);
        }
        if node.width != Val::Px(size) {
            node.width = Val::Px(size);
            node.height = Val::Px(size);
            node.border_radius = BorderRadius::all(Val::Px(size / 2.0));
        }
    }

    let total = route.station_count(&data.config);
    let done = route.taken().len();
    // 有下一步时写"第 N 站"，走完时写"已走完"——一个不存在的下一站
    // 写成 `N+1` 会让玩家以为还有一站没打。
    let head = match route.next() {
        Some(_) => format!("第 {}/{} 站 · {}", done + 1, total, route.label()),
        None => format!("{}/{} 站 · 三幕走完", done, total),
    };
    for mut t in &mut summary {
        if t.0 != head {
            t.0.clone_from(&head);
        }
    }
}
