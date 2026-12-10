//! 卡牌栏、卡牌商店、体力、天赋册——**门面**。
//!
//! # 为什么拆
//!
//! 这个文件曾经是 5925 行、67 个系统、8 个互不相干的职能。它同时管着
//! 开局牌堆、商店抽卡、卡面绘制、手牌同步、拖拽交互、自动局决策、
//! 装备结算、天赋册——改一处要读完八处，加一种牌要翻三个屏幕。
//!
//! 判据不是行数，是**能不能用一句没有"和"的话说清它负责什么**
//! （`docs/33 §13`）。原文件说不清，所以按职能切开。
//!
//! # 边界
//!
//! | 文件 | 一句话 |
//! |---|---|
//! | [`deck`] | 开局给什么牌、重开怎么复位 |
//! | [`shop`] | 货架上出现哪三张、刷新、补货、买下 |
//! | [`face`] | 一张卡长什么样（英雄 / 装备 / 锦囊 / 效果） |
//! | [`panel`] | 卡牌面板骨架与货架摆放 |
//! | [`hand`] | 手牌实体多退少补与横向排布 |
//! | [`interact`] | 热键、点击、拖拽、选中 |
//! | [`auto`] | 自动演示时的买与刷 |
//! | [`resolve`] | 装备穿戴与特殊牌结算 |
//! | [`refresh`] | 把状态刷到屏幕上、提示行计时 |
//! | [`round`] | 回合开始（体力、货架、天赋） |
//! | [`talent`] | 天赋册与棋手经验 |
//!
//! 本文件只留三样：**共享状态**（[`Shop`] / [`Stamina`] / [`Toast`]）、
//! **系统参数**（`CardWorld` / `CardNodes` / `CardWallet`）、**装配**（[`CardPlugin`]）。
//! 这三样都是"多个职能都要用"，留在门面里才不会让子模块互相依赖。
//!
//! # 数值全在 `economy.ron`
//! 起手 / 上限 / 每回合恢复 / 卡价 / 刷新价 / 卡牌格数都是**平衡数值**，
//! 按 `docs/07 §7` 一律不许写进代码。卡牌域只负责把 `StaminaCfg` 搬上屏幕并执行交易。
//!
//! # 卡面信息从哪来
//! 名称 / 角色 / 机制说明来自 `factions.ron` 的 `gods`；**词条**取本命阵营里
//! 乘法维度一致的那一条（`FactionsFile::native_tag`）；**共鸣**取 `dual_resonance`
//! 里含本阵营的那一对；**战技**直接来自 `god.art`（同一条也进战斗）。
//! 全部现场推导，不在代码里再抄一份词条表——
//! 抄一份的后果不是"多写几行"，是策划改 RON 之后卡面开始撒谎。
//!
//! # 交互约定
//! - `B`：开关商店（也可点右下角按钮）
//! - `F`：刷新候选（花 `reroll_cost` 点体力）
//! - `A`：买第一张买得起的卡
//! - 鼠标点击候选卡：直接买那一张
//!
//! 四个入口都收敛到 [`shop::reroll`] 与 [`shop::buy`] 两个函数，输入层只负责转发——
//! 这样"点击"和"按键"不可能出现两套规则（比如一边检查空位、一边忘了）。

// ── 共享依赖 ──────────────────────────────────────────────────────────
//
// 全部 `pub(crate) use` 是刻意的：子模块统一写 `use super::*;`，
// 这一份清单就是"卡牌域能用什么"的唯一定义。加依赖只改这里一处，
// 不用在十一个子文件里各加一行、也不会有子文件偷偷引入第五个域的东西。

pub(crate) use bevy::ecs::system::SystemParam;
pub(crate) use bevy::prelude::*;
pub(crate) use std::sync::OnceLock;
pub(crate) use std::sync::atomic::AtomicU64;

