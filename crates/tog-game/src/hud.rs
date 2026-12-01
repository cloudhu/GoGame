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
use tog_core::Rules;
use tog_core::combat::Side;

use crate::board::{GodEntry, Roster};
use crate::data::GameData;
use crate::gear::GearPool;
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

/// HUD 插件。
pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup_hud)
            .add_systems(Update, refresh_hud);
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
}

impl HudSlot {
    /// 缓存下标。顺序与 [`HudCache`] 对齐。
    fn index(self) -> usize {
        match self {
            Self::Status => 0,
            Self::Hint => 1,
            Self::Title => 2,
            Self::Card => 3,
            Self::Roster => 4,
            Self::Log => 5,
        }
    }
}

/// 上一帧写进 UI 的文本。内容没变就不写——重写会触发整段文本重排。
#[derive(Resource, Default)]
struct HudCache([String; 6]);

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

/// 水平锚点。
///
/// 面板宽度是固定的，但窗口不是：写死 `left: 1032` 在 1080 宽（DPI 缩放后）
/// 会直接出右边界。左边的东西钉 `left`，右边的东西钉 `right`——
/// 这是"面板贴着哪条边"的语义，而不是"面板在坐标系的哪个数上"。
enum HAnchor {
    /// 贴左边。
    Left(f32),
    /// 贴右边。
    Right(f32),
}

/// 一块绝对定位的面板：底色 + 描边 + 圆角 + 内边距。
fn panel_at(
    x: HAnchor,
    top: f32,
    width: f32,
    padding: f32,
) -> (Node, BackgroundColor, BorderColor) {
    let (left, right) = match x {
        HAnchor::Left(v) => (Val::Px(v), Val::Auto),
        HAnchor::Right(v) => (Val::Auto, Val::Px(v)),
    };
    (
        Node {
            position_type: PositionType::Absolute,
            left,
            right,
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

fn setup_hud(mut commands: Commands) {
    // ── 顶栏：整行铺满，左边标题+状态，右边战绩 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                // 顶栏左右都钉住：宽度交给布局算，窗口多宽它就多宽。
                right: Val::Px(12.0),
                top: Val::Px(10.0),
                padding: UiRect::new(Val::Px(12.0), Val::Px(12.0), Val::Px(8.0), Val::Px(8.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(LINE),
            Pickable::IGNORE,
        ))
        .with_children(|bar| {
            bar.spawn((
                Text::new("万神黄昏"),
                text_style(14.0, INK),
                HudSlot::Status,
            ));
            bar.spawn((Text::new(""), text_style(11.5, INK_DIM), HudSlot::Hint));
        });

    // ── 左侧：选中神祇详情 ──
    commands
        .spawn(panel_at(HAnchor::Left(12.0), 66.0, 236.0, 12.0))
        .with_children(|card| {
            card.spawn((Text::new("整备"), text_style(15.0, INK_HOT), HudSlot::Title));
            card.spawn((Text::new(""), text_style(12.5, INK), HudSlot::Card));
        });

    // ── 右侧：全队一览（参考图同侧，靠近棋盘右缘）──
    commands
        .spawn(panel_at(HAnchor::Right(12.0), 66.0, 236.0, 12.0))
        .with_children(|list| {
            list.spawn((Text::new("全队"), text_style(12.5, INK), HudSlot::Roster));
        });

    // ── 左下：战报 ──
    //
    // 从"底部横条"改成"左栏第二块"：手牌栏现在最多放 8 张卡、居中铺满底部，
    // 一条 372 宽的横条会和它抢位置。左侧竖排是唯一不打架的方案，
    // 顺手也让"选中详情 / 战报"变成同一列——都在回答"我这局怎么样"。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                top: Val::Px(228.0),
                width: Val::Px(236.0),
                min_height: Val::Px(96.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(LINE),
            Pickable::IGNORE,
        ))
        .with_children(|log| {
            log.spawn((Text::new("战报"), text_style(11.5, INK_DIM), HudSlot::Log));
        });

    commands.insert_resource(HudCache::default());
}

/// 每帧重建六个格子的文本，内容没变就不写。
///
/// 为什么不拆成六个只在"数据变了"时才跑的系统：Bevy 的 `is_changed` 会在
/// `ResMut` 被借用时置位，而"选中变化""日志追加""状态切换"的触发源分散在三个模块里，
/// 与其维护六条脆弱的 run condition，不如比一次字符串——一帧六次比较，
/// 比一次文本重排便宜得多。
#[allow(clippy::too_many_arguments)]
fn refresh_hud(
    data: Res<GameData>,
    roster: Res<Roster>,
    gear: Option<Res<GearPool>>,
    log: Res<BattleLog>,
    state: Res<State<AppState>>,
    phase: Option<Res<State<TurnPhase>>>,
    session: Option<Res<BattleSession>>,
    mut cache: ResMut<HudCache>,
    mut texts: Query<(&HudSlot, &mut Text)>,
) {
    let rules = &data.rules;

    // ① 顶栏主行：阶段 + 当前战况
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
            "   房 {}   敌 {:.0}   我方 {:.0}   {:.1}s   血线 {:.0}%",
            s.room,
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
        AppState::Ready => {
            "点击手牌 → 点己方格布阵 · Enter 放首位 · G 穿装备 / Shift+G 卸下 · 空格 开战 · B 商店"
        }
        AppState::Battle => "交战中 · 空格 继续",
        AppState::Reward => "空格 进入下一回合（体力 +3）",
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
                god_card(g, rules, gear.as_deref()),
            )
        },
    );

    // ③ 全队
    //
    // 装备名跟着神名一起列，每神一行。**不另开一块"装备区"**：
    // 装备的价值是"这尊神变强了多少"，脱离神去单独看一张装备表，
    // 玩家就得自己在脑子里做一次配对——而配对正是他刚才做的决定。
    let mut team = format!("全队 {}/{}\n", roster.gods.len(), roster.capacity);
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
        if let Some(pool) = gear.as_deref() {
            let worn = pool.describe(g.id);
            if worn != "—" {
                team.push_str(&format!("    └ {worn}\n"));
            }
        }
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

    let fresh = [status, hint.to_string(), title, card, team, lines];
    for (slot, mut text) in &mut texts {
        let i = slot.index();
        if cache.0[i] == fresh[i] {
            continue;
        }
        cache.0[i].clone_from(&fresh[i]);
        text.0 = fresh[i].clone();
    }
}

