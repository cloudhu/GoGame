//! 卡牌栏、卡牌商店、体力。
//!
//! # 这三样为什么在一个模块里
//! 它们共享同一条因果链：**体力 → 买卡 → 进卡牌栏**。拆成三个模块后，
//! "体力够不够"这条判定会被迫跨越三个模块的边界，读代码的人要在三处来回跳。
//! 放在一起之后，`buy()` 一个函数就能读完整个交易，也没有对外暴露新的可变入口。
//!
//! # 为什么数值全在 `economy.ron`
//! 起手 / 上限 / 每回合恢复 / 卡价 / 刷新价 / 卡牌格数都是**平衡数值**，
//! 按 `docs/07 §7` 一律不许写进代码。本文件只负责把 `StaminaCfg` 搬上屏幕并执行交易。
//!
//! # 交互约定
//! - `B`：开关商店（也可点右下角按钮）
//! - `F`：刷新候选（花 `reroll_cost` 点体力）
//! - `A`：买第一张买得起的卡
//! - 鼠标点击候选卡：直接买那一张
//!
//! 四个入口都收敛到 [`reroll`] 与 [`buy`] 两个函数，输入层只负责转发——
//! 这样"点击"和"按键"不可能出现两套规则（比如一边检查空位、一边忘了）。

use bevy::prelude::*;

use crate::data::GameData;
use crate::hud::{INK, INK_DIM, INK_HOT, LINE, PANEL, text_style};
use crate::state::AppState;

/// 面板圆角。
const RADIUS: f32 = 6.0;

/// 商店面板底色：比普通面板更实。
///
/// 弹出层浮在棋盘正上方，0.78 的透明会让棋盘线穿过来，三张卡的边界就糊了。
/// 普通 HUD 面板贴在四角的暗背景上，可以透；弹出层必须压住底下。
const SHOP_PANEL: Color = Color::srgba(0.02, 0.03, 0.06, 0.96);

/// 卡面底色（可买）。
const CARD_BG: Color = Color::srgba(0.09, 0.11, 0.18, 0.94);

/// 空槽底色：比可买卡更透明，一眼能看出"这里还能放"。
const EMPTY_BG: Color = Color::srgba(0.16, 0.18, 0.26, 0.35);

/// 买不起的卡：压暗而不是隐藏，玩家要看得见"差多少"。
const POOR_BG: Color = Color::srgba(0.08, 0.09, 0.12, 0.86);

/// 一张可招募的神祇卡。
#[derive(Clone, Debug)]
pub struct Card {
    /// 神名。
    pub name: String,
    /// 阵营单字名（儒 / 释 / 道 …）。
    pub pantheon: String,
    /// 角色（核心 / 辅助 / 战术）。
    pub role: String,
    /// 价格（体力）。
    pub cost: u32,
}

impl Card {
    /// 卡面副行：`儒 · 核心`。
    fn subtitle(&self) -> String {
        format!("{} · {}", self.pantheon, self.role)
    }
}

/// 卡池：配置里全部 8 阵营 × 4 尊神。
///
/// 不预先分池、不按流派过滤——阵营锁定（`factions.ron` 的 `faction_lock`）落地时
/// 再加过滤器，现在多加一层只会让"为什么商店里只有这几个"变成需要解释的问题。
#[derive(Resource)]
pub struct CardPool(Vec<Card>);

/// 卡牌栏。固定 `hand_slots` 格，空格用 `None` 表示。
#[derive(Resource)]
pub struct Hand {
    /// 槽位。
    pub slots: Vec<Option<Card>>,
}

impl Hand {
    /// 第一个空槽。
    fn free_slot(&self) -> Option<usize> {
        self.slots.iter().position(Option::is_none)
    }

    /// 已占用的格数。
    fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }
}

/// 商店。
#[derive(Resource)]
pub struct Shop {
    /// 是否展开。
    pub open: bool,
    /// 候选卡（已买走的位留 `None`，不塌缩——位置固定，玩家才不会扑空）。
    pub offers: Vec<Option<Card>>,
    /// xorshift 状态。固定种子：截图与录像可复现，和战斗的确定性约束同一条理由。
    rng: u64,
}

