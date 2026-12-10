//! hover —— 鼠标指向哪一格的高亮。
//!
//! 纯表现：不参与任何判定。用射线与地面求交，**不依赖 mesh picking**
//! ——高亮要比点击"宽一点"，鼠标停在 UI 面板上时格子照样亮。

use super::*;
/// 鼠标当前指向的格子。用射线与地面求交，**不依赖 mesh picking**。
///
/// 高亮只是提示，允许它比点击"宽一点"：即使鼠标停在 UI 面板上，
/// 只要射线穿过的是己方格，格子照样亮。这比"鼠标一进面板高亮就消失"更稳定，
/// 也不会因为 UI 层级调整而出现闪烁。
pub(crate) fn track_hover(
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    shape: Res<BoardShape>,
    state: Res<State<AppState>>,
    mut deploy: ResMut<Deploy>,
) {
    let next = if *state.get() == AppState::Ready {
        cursor_cell(&windows, &cameras, &shape)
    } else {
        None
    };
    // 只在变化时写：每帧无条件赋值会把 `Deploy` 标记成 changed，
    // 下游所有 `is_changed()` 判断都会退化成"每帧都跑"。
    if deploy.hover != next {
        deploy.hover = next;
    }
}

pub(crate) fn cursor_cell(
    windows: &Query<&Window, With<PrimaryWindow>>,
    cameras: &Query<(&Camera, &GlobalTransform)>,
    shape: &BoardShape,
) -> Option<(u8, u8)> {
    let window = windows.iter().next()?;
    let cursor = window.cursor_position()?;
    let (camera, cam_transform) = cameras.iter().next()?;
    cell_at_screen(cursor, camera, cam_transform, shape)
}

/// 屏幕坐标 → 己方格。屏幕外或落在对方半场时返回 `None`。
///
/// 拖拽松手点也用这一份：手牌拖动的事件里带的是**屏幕坐标**，
/// 而落点是格子。如果拖拽另写一套换算，"松手点"和"高亮的那一格"
/// 会有一个像素级的偏差——玩家看到的是绿格，落下去却是相邻格。
pub(crate) fn cell_at_screen(
    cursor: Vec2,
    camera: &Camera,
    cam_transform: &GlobalTransform,
    shape: &BoardShape,
) -> Option<(u8, u8)> {
    let ray = camera.viewport_to_world(cam_transform, cursor).ok()?;

    let dir = ray.direction.as_vec3();
    if dir.y.abs() < 1e-5 {
        return None;
    }
    let distance = -ray.origin.y / dir.y;
    if distance <= 0.0 {
        return None;
    }
    let hit = ray.origin + dir * distance;
    shape.player_cell_at(hit.x, hit.z)
}

/// 高亮方块。比格子略小，压在上面一点点——与格子同尺寸会在边缘产生 z-fighting。
#[derive(Component)]
pub(crate) struct HoverTile;

pub(crate) fn setup_hover_tile(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        HoverTile,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(CELL * 0.9, CELL * 0.9))),
        // 高亮块要**完全不参与拾取**。
        //
        // 它是压在格子上方 0.015 的一片平面，而网格拾取默认"所有网格都可拾取且遮挡"：
        // 一旦它可见（鼠标移上去它就可见），射线打中的就是它，脚下的格子再也收不到点击。
        // 症状极其难受——鼠标停在某格上时那一格点不动，移到没高亮的格上又能点。
        // 这是那种"偶发、换个位置就好"的 bug，靠手感几乎查不出来。
        Pickable::IGNORE,
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(1.0, 1.0, 1.0, 0.2),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.015, 0.0),
        Visibility::Hidden,
    ));
}

pub(crate) fn update_hover_tile(
    deploy: Res<Deploy>,
    roster: Res<Roster>,
    hand: Res<Hand>,
    shape: Res<BoardShape>,
    mut tiles: Query<
        (
            &mut Transform,
            &mut Visibility,
            &MeshMaterial3d<StandardMaterial>,
        ),
        With<HoverTile>,
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !deploy.is_changed() {
        return;
    }
    for (mut transform, mut visibility, material) in &mut tiles {
        let Some((row, col)) = deploy.hover else {
            *visibility = Visibility::Hidden;
            continue;
        };
        *visibility = Visibility::Visible;
        let pos = shape.seat(tog_core::combat::Side::Player, row, col);
        transform.translation = Vec3::new(pos.x, 0.015, pos.z);

        // 三种颜色，回答三个不同的问题：
        // - 金色：手上这张是场上已有的同名英雄 → 任何格子都是**升级**，位置无关
        // - 绿色：空格 → 会放上去
        // - 红色：放了没用（没选牌、格子已占、或上阵已满）
        //
        // 金色这一档是必需的：同名卡拖到已站人的格子上，红色会告诉玩家
        // "这里不能放"，而实际上这一下会升级那个英雄。**用错颜色比不显示更糟**，
        // 因为它是明确的否定信号。
        let slot = deploy.dragging().or(deploy.selected);
        let merging = slot
            .and_then(|s| hand.slots.get(s).and_then(Option::as_ref))
            .and_then(HandCard::as_hero)
            .is_some_and(|c| roster.gods().iter().any(|g| g.name == c.name));
        let color = if merging {
            Color::srgba(1.00, 0.82, 0.42, 0.34)
        } else if deploy.pending() && roster.occupant(row, col).is_none() {
            Color::srgba(0.30, 1.0, 0.60, 0.32)
        } else {
            Color::srgba(1.0, 0.35, 0.28, 0.22)
        };
        if let Some(mut m) = materials.get_mut(&material.0) {
            m.base_color = color;
        }
    }
}
