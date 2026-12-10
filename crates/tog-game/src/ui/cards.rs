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
//! | [`intent`] | 手势层能发出的三类请求（开锦囊 / 用效果 / 穿装备） |
//! | [`autoplay`] | 自动演示时的买与刷 |
//! | [`trick`] | 锦囊牌的消费者：开一张，得一张效果牌 |
//! | [`effect`] | 效果牌的消费者：把载荷落进账本 |
//! | [`effects`] | 七种效果载荷各自的落点，一种一个文件 |
//! | [`equip`] | 装备牌的消费者：穿到某尊身上 |
//! | [`refresh`] | 把状态刷到屏幕上、提示行计时 |
//! | [`round`] | 回合开始（体力、货架、天赋） |
//! | [`talent`] | 天赋册与棋手经验 |
//!
//! 三种"非布阵牌"各有自己的消费者，互不相识（`docs/38 §2.3`）：
//! 加一种牌 = 加一条消息 + 一个文件，已有的消费者一行不动。
//!
//! 本文件只留三样：**共享状态**（[`Shop`] / [`Stamina`] / [`Toast`]）、
//! **系统参数**（[`CardWallet`]）、**装配**（[`CardPlugin`]）。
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
pub(crate) use crate::rand::Rng;
pub(crate) use crate::run::Session;
pub(crate) use crate::state::AppState;
pub(crate) use crate::ui::card_text::{card_subtitle, gear_subtitle};
pub(crate) use tog_config::Config;
pub(crate) use tog_config::combat::ProtoKeyCfg;
pub(crate) use tog_config::shop::EffectKind;
pub(crate) use tog_config::ui::{ToastCfg, UiFile};
pub(crate) use tog_core::shop::{CardKind, PityCfg, PityStreak, Request, ShopTable, Source};

// 卡牌域的三个家，在这里汇成一个门面——`crate::cards::X` 的历史路径全部照旧。
// 值对象与 Face 组件同住 `components::card`（它们是组件的载荷），
// 全局唯一的两份状态（卡池、手牌投影）在 `resources::card`。
pub(crate) use crate::components::card::{Card, EffectCard, GearCard, HandCard};
pub(crate) use crate::resources::card::{CardPool, Hand};

// ── 子模块 ────────────────────────────────────────────────────────────

mod autoplay;
mod deck;
mod edge;
mod effect;
mod effects;
mod equip;
mod face;
mod hand;
mod intent;
mod interact;
mod panel;
mod refresh;
mod round;
mod shop;
mod talent;
mod trick;

#[cfg(test)]
mod tests;

// 每个子模块的项回收到门面：兄弟模块靠 `use super::*;` 拿到它们，
// 外部照旧写 `crate::cards::X`。被跨模块调用的项在各自文件里标 `pub(crate)`——
// 这是 bin crate，`pub(crate)` 就是"整个程序可见"，再收窄只会让门面导不出来。
pub(crate) use autoplay::*;
pub(crate) use deck::*;
pub(crate) use edge::*;
pub(crate) use effect::*;
pub(crate) use equip::*;
pub(crate) use face::*;
pub(crate) use hand::*;
pub(crate) use intent::*;
pub(crate) use interact::*;
pub(crate) use panel::*;
pub(crate) use refresh::*;
pub(crate) use round::*;
pub(crate) use shop::*;
pub(crate) use talent::*;
pub(crate) use trick::*;

// ── 共享状态 ──────────────────────────────────────────────────────────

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

/// 一条提示属于哪一类。
///
/// # 为什么是三态枚举而不是两个 `bool`
///
/// 三态混用同一条时，玩家读到的都是"有字冒出来"："已购入 关胜"和"上阵已满"
/// 长得一样。拒绝必须一眼可辨——玩家的第一反应是"我这一下有没有生效"，
/// 颜色回答的就是这个问题。
///
/// 上一版是两个 `bool`（`warn` / `awake`），四种组合里有两种非法
/// （既是拒绝又是庆祝）。渲染层的 `if awake … else if warn` 只是**碰巧**
/// 没画出错，判定顺序一旦调换，"觉醒提示被画成拒绝"就会出现在画面上。
/// 换成枚举之后，那个状态**不可表达**，不是"约定不去构造它"。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ToastKind {
    /// 普通流水账（"已购入 关胜"）。
    #[default]
    Info,
    /// 没做成（"体力不足"）。玩家的疑惑要靠它回答，所以停得比普通提示久。
    Refused,
    /// 觉醒。一局里最重的一次正反馈，金色且停留最长。
    Awake,
}

