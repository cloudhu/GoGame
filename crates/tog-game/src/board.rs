//! 棋盘插件：九宫阵、神祇组装体、等级视觉、选择交互。
//!
//! # 为什么规则状态不放在 ECS 组件里
//! 战斗是确定性的（`docs/02 §1`），而 Bevy 的系统调度是多线程并行的，
//! 顺序只靠显式约束保证。把 ATB 累加、触发链这类逻辑拆进多个系统，
//! 确定性就从"编译期可见"退化成"运行时靠约束维持"。
//!
//! 因此分工是：
//! - `tog-core` 持有规则真值（等级、血量、战报）
//! - 本模块持有**表现状态**（网格坐标、材质句柄、选中态）
//! - 两边用 `GodEntry::index` 对齐，ECS 实体只是规则实体的视图
//!
//! 这也是 Bevy 官方常见的 simulation/renderer 分层，不是妥协。

use bevy::prelude::*;
use std::collections::HashMap;
use tog_core::level::{Grade, MAX_LEVEL, level_mult};

/// 棋盘边长（格数）。
pub const BOARD_SIZE: u8 = 3;
/// 单格世界单位。与镜头距离配合，保证九宫占满视野但不溢出。
pub const CELL: f32 = 2.2;

/// 神系。配色用于区分阵营，后续接 `docs/10` 的 8 阵营。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pantheon {
    Confucian,
    Buddhist,
    Daoist,
}

impl Pantheon {
    /// 基础色（阵营主色，不做等级渐变）。
    pub const fn base_color(self) -> Color {
        match self {
            Pantheon::Confucian => Color::srgb(0.78, 0.26, 0.22),
            Pantheon::Buddhist => Color::srgb(0.24, 0.50, 0.72),
            Pantheon::Daoist => Color::srgb(0.82, 0.66, 0.26),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Pantheon::Confucian => "儒",
            Pantheon::Buddhist => "释",
            Pantheon::Daoist => "道",
        }
    }
}

/// 一名神祇的完整状态。规则层的镜像，不参与战斗结算。
#[derive(Debug, Clone)]
pub struct GodEntry {
    pub name: &'static str,
    pub pantheon: Pantheon,
    pub level: u16,
    pub row: u8,
    pub col: u8,
}

/// 队伍状态。选中索引也放这里——它是"整备阶段"的唯一可变输入。
#[derive(Resource)]
pub struct Roster {
    pub gods: Vec<GodEntry>,
    pub selected: usize,
}

impl Default for Roster {
    fn default() -> Self {
        // 3 阵营 × 2 尊，前排 3 / 后排 3。
        // 前排承伤权重是后排 6 倍（docs/02 §7.3），
        // 所以初始摆位特意把"将来要做主 C"的高等级单位放中排。
        Self {
            gods: vec![
                GodEntry {
                    name: "孔丘",
                    pantheon: Pantheon::Confucian,
                    level: 1,
                    row: 0,
                    col: 0,
                },
                GodEntry {
                    name: "释迦",
                    pantheon: Pantheon::Buddhist,
                    level: 1,
                    row: 0,
                    col: 1,
                },
                GodEntry {
                    name: "老子",
                    pantheon: Pantheon::Daoist,
                    level: 1,
                    row: 0,
                    col: 2,
                },
                GodEntry {
                    name: "孟子",
                    pantheon: Pantheon::Confucian,
                    level: 1,
                    row: 2,
                    col: 0,
                },
                GodEntry {
                    name: "观音",
                    pantheon: Pantheon::Buddhist,
                    level: 1,
                    row: 2,
                    col: 1,
                },
                GodEntry {
                    name: "庄子",
                    pantheon: Pantheon::Daoist,
                    level: 1,
                    row: 2,
                    col: 2,
                },
            ],
            selected: 0,
        }
    }
}

/// 神祇根实体。部件通过 `ChildOf` 挂在它下面。
#[derive(Component)]
pub struct GodRoot {
    pub index: usize,
}

/// 神祇部件。`rim` 类部件会随等级改变发光。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum GodPart {
    Body,
    Head,
    Crown,
}

/// 选中环。移动它表示当前选中的神祇。
#[derive(Component)]
pub struct SelectionRing;

/// 棋盘插件。
pub struct BoardPlugin;

