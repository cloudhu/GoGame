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
//! # 数值从哪来
//! 棋盘尺寸、等级上限、质变档位名、上阵名单全部来自 [`GameData`]（`config/*.ron`）。
//! 本文件只剩**视觉常数**（世界单位、配色、发光强度），它们是表现参数，不是平衡数值。

use bevy::prelude::*;
use std::collections::HashMap;
use tog_config::Config;
use tog_config::factions::PantheonCfg;
use tog_core::Rules;
use tog_core::level::Grades;

use crate::data::GameData;

/// 单格世界单位。与镜头距离配合，保证九宫占满视野但不溢出。
pub const CELL: f32 = 2.2;

/// 神像的基准缩放（**表现参数**）。
///
/// 由参考图的"角色高 / 格宽 ≈ 0.5"反推：原尺寸是 1.0，等于人跟格子一样高，
/// 俯视时前后排会互相遮挡，站位就看不出来了。0.45 是叠了相机距离（11.4）之后的结果——
/// 距离变远本身已经缩小了一次，这里再压一档让九格空地在俯视下同时可见，
/// 同时保留等级带来的整体放大（×1.0 → ×1.35）的余地。
pub const GOD_BASE_SCALE: f32 = 0.45;

/// 上阵名单的三系（其余 5 个阵营待阵营选择系统落地后开放）。
const ROSTER_PANTHEONS: [&str; 3] = ["Confucian", "Buddhist", "Daoist"];

/// 神系（阵营）的表现信息。
///
/// 名字来自配置，颜色来自本文件的调色表——颜色是表现参数，
/// 让策划在 RON 里调十六进制色值只会增加沟通成本。
#[derive(Debug, Clone)]
pub struct PantheonView {
    /// 阵营 id（与配置一致）。
    pub id: String,
    /// 单字名（儒 / 释 / 道 …）。
    pub name: String,
    /// 主色。
    pub color: Color,
}

impl PantheonView {
    /// 从配置构造。
    #[must_use]
    pub fn new(cfg: &PantheonCfg) -> Self {
        Self {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            color: pantheon_color(&cfg.id),
        }
    }
}

/// 8 阵营配色。未知 id 回落为中性灰——宁可难看，也不要 panic。
fn pantheon_color(id: &str) -> Color {
    match id {
        "Confucian" => Color::srgb(0.78, 0.26, 0.22),
        "Buddhist" => Color::srgb(0.24, 0.50, 0.72),
        "Daoist" => Color::srgb(0.82, 0.66, 0.26),
        "Aesir" => Color::srgb(0.35, 0.62, 0.88),
        "Vanir" => Color::srgb(0.32, 0.72, 0.46),
        "Jotunn" => Color::srgb(0.62, 0.78, 0.92),
        "Vedic" => Color::srgb(0.86, 0.55, 0.20),
        "NewWorld" => Color::srgb(0.52, 0.56, 0.62),
        _ => Color::srgb(0.55, 0.55, 0.58),
    }
}

/// 一名神祇的完整状态。规则层的镜像，不参与战斗结算。
#[derive(Debug, Clone)]
pub struct GodEntry {
    /// 中文名（来自配置）。
    pub name: String,
    /// 所属阵营。
    pub pantheon: PantheonView,
    /// 等级。
    pub level: u16,
    /// 阵位行。
    pub row: u8,
    /// 阵位列。
    pub col: u8,
}

/// 队伍状态。选中索引也放这里——它是"整备阶段"的唯一可变输入。
#[derive(Resource)]
pub struct Roster {
    /// 上阵神祇。
    pub gods: Vec<GodEntry>,
    /// 当前选中下标。
    pub selected: usize,
}

impl Roster {
    /// 按配置生成初始阵容：儒 / 释 / 道 各取 1 尊核心（前排）与 1 尊辅助（后排）。
    ///
    /// # Panics
    /// 配置缺少这三个阵营之一时 panic。这是启动期不变量：
    /// `Config::validate` 已保证 8 个阵营且各有 Core，走到这里缺失只可能是有人改了
    /// `ROSTER_PANTHEONS` 而没改配置。
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        let find = |id: &str| {
            config
                .factions
                .pantheons
                .iter()
                .find(|p| p.id == id)
                .unwrap_or_else(|| {
                    panic!("配置缺少阵营 {id}（检查 ROSTER_PANTHEONS 与 factions.ron）")
                })
        };

