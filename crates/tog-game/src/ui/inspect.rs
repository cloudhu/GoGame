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

use crate::cards::{CardPool, GearCard, Hand, HandCard, Shop};
use crate::data::GameData;
use crate::gear::GearPool;
use crate::hud::{INK, INK_DIM, INK_HOT, text_style};
use crate::pilot::Pilot;
use crate::resources::board::{BoardShape, GodEntry, Roster};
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
    /// 某尊上阵英雄身上的第 `gear` 件装备。
    ///
    /// # 为什么是"装备下标 + 英雄 id"两个字段
    ///
    /// 同名装备可叠三份，而且**同一件可能同时穿在三个人身上**
    ///（`GearEntry::wearers` 是列表，见 `gear.rs` 的说明）。
    /// 只说"这件装备"根本回答不了"谁的这件"——面板要写的穿戴者、
    /// 库存剩几份、能不能卸，全都取决于这两者一起。
    Gear { gear: usize, god: u32 },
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

    /// 把面板钉到某个目标（`None` = 收起）。
    ///
    /// 用于**程序触发**的视线转移：卸下装备后玩家想看的还是这尊的剩余装备，
    /// 转移到另一尊身上后想看的是接收方。
    ///
    /// 不复用 [`Self::toggle`]：那是"再点一次取消"的开关语义，
    /// 用在程序里会让"对同一个目标连续操作两次"的第二次意外收起面板。
    pub(crate) fn pin_to(&mut self, target: Option<Target>) {
        self.pinned = target;
        self.hover = target;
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
            .add_systems(Startup, (setup_panel, setup_gear_dock))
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

/// 装备槽浮层的根节点。只切 `Display`。
#[derive(Component)]
pub(crate) struct GearDockRoot;

/// 浮层标题（`装备 2/3`）。
#[derive(Component)]
struct GearDockTitle;

/// 面板标题（"卡牌档案" / "[钉住]"）。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum PanelText {
    Title,
    Body,
}

/// 面板宽度。236 与左右两块面板同宽，视觉上是一列。
///
/// `pub(crate)`：`hud.rs` 的敌情块要按它算左移量，否则两块的文字会叠在
/// 一起——而那个位置正是玩家布阵时要对着看的"敌方 115 · 我 125"。
pub(crate) const PANEL_W: f32 = 236.0;

/// 面板顶边。全队面板从 66 起。
///
/// 250 是 2026-12-07 下调后的值（原 286）。2026-12-08 装备行搬去
/// [`GearDockRoot`] 之后，这里的高度不再被它挤占，但**没有调回去**：
/// 顶边一动，`docs/28` 里的截图对账就全部作废，而它换来的只是
/// "正文能早 40px 开始读"——不值得。真正被浪费的那段空白在下面
/// （见 `setup_panel` 的说明），改的是它。
const PANEL_TOP: f32 = 250.0;

/// 正文最多写几行。超出时截断并加一行"…（详见战报）"——
/// 让面板高度有上界，否则一段长词条会把面板顶到开战按钮上。
///
/// 14 → 17（2026-12-08）：装备行搬出面板之后，标题与正文之间不再有
/// 那三行空位，同样的面板高度能装下三行正文。17 是搬出之前的原值。
const MAX_LINES: usize = 17;

/// 装备槽浮层的位置：**左侧角色卡的右边**。
///
/// # 为什么从属性面板里搬出来
///
/// 它原先排在属性面板的标题与正文之间，用 `Visibility::Hidden` 隐藏空槽。
/// `Visibility` 只影响渲染，**不影响布局**——于是没穿装备的英雄，面板上
/// 标题与正文之间永远空着三行的位置。截图里那块空白有 48px 高，
/// 面板一打开就是"标题、一大片黑、正文"。
///
/// 换成 `Display::None` 也能修掉空白，但那是把一个操作入口藏在
/// "玩家不一定会打开的第二个面板"里：装备要卸、要拖给别的英雄，
/// 而玩家点开一尊神时看的是**左边那张角色卡**。所以槽位搬到它右边，
/// 就在视线落点上。
pub(crate) const DOCK_LEFT: f32 = 12.0 + PANEL_W + 12.0;

