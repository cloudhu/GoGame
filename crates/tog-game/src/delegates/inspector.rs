//! 开发期可视化调试面板：**按 F1 开合**，`--features inspector` 才编译。
//!
//! # 两道门：编进来了，还得"这一局是开发者自己的"
//!
//! 只靠 `--features inspector` 决定显不显示是不够的：那个开关说的是
//! "面板在这个二进制里"，不是"这一帧该看见它"。同一个二进制会用三种
//! 完全不同的方式跑起来——
//!
//! | 跑法 | 面板 |
//! |---|---|
//! | `cargo run --features inspector`（debug，无开关） | **默认展开**，F1 收起 |
//! | `TOG_DEMO_*` / `TOG_CAPTURE` / `TOG_AUTOPLAY` / `TOG_SIM_INPUT` | **不挂载** |
//! | release 构建 | **不挂载** |
//!
//! 判据在 [`crate::flags::is_developer_session`]，理由在那一页；这里只消费
//! 它的结论。第二、三行是"不挂载"而不是"挂载但收起"：egui 那一趟 pass、
//! 指针捕获、每帧遍历实体树的系统，在演示与截图里一个都不该存在——
//! 一个收起来的窗口仍然要付"存在"的钱，而且在演示里按到 F1 还会弹出来。
//!
//! `TOG_INSPECTOR=1` **覆盖以上全部**：它是"我就是要这个面板"，而它最常用
//! 的场合恰恰是给面板本身拍一张图（那必然同时是 `TOG_CAPTURE`）。
//! 显式要求压过模式推导，是因为推导猜的是意图，而这个是说出来的。
//!
//! # 它解决什么问题
//!
//! 在这之前，"这一帧场上有几个实体、各挂了什么组件、`Stamina.current` 现在是多少"
//! 只能靠 `println!` 加重启。而这个项目的一次重启是编译 + 加载配置 + 手动点到
//! 出问题的那一屏——调一个数值的反馈周期以分钟计。
//!
//! 面板把这条回路压到秒级：改完立刻在下一帧生效，不满意就再拖回去。
//!
//! # 为什么是可选特性，而不是默认功能
//!
//! `egui` 是独立的一整棵依赖树（38 个 crate）。放进 `default` 的代价是
//! **每一次** `cargo check` / `clippy` / `test` 都要多编译它，而这个仓库每轮
//! 改动都在跑那三条命令。开发工具不该向日常构建收税。
//!
//! 用法：
//!
//! ```text
//! cargo run --features inspector                   # 开发者模式：面板默认展开
//! TOG_DEMO_LEVELS=1 cargo run --features inspector # 演示形态：不挂载
//! TOG_INSPECTOR=1 cargo run --features inspector   # 强制展开（演示/截图里也要看）
//! cargo run                                        # 没编面板，按 F1 无反应
//! ```
//!
//! 没开这个特性时按 F1 不会有任何反应——`toggle_inspector` 根本没注册。
//!
//! # 一个必须知道的坑：egui 不吞指针
//!
//! `bevy_egui` 的 `capture_pointer_input` 默认是 `true`，但**那个字段整个被
//! `#[cfg(feature = "picking")]` 包着**，而 `bevy-inspector-egui` 用
//! `default-features = false` 引它，于是 `picking` 默认是关的。
//!
//! 症状：点面板上的 `+` 调数值，棋盘上同时布了一张卡。看起来像 picking 的 bug，
//! 实际是 Cargo.toml 少了一个 feature。本 crate 因此在 `Cargo.toml` 里把
//! `bevy_egui` 提成直接依赖，只为开 `picking` 与 `default_fonts` 两个开关
//! （后者不开则面板里一个字形都没有，全是方框）。
//!
//! # 面板能看什么、不能看什么
//!
//! | 能 | 不能 |
//! |---|---|
//! | 所有实体与它们的组件名 | 未派生 `Reflect` 的组件的**字段值** |
//! | 所有资源的名字 | 未派生 `Reflect` 的资源的**字段值** |
//! | `Stamina` 的四个字段，可改 | `Shop` / `Roster` / `Session`——它们嵌着规则层类型 |
//! | `Time<Virtual>` 的时间缩放，可改（快进战斗） | 规则层的 `Run`（零依赖，不能引 `Reflect`） |
//!
//! 第二列的取舍是刻意的：**不为工具改数据模型**。`Shop` 要能反射就得让
//! `ShopTable` / `PityStreak` / `Card` 全部派生 `Reflect`，而 `Roster` 更是
//! 直接嵌着 `tog_core` 的 `GodEntry`——规则层的零依赖是硬约束（`docs/32`），
//! 为了一个调试窗口破这条线，代价远大于收益。
//!
//! 真要看那些值，读日志或加临时 `println!` 更便宜。
//!
//! # 键盘热键不会被拦
//!
//! egui 只吞指针（`picking` feature 那条路）。数字键 `1`–`6` 选神、`F` 铸造
//! 这些在面板打开时**照样生效**——因为 `ButtonInput<KeyCode>` 在 winit 输入
//! 阶段就填好了，与 egui 无关。
//!
//! 这是已知限制，不是 bug：在面板里拖滑块时按到数字键会顺带选中一尊神，
//! 但选中不改变规则数据，松开就恢复。真要隔离，得给那几个热键系统加
//! `run_if(egui_wants_no_keyboard)`，而 `EguiWantsInput` 的判断时机在
//! `EguiPrimaryContextPass`，与 `Update` 里的热键不同拍——收益不抵复杂度。

