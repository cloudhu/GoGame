//! 棋盘的表现层：格子、河界、神像模型、等级发光、选择环。
//!
//! 这里只读 `Roster` / `BoardShape`，不改规则。点击与选神在
//! `delegates::board_input`——那是“输入翻译成意图”，与“把意图画出来”分开。

use bevy::prelude::*;
use std::collections::HashMap;
use tog_core::combat::Side;
use tog_core::level::Grades;

use crate::components::god::{CellTile, GodPart, GodRoot, SelectionRing};
use crate::components::god::{GOD_BASE_SCALE, spawn_god};
use crate::data::GameData;
use crate::resources::board::{BoardShape, CELL, GodAssets, RIVER, Roster};

pub(crate) fn setup_board(
    mut commands: Commands,
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let width = shape.width();
    let depth = shape.depth();
    let per_side = shape.rows_per_side();

    // ① 底板：比棋盘大一圈，让"棋盘"有一块实体边界
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(width + 1.4, depth + 1.4))),
        MeshMaterial3d(materials.add(Color::srgb(0.045, 0.050, 0.070))),
        Transform::from_xyz(0.0, -0.03, 0.0),
    ));

    // ② 格子：一格一块薄板，板间留缝，缝隙本身就是格线。
    //
    // 为什么不用 gizmo / 细长立方体拼线：格子还要按阵营上色（红蓝双方），
    // 一块板同时解决"格线"和"阵营色"两件事，实体数还少一半。
    // 缝宽 8% 是下限：再窄，俯视 + 抗锯齿下格线会糊成一片，玩家数不清走了几格。
    let tile_mesh = meshes.add(Plane3d::default().mesh().size(CELL * 0.92, CELL * 0.92));
    let mut tile = |c: (f32, f32, f32)| {
        materials.add(StandardMaterial {
            base_color: Color::srgb(c.0, c.1, c.2),
            perceptual_roughness: 0.95,
            ..default()
        })
    };
    // 红 = 己方（近端），蓝 = 敌方（远端）。
    // 饱和度压得很低：棋盘是背景，抢了神像的颜色，玩家就更难靠颜色认阵营。
    let red_tile = tile((0.255, 0.115, 0.105));
    let blue_tile = tile((0.100, 0.135, 0.245));

    for row in 0..shape.rows {
        for col in 0..shape.cols {
            let pos = shape.cell_center(row, col);
            let mat = if row < per_side {
                blue_tile.clone()
            } else {
                red_tile.clone()
            };
            let tile = commands
                .spawn((
                    Mesh3d(tile_mesh.clone()),
                    MeshMaterial3d(mat),
                    Transform::from_xyz(pos.x, 0.0, pos.z),
                ))
                .id();
            // 只有己方格可拾取：敌方格能点但点了没语义，挂上去只会让
            // "为什么点敌人格子没反应"变成一个需要解释的问题。
            // 挂 `Pickable` 之后，UI 在上层会先吃掉点击，布阵不必自己判断"是不是点在面板上"。
            if row >= per_side {
                commands.entity(tile).insert((
                    CellTile {
                        row: row - per_side,
                        col,
                    },
                    Pickable::default(),
                ));
            }
        }
    }

    // ③ 河界：一条横贯棋盘的浅色带，两端各压一条岸线
    let river_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.26, 0.30),
        // 极轻的自发光：河面要比两侧的哑光格子"亮一档"，
        // 但别到 Bloom 的阈值——河发光会盖住站在河上的神像。
        emissive: LinearRgba::rgb(0.015, 0.035, 0.045),
        perceptual_roughness: 0.18,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(width + 1.4, RIVER))),
        MeshMaterial3d(river_mat),
        Transform::from_xyz(0.0, 0.002, 0.0),
    ));
    let bank_mat = materials.add(Color::srgb(0.58, 0.64, 0.70));
    for z in [-RIVER * 0.5, RIVER * 0.5] {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(width + 1.4, 0.02, 0.05))),
            MeshMaterial3d(bank_mat.clone()),
            Transform::from_xyz(0.0, 0.006, z),
        ));
    }

    // ④ 河心刻线：一排短横，等距横贯水面
    //
    // 为什么不写"楚河 / 汉界"四个字：`Text2d` 属于 sprite 的 2D 渲染路径，
    // 只由 Camera2d 的渲染图绘制，Camera3d 根本不画它（试过，画面上什么都不出现）。
    // 要在地面上写字得把字形烘成贴图做自定义材质，那是美术阶段的事。
    // 现在用一个等距刻线表达"这是一条界"，语义一样，成本差两个数量级。
    let dash_mesh = meshes.add(Cuboid::new(0.30, 0.01, 0.035));
    let dash_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.62, 0.72, 0.76),
        ..default()
    });
    let pitch = 0.52;
    let dashes = (width / pitch).floor() as i32;
    for i in 0..dashes {
        let x = (i as f32 - (dashes - 1) as f32 * 0.5) * pitch;
        commands.spawn((
            Mesh3d(dash_mesh.clone()),
            MeshMaterial3d(dash_mat.clone()),
            Transform::from_xyz(x, 0.010, 0.0),
        ));
    }

    // ⑤ 神祇。网格句柄缓存进资源：上阵时再用，不能每次都 `meshes.add`，
    //    否则买卖十几次之后 Assets 里堆着一串没人引用的网格。
    let assets = GodAssets {
        body: meshes.add(Cylinder::new(0.36, 1.3)),
        head: meshes.add(Sphere::new(0.28)),
        crown: meshes.add(Cone {
            radius: 0.24,
            height: 0.42,
        }),
    };
    for god in &roster.gods {
        spawn_god(&mut commands, &assets, &mut materials, &shape, god);
    }
    commands.insert_resource(assets);

    // ⑥ 选中环。Bevy 的 Torus 默认就平躺在 XZ 平面（轴沿 Y），
    // 不要再绕 X 轴转 90°——那样会把它立起来。
    commands.spawn((
        Mesh3d(meshes.add(Torus::new(0.32, 0.42))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.55, 0.85, 1.0),
            emissive: LinearRgba::rgb(0.35, 1.6, 2.6),
            ..default()
        })),
        Transform::from_translation(Vec3::new(0.0, 0.04, 0.0)),
        SelectionRing,
    ));

    println!(
        "棋盘就绪：{} 尊神祇，{}×{} = {} 格（每方 {}×{} = {} 格，中间一条河界）",
        roster.gods.len(),
        shape.rows,
        shape.cols,
        u16::from(shape.rows) * u16::from(shape.cols),
        per_side,
        shape.cols,
        u16::from(per_side) * u16::from(shape.cols)
    );
    println!(
        "操作：数字 1-{} 选择 / + - 调整等级 ±50 / Tab 跳到下一质变节点 / 空格 开战",
        roster.gods.len()
    );
}

