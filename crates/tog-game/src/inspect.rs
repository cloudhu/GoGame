//! 卡牌 / 单位属性检查面板：悬停预览、单击钉住。
//!
//! # 为什么要有这一层
//!
//! 卡面（`cards.rs`）写的是"它是谁"，检查面板写的是"它值多少"。两者不能合并：
//! 手牌卡宽 112px，塞下九项属性会把卡面挤成一张说明书；而属性只有在玩家
//! 停下来比较的那几秒才需要。**卡面负责扫，面板负责读。**
//!
//! # 属性的唯一真相：复用战斗装配链，不另算一套
//!
//! 这个模块自己不写任何一条属性公式。已上阵英雄的九项数值走的是
//! [`crate::state::begin_battle`] 同一条链：`god_pv` → `proto.stats(pv)` →
//! `layered_stats`（战技切属性 → 装备白值 → 觉醒 → 天赋）。
//! 手牌英雄牌还没上阵，没有 PV / 装备 / 天赋，显示的是**原型基准向量
//! （PV=100）**——那正是 `combat.ron::prototypes` 里被配平的那组数，
//! 也是 `PowerModel` 在 `k=1` 时原样返回的数。
//!
//! 任何在这里出现的新公式都意味着"看的和打的不是同一个游戏"——
//! `docs/18` 已经记过三次这类偏差，别加第四次。
//!
//! # 蓝量为什么写的是行动条
//!
//! 本作没有技能系统，`tog-core::combat::Stats` 九个字段里没有 mana。
//! 单位牌上那条蓝色的是 `Unit::atb`（0..100 的行动条）。按主理人裁定，
//! 面板如实标"行动条"，不造一个假蓝量出来——理由见 `docs/18 §6.0b`。
//!
//! # 钉住状态为什么放资源里
//!
//! 悬停目标是"当下这一帧"的事，钉住是"跨多次悬停"的事。两者分开存：
//! `hover: Option<Target>` 每帧由 observer 写，`pinned: Option<Target>` 只在
//! 单击时翻转。面板优先显示钉住目标。钉住第二次点同一目标解除——
//! 否则玩家一旦钉住就再也看不了别的牌，只能满屏幕找"取消"按钮。

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::board::{BoardShape, GodEntry, Roster};
use crate::cards::{CardPool, GearCard, Hand, HandCard, Shop};
use crate::data::GameData;
use crate::gear::GearPool;
use crate::hud::{INK, INK_HOT, text_style};
use crate::pilot::Pilot;
use crate::run::Session;
use crate::state::{AppState, SimSet};
use tog_core::combat::{DamageKind, Stats};

// ── 目标 ────────────────────────────────────────────────────────────────

/// 检查面板当前看的是什么。
///
/// 用枚举而不是"字符串 + 类型标记"：四类目标的数据来源完全不同
/// （手牌槽 / 货架槽 / 阵容 id / 天赋 id），字符串反查会让"这张牌已经打出去
/// 了"变成空面板而不是明确的一句提示。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Target {
    /// 手牌第 n 格。
    Hand(usize),
    /// 货架第 n 格。
    Offer(usize),
    /// 上阵英雄（按 id，不是下标——布阵会改下标）。
    God(u32),
    /// 敌方英雄（按战斗单位 id）。整备期的敌情情报。
    Enemy(u32),
    /// 待选天赋第 n 项。
    Talent(usize),
}

/// 检查面板的显示状态。
#[derive(Resource, Default)]
pub(crate) struct Inspector {
    /// 当前指针悬停的目标。`None` = 不在任何可检查物上。
    hover: Option<Target>,
    /// 被钉住的目标。点第二下同一个解除。
    pinned: Option<Target>,
}

impl Inspector {
    /// 当前应当展示的目标：钉住优先。
    fn shown(&self) -> Option<Target> {
        self.pinned.or(self.hover)
    }

    /// 悬停进入。钉住时不覆盖——玩家读面板时手会经过别的卡，
    /// 那时面板跳走等于"读了半行字就被打断"。
    fn enter(&mut self, target: Target) {
        if self.pinned.is_none() {
            self.hover = Some(target);
        }
    }