impl ToastKind {
    /// 这一类提示停留多久。**唯一的时长表**。
    ///
    /// 三个数在 `config/ui.ron`（`docs/43`）。这里只剩"哪一类读哪个数"，
    /// 而那张表本身有契约测试守着顺序——所以这条 `match` 的职责
    /// 不是"定值"，是**把配置里的三个名字接到三个状态上**。
    ///
    /// 收 `&ToastCfg` 而不是自己去读 `Config`：调用点有 77 处，
    /// 让每一处都多要一个参数，换来的是"分类与时长在同一个函数里写下去"
    /// 这个性质反而更难看见。
    #[must_use]
    pub(crate) fn secs(self, cfg: &ToastCfg) -> f32 {
        match self {
            Self::Info => cfg.info,
            // 拒绝要多留一会儿：它附带一条"接下来该怎么做"，
            // 而玩家此刻正在疑惑，读得比平常慢。
            Self::Refused => cfg.refused,
            Self::Awake => cfg.awake,
        }
    }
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
    /// 这是哪一类提示。**唯一的分类字段**，时长由它决定。
    pub kind: ToastKind,
    /// 三类提示的停留时长，开局从 `config/ui.ron` 拷一份。
    ///
    /// 存副本而不是每次 `put` 去查 `Config`：`put` 有 77 个调用点，
    /// 让它们各多收一个 `&Config` 是纯粹的噪音。副本只在启动时写一次
    /// （[`Toast::from_config`]），运行期改配置本就无效——配置是启动期的事。
    cfg: ToastCfg,
}

impl Toast {
    /// 按 `config/ui.ron` 构造。**开局唯一的构造入口**。
    ///
    /// `Toast::default()` 仍然可用（测试夹具、没有配置的单测），
    /// 它给的是 `ToastCfg::default()`，与 `ui.ron` 的出厂值一致——
    /// 于是"改了 RON 之后单测全红"这件事不会发生。
    #[must_use]
    pub(crate) fn from_config(ui: &UiFile) -> Self {
        Self {
            cfg: ui.toast,
            ..Self::default()
        }
    }

    /// 显示一条普通提示。
    ///
    /// 三个入口都只是 [`Toast::put`] 的薄壳：分类与时长必须成对写下去，
    /// 分开写就会出现"分类是拒绝、时长还是普通"这种半旧半新的一帧。
    pub(crate) fn show(&mut self, text: impl Into<String>) {
        self.put(ToastKind::Info, text);
    }

    /// 显示一条"没做成"的提示。
    pub(crate) fn warn(&mut self, text: impl Into<String>) {
        self.put(ToastKind::Refused, text);
    }

    /// 显示一条"觉醒"提示。
    pub(crate) fn awake(&mut self, text: impl Into<String>) {
        self.put(ToastKind::Awake, text);
    }

    /// 唯一写入口：分类、文本、时长一起换。
    fn put(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.kind = kind;
        self.ttl = kind.secs(&self.cfg);
        self.text = text.into();
    }
}

pub(crate) use crate::components::card::{
    CardBorder, CardRoot, CardUi, EffectFace, EmptyOfferSlot, GearFace, HandEmptyHint, HandRoot,
    HeroFace, InHand, InShop, OfferBg, PilotBookBody, PilotBookButton, PilotBookRoot,
    PilotUpgradeButton, PlayKind, ShopButton, ShopRoot, ShopRow, SlotIndex, TrickFace,
};

// ── 系统参数 ──────────────────────────────────────────────────────────
//
// 卡牌侧只剩一包：**按键能改的**。
//
// 曾经还有两包只读的（`CardWorld` / `CardNodes`），它们是
// `refresh_card_ui` 一条系统管七件事的产物——包的作用就是把七件事
// 挤进一个签名。那条系统拆成三条之后（`show_shop` / `refresh_card_texts` /
// `tint_offer_bg`），每条只读它必须回应的那几个资源，包就没有存在理由了。
//
// 判据：**参数包不是"整洁"，是把多个职责藏进一个名字。** 拆完还需要的包
// 才是真需要的。`CardWallet` 留下来，是因为它确实是一组同生共死的写权限：
// 买一张牌就是同时改商店、手牌、体力、提示，四者缺一不可。

