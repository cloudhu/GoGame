//! 系统参数的语义成组。
//!
//! # 为什么要有这个文件
//!
//! Bevy 的系统本来就是一串参数，参数多了以后读者要回答的问题已经不是
//! "这个系统读了什么"，而是"这一堆里哪些是同一件事"。文件里每一个结构体
//! 都对应一句能说出口的话：
//!
//! | 结构体 | 一句话 |
//! |---|---|
//! | [`Sources`] | 这一局的**只读**来源：配置、盘面、单局、阵容、装备、棋手 |
//! | [`Table`] | 这一局桌面上的东西，`restart_run` / `settle_battle` 会**整体改写** |
//! | [`Deployer`] | 把一张手牌落到格子上要用的全部东西 |
//! | [`HudWorld`] | HUD 的全部数据来源 |
//!
//! # 为什么不继续用 `#[allow(clippy::too_many_arguments)]`
//!
//! `allow` 不是"我知道我在干什么"的标记，是"下一个加参数的人不必再犹豫"的许可。
//! `restart_run` 一度有 16 个参数——它确实要动 16 样东西，但那 16 样里有 10 样
//! 是同一件事（"这一局的整备态"）。收成 [`Table`] 之后，漏掉一项的代价从
//! "新开一局带着上一局的装备"变成"读一眼 `Table` 就知道要清哪些"。
//!
//! # 只读聚合几乎免费，可写聚合会放大冲突
//!
//! 这一条是选择边界时的判据，不是风格偏好：
//!
//! - [`Sources`] / [`HudWorld`] 全是 `Res`。多个系统同时持有它们**不冲突**，
//!   调度器仍然可以把这些系统并行跑。所以只读的一侧可以放心聚合，
//!   哪怕某个系统只用其中三项。
//! - [`Table`] / [`Deployer`] 里全是 `ResMut`。持有它的系统会**整体独占**
//!   这些资源，两个这样的系统绝不能并行——哪怕它们实际只改了不同的两个字段。
//!   所以可写的聚合只在"这些系统本来就要串行"的地方用：
//!   `restart_run` 一局只跑一次，`DeployPlugin` 的六个系统已经 `.chain()`。
//!
//! 判据反过来也成立：**不要把 `Table` 加到一个只是想读阵容的系统上**，
//! 那会凭空多出一条独占边，而症状是"某个系统偶尔晚一帧"，最难查的那一类。

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::cards::{CardPool, Hand, Shop, Stamina, Toast};
use crate::components::card::{InHand, SlotIndex};
use crate::components::god::GodRoot;
use crate::data::GameData;
use crate::deploy::Deploy;
use crate::forge::Forge;
use crate::gear::GearPool;
use crate::inspect::Inspector;
use crate::pilot::Pilot;
use crate::resources::board::{BoardShape, GodAssets, Roster};
use crate::route::Route;
use crate::run::Session;
use crate::state::{AppState, BattleLog, BattleSession, TurnPhase};

/// 这一局的**只读**来源。
///
/// 一个系统要拿其中四样以上时用它；只拿一两样就照常写 `Res<T>`——
/// 聚合的目的是让读者一次看清依赖面，而不是把一切都塞进一个口袋。
#[derive(SystemParam)]
pub struct Sources<'w> {
    /// 配置与规则。**数值的唯一真源**，代码里不许再抄一份。
    pub data: Res<'w, GameData>,
    /// 盘面几何（行、列、本方半场）。
    pub shape: Res<'w, BoardShape>,
    /// 单局进度：波次、香火、神火。
    pub session: Res<'w, Session>,
    /// 上阵名单与容量。
    pub roster: Res<'w, Roster>,
    /// 装备穿戴状态。
    pub gear: Res<'w, GearPool>,
    /// 棋手等级、人口修正、已拿天赋。
    pub pilot: Res<'w, Pilot>,
}

/// 这一局**桌面上的东西**：会被"重开一局"整体清空的那些资源。
///
/// 收在一起的理由不是省参数，是**让"重开要清哪些"成为一个可读的清单**：
/// `restart_run` 曾经漏掉棋手（第二局带着上一局的等级），
/// 就是因为当时没有任何一处写着"这些是一起重置的"。
///
/// 警告：这里全是 `ResMut`，持有它的系统与任何读同一资源的系统都不能并行。
/// 只给 `restart_run` / `settle_battle` 这类"一次动全局"的系统用。
#[derive(SystemParam)]
pub struct Table<'w> {
    /// 单局进度。
    pub session: ResMut<'w, Session>,
    /// 上阵名单与账本。
    pub roster: ResMut<'w, Roster>,
    /// 战报。
    pub log: ResMut<'w, BattleLog>,
    /// 手牌栏。
    pub hand: ResMut<'w, Hand>,
    /// 体力。
    pub stamina: ResMut<'w, Stamina>,
    /// 商店候选与开关状态。
    pub shop: ResMut<'w, Shop>,
    /// 右下角提示。
    pub toast: ResMut<'w, Toast>,
    /// 装备穿戴状态。
    pub gear: ResMut<'w, GearPool>,
    /// 铸造台：基础件篮 + 淬炼石。
    ///
    /// 与 `gear` 相邻而不是合并成一个资源：上一局的基础件与这一局的
    /// 基础件是两个不同的东西（前者已经在铸造里消耗掉），
    /// 而它们"要不要一起清空"恰好是同一个答案——所以一起放进 [`Table`]。
    pub forge: ResMut<'w, Forge>,
    /// 棋手等级与天赋。
    pub pilot: ResMut<'w, Pilot>,
    /// 敌方棋手的经验账本（等级 / 同名卡 / 已觉醒）。
    ///
    /// 与 `pilot` 并列而不是塞进它：两者走同一条曲线，但一个是玩家的
    /// **投资**（花体力买、选天赋），一个是对手的**过程**（自动攒、自动抽）。
    /// 合成一个结构会让"重开时清哪一半"变成一个要读代码才能回答的问题。
    pub enemy_pilot: ResMut<'w, crate::enemy_pilot::EnemyPilot>,
    /// 待放置的手牌槽位。
    pub deploy: ResMut<'w, Deploy>,
    /// 牌池。只读，但它是"重开时要按它重建起手"的一部分，
    /// 归在这里比让每个调用方自己多带一个参数更省事。
    pub pool: Res<'w, CardPool>,
    /// 地图路线：走过哪几位、下一位是哪一站。
    ///
    /// 与 `session` 同一个理由进这张清单：重开一局要把它退回第一站，
    /// 而"清空清单"漏掉它的话，第二局会从上一局停下的那一站接着走——
    /// 症状是第一站就被跳过去，而地图上还标着"已过"。
    pub route: ResMut<'w, Route>,
}