impl Plugin for BoardPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Roster>()
            // demo 等级必须在生成实体前写入，否则首帧视觉是旧值
            .add_systems(Startup, (apply_demo_levels, setup_board).chain())
            .add_systems(
                Update,
                (handle_input, apply_level_visuals, update_selection_ring),
            );
    }
}

/// 视觉验证入口：设 `TOG_DEMO_LEVELS=1` 时把 6 尊神摆成
/// 1 / 100 / 200 / 300 / 500 / 999，一张截图即可对比五个质变节点。
///
/// 这不是调试残留——它是"质变是否可感知"这条验收标准的唯一可复现证据。
/// 等真机试玩数据回来后，可以用它做 A/B 对比（改发光强度、改缩放曲线）。
fn apply_demo_levels(mut roster: ResMut<Roster>) {
    if std::env::var("TOG_DEMO_LEVELS").is_err() {
        return;
    }
    const DEMO: [u16; 6] = [1, 100, 200, 300, 500, 999];
    for (i, god) in roster.gods.iter_mut().enumerate() {
        if let Some(level) = DEMO.get(i) {
            god.level = *level;
        }
    }
    println!("▶ 已应用 demo 等级：{DEMO:?}");
}

/// 格中心的世界坐标。
fn cell_center(row: u8, col: u8) -> Vec3 {
    let half = (BOARD_SIZE as f32 - 1.0) * 0.5;
    Vec3::new((col as f32 - half) * CELL, 0.0, (row as f32 - half) * CELL)
}

fn setup_board(
    mut commands: Commands,
    roster: Res<Roster>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // 棋盘底板
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(
            BOARD_SIZE as f32 * CELL + 1.0,
            BOARD_SIZE as f32 * CELL + 1.0,
        ))),
        MeshMaterial3d(materials.add(Color::srgb(0.10, 0.11, 0.15))),
    ));

    // 格线：用细长的扁平立方体拼，避免依赖 gizmo 的生命周期
    let line_mat = materials.add(Color::srgb(0.22, 0.24, 0.30));
    let span = BOARD_SIZE as f32 * CELL;
    for i in 0..=BOARD_SIZE {
        let offset = (i as f32 - BOARD_SIZE as f32 * 0.5) * CELL;
        // 横线（沿 X）
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(span, 0.02, 0.03))),
            MeshMaterial3d(line_mat.clone()),
            Transform::from_xyz(0.0, 0.01, offset),
        ));
        // 竖线（沿 Z）
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(0.03, 0.02, span))),
            MeshMaterial3d(line_mat.clone()),
            Transform::from_xyz(offset, 0.01, 0.0),
        ));
    }

    // 神祇
    let body_mesh = meshes.add(Cylinder::new(0.36, 1.3));
    let head_mesh = meshes.add(Sphere::new(0.28));
    let crown_mesh = meshes.add(Cone {
        radius: 0.24,
        height: 0.42,
    });

    for (index, god) in roster.gods.iter().enumerate() {
        let base = cell_center(god.row, god.col);
        let color = god.pantheon.base_color();

        let root = commands
            .spawn((
                GodRoot { index },
                Transform::from_translation(base),
                Visibility::default(),
            ))
            .id();

        // 躯干
        commands.spawn((
            Mesh3d(body_mesh.clone()),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                perceptual_roughness: 0.7,
                ..default()
            })),
            Transform::from_xyz(0.0, 0.65, 0.0),
            GodPart::Body,
            ChildOf(root),
        ));

        // 头
        commands.spawn((
            Mesh3d(head_mesh.clone()),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgb(0.90, 0.82, 0.68),
                perceptual_roughness: 0.8,
                ..default()
            })),
            Transform::from_xyz(0.0, 1.58, 0.0),
            GodPart::Head,
            ChildOf(root),
        ));

        // 冠：唯一随等级发光的部件，作为"变强"的视觉锚点
        commands.spawn((
            Mesh3d(crown_mesh.clone()),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgb(0.95, 0.84, 0.45),
                emissive: LinearRgba::rgb(0.0, 0.0, 0.0),
                perceptual_roughness: 0.3,
                ..default()
            })),
            Transform::from_xyz(0.0, 2.02, 0.0),
            GodPart::Crown,
            ChildOf(root),
        ));
    }

    // 选中环。Bevy 的 Torus 默认就平躺在 XZ 平面（轴沿 Y），
    // 不要再绕 X 轴转 90°——那样会把它立起来。
    commands.spawn((
        Mesh3d(meshes.add(Torus::new(0.46, 0.58))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.55, 0.85, 1.0),
            emissive: LinearRgba::rgb(0.35, 1.6, 2.6),
            ..default()
        })),
        Transform::from_translation(Vec3::new(0.0, 0.04, 0.0)),
        SelectionRing,
    ));

    println!("棋盘就绪：{} 尊神祇，3×3 阵位", roster.gods.len());
    println!("操作：数字 1-6 选择 / + - 调整等级 ±50 / 空格 跳到下一质变节点");
}