/// 按**显示宽度**补空格，而不是按字符数。
///
/// `format!("{:<7}")` 数的是 `char`，但界面上一个汉字占两列——
/// 于是"孔子"（2 字 4 列）会被补成 7 列、"释迦牟尼"（4 字 8 列）一格不补，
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
fn god_card(g: &GodEntry, rules: &Rules, gear: Option<&GearPool>) -> String {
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
    // 装备块：列出了几件、分别是什么、以及"这件本来是给谁的"。
    //
    // 最后一项是这一版最要紧的提示。装备穿错原型不会报错——白值里不相关的
    // 那一半只是安静地归零（`gear.rs` 的「物理件给法师不涨法强」）——
    // 而"安静地没用"正是玩家最难自己发现的那类错误。
    let gear_block = gear.map_or_else(
        || "装备    —".to_string(),
        |pool| {
            let worn = pool.worn_on(g.id);
            if worn.is_empty() {
                return "装备    —（G 穿一件）".to_string();
            }
            let lines: Vec<String> = worn
                .iter()
                .map(|&i| {
                    let e = &pool.entries()[i];
                    let fit = if e.cfg.target_proto == g.proto {
                        "适配"
                    } else {
                        "不适配"
                    };
                    format!(
                        "\n        {}（{}件·{fit}）",
                        e.cfg.name,
                        e.cfg.target_proto.name()
                    )
                })
                .collect();
            format!("装备    {}{}", worn.len(), lines.concat())
        },
    );
    format!(
        "等级    {}\n原型    {}\n质变    {}\n倍率    ×{:.2}\n词条槽  {}\n阵位    {} 排 {} 列\n{}\n\n{}",
        g.level,
        g.proto.name(),
        rules.grades.name(g.level),
        rules.level.mult(g.level),
        rules.grades.tag_slots(g.level),
        g.row + 1,
        g.col + 1,
        gear_block,
        to_next
    )
}