    /// 悬停离开。钉住不受影响。
    fn leave(&mut self, target: Target) {
        if self.hover == Some(target) {
            self.hover = None;
        }
    }

    /// 单击：同一目标再点一次取消钉住；不同目标改钉新目标。
    ///
    /// `pub(crate)` 是因为"点棋盘上的英雄"与"点头顶牌"必须走同一条路：
    /// 两条各自写一遍的话，面板导通/收起的时机迟早分叉。
    pub(crate) fn toggle(&mut self, target: Target) {
        if self.pinned == Some(target) {
            // 第二次点同一目标 = 收起。连 hover 一起清：
            // 指针还停在卡上，但玩家已经明确表示"不想看了"。
            self.pinned = None;
            self.hover = None;
        } else {
            self.pinned = Some(target);
            self.hover = Some(target);
        }
    }

    /// 面板是否被钉住（标题上打标记用）。
    fn is_pinned(&self) -> bool {
        self.pinned.is_some()
    }

    /// 当前钉住的目标。出售快捷键读它来决定卖谁——
    /// 玩家点头顶牌钉住的是同一份数据，不会出现"面板显示 A、S 卖掉 B"。
    pub(crate) fn selected_target(&self) -> Option<Target> {
        self.pinned
    }

    /// 目标离场后清空钉住，避免面板停在一尊"已经不在场上"的英雄上。
    pub(crate) fn clear_target(&mut self) {
        self.pinned = None;
        self.hover = None;
    }
}

/// 可检查实体的标记。observer 挂在实体上，靠这个组件回答"我是谁"。
///
/// 不直接给每种卡片建一个组件：四类目标共用一套 observer，
/// 而 `Target` 已经把身份编码进去了。多一个组件就多一处
/// "建 UI 时忘了插"的静默失败。
#[derive(Component)]
pub(crate) struct Inspectable(pub(crate) Target);

// ── 插件 ────────────────────────────────────────────────────────────────

pub(crate) struct InspectPlugin;

impl Plugin for InspectPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Inspector>()
            .add_systems(Startup, setup_panel)
            .add_systems(Update, (refresh_panel.in_set(SimSet::Input), log_changes))
            // 局间重置：钉住上一局的天赋 / 手牌槽会指向新局不存在的东西。
            .add_systems(
                Update,
                clear_on_restart
                    .run_if(resource_changed::<Session>)
                    .in_set(SimSet::Input),
            );
    }
}

/// 面板根节点。只切 `Display`。
#[derive(Component)]
struct PanelRoot;

/// 面板标题（"卡牌档案" / "[钉住]"）。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum PanelText {
    Title,
    Body,
}

/// 面板宽度。236 与左右两块面板同宽，视觉上是一列。
const PANEL_W: f32 = 236.0;

/// 面板顶边。全队面板从 66 起，六尊 + 装备行最多约 210px；
/// 286 留出余量，又不碰到右下开战按钮（bottom=126 → top≈554）。
const PANEL_TOP: f32 = 286.0;

/// 正文最多写几行。超出时截断并加一行"…（详见战报）"——
/// 让面板高度有上界，否则一段长词条会把面板顶到开战按钮上。
const MAX_LINES: usize = 17;

fn setup_panel(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                top: Val::Px(PANEL_TOP),
                width: Val::Px(PANEL_W),
                padding: UiRect::all(Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.94)),
            BorderColor::all(INK_HOT),
            // 面板只是展示：它压在棋盘上方，可拾取会吃掉格子点击。
            Pickable::IGNORE,
            PanelRoot,
        ))
        .with_children(|p| {
            p.spawn((Text::new(""), text_style(11.0, INK_HOT), PanelText::Title));
            p.spawn((Text::new(""), text_style(10.0, INK), PanelText::Body));
        });
}

// ── observer ────────────────────────────────────────────────────────────

/// 给一张可检查的实体挂全套 observer。
///
/// 手牌 / 货架 / 单位牌 / 天赋行都走这一个入口——四处各写一遍的话，
/// "手牌能悬停、单位牌不能"这种漏挂不会报错，只会让玩家以为功能没做。
pub(crate) fn attach(commands: &mut EntityCommands, target: Target) {
    commands
        .insert(Inspectable(target))
        .observe(hover_in)
        .observe(hover_out)
        .observe(pin_click);
}