/// 质变档位的视觉阶梯（**表现参数**，不是平衡数值）。
///
/// 早期版本只改亮度，100/200/300 在 Bloom 下饱和成一片，看不出阶跃（docs/13 P1）。
/// 现在同时改**色相**：暗金 → 金 → 亮金 → 白金 → 青白 → 炽白。
/// 亮度表达"量变"，色相表达"质变"——两条信号同时给，才不会读成渐变。
const GRADE_GLOW: [f32; 6] = [0.0, 0.8, 1.8, 3.2, 4.8, 7.0];
const GRADE_TINT: [(f32, f32, f32); 6] = [
    (0.55, 0.38, 0.12),
    (0.85, 0.60, 0.20),
    (1.00, 0.78, 0.30),
    (1.00, 0.90, 0.55),
    (0.85, 0.95, 1.00),
    (1.00, 1.00, 1.00),
];

fn grade_visual(grades: &Grades, level: u16) -> (f32, f32, f32, f32) {
    let tier = grades.tier_index(level).min(GRADE_GLOW.len() - 1);
    let glow = GRADE_GLOW[tier];
    let (r, g, b) = GRADE_TINT[tier];
    (glow, r, g, b)
}

/// 等级 → 视觉。只在 `Roster` 变化时重算，避免每帧遍历。
///
/// 视觉规则（`docs/07 §9`）：
/// - 整体缩放随等级线性增长 1.0 → 1.35（连续，表示"量变"）
/// - 冠的发光按质变节点**阶跃**（离散，表示"质变"）
///
/// 这两条必须分开：如果发光也线性增长，玩家就分辨不出 99 级和 100 级的区别，
/// 而"100 级神格初显"正是第一个爽点。
///
/// `Query` 类型复杂是 Bevy 的常态——用 `Without` 断开两个查询的组件重叠，
/// 让调度器能证明它们可以并行。抽成 type alias 反而会藏掉这个关键信息。
#[allow(clippy::type_complexity)]
pub(crate) fn apply_level_visuals(
    roster: Res<Roster>,
    data: Res<GameData>,
    mut roots: Query<(Entity, &GodRoot, &mut Transform), (With<GodRoot>, Without<GodPart>)>,
    mut parts: Query<
        (&GodPart, &ChildOf, &mut MeshMaterial3d<StandardMaterial>),
        (With<GodPart>, Without<GodRoot>),
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !roster.is_changed() {
        return;
    }
    let max_level = f32::from(data.rules.level.range().max).max(1.0);

    // ① 根实体缩放，同时建立 实体 → 神祇 id 的映射，供部件反查
    let mut id_by_entity: HashMap<Entity, u32> = HashMap::new();
    for (entity, root, mut transform) in roots.iter_mut() {
        let Some(god) = roster.find(root.id).and_then(|i| roster.gods.get(i)) else {
            continue;
        };
        let t = f32::from(god.level) / max_level;
        transform.scale = Vec3::splat(GOD_BASE_SCALE * (1.0 + t * 0.35));
        id_by_entity.insert(entity, root.id);
    }

    // ② 冠的发光：按质变档位阶跃
    for (part, child_of, material_handle) in parts.iter_mut() {
        if *part != GodPart::Crown {
            continue;
        }
        let Some(&id) = id_by_entity.get(&child_of.0) else {
            continue;
        };
        let Some(god) = roster.find(id).and_then(|i| roster.gods.get(i)) else {
            continue;
        };
        let (glow, r, g, b) = grade_visual(&data.rules.grades, god.level);
        if let Some(mut material) = materials.get_mut(&material_handle.0) {
            if god.awake {
                // 金身：冠一律点亮成金色，压过等级档位的配色。
                //
                // 为什么不叠加到 `grade_visual` 上：觉醒是**另一条成长线**，
                // 不该被等级的颜色吃掉。两套信号抢同一块像素时，
                // 玩家只会看到"这个金冠好像比刚才亮了一点"，而不是"它觉醒了"。
                material.base_color = Color::srgb(1.00, 0.88, 0.52);
                material.emissive = LinearRgba::rgb(1.00, 0.76, 0.26);
            } else {
                material.base_color = Color::srgb(0.95, 0.84, 0.45);
                material.emissive = LinearRgba::rgb(r * glow, g * glow, b * glow);
            }
        }
    }
}

/// 选中环跟随。
pub(crate) fn update_selection_ring(
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    mut ring: Query<&mut Transform, With<SelectionRing>>,
) {
    if !roster.is_changed() {
        return;
    }
    let Some(god) = roster.gods.get(roster.selected) else {
        return;
    };
    let pos = shape.seat(Side::Player, god.row, god.col);
    for mut t in ring.iter_mut() {
        t.translation = Vec3::new(pos.x, 0.03, pos.z);
    }
}
