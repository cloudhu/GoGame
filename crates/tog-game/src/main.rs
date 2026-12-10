//! 水浒108 · Bevy 表现层入口。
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
//! # 模块（ECS 五层，规范见 `docs/32-ECS代码规范.md`）
//!
//! - [`components`]：**实体之间的差别全在这里**——挂什么组件就是什么实体
//! - [`resources`]：全局唯一的状态（`Roster` / `Hand` / `EnemyPreview`）与它们的值对象
//! - [`systems`]：每帧推进——战斗、布阵、装备、棋手、敌方 AI、生命周期
//! - [`ui`]：把资源投影成界面；点击只发请求，不直接改规则数据
//! - [`delegates`]：键盘 / ESC / 自动演示 / 调试注入的唯一入口
//!
//! 迁移期在 crate 根保留了 `board` / `cards` 等旧模块名的 re-export，
//! 新代码请写 `resources::board` / `ui::cards` 这类新路径。

// ── ECS 分层（规范见 `docs/32-ECS代码规范.md`）────────────────────
//
// 文件按「实体 / 组件 / 系统 / UI / 代理」五层存放。迁移期在 crate 根
// 保留旧模块名的 re-export：全仓几百处 `crate::board::Roster` 这类路径
// 不必和"文件搬家"在同一次改动里完成，两步各自可编译、可回滚。
mod components;
mod data;
mod delegates;
mod paths;
mod resources;
mod systems;
mod ui;

pub(crate) use delegates::{esc, flags, input_sim, inspector};
pub(crate) use resources::board;
pub(crate) use resources::enemy as enemy_preview;
pub(crate) use resources::rand;
pub(crate) use systems::{
    deploy, enemy_ai, enemy_pilot, forge, gear, params as ctx, pilot, route, run, sale, settle,
    sfx, state, vfx,
};
pub(crate) use ui::{cards, gear_ui, hud, inspect, intro, menu, settings, unit_plate};