        let mut gods = Vec::new();
        // 前排：各系核心
        for (col, id) in ROSTER_PANTHEONS.iter().enumerate() {
            let pantheon = find(id);
            let core = pantheon
                .god_by_role("Core")
                .unwrap_or_else(|| panic!("阵营 {id} 缺少 Core 神祇（Config::validate 本应拦住）"));
            gods.push(GodEntry {
                name: core.name.clone(),
                pantheon: PantheonView::new(pantheon),
                level: 1,
                // 前排落在 row 1：row 0 是敌方阵列，row 2 是我方后排。
                // 自走棋的惯例是"己方在近端、敌方在远端"，俯视时玩家的视线
                // 从下往上推进，前排贴着敌人那一侧才符合直觉。
                row: 1,
                col: u8::try_from(col).expect("上阵名单不超过 3 列"),
            });
        }
        // 后排：各系首个辅助
        for (col, id) in ROSTER_PANTHEONS.iter().enumerate() {
            let pantheon = find(id);
            let Some(support) = pantheon.god_by_role("Support") else {
                continue;
            };
            gods.push(GodEntry {
                name: support.name.clone(),
                pantheon: PantheonView::new(pantheon),
                level: 1,
                row: 2,
                col: u8::try_from(col).expect("上阵名单不超过 3 列"),
            });
        }

        Self { gods, selected: 0 }
    }
}

/// 棋盘形状（来自 `rooms.ron` 的 `board` 段）。
#[derive(Resource, Clone, Copy)]
pub struct BoardShape {
    /// 行数。
    pub rows: u8,
    /// 列数。
    pub cols: u8,
}

impl BoardShape {
    fn from_config(config: &Config) -> Self {
        Self {
            rows: config.rooms.board.rows,
            cols: config.rooms.board.cols,
        }
    }

    /// 格心世界坐标。
    ///
    /// `pub`：战斗层要按 `BoardPos` 把敌方摆到同一套格心上，
    /// 两套坐标系各算一次是"敌人偏移半格"这类 bug 的温床。
    pub fn cell_center(&self, row: u8, col: u8) -> Vec3 {
        let half_col = (f32::from(self.cols) - 1.0) * 0.5;
        let half_row = (f32::from(self.rows) - 1.0) * 0.5;
        Vec3::new(
            (f32::from(col) - half_col) * CELL,
            0.0,
            (f32::from(row) - half_row) * CELL,
        )
    }
}

/// 神祇根实体。部件通过 `ChildOf` 挂在它下面。
#[derive(Component)]
pub struct GodRoot {
    /// 对应 `Roster::gods` 的下标。
    pub index: usize,
}

/// 神祇部件。`Crown` 会随等级改变发光。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum GodPart {
    /// 躯干。
    Body,
    /// 头。
    Head,
    /// 冠：质变的视觉锚点。
    Crown,
}

/// 选中环。移动它表示当前选中的神祇。
#[derive(Component)]
pub struct SelectionRing;

/// 棋盘插件。
pub struct BoardPlugin;

impl Plugin for BoardPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreStartup, (build_roster, build_shape))
            .add_systems(Startup, (apply_demo_levels, setup_board).chain())
            .add_systems(
                Update,
                (handle_input, apply_level_visuals, update_selection_ring),
            );
    }
}

fn build_roster(mut commands: Commands, data: Res<GameData>) {
    let roster = Roster::from_config(&data.config);
    println!(
        "上阵 {} 尊：{}",
        roster.gods.len(),
        roster
            .gods
            .iter()
            .map(|g| format!("{}({})", g.name, g.pantheon.id))
            .collect::<Vec<_>>()
            .join(" / ")
    );
    commands.insert_resource(roster);
}

fn build_shape(mut commands: Commands, data: Res<GameData>) {
    commands.insert_resource(BoardShape::from_config(&data.config));
}

/// 视觉验证入口：设 `TOG_DEMO_LEVELS=1` 时把每尊神依次摆到各质变节点
/// （1 / 100 / 200 / 300 / 500 / 999），一张截图即可对比全部档位。
///
/// 这不是调试残留——它是"质变是否可感知"这条验收标准的唯一可复现证据。
fn apply_demo_levels(mut roster: ResMut<Roster>, data: Res<GameData>) {
    if std::env::var("TOG_DEMO_LEVELS").is_err() {
        return;
    }
    let levels = demo_levels(&data.rules);
    for (i, god) in roster.gods.iter_mut().enumerate() {
        if let Some(level) = levels.get(i) {
            god.level = *level;
        }
    }
    println!("▶ 已应用 demo 等级：{levels:?}");
}

/// 依次取「基础档 + 每个质变节点的等级」，够摆满棋盘时截断。
fn demo_levels(rules: &Rules) -> Vec<u16> {
    let mut levels = vec![rules.level.range().min];
    levels.extend(rules.grades.tiers().iter().map(|t| t.level));
    levels
}