use bevy::prelude::*;

/// 面板是否展开。
///
/// 用资源而不是 `static mut`：`run_if` 条件要读它，而条件系统只能拿 `Res`。
///
/// 整个类型跟着特性一起门控：没编译面板时它没有任何读者，
/// 留着只会让 `dead_code` 报警（而且那报警是对的——它确实没用）。
#[cfg(feature = "inspector")]
#[derive(Resource, Default)]
pub struct InspectorOpen(pub bool);

/// 调试面板。没编译 `inspector` 特性时它只是个空壳，不注册任何系统。
pub struct InspectorPlugin;

impl Plugin for InspectorPlugin {
    fn build(&self, app: &mut App) {
        // 两个开关都在 `flags` 里：面板与启动日志读同一份判断，
        // 否则"面板说我挂载了、日志说没挂载"必有一句是假的。
        let flags = crate::flags::get();

        #[cfg(feature = "inspector")]
        {
            // 判据在 `flags`：release 构建 / 演示形态 / 截图 / 无人值守，
            // 四者任一成立就不是开发者模式。这里只消费结论。
            //
            // 不挂载时**不在这里打日志**：这一句由 `main::report_mode` 统一说，
            // 因为那个判断的读者不止面板（发布构建也要能从日志里确认自己
            // 确实没带开发者工具），而面板在非开发者模式下根本不存在。
            if !flags.force_inspector && !flags.dev_session {
                return;
            }

            // 挂载即展开。收起来是 F1 的事，不是启动状态的事：
            // 既然这次运行被判定为"开发者自己的"（或者被明确要求），
            // 第一眼就该看见它。
            app.insert_resource(InspectorOpen(true));
            build_ui(app);
        }

        // 没编译时给一条能救急的提示，但只在用户**明确想开**的时候打：
        // 每次 `cargo run` 都刷一行"你没编译面板"是噪音，不是提醒。
        #[cfg(not(feature = "inspector"))]
        {
            // 这个构建里 `app` 没有任何用途。显式丢弃比把参数改成 `_app`
            // 更好读——后者会让人以为作者忘了用它。
            let _ = app;
            if flags.force_inspector {
                println!(
                    "✖ TOG_INSPECTOR 已设，但这个构建没编译调试面板。\n  \
                     用 `cargo run --features inspector` 重新构建。"
                );
            }
        }
    }
}

/// F1 开合面板。
#[cfg(feature = "inspector")]
fn toggle_inspector(keys: Res<ButtonInput<KeyCode>>, mut open: ResMut<InspectorOpen>) {
    if !keys.just_pressed(KeyCode::F1) {
        return;
    }
    open.0 = !open.0;
    println!("▶ 调试面板：{}", if open.0 { "开" } else { "关" });
}

/// `run_if` 条件：面板收起时整个 UI 系统都不跑。
///
/// 用 `run_if` 而不是"画一个隐藏的窗口"：`WorldInspectorPlugin` 每帧遍历
/// 全部实体并生成 widget 树，实体上千时这笔开销不该在收起状态下付。
#[cfg(feature = "inspector")]
fn is_open(open: Res<InspectorOpen>) -> bool {
    open.0
}

#[cfg(feature = "inspector")]
fn build_ui(app: &mut App) {
    use bevy_inspector_egui::quick::WorldInspectorPlugin;

    app.add_plugins(bevy_egui::EguiPlugin::default())
        // 要出现在面板里的类型必须先注册。没注册的资源在世界面板里
        // 只显示名字（`ui_for_resources` 靠 `TypeRegistry` 找 impl）。
        .register_type::<crate::cards::Stamina>()
        .register_type::<Time<Virtual>>()
        // 世界面板：实体树 + 组件名 + 可反射的字段值，外加全部资源名。
        // 这个用官方插件就够了——它的默认尺寸 320×160 是可用的。
        .add_plugins(WorldInspectorPlugin::new().run_if(is_open))
        .add_systems(bevy_egui::EguiPrimaryContextPass, tuning_ui.run_if(is_open))
        // 字体要在第一次 pass 之前装好，所以放 `PreUpdate` 而不是 `Update`：
        // `EguiPrimaryContextPass` 排在 `Update` 之后，`PreUpdate` 一定在它前面。
        .add_systems(PreUpdate, install_cjk_font)
        .add_systems(Update, toggle_inspector);
}