pub(crate) use crate::board::BoardShape;
pub(crate) use crate::board::Roster;
pub(crate) use crate::board::pantheon_color;
pub(crate) use crate::data::GameData;
pub(crate) use crate::deploy::{DRAG_SLOP, Deploy, DropAt, PlayRequest, cell_at_screen, trace};
pub(crate) use crate::forge::Forge;
pub(crate) use crate::gear::GearPool;
pub(crate) use crate::hud::{INK, INK_DIM, INK_HOT, LINE, PANEL, text_style};
pub(crate) use crate::pilot::Pilot;
pub(crate) use crate::run::Session;
pub(crate) use crate::state::AppState;
pub(crate) use crate::ui::card_text::{card_subtitle, gear_subtitle};
pub(crate) use tog_config::Config;
pub(crate) use tog_config::combat::ProtoKeyCfg;
pub(crate) use tog_config::shop::EffectKind;
pub(crate) use tog_core::shop::{CardKind, PityCfg, PityStreak, Request, ShopTable, Source};

// 卡牌域的三个家，在这里汇成一个门面——`crate::cards::X` 的历史路径全部照旧。
// 值对象与 Face 组件同住 `components::card`（它们是组件的载荷），
// 全局唯一的两份状态（卡池、手牌投影）在 `resources::card`。
pub(crate) use crate::components::card::{Card, EffectCard, GearCard, HandCard};
pub(crate) use crate::resources::card::{CardPool, Hand};

// ── 子模块 ────────────────────────────────────────────────────────────

mod auto;
mod deck;
mod face;
mod hand;
mod interact;
mod panel;
mod refresh;
mod resolve;
mod round;
mod shop;
mod talent;

#[cfg(test)]
mod tests;

// 每个子模块的项回收到门面：兄弟模块靠 `use super::*;` 拿到它们，
// 外部照旧写 `crate::cards::X`。被跨模块调用的项在各自文件里标 `pub(crate)`——
// 这是 bin crate，`pub(crate)` 就是"整个程序可见"，再收窄只会让门面导不出来。
pub(crate) use auto::*;
pub(crate) use deck::*;
pub(crate) use face::*;
pub(crate) use hand::*;
pub(crate) use interact::*;
pub(crate) use panel::*;
pub(crate) use refresh::*;
pub(crate) use resolve::*;
pub(crate) use round::*;
pub(crate) use shop::*;
pub(crate) use talent::*;

// ── 共享状态 ──────────────────────────────────────────────────────────

/// 商店。
///
/// # 这里存的每一样东西都有消费者
///
/// `turn` / `reroll_count` 进种子；`held` 决定持有上限；`table` 决定阶位与类别；
/// `pity` 决定保底。少一样，对应的机制就静默失效——
/// 而"商店偶尔不出好牌"这种症状，没人会怀疑到"种子少了一个分量"头上。
#[derive(Resource)]
pub struct Shop {
    /// 是否展开。
    pub open: bool,
    /// 候选卡（已买走的位留 `None`，不塌缩——位置固定，玩家才不会扑空）。
    pub offers: Vec<Option<Card>>,
    /// 本局已推进的回合数。进种子，也当保底的"波"计数。
    pub turn: u32,
    /// 同一回合内第几次刷新。进种子——少了它，同一回合连刷会得到同一手牌。
    pub reroll_count: u32,
    /// 本局已补过几次货（买走一格补一格）。
    ///
    /// 进种子的第四个分量。少了它，同一回合连买两张会补出两张一样的牌——
    /// `turn` / `reroll_count` 在那两次之间一个都没变。
    pub refills: u32,
    /// 刚买走、等着补货的格子下标。
    ///
    /// [`shop::buy`] 只记账，补货由 [`shop::refill_purchased`] 结算：`buy` 有三个调用点，
    /// 其中"点卡面"那个 observer 拿不到卡池与棋手，把补货塞进 `buy`
    /// 就要给它再加四个参数——而 `ctx.rs` 的规矩是不靠 allow 绕过参数上限。
    pub(crate) pending_refill: Vec<usize>,
    /// 每尊神本局已持有几张（手牌 + 场上）。
    pub held: std::collections::HashMap<String, u8>,
    /// 每尊神的持有上限（`shop.ron` 的 `pools.hero_hold_cap`）。
    pub(crate) hold_cap: u8,
    /// 阶位 × 类别概率表。
    pub(crate) table: ShopTable,
    /// 保底计数。
    pub(crate) pity: PityStreak,
    /// 货架格数（来自 `economy.ron` 的 `shop.candidates`）。
    pub(crate) offer_count: usize,
    /// 局种子。固定是为了截图与录像可复现，与战斗的确定性约束同一条理由。
    pub(crate) run_seed: u64,
}

