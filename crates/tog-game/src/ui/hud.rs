//! HUD：把规则层的数字搬上屏幕。
//!
//! # 为什么先做文字 HUD
//! `docs/13 I5` 记的是"等级、倍率、档位只打到控制台"。控制台的问题不是不好看，
//! 是**没法在同一个画面里对照**：想比较两尊神的倍率，要在滚动的日志里上下翻。
//! 文字 HUD 把"当前选中 / 全队 / 战报"三块固定在一屏上，这一步就够验证"数值可读"了。
//!
//! 图标、血条、动画都留到美术阶段——它们解决的是"好看"，不是"读得懂"。
//!
//! # 布局为什么全是绝对定位
//! 参考图（`docs/17`）的 UI 是"浮在战场上"的：四角各挂一块，中间整块留给棋盘。
//! 用 flex 布局会让面板互相挤压，棋盘的可视面积随文字长短变化——
//! 而棋盘是这个游戏唯一需要盯的东西。绝对定位把"面板占哪儿"写死，
//! 文字变长只会换行，不会把棋盘顶掉。
//!
//! # 字体
//! Bevy 0.20 的文字走 Parley，`TextFont::font` 可以是**字体族名**而不是资源句柄。
//! 所以中文不需要往仓库里塞字体文件：直接点名系统字体，由 Parley 的字体数据库解析。
//! 没装任何一款的机器会回落到 `sans-serif`，此时中文会缺字形——这是可接受的降级。

use bevy::prelude::*;
use bevy::text::TextLayoutInfo;
use tog_core::Rules;
use tog_core::combat::Side;

use crate::ctx::HudWorld;
use crate::data::GameData;
use crate::gear::GearPool;
use crate::resources::board::{GodEntry, Roster};
use crate::state::{AppState, BattleLog, BattleSession, TurnPhase};

/// 中文字体族回退链。前两款 Windows 自带，后两款覆盖 macOS / Linux 常见发行版。
const FONT_FAMILIES: &str = "Microsoft YaHei, SimHei, PingFang SC, Noto Sans CJK SC, sans-serif";

/// 面板底色。半透明深色：既压住 3D 背景的辉光，又不至于把棋盘全挡住。
pub(crate) const PANEL: Color = Color::srgba(0.03, 0.04, 0.07, 0.78);

/// 面板描边。比底色亮一档，勾出"这是一块面板"，但不抢视线。
pub(crate) const LINE: Color = Color::srgba(0.55, 0.60, 0.78, 0.35);

/// 正文色。
pub(crate) const INK: Color = Color::srgb(0.86, 0.88, 0.93);

/// 次要信息色。
pub(crate) const INK_DIM: Color = Color::srgb(0.55, 0.60, 0.70);

/// 强调色（选中的神名、体力）。
pub(crate) const INK_HOT: Color = Color::srgb(1.00, 0.82, 0.42);

/// 面板圆角。
const RADIUS: f32 = 6.0;

/// 模态面板底色。比 `PANEL` 更不透明：它盖在棋盘正中，
/// 0.78 会让底下的神像透上来，三行字直接读不清。
const MODAL: Color = Color::srgba(0.03, 0.04, 0.07, 0.96);

/// 「开战」按钮。只用来给观察者挂事件，没有状态。
///
/// `pub(crate)` 是为了让 `input_sim` 能找到它并合成一次点击——
/// 否则"点开战能不能进战斗"只能靠人手验证，而那正是上一版漏掉的东西。
#[derive(Component)]
pub(crate) struct BattleButton;

/// HUD 插件。
pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, (setup_hud, setup_talent_panel))
            // 三选一的两个系统必须排在 `refresh_hud` 之后：
            // 面板显隐与 HUD 文本在同一帧写，谁先谁后决定玩家看到的是
            // "升级了"还是"升到一半"。显式 `after` 比依赖注册顺序稳。
            .add_systems(
                Update,
                (
                    // 只在与 HUD 有关的数据变过时才重画。交战中例外（见 `hud_dirty`）：
                    // 状态行里挂着实时的 elapsed 与血线。
                    refresh_hud.run_if(hud_dirty),
                    refresh_talent_panel
                        .after(refresh_hud)
                        .run_if(resource_changed::<crate::pilot::Pilot>),
                    // 三选一挂起时，商店与天赋册都必须收起：三块面板都在
                    // 屏幕中央，叠在一起谁都读不全（商店货架压天赋标题）。
                    // 排在上面那条之后：升级那一刻面板先摆出来，再收别人。
                    close_panels_for_talent
                        .after(refresh_talent_panel)
                        .run_if(resource_changed::<crate::pilot::Pilot>),
                    pick_talent_keys
                        .after(refresh_talent_panel)
                        .in_set(crate::state::SimSet::Input),
                    // Roadmap 读的是 `Route`，而它每走一站才变一次。
                    //
                    // # 2026-12-10 修正：这里原先挂着一句错的判据
                    //
                    // 旧注释说"`resource_changed` 在 `Route` 被 `ResMut` 借过之后
                    // 一律判为变过（Bevy 按可变借用记账），挂条件省不下什么"。
                    // 源码不是这样：`change_detection/traits.rs` 的
                    // `change_detection_mut_impl!` 只在 **`DerefMut`** 里调
                    // `set_changed()`，`Deref`（只读）一个字都不写。
                    //
                    // 也就是说 `let r = table.route.clone()` / `table.route.taken()`
                    // 这类只读访问**不置脏**，只有 `*table.route = ...` 才置脏。
                    // 于是这个条件真的能省下每帧 15 个节点的 `stop_state` 重算
                    // 与四次 `to_srgba()` 颜色分支——旧注释凭印象把优化否掉了。
                    refresh_roadmap.run_if(resource_changed::<crate::route::Route>),
                    probe_ui,
                ),
            );
    }
}

/// HUD 的六个文本格子。
///
/// 用一个枚举而不是六个 `#[derive(Component)]` 标记：Bevy 要求同帧写入的多个
/// `Query<&mut Text>` 在类型上互斥（否则没法证明不冲突），六个标记就要写六条
/// `Without<…>` 链。枚举 + 单查询没有这个问题，也和 `board.rs` 的 `GodPart`、
/// `cards.rs` 的 `CardUi` 同构。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum HudSlot {
    /// 顶部主状态行。
    Status,
    /// 顶部操作提示行。
    Hint,
    /// 左侧卡片标题（神名，强调色）。
    Title,
    /// 左侧卡片正文。
    Card,
    /// 右侧全队一览。
    Roster,
    /// 左下战报。
    Log,
    /// 右下「开战」按钮上的文字。
    Battle,
    /// 开战按钮上方的一行敌情。
    Enemy,
}