impl Shop {
    /// 第一张买得起且还在货架上的卡。
    fn affordable(&self, stamina: u32) -> Option<usize> {
        self.offers
            .iter()
            .position(|o| o.as_ref().is_some_and(|c| c.cost <= stamina))
    }
}

/// 体力：回合内的行动资源。
#[derive(Resource)]
pub struct Stamina {
    /// 当前值。
    pub current: u32,
    /// 上限。
    pub max: u32,
    /// 每回合恢复。
    pub per_turn: u32,
    /// 刷新一次的费用。
    pub reroll_cost: u32,
}

/// 一行临时提示（"体力不足" / "手牌已满" / "回合开始"）。
///
/// 用 `ttl` 自减而不是队列：这些提示的语义是"刚刚发生了什么"，
/// 堆叠三条只会让玩家一条都读不到。
#[derive(Resource, Default)]
pub struct Toast {
    /// 文本。
    pub text: String,
    /// 剩余秒数。
    pub ttl: f32,
}

impl Toast {
    /// 显示一条提示。
    fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.ttl = 2.6;
    }
}

/// 卡牌 UI 的文本格子。
///
/// 与 `hud.rs` 的 `HudSlot` 同构：一个枚举 + 一次查询，避开 N 个 `Without<…>` 链。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum CardUi {
    /// 卡牌栏第 n 格。
    Hand(usize),
    /// 商店第 n 个候选。
    Offer(usize),
    /// 体力数字。
    Stamina,
    /// 体力说明（下回合 +N）。
    StaminaHint,
    /// 商店标题右侧的提示行。
    Toast,
}

/// 商店候选卡的背景，随"买得起 / 买不起 / 已买走"变色。
#[derive(Component, Clone, Copy)]
struct OfferBg(usize);

/// 商店根节点：只切 `Display`，不重建整棵子树。
#[derive(Component)]
struct ShopRoot;

/// 商店按钮。
#[derive(Component)]
struct ShopButton;

/// 卡牌插件。
pub struct CardPlugin;

impl Plugin for CardPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreStartup, init_cards)
            .add_systems(Startup, setup_card_ui)
            .add_systems(Update, (card_hotkeys, refresh_card_ui, tick_toast))
            // 开战就收摊：战斗阶段按 A/F/B 不应该还在买卡
            .add_systems(OnEnter(AppState::Battle), |mut shop: ResMut<Shop>| {
                shop.open = false;
            })
            // 回合推进：离开结算 = 进入下一回合，体力在这里恢复
            .add_systems(OnExit(AppState::Reward), grant_stamina);
    }
}

/// 从配置建卡池、手牌、商店、体力。
fn init_cards(mut commands: Commands, data: Res<GameData>) {
    let mut pool = Vec::new();
    for pantheon in &data.config.factions.pantheons {
        for god in &pantheon.gods {
            pool.push(Card {
                name: god.name.clone(),
                pantheon: pantheon.name.clone(),
                role: role_name(&god.role),
                cost: data.config.economy.stamina.card_cost,
            });
        }
    }
    let pool_len = pool.len();

    let cfg = data.config.economy.stamina;
    let mut shop = Shop {
        open: std::env::var("TOG_SHOP").is_ok(),
        offers: Vec::new(),
        rng: 0x5EED_0C0F_FEE1_D00D,
    };
    reroll_offers(
        &mut shop,
        &pool,
        data.config.economy.shop.candidates as usize,
    );

    // 起手带一张：不是"送卡"，是让卡牌栏在空手牌和有卡之间有个中间态——
    // 三个全空槽看不出"槽"是什么形状，三个全满又看不出"还能再拿"。
    let mut slots = vec![None; usize::from(cfg.hand_slots)];
    if let Some(first) = pool.first() {
        slots[0] = Some(first.clone());
    }

    let hand_count = slots.iter().filter(|s| s.is_some()).count();
    commands.insert_resource(CardPool(pool));
    commands.insert_resource(Hand { slots });
    commands.insert_resource(shop);
    commands.insert_resource(Stamina {
        current: cfg.start,
        max: cfg.max,
        per_turn: cfg.per_turn,
        reroll_cost: cfg.reroll_cost,
    });
    commands.insert_resource(Toast::default());

    println!(
        "卡牌：池 {pool_len} 张 / 手牌 {}/{} / 体力 {}/{}（每回合 +{}）",
        hand_count, cfg.hand_slots, cfg.start, cfg.max, cfg.per_turn
    );
}