impl Shop {
    /// 第一张买得起且还在货架上的卡。
    pub(crate) fn affordable(&self, stamina: u32) -> Option<usize> {
        self.offers
            .iter()
            .position(|o| o.as_ref().is_some_and(|c| c.cost <= stamina))
    }
}

/// 体力：回合内的行动资源。
///
/// # 为什么它派生了 `Reflect`，而 `Shop` / `Roster` 没有
///
/// 调试面板（`delegates/inspector.rs`）要能直接改体力——它是整备页最常调的
/// 旋钮，而"改一个数就得改 RON 重启"把反馈周期拉到了分钟级。
///
/// 四个字段全是 `u32`，加 `Reflect` 是零成本。`Shop` 要能反射就得让
/// `ShopTable` / `PityStreak` / `Card` 跟着派生，`Roster` 更是直接嵌着
/// `tog_core` 的 `GodEntry`——而规则层的零依赖是硬约束（`docs/32`）。
/// **不为一个调试窗口去改数据模型**，这是那条边界的具体应用。
#[derive(Resource, Reflect)]
#[reflect(Resource)]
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
    /// 是不是一条"没做成"的提示。
    ///
    /// 三类提示混用同一条时，玩家读到的都是"有字冒出来"：
    /// "已购入 关胜"和"上阵已满"长得一样。拒绝必须一眼可辨——
    /// 玩家的第一反应是"我这一下有没有生效"，颜色回答的就是这个问题。
    pub warn: bool,
    /// 是不是一条庆祝提示（觉醒）。金色，比普通提示多停一会儿。
    pub awake: bool,
}

impl Toast {
    /// 显示一条提示。
    pub(crate) fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.ttl = 2.6;
        self.warn = false;
        self.awake = false;
    }

    /// 显示一条"没做成"的提示。
    pub(crate) fn warn(&mut self, text: impl Into<String>) {
        self.show(text);
        self.warn = true;
        // 拒绝要多留一会儿：它附带一条"接下来该怎么做"，
        // 而玩家此刻正在疑惑，读得比平常慢。
        self.ttl = 3.4;
    }

    /// 显示一条"觉醒"提示。
    ///
    /// 第三态的理由：觉醒是一局里最重的一次正反馈，如果它和"已购入 关胜"
    /// 同色同字号，玩家会把它当成又一条流水账滑过去。金色 + 更长的停留
    /// 是这一件事配得上的分量。
    pub(crate) fn awake(&mut self, text: impl Into<String>) {
        self.show(text);
        self.awake = true;
        self.ttl = 4.2;
    }
}

pub(crate) use crate::components::card::{
    CardBorder, CardRoot, CardUi, EffectFace, GearFace, HandEmptyHint, HandRoot, HeroFace, InHand,
    InShop, OfferBg, PilotBookBody, PilotBookButton, PilotBookRoot, PilotUpgradeButton, ShopButton,
    ShopRoot, ShopRow, SlotIndex, TrickFace,
};

// ── 系统参数 ──────────────────────────────────────────────────────────
//
// 卡牌侧有这么两包东西：**看清一屏要读的** 与 **按键能改的**。
// 它们的字段几乎一样，差别就在可写性上——而这个差别不能抹掉：
// 把两者合成一个带 `ResMut` 的结构体，`refresh_card_ui` 就会被迫声明
// 写权限，于是它和任何读商店/手牌的系统都不能并行，
// 而"重画一屏"本来只需要读。
//
// 同名的字段放在两个包里是刻意的：一侧读、一侧写，读者一眼看得出
// "这个系统能改什么"。