impl HudSlot {
    /// 变体总数。
    ///
    /// 缓存数组与 `probe_ui` 的 `Local` 都按它定长。这两个长度以前是手写的
    /// （一个 8、一个 6），于是 `probe_ui` 在 `Battle` / `Enemy` 上越界崩了一次——
    /// **同一个枚举的长度写了两遍，就一定会有一遍是旧的**。
    const COUNT: usize = 8;

    /// 全部变体，顺序即 [`Self::index`] 的返回值。
    ///
    /// 只给测试用：生产路径不需要遍历槽位，而它存在的意义是让
    /// `槽位表覆盖全部变体且下标连续` 有一份**手写清单**可以去对。
    #[cfg(test)]
    const ALL: [Self; Self::COUNT] = [
        Self::Status,
        Self::Hint,
        Self::Title,
        Self::Card,
        Self::Roster,
        Self::Log,
        Self::Battle,
        Self::Enemy,
    ];

    /// 缓存下标。顺序与 [`HudCache`] 对齐。
    fn index(self) -> usize {
        match self {
            Self::Status => 0,
            Self::Hint => 1,
            Self::Title => 2,
            Self::Card => 3,
            Self::Roster => 4,
            Self::Log => 5,
            Self::Battle => 6,
            Self::Enemy => 7,
        }
    }
}

/// 上一帧写进 UI 的文本。内容没变就不写——重写会触发整段文本重排。
#[derive(Resource, Default)]
struct HudCache([String; HudSlot::COUNT]);

/// 文本样式。字号用 `FontSize::Px`，颜色单独给 `TextColor`。
pub(crate) fn text_style(size: f32, color: Color) -> (TextFont, TextColor) {
    (
        // 必须用 `FontSource::families`（CSS 字体族列表）而不是 `with_family`：
        // 后者把整串当成**一个**族名，逗号分隔的列表会一个都匹配不上，
        // 结果是文字整块不渲染——不是缺字形，是什么都不画。
        TextFont {
            font: FontSource::families(FONT_FAMILIES),
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
    )
}

/// 一块**钉在右边**的绝对定位面板：底色 + 描边 + 圆角 + 内边距。
///
/// 为什么钉 `right` 而不是 `left`：面板宽度固定，但窗口不是——写死
/// `left: 1032` 在 1080 宽（DPI 缩放后）会直接出右边界。
/// 左边那一列已经改成 flex 竖排（见 `setup_hud`），所以这里只管右边。
fn panel_right(top: f32, width: f32, padding: f32) -> (Node, BackgroundColor, BorderColor) {
    (
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(12.0),
            top: Val::Px(top),
            width: Val::Px(width),
            padding: UiRect::all(Val::Px(padding)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(4.0),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(RADIUS)),
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(LINE),
    )
}

/// 天赋三选一的面板根节点（全屏居中容器）。
///
/// 用"常驻 + 切 `Display`"而不是"每次升级 spawn 一次"：
/// `Text` 一 spawn 就要重排版整段，而升级是密集发生的（一波可能连升两级）。
/// 常驻节点只改字符串，省掉实体增删的那一帧抖动——截图里最难看的就是那帧。
#[derive(Component)]
struct TalentRoot;

/// 面板里的正文（标题 + 已拿列表）。
#[derive(Component)]
struct TalentBody;

/// 三选一里的一行（可悬停查详情）。
#[derive(Component)]
struct TalentRow(usize);

/// 天赋行的文字。文字 `Pickable::IGNORE`，命中的是行本体。
#[derive(Component)]
struct TalentRowText(usize);

fn setup_talent_panel(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            },
            // 根节点不挡点击：面板本身挡（见子节点）。
            // 根节点铺满全屏，若它可拾取，玩家点棋盘边缘都会被它吃掉，
            // 而症状是"某些格子点不动"——极难归因。
            Pickable::IGNORE,
            TalentRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(540.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(6.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    ..default()
                },
                BackgroundColor(MODAL),
                BorderColor::all(INK_HOT),
            ))
            .with_children(|panel| {
                // 标题 + 三张可悬停的天赋行。三行各自是实体：
                // 检查面板要回答"我悬停的是哪一张天赋"，整块 Text 做不到——
                // 它只有一个实体，三行共用一个身份。
                panel.spawn((Text::new(""), text_style(13.0, INK), TalentBody));
                for i in 0..3 {
                    panel
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::all(Val::Px(3.0)),
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.10, 0.12, 0.18, 0.75)),
                            // 天赋面板里的行可拾取：悬停要看详情。
                            // 面板本身 Full-Screen 遮挡由中间那块 panel 承担，
                            // 这里只占三行，不会吃掉棋盘。
                            TalentRow(i),
                            crate::inspect::Inspectable(crate::inspect::Target::Talent(i)),
                        ))
                        .observe(crate::inspect::hover_in)
                        .observe(crate::inspect::hover_out)
                        .observe(crate::inspect::pin_click)
                        .with_children(|r| {
                            r.spawn((
                                Text::new(""),
                                text_style(12.0, INK),
                                Pickable::IGNORE,
                                TalentRowText(i),
                            ));
                        });
                }
            });
        });
}

/// 三选一挂起时收起商店与天赋册。
///
/// # 为什么必须互斥，而不是把面板挪开
///
/// 三选一面板在屏幕正中（540 宽）、商店在屏幕上方（`top: 9%`）、天赋册
/// 在正中（560 宽）——三块抢的是同一片区域。把其中一块往下挪，它仍然
/// 会与另一块相交，而"哪块在上面"取决于 spawn 顺序，那是玩家读不出来、
/// 我们也说不清的一件事。
///
/// 规则简单到可以一句话说完：**同一时刻只开一块**。
fn close_panels_for_talent(
    pilot: Res<crate::pilot::Pilot>,
    mut shop: ResMut<crate::cards::Shop>,
    mut book: Query<&mut Node, With<crate::cards::PilotBookRoot>>,
) {
    if !pilot.has_pending_talent() {
        return;
    }
    if shop.open {
        shop.open = false;
        println!("▶ 商店：收起（天赋三选一挂起）");
    }
    for mut node in &mut book {
        if node.display != Display::None {
            node.display = Display::None;
            println!("▶ 天赋册：收起（天赋三选一挂起）");
        }
    }
}