pub(crate) fn hover_in(
    event: On<PointerOver>,
    marks: Query<&Inspectable>,
    mut insp: ResMut<Inspector>,
) {
    let Ok(mark) = marks.get(event.entity) else {
        return;
    };
    insp.enter(mark.0);
}

pub(crate) fn hover_out(
    event: On<PointerOut>,
    marks: Query<&Inspectable>,
    mut insp: ResMut<Inspector>,
) {
    let Ok(mark) = marks.get(event.entity) else {
        return;
    };
    insp.leave(mark.0);
}

pub(crate) fn pin_click(
    event: On<PointerClick>,
    marks: Query<&Inspectable>,
    state: Res<State<AppState>>,
    mut insp: ResMut<Inspector>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    let Ok(mark) = marks.get(event.entity) else {
        return;
    };
    insp.toggle(mark.0);
}

/// 换局时清空一切。Session 变化在 `restart_run` / `settle_battle` 都会发生；
/// 战报阶段清掉钉住是好的（战斗结束该回到整备视角）。
fn clear_on_restart(mut insp: ResMut<Inspector>) {
    insp.hover = None;
    insp.pinned = None;
}

// ── 面板刷新 ────────────────────────────────────────────────────────────

#[derive(SystemParam)]
struct PanelNodes<'w, 's> {
    roots: Query<'w, 's, &'static mut Node, With<PanelRoot>>,
    texts: Query<'w, 's, (&'static PanelText, &'static mut Text)>,
}

#[derive(SystemParam)]
struct World<'w, 's> {
    insp: Res<'w, Inspector>,
    hand: Res<'w, Hand>,
    shop: Res<'w, Shop>,
    pool: Res<'w, CardPool>,
    data: Res<'w, GameData>,
    gear: Res<'w, GearPool>,
    roster: Res<'w, Roster>,
    shape: Res<'w, BoardShape>,
    session: Res<'w, Session>,
    pilot: Res<'w, Pilot>,
    enemy: Res<'w, crate::enemy_preview::EnemyPreview>,
    state: Res<'w, State<AppState>>,
    nodes: PanelNodes<'w, 's>,
}

fn refresh_panel(world: World, mut cache: Local<(Option<Target>, bool, String)>) {
    let World {
        insp,
        hand,
        shop,
        pool,
        data,
        gear,
        roster,
        shape,
        session,
        pilot,
        enemy,
        state,
        mut nodes,
    } = world;

    // 交战中锁住：战斗时英雄位置每帧在变，面板跟着刷会变成闪烁的数字噪音。
    let playing = *state.get() == AppState::Battle;
    let target = if playing { None } else { insp.shown() };
    let (title, body) = match target {
        Some(t) => describe(
            t, &hand, &shop, &pool, &data, &gear, &roster, &shape, &session, &pilot, &enemy,
        ),
        None => (String::new(), String::new()),
    };

    if cache.0 == target && cache.1 == insp.is_pinned() && cache.2 == body {
        return;
    }
    *cache = (target, insp.is_pinned(), body.clone());

    let want = if target.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut nodes.roots {
        if node.display != want {
            node.display = want;
        }
    }
    for (slot, mut t) in &mut nodes.texts {
        let want = match slot {
            PanelText::Title => &title,
            PanelText::Body => &body,
        };
        if t.0 != *want {
            *t = Text::new(want.clone());
        }
    }
}

/// 目标变化时打一行日志。自动局没人用鼠标，若"悬停/钉住到底生效没有"
/// 只写在面板上，跑到最后也判不出来——`docs/18` 记的就是这个坑。
fn log_changes(insp: Res<Inspector>, mut last: Local<(Option<Target>, bool)>) {
    let shown = (insp.shown(), insp.is_pinned());
    if shown == *last {
        return;
    }
    *last = shown;
    match shown.0 {
        Some(t) => println!(
            "▶ 属性面板{}：{}",
            if shown.1 {
                "（钉住）"
            } else {
                "（悬停）"
            },
            target_name(t)
        ),
        None => println!("▶ 属性面板：收起"),
    }
}