/// 卡牌 UI 的只读来源。
#[derive(SystemParam)]
pub(crate) struct CardWorld<'w> {
    /// 商店候选与开关。
    pub(crate) shop: Res<'w, Shop>,
    /// 体力。
    pub(crate) stamina: Res<'w, Stamina>,
    /// 棋手（阶位上限与人口）。
    pub(crate) pilot: Res<'w, Pilot>,
    /// 配置与规则。
    pub(crate) data: Res<'w, GameData>,
    /// 提示行。
    pub(crate) toast: Res<'w, Toast>,
}

/// 卡牌 UI 的节点查询。
///
/// 三个查询，一个带 `&mut`。它们只在一个系统里用——收成一份之后，
/// `refresh_card_ui` 的签名只剩"读什么、改什么"，与业务顺序无关的东西不再占位置。
///
/// 曾经还有 `shop_row` 与 `offer_cards` 两项（"货架整排重建时要删的那批实体"），
/// 随整排重建一起删掉了：现在货架的增删归 `sync_shop_entities`，
/// 它自己开查询——**一个系统要删的实体，应该由删它的那个系统查**。
#[derive(SystemParam)]
pub(crate) struct CardNodes<'w, 's> {
    /// 商店面板根节点（显隐）。
    pub(crate) root: Query<'w, 's, &'static mut Node, With<ShopRoot>>,
    /// 卡面上的文字。
    pub(crate) texts: Query<'w, 's, (&'static CardUi, &'static mut Text, &'static mut TextColor)>,
    /// 候选卡的底色（买得起 / 买不起）。
    ///
    /// `Without<CardUi>` 是必需的：这两个查询都碰 `&mut Text`/背景色一类的东西，
    /// 只有互相声明"不含对方的标记"才能让 Bevy 静态证明不冲突。
    pub(crate) offer_bgs:
        Query<'w, 's, (&'static OfferBg, &'static mut BackgroundColor), Without<CardUi>>,
}

/// 按键能改的卡牌状态。
///
/// 与 [`CardWorld`] 的区别只有一处：这里的商店、手牌、体力、提示是 `ResMut`。
#[derive(SystemParam)]
pub(crate) struct CardWallet<'w> {
    /// 商店候选与开关。
    pub(crate) shop: ResMut<'w, Shop>,
    /// 手牌栏。
    pub(crate) hand: ResMut<'w, Hand>,
    /// 体力。
    pub(crate) stamina: ResMut<'w, Stamina>,
    /// 提示行。
    pub(crate) toast: ResMut<'w, Toast>,
    /// 牌池（买卡时按它取配置）。
    pub(crate) pool: Res<'w, CardPool>,
    /// 配置与规则。
    pub(crate) data: Res<'w, GameData>,
    /// 棋手：买经验时改它，买卡时读阶位上限。
    pub(crate) pilot: Res<'w, Pilot>,
    /// 阵容：买卡前要确认还有空位。
    pub(crate) roster: Res<'w, Roster>,
}

// ── 装配 ──────────────────────────────────────────────────────────────

/// 卡牌插件。
pub struct CardPlugin;

