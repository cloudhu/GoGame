//! 万神黄昏 · Bevy 表现层入口。
//!
//! # 分层
//! 规则层在 `tog-core`（零依赖、可秒级单测）；这里是它的外壳：
//! 把规则层的状态画出来，把玩家的意图接进去。
//!
//! # 当前阶段
//! 阶段 0：App 能起来、3D 场景能渲染、规则层能被调用。
//! 后续按 `docs/07` 的插件划分逐个补齐，每个插件单独编译验证。

use bevy::prelude::*;
use tog_core::combat::{Battle, BoardPos, Side, Stats, Unit};
use tog_core::level::{Grade, level_mult};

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
        .add_plugins(BootstrapPlugin)
        .add_systems(Startup, setup_scene)
        .run();
}

/// 启动期自检插件。
///
/// 在窗口起来之前先把规则层跑一遍：如果 `tog-core` 与 `tog-game` 的集成有问题，
/// 应该在这里就暴露，而不是等玩家点进战斗才发现。
struct BootstrapPlugin;

impl Plugin for BootstrapPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, smoke_check);
    }
}

/// 规则层冒烟自检：输出等级倍率锚点与一场确定性战斗的结果。
///
/// 这不是调试代码——原型阶段它是唯一能在无美术资源下证明"规则真的在跑"的手段。
fn smoke_check() {
    println!("── 万神黄昏 · 规则层自检 ─────────────────────────");

    // 等级锚点
    for lv in [1u16, 100, 300, 500, 999] {
        println!(
            "  Lv {lv:>3}  {:<6} 倍率 ×{:.2}  词条槽 {}",
            Grade::of(lv).name(),
            level_mult(lv),
            Grade::of(lv).tag_slots()
        );
    }

    // 一场 3v3 确定性战斗
    let mut units = Vec::new();
    for i in 0..3u8 {
        let mut player = Stats::default();
        player.atk = 120.0 + f32::from(i) * 25.0;
        player.max_hp = 1_100.0;
        units.push(Unit::new(
            u32::from(i) + 1,
            Side::Player,
            200,
            player,
            BoardPos::new(0, i),
        ));

        let mut enemy = Stats::default();
        enemy.atk = 95.0;
        enemy.max_hp = 900.0 + f32::from(i) * 120.0;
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
        "  战斗: {:?}  帧数 {}  时长 {:.1}s  战报 {} 条  玩家胜 {}",
        result,
        battle.tick,
        battle.tick as f32 / 60.0,
        battle.log.len(),
        battle.player_won()
    );
    println!("──────────────────────────────────────────────────");
}

/// 最小 3D 场景：相机 + 平行光 + 三尊占位神像 + 地面。
///
/// 神像用基础几何体拼装（柱体躯干 + 球体头 + 锥体冠），这是 `docs/07 §9.1`
/// 定下的低模方案——不依赖任何美术资源即可验证构图、配色与纵深。
fn setup_scene(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 5.0, 9.5).looking_at(Vec3::new(0.0, 1.0, 0.0), Vec3::Y),
    ));

    // 三个神系各一尊，用配色区分（对应 docs/10 的阵营色）
    let pantheon_colors = [
        (Color::srgb(0.78, 0.24, 0.22), "儒"),   // 朱红
        (Color::srgb(0.24, 0.52, 0.72), "释"),   // 青蓝
        (Color::srgb(0.85, 0.68, 0.24), "道"),   // 金
    ];

    for (i, (color, _name)) in pantheon_colors.iter().enumerate() {
        let x = (i as f32 - 1.0) * 2.4;
        let body = materials.add(*color);
        let head = materials.add(Color::srgb(0.90, 0.82, 0.68));
        let crown = materials.add(Color::srgb(0.96, 0.84, 0.42));

        // 躯干
        commands.spawn((
            Mesh3d(meshes.add(Cylinder::new(0.40, 1.4))),
            MeshMaterial3d(body),
            Transform::from_xyz(x, 0.7, 0.0),
        ));
        // 头
        commands.spawn((
            Mesh3d(meshes.add(Sphere::new(0.32))),
            MeshMaterial3d(head),
            Transform::from_xyz(x, 1.68, 0.0),
        ));
        // 冠
        commands.spawn((
            Mesh3d(meshes.add(Cone {
                radius: 0.26,
                height: 0.46,
            })),
            MeshMaterial3d(crown),
            Transform::from_xyz(x, 2.14, 0.0),
        ));
    }

    // 地面：没有它就看不出纵深，构图会"飘"
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(16.0, 16.0))),
        MeshMaterial3d(materials.add(Color::srgb(0.09, 0.10, 0.13))),
    ));

    commands.spawn((
        DirectionalLight {
            illuminance: 8_000.0,
            // 0.20 把 shadows_enabled 改名为 shadow_maps_enabled
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-1.0, -1.6, -0.7), Vec3::Y),
    ));
}