/// 给 egui 装中文字体。
///
/// # 为什么必须自己装
///
/// `bevy_egui` 的 `default_fonts` 只有拉丁字母与 emoji——那是 egui 自带字体
/// （Ubuntu-Light）的覆盖面。不装的话面板里所有中文都是方框：窗口标题
/// `调参`、`时间缩放` 的标签、`Toast.text` 的值，全是 `口口`。
///
/// 注意这和 Bevy 的 `system_font_discovery` **不是一回事**：那是 `bevy_text`
/// 的字体发现，egui 有自己独立的字体栈，两边不共享。
///
/// # 为什么追加到末尾
///
/// `families` 是按顺序回退的。追加到末尾 = 拉丁字母仍用 egui 自带字体
/// （字形更规整、行高更稳），缺字时才落到雅黑。放到开头会让面板里的
/// 英文也变成雅黑的字面，读起来更挤。
///
/// # 为什么用 `Local<bool>` 而不是资源
///
/// 这是一次性动作，没有第二个读者。`set_fonts` 会重建整张字形图集，
/// 每帧调一次就是每帧重排版——用 `Local` 把"只做一次"写在类型里。
#[cfg(feature = "inspector")]
fn install_cjk_font(world: &mut World, mut done: Local<bool>) {
    use bevy_egui::egui;

    if *done {
        return;
    }
    // 相机还没建好时 `PrimaryEguiContext` 不存在，下一帧再来。
    // 这不是错误路径：`Startup` 建相机，而 `PreUpdate` 第一帧可能早于它。
    let Ok(egui_context) = world
        .query_filtered::<&mut bevy_egui::EguiContext, With<bevy_egui::PrimaryEguiContext>>()
        .single(world)
    else {
        return;
    };
    *done = true;

    // 第一个是 Bevy 那边已经在用的同一款字体（`system_font_discovery` 找的
    // `Microsoft YaHei`），面板与游戏内的字形因此一致。后两个是兜底：
    // 换一台没有雅黑的机器（或将来换平台）仍能出字。
    const CANDIDATES: &[&str] = &[
        "C:/Windows/Fonts/msyh.ttc",
        "C:/Windows/Fonts/simhei.ttf",
        "C:/Windows/Fonts/simsun.ttc",
    ];
    let Some(bytes) = CANDIDATES.iter().find_map(|p| std::fs::read(p).ok()) else {
        println!("· 调试面板：没找到中文字体，面板里的中文会显示成方框");
        return;
    };

    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cjk".to_owned(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("cjk".to_owned());
    }
    // 和 `tuning_ui` 同样的手法：`EguiContext` 内部是 `Arc<egui::Context>`，
    // clone 一份出来改，改的是同一个 context。这样也顺手绕开了
    // "查询项是 `Mut<T>`、`&mut self` 的方法解析走不到 `DerefMut`" 那件事。
    let mut egui_context = egui_context.clone();
    egui_context.get_mut().set_fonts(fonts);
}

/// 调参窗口：体力 + 时间缩放，放在屏幕右上。
///
/// # 为什么不用 `ResourceInspectorPlugin`
///
/// 两个理由，都是实测出来的：
///
/// **① 它的窗口尺寸写死成 `default_size((0., 0.))`**（按内容收缩）。
/// 实测 `Stamina` 的四行被挤成看不清的窄条，标题截断成 `St...`——
/// 一个"看不见数字的数值面板"等于没有。0.38 没有 builder 能改这个值，
/// 只能照 README 说的"copy the implementation and tweak it"。
///
/// **② `Time<Virtual>` 的反射结构是 `{ context: Virtual { relative_speed, … } }`**，
/// 要展开两层才摸得到那个滑块。而时间缩放恰恰是调试战斗时最常拖的旋钮，
/// 藏在第三层不如自己画一个。
///
/// 插件在这里的定位变成**widget 层**：`ui_for_resource` 负责把一个 `Reflect`
/// 资源画成控件，窗口与布局归我。这正是它 README 推荐的自定义方式。
#[cfg(feature = "inspector")]
fn tuning_ui(world: &mut World) {
    use bevy_egui::{EguiContext, PrimaryEguiContext, egui};
    use bevy_inspector_egui::bevy_inspector;

    // 先把 `egui::Context` 拷出来：`ui_for_resource` 要 `&mut World`，
    // 而直接持有 `&mut EguiContext` 会把 world 借到闭包结束。
    // `EguiContext` 内部是 `Arc<Context>`，clone 是廉价的。
    let Ok(egui_context) = world
        .query_filtered::<&mut EguiContext, With<PrimaryEguiContext>>()
        .single(world)
    else {
        return;
    };
    let mut egui_context = egui_context.clone();

    egui::Window::new("调参")
        .default_pos([930.0, 10.0])
        .default_width(330.0)
        .resizable(true)
        .show(egui_context.get_mut(), |ui| {
            bevy_inspector::ui_for_resource::<crate::cards::Stamina>(world, ui);
            ui.separator();

            // 手写这一个，理由见函数注释②。`relative_speed` 是"虚拟时间相对
            // 真实时间走多快"，拖到 5 就是五倍速，0 等于暂停。
            let mut speed = world.resource::<Time<Virtual>>().relative_speed();
            let resp = ui.add(
                egui::Slider::new(&mut speed, 0.0..=8.0)
                    .text("时间缩放")
                    .step_by(0.25),
            );
            if resp.changed() {
                world
                    .resource_mut::<Time<Virtual>>()
                    .set_relative_speed(speed);
            }
        });
}
