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
//! # 卡面信息从哪来
//! 名称 / 角色 / 机制说明来自 `factions.ron` 的 `gods`；**词条**取本命阵营里
//! 乘法维度一致的那一条（`FactionsFile::native_tag`）；**共鸣**取 `dual_resonance`
//! 里含本阵营的那一对。全部现场推导，不在代码里再抄一份词条表——
//! 抄一份的后果不是"多写几行"，是策划改 RON 之后卡面开始撒谎。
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

use crate::board::pantheon_color;
use crate::data::GameData;
use crate::deploy::Deploy;
use crate::hud::{INK, INK_DIM, INK_HOT, LINE, PANEL, text_style};
use crate::pilot::Pilot;
use crate::state::AppState;
use tog_config::combat::{DamageKindCfg, ProtoKeyCfg};

/// 面板圆角。
const RADIUS: f32 = 6.0;

/// 商店面板底色：比普通面板更实。
///
/// 弹出层浮在棋盘正上方，0.78 的透明会让棋盘线穿过来，三张卡的边界就糊了。
/// 普通 HUD 面板贴在四角的暗背景上，可以透；弹出层必须压住底下。
const SHOP_PANEL: Color = Color::srgba(0.02, 0.03, 0.06, 0.96);

/// 卡面底色（可买）。
const CARD_BG: Color = Color::srgba(0.09, 0.11, 0.18, 0.94);

/// 买不起的卡：压暗而不是隐藏，玩家要看得见"差多少"。
const POOR_BG: Color = Color::srgba(0.06, 0.07, 0.10, 0.94);

/// 空槽（只有商店会有：买走的位留着，方便记"我买的是第几张"）。
const EMPTY_BG: Color = Color::srgba(0.14, 0.16, 0.22, 0.30);

/// 卡名用的近白色。比 `INK` 更亮，因为它压在花色底板上。
const CARD_NAME: Color = Color::srgb(0.97, 0.96, 0.93);

/// 一张可招募的神祇卡。
///
/// 字段全是**卡面要显示的东西**，不是规则数据：等级、血量、倍率都不在这里，
/// 那些在 `tog-core` 与 `config/*.ron`。卡是"招募入口"，不是单位快照。
#[derive(Clone, Debug)]
pub struct Card {
    /// 神名。
    pub name: String,
    /// 阵营 id（`Confucian` / `Buddhist` …）。
    ///
    /// 卡面显示的是单字名，但"打出到棋盘"要构造 `PantheonView`（需要 id 查配色），
    /// 单字名反查会撞名——8 个阵营的单字在改动后不一定唯一。
    pub pantheon_id: String,
    /// 阵营单字名（儒 / 释 / 道 …）。
    pub pantheon: String,
    /// 阵营全名（礼乐·儒门）——底部色带用。
    pub pantheon_full: String,
    /// 角色（核心 / 辅助 / 战术）。
    pub role: String,
    /// 属性原型（战士/法师/坦克/刺客/游侠/辅助）。
    ///
    /// 这是**卡面要写的第二个身份**，也是唯一一个会进战斗的身份：
    /// 角色（核心/辅助/战术）决定它在阵营里的位置，原型决定它怎么打。
    pub proto: ProtoKeyCfg,
    /// 原型的展示名，形如 `法师 · 法术`。
    ///
    /// 伤害类型目前在原型表里（`combat.ron` 的 `damage`），不在这里再存一份枚举：
    /// 卡面只需要一句话，存成渲染好的字符串比存两个字段少一次同步。
    pub proto_label: String,
    /// 本命词条名（礼序 / 轮转 / 丹成 …）。
    pub tag: String,
    /// 机制说明（一句话，来自配置的 `note`）。
    pub note: String,
    /// 所属共鸣名。没有配对时为空串。
    pub resonance: String,
    /// 立绘底色（跟随阵营）。
    pub color: Color,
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
/// 再加过滤器，现在多加一层只会让"为什么商店里只有这几张"变成需要解释的问题。
#[derive(Resource)]
pub struct CardPool(Vec<Card>);

impl CardPool {
    /// 按神名反查原始卡。
    ///
    /// 下阵要把单位还原成卡，而 `GodEntry` 只留了上阵必需字段（名字/阵营/等级/位置）。
    /// 卡面要显示的词条、共鸣、说明都在卡池里——不在这里查，就得把卡的全部字段
    /// 复制进 `GodEntry`，两处副本迟早不一致。
    pub(crate) fn by_name(&self, name: &str) -> Option<&Card> {
        self.0.iter().find(|c| c.name == name)
    }
}

#[cfg(test)]
impl CardPool {
    pub(crate) fn for_test(cards: Vec<Card>) -> Self {
        Self(cards)
    }
}

/// 卡牌栏。固定 `hand_slots` 格，空格用 `None` 表示。
///
/// 存储仍是定长槽位：**槽位是规则，卡面是表现**。玩家看得见的只有手里那几张，
/// 但"还能不能再拿一张"必须有个确定的上限，否则 `buy()` 的判定就没有依据。
/// 空槽不上屏（见 [`spawn_hand_row`]），这是表现层的选择，不是规则层的。
#[derive(Resource)]
pub struct Hand {
    /// 槽位。
    pub slots: Vec<Option<Card>>,
}

impl Hand {
    /// 第一个空槽。
    pub(crate) fn free_slot(&self) -> Option<usize> {
        self.slots.iter().position(Option::is_none)
    }