use bevy::asset::AssetPlugin;
use bevy::camera::Hdr;
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use cards::CardPlugin;
use data::GameData;
use deploy::DeployPlugin;
use forge::ForgePlugin;
use gear::GearPlugin;
use hud::HudPlugin;
use state::FlowPlugin;
use systems::board::BoardPlugin;
use systems::lifecycle::LifecyclePlugin;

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

    // 棋手在**构建 App 时**就落位，而不是等到 `PreStartup`。
    //
    // 它是人口、商店阶位、天赋三条链的源头，而 `build_roster`（`PreStartup`）
    // 一上来就要读它算容量。挂在某个 `PreStartup` 系统里插入的话，
    // "插的人"和"读的人"谁先跑就变成了调度器的事——`Roster::from_config`
    // 曾经因此自己再造一个棋手。
    let pilot = pilot::Pilot::from_config(&data.config);
    // 开场白在棋手名之前打：先给"你为什么在这里"，再给"你现在是谁"。
    //
    // 只有配置里写了 `intro` 的棋手才有——当前只有穿越者。其余四位
    // 是这个世界本来就有的，不需要解释来处；给他们各写一段反而会稀释
    // 第一局那一段的重量。
    if let Some(intro) = data
        .config
        .pilot
        .pilot(pilot.id)
        .and_then(|p| p.intro.as_deref())
    {
        println!("\n{intro}\n");
    }
    // 报的是**阵容容量**，不是 `pilot.deploy_cap`：演示态两者不等（阵容铺满六尊、
    // 容量钉在 6，而 Lv1 棋手的基础上限是 3）。这里若报 3，就会和 HUD 上的
    // 「全队 6/6」对不上——而"同一个量两个数"正是这一轮用户报的那类缺陷。
    println!(
        "棋手：{} Lv{} · 人口上限 {}",
        pilot.name(&data.config),
        pilot.level(),
        board::Roster::capacity_for(&data.config, &pilot, board::Roster::demo_pinned())
    );

    // 一行说清"这一次跑的是谁的局"。放在这里而不是面板里，理由有两个：
    // 判断的读者不止面板——发布构建也要能从日志里确认自己确实没带开发者
    // 工具；而面板在非开发者模式下根本不挂载，由它来报"我为什么不在这儿"
    // 是把结论的归属搞反了。
    report_mode();

    // 注册禁用组件**必须早于任何系统初始化**：默认查询过滤器是 `FromWorld`
    // 资源，每个 `QueryState` 在首次初始化时把当时的过滤表编进去；之后注册的
    // 组件不会追溯生效。放在 `App::new()` 之后第一件事最稳。
    //
    // 作用：`Fallen` 实体对**所有不显式提及它的查询**不可见。倒下的角色因此
    // 退出 19 处 `GodRoot` 遍历，而不需要每个系统各写一遍 `Without<Fallen>`。
    //
    // 返回 `()`，不能插进链式调用——所以这里先拿到 `app` 再往下接。
    let mut app = App::new();
    app.register_disabling_component::<components::god::Fallen>();

    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "水浒108 · Water Margin 108".to_string(),
                    resolution: (1280, 720).into(),
                    ..default()
                }),
                ..default()
            })
            // 素材目录由我们自己定，不用 Bevy 的默认推断。
            //
            // 默认推断读的是**运行期**的 `CARGO_MANIFEST_DIR`：`cargo run` 会给，
            // 直接跑 `target/debug/tog-game.exe` 不给，于是回落到 exe 同级目录——
            // 那里没有 `assets/`，16 个音效全部加载失败，而游戏其余资源都是程序化
            // 生成的，症状就只剩"没声音"（2026-12-09 用户报的"音效失效"）。
            // 详见 [`paths`] 的模块文档。
            .set(AssetPlugin {
                file_path: paths::asset_dir().to_string_lossy().into_owned(),
                ..default()
            }),
    )
    // 3D 拾取：己方格子挂了 `Pickable`，点击由 `deploy` 的 observer 接手。
    // UI 与 3D 的优先级由 picking 统一仲裁——布阵因此不需要自己判断"是不是点在面板上"。
    .add_plugins(MeshPickingPlugin)
    // 音频后端：kira。**必须排在 `sfx::SfxPlugin` 之前**——那个插件在自己的
    // `build` 里 `add_audio_channel::<SfxChannel>()`，而通道的系统由本插件注册；
    // 顺序反了的话通道资源在，没人驱动它，症状是"命令都进了队列，一条也不响"。
    //
    // 与 Bevy 自带的 `bevy_audio` 二选一：那一个已在 `Cargo.toml` 里
    // 通过 `default-features = false` 关掉（两者会抢同一个 `AudioSource` 加载器）。
    .add_plugins(bevy_kira_audio::AudioPlugin)
    .insert_resource(ClearColor(Color::srgb(0.04, 0.05, 0.08)))
    .insert_resource(data)
    .insert_resource(pilot);

    // ── 状态机：**全部在这里注册，插件里一个都不注册** ──
    //
    // # 为什么搬到装配层
    //
    // 这三个状态原来分别住在 `FlowPlugin`（`AppState` + `TurnPhase`）与
    // `MenuPlugin`（`MenuState`）里。于是每个读 `State<…>` 的插件都多了一条
    // **隐含依赖**："我必须排在那个插件之后"。而这条依赖的失败方式是最糟的一种——
    // Bevy 会**跳过整个系统**，不报错、不警告，症状只是"菜单永远不显示"
    // 或"ESC 全线失效"。
    //
    // 搬到装配层之后，"状态存在"在业务插件注册之前就是事实，任何插件在任何
    // 位置读它都安全。剩下那几行注释里"必须排在 X 之后"的理由随之消失，
    // 装配顺序退回成**纯可读性**问题。
    //
    // 这正是 52-card 那个 11 行 `main` 的做法（`docs/44 §3`）：状态在链首
    // `init_state`，后面十来个插件彼此零依赖。它 605 行能跑起来，靠的不是省事，
    // 是**不制造隐含顺序**。
    //
    // # 为什么不能更靠前
    //
    // `init_state` 需要 `StatesPlugin` 提供的 `StateTransition` schedule，
    // 而它在 `DefaultPlugins` 里。放在 `App::new()` 之后立刻调，构建期就 panic：
    // "The `StateTransition` schedule is missing"。
    //
    // 这条依赖**可以接受**——它当场炸，而不是静默跳过。判据因此可以写死：
    // 构建期能查出来的顺序依赖留着，只在运行期表现成"某系统不跑"的才必须消掉。
    //
    // 三条的先后仍有意义：`add_sub_state` 要求父状态已存在。
    app.init_state::<state::AppState>()
        .add_sub_state::<state::TurnPhase>()
        .add_sub_state::<menu::MenuState>();

    app.add_plugins((
        BootstrapPlugin,
        BoardPlugin,
        // 单局推进要早于流程：它建的是 `Session`，而 `begin_battle`
        // 第一件事就是读当前该打哪一波。
        //
        // 它同时要 `Route`：开局只装第一站，其余十一站由玩家在图上选。
        // `RoutePlugin` 因此排在它前面——`init_resource::<Route>` 是
        // **构建期**插的，排在后面也能用，但那样"谁先谁后"就成了
        // 一条隐含依赖，而不是读一眼注册顺序就能确认的事。
        route::RoutePlugin,
        run::RunPlugin,
        FlowPlugin,
        // 结算屏：两个系统的运行条件都读 `State<AppState>`，而它在装配层
        // 已经注册，所以这里的位置只影响可读性（`docs/44 §3`）。
        settle::SettlePlugin,
        // 菜单：`MenuState` 同样在装配层注册。此前它必须排在 `FlowPlugin`
        // 之后（`init_state::<AppState>()` 在那里），顺序反了会让
        // `Startup` 读一个不存在的资源、整个系统被静默跳过——菜单永远不显示，
        // 而没有任何报错。那条依赖已经消掉了。
        menu::MenuPlugin,
        // 序章：夹在主菜单与整备之间。两者都可能在同一帧写 `NextState`，
        // 而 menu 的按钮 observer 要先决定去哪——这条顺序**是行为**，不是注册依赖。
        intro::IntroPlugin,
        HudPlugin,
        inspect::InspectPlugin,
        CardPlugin,
        DeployPlugin,
        sale::SalePlugin,
        GearPlugin,
        // 装备的鼠标交互排在 `GearPlugin` 之后：它只读写 `GearPool` 与
        // `GearDrag`，不参与装配；注册顺序在这里只影响可读性。
        gear_ui::GearUiPlugin,
    ))
    // 插件元组上限 16 个，多出来的单独挂一批。顺序仍是运行期注册顺序。
    .add_plugins((
        // 铸造台排在装备之后：它写 `GearPool`，而 `GearPlugin` 的
        // `auto_equip` 排在同一帧的 `SimSet::Equip`——顺序由 `SimSet` 决定，
        // 插件注册先后不影响。放在这里只是为了读起来"先有装备、再谈铸造"。
        // 角色生命周期：整备 → 战斗 → 阵亡 → 下一波重生。
        // 它要读 `Roster` 与 `BoardShape`，两者在 Board 的 `PreStartup`
        // 插入——插件注册顺序不决定系统顺序，但读起来必须能解释。
        LifecyclePlugin,
        // 卡牌视图投影：把实体重算成 `Hand.slots` / `Shop.offers`。
        // 它自己注册在 `PostUpdate`，所以插件顺序只影响"资源插入先后"；
        // 放在这里是因为第一批已经满 16 个了。
        ForgePlugin,
        // 单位牌与特效都只画"场上有什么"，不参与任何推进判定，
        // 所以挪到这批不影响别的插件。两者的先后仍然固定：
        // 它们都在 Update 末尾写 UI / 3D 变换，顺序不定的话
        // "飘字压在血条上还是下面"会变成随机的。
        unit_plate::UnitPlatePlugin,
        vfx::VfxPlugin,
        // 音效排在表现层之后：它只消费别处排好的队列，
        // 注册顺序只影响"这一帧的声音晚一帧"还是"早一帧"。
        sfx::SfxPlugin,
        // 常规设置：只有两项资源与一个"落到窗口上"的系统。
        // 排在音效之后是因为设置页要读写 `SfxBank.cfg`——`SfxBank`
        // 由 `SfxPlugin` 的 `Startup` 建，而这里只登记 `Update`，
        // 顺序其实不影响；写在这儿是为了让"设置和音频有关"看得见。
        settings::SettingsPlugin,
        // ESC 的层表。它读 `State<MenuState>`，而那个子状态在装配层注册，
        // 所以这里的位置不再影响它能不能读到（此前必须排在 `MenuPlugin` 之后，
        // 反了则 ESC 全线失效且不报错）。
        //
        // 注意 `State<MenuState>` 在菜单之外**不存在**（子状态随父状态生灭），
        // 所以 `esc_back` 用的是 `Option<Res<State<MenuState>>>`。
        esc::EscPlugin,
        // 敌方棋手的经验账本。它的回合结算读 `Session::round_no`，
        // 而那个字段由 `FlowPlugin` 的结算写——两者都在 `Update`/状态
        // 切换上，注册先后不影响，放在这一批只是因为上一个元组满了。
        enemy_pilot::EnemyPilotPlugin,
        // 开发期指针模拟：只在 `TOG_SIM_INPUT` 存在时生效，
        // 用来把"双击 / 拖拽出牌"跑成一条可复现的日志。
        input_sim::InputSimPlugin,
        DevCapturePlugin,
        // 调试面板（F1）。只在 `--features inspector` 时真正挂载；
        // 没编译时它是个空壳，不注册任何系统。
        //
        // 排在最后：它要 `EguiPlugin`，而 egui 需要一个已经存在的相机
        // 来挂 `PrimaryEguiContext`。相机的 `Startup` 在 `setup_camera`，
        // 与插件注册顺序无关——放在这里只是为了读起来"它是最后加的那层"。
        inspector::InspectorPlugin,
    ))
    .add_systems(Startup, setup_camera)
    .run()
}