/// 有待选天赋就显示面板，选完就收起。
#[allow(clippy::type_complexity)]
fn refresh_talent_panel(
    pilot: Res<crate::pilot::Pilot>,
    data: Res<GameData>,
    mut root: Query<&mut Node, With<TalentRoot>>,
    mut body: Query<&mut Text, (With<TalentBody>, Without<TalentRowText>)>,
    mut rows: Query<(&TalentRow, &mut Node), (Without<TalentRowText>, Without<TalentRoot>)>,
    mut labels: Query<(&TalentRowText, &mut Text), (Without<TalentBody>, Without<TalentRoot>)>,
) {
    let want = if pilot.has_pending_talent() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut root {
        if node.display != want {
            node.display = want;
        }
    }
    let Some(offer) = pilot.pending_talent() else {
        return;
    };

    let mut text = format!(
        "【升级 · Lv{} · {}档】按 1 / 2 / 3 选一张 · 悬停看详情",
        offer.level,
        offer.tier.name()
    );

    // 三张卡各自的文字写进独立行节点；检查面板靠 TalentRow(i) 认身份。
    for (row, mut node) in &mut rows {
        let Some(id) = offer.ids.get(row.0) else {
            node.display = Display::None;
            continue;
        };
        node.display = Display::Flex;
        let Some(t) = data.config.pilot.talents.items.iter().find(|t| &t.id == id) else {
            continue;
        };
        // `Pending` 必须当场标出来。这张牌**留在池子里**是刻意的
        // （金档只有 2 条已实装、彩档只有「赊账」一条，滤掉会让 Lv4 只剩两行、Lv6 只剩一张），
        // 但它这一局什么都不会做——不写清楚，玩家会以为自己选了个强的。
        let mark = if t.status == tog_config::pilot::TalentStatus::Live {
            ""
        } else {
            "（未实装）"
        };
        let label = format!("{}　{}{}　— {}", row.0 + 1, t.name, mark, t.desc);
        for (slot, mut label_text) in &mut labels {
            if slot.0 == row.0 && label_text.0 != label {
                label_text.0 = label.clone();
            }
        }
    }

    if !pilot.taken.is_empty() {
        let names: Vec<&str> = pilot
            .taken
            .iter()
            .filter_map(|id| {
                data.config
                    .pilot
                    .talents
                    .items
                    .iter()
                    .find(|t| &t.id == id)
                    .map(|t| t.name.as_str())
            })
            .collect();
        text.push_str(&format!("\n已拿：{}", names.join("、")));
    }

    for mut t in &mut body {
        // 内容没变就不写：重写会触发整段文本重排，而本系统每帧都在跑。
        if t.0 != text {
            t.0 = text.clone();
        }
    }
}

/// 数字键 1/2/3 选取。
///
/// 为什么是键盘而不是三个按钮：这一版没有按钮的 hover/press 视觉，
/// 一个"看起来能点但没有反馈"的方块比一行"按 1/2/3"更让人犹豫。
/// 等有按钮样式时再把这三个按键映射到点击上即可，规则不用改。
fn pick_talent_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut pilot: ResMut<crate::pilot::Pilot>,
    data: Res<GameData>,
    mut toast: ResMut<crate::cards::Toast>,
    mut stamina: ResMut<crate::cards::Stamina>,
    mut session: ResMut<crate::run::Session>,
) {
    if !pilot.has_pending_talent() {
        return;
    }
    let pressed = keys.get_just_pressed().find_map(|k| match k {
        KeyCode::Digit1 | KeyCode::Numpad1 => Some(0),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some(1),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some(2),
        _ => None,
    });
    // 无人值守模式自动选第一张。
    //
    // 不这样做，`TOG_AUTOPLAY` / `TOG_SIM_INPUT` 会**卡死在这里**：
    // 它们在整备页自动开战，而开战被三选一锁住，于是窗口停在面板上一动不动，
    // 看起来像"游戏挂了"。这条只影响自动化开关，正常玩仍然要按键。
    let idx = match pressed {
        Some(i) => i,
        None if auto_talent() => 0,
        None => return,
    };
    let Some((cfg, tier)) = pilot.pick_talent(idx, &data.config) else {
        return;
    };
    // 即时效果（赊账这类）：在**选牌这一帧**结算一次。
    //
    // 它不走 `TalentBonus`——那本账记的是"本局持续修正"，消费点是每帧
    // 或每次结算。把它混进去，任何一个按帧读账的地方都会变成每帧 +20 体力。
    // 这里也必须是唯一入口：如果只在界面里加、不在规则层留函数，
    // 测试就只能靠点键盘，而那种测试没人会写。
    let instant = crate::pilot::apply_instant(cfg.effect, &mut stamina, &mut session.run);
    // 实装与否是卡面上的一个字段，不是两份真值：`live` 只在这里读一次。
    if cfg.status == tog_config::pilot::TalentStatus::Live {
        toast.show(match instant.as_deref() {
            Some(line) => format!("天赋 · {}：{line}", cfg.name),
            None => format!("天赋 · {}（{}档）：{}", cfg.name, tier.name(), cfg.desc),
        });
    } else {
        toast.warn(format!(
            "{}：{}档天赋还没实装，本局不生效",
            cfg.name,
            tier.name()
        ));
    }
    println!(
        "天赋：拿到「{}」（{}档·{}）{}· 已拿 {} 张",
        cfg.name,
        tier.name(),
        cfg.id,
        instant.map_or(String::new(), |s| format!("· {s}")),
        pilot.taken.len()
    );
}

/// 无人值守模式：自动选天赋。
///
/// 判据在 `flags.rs` 里，因为它一次读三个环境变量，而本函数挂在每帧都会跑的
/// 系统上（有待选时每帧调一次）。
fn auto_talent() -> bool {
    crate::flags::get().auto_talent
}

/// Roadmap 上的一个节点。坐标是 `(幕, 位次)`——不是数组下标：
/// 下标会在配置改了幕内位数之后集体错位，而 `(幕, 位次)` 不会。
#[derive(Component)]
struct RoadmapDot {
    act: u8,
    slot: u8,
}

/// Roadmap 上方那一句进度（`第 3/15 站 · 幕一`）。
#[derive(Component)]
struct RoadmapSummary;

