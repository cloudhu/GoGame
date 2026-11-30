//! 万神黄昏 · Bevy 表现层入口。
//!
//! # 分层
//! ```text
//! config/*.ron          数据（唯一真理源）
//!       ↓ tog-config    解析 + 跨文件校验
//! crates/tog-core       规则真值（零依赖，可秒级单测）
//!       ↑ 单向依赖
//! crates/tog-game       ECS 表现层（棋盘、输入、视觉）
//! ```
//! 依赖方向只有一个方向。规则层不知道 Bevy 存在，因此它既能在游戏里跑，
//! 也能被 `tools/sim` 这类无界面模拟器复用——模拟与实机不会出现两套逻辑。
//!
//! # 启动顺序
//! 1. `main` 先加载配置（失败即非零码退出，错误链指到具体文件与行）
//! 2. `PreStartup` 由配置生成阵容与棋盘形状
//! 3. `Startup` 跑规则层自检、建 3D 场景
//!
//! # 模块
//! - [`board`]：九宫阵、神祇组装体、等级视觉、选择交互
//! - [`data`]：配置加载与规则参数包
//! - [`state`]：`AppState` + `TurnPhase` 双层状态机、战斗推进、战报缓冲
//! - [`hud`]：把等级 / 倍率 / 档位 / 战报搬上屏幕

mod board;
mod data;
mod hud;
mod state;

use bevy::camera::Hdr;
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use board::BoardPlugin;
use data::GameData;
use hud::HudPlugin;
use state::FlowPlugin;

fn main() -> AppExit {
    // 配置缺失/写错必须在开窗前就失败：玩家看不到窗口，开发者看得到错误链。
    let data = match GameData::load() {
        Ok(data) => data,
        Err(err) => {
            eprintln!("✖ 配置加载失败：{err:#}");
            return AppExit::error();
        }
    };
    println!("✔ 配置就绪：{}", data.summary());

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
        .insert_resource(data)
        .add_plugins((
            BootstrapPlugin,
            BoardPlugin,
            FlowPlugin,
            HudPlugin,
            DevCapturePlugin,
        ))
        .add_systems(Startup, setup_camera)
        .run()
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
        // 延迟可调：UI 文字要等字体库建好才成形，2 秒的快照会拍到空面板。
        let delay = std::env::var("TOG_CAPTURE_DELAY")
            .ok()
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(2.0);
        app.insert_resource(CaptureTimer(Timer::from_seconds(delay, TimerMode::Once)))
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
/// 在玩家看到画面之前先把规则层跑一遍：如果 `tog-core` 与配置的契约被改坏，
/// 应该在这里就暴露，而不是等进战斗才发现。
struct BootstrapPlugin;

impl Plugin for BootstrapPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, smoke_check);
    }
}

fn smoke_check(data: Res<GameData>) {
    use tog_core::combat::{Battle, BoardPos, Side, Stats, Unit};

    let rules = &data.rules;
    println!("── 万神黄昏 · 规则层自检 ─────────────────────────");
    for level in [1u16, 100, 300, 500, 999] {
        println!(
            "  Lv {level:>3}  {:<6} 倍率 ×{:.2}  词条槽 {}",
            rules.grades.name(level),
            rules.level.mult(level),
            rules.grades.tag_slots(level)
        );
    }

    // 属性 = 基准 × 等级倍率。基准来自 combat.ron，倍率来自 grades.ron。
    let scaled = |level: u16, atk_bias: f32, hp_bias: f32| Stats {
        atk: rules.base_stats.atk * rules.level.mult(level) * atk_bias,
        max_hp: rules.base_stats.max_hp * rules.level.mult(level) * hp_bias,
        def: rules.base_stats.def * rules.level.mult(level),
        ..rules.base_stats
    };

    let mut units = Vec::new();
    for i in 0..3u8 {
        units.push(Unit::new(
            u32::from(i) + 1,
            Side::Player,
            200,
            scaled(200, 1.0 + f32::from(i) * 0.2, 0.9),
            BoardPos::new(0, i),
        ));
        units.push(Unit::new(
            u32::from(i) + 11,
            Side::Enemy,
            180,
            scaled(180, 0.9, 0.8 + f32::from(i) * 0.1),
            BoardPos::new(0, i),
        ));
    }

    let mut battle = Battle::new(units, rules.battle);
    let result = battle.run_to_end();
    println!(
        "  确定性战斗: {result:?}  用时 {:.1}s  战报 {} 条  玩家血线 {:.0}%",
        f64::from(battle.tick) / f64::from(rules.battle.tick_hz),
        battle.log.len(),
        battle.hp_ratio(Side::Player) * 100.0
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