/// 输入处理。整备阶段唯一的可变入口。
fn handle_input(keys: Res<ButtonInput<KeyCode>>, mut roster: ResMut<Roster>) {
    // 选择
    let digit_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
    ];
    for (i, key) in digit_keys.iter().enumerate() {
        if keys.just_pressed(*key) && i < roster.gods.len() {
            roster.selected = i;
            let g = &roster.gods[i];
            println!(
                "选中 {}（{}系）Lv {} {} ×{:.2}",
                g.name,
                g.pantheon.name(),
                g.level,
                Grade::of(g.level).name(),
                level_mult(g.level)
            );
        }
    }

    let i = roster.selected;
    if i >= roster.gods.len() {
        return;
    }

    // 等级加减
    if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
        let g = &mut roster.gods[i];
        g.level = (g.level + 50).min(MAX_LEVEL);
        report(g);
    }
    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
        let g = &mut roster.gods[i];
        g.level = g.level.saturating_sub(50).max(1);
        report(g);
    }

    // 跳到下一个质变节点——用来快速验证 5 个质变的视觉差异
    if keys.just_pressed(KeyCode::Space) {
        let g = &mut roster.gods[i];
        let next = match Grade::of(g.level) {
            Grade::Mortal => 100,
            Grade::DivineSpark => 200,
            Grade::Authority => 300,
            Grade::Law => 500,
            Grade::Demigod => 999,
            Grade::Crushing => 1,
        };
        g.level = next;
        report(g);
    }
}

fn report(g: &GodEntry) {
    println!(
        "  → {} Lv {:<3} {:<5} 倍率 ×{:.2}  词条槽 {}",
        g.name,
        g.level,
        Grade::of(g.level).name(),
        level_mult(g.level),
        Grade::of(g.level).tag_slots()
    );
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
fn apply_level_visuals(
    roster: Res<Roster>,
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

    // ① 根实体缩放，同时建立 实体 → 神祇索引 的映射，供部件反查
    let mut index_by_entity: HashMap<Entity, usize> = HashMap::new();
    for (entity, root, mut transform) in roots.iter_mut() {
        let Some(god) = roster.gods.get(root.index) else {
            continue;
        };
        let t = f32::from(god.level) / f32::from(MAX_LEVEL);
        transform.scale = Vec3::splat(1.0 + t * 0.35);
        index_by_entity.insert(entity, root.index);
    }

    // ② 冠的发光：按质变节点阶跃
    for (part, child_of, material_handle) in parts.iter_mut() {
        if *part != GodPart::Crown {
            continue;
        }
        let Some(&index) = index_by_entity.get(&child_of.0) else {
            continue;
        };
        let Some(god) = roster.gods.get(index) else {
            continue;
        };
        let glow = match Grade::of(god.level) {
            Grade::Mortal => 0.0,
            Grade::DivineSpark => 0.8,
            Grade::Authority => 1.8,
            Grade::Law => 3.2,
            Grade::Demigod => 4.8,
            Grade::Crushing => 7.0,
        };
        if let Some(mut material) = materials.get_mut(&material_handle.0) {
            // 统一金色神光，不跟神系色走——"质变"要读成同一个信号
            material.emissive = LinearRgba::rgb(glow, glow * 0.82, glow * 0.40);
        }
    }
}

/// 选中环跟随。
fn update_selection_ring(
    roster: Res<Roster>,
    mut ring: Query<&mut Transform, With<SelectionRing>>,
) {
    if !roster.is_changed() {
        return;
    }
    let Some(god) = roster.gods.get(roster.selected) else {
        return;
    };
    let pos = cell_center(god.row, god.col);
    for mut t in ring.iter_mut() {
        t.translation = Vec3::new(pos.x, 0.03, pos.z);
    }
}