/// 一个位次在 Roadmap 上的三种状态。
#[derive(Debug, Clone, PartialEq, Eq)]
enum StopState {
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
fn stop_state(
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
fn room_color(kind: &str) -> Color {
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
fn refresh_roadmap(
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

fn setup_hud(mut commands: Commands, data: Res<crate::data::GameData>) {
    // ── 顶栏：左标题+状态，右整局 Roadmap ──
    //
    // # 为什么 Roadmap 放在顶栏**里面**，而不是顶栏下面再挂一条
    //
    // 相机是按"上边不出 HUD（y ≥ 76）"反解出来的，顶栏每高一像素就从棋盘
    // 吃掉一像素。做成顶栏右侧的第二栏，高度由左边的两行文字撑定（约 44px），
    // Roadmap 只是填满右边那块本来就空着的地方——**零成本**。
    // 真挂一条独立横条的话，`PANEL_TOP`、左侧两列、属性面板行数全都要跟着挪，
    // 而它们各自都有"再挪就压到别的东西"的边界。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                // 顶栏左右都钉住：宽度交给布局算，窗口多宽它就多宽。
                right: Val::Px(12.0),
                top: Val::Px(10.0),
                padding: UiRect::new(Val::Px(12.0), Val::Px(12.0), Val::Px(7.0), Val::Px(7.0)),
                flex_direction: FlexDirection::Row,
                // 两端对齐：左边标题贴左缘，Roadmap 贴右缘。
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: Val::Px(16.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(LINE),
            Pickable::IGNORE,
        ))
        .with_children(|bar| {
            bar.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..default()
            })
            .with_children(|c| {
                c.spawn((Text::new("水浒108"), text_style(14.0, INK), HudSlot::Status));
                c.spawn((Text::new(""), text_style(11.5, INK_DIM), HudSlot::Hint));
            });

            // ── Roadmap：三幕 × 五节点 ──
            //
            // 三幕十五站全部**启动时建满**，之后只改颜色与一句话。
            // 动态增删节点会在鼠标正好停在上面时销毁重建实体——症状是
            // "地图闪一下又弹回"，且没有任何报错（装备行那次已经踩过）。
            bar.spawn(Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd,
                row_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|c| {
                c.spawn((
                    Text::new(""),
                    text_style(10.0, INK_DIM),
                    Pickable::IGNORE,
                    RoadmapSummary,
                ));
                c.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(12.0),
                    ..default()
                })
                .with_children(|row| {
                    for act in &data.config.rooms.acts {
                        row.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(3.0),
                            ..default()
                        })
                        .with_children(|group| {
                            group.spawn((
                                Text::new(crate::route::act_name(act.act)),
                                text_style(9.0, INK_DIM),
                                Pickable::IGNORE,
                            ));
                            for slot in 1..=data.config.slots_of(act.act).max(1) {
                                group.spawn((
                                    Node {
                                        width: Val::Px(7.0),
                                        height: Val::Px(7.0),
                                        border: UiRect::all(Val::Px(1.0)),
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::NONE),
                                    BorderColor::all(LINE),
                                    Pickable::IGNORE,
                                    RoadmapDot { act: act.act, slot },
                                ));
                            }
                        });
                    }
                });
            });
        });

    // ── 左侧：一列两块（选中详情 / 战报）──
    //
    // **两块必须在同一列里自然排下去，不能各自写死 `top`。**
    // 曾经的写法是详情 `top: 66`、战报 `top: 228`，而详情的高度由文字撑开：
    // 一尊 999 级的神能写到近 200px，底边压到 265——比战报的 228 还低。
    // 后 spawn 的战报于是**盖住了详情的最后一行**（面板底色 0.78 不透明，
    // 看起来就像"文字画到面板外面去了"）。
    //
    // 换成 flex 列之后，位置由内容决定，谁长谁短都不会互相压。
    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(12.0),
            top: Val::Px(66.0),
            width: Val::Px(236.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(8.0),
            ..default()
        })
        .with_children(|col| {
            col.spawn((
                Node {
                    padding: UiRect::all(Val::Px(12.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(LINE),
                Pickable::IGNORE,
            ))
            .with_children(|card| {
                card.spawn((Text::new("整备"), text_style(15.0, INK_HOT), HudSlot::Title));
                card.spawn((Text::new(""), text_style(12.5, INK), HudSlot::Card));
            });

            // 战报：`min_height` 让"还没有交战记录"时也是一块完整的板，
            // 否则开局它会缩成一条细线，看起来像没画完。
            col.spawn((
                Node {
                    min_height: Val::Px(72.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(LINE),
                Pickable::IGNORE,
            ))
            .with_children(|log| {
                log.spawn((Text::new("战报"), text_style(11.5, INK_DIM), HudSlot::Log));
            });
        });

    // ── 右侧：全队一览（参考图同侧，靠近棋盘右缘）──
    commands
        .spawn(panel_right(66.0, 236.0, 12.0))
        .with_children(|list| {
            list.spawn((Text::new("全队"), text_style(12.5, INK), HudSlot::Roster));
        });

    // ── 开战按钮：右下、商店按钮上方 ──
    //
    // 为什么需要一个按钮：整备阶段唯一"必须做"的动作就是开战，而它原来只绑了
    // 空格键。一个只有键盘入口的界面，第一次见到的人会以为"卡住了"——
    // 尤其开局是空棋盘，画面上本来就没有任何可以点的东西。
    //
    // 标签里写阵位数（`开战 · 2/3`）：起手空盘时，玩家需要一个数字告诉他
    // "还差几个人"，而这个数字比一句提示更早被看见。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(126.0),
                width: Val::Px(150.0),
                height: Val::Px(40.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.11, 0.09, 0.05, 0.92)),
            BorderColor::all(INK_HOT),
            // 不必挂 `Pickable`：没有该组件的 UI 节点默认就接收事件并阻挡下层。
            // 真正要显式挂的是**文字**上的 `Pickable::IGNORE`——不挂它，
            // 鼠标停在字上时命中的是文字而不是按钮本体。
            BattleButton,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new("开战"),
                text_style(17.0, INK_HOT),
                // 文字退出去：命中的应当是**按钮本体**。
                // 不退出的话指针下压着的是文字，点击靠冒泡照样能到按钮上，
                // 但"我停的是不是那个按钮"就无从核对——工具与人都需要一个确定的答案。
                Pickable::IGNORE,
                HudSlot::Battle,
            ));
        })
        .observe(click_battle);

    // ── 敌情：开战按钮正上方 ──
    //
    // 放在按钮上方而不是左侧面板：**做决定的那一刻**才需要这个数。
    // 左侧那块是"我有什么"，这里是"它有多强"；两者隔着一整个画面时，
    // 玩家得来回看，而看第二眼的时候还得记住第一眼的数字——
    // 那正是"布阵靠猜"的来源。
    //
    // 标签写"敌 / 我"而不是"敌方战力 / 我方战力"：这两个数只用来做比值，
    // 名字越长，越容易被当成两个独立的成绩去比较。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                // 让开属性面板：它右缘 12、宽 `PANEL_W`，再留 12 的间隔。
                //
                // 原来这里是 12（与属性面板同一列）。两块同时出现时——
                // 钉住一尊英雄就会——"相克 金×15%"直接叠在属性正文上，
                // 而这两个数恰好是布阵时要放在一起看的。
                right: Val::Px(crate::inspect::PANEL_W + 24.0),
                bottom: Val::Px(172.0),
                width: Val::Px(150.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new(""),
                text_style(11.0, INK_DIM),
                Pickable::IGNORE,
                HudSlot::Enemy,
            ));
        });

    commands.insert_resource(HudCache::default());
}