impl Plugin for CardPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreStartup, init_cards)
            // 四个"事实 → 表现"的 observer。这是本项目第一次用 `On<Add<T>>`：
            // 卡面不再由 spawn 点构造，而是由"这张牌被放进了世界"这件事触发。
            // 收益是**加一种牌不用改任何 spawn 点**——写个新 Face 组件，
            // 再挂一个 observer 就够了。
            .add_observer(on_hero_face_added)
            .add_observer(on_gear_face_added)
            .add_observer(on_effect_face_added)
            .add_observer(on_trick_face_added)
            .add_message::<SpecialPlay>()
            .add_message::<EquipRequest>()
            .add_systems(Startup, setup_card_ui)
            .add_systems(
                Update,
                (
                    // 买卡 / 买经验读的是 `Sync` 刚写好的刷新价与手牌格，
                    // 所以它们排在同一组里，顺序由 `FlowPlugin` 的
                    // `configure_sets(Update, (Derive, Input).chain())` 统一声明。
                    card_hotkeys.in_set(crate::state::SimSet::Input),
                    buy_pilot_xp.in_set(crate::state::SimSet::Input),
                    pilot_book_hotkey.in_set(crate::state::SimSet::Input),
                    // 非英雄牌的结算与买卡同一个时序：都在 `Input` 组、
                    // 都在 `refresh_card_ui` 之前，于是"牌用掉了"与
                    // "手牌栏重画"在同一帧里成立。
                    // 放到 `Derive` 组会让手牌栏晚一帧更新——玩家看到
                    // 那张牌还在原地闪一下，然后消失。
                    resolve_special_plays.in_set(crate::state::SimSet::Input),
                    // 装备牌的结算。与上面同一个组、同一条理由（都在 `Input`、
                    // 都在 `refresh_card_ui` 之前）。
                    resolve_equip_requests.in_set(crate::state::SimSet::Input),
                    // 自动局里没人点牌，所以非英雄牌要靠这一条自动用掉。
                    // 排在结算之前（同一组内靠插入顺序）——不保证也只是一帧的事。
                    auto_use_special.in_set(crate::state::SimSet::Input),
                    // 起手没有英雄牌，自动局必须先买人才能开战。
                    // 与布阵共用 `TOG_AUTO_DEPLOY`：能自动布阵的人才谈得上自动买牌。
                    auto_buy.in_set(crate::state::SimSet::Input),
                    // 买不到才刷：排在 `auto_buy` 之后，同一帧里"能买就不刷"由
                    // `auto_refresh` 自己的判据保证（它也调 `auto_buy_pick`）。
                    auto_refresh.in_set(crate::state::SimSet::Input),
                    // 补货排在所有买卡入口之后、刷新**之前**。
                    //
                    // 前后各有一个理由，缺一条都会丢单：
                    // - 在买卡之后：同一帧内买走 → 补上，玩家看不到空位。
                    // - 在刷新之前：`reroll_offers` 会清空补货队列（整排换掉，
                    //   旧下标已无意义）。排在刷新之后的话，同一帧里
                    //   "买一张 → 自动刷一次"就等于把那格的补货吞掉。
                    //   实测正是这个顺序丢了 8 单补货（13 次成交只补了 5 次）。
                    refill_purchased
                        .in_set(crate::state::SimSet::Input)
                        .after(card_hotkeys)
                        .after(auto_buy)
                        .before(auto_refresh),
                    sync_talent_effects.in_set(crate::state::SimSet::Derive),
                    sync_roster_capacity.in_set(crate::state::SimSet::Derive),
                    // 手牌与货架：先对齐实体（多退少补），再排布局，最后才轮到
                    // 其他 UI 刷新。三者必须**串行**：布局要读到本帧补建的实体，
                    // 而 `Commands` 是延迟的——`chain()` 会在中间插一次
                    // `apply_deferred`，这就是它必须在这里而不是并列的原因。
                    //
                    // `SimSet::Project` 是这四条的另一条前提：它们读的是
                    // `Hand` / `Shop` 的**本帧终值**，所以必须排在所有写规则的
                    // 系统之后。此前这四条不在任何集里，顺序由注册顺序碰巧决定
                    // ——"买一张、下一帧才上屏"就是那条隐含顺序失守时的症状。
                    (
                        sync_hand_entities,
                        sync_hand_layout,
                        sync_shop_entities,
                        refresh_card_ui,
                    )
                        .chain()
                        .in_set(crate::state::SimSet::Project),
                    refresh_pilot_book.in_set(crate::state::SimSet::Project),
                    debug_open_talent_book,
                    // 描边读 `Roster` / `Deploy`，写在卡面实体上——同一条"读终值"。
                    sync_card_edges.in_set(crate::state::SimSet::Project),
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