    /// 手里的实牌，按槽位顺序。
    pub(crate) fn cards(&self) -> impl Iterator<Item = &Card> {
        self.slots.iter().filter_map(Option::as_ref)
    }

    /// 已占用的格数。
    pub(crate) fn len(&self) -> usize {
        self.cards().count()
    }

    /// 取走某一槽的卡（打出）。
    pub(crate) fn take(&mut self, slot: usize) -> Option<Card> {
        self.slots.get_mut(slot).and_then(Option::take)
    }

    /// 放回一张卡（下阵回收）。满时返回 `false`，卡不落地。
    pub(crate) fn push(&mut self, card: Card) -> bool {
        match self.free_slot() {
            Some(slot) => {
                self.slots[slot] = Some(card);
                true
            }
            None => false,
        }
    }

    /// 手牌的内容指纹。变了才重建卡面。
    fn signature(&self) -> String {
        self.cards()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join("|")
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
    pub(crate) fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.ttl = 2.6;
    }
}

/// 卡牌 UI 的文本格子。
///
/// 与 `hud.rs` 的 `HudSlot` 同构：一个枚举 + 一次查询，避开 N 个 `Without<…>` 链。
/// 卡面里的字**不在这里**——卡是动态重建的实体树，字随卡走，
/// 不需要每帧比字符串（见 [`spawn_card`]）。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum CardUi {
    /// 体力数字。
    Stamina,
    /// 体力说明（下回合 +N）。
    StaminaHint,
    /// 商店标题右侧的提示行。
    Toast,
}

/// 商店候选卡的背景，随"买得起 / 买不起"变色。
#[derive(Component, Clone, Copy)]
struct OfferBg(usize);

/// 商店根节点：只切 `Display`，不重建整棵子树。
#[derive(Component)]
struct ShopRoot;

/// 商店候选行。买完/刷新后整行重建——卡面内容变了，改文本没有意义。
#[derive(Component)]
struct ShopRow;

/// 手牌行。有牌才建，牌变了就整行重建。
///
/// 为什么不保留 `hand_slots` 个空槽、只切换显隐：
/// 空槽会把手牌栏撑成一排"还没抽到的位子"，玩家的第一眼是"我缺了 7 张"，
/// 而不是"我手里有 1 张"。参考图里手牌是**按持有量生长**的，不是棋盘格。
#[derive(Component)]
struct HandRoot;

/// 手牌卡根实体。重建时要按它清场——只清卡，不清栏。
///
/// 带槽位索引：点击要回写"哪一格被选中"，而卡面是按实牌顺序铺的，
/// 中间可能有空槽，不能用铺排序号当槽位。
#[derive(Component)]
struct HandCard(usize);

/// 商店按钮。
#[derive(Component)]
struct ShopButton;