/// 点「开战」：与空格走同一条状态切换。
///
/// 空阵容在这里就挡掉，而不是让它进 `begin_battle` 再被推回来——
/// 那条路会先切状态、再切回来，画面上是一帧战斗背景的闪烁，
/// 玩家读到的却是"我点了开战，然后什么都没发生"。
fn click_battle(
    _: On<PointerClick>,
    state: Res<State<AppState>>,
    roster: Res<Roster>,
    mut toast: ResMut<crate::cards::Toast>,
    mut next: ResMut<NextState<AppState>>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    if roster.gods.is_empty() {
        toast.warn("先把手里的人打到场上：点手牌，再点己方格");
        return;
    }
    next.set(AppState::Battle);
}

/// HUD 什么时候需要重画。
///
/// # 为什么不能"有变化才跑"
///
/// `refresh_hud` 每帧要拼 8 段字符串（全队名单里每尊还要 `pad_display` 一次），
/// 而缓存只挡住了**写入** `Text`、没挡住**构造**。`Ready` 是玩家停留最久的
/// 状态，空闲时这份构造每秒白跑 60 遍——而它换来的只是"跟上一帧比一次字符串"。
///
/// # 交战中为什么必须每帧跑
///
/// 状态行里挂着 `elapsed` 与血线百分比，这两个数每帧都在变。
/// 判据放在这里而不是拆成六个 `run_if`：条件只有一个入口，
/// 漏判的后果是"HUD 卡住不动"，而漏判一处的地方只有一个。
// 8 个形参：每一个都是"重画依赖的资源"，收进 `SystemParam` 只是把同样 8 行
// 挪到别处，还多一层要跟着资源列表维护的样板。而这里的形参**就是**判据本身。
#[allow(clippy::too_many_arguments)]
fn hud_dirty(
    state: Res<State<AppState>>,
    phase: Option<Res<State<TurnPhase>>>,
    roster: Res<Roster>,
    log: Res<BattleLog>,
    gear: Option<Res<GearPool>>,
    forge: Option<Res<crate::forge::Forge>>,
    session: Option<Res<BattleSession>>,
    run: Option<Res<crate::run::Session>>,
) -> bool {
    if *state.get() == AppState::Battle {
        return true;
    }
    // 进出战斗时 `BattleSession` 会被插入/移除，而那一刻状态一定也变了，
    // 所以不必单独记"这个资源刚才在不在"。
    state.is_changed()
        || phase.as_ref().is_some_and(|p| p.is_changed())
        || roster.is_changed()
        || log.is_changed()
        || gear.as_ref().is_some_and(|g| g.is_changed())
        || forge.as_ref().is_some_and(|f| f.is_changed())
        || session.as_ref().is_some_and(|s| s.is_changed())
        || run.as_ref().is_some_and(|r| r.is_changed())
}