/// 一行说清"这一次跑的是谁的局"与调试面板的去向。
///
/// # 为什么值得占一行日志
///
/// 调试面板有**两道门**：`--features inspector` 说"编进来了"，
/// `flags::dev_session` 说"这一局是开发者自己的"。两道门都过才展开。
/// 于是"我明明编译了面板却看不见"这个症状有两种完全不同的原因，
/// 而它们从画面上无法区分。这一行把它们分开：
///
/// ```text
/// ▶ 运行模式：开发者 · 调试面板：默认展开（F1 收起）
/// ▶ 运行模式：非开发者（演示 / 截图 / 无人值守 / 发布） · 调试面板：不挂载（…）
/// ▶ 运行模式：开发者 · 调试面板：未编译
/// ```
///
/// 第三种是本次构建根本没带面板——`cargo run` 不带 feature 时的常态，
/// 写出来是为了让"忘了加 --features"不必靠猜。
fn report_mode() {
    let flags = flags::get();
    let dev = flags.dev_session;

    let mode = if dev {
        "开发者"
    } else {
        // 不逐条列出到底踩了哪一个：那需要把判据拆成四个布尔再传出来，
        // 而这四个开关在启动日志的前后文里本来就看得见（`TOG_CAPTURE` 会
        // 紧接着打"截图写入 …"）。
        "非开发者（演示 / 截图 / 无人值守 / 发布）"
    };

    // 四支互斥且都会发生：没编 / 编了且按模式展开 / 编了但被强制展开 /
    // 编了但不挂载。第三支必须单独列——它是唯一"模式说不开、人说要开"的情况，
    // 混进第二支就看不出这一局为什么和上一局不一样了。
    let panel = if !cfg!(feature = "inspector") {
        "未编译"
    } else if flags.force_inspector {
        "强制展开（TOG_INSPECTOR，F1 收起）"
    } else if dev {
        "默认展开（F1 收起）"
    } else {
        "不挂载（要强制展开请设 TOG_INSPECTOR=1）"
    };

    println!("▶ 运行模式：{mode} · 调试面板：{panel}");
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
    println!("── 水浒108 · 规则层自检 ─────────────────────────");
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
/// # 视角的取舍
/// 参考图（自走棋类）是 **45° 左右的俯角 + 50° 视场**：
/// 俯角再低，前排会挡住后排，"站哪一格"这个核心决策就看不见了；
/// 再高就接近正俯视，神像的高度和辉光全被压平，"等级变强"失去立体感。
///
/// # 距离从哪来
/// 棋盘扩成 8×8（10.4 × 11.2 世界单位）之后，距离不能再凭手感调——它被
/// **上下两条 UI 挤死**：顶部 HUD 约 56px，底部手牌栏 170px，中间只剩约 490px。
/// 于是反推：棋盘纵深 11.2 单位要落在 490px 里，
/// `11.2 × sin(45°) × (720 / (2·tan25°·d)) = 490` → `d ≈ 13`。
/// 距离定死之后，俯角只影响"看到多少面积"，不再影响"能不能装下"。
///
/// `look_at` 的 z 比棋盘中心大 0.7：把棋盘整体往画面上方推约 40px，
/// 把底部那 170px 完整让给手牌栏。这一步不是构图偏好，
/// 是"UI 压住棋子就等于藏起了站位信息"。
fn setup_camera(mut commands: Commands) {
    // HDR + Bloom 是自发光"可见"的前提。
    // 没有这两项，StandardMaterial::emissive 只表现为表面变白，
    // 过曝能量不会扩散成辉光——质变就只剩"变大"，失去"发光"这个信号。
    //
    // Bevy 0.20 的变更：Hdr 从 `Camera { hdr: true }` 字段改成了独立组件；
    // Bloom 移到了 bevy_post_process。
    commands.spawn((
        Camera3d::default(),
        // 视场从默认 45° 放宽到 50°：参考图的透视感更强（远处小、近处大），
        // 这靠的是"广角 + 贴近"，而不是把相机拉远。
        Projection::Perspective(PerspectiveProjection {
            fov: 50f32.to_radians(),
            ..default()
        }),
        Hdr,
        Bloom {
            intensity: 0.22,
            ..default()
        },
        // 俯角 48°，斜距 13.0，取景点下移 1.34（等价于画面整体上移约 100px）。
        //
        // 这三个数不是手调的：棋盘四角按 `1280×720 / fov 50°` 做投影，
        // 解出一个"上边不出 HUD（y ≥ 76）、下边不被手牌栏压（y ≤ 540）"的最大构图，
        // 得到的就是这一组。可用参数是窄缝：
        // - 13.0 再近一点，近端两行就钻到手牌栏底下了；
        // - 再远一点，格子掉到 50px 以下，神像比 HUD 的字还小。
        // 取景点落在 -1.34（棋盘平面以下）看着反直觉，但它只是视线朝向的锚，
        // 不是"镜头看哪儿"的语义——真正决定构图的是四角投影，不是这个点。
        Transform::from_xyz(0.0, 9.24, 11.70).looking_at(Vec3::new(0.0, -1.69, 1.87), Vec3::Y),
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