fn setup_board(
    mut commands: Commands,
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let span_x = f32::from(shape.cols) * CELL;
    let span_z = f32::from(shape.rows) * CELL;

    // 棋盘底板
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(span_x + 1.0, span_z + 1.0))),
        MeshMaterial3d(materials.add(Color::srgb(0.10, 0.11, 0.15))),
    ));

    // 格线：用细长的扁平立方体拼，避免依赖 gizmo 的生命周期
    let line_mat = materials.add(Color::srgb(0.22, 0.24, 0.30));
    for row in 0..=shape.rows {
        let offset = (f32::from(row) - f32::from(shape.rows) * 0.5) * CELL;
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(span_x, 0.02, 0.03))),
            MeshMaterial3d(line_mat.clone()),
            Transform::from_xyz(0.0, 0.01, offset),
        ));
    }
    for col in 0..=shape.cols {
        let offset = (f32::from(col) - f32::from(shape.cols) * 0.5) * CELL;
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(0.03, 0.02, span_z))),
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
        let base = shape.cell_center(god.row, god.col);
        let color = god.pantheon.color;

        let root = commands
            .spawn((
                GodRoot { index },
                // 初始就按基准缩放：`apply_level_visuals` 只在 `Roster` 变化时跑，
                // 第一帧之前若不设，会闪一下"人跟格子一样高"的原尺寸。
                Transform::from_translation(base).with_scale(Vec3::splat(GOD_BASE_SCALE)),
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
        "棋盘就绪：{} 尊神祇，{}×{} 阵位（配置驱动）",
        roster.gods.len(),
        shape.rows,
        shape.cols
    );
    println!(
        "操作：数字 1-{} 选择 / + - 调整等级 ±50 / Tab 跳到下一质变节点 / 空格 开战",
        roster.gods.len()
    );
}

/// 输入处理。整备阶段唯一的可变入口。
fn handle_input(keys: Res<ButtonInput<KeyCode>>, mut roster: ResMut<Roster>, data: Res<GameData>) {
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
            if let Some(g) = roster.gods.get(i) {
                println!(
                    "选中 {}（{}系）Lv {} {} ×{:.2}",
                    g.name,
                    g.pantheon.name,
                    g.level,
                    data.rules.grades.name(g.level),
                    data.rules.level.mult(g.level)
                );
            }
        }
    }

    let i = roster.selected;
    if i >= roster.gods.len() {
        return;
    }

    let max_level = data.rules.level.range().max;
    if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
        let g = &mut roster.gods[i];
        g.level = g.level.saturating_add(50).min(max_level);
        report(g, &data.rules);
    }
    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
        let g = &mut roster.gods[i];
        g.level = g.level.saturating_sub(50).max(data.rules.level.range().min);
        report(g, &data.rules);
    }

    // 跳到下一个质变节点——用来快速验证各档视觉差异。
    // 用 Tab 而不是空格：空格是"推进阶段"（开战/继续），归状态机管。
    if keys.just_pressed(KeyCode::Tab) {
        let next = data
            .rules
            .grades
            .tiers()
            .iter()
            .map(|t| t.level)
            .find(|&lv| lv > roster.gods[i].level)
            .unwrap_or(data.rules.level.range().min);
        roster.gods[i].level = next;
        report(&roster.gods[i], &data.rules);
    }
}

fn report(g: &GodEntry, rules: &Rules) {
    println!(
        "  → {} Lv {:<3} {:<5} 倍率 ×{:.2}  词条槽 {}",
        g.name,
        g.level,
        rules.grades.name(g.level),
        rules.level.mult(g.level),
        rules.grades.tag_slots(g.level)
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
fn apply_level_visuals(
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

    // ① 根实体缩放，同时建立 实体 → 神祇索引 的映射，供部件反查
    let mut index_by_entity: HashMap<Entity, usize> = HashMap::new();
    for (entity, root, mut transform) in roots.iter_mut() {
        let Some(god) = roster.gods.get(root.index) else {
            continue;
        };
        let t = f32::from(god.level) / max_level;
        transform.scale = Vec3::splat(GOD_BASE_SCALE * (1.0 + t * 0.35));
        index_by_entity.insert(entity, root.index);
    }

    // ② 冠的发光：按质变档位阶跃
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
        let (glow, r, g, b) = grade_visual(&data.rules.grades, god.level);
        if let Some(mut material) = materials.get_mut(&material_handle.0) {
            material.emissive = LinearRgba::rgb(r * glow, g * glow, b * glow);
        }
    }
}

/// 选中环跟随。
fn update_selection_ring(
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
    let pos = shape.cell_center(god.row, god.col);
    for mut t in ring.iter_mut() {
        t.translation = Vec3::new(pos.x, 0.03, pos.z);
    }
}