/// 按键能改的卡牌状态。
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
            .add_message::<OpenTrick>()
            .add_message::<UseEffect>()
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
                    // 非布阵牌的结算与买卡同一个时序：都在 `Input` 组、
                    // 都在 `SimSet::Project` 的四条界面系统之前，于是"牌用掉了"
                    // 与"手牌栏重画"在同一帧里成立。
                    // 放到 `Derive` 组会让手牌栏晚一帧更新——玩家看到
                    // 那张牌还在原地闪一下，然后消失。
                    //
                    // 三条各管一种牌，互不相识：锦囊只读配置 / 等级 / 随机源，
                    // 效果牌要动七处账本，装备牌只动装备池——分成三条之后
                    // 开一张锦囊不必对那七处账本取写权限（`docs/38 §2.3`）。
                    resolve_open_trick.in_set(crate::state::SimSet::Input),
                    resolve_use_effect.in_set(crate::state::SimSet::Input),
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
                    // 手牌与货架：先对齐实体（多退少补），再排布局。
                    //
                    // 三者必须**串行**：布局要读到本帧补建的实体，而 `Commands`
                    // 是延迟的——`chain()` 会在中间插一次 `apply_deferred`，
                    // 这就是它必须在这里而不是并列的原因。
                    //
                    // `SimSet::Project` 是另一条前提：它们读的是 `Hand` / `Shop`
                    // 的**本帧终值**，所以必须排在所有写规则的系统之后。此前
                    // 这几条不在任何集里，顺序由注册顺序碰巧决定——"买一张、
                    // 下一帧才上屏"就是那条隐含顺序失守时的症状。
                    //
                    // 两条 `run_if` 是本轮从 diplopod 学到的（`docs/38 §4`）：
                    // **对账系统不该常驻**。数据没变时它无事可做，而"每帧无条件
                    // 对账"这件事本身就在说：模型和视图从来没有被信任过一致。
                    // diplopod 没有对账系统，因为它的实体就是事实；本项目的事实
                    // 在 `Hand` / `Shop`，于是至少要让对账**只在事实变过时**发生。
                    (
                        sync_hand_entities.run_if(resource_changed::<Hand>),
                        sync_hand_layout.run_if(resource_changed::<Hand>),
                        sync_shop_entities.run_if(resource_changed::<Shop>),
                    )
                        .chain()
                        .in_set(crate::state::SimSet::Project),
                    // 界面刷新：一条系统回答一个问题，触发条件写在装配处。
                    //
                    // 它们曾经是同一条 `refresh_card_ui`（七个问题、两个参数包）。
                    // 拆开之后每条只读它必须回应的资源，于是"什么时候该跑"
                    // 从"反正每帧都跑"变成签名上的一句话——与 diplopod 的
                    // `game_over.run_if(on_message::<GameOver>)` 同一个动作。
                    //
                    // 要排在同步之后：它们画的是**本帧补建**的那批实体。
                    show_shop
                        .run_if(resource_changed::<Shop>)
                        .in_set(crate::state::SimSet::Project)
                        .after(sync_shop_entities),
                    tint_offer_bg
                        .run_if(resource_changed::<Shop>.or_else(resource_changed::<Stamina>))
                        .in_set(crate::state::SimSet::Project)
                        .after(sync_shop_entities),
                    // 文本要读四个资源，其中 `GameData` 装配后不再变，不进条件。
                    //
                    // `Toast` 的 `ttl` 每帧递减，所以一条提示在屏上期间这条系统
                    // 本来就会每帧跑——这是对的：玩家看到的是倒计时，不是静态文本。
                    refresh_card_texts
                        .run_if(
                            resource_changed::<Stamina>
                                .or_else(resource_changed::<Pilot>)
                                .or_else(resource_changed::<Toast>),
                        )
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
                shop.close();
            })
            // 回合推进：离开结算 = 进入下一回合，体力在这里恢复
            .add_systems(OnExit(AppState::Reward), grant_stamina);
    }
}