/// 布阵执行器：把一张手牌落到格子上要用的全部东西。
///
/// `handle_play_requests` / `auto_deploy` / `hotkey_deploy` / `click_tile`
/// 四个入口走的是同一条 `play_card → apply_outcome` 链，依赖面完全一样。
/// 收成一份之后**不可能出现"点手牌能出人、按键不能"**这种一边加参数
/// 忘改另一边的问题。
#[derive(SystemParam)]
pub struct Deployer<'w, 's> {
    /// 神像模型与材质。
    pub assets: Res<'w, GodAssets>,
    /// 场上已有的神像实体（改阵位、合并时要动它们）。
    pub roots: Query<'w, 's, (Entity, &'static GodRoot)>,
    /// 增删实体。
    pub commands: Commands<'w, 's>,
    /// 生成新神像时的高亮材质。
    pub materials: ResMut<'w, Assets<StandardMaterial>>,
    /// 上阵名单。
    pub roster: ResMut<'w, Roster>,
    /// 手牌栏。
    pub hand: ResMut<'w, Hand>,
    /// 待放置的槽位。
    pub deploy: ResMut<'w, Deploy>,
    /// 装备穿戴状态。觉醒回手时英雄离场，穿在他身上的装备必须同时归还。
    pub gear: ResMut<'w, GearPool>,
    /// 属性面板。觉醒回手要把钉在这尊神上的面板清掉，
    /// 否则玩家看着"已离场"的面板按 S，卖的是一个不存在的人。
    pub insp: ResMut<'w, Inspector>,
    /// 操作反馈。
    pub toast: ResMut<'w, Toast>,
    /// 手牌实体。
    ///
    /// 施加 [`HandOp`] 时要按槽位找到"那一张牌"，而槽位住在实体上——
    /// 不是住在 `Hand.slots` 里。这个查询就是"视图之外的另一半真相"：
    /// 视图回答"第 3 格有没有牌"，查询回答"第 3 格那张牌是哪个实体"。
    pub hand_cards: Query<'w, 's, (Entity, &'static SlotIndex), With<InHand>>,
}

// 为什么 `CardPool` 不在这里（即使撤回手牌要用它）：
//
// 上面这十样是四个入口**共同**要的。牌池只有 `click_tile` 一条路径需要
// （撤下时要按它反查卡面）。放进来的代价不是多一个字段，而是
// `handle_play_requests` / `auto_deploy` / `hotkey_deploy` 三个系统
// 凭空多一条"牌池必须存在"的依赖——一处夹具少插资源，这三个系统就静默不跑。
// 这不是假想：加进去之后 `出牌请求能走完整条链路` 立刻红了。
// 判据就是本文开头那条：**只读聚合几乎免费，但"用不到的依赖"永远不免费。**

/// HUD 的全部数据来源。
///
/// 这里刻意把"有没有"写成 `Option` 的只有三个**随状态存亡**的资源：
/// `TurnPhase`（子状态）、`BattleSession`（每场战斗插入/移除）、
/// `Session`（单局计划装配后才有）。其余几个是启动期就存在的不变量，
/// 写成 `Option` 只会把"装配漏了"变成"面板上少一行字"——
/// 原来 `GearPool` 就是 `Option`，而它在 `Startup` 里无条件插入。
#[derive(SystemParam)]
pub struct HudWorld<'w> {
    /// 配置与规则。
    pub data: Res<'w, GameData>,
    /// 上阵名单。
    pub roster: Res<'w, Roster>,
    /// 装备（启动期插入，必然存在）。
    pub gear: Res<'w, GearPool>,
    /// 铸造台（启动期插入，必然存在）。
    pub forge: Res<'w, Forge>,
    /// 战报。
    pub log: Res<'w, BattleLog>,
    /// 顶层状态。
    pub state: Res<'w, State<AppState>>,
    /// 战斗子状态：只在 `AppState::Battle` 期间有意义。
    pub phase: Option<Res<'w, State<TurnPhase>>>,
    /// 当前这一场：只在交战期间存在。
    pub battle: Option<Res<'w, BattleSession>>,
    /// 单局进度：计划装配之后才存在。
    pub run: Option<Res<'w, Session>>,
    /// 敌方阵容情报：整备期就生成，开战时与战斗单位同源。
    pub enemy_preview: Res<'w, crate::enemy_preview::EnemyPreview>,
    /// 地图路线：顶栏那行进度与"血量/神火"要显示"走到第几站"。
    pub route: Res<'w, Route>,
}