fn target_name(t: Target) -> String {
    match t {
        Target::Hand(i) => format!("手牌 {}", i + 1),
        Target::Offer(i) => format!("货架 {}", i + 1),
        Target::God(id) => format!("上阵英雄 #{id}"),
        Target::Enemy(id) => format!("敌方英雄 #{id}"),
        Target::Talent(i) => format!("天赋 {}", i + 1),
    }
}

/// 按目标生成 (标题, 正文)。
///
/// 参数收成函数而不是内联在 `refresh_panel` 里，是因为这一整段文本生成
/// 可以脱开 Bevy 单测——属性口径一旦漂移，测试要在编译期之外先红。
#[allow(clippy::too_many_arguments)]
fn describe(
    target: Target,
    hand: &Hand,
    shop: &Shop,
    pool: &CardPool,
    data: &GameData,
    gear: &GearPool,
    roster: &Roster,
    shape: &BoardShape,
    session: &Session,
    pilot: &Pilot,
    enemy: &crate::enemy_preview::EnemyPreview,
) -> (String, String) {
    match target {
        Target::Hand(slot) => match hand.slots.get(slot).and_then(Option::as_ref) {
            Some(card) => (
                format!("手牌 {} · {}", slot + 1, card.kind_label()),
                card_text(card, data),
            ),
            None => ("手牌".to_string(), "这一格已经空了。".to_string()),
        },
        Target::Offer(slot) => match shop.offers.get(slot).and_then(Option::as_ref) {
            Some(card) => (
                format!("货架 {} · 英雄", slot + 1),
                card_text(&HandCard::Hero(card.clone()), data),
            ),
            None => ("货架".to_string(), "这一格已经买走了。".to_string()),
        },
        Target::God(id) => match roster.gods.iter().find(|g| g.id == id) {
            Some(god) => (
                format!("上阵 · {}", god.name),
                god_text(god, data, pool, gear, shape, session, pilot),
            ),
            None => ("上阵".to_string(), "这尊神已经不在场上。".to_string()),
        },
        Target::Enemy(id) => match enemy.find(id) {
            Some(unit) => (format!("敌方 · {}", unit.name), enemy_text(unit, enemy)),
            None => ("敌方".to_string(), "这一波已经打完了。".to_string()),
        },
        Target::Talent(i) => talent_text(i, data, pilot),
    }
}

// ── 文本生成（纯函数）──────────────────────────────────────────────────

/// 九项属性。顺序固定：玩家比较两张牌时，同一行必须是同一项。
fn stats_lines(s: &Stats, kind: DamageKind) -> Vec<String> {
    fn n(v: f32) -> String {
        if v.fract() < 0.05 {
            format!("{v:.0}")
        } else {
            format!("{v:.1}")
        }
    }
    let atk_label = if kind == DamageKind::Magical {
        "法攻"
    } else {
        "物攻"
    };
    vec![
        format!("血量      {}", n(s.max_hp)),
        // 本作没有法力；行动条是唯一的蓝色资源。写清楚单位，避免被读成 MP。
        format!(
            "行动条    {:.2}（约 {:.1}s / 击）",
            s.atk_speed,
            1.0 / s.atk_speed.max(0.01)
        ),
        format!("{atk_label}      {}", n(kind.offense(s))),
        format!("物防      {}", n(s.def)),
        format!("魔抗      {}", n(s.res)),
        format!("攻速      {:.2}", s.atk_speed),
        format!("暴击率    {:.0}%", s.crit_rate),
        format!("暴击效果  ×{:.2}", s.crit_dmg),
    ]
}

