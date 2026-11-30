//! HUD：把规则层的数字搬上屏幕。
//!
//! # 为什么先做文字 HUD
//! `docs/13 I5` 记的是"等级、倍率、档位只打到控制台"。控制台的问题不是不好看，
//! 是**没法在同一个画面里对照**：想比较两尊神的倍率，要在滚动的日志里上下翻。
//! 文字 HUD 把"当前选中 / 全队 / 战报"三块固定在一屏上，这一步就够验证"数值可读"了。
//!
//! 图标、血条、动画都留到美术阶段——它们解决的是"好看"，不是"读得懂"。
//!
//! # 字体
//! Bevy 0.20 的文字走 Parley，`TextFont::font` 可以是**字体族名**而不是资源句柄。
//! 所以中文不需要往仓库里塞字体文件：直接点名系统字体，由 Parley 的字体数据库解析。
//! 没装任何一款的机器会回落到 `sans-serif`，此时中文会缺字形——这是可接受的降级。

use bevy::prelude::*;
use tog_core::Rules;
use tog_core::combat::Side;

use crate::board::{GodEntry, Roster};
use crate::data::GameData;
use crate::state::{AppState, BattleLog, BattleSession, TurnPhase};

/// 中文字体族回退链。前两款 Windows 自带，后两款覆盖 macOS / Linux 常见发行版。
const FONT_FAMILIES: &str = "Microsoft YaHei, SimHei, PingFang SC, Noto Sans CJK SC, sans-serif";

/// 面板底色。半透明深色：既压住 3D 背景的辉光，又不至于把棋盘全挡住。
const PANEL: Color = Color::srgba(0.03, 0.04, 0.07, 0.78);

/// 正文色。
const INK: Color = Color::srgb(0.86, 0.88, 0.93);

/// 次要信息色。
const INK_DIM: Color = Color::srgb(0.55, 0.60, 0.70);

/// 强调色（选中的神名）。
const INK_HOT: Color = Color::srgb(1.00, 0.82, 0.42);

/// HUD 插件。
pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup_hud)
            .add_systems(Update, refresh_hud);
    }
}

/// HUD 的五个文本格子。
///
/// 用一个枚举而不是五个 `#[derive(Component)]` 标记：Bevy 要求同帧写入的多个
/// `Query<&mut Text>` 在类型上互斥（否则没法证明不冲突），五个标记就要写五条
/// `Without<…>` 链。枚举 + 单查询没有这个问题，也和 `board.rs` 的 `GodPart` 同构。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum HudSlot {
    /// 顶部状态条。
    Status,
    /// 左侧卡片标题（神名，强调色）。
    Title,
    /// 左侧卡片正文。
    Card,
    /// 右侧全队一览。
    Roster,
    /// 底部战报。
    Log,
}

impl HudSlot {
    /// 缓存下标。顺序固定为 状态 / 标题 / 正文 / 名单 / 战报，与 [`HudCache`] 对齐。
    fn index(self) -> usize {
        match self {
            Self::Status => 0,
            Self::Title => 1,
            Self::Card => 2,
            Self::Roster => 3,
            Self::Log => 4,
        }
    }
}

/// 上一帧写进 UI 的文本。内容没变就不写——重写会触发整段文本重排。
#[derive(Resource, Default)]
struct HudCache([String; 5]);