/// 上一次建卡面时用的内容指纹。变了才重建。
#[derive(Resource, Default)]
struct UiSig {
    hand: Option<String>,
    shop: Option<String>,
}

/// 卡牌插件。
pub struct CardPlugin;

impl Plugin for CardPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreStartup, init_cards)
            .init_resource::<UiSig>()
            .add_systems(Startup, setup_card_ui)
            .add_systems(
                Update,
                (
                    card_hotkeys,
                    buy_pilot_xp,
                    sync_roster_capacity,
                    refresh_card_ui,
                    tick_toast,
                ),
            )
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
    let cfg = data.config.economy.stamina;
    let factions = &data.config.factions;

    let mut pool = Vec::new();
    for pantheon in &factions.pantheons {
        // 本命词条与共鸣是**阵营级**的，四尊神共用同一个。
        // 逐神写一份只会让 RON 变成四倍长，而且改一处漏三处。
        let tag = factions
            .native_tag(pantheon)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let resonance = factions
            .resonance_of(&pantheon.id)
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let color = pantheon_color(&pantheon.id);
        for god in &pantheon.gods {
            // 原型的伤害类型是卡面信息里唯一"玩家必须知道、但不写在名字里"的一条：
            // 法师打的是抗性，物理系打的是物防。不写出来的话，
            // 玩家会拿"攻击 68 的坦克"去比"法术 129 的法师"，然后得出错误的强弱结论。
            let proto = data.config.combat.prototype(god.proto).unwrap_or_else(|| {
                panic!(
                    "原型 {:?} 不在 combat.ron（Config::validate 本应拦住）",
                    god.proto
                )
            });
            pool.push(Card {
                name: god.name.clone(),
                pantheon_id: pantheon.id.clone(),
                pantheon: pantheon.name.clone(),
                pantheon_full: pantheon.full_name.clone(),
                role: role_name(&god.role),
                proto: god.proto,
                proto_label: format!("{} · {}", god.proto.name(), damage_name(proto.damage)),
                tag: tag.clone(),
                note: god.note.clone(),
                resonance: resonance.clone(),
                color,
                cost: cfg.card_cost,
            });
        }
    }
    let pool_len = pool.len();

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

    // 起手两张：一张只够看清"手牌栏长什么样"，两张才有取舍——
    // 棋盘留了 3 个空位，手里有 2 张时玩家第一回合就要决定"先上哪一尊"。
    let mut slots = vec![None; usize::from(cfg.hand_slots)];
    for (i, slot) in slots.iter_mut().take(2).enumerate() {
        if let Some(card) = pool.get(i) {
            *slot = Some(card.clone());
        }
    }
    // 开发期开关：`TOG_DEMO_HAND=n` 直接塞 n 张不同的牌。
    // 折叠只在 7~8 张时才发生，而"买到 8 张"要按 7 次 A——人手验证可以，
    // 截图验证不行。和 `TOG_DEMO_LEVELS` 同一条理由：可复现的画面才是证据。
    if let Ok(n) = std::env::var("TOG_DEMO_HAND") {
        let n = n.parse::<usize>().unwrap_or(0).min(slots.len());
        for (i, slot) in slots.iter_mut().enumerate().take(n) {
            *slot = pool.get(i % pool.len().max(1)).cloned();
        }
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
    commands.insert_resource(Pilot::from_config(&data.config));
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

/// 伤害类型 → 中文。
fn damage_name(kind: DamageKindCfg) -> &'static str {
    match kind {
        DamageKindCfg::Physical => "物理",
        DamageKindCfg::Magical => "法术",
    }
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

// ── 卡面 ──────────────────────────────────────────────────────────────

/// 卡面的几何参数，全部由卡宽等比推出。
///
/// 手牌 112 宽、商店 132 宽：两处必须"看起来是同一张卡"，
/// 所以比例只写一份。写两套写死的尺寸，改一处另一处就走形。
#[derive(Clone, Copy)]
struct CardMetrics {
    /// 卡宽。
    w: f32,
    /// 卡高。
    h: f32,
    /// 立绘区高。
    portrait: f32,
    /// 名字字号。
    name: f32,
    /// 正文字号。
    body: f32,
    /// 底部色带高。
    band: f32,
}

impl CardMetrics {
    fn of(w: f32) -> Self {
        Self {
            w,
            h: w * 1.46,
            portrait: w * 0.60,
            name: w * 0.125,
            body: w * 0.082,
            band: w * 0.145,
        }
    }
}

/// 把颜色按比例压暗。立绘底板与底部色带是"同一个阵营色、两个明度"，
/// 用同一个函数推，色相就不会在两处漂移。
fn shade(color: Color, k: f32) -> Color {
    let l = LinearRgba::from(color);
    Color::linear_rgb(l.red * k, l.green * k, l.blue * k)
}

/// 画一张卡，返回根实体。
///
/// 版式照参考图从上到下四段：
/// ```text
/// ┌──────────────┐
/// │(3)     立绘  │  ← 左上角能量角标 + 阵营单字水印
/// │     孔子      │  ← 名字压在立绘下沿
/// ├──────────────┤
/// │ 词条 礼序     │  ← 中下：词条 / 机制说明 / 共鸣
/// │ 位次加成源…   │
/// │ 共鸣 礼法自然  │
/// ├──────────────┤
/// │   礼乐·儒门   │  ← 底部阵营色带
/// └──────────────┘
/// ```
///
/// `margin_left` 是给手牌折叠用的负外边距（见 [`hand_step`]）。
/// `offer` 为 `Some(i)` 时挂点击观察者——只有商店的卡能点着买：
/// 手牌点了没有语义（打出还没做），给手牌挂观察者只会骗玩家去点。
fn spawn_card(
    commands: &mut Commands,
    card: &Card,
    w: f32,
    affordable: bool,
    margin_left: f32,
    offer: Option<usize>,
    selected: bool,
) -> Entity {
    let m = CardMetrics::of(w);

    let root = commands
        .spawn((
            Node {
                width: Val::Px(m.w),
                height: Val::Px(m.h),
                margin: UiRect::left(Val::Px(margin_left)),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(if selected { 2.0 } else { 1.0 })),
                border_radius: BorderRadius::all(Val::Px(7.0)),
                ..default()
            },
            BackgroundColor(if affordable { CARD_BG } else { POOR_BG }),
            // 选中用金色描边 + 加粗：折叠状态下每张卡只露出 80% 宽，
            // 换个底色反而看不出来，边框是唯一"每张都完整可见"的边。
            BorderColor::all(if selected {
                INK_HOT
            } else {
                shade(card.color, 0.95)
            }),
            Pickable::default(),
        ))
        .id();

    // ① 立绘区
    let portrait = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(m.portrait),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(shade(card.color, 0.52)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();

    // 没有美术资源时，一个低透明度的大字比一块纯色更像"立绘占位"：
    // 纯色卡一眼看不出是哪一家，大字一眼就是。
    commands.spawn((
        Text::new(card.pantheon.clone()),
        text_style(m.portrait * 0.56, Color::srgba(1.0, 1.0, 1.0, 0.09)),
        Pickable::IGNORE,
        ChildOf(portrait),
    ));

    // 名字牌：压在立绘下沿。半透明黑底是必须的——
    // 亮阵营色（道门的金）上直接写白字，对比度只有 2:1 上下，读不清。
    let plate = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                height: Val::Px(m.portrait * 0.38),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.04, 0.58)),
            Pickable::IGNORE,
            ChildOf(portrait),
        ))
        .id();
    commands.spawn((
        Text::new(card.name.clone()),
        text_style(m.name, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(plate),
    ));

    // 能量角标（左上）。圆形 + 金边：与体力面板同一个强调色，
    // 玩家不需要被告知"这就是要花的东西"。
    let badge = m.w * 0.21;
    let badge_node = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(3.0),
                top: Val::Px(3.0),
                width: Val::Px(badge),
                height: Val::Px(badge),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Percent(50.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.04, 0.07, 0.94)),
            BorderColor::all(INK_HOT),
            Pickable::IGNORE,
            ChildOf(portrait),
        ))
        .id();
    commands.spawn((
        Text::new(card.cost.to_string()),
        text_style(m.w * 0.115, INK_HOT),
        Pickable::IGNORE,
        ChildOf(badge_node),
    ));

    // ② 中下：词条与共鸣
    let desc = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                padding: UiRect::new(Val::Px(6.0), Val::Px(6.0), Val::Px(4.0), Val::Px(3.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(1.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.05, 0.09, 0.97)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(card.proto_label.clone()),
        text_style(m.body * 1.04, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    commands.spawn((
        Text::new(if card.tag.is_empty() {
            format!("词条 · {}", card.role)
        } else {
            format!("词条 {}", card.tag)
        }),
        text_style(m.body * 1.04, INK_HOT),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    commands.spawn((
        Text::new(card.note.clone()),
        text_style(m.body, INK),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    if !card.resonance.is_empty() {
        commands.spawn((
            Text::new(format!("共鸣 {}", card.resonance)),
            text_style(m.body * 0.95, INK_DIM),
            Pickable::IGNORE,
            ChildOf(desc),
        ));
    }

    // ③ 底部阵营色带
    let band = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(m.band),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(shade(card.color, 0.82)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(card.pantheon_full.clone()),
        text_style(m.band * 0.52, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(band),
    ));

    if let Some(i) = offer {
        commands
            .entity(root)
            .insert(OfferBg(i))
            .observe(click_offer);
    }
    root
}

/// 手牌卡宽与间距。
const HAND_CARD_W: f32 = 112.0;
const HAND_GAP: f32 = 8.0;

/// 手牌栏的最大跨度（像素）。
///
/// 760 是"两块侧面板之间的净宽"：左面板右缘 248、右面板左缘 1032，中间 784。
/// 写成 100% 会让手牌盖住侧面板——面板里是等级和战报，
/// 手牌遮住它们等于让玩家在"看牌"和"看队伍"之间二选一。
const HAND_MAX_SPAN: f32 = 760.0;

/// 每张卡前进多少像素。小于卡宽时即折叠（后一张压住前一张的右缘）。
///
/// 折叠不是"超过 N 张就折"——那个 N 会随窗口宽度失效。这里直接解：
/// 总宽超了就把间距压到"正好铺满 [`HAND_MAX_SPAN`]"，压到负值自然开始叠。
/// 于是 8 张时每张露 92px（约 82%），再多也不会溢出屏幕。
fn hand_step(n: usize, w: f32) -> f32 {
    if n <= 1 {
        return w + HAND_GAP;
    }
    let total = n as f32 * w + (n - 1) as f32 * HAND_GAP;
    if total <= HAND_MAX_SPAN {
        w + HAND_GAP
    } else {
        (HAND_MAX_SPAN - w) / (n - 1) as f32
    }
}

/// 把当前手牌铺进栏里。调用前必须先清掉旧的卡（见 [`refresh_card_ui`]）。
fn fill_hand(commands: &mut Commands, root: Entity, hand: &Hand, selected: Option<usize>) {
    let n = hand.len();
    if n == 0 {
        commands.spawn((
            Text::new("手牌为空 · 按 B 打开商店"),
            text_style(13.0, INK_DIM),
            Pickable::IGNORE,
            ChildOf(root),
        ));
        return;
    }

    let step = hand_step(n, HAND_CARD_W);
    let mut shown = 0usize;
    for (slot, card) in hand.slots.iter().enumerate() {
        let Some(card) = card else {
            continue;
        };
        // 折叠的落地方式是**负外边距**，不是把卡缩小：
        // 卡宽一致，字就不会一张大一张小；叠起来只压住右缘，名字仍然露着。
        let margin = if shown == 0 { 0.0 } else { step - HAND_CARD_W };
        let card_e = spawn_card(
            commands,
            card,
            HAND_CARD_W,
            true,
            margin,
            None,
            selected == Some(slot),
        );
        commands
            .entity(card_e)
            .insert((ChildOf(root), HandCard(slot)))
            .observe(click_hand_card);
        shown += 1;
    }
}

/// 把当前货架铺进行里。
fn fill_shop(commands: &mut Commands, row: Entity, shop: &Shop, stamina: &Stamina) {
    let m = CardMetrics::of(132.0);
    for (i, offer) in shop.offers.iter().enumerate() {
        match offer {
            Some(card) => {
                let card_e = spawn_card(
                    commands,
                    card,
                    132.0,
                    card.cost <= stamina.current,
                    0.0,
                    Some(i),
                    false,
                );
                commands.entity(card_e).insert(ChildOf(row));
            }
            None => {
                // 买走的位留着不塌缩：位置固定，玩家才不会觉得"刷新后牌跳了位"。
                let box_e = commands
                    .spawn((
                        Node {
                            width: Val::Px(m.w),
                            height: Val::Px(m.h),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: BorderRadius::all(Val::Px(7.0)),
                            ..default()
                        },
                        BackgroundColor(EMPTY_BG),
                        BorderColor::all(LINE),
                        OfferBg(i),
                        Pickable::default(),
                        ChildOf(row),
                    ))
                    .id();
                commands.spawn((
                    Text::new("已购入"),
                    text_style(13.0, INK_DIM),
                    Pickable::IGNORE,
                    ChildOf(box_e),
                ));
            }
        }
    }
}

// ── UI 骨架 ────────────────────────────────────────────────────────────

/// 建三块固定界面：底部手牌栏、右下体力、居中商店。
///
/// 全部绝对定位：UI 要像参考图那样"浮在战场上"，就不能占掉中间那块给棋盘。
/// 手牌和货架的**内容**不在这里建——它们随买卖变化，由 [`refresh_card_ui`]
/// 按内容指纹重建，骨架只建一次。
fn setup_card_ui(mut commands: Commands) {
    // ── 手牌栏：底部居中，空容器，卡由 refresh 填 ──
    commands.spawn((
        HandRoot,
        Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(14.0),
            left: Val::Px(0.0),
            width: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::FlexEnd,
            ..default()
        },
        Pickable::IGNORE,
    ));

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
                top: Val::Percent(9.0),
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
                    width: Val::Px(452.0),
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

                // 货架行：位置固定在标题与提示之间，卡由 refresh 填
                panel.spawn((
                    ShopRow,
                    Node {
                        column_gap: Val::Px(10.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    Pickable::IGNORE,
                ));

                // 操作提示
                panel.spawn((
                    Text::new("F 刷新（1 体力）    A 买第一张    点击卡片直接买    B 关闭"),
                    text_style(12.0, INK_DIM),
                ));
            });
        });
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

/// 点手牌 = 选中/取消选中。
///
/// 选中之后点棋盘格子才会放置；这是两段式，而不是"点一下牌直接飞到一个空位"——
/// 自走棋的乐趣在站位，替玩家选位置等于把这一步删掉。
fn click_hand_card(
    event: On<PointerClick>,
    cards: Query<&HandCard>,
    state: Res<State<AppState>>,
    hand: Res<Hand>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    let Ok(card) = cards.get(event.entity) else {
        return;
    };
    // 重建之后旧实体的 observer 已经随实体消失，这里再验一次槽位，
    // 防止"点了一张已经被打出去的牌"把选中态指回空槽。
    if hand.slots.get(card.0).and_then(Option::as_ref).is_none() {
        return;
    }
    deploy.selected = if deploy.selected == Some(card.0) {
        None
    } else {
        Some(card.0)
    };
    toast.show(if deploy.selected.is_some() {
        "已选中 · 点击己方格布阵"
    } else {
        "已取消选择"
    });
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

/// 每帧：显隐、文本、买得起与否，以及**按内容指纹重建卡面**。
///
/// 为什么重建而不是原地改文本：卡面的信息量来自结构（角标、色带、四段版式），
/// "改一张卡"实际要改六七个节点。买卖是低频事件（一次点击一次重建），
/// 重建的成本远低于维护一套增量更新卡面的逻辑——后者每加一个字段就要多一处同步。
#[allow(clippy::too_many_arguments)]
fn refresh_card_ui(
    shop: Res<Shop>,
    hand: Res<Hand>,
    deploy: Res<Deploy>,
    stamina: Res<Stamina>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
    toast: Res<Toast>,
    mut sig: ResMut<UiSig>,
    mut commands: Commands,
    hand_root: Query<Entity, With<HandRoot>>,
    shop_row: Query<Entity, With<ShopRow>>,
    hand_cards: Query<Entity, With<HandCard>>,
    offer_cards: Query<Entity, With<OfferBg>>,
    mut root: Query<&mut Node, With<ShopRoot>>,
    mut texts: Query<(&CardUi, &mut Text, &mut TextColor)>,
    mut offer_bgs: Query<(&OfferBg, &mut BackgroundColor), Without<CardUi>>,
) {
    // ① 商店显隐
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

    // ② 手牌：内容变了就整行重建
    // 选中态进指纹：它只改变其中一张卡的描边，但卡面是整行重建的，
    // 不把选中算进指纹就永远等不到重建。
    let hand_sig = format!("{}#{:?}", hand.signature(), deploy.selected);
    if sig.hand.as_deref() != Some(hand_sig.as_str()) {
        for entity in &hand_cards {
            commands.entity(entity).despawn();
        }
        if let Some(root_entity) = hand_root.iter().next() {
            fill_hand(&mut commands, root_entity, &hand, deploy.selected);
            sig.hand = Some(hand_sig);
        }
    }

    // ③ 货架：同上。指纹只看"哪几张、还剩几张"，
    //    买得起买不起不进指纹——那只改底色，进指纹会让每次体力变化都重建整排。
    let shop_sig = shop
        .offers
        .iter()
        .map(|o| o.as_ref().map_or("-", |c| c.name.as_str()))
        .collect::<Vec<_>>()
        .join("|");
    if sig.shop.as_deref() != Some(shop_sig.as_str()) {
        for entity in &offer_cards {
            commands.entity(entity).despawn();
        }
        if let Some(row_entity) = shop_row.iter().next() {
            fill_shop(&mut commands, row_entity, &shop, &stamina);
            sig.shop = Some(shop_sig);
        }
    }

    // ④ 固定文本
    for (slot, mut text, mut color) in &mut texts {
        let (next, ink) = match *slot {
            CardUi::Stamina => (
                format!("体力 {}/{}", stamina.current, stamina.max),
                if stamina.current == 0 {
                    INK_DIM
                } else {
                    INK_HOT
                },
            ),
            // 棋手等级放在这里而不是单独开一块面板：它和体力是同一笔预算，
            // 分两块放会让玩家以为它们是两件事。
            CardUi::StaminaHint => (
                format!(
                    "下回合 +{} · {} Lv{}（人口 {}）",
                    stamina.per_turn,
                    pilot.name(&data.config),
                    pilot.level(),
                    pilot.deploy_cap(&data.config)
                ),
                INK_DIM,
            ),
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

    // ⑤ 买得起 / 买不起只改卡底亮度，不重建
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
fn grant_stamina(
    mut stamina: ResMut<Stamina>,
    mut pilot: ResMut<Pilot>,
    data: Res<GameData>,
    mut toast: ResMut<Toast>,
) {
    let before = stamina.current;
    let level_before = pilot.level();
    stamina.current = (stamina.current + stamina.per_turn).min(stamina.max);
    let gained = stamina.current - before;

    // 棋手的保底经验与体力在**同一个入口**结算（`docs/16 §1.1` 的第一条轨）。
    // 另开一个系统也能跑，但两处的时序迟早对不上，
    // 而症状是"偶尔少 2 点经验"——这种偏差不会报错，只会让配平表慢慢失真。
    let ups = pilot.add_xp(data.config.pilot.xp_per_wave, &data.config);

    if let Some(up) = ups.last() {
        toast.show(format!(
            "棋手升到 Lv{}：人口上限 {} 人",
            up.level,
            pilot.deploy_cap(&data.config)
        ));
        println!(
            "棋手：Lv{level_before} → Lv{}（+{} 经验），人口上限 {}",
            up.level,
            data.config.pilot.xp_per_wave,
            pilot.deploy_cap(&data.config)
        );
    } else if gained > 0 {
        toast.show(format!("新回合：体力 +{gained}"));
        println!(
            "新回合：体力 {before} → {} / {}",
            stamina.current, stamina.max
        );
    } else {
        toast.show("新回合：体力已满");
    }
}

/// 花体力买棋手经验（`E` 键）。
///
/// 这是"公共投资 vs 私兵"在操作层的落点：按一次 E 就少买一张牌。
/// 所以提示里必须同时给出**代价与收益**，否则玩家会把升级当成免费的。
fn buy_pilot_xp(
    keys: Res<ButtonInput<KeyCode>>,
    mut stamina: ResMut<Stamina>,
    mut pilot: ResMut<Pilot>,
    data: Res<GameData>,
    mut toast: ResMut<Toast>,
) {
    if !keys.just_pressed(KeyCode::KeyE) {
        return;
    }
    let cfg = &data.config.economy.stamina;
    if pilot.progress.is_max() {
        toast.show("棋手已满级（Lv6）");
        return;
    }
    if stamina.current < cfg.xp_cost {
        toast.show(format!("体力不足：买经验要 {} 点", cfg.xp_cost));
        return;
    }
    stamina.current -= cfg.xp_cost;
    // 花掉的体力在提示里换算成"牌"：3 点一张，2 点一次经验。
    // 不换算的话，玩家感觉不到"升一级 = 少买一张牌"。
    let ups = pilot.add_xp(cfg.xp_per_buy, &data.config);
    match ups.last() {
        Some(up) => {
            toast.show(format!(
                "棋手 Lv{}（-{} 体力）：人口上限 {} 人",
                up.level,
                cfg.xp_cost,
                pilot.deploy_cap(&data.config)
            ));
            println!(
                "棋手升至 Lv{}：人口 {} / 商店 {} 阶",
                up.level,
                pilot.deploy_cap(&data.config),
                pilot.tier_cap(&data.config)
            );
        }
        None => {
            let left = pilot.to_next(&data.config).unwrap_or(0);
            toast.show(format!(
                "棋手经验 +{}（-{} 体力），还差 {left}",
                cfg.xp_per_buy, cfg.xp_cost
            ));
        }
    }
}

/// 阵容容量跟着棋手等级走。
///
/// 只放大不缩小：已经站在场上的单位不能因为"等级算错了"被踢下去——
/// 那会让玩家在战斗中凭空少一个人，而找不到原因。
fn sync_roster_capacity(
    mut roster: ResMut<crate::board::Roster>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
) {
    let cap = usize::from(pilot.deploy_cap(&data.config));
    if cap > roster.capacity {
        roster.capacity = cap;
        println!("人口上限提升到 {cap}（棋手 Lv{}）", pilot.level());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(cost: u32) -> Card {
        Card {
            name: "试".to_string(),
            pantheon_id: "Confucian".to_string(),
            pantheon: "儒".to_string(),
            pantheon_full: "礼乐·儒门".to_string(),
            role: "核心".to_string(),
            proto: ProtoKeyCfg::Mage,
            proto_label: "法师 · 法术".to_string(),
            tag: "礼序".to_string(),
            note: "位次加成源".to_string(),
            resonance: "礼法自然".to_string(),
            color: Color::srgb(0.78, 0.26, 0.22),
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

    /// 六张以内不重叠：间距就是卡宽 + 间距本身。
    #[test]
    fn 手牌六张以内不折叠() {
        for n in 1..=6 {
            assert!(
                (hand_step(n, HAND_CARD_W) - (HAND_CARD_W + HAND_GAP)).abs() < 1e-3,
                "{n} 张时不该折叠"
            );
        }
    }

    /// 超宽之后按公式压缩：既不溢出上限，也不缩成一堆。
    #[test]
    fn 手牌超宽时折叠且不溢出() {
        let n = 8usize;
        let step = hand_step(n, HAND_CARD_W);
        assert!(step < HAND_CARD_W, "八张必须开始重叠");
        let span = (n - 1) as f32 * step + HAND_CARD_W;
        assert!(
            span <= HAND_MAX_SPAN + 1e-3,
            "折叠后总宽 {span} 不该超过上限"
        );
        assert!(
            span + HAND_CARD_W + HAND_GAP > HAND_MAX_SPAN,
            "折叠后应尽量铺满，别缩成一堆"
        );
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