/// 敌方英雄。身份是可读的，属性口径必须说实话：
/// 它按本波战力摊分，不是抽中英雄那一套原型向量。
fn enemy_text(
    u: &crate::enemy_preview::EnemyUnit,
    preview: &crate::enemy_preview::EnemyPreview,
) -> String {
    let mut out = Vec::new();
    out.push(format!("{} · Lv{} · {} 阶", u.name, u.level, u.rank));
    out.push(format!(
        "身份  {}",
        if u.pantheon.is_empty() {
            "无五行".to_string()
        } else {
            u.pantheon.clone()
        }
    ));
    out.push(format!("定位  {}（距离·伤害·功能）", u.proto_label));
    out.push(format!(
        "词条  {}",
        if u.tag.is_empty() {
            "无（白板）"
        } else {
            &u.tag
        }
    ));
    // 「说明」是这张牌存在的理由：它不是数值，是**该先打谁**的线索。
    // 面板若只写定位与词条，玩家看到"弓手"也只能靠猜它烦不烦人。
    if !u.note.is_empty() {
        out.push(format!("说明  {}", u.note));
    }
    out.push(format!("战技  {}", u.art.label()));
    out.push(format!(
        "五行  {}",
        u.element.map_or("无".to_string(), |e| format!("{e:?}"))
    ));
    out.push(format!("战力  {:.0} / 全波 {:.0}", u.pv, preview.total_pv));
    // 觉醒状态与头顶牌用同一套符号：★ 金身 / ☆ 未觉醒。
    // 敌方没有合成进度（它不是靠叠同名卡长大的），所以只给二态，不给 ●●○。
    out.push(if u.awake {
        "觉醒  ★ 已觉醒（金身标识；属性仍按战力摊分）".to_string()
    } else {
        "觉醒  ☆ 未觉醒".to_string()
    });
    if preview.boss_name.as_deref() == Some(u.name.as_str()) {
        out.push("标识  ◆ 本房 BOSS".to_string());
    }
    out.push("── 属性（按房间战力摊分）──".to_string());
    out.extend(stats_lines(&u.stats, u.kind));
    if !preview.act_name.is_empty() {
        out.push(format!("幕词条  {}", preview.act_name));
        out.push(format!("  {}", preview.act_desc));
    }
    if let Some(m) = &preview.boss_mechanic {
        out.push(format!("机制  {m}"));
    }
    out.push("属性按本波战力摊分，不随身份原型改变。".to_string());
    cap(out)
}

/// 射程的展示行。数值只从 `combat.ron` 取，不在界面这层再抄一份表。
///
/// 文案里写清口径，避免"3 格"被读成"棋盘上三行"：纵深轴上双方前排相距 1 格，
/// 所以 1 = 贴脸、3 = 能隔着两排打。
fn range_line(proto: tog_config::combat::ProtoKeyCfg, data: &GameData) -> String {
    let r = data.config.combat.prototype(proto).map_or(0, |p| p.range);
    if r <= 1 {
        "射程    1 格（近战：先冲到贴脸再出手）".to_string()
    } else {
        format!("射程    {r} 格（远程：隔着 {} 排也能打）", r - 1)
    }
}

/// 手牌上的卡。英雄牌显示原型基准，其余显示功能描述。
fn card_text(card: &HandCard, data: &GameData) -> String {
    match card {
        HandCard::Hero(c) => {
            let mut out = Vec::new();
            out.push(format!("{} · {} 阶", c.name, c.rank));
            out.push(format!("定位  {}（距离·伤害·功能）", c.proto_label));
            out.push(range_line(c.proto, data));
            out.push(format!(
                "词条  {}",
                if c.tag.is_empty() { &c.role } else { &c.tag }
            ));
            out.push(format!("战技  {}", c.art.label()));
            if let Some(model) = data.config.combat.prototype_model(c.proto) {
                out.push("── 基准属性（PV 100）──".to_string());
                out.extend(stats_lines(&model.stats(100.0), model.kind()));
            }
            out.push(format!("说明  {}", c.note));
            if !c.resonance.is_empty() {
                out.push(format!("共鸣  {}", c.resonance));
            }
            out.push("上阵后按等级/共鸣/装备重算。".to_string());
            cap(out)
        }
        HandCard::Gear(g) => gear_text(g, data),
        HandCard::Trick => cap(vec![
            "锦囊 · 翻开得一张效果牌".to_string(),
            "档位由翻开时的棋手等级决定：".to_string(),
            "  Lv1–2 → 1–2 阶效果".to_string(),
            "  Lv3–4 → 3–4 阶效果".to_string(),
            "  Lv5–6 → 5–6 阶效果".to_string(),
            "同格替换，不额外占手牌位。".to_string(),
        ]),
        HandCard::Effect(e) => cap(vec![
            format!("{} · 效果牌", e.name),
            e.desc.clone(),
            "打出立即结算，不需要落点。".to_string(),
        ]),
    }
}