fn text_style(size: f32, color: Color) -> (TextFont, TextColor) {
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

/// 一个带底色的面板节点。三个面板的边框/内边距走同一份默认值，改起来只改一处。
fn panel(width: Option<f32>) -> (Node, BackgroundColor) {
    (
        Node {
            width: width.map_or(Val::Percent(100.0), Val::Px),
            padding: UiRect::all(Val::Px(12.0)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(6.0),
            ..default()
        },
        BackgroundColor(PANEL),
    )
}

fn setup_hud(mut commands: Commands) {
    // 根节点铺满窗口、不吃输入。`Pickable::IGNORE` 让 UI 不阻挡将来的拾取系统——
    // 现在还没做拾取，但先把这条定死，免得以后排查"点不到棋盘"。
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                position_type: PositionType::Absolute,
                padding: UiRect::all(Val::Px(14.0)),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|root| {
            // ── 顶栏 ──
            root.spawn(panel(None)).with_children(|bar| {
                bar.spawn((
                    Text::new("万神黄昏"),
                    text_style(15.0, INK),
                    HudSlot::Status,
                ));
            });

            // ── 中段：左卡片 + 右名单 ──
            root.spawn((
                Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::FlexStart,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|mid| {
                mid.spawn(panel(Some(258.0))).with_children(|card| {
                    card.spawn((Text::new("整备"), text_style(16.0, INK_HOT), HudSlot::Title));
                    card.spawn((Text::new(""), text_style(13.0, INK), HudSlot::Card));
                });

                mid.spawn(panel(Some(232.0))).with_children(|list| {
                    list.spawn((Text::new("全队"), text_style(13.0, INK), HudSlot::Roster));
                });
            });

            // ── 底栏：战报 ──
            root.spawn((
                Node {
                    padding: UiRect::all(Val::Px(12.0)),
                    min_height: Val::Px(96.0),
                    ..default()
                },
                BackgroundColor(PANEL),
            ))
            .with_children(|log| {
                log.spawn((Text::new("战报"), text_style(13.0, INK_DIM), HudSlot::Log));
            });
        });

    commands.insert_resource(HudCache::default());
}

/// 每帧重建五个格子的文本，内容没变就不写。
///
/// 为什么不拆成五个只在"数据变了"时才跑的系统：Bevy 的 `is_changed` 会在
/// `ResMut` 被借用时置位，而"选中变化""日志追加""状态切换"的触发源分散在三个模块里，
/// 与其维护五条脆弱的 run condition，不如比一次字符串——一帧五次比较，
/// 比一次文本重排便宜得多。
///
/// 参数多是 Bevy 系统的常态：系统签名就是它声明的依赖，抽成 `SystemParam`
/// 只会把参数藏到另一个结构体里，读者反而更难看出"这个系统读了哪些资源"。
#[allow(clippy::too_many_arguments)]
fn refresh_hud(
    data: Res<GameData>,
    roster: Res<Roster>,
    log: Res<BattleLog>,
    state: Res<State<AppState>>,
    phase: Option<Res<State<TurnPhase>>>,
    session: Option<Res<BattleSession>>,
    mut cache: ResMut<HudCache>,
    mut texts: Query<(&HudSlot, &mut Text)>,
) {
    let rules = &data.rules;

    // ① 顶栏
    let stage = match state.get() {
        AppState::Ready => "整备",
        AppState::Battle => match phase.as_ref().map(|p| *p.get()) {
            Some(TurnPhase::Intro) => "交战 · 布阵",
            Some(TurnPhase::Running) => "交战",
            _ => "交战 · 结算",
        },
        AppState::Reward => "战后",
    };
    let mut status = format!("【{stage}】");
    if let Some(s) = &session {
        status.push_str(&format!(
            "  房 {}  敌 {:.0}  我方 {:.0}  {:.1}s  血线 {:.0}%",
            s.room,
            s.enemy_pv,
            s.player_pv,
            s.battle.elapsed,
            s.battle.hp_ratio(Side::Player) * 100.0
        ));
    } else {
        status.push_str(&format!("  {} 胜 / {} 场", log.wins, log.fights));
    }
    status.push_str("    空格 开战/继续    1-6 选神    +/- 调级    Tab 跳档位");

    // ② 选中卡片：标题单独上强调色
    let (title, card) = roster.gods.get(roster.selected).map_or_else(
        || ("（无神祇）".to_string(), String::new()),
        |g| {
            (
                format!("{}（{}系）", g.name, g.pantheon.name),
                god_card(g, rules),
            )
        },
    );

    // ③ 全队
    let mut team = String::from("全队\n");
    for (i, g) in roster.gods.iter().enumerate() {
        // 用 ASCII 的 `>` 而不是 `▶`：后者会被系统按彩色 emoji 渲染，在深色面板上很刺眼。
        let mark = if i == roster.selected { ">" } else { " " };
        team.push_str(&format!(
            "{mark} {:<4} Lv{:<3} ×{:<5.2} {}\n",
            g.name,
            g.level,
            rules.level.mult(g.level),
            rules.grades.name(g.level)
        ));
    }

    // ④ 战报
    let mut lines = String::new();
    if log.lines.is_empty() {
        lines.push_str("（还没有交战记录）");
    } else {
        for l in &log.lines {
            lines.push_str(l);
            lines.push('\n');
        }
    }

    let fresh = [status, title, card, team, lines];
    for (slot, mut text) in &mut texts {
        let i = slot.index();
        if cache.0[i] == fresh[i] {
            continue;
        }
        cache.0[i].clone_from(&fresh[i]);
        text.0 = fresh[i].clone();
    }
}

/// 选中神祇的详情卡。数字与档位名全部来自配置，这里只排版。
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
        "等级    {}\n质变    {}\n倍率    ×{:.2}\n词条槽  {}\n阵位    {} 排 {} 列\n\n{}",
        g.level,
        rules.grades.name(g.level),
        rules.level.mult(g.level),
        rules.grades.tag_slots(g.level),
        g.row + 1,
        g.col + 1,
        to_next
    )
}