/// `Core` / `Support` / `Tactic` → 中文。配置用英文枚举，界面上不该出现英文。
fn role_name(role: &str) -> String {
    match role {
        "Core" => "核心",
        "Support" => "辅助",
        "Tactic" => "战术",
        other => other,
    }
    .to_string()
}

/// 重掷候选。买走的位会被重新填满——刷新是"重开货架"，不是"补货"。
fn reroll_offers(shop: &mut Shop, pool: &[Card], count: usize) {
    if pool.is_empty() {
        shop.offers = vec![None; count];
        return;
    }
    let mut picked: Vec<usize> = Vec::with_capacity(count);
    while picked.len() < count {
        let i = (next_u64(&mut shop.rng) % pool.len() as u64) as usize;
        // 同一次刷新不出重复卡：三张一样的卡没有取舍，只有错觉
        if !picked.contains(&i) {
            picked.push(i);
        }
        // 池子比货架还小时允许重复，否则死循环
        if picked.len() >= pool.len() && picked.len() < count {
            break;
        }
    }
    shop.offers = picked.into_iter().map(|i| Some(pool[i].clone())).collect();
    shop.offers.resize(count, None);
}

/// xorshift64*。用 15 行换掉一个 rand 依赖，且种子可控。
fn next_u64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// 开关商店。所有入口（B 键、右下角按钮）都必须走这里。
///
/// 抽出来不是为了少两行，是为了让"点击"和"按键"共享同一条路径：
/// 两处各写一遍 `open = !open` 时，只要有人给其中一处加了"战斗阶段不许开"，
/// 另一处就会绕过它，而这类分歧在测试里几乎看不出来。
fn toggle_shop(shop: &mut Shop, toast: &mut Toast) {
    shop.open = !shop.open;
    toast.show(if shop.open {
        "商店已打开"
    } else {
        "商店已关闭"
    });
}

/// 刷新：扣费、重掷、提示。所有刷新入口都必须走这里。
fn reroll(shop: &mut Shop, pool: &[Card], stamina: &mut Stamina, toast: &mut Toast, count: usize) {
    if stamina.current < stamina.reroll_cost {
        toast.show(format!("体力不足，刷新要 {} 点", stamina.reroll_cost));
        return;
    }
    stamina.current -= stamina.reroll_cost;
    reroll_offers(shop, pool, count);
    toast.show("货架已刷新");
}

/// 购买：检查空位与体力、移动卡、扣费。所有购买入口都必须走这里。
fn buy(shop: &mut Shop, hand: &mut Hand, stamina: &mut Stamina, toast: &mut Toast, index: usize) {
    let Some(Some(card)) = shop.offers.get(index).cloned() else {
        toast.show("这个位置已经买走了");
        return;
    };
    let Some(slot) = hand.free_slot() else {
        toast.show("卡牌栏已满（先把牌打出去）");
        return;
    };
    if stamina.current < card.cost {
        toast.show(format!("体力不足：需要 {} 点", card.cost));
        return;
    }
    stamina.current -= card.cost;
    hand.slots[slot] = Some(card.clone());
    shop.offers[index] = None;
    toast.show(format!("已购入 {}", card.name));
    println!(
        "购入 {}（{}）· 体力 → {}",
        card.name,
        card.subtitle(),
        stamina.current
    );
}

// ── UI ────────────────────────────────────────────────────────────────