/// 装备牌的增益：白值、代价、条件三段。
///
/// 白值是**百分比**，不换算成绝对点数——同一件 +35% 攻击给战士和法师
/// 的点数不同，写死一个数字就是错的。给谁穿由适配原型决定，这一行必须留。
fn gear_text(g: &GearCard, data: &GameData) -> String {
    let Some(cfg) = data.config.equipment.gear.get(g.idx) else {
        return "装备索引失效，找不到这件装备的配置。".to_string();
    };
    let mut out = Vec::new();
    out.push(format!("{} · T{}", cfg.name, g.tier));
    out.push(format!(
        "适配  {} 原型 · {} 神系",
        cfg.target_proto.name(),
        cfg.pantheon
    ));
    out.push(format!("同名上限  {} 件", cfg.stack_limit));
    out.push("── 白值 ──".to_string());
    if cfg.standing.is_empty() {
        out.push("  （无白值）".to_string());
    }
    for s in &cfg.standing {
        out.push(format!("  {}  {:+.0}%", s.stat.name(), s.pct * 100.0));
    }
    if !cfg.drawback.is_empty() {
        out.push("── 代价 ──".to_string());
        for s in &cfg.drawback {
            out.push(format!("  {}  {:+.0}%", s.stat.name(), s.pct * 100.0));
        }
    }
    if !cfg.cond.is_empty() {
        out.push("── 条件 ──".to_string());
        for c in &cfg.cond {
            out.push(format!("  {}：{}", c.when.describe(), c.burst.describe()));
        }
    }
    out.push(format!("战力当量  PV {}", cfg.pv_t1));
    out.push("拖到己方英雄身上装备。".to_string());
    cap(out)
}

/// 上阵英雄：实时属性，走与开战装配完全相同的五道乘区。
fn god_text(
    god: &GodEntry,
    data: &GameData,
    pool: &CardPool,
    gear: &GearPool,
    shape: &BoardShape,
    session: &Session,
    pilot: &Pilot,
) -> String {
    let mut out = Vec::new();
    out.push(format!(
        "Lv{} · {} · {} 排 {} 列",
        god.level,
        god.proto.name(),
        god.row + 1,
        god.col + 1
    ));
    let Some(stats) = crate::state::preview_stats(god, data, shape, gear, session, pilot) else {
        out.push("属性无法装配：原型不在配置里。".to_string());
        return cap(out);
    };
    let kind = data
        .config
        .combat
        .prototype_model(god.proto)
        .map_or(DamageKind::Physical, |m| m.kind());
    out.push("── 战斗属性（含装备/天赋）──".to_string());
    out.extend(stats_lines(&stats, kind));
    out.push(format!("穿透    {:.0}%", stats.pen * 100.0));
    // 射程必须看得见：它决定"这一尊会不会先冲出去"，而这件事
    // 在战斗里表现为"他怎么半天没打"。玩家读不到这个数，
    // 就只能把它归因成"这个英雄很废"。
    out.push(range_line(god.proto, data));
    // 词条名从卡池反查：GodEntry 只存上阵必需字段，卡面文案留在池里。
    // 与 `deploy::withdraw_at` 的反查同理——不把卡字段复制进单位。
    let tag = pool.by_name(&god.name).map_or_else(String::new, |c| {
        if c.tag.is_empty() {
            c.role.clone()
        } else {
            c.tag.clone()
        }
    });
    out.push(format!(
        "词条    {} · {} 槽",
        tag,
        data.rules.grades.tag_slots(god.level)
    ));
    out.push(format!("战技    {}", god.art.label()));
    let worn = gear.describe(god.id);
    out.push(format!("装备    {}", worn));
    if god.awake {
        out.push(format!("已觉醒 · 面板 ×{:.2}", session.awake_mult));
    } else {
        let max = session.merge_max;
        let left = max.saturating_sub(god.merges);
        out.push(format!("距觉醒还差 {left} 张同名卡"));
    }
    cap(out)
}