/// 每帧重建六个格子的文本，内容没变就不写。
///
/// 为什么不拆成六个只在"数据变了"时才跑的系统：Bevy 的 `is_changed` 会在
/// `ResMut` 被借用时置位，而"选中变化""日志追加""状态切换"的触发源分散在三个模块里，
/// 与其维护六条脆弱的 run condition，不如比一次字符串——一帧六次比较，
/// 比一次文本重排便宜得多。
fn refresh_hud(
    world: HudWorld,
    mut cache: ResMut<HudCache>,
    mut texts: Query<(&HudSlot, &mut Text)>,
) {
    // 拆开只读包：字段名与原来的局部名对齐（`battle` / `run` 两个字段
    // 在这里叫 `session` / `run_session`，因为正文里的 "session" 历来指当前这一场）。
    let HudWorld {
        data,
        roster,
        gear,
        forge,
        log,
        state,
        phase,
        battle: session,
        run: run_session,
        enemy_preview,
        route,
    } = world;
    let rules = &data.rules;

    // ① 顶栏主行：阶段 + 当前战况
    let stage = match state.get() {
        // 菜单全屏盖住 HUD，玩家看不到这几行——但 `probe_ui` 与截图会读，
        // 所以给一个诚实的值，而不是让它显示上一帧的"整备"。
        AppState::Menu => "未开局",
        AppState::Intro => "序章",
        AppState::Ready => "整备",
        AppState::Battle => match phase.as_ref().map(|p| *p.get()) {
            Some(TurnPhase::Intro) => "交战 · 布阵",
            Some(TurnPhase::Running) => "交战",
            _ => "交战 · 结算",
        },
        AppState::Reward => "战后",
        AppState::Map => "地图",
        AppState::RunOver => "一局结束",
    };
    let mut status = format!("【{stage}】");
    // 进度行放在最前：它是玩家唯一能确认"这一局走到哪了"的地方。
    // 没有它，第 3 波和第 7 波在画面上完全一样——而这正是这一个版本
    // 最需要被看见的差别。
    if let Some(run) = run_session.as_ref() {
        // 进度读 `route::progress_label`，**不读** `Session` 里那份：
        // 一局的形状现在由玩家选（`route`），而 `Session::plan` 只是
        // 默认路线。两套口径并存的症状是"地图上位次 4、HUD 第 9 波"，
        // 而两个数各自都对——只是属于两条不同的路。
        status.push_str(&format!(
            "   {}   香火 {}   全队 +{} 级",
            crate::route::progress_label(run, &route),
            run.run.faith(),
            run.run.level()
        ));
        // 棋手血：这一局**唯一的止步判据**（神火只是重打的折扣）。
        //
        // 只在开了血量（`life_max > 0`）时显示：没开的话那个 0/0 会让玩家
        // 以为自己已经死了，而实际上这一局按旧口径在跑。
        if run.run.life_max() > 0 {
            status.push_str(&format!("   血 {}/{}", run.run.life(), run.run.life_max()));
        }
        // 神火只有"还剩几点"这一个事实，但它是**这局唯一的容错预算**：
        // 不显示的话，玩家在第 3 次输掉时才发现"原来已经没得退了"，
        // 而那时候他前面每一次失败都可以更谨慎地花。
        //
        // 圈数取 `flame_max()`（上限）而不是起手值：`flame.initial = 3`、上限 5 时
        // 开局画 `●●●○○`——那两个空心圈就是"还能再添两点"。
        // 画 3 个圈的话，添薪成功那一刻会凭空多出两个圈，看起来像 bug 而不像奖励。
        let left = run.run.flame();
        let max = run.run.flame_max();
        if max > 0 {
            let marks: String = (0..max).map(|i| if i < left { "●" } else { "○" }).collect();
            status.push_str(&format!("   神火 {marks}"));
        }
        // 薪火：神火的**收入端**。
        //
        // 只在"能添薪"（上限比起手高）时才显示——不显示一种永远用不上的资源，
        // 比显示了让玩家去攒它更好。攒够时多写一句"按 H 添薪"：
        // 这个按键没有任何卡面或按钮提示它存在，而"攒满了却不知道能按"，
        // 会让整套机制在玩家眼里等于不存在。
        let flame_cfg = &data.config.rooms.flame;
        if flame_cfg.ember_per_ignite > 0 && flame_cfg.cap() > flame_cfg.initial {
            let ember = run.run.ember();
            let need = flame_cfg.ember_per_ignite;
            let mut line = format!("   薪火 {ember}/{need}");
            if ember >= need {
                // 火满时添薪只剩"折香火"这一支。把按键写在它旁边，
                // 而不是让玩家按下去才发现火满——那是一句迟到的解释。
                line.push_str(if run.run.flame() >= run.run.flame_max() {
                    " · H 折香火"
                } else {
                    " · H 添薪"
                });
            }
            // 助燃的提示只在**按了真会成**时出现：薪火够、场上有核心、
            // 这一房还没烧过。三个条件缺一个，按下去就是一条失败提示，
            // 而玩家会把它读成"这个键坏了"。
            let room = run.run.current().map(|w| w.room);
            let core = roster.gods.iter().any(|g| g.is_core);
            let fresh = room.is_none_or(|r| !forge.burned(r));
            if flame_cfg.ember_per_burn > 0 && ember >= flame_cfg.ember_per_burn && core && fresh {
                line.push_str(" · J 助燃");
            }
            status.push_str(&line);
        }
    }
    // 合成契约：攒到第几次。
    //
    // 没有这一行，玩家只能靠"手牌栏突然多了一张锦囊"才知道这条规矩，
    // 而那时他已经错过两次合成——第三次才看见，等于第一次是白合的。
    // 与薪火行同级而不是塞进提示行：它和薪火一样，是**可以被攒起来的资源**。
    let pact_need = data.config.shop.pools.pact_need;
    if pact_need > 0 {
        let pact = roster.book.pact();
        // 满了就写"下一张合成即得"，比写 `3/3` 更有下一步感。
        let tail = if pact + 1 >= pact_need {
            " · 再合 1 次得锦囊"
        } else {
            ""
        };
        status.push_str(&format!("   合成 {pact}/{pact_need}{tail}"));
    }
    if let Some(s) = &session {
        status.push_str(&format!(
            "   敌 {:.0}   我方 {:.0}   {:.1}s   血线 {:.0}%",
            s.enemy_pv,
            s.player_pv,
            s.battle.elapsed,
            s.battle.hp_ratio(Side::Player) * 100.0
        ));
    } else {
        status.push_str(&format!("   {} 胜 / {} 场", log.wins, log.fights));
    }

    // 布阵是这一版的主交互，放在提示行最前——玩家第一次打开游戏时，
    // "怎么让手里那张牌上场"是唯一会卡住他的问题。
    //
    // 分阶段给提示：交战中还挂着"点击布阵"，玩家会以为战斗里也能补人。
    let hint = match state.get() {
        // 空串而不是"点新游戏"：那句话说在菜单上，菜单自己有按钮。
        AppState::Menu => String::new(),
        // 序章自己的面板会写"按任意键"：这里重复一遍就变成两处真值，
        // 改一处漏一处。HUD 在片头期间被全屏面板盖住，本来也看不见。
        AppState::Intro => String::new(),
        // 空棋盘是第一分钟唯一会卡住人的状态，提示必须回答"下一步点哪里"，
        // 而不是先罗列全部按键。
        AppState::Ready if roster.gods.is_empty() => format!(
            "棋盘是空的 · 点下方手牌 → 再点己方格布阵（{} 个阵位）",
            roster.capacity
        ),
        AppState::Ready => format!(
            "点手牌 → 点己方格布阵 · 双击同名卡合成 · B 商店 · 空格/开战 开打（{}/{}）",
            roster.gods.len(),
            roster.capacity
        ),
        AppState::Battle => "交战中 · 空格 继续".to_string(),
        // 本房还有波就接着打，本房打完才上地图——与 `state::after_reward`
        // 同一条判据。这里只是把它说出来，判据不在 UI 里。
        AppState::Reward
            if run_session
                .as_ref()
                .is_some_and(|s| s.run.current().is_some()) =>
        {
            "空格 → 本房下一波".to_string()
        }
        AppState::Reward => "空格 → 地图，选下一条路".to_string(),
        // 地图的按键提示归地图面板自己写（`route::refresh_map`）：
        // 那个面板知道这一位有几条路，这里只知道"现在是地图"。
        AppState::Map => String::new(),
        AppState::RunOver => "这一局结束 · R 重开".to_string(),
    };

    // ② 选中卡片：标题单独上强调色
    let (title, card) = roster.gods.get(roster.selected).map_or_else(
        || {
            (
                "（空阵容）".to_string(),
                "点击手牌，再点己方格布阵".to_string(),
            )
        },
        |g| {
            (
                format!("{}（{}系）", g.name, g.pantheon.name),
                god_card(g, rules),
            )
        },
    );

    // ③ 全队
    //
    // 装备名跟着神名一起列，每神一行。**不另开一块"装备区"**：
    // 装备的价值是"这尊神变强了多少"，脱离神去单独看一张装备表，
    // 玩家就得自己在脑子里做一次配对——而配对正是他刚才做的决定。
    //
    // 铸造台那一行放在最前：它回答"我现在能做什么"，而全队名单回答
    // "我现在有什么"。玩家在整备页的下一步动作（按 F 铸、按 T 升、
    // 按 G 穿）全都由这一行决定；没有它，F/T/G 三个键只能靠猜。
    let mut team = format!(
        "铸造台 {}（拥有 {} 件 · 上身 {} PV）\n全队 {}/{}\n",
        forge.label(&data),
        gear.owned_count(),
        gear.pv_total(&data.config.equipment.pv_by_tier),
        roster.gods.len(),
        roster.capacity
    );
    for (i, g) in roster.gods.iter().enumerate() {
        // 用 ASCII 的 `>` 而不是 `▶`：后者会被系统按彩色 emoji 渲染，在深色面板上很刺眼。
        let mark = if i == roster.selected { ">" } else { " " };
        team.push_str(&format!(
            "{mark} {} Lv{:<3} ×{:<5.2} {}\n",
            pad_display(&g.name, 7),
            g.level,
            rules.level.mult(g.level),
            rules.grades.name(g.level)
        ));
        let worn = gear.describe(g.id);
        if worn != "—" {
            team.push_str(&format!("    └ {worn}\n"));
        }
    }

    // ④ 战报
    let mut lines = String::new();
    if log.lines.is_empty() {
        lines.push_str("（还没有交战记录）");
    } else {
        // 战报按**视觉行数**截断，不按条目数。
        //
        // `BattleLog::CAP` 限的是条目（9 条），但一条战报能折成三行
        // （"…最重一击 301 打在单位 102" 这类），九条最长能折出二十多行。
        // 面板是从 `top: 228` 往下长的绝对定位节点，长出去就把最后一行
        // 切成一半——**半行字比没有字更难看**，而且它看起来像渲染坏了。
        //
        // 代价是"最旧的几条在地板上看不到"，这没关系：它们本来就会被
        // `CAP` 丢掉，且玩家看战报永远从最新一条往下读。
        let mut used = 0;
        let mut shown: Vec<&str> = Vec::new();
        for l in &log.lines {
            let n = visual_lines(l);
            // 留一行给"还有 N 条"那句，否则截断本身又会顶出去。
            if used + n > LOG_VISUAL_LINES - 1 && !shown.is_empty() {
                break;
            }
            used += n;
            shown.push(l);
        }
        let folded = log.lines.len() - shown.len();
        lines.push_str(&shown.join("\n"));
        if folded > 0 {
            lines.push_str(&format!("\n… 还有 {folded} 条更早的"));
        }
    }

    // ⑤ 开战按钮：只写"现在点它会怎样"，不写解释。
    //    空阵容的提示在点击时给（那时玩家才需要被教），按钮上只保留事实。
    let battle = match state.get() {
        AppState::Menu => "未开局".to_string(),
        AppState::Intro => "序章".to_string(),
        AppState::Ready if roster.gods.is_empty() => "开战 · 空阵容".to_string(),
        AppState::Ready => format!("开战 · {}/{}", roster.gods.len(), roster.capacity),
        AppState::Battle => "交战中…".to_string(),
        AppState::Reward => "战后 · 空格继续".to_string(),
        // 地图上那个按钮不是"开战"，是"选路"——写"开战"会让玩家以为
        // 地图上的两条路只是换个地方打同一场仗。
        AppState::Map => "选路 …".to_string(),
        AppState::RunOver => "一局结束".to_string(),
    };

    // ⑥ 敌情。
    //
    // 只在整备阶段显示：交战里顶栏已经有实时的"敌 / 我方 / 血线"，
    // 再挂一块预估就是同一件事说两遍，而且两处的数会不一致
    // （预估按开战前的布阵算，交战中有人倒下它就不该再变）。
    //
    // 已结束的局显示空串而不是留着最后一个数：一局打完还挂着"劣势"，
    // 玩家会以为下一局还是这个敌人。
    let enemy = match (state.get(), run_session.as_deref()) {
        (AppState::Ready, Some(s)) => {
            s.enemy_preview(&roster, rules, &data.config)
                .map_or_else(String::new, |p| {
                    // 四行封顶：敌/我 → 三档 → 羁绊 → 相克。
                    //
                    // 羁绊必须显示出来，否则"凑三尊同一行 +6%"是玩家永远发现不了的规则——
                    // 而它正是这一版给"要不要买第二尊金系"这个决策唯一的正反馈。
                    // 相克同理：它是 ±15% 的乘区，但在战斗里只表现为血条快慢，
                    // 面板不写，玩家只能靠猜。
                    //
                    // 后两行没有内容时都留空串，不写"无羁绊"/"无相克"：
                    // 常驻面板上写着"无"，玩家会以为那是一个坏掉的开关。
                    let mut t = format!("{}\n{}", p.label(), p.verdict.name());
                    if !p.resonance.is_empty() {
                        t.push('\n');
                        t.push_str(&p.resonance);
                    }
                    if !p.counter.is_empty() {
                        t.push('\n');
                        t.push_str(&p.counter);
                    }
                    // 具名阵容：这三个名字就是棋盘上悬浮可查的三尊。
                    // 不写"敌兵 1/2/3"——玩家要能对着名字规划站位与相克。
                    //
                    // `★` 只标**合成觉醒**（`awake_from_merge`），不标 BOSS：
                    // BOSS 的金身是这一房的身份，不影响属性；合成来的金身
                    // 真的乘了 `awake_pv_mult`。两者混成一个星号，玩家会以为
                    // "打 BOSS 那一波敌人更硬"，而它其实只是换了个名字。
                    if !enemy_preview.units.is_empty() {
                        let lineup = enemy_preview
                            .units
                            .iter()
                            .map(|u| {
                                let star = if u.awake_from_merge { "★" } else { "" };
                                let merge = if u.merges > 0 {
                                    format!(" 合{}", u.merges)
                                } else {
                                    String::new()
                                };
                                format!("{}{star} Lv{}{merge}", u.name, u.level)
                            })
                            .collect::<Vec<_>>()
                            .join(" · ");
                        t.push('\n');
                        t.push_str(&lineup);
                    }
                    // 敌方棋手必须露脸：只报"敌 300"而不报他几级、出了什么牌，
                    // 玩家会把 AI 的成长读成"关卡暗改数值"。这两行是明账。
                    //
                    // 摘要里带"已买 N 体力 · 合成 N 次"：对面和玩家用的是
                    // 同一套经验系统，玩家该能看见它也在攒、也在合。
                    t.push('\n');
                    t.push_str(&format!(
                        "敌棋手 {} +{}% · {}",
                        enemy_preview.ai_summary,
                        enemy_preview.ai_power_pct,
                        crate::enemy_ai::situation_name(enemy_preview.ai_situation)
                    ));
                    if !enemy_preview.ai_cards.is_empty() {
                        t.push('\n');
                        t.push_str(&format!("敌牌 {}", enemy_preview.ai_cards.join("·")));
                    }
                    t
                })
        }
        _ => String::new(),
    };

    let fresh = [status, hint, title, card, team, lines, battle, enemy];
    for (slot, mut text) in &mut texts {
        let i = slot.index();
        if cache.0[i] == fresh[i] {
            continue;
        }
        // 两份数据一次拷贝：`text.0` 需要的是自己的一份 `String`，
        // 缓存需要的也是。原先 `fresh[i].clone()` 多分配了一次，
        // 而 `clone_from` 会复用已有缓冲——这里已经是热路径了。
        cache.0[i].clone_from(&fresh[i]);
        text.0.clone_from(&cache.0[i]);
    }
}