/// 建三块界面：底部卡牌栏、右下体力、居中商店。
///
/// 全部绝对定位：UI 要像参考图那样"浮在战场上"，就不能占掉中间那块给棋盘。
fn setup_card_ui(mut commands: Commands, hand: Res<Hand>) {
    let slots = hand.slots.len();

    // ── 卡牌栏：底部居中 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(16.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(8.0),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|bar| {
            for i in 0..slots {
                bar.spawn(card_box(104.0, 74.0)).with_children(|slot| {
                    // 两张文本叠在同一个槽里：名字在上，阵营在下。
                    // 用 Column 排，避免依赖绝对定位的像素对齐。
                    slot.spawn((
                        Text::new("空位"),
                        text_style(13.0, INK_DIM),
                        CardUi::Hand(i),
                    ));
                });
            }
        });

    // ── 体力：右下 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(12.0),
                width: Val::Px(150.0),
                padding: UiRect::all(Val::Px(10.0)),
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
        .with_children(|panel| {
            panel.spawn((
                Text::new("体力 8/12"),
                text_style(20.0, INK_HOT),
                CardUi::Stamina,
            ));
            panel.spawn((
                Text::new("下回合 +3"),
                text_style(12.0, INK_DIM),
                CardUi::StaminaHint,
            ));
        });

    // ── 商店按钮：右下、体力上方 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(84.0),
                width: Val::Px(150.0),
                height: Val::Px(34.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(LINE),
            ShopButton,
        ))
        .with_children(|b| {
            b.spawn((Text::new("卡牌商店  B"), text_style(13.0, INK)));
        })
        .observe(click_shop_button);

    // ── 商店面板：居中偏上，默认收起 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(16.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            ShopRoot,
            Pickable::IGNORE,
        ))
        .with_children(|wrap| {
            wrap.spawn((
                Node {
                    width: Val::Px(468.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    ..default()
                },
                BackgroundColor(SHOP_PANEL),
                BorderColor::all(LINE),
                Pickable::IGNORE,
            ))
            .with_children(|panel| {
                // 标题行：左边标题，右边提示
                panel
                    .spawn((
                        Node {
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|row| {
                        row.spawn((Text::new("卡牌商店"), text_style(16.0, INK_HOT)));
                        row.spawn((Text::new(""), text_style(12.0, INK_DIM), CardUi::Toast));
                    });

                // 候选卡
                panel
                    .spawn((
                        Node {
                            column_gap: Val::Px(10.0),
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|row| {
                        for i in 0..3 {
                            row.spawn((card_box(132.0, 96.0), OfferBg(i)))
                                .with_children(|card| {
                                    card.spawn((
                                        Text::new("—"),
                                        text_style(14.0, INK),
                                        CardUi::Offer(i),
                                    ));
                                })
                                .observe(click_offer);
                        }
                    });

                // 操作提示
                panel.spawn((
                    Text::new("F 刷新（1 体力）    A 买第一张    点击卡片直接买    B 关闭"),
                    text_style(12.0, INK_DIM),
                ));
            });
        });
}

/// 统一卡盒样式：底色 + 细边 + 圆角 + 内边距，内容纵向排列。
fn card_box(width: f32, height: f32) -> (Node, BackgroundColor, BorderColor) {
    (
        Node {
            width: Val::Px(width),
            height: Val::Px(height),
            padding: UiRect::all(Val::Px(8.0)),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            row_gap: Val::Px(2.0),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(RADIUS)),
            ..default()
        },
        BackgroundColor(CARD_BG),
        BorderColor::all(LINE),
    )
}

// ── 输入 ──────────────────────────────────────────────────────────────

/// 快捷键：B 开关 / F 刷新 / A 买。只在 `Ready` 生效。
fn card_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    pool: Res<CardPool>,
    mut shop: ResMut<Shop>,
    mut hand: ResMut<Hand>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<Toast>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    if keys.just_pressed(KeyCode::KeyB) {
        shop.open = !shop.open;
        toast.show(if shop.open {
            "商店已打开"
        } else {
            "商店已关闭"
        });
        return;
    }
    if *state.get() != AppState::Ready || !shop.open {
        return;
    }
    if keys.just_pressed(KeyCode::KeyF) {
        let count = shop.offers.len();
        reroll(&mut shop, &pool.0, &mut stamina, &mut toast, count);
    }
    if keys.just_pressed(KeyCode::KeyA)
        && let Some(i) = shop.affordable(stamina.current)
    {
        buy(&mut shop, &mut hand, &mut stamina, &mut toast, i);
    }
}

/// 点商店按钮 = 按 B。
fn click_shop_button(_: On<PointerClick>, mut shop: ResMut<Shop>, mut toast: ResMut<Toast>) {
    toggle_shop(&mut shop, &mut toast);
}

/// 点候选卡 = 买那一张。
///
/// `PointerClick` 是实体事件，`event.entity` 就是被点中的实体。
/// 这里用 `Query<&OfferBg>` 反查下标——不把下标塞进 `PointerClick` 里，
/// 因为那是引擎类型，塞不进去。
fn click_offer(
    event: On<PointerClick>,
    offers: Query<&OfferBg>,
    mut shop: ResMut<Shop>,
    mut hand: ResMut<Hand>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<Toast>,
) {
    let Ok(bg) = offers.get(event.entity) else {
        return;
    };
    buy(&mut shop, &mut hand, &mut stamina, &mut toast, bg.0);
}

// ── 每帧刷新 ──────────────────────────────────────────────────────────

/// 文本与显隐。内容没变就不写（与 `hud.rs` 同一条理由：重写会触发文本重排）。
#[allow(clippy::too_many_arguments)]
fn refresh_card_ui(
    shop: Res<Shop>,
    hand: Res<Hand>,
    stamina: Res<Stamina>,
    toast: Res<Toast>,
    mut root: Query<&mut Node, With<ShopRoot>>,
    mut texts: Query<(&CardUi, &mut Text, &mut TextColor)>,
    mut offer_bgs: Query<(&OfferBg, &mut BackgroundColor)>,
) {
    // ① 显隐
    let want = if shop.open {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut root {
        if node.display != want {
            node.display = want;
        }
    }

    // ② 文本
    for (slot, mut text, mut color) in &mut texts {
        let (next, ink) = match *slot {
            CardUi::Hand(i) => hand.slots.get(i).map_or_else(
                || ("空位".to_string(), INK_DIM),
                |c| match c {
                    Some(card) => (format!("{}\n{}", card.name, card.subtitle()), INK),
                    None => ("空位".to_string(), INK_DIM),
                },
            ),
            CardUi::Offer(i) => shop.offers.get(i).map_or_else(
                || ("已购\n".to_string(), INK_DIM),
                |o| match o {
                    Some(card) => (
                        format!("{}\n{}\n{} 体", card.name, card.subtitle(), card.cost),
                        if card.cost <= stamina.current {
                            INK
                        } else {
                            INK_DIM
                        },
                    ),
                    None => ("已购\n".to_string(), INK_DIM),
                },
            ),
            CardUi::Stamina => (
                format!("体力 {}/{}", stamina.current, stamina.max),
                if stamina.current == 0 {
                    INK_DIM
                } else {
                    INK_HOT
                },
            ),
            CardUi::StaminaHint => (format!("下回合 +{}", stamina.per_turn), INK_DIM),
            CardUi::Toast => (
                if toast.ttl > 0.0 {
                    toast.text.clone()
                } else {
                    format!("手牌 {}/{}", hand.len(), hand.slots.len())
                },
                INK_DIM,
            ),
        };
        if text.0 != next {
            text.0 = next;
        }
        if color.0 != ink {
            color.0 = ink;
        }
    }

    // ③ 候选卡底色：买得起 / 买不起 / 已买走
    for (bg, mut color) in &mut offer_bgs {
        let want = match shop.offers.get(bg.0) {
            Some(Some(card)) if card.cost <= stamina.current => CARD_BG,
            Some(Some(_)) => POOR_BG,
            _ => EMPTY_BG,
        };
        if color.0 != want {
            color.0 = want;
        }
    }
}

/// 提示计时。
fn tick_toast(time: Res<Time>, mut toast: ResMut<Toast>) {
    if toast.ttl <= 0.0 {
        return;
    }
    toast.ttl -= time.delta_secs();
    if toast.ttl < 0.0 {
        toast.ttl = 0.0;
        toast.text.clear();
    }
}

/// 回合推进：离开结算 = 新回合开始，恢复体力。
fn grant_stamina(mut stamina: ResMut<Stamina>, mut toast: ResMut<Toast>) {
    let before = stamina.current;
    stamina.current = (stamina.current + stamina.per_turn).min(stamina.max);
    let gained = stamina.current - before;
    if gained > 0 {
        toast.show(format!("新回合：体力 +{gained}"));
        println!(
            "新回合：体力 {before} → {} / {}",
            stamina.current, stamina.max
        );
    } else {
        toast.show("新回合：体力已满");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(cost: u32) -> Card {
        Card {
            name: "试".to_string(),
            pantheon: "儒".to_string(),
            role: "核心".to_string(),
            cost,
        }
    }

    fn shop_with(cost: u32) -> Shop {
        Shop {
            open: true,
            offers: vec![Some(card(cost)), None, None],
            rng: 0x1234_5678,
        }
    }

    /// `slots` 格、前 `filled` 格有卡。
    fn hand(slots: usize, filled: usize) -> Hand {
        let mut s = vec![None; slots];
        for slot in s.iter_mut().take(filled) {
            *slot = Some(card(9));
        }
        Hand { slots: s }
    }

    fn stamina(current: u32) -> Stamina {
        Stamina {
            current,
            max: 12,
            per_turn: 3,
            reroll_cost: 1,
        }
    }

    #[test]
    fn buy_moves_card_and_spends_stamina() {
        let mut shop = shop_with(3);
        let mut hand = hand(3, 0);
        let mut st = stamina(8);
        let mut toast = Toast::default();

        buy(&mut shop, &mut hand, &mut st, &mut toast, 0);

        assert_eq!(st.current, 5, "应扣 3 点体力");
        assert!(hand.slots[0].is_some(), "卡应进第一格");
        assert!(shop.offers[0].is_none(), "货架该位置应清空");
    }

    #[test]
    fn buy_refuses_when_hand_full() {
        let mut shop = shop_with(3);
        let mut hand = hand(3, 3);
        let mut st = stamina(12);

        buy(&mut shop, &mut hand, &mut st, &mut Toast::default(), 0);

        assert_eq!(st.current, 12, "手牌满时不该扣体力");
        assert!(shop.offers[0].is_some(), "手牌满时货架不该清空");
    }

    #[test]
    fn buy_refuses_when_stamina_short() {
        let mut shop = shop_with(3);
        let mut hand = hand(3, 0);
        let mut st = stamina(2);

        buy(&mut shop, &mut hand, &mut st, &mut Toast::default(), 0);

        assert_eq!(st.current, 2, "体力不足时不该扣");
        assert!(hand.slots[0].is_none(), "体力不足时不该进手牌");
    }

    #[test]
    fn reroll_charges_and_refills() {
        let pool: Vec<Card> = (1..=6).map(card).collect();
        let mut shop = shop_with(3);
        let mut st = stamina(5);

        reroll(&mut shop, &pool, &mut st, &mut Toast::default(), 3);

        assert_eq!(st.current, 4, "刷新应扣 1 点");
        assert_eq!(shop.offers.len(), 3, "货架应补满");
        assert!(shop.offers.iter().all(Option::is_some), "三格都该有卡");
    }

    #[test]
    fn reroll_refuses_when_stamina_short() {
        let pool: Vec<Card> = (1..=6).map(card).collect();
        let mut shop = shop_with(3);
        let mut st = stamina(0);
        let before: Vec<Option<Card>> = shop.offers.clone();

        reroll(&mut shop, &pool, &mut st, &mut Toast::default(), 3);

        assert_eq!(st.current, 0, "体力不足时不该扣");
        assert_eq!(shop.offers.len(), before.len());
    }

    #[test]
    fn affordable_picks_the_first_buyable() {
        let mut shop = shop_with(5);
        shop.offers[1] = Some(card(2));
        assert_eq!(shop.affordable(3), Some(1), "5 买不起，应选中第 2 张");
        assert_eq!(shop.affordable(5), Some(0), "够钱时先买第一张");
        assert_eq!(shop.affordable(1), None, "都买不起时返回 None");
    }
}