/// 待选天赋。面板本来就在屏幕中央显示了名字与一句话；
/// 这里补的是"它到底改了什么"——配置里的 effect 描述和实装状态。
fn talent_text(i: usize, data: &GameData, pilot: &Pilot) -> (String, String) {
    let Some(offer) = pilot.pending_talent() else {
        return ("天赋".to_string(), "当前没有待选天赋。".to_string());
    };
    let Some(id) = offer.ids.get(i) else {
        return ("天赋".to_string(), "这一档没有这么多候选。".to_string());
    };
    let Some(t) = data.config.pilot.talents.items.iter().find(|t| &t.id == id) else {
        return ("天赋".to_string(), format!("配置里找不到天赋 {id}。"));
    };
    let status = if t.status == tog_config::pilot::TalentStatus::Live {
        "已实装"
    } else {
        "未实装 · 本局不生效"
    };
    (
        format!("{} · {}档", t.name, offer.tier.name()),
        cap(vec![
            format!("状态  {status}"),
            format!("说明  {}", t.desc),
            t.needs
                .clone()
                .map_or_else(String::new, |need| format!("依赖  {need}")),
        ]),
    )
}

/// 限制正文行数，保证面板不顶到开战按钮。
fn cap(mut lines: Vec<String>) -> String {
    if lines.len() > MAX_LINES {
        lines.truncate(MAX_LINES);
        lines.push("…".to_string());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::color::Color;
    use tog_config::combat::ProtoKeyCfg;

    fn stats() -> Stats {
        Stats {
            atk: 105.0,
            mag: 0.0,
            max_hp: 979.0,
            def: 70.0,
            res: 28.0,
            atk_speed: 0.78,
            crit_rate: 0.0,
            crit_dmg: 1.5,
            pen: 0.0,
        }
    }

    #[test]
    fn 九项属性按固定顺序排版() {
        let lines = stats_lines(&stats(), DamageKind::Physical);
        assert_eq!(lines.len(), 8, "九项里的法攻/物攻是同一行，共八行");
        assert!(lines[0].starts_with("血量"));
        assert!(lines[1].contains("行动条") && !lines[1].contains("蓝量"));
        assert!(lines[2].starts_with("物攻"));
        assert!(lines[3].starts_with("物防"));
        assert!(lines[4].starts_with("魔抗"));
        assert!(lines[5].starts_with("攻速"));
        assert!(lines[6].starts_with("暴击率"));
        assert!(lines[7].starts_with("暴击效果"));
    }

    #[test]
    fn 法师面板写法攻不写物攻() {
        let lines = stats_lines(&stats(), DamageKind::Magical);
        assert!(lines[2].starts_with("法攻"));
    }

    #[test]
    fn 钉住同一目标两次解除() {
        let mut i = Inspector::default();
        let t = Target::Hand(0);
        i.toggle(t);
        assert_eq!(i.shown(), Some(t));
        assert!(i.is_pinned());
        i.toggle(t);
        assert_eq!(i.shown(), None);
    }

    #[test]
    fn 钉住时悬停别的目标不抢面板() {
        let mut i = Inspector::default();
        i.toggle(Target::Hand(0));
        i.enter(Target::Hand(1));
        assert_eq!(i.shown(), Some(Target::Hand(0)));
    }

    #[test]
    fn 悬停离开清空未钉住的目标() {
        let mut i = Inspector::default();
        let t = Target::God(7);
        i.enter(t);
        i.leave(t);
        assert_eq!(i.shown(), None);
    }

    #[test]
    fn 正文有行数上限() {
        let lines: Vec<String> = (0..40).map(|i| format!("行 {i}")).collect();
        let out = cap(lines);
        assert!(out.lines().count() <= MAX_LINES + 1);
        assert!(out.ends_with("…"));
    }

    #[test]
    fn 原型枚举可用于属性测试() {
        let _ = ProtoKeyCfg::Warrior;
        let _ = Color::WHITE;
    }
}