/// 按**显示宽度**补空格，而不是按字符数。
///
/// `format!("{:<7}")` 数的是 `char`，但界面上一个汉字占两列——
/// 于是"关胜"（2 字 4 列）会被补成 7 列、"呼延灼"（3 字 6 列）补一格，
/// 名单就成锯齿。这里按 2 列/汉字算，超出宽度则不截断（宁可挤，不要吃掉名字）。
fn pad_display(s: &str, width: usize) -> String {
    let used: usize = s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    if used >= width {
        return s.to_string();
    }
    let mut out = String::from(s);
    out.push_str(&" ".repeat(width - used));
    out
}

/// 选中神祇的详情卡。数字与档位名全部来自配置，这里只排版。
///
/// # 装备那一块搬走了（2026-12-08）
///
/// 这张卡原来有一行「装备 2 / 破军（战士件·适配）/ …」。现在装备槽是
/// 紧挨着这张卡右边的一块浮层（`inspect::GearDockRoot`）：那里能点、能拖、
/// 能双击卸下，而这里只能读。同一份信息写两遍，读的那份会让人以为
/// 它也能点。
///
/// 顺带把这张卡压矮了约 50px——它和战报在同一列里，卡片一高，
/// 战报就被顶到棋盘下缘。
fn god_card(g: &GodEntry, rules: &Rules) -> String {
    let next = rules
        .grades
        .tiers()
        .iter()
        .map(|t| t.level)
        .find(|&lv| lv > g.level);
    let to_next = next.map_or_else(
        || "已至上限".to_string(),
        |lv| format!("距下一质变还差 {} 级", lv - g.level),
    );
    format!(
        "等级    {}\n原型    {}\n质变    {}\n倍率    ×{:.2}\n词条槽  {}\n阵位    {} 排 {} 列\n\n{}",
        g.level,
        g.proto.name(),
        rules.grades.name(g.level),
        rules.level.mult(g.level),
        rules.grades.tag_slots(g.level),
        g.row + 1,
        g.col + 1,
        to_next
    )
}

