//! 万神黄昏 · Bevy 表现层入口。
//!
//! # 分层
//! ```text
//! crates/tog-core   规则真值（零依赖，可秒级单测）
//!       ↑ 单向依赖
//! crates/tog-game   ECS 表现层（棋盘、输入、视觉）
//! ```
//! 依赖方向只有一个方向。规则层不知道 Bevy 存在，因此它既能在游戏里跑，
//! 也能被 `tools/sim` 这类无界面模拟器复用——模拟与实机不会出现两套逻辑。
//!
//! # 模块
//! - [`board`]：九宫阵、神祇组装体、等级视觉、选择交互

mod board;

use bevy::camera::Hdr;
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use board::BoardPlugin;

fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "万神黄昏 · Twilight of Gods".to_string(),
                resolution: (1280, 720).into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(ClearColor(Color::srgb(0.04, 0.05, 0.08)))
        .add_plugins((BootstrapPlugin, BoardPlugin, DevCapturePlugin))
        .add_systems(Startup, setup_camera)
        .run();
}

/// 开发期截图插件：启动 2 秒后把画面存到 `screenshots/`。
///
/// 为什么需要它：这个环境里无法直接用眼睛看窗口，"能编译、能运行"
/// 并不等于"构图正确"。截图是唯一能证明画面对了的手段。
/// 后续接入美术资源与 Shader 时，这仍是每次改动的第一道回归检查。
struct DevCapturePlugin;

#[derive(Resource)]
struct CaptureTimer(Timer);

impl Plugin for DevCapturePlugin {
    fn build(&self, app: &mut App) {
        // 只有显式要求时才截图，避免正式运行时每局都写盘
        if std::env::var("TOG_CAPTURE").is_err() {
            return;
        }
        app.insert_resource(CaptureTimer(Timer::from_seconds(2.0, TimerMode::Once)))
            .add_systems(Update, capture_once);
    }
}

fn capture_once(time: Res<Time>, mut timer: ResMut<CaptureTimer>, mut commands: Commands) {
    if !timer.0.tick(time.delta()).just_finished() {
        return;
    }
    let path = std::env::var("TOG_CAPTURE").unwrap_or_else(|_| "screenshots/proto.png".to_string());
    println!("▶ 截图写入 {path}");
    commands
        .spawn(Screenshot::primary_window())
        .observe(save_to_disk(path));
}

/// 启动期自检。
///
/// 在玩家看到画面之前先把规则层跑一遍：如果 `tog-core` 与 `tog-game` 的
/// 契约被改坏，应该在这里就暴露，而不是等进战斗才发现。
struct BootstrapPlugin;

impl Plugin for BootstrapPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, smoke_check);
    }
}

fn smoke_check() {
    use tog_core::combat::{Battle, BoardPos, Side, Stats, Unit};

    println!("── 万神黄昏 · 规则层自检 ─────────────────────────");
    for level in [1u16, 100, 300, 500, 999] {
        println!(
            "  Lv {level:>3}  {:<6} 倍率 ×{:.2}  词条槽 {}",
            tog_core::level::Grade::of(level).name(),
            tog_core::level_mult(level),
            tog_core::level::Grade::of(level).tag_slots()
        );
    }

    let mut units = Vec::new();
    for i in 0..3u8 {
        let player = Stats {
            atk: 120.0 + f32::from(i) * 25.0,
            max_hp: 1_100.0,
            ..default()
        };
        units.push(Unit::new(
            u32::from(i) + 1,
            Side::Player,
            200,
            player,
            BoardPos::new(0, i),
        ));

        let enemy = Stats {
            atk: 95.0,
            max_hp: 900.0 + f32::from(i) * 120.0,
            ..default()
        };
        units.push(Unit::new(
            u32::from(i) + 11,
            Side::Enemy,
            180,
            enemy,
            BoardPos::new(0, i),
        ));
    }

    let mut battle = Battle::new(units);
    let result = battle.run_to_end();
    println!(
        "  确定性战斗: {:?}  用时 {:.1}s  战报 {} 条",
        result,
        battle.tick as f32 / 60.0,
        battle.log.len()
    );
    println!("──────────────────────────────────────────────────");
}

/// 相机与主光源。棋盘与神祇由 `BoardPlugin` 生成。
///
/// 视角取 45° 俯视：既要看清前后排差异（站位是核心决策），
/// 又要看到神像的高度变化（等级视觉）。
fn setup_camera(mut commands: Commands) {
    // HDR + Bloom 是自发光"可见"的前提。
    // 没有这两项，StandardMaterial::emissive 只表现为表面变白，
    // 过曝能量不会扩散成辉光——质变就只剩"变大"，失去"发光"这个信号。
    //
    // Bevy 0.20 的变更：Hdr 从 `Camera { hdr: true }` 字段改成了独立组件；
    // Bloom 移到了 bevy_post_process。
    commands.spawn((
        Camera3d::default(),
        Hdr,
        Bloom {
            intensity: 0.22,
            ..default()
        },
        Transform::from_xyz(0.0, 7.2, 8.6).looking_at(Vec3::new(0.0, 0.8, 0.0), Vec3::Y),
    ));

    commands.spawn((
        DirectionalLight {
            illuminance: 7_000.0,
            // Bevy 0.20 把 shadows_enabled 改名为 shadow_maps_enabled
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-0.8, -1.6, -0.9), Vec3::Y),
    ));

    // 补一盏冷色环境光，避免背光面全黑——低模没有法线贴图，光比要压平
    commands.spawn((
        DirectionalLight {
            illuminance: 1_800.0,
            color: Color::srgb(0.55, 0.70, 1.0),
            ..default()
        },
        Transform::default().looking_to(Vec3::new(0.9, -1.2, 1.0), Vec3::Y),
    ));
}