/// 装备槽浮层的顶边。与左侧角色卡对齐（`hud.rs` 的左侧列从 66 起）。
const DOCK_TOP: f32 = 66.0;

/// 浮层宽度。够写「破军 · 战士件」，再宽就压到棋盘中央的敌人身上了。
const DOCK_W: f32 = 132.0;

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
            // 这里**只有**标题与正文。装备槽在 [`setup_gear_dock`] 那一块，
            // 因为它要能点、能拖，而属性面板整块是 `Pickable::IGNORE` 的
            // （它盖在棋盘上，可拾取会吃掉格子点击）。
            p.spawn((Text::new(""), text_style(10.0, INK), PanelText::Body));
        });
}

/// 装备槽浮层：钉住一尊英雄时，出现在**左侧角色卡的右边**。
///
/// # 三个槽**永远都在**，空格也画出来
///
/// 空槽用 `Pickable::IGNORE` 且文字压暗，但仍然占一行。藏掉空格的话，
/// "这尊还能不能再穿一件"就只能靠玩家记住 `per_god` 是多少——
/// 而那正是装备系统的第一道门槛。三行小字比一句教程便宜。
fn setup_gear_dock(mut commands: Commands, data: Res<GameData>) {
    // 槽数来自配置（`slots.per_god`，2026-12-04 起它是唯一的件数上限）。
    let rows = usize::from(data.config.equipment.slots.per_god);
    commands
        .spawn((
            GearDockRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(DOCK_LEFT),
                top: Val::Px(DOCK_TOP),
                width: Val::Px(DOCK_W),
                padding: UiRect::all(Val::Px(6.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.92)),
            BorderColor::all(INK_HOT),
            // 根节点不挡点击：它只比棋盘高一点点，挡了就变成"这几格点不动"。
            Pickable::IGNORE,
        ))
        .with_children(|dock| {
            dock.spawn((
                Text::new("装备 0/3"),
                text_style(10.5, INK_HOT),
                Pickable::IGNORE,
                GearDockTitle,
            ));
            // 启动时按配置建满，之后只改内容与 `Inspectable` 的 target。
            //
            // 不在 `refresh_panel` 里动态 spawn：那会在鼠标正悬停于某一行时
            // 销毁并重建它，指针事件落在已经消失的实体上——表现是"点了一下，
            // 面板闪一下又弹回去"，而代码里没有任何一处报错。
            for slot in 0..rows {
                let mut row = dock.spawn((
                    GearRow(slot),
                    Node {
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(Val::Px(5.0), Val::Px(2.0)),
                        border_radius: BorderRadius::all(Val::Px(3.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.10, 0.15, 0.22, 0.90)),
                    // 空槽不可拾取（由 `refresh_panel` 逐帧改）。
                    Pickable::IGNORE,
                ));
                attach(&mut row, Target::Gear { gear: 0, god: 0 });
                // 装备行自己的一套手势。挂在 `attach` 之后：
                // 双击的第二次点击会先被 `pin_click` 翻成"取消钉住"，
                // 随后 `gear_double_click` 把面板钉回这尊英雄——
                // 顺序反过来会让面板在拆卸后立刻收起。
                row.observe(crate::gear_ui::gear_drag_start)
                    .observe(crate::gear_ui::gear_drag_move)
                    .observe(crate::gear_ui::gear_drag_end)
                    .observe(crate::gear_ui::gear_double_click);
                row.with_children(|r| {
                    r.spawn((
                        Text::new(""),
                        text_style(10.0, INK),
                        Pickable::IGNORE,
                        GearRowText(slot),
                    ));
                });
            }
        });
}

/// 面板里的一行装备。`0` 是列表位置，不是 `GearPool` 下标——
/// 同一个位置在换一尊英雄后指向完全不同的装备。
///
/// 字段是 `pub(crate)`：输入模拟器要按位置挑"第几行"去点，
/// 而它不该知道面板的内部布局。
#[derive(Component)]
pub(crate) struct GearRow(pub(crate) usize);

/// 装备行的文字节点。与 [`GearRow`] 分开：文本在子实体上，
/// 父行负责点击区域与背景，两者职责不同。
#[derive(Component)]
pub(crate) struct GearRowText(usize);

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

// 两个查询的过滤器都长着一串 `Without`，但每一个都不是装饰：
// 缺一个就是运行期 `B0001`（两块根节点、正文与装备行、标题与正文各是
// 一组 `&mut Node` / `&mut Text`）。收成类型别名只会让"为什么要有这个
// `Without`"离它要解释的那行更远，所以这里允许类型看起来复杂。
#[allow(clippy::type_complexity)]
#[derive(SystemParam)]
struct PanelNodes<'w, 's> {
    // 两块根节点的 `&mut Node` 必须互相声明互斥：它们都只是"一个 Node"，
    // 调度器无法证明同一实体不会同时带 `PanelRoot` 与 `GearDockRoot`。
    roots: Query<'w, 's, &'static mut Node, (With<PanelRoot>, Without<GearDockRoot>)>,
    dock: Query<'w, 's, &'static mut Node, (With<GearDockRoot>, Without<PanelRoot>)>,
    // `Without` 是给调度器看的：正文文本与装备行文本各是一个 `&mut Text`
    // 查询，不声明互斥的话 Bevy 会在运行期报"两个查询重叠"，
    // 而这在编译期是合法的——最容易拖到实机才发现。
    texts: Query<'w, 's, (&'static PanelText, &'static mut Text), Without<GearRowText>>,
    // 装备行：显隐用 `Display` 而不是 `Visibility`（见 `GearRow` 的说明），
    // 拾取开关也逐帧跟着改——空槽不该吃掉下面那一格的点击。
    gear_rows: Query<
        'w,
        's,
        (
            &'static GearRow,
            &'static mut Node,
            &'static mut Inspectable,
            &'static mut Pickable,
        ),
        (Without<PanelRoot>, Without<GearDockRoot>),
    >,
    gear_texts: Query<
        'w,
        's,
        (
            &'static GearRowText,
            &'static mut Text,
            &'static mut TextColor,
        ),
        Without<PanelText>,
    >,
    dock_title: Query<
        'w,
        's,
        &'static mut Text,
        (
            With<GearDockTitle>,
            Without<PanelText>,
            Without<GearRowText>,
        ),
    >,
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

fn refresh_panel(world: World, mut cache: Local<(Option<Target>, bool, String, Vec<usize>)>) {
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

    // 面板停在装备详情时，装备行要留在原地。
    //
    // 只认 `Target::God` 的话会形成一个死锁：点开一件装备 → 面板切到 Gear
    // → 目标不再是 God → 整列装备行被隐藏 → 玩家想点第二件时，那一行
    // 已经不在了，只能先重新点英雄。面板不该因为"你看了它对的一行"而关掉自己。
    let owner = match target {
        Some(Target::God(id)) => Some(id),
        Some(Target::Gear { god, .. }) => Some(god),
        _ => None,
    };
    let worn: Vec<usize> = owner.map_or_else(Vec::new, |id| gear.worn_on(id));

    if cache.0 == target && cache.1 == insp.is_pinned() && cache.2 == body && cache.3 == worn {
        return;
    }
    *cache = (target, insp.is_pinned(), body.clone(), worn.clone());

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

    // ── 装备槽浮层 ──
    //
    // 只在**钉住/悬停的是一尊上阵英雄（或它身上的一件装备）**时出现。
    // 目标换成手牌、货架、敌人时整块收起：那是别的角色的东西，
    // 摆在这里会让玩家以为"这张手牌也能穿装备"。
    let dock_want = if owner.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut nodes.dock {
        if node.display != dock_want {
            node.display = dock_want;
        }
    }

    // 标题写 `装备 2/3`：份数比"三行里亮着两行"更早被读出来，
    // 而它恰好是"还能不能再穿一件"的直接答案。
    let cap = usize::from(data.config.equipment.slots.per_god);
    for mut t in &mut nodes.dock_title {
        let want = format!("装备 {}/{}", worn.len(), cap);
        if t.0 != want {
            t.0 = want;
        }
    }

    // 装备行：按 `worn_on` 的顺序铺，空槽压暗且**不可拾取**。
    //
    // 顺序必须与 `worn_on` 一致：点击那一行的 `Target::Gear{gear}` 要指向
    // 玩家看到的那一件。自己再排一次（比如按名字）会让"点第三行，
    // 拆下来的是第一件"——而这件事只会在同名多件时发生，极难复现。
    //
    // # 空槽为什么不再用 `Visibility::Hidden`
    //
    // 它只影响渲染，不影响布局：三行空槽照样占掉 48px，于是属性面板的
    // 标题与正文之间永远横着一块黑。而且隐藏的节点在 picking 里是"不存在"
    // 的，那正是我们要的——所以换成 `Pickable::IGNORE` + 压暗文字，
    // 让它**看得见、点不着**，而不是看不见。
    for (row, mut node, mut mark, mut pick) in &mut nodes.gear_rows {
        match (owner, worn.get(row.0).copied()) {
            (Some(god_id), Some(g)) => {
                node.display = Display::Flex;
                *pick = Pickable::default();
                let want = Target::Gear {
                    gear: g,
                    god: god_id,
                };
                if mark.0 != want {
                    mark.0 = want;
                }
            }
            (Some(_), None) => {
                // 有主但这一槽空着：留着行（告诉玩家还有空位），但不吃点击。
                node.display = Display::Flex;
                *pick = Pickable::IGNORE;
            }
            (None, _) => {
                node.display = Display::None;
                *pick = Pickable::IGNORE;
            }
        }
    }
    for (row, mut t, mut color) in &mut nodes.gear_texts {
        match worn.get(row.0).copied() {
            Some(g) => {
                let want = gear_row_label(&gear, g);
                if t.0 != want {
                    t.0 = want;
                }
                color.0 = INK;
            }
            None => {
                // 「空槽」而不是空串：空串会让这一行看起来像"装备名字丢了"。
                if t.0 != "空槽" {
                    t.0 = "空槽".to_string();
                }
                color.0 = INK_DIM;
            }
        }
    }
}

/// 面板标题上的装备名。查不到时给一个能读的占位而不是空串——
/// 空标题会让面板看起来"没打开"，而那正好是"配置里少了这件"的症状。
fn gear_name(pool: &GearPool, index: usize) -> String {
    pool.name_at(index)
        .unwrap_or_else(|| format!("未知装备 #{index}"))
}

/// 装备行的文字：名字（含阶位）+ 它设计给哪个原型。
///
/// 适配原型必须写出来：穿错原型的装备不是不能用，但拿不到全额白值
///（`GearPool::equip` 返回 `Fit::OffProto`）。列表里不写，
/// 玩家只能靠"这件怎么感觉没加成"去猜。
fn gear_row_label(pool: &GearPool, index: usize) -> String {
    let Some(entry) = pool.entries().get(index) else {
        return format!("未知装备 #{index}");
    };
    let name = pool.name_at(index).unwrap_or_default();
    format!("{name}  · {}件", entry.cfg.target_proto.name())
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
        Target::Gear { gear, god } => format!("装备 #{gear} · 英雄 #{god}"),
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
        Target::Gear { gear: index, god } => match roster.gods.iter().find(|g| g.id == god) {
            Some(owner) => (
                format!("装备 · {}", gear_name(gear, index)),
                gear_detail(index, owner.id, &owner.name, data, gear),
            ),
            None => (
                "装备".to_string(),
                "这件装备的穿戴者已经不在场上。".to_string(),
            ),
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
    // 站位与射程并进同一行：面板行数是有预算的，而"为什么它站那儿"
    // 恰好就是射程决定的——两行分开写只会多占一行，读者还得自己连线。
    out.push(format!(
        "定位  {} · {} · 射程{}",
        u.proto_label, u.line, u.range
    ));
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
    // 敌方没有合成进度条（它不是靠玩家那种三格叠卡长大的），所以只给二态。
    //
    // 但"★"有两个来源，属性含义完全不同，必须分开说：
    // BOSS 的 ★ 只是标识（属性仍按本波战力摊分），合成来的 ★ 真的乘了
    // `awake_pv_mult`。写成同一句会让玩家拿"有星但没变强"去解释另一尊
    // "有星且真的变强"的单位——两种事实长得一样，是最难纠正的一类误读。
    out.push(if u.awake_from_merge {
        "觉醒  ★ 合成觉醒（属性已乘觉醒乘区）".to_string()
    } else if u.awake {
        "觉醒  ★ 本房 BOSS 标识（不额外加成）".to_string()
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
    let mut out = gear_body(cfg, g.tier);
    out.push("拖到己方英雄身上装备。".to_string());
    cap(out)
}

/// 装备的白值 / 代价 / 条件 / 当量。手牌里的装备牌与「已穿详情」共用这一段。
///
/// # 为什么必须共用
/// 两处各写一遍的话，某天加一种 `Standing`（例如新增"吸血"）会只在一处生效，
/// 而症状是"卡面写着 +8%，穿上却一点没加"——玩家只会归因成装备坏了。
fn gear_body(cfg: &tog_config::equipment::GearCfg, tier: u8) -> Vec<String> {
    let mut out = Vec::new();
    out.push(format!("{} · T{}", cfg.name, tier));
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
    out
}

/// 已穿上的一件装备：在 [`gear_body`] 之上补「谁的、还能不能动」。
///
/// 这一段才是玩家做决定的地方——要不要拆给别人、这尊还能不能再叠一件。
/// 只写白值的话，面板回答了"它多强"，却没回答"我现在能拿它干什么"。
fn gear_detail(gear: usize, god_id: u32, owner: &str, data: &GameData, pool: &GearPool) -> String {
    let Some(entry) = pool.entries().get(gear) else {
        return format!("装备索引 {gear} 失效：配置里找不到这件。");
    };
    let mut out = gear_body(&entry.cfg, entry.tier);
    out.push("── 穿戴 ──".to_string());
    out.push(format!("穿戴者  {owner}"));
    // 同名上限按**这一尊身上**数，与 `GearPool::equip` 的判定同一口径：
    // 写全局份数会让玩家以为还能再叠，而实际上是他自己已经满了。
    out.push(format!(
        "本尊同名  {} / {} 件",
        entry.worn_by(god_id),
        entry.cfg.stack_limit
    ));
    out.push(format!(
        "库存  {}/{} 份 · 空闲 {}",
        entry.copies,
        entry.cfg.stack_limit,
        entry.free_copies()
    ));
    out.push(if data.config.equipment.slots.removable {
        "双击卸下 · 拖到空地卸下 · 拖到其他英雄身上转移".to_string()
    } else {
        "本局规则不允许拆卸".to_string()
    });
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

    // ── 决策信息在前，数值在后 ──
    //
    // 面板有行数上限（`MAX_LINES`），超出会截断。
    // 装备行已经不在这里了（2026-12-08 搬到角色卡右边的 `GearDockRoot`），
    // 所以上限从 14 放到 17——省下来的三行还给正文。
    // 截断必须落在"属性数值"这一段的尾巴上，不能落在词条/觉醒上：
    // 数值回答"它为什么强"，词条与觉醒回答"我要不要用它、还要不要合它"。
    // 反过来排过一次，结果是面板最后一行写着"…（详见战报）"，
    // 而玩家最需要的"距觉醒还差几张"正好被这句截掉。
    //
    // 词条名从卡池反查：`GodEntry` 只存上阵必需字段，卡面文案留在池里。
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
    // 装备不再写进正文：钉住这尊神时，**左侧角色卡右边**那块浮层就是它
    // （`GearDockRoot`），而且那里能拆、能拖、能看详细属性。同一份信息
    // 写两遍的代价不是多一行字，是玩家会以为"面板上这行是操作入口"，
    // 点了却没反应。
    if god.awake {
        out.push(format!("已觉醒 · 面板 ×{:.2}", session.awake_mult));
    } else {
        let max = session.merge_max;
        let left = max.saturating_sub(god.merges);
        out.push(format!("距觉醒还差 {left} 张同名卡"));
    }
    // 射程必须看得见：它决定"这一尊会不会先冲出去"，而这件事
    // 在战斗里表现为"他怎么半天没打"。玩家读不到这个数，
    // 就只能把它归因成"这个英雄很废"。
    out.push(range_line(god.proto, data));

    out.push("── 战斗属性（含装备/天赋）──".to_string());
    out.extend(stats_lines(&stats, kind));
    out.push(format!("穿透    {:.0}%", stats.pen * 100.0));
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