/// 一条战报会折成几行。
///
/// 不接 Bevy 的文本布局来问"实际行数"——那要等排版结果回读，而这里每帧都在拼字符串。
/// 用一个显式的估算：面板宽 236 − 左右内边距 20 = **216px** 可用，
/// 字号 11.5px，于是每行约 `216 / (11.5 × 1.05) ≈ 18` 个"全角字宽"。
/// 中文按 1 个全角、ASCII 按 0.55 个（数字与冒号的实测宽度）。
/// 估偏一行无害（少显示一条），估少一行才是那个"半行字"。
fn visual_lines(s: &str) -> usize {
    /// 面板里一行能放下的全角字宽数。取整后偏保守。
    const PER_LINE: f32 = 18.0;
    let mut width = 0.0_f32;
    let mut lines = 1;
    for c in s.chars() {
        if c == '\n' {
            lines += 1;
            width = 0.0;
            continue;
        }
        let w = if c.is_ascii() { 0.55 } else { 1.0 };
        if width + w > PER_LINE {
            lines += 1;
            width = w;
        } else {
            width += w;
        }
    }
    lines
}

/// 战报最多占几行（含"还有 N 条"那句）。
///
/// 由几何推出来，不是试出来的：面板顶在 `top: 228`，720 高的窗口下
/// 留 40px 底部余量 → 452px 可用；行高 = 11.5 × 1.15 ≈ 13.2 → 34 行。
/// 取 22 是留足余量的结果：菜单缩放、系统字体回退都可能把行高抬到 1.4 倍。
const LOG_VISUAL_LINES: usize = 22;

/// 布局探针：`TOG_UI_DEBUG` 存在时，把每个文字块的"盒子高 vs 文字实际高"打出来。
///
/// 存在理由很具体：`Node` 的自动高度与文字的排版高度对不上时，字会**溢出面板**
/// （上方溢一点、下方也溢一点，看起来像"文字画在面板外面"）。
/// 这类偏差靠截图只能估，靠数字才能定方案——所以让它能被量。
fn probe_ui(
    q: Query<(&HudSlot, &ComputedNode, &TextLayoutInfo)>,
    mut last: Local<[Option<(f32, f32)>; HudSlot::COUNT]>,
) {
    if !crate::flags::get().ui_debug {
        return;
    }
    for (slot, node, layout) in &q {
        let now = (node.size().y, layout.size.y);
        let i = slot.index();
        if last[i] == Some(now) {
            continue;
        }
        last[i] = Some(now);
        println!(
            "▶ UI {:?}: 盒子高 {:.1} / 文字高 {:.1}（{} 行）",
            slot,
            now.0,
            now.1,
            layout.glyphs.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ALL` 必须覆盖全部变体，且顺序与 `index()` 一致。
    ///
    /// 这条钉的是一个真实崩过的位置：`probe_ui` 的 `Local` 数组长度写的是 6，
    /// 而 `HudSlot` 有 8 个变体——`Battle` / `Enemy` 一进来就
    /// `index out of bounds`。长度现在从 `COUNT` 推出来，这段断言负责保证
    /// `COUNT` 本身没有跟着变体数脱节。
    #[test]
    fn 槽位表覆盖全部变体且下标连续() {
        assert_eq!(
            HudSlot::ALL.len(),
            HudSlot::COUNT,
            "COUNT 与 ALL 长度不一致"
        );
        for (i, slot) in HudSlot::ALL.iter().enumerate() {
            assert_eq!(slot.index(), i, "{slot:?} 的 index 与 ALL 的顺序不一致");
        }
        // 八个槽位都要有独立的缓存格：`HudCache` 与 `probe_ui` 都按 COUNT 定长。
        let mut seen = [false; HudSlot::COUNT];
        for slot in HudSlot::ALL {
            assert!(!seen[slot.index()], "{slot:?} 的下标重复");
            seen[slot.index()] = true;
        }
    }
}
