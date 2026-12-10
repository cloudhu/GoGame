//! 布阵：把手牌打到棋盘上，或者撤回来。**门面**。
//!
//! # 五个问题，五个文件
//!
//! 这个模块原来是一个 2176 行的文件，里面同时住着五件事。判据不是行数，
//! 是**能不能用一句没有"和"的话说清它负责什么**（`docs/39`）：
//!
//! | 文件 | 一句话 |
//! |---|---|
//! | [`rules`] | 这一张牌打得出去吗；打出去之后世界怎么变 |
//! | [`strategy`] | 打哪一格 |
//! | [`input`] | 哪一下触发了什么（请求 / `Enter` / 自动 / 点格子） |
//! | [`hover`] | 鼠标指向哪一格的高亮 |
//! | 本文件 | 布阵状态（`Deploy`）与它的类型、消息、插件装配 |
//!
//! 它们的依赖是单向的：
//!
//! ```text
//! input ──▶ strategy ──▶ rules      （入口 → 选位 → 规则）
//!   │            │
//!   └────────────┴──────────▶ hover（并列，纯表现，谁都不依赖它）
//! ```
//!
//! 反过来的依赖一条都没有：`rules` 不知道有输入，`strategy` 不知道有钩子，
//! `hover` 不知道有规则。这四条边界就是"以后想换掉其中一件"时的切口。
//!
//! # 为什么点击走 picking 的 observer，而不是自己读鼠标
//! 手牌在 UI 层、格子在 3D 场景里。如果布阵系统自己去读 `MouseButton::just_pressed`
//! 再算射线，那么"点手牌"这一下会同时被手牌和格子看到——玩家点一下牌，
//! 牌被选中，同时脚下某格凭空多出一尊。给己方格挂 `Pickable` 之后，
//! UI 在上层、格子在底层，由 picking 统一仲裁优先级，两边各自收到自己的事件。
//!
//! 这也解释了为什么**没有** UiClickGuard 这类帧号守卫：那是在没有 picking 时
//! 手工模拟优先级，顺序一旦反过来就漏判，而且没人测得到。
//!
//! # 为什么逻辑抽成纯函数
//! [`rules::click_cell`] 不碰 ECS，只动 `Roster` / `Hand` / `Deploy` 三个数据结构。
//! 于是"上阵超编""格位已占""手牌满时回收"这些拒绝路径可以直接单测，
//! 不必拉起一个 App 再假装点了一下鼠标——后者在无头环境里根本点不出来。

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use tog_config::combat::ProtoKeyCfg;

use crate::cards::{Card, CardPool, Hand, HandCard, PlayKind};
use crate::components::god::{CellTile, spawn_god};
use crate::ctx::Deployer;
use crate::rand::Rng;
use crate::resources::board::{BoardShape, CELL, GodEntry, MergeKey, PantheonView, Roster};
use crate::run::Session;
use crate::state::AppState;

// ── 子模块 ────────────────────────────────────────────────────────────

mod hover;
mod input;
mod rules;
mod strategy;

#[cfg(test)]
mod tests;

// 与 `ui/cards.rs` 同一条约定：子模块统一 `use super::*;`，这里把它们的项
// 收回门面，于是 `crate::deploy::X` 的历史路径全部照旧。
pub(crate) use hover::*;
pub(crate) use input::*;
pub(crate) use rules::*;
pub(crate) use strategy::*;

/// 布阵状态：玩家手上那张牌要放哪。
///
/// 只有这三样。随机源曾经也在这里（`Deploy.rng`），但它是三个互不相干的
/// 消费者共用的一份东西（自动选位 / 锦囊开奖 / 效果牌开装备）——
/// 挂在"布阵"上会让开一张锦囊也要借 `Deploy`。现在它在
/// [`crate::rand::Rng`]（见 `resources/rand.rs`）。
#[derive(Resource, Default)]
pub struct Deploy {
    /// 手上选中的手牌槽位。`None` 表示没有待放置的牌。
    pub selected: Option<usize>,
    /// 鼠标当前指向的己方格（相对行, 列）。只用于高亮，不参与判定。
    pub hover: Option<(u8, u8)>,
    /// 正在拖的那张牌。`None` 表示没在拖。
    drag: Option<DragState>,
}

impl Deploy {
    /// 是否处于"手上有牌待放置"的状态（选中或拖拽）。
    #[must_use]
    pub fn pending(&self) -> bool {
        self.selected.is_some() || self.drag.is_some()
    }

    /// 清掉"手上有牌待放置"的状态（选中 + 拖拽）。
    ///
    /// 重开一局时必须调用。`selected` 存的是**手牌槽位号**，而重开会把
    /// 手牌整批换成起手那三张——上一局残留的槽位号于是指向**另一张牌**：
    /// 画面上那张牌还带着金边，玩家点一下己方格，上阵的是一个他没选过的人。
    /// `take` 对越界槽位是安全的（返回 `None`），所以这不会 panic，
    /// 只会变成一次"我明明没点它"的上阵——比 panic 更难查。
    pub(crate) fn cancel_pending(&mut self) {
        self.selected = None;
        self.drag = None;
    }

    /// 正在拖的是哪个槽位。
    #[must_use]
    pub fn dragging(&self) -> Option<usize> {
        self.drag.as_ref().map(|d| d.slot)
    }

    /// 这次拖拽是否真的移动过（超过阈值）。
    ///
    /// 区分"拖"和"按着抖了一下"是必须有的一步：`PointerDragStart` 在
    /// **第一次指针移动**时就触发，没有距离阈值。若不区分，凡是手不稳的点击
    /// 都会被当成拖拽，玩家点一下牌什么都没发生。
    #[must_use]
    pub fn drag_moved(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moved)
    }

    pub(crate) fn begin_drag(&mut self, slot: usize, kind: PlayKind) {
        // 拖拽优先于选中：手上已经选中另一张时开始拖，选中态会让位，
        // 否则松手那一刻会有两条规则同时想处理这一张牌。
        self.selected = None;
        self.drag = Some(DragState {
            slot,
            kind,
            moved: false,
        });
    }

    pub(crate) fn mark_drag_moved(&mut self) {
        if let Some(d) = self.drag.as_mut() {
            d.moved = true;
        }
    }

    /// 结束拖拽。返回 `Some((槽位, 种类))` 表示"这是一次真的拖拽，需要落点"；
    /// `None` 表示没在拖、或只是按着抖了一下（那一下由点击通路负责）。
    ///
    /// 种类一并带出来，是因为松手时要按它分派，而那时候实体可能已经被
    /// `sync_hand_entities` 换掉了（内容变了就换实体）——`event.entity`
    /// 指向一个死实体，查不到组件。**记下来的那一刻是唯一还拿得到它的时刻。**
    pub(crate) fn end_drag(&mut self) -> Option<(usize, PlayKind)> {
        let drag = self.drag.take()?;
        drag.moved.then_some((drag.slot, drag.kind))
    }
}

/// 一次拖拽的进行态。
#[derive(Debug, Clone, Copy)]
struct DragState {
    /// 被拖的手牌槽位。
    slot: usize,
    /// 这张牌拨一下走哪条规则（按下那一刻从实体上取得）。
    kind: PlayKind,
    /// 指针离开按下点的距离是否已超过阈值。
    moved: bool,
}

/// 拖拽起判阈值（屏幕像素）。
///
/// 6px：低于这个数的手抖会被当成点击。太大会让"想拖一点点"变得拖不动，
/// 太小则正常点击经常被误判成拖拽。
pub(crate) const DRAG_SLOP: f32 = 6.0;

/// 输入链路的诊断输出。
///
/// 手势失效的症状永远是"点了没反应"——没有日志、没有报错、没有 toast。
/// 这条链路跨了四个模块（UI 命中 → 连击计数 → observer → 落点换算），
/// 每一段都可能安静地断掉。`TOG_DEBUG_INPUT=1` 时把每一段的进出口打出来，
/// 于是"断在哪一段"变成一个可以直接看的问题，而不是靠猜。
///
/// 只在环境变量存在时输出：正常游玩时控制台应当只有回合与战斗的信息。
pub(crate) fn trace(msg: impl std::fmt::Display) {
    if std::env::var_os("TOG_DEBUG_INPUT").is_some() {
        println!("[input] {msg}");
    }
}

/// 一张牌要打到哪儿。
///
/// 三条入口（双击 / 拖拽 / Enter 键）的差别只有这一个参数，
/// 其余判定完全相同——同名就升级、没空地就拒绝。
///
/// `TOG_AUTO_DEPLOY` 的排位走 [`DropAt`] 之外的一条独立路径（见
/// [`play_card_by_plan`]）：它要可复现，而这里的 `Anywhere` 刻意是随机的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DropAt {
    /// 随机挑一个空格（双击、Enter）。
    Anywhere,
    /// 指定的格子（拖拽落点）。
    Cell(u8, u8),
}

/// 一次点击的后果。系统按它决定要不要生成/销毁模型。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ClickOutcome {
    /// 新上阵了一尊（需要生成模型）。
    Deployed(GodEntry),
    /// 觉醒回手：觉醒的英雄离场，卡回到手牌（需要按 id 销毁模型）。
    ///
    /// 与旧的 `Undeployed` 不同，这一条**只能由四张同名觉醒触发**。
    /// 普通点格子不再撤人——上阵是承诺，只有"再凑三张同名"才能把
    /// 这份承诺兑现成一张更强的卡。
    AwakenedToHand {
        /// 离场的英雄 id（用于销毁模型）。
        id: u32,
        /// 英雄名（提示用）。
        name: String,
        /// 面板乘区。
        mult: f32,
    },
    /// 同名卡转化：该神加了等级，**没有新增单位**。
    Merged {
        /// 被强化的神。
        id: u32,
        /// 名字（提示用）。
        name: String,
        /// 强化后的等级。
        level: u16,
        /// 已叠层数。
        stacks: u8,
        /// 叠层上限。
        max: u8,
    },
    /// 叠满的那一张：该神**觉醒了**。
    ///
    /// 单独一个变体而不是给 `Merged` 加一个 `bool`：觉醒要生成模型（英雄可能
    /// 刚刚才上阵）、要换金冠、要给一条不一样的提示，三件事都和"又叠了一层"
    /// 不同。混在一个变体里，调用方迟早会漏掉其中一件。
    Awakened {
        /// 觉醒后的神（可能刚上阵，也可能本来就在场上）。
        god: GodEntry,
        /// 面板乘区，提示文案要写出来——玩家有权知道这四张牌换到了什么。
        mult: f32,
    },
    /// 单击已上阵英雄：把属性面板钉在这尊神上。
    InspectGod(u32),
    /// 被拒绝，附带要显示给玩家的一句话。
    Rejected(&'static str),
    /// 没事发生（点到了空格且手上没牌）。
    Idle,
}

/// 一次打牌对**手牌**造成的变化。纯函数只描述，系统施加。
///
/// # 为什么不再用 `&mut Hand`
///
/// [`play_card`] 以前同时做两件事：判定（能不能打）与记账（牌从手里消失）。
/// 后者是**写**，而写应该只有一个地方——系统。于是它需要 `&mut Hand`，
/// 而 `&mut` 一进签名，编译器就不再帮我们回答"这个函数有权改手牌吗"：
/// 它有权，于是它可以顺手改点别的，而没有人会发现。
///
/// 改成返回变更清单之后，`play_card` 变成可断言输入输出的纯函数，
/// "牌到底有没有真的消失"由 [`apply_hand_ops`] 一处保证。
/// 这是 `docs/33` 判据 3 的直接体现：**跨系统传身份，不传 `&mut` 容器**。
#[derive(Debug, Clone)]
pub(crate) enum HandOp {
    /// 从这一格取走一张牌（打出 / 合成消耗）。
    Take(usize),
    /// 往手牌追加一张（合成契约发的锦囊、上阵失败退回的牌）。
    Push(Box<HandCard>),
}

/// 打牌结果：判定 + 手牌变更清单。
///
/// 两个字段是**分开**的，因为它们的消费者不同：`outcome` 给玩家看（提示、
/// 生成模型），`ops` 给世界看（增删实体）。混成一个枚举会让"被拒绝了但
/// 锦囊发了"这种组合无处安放——而它真的会发生（觉醒回手不消耗牌）。
#[derive(Debug)]
pub(crate) struct PlayResult {
    /// 判定结果。
    pub(crate) outcome: ClickOutcome,
    /// 要施加到手牌上的变更，按顺序执行。
    pub(crate) ops: Vec<HandOp>,
}

impl PlayResult {
    /// 只判定、不改手牌。
    fn pure(outcome: ClickOutcome) -> Self {
        Self {
            outcome,
            ops: Vec::new(),
        }
    }

    /// 被拒绝，附带原因。手牌不动。
    fn rejected(why: &'static str) -> Self {
        Self::pure(ClickOutcome::Rejected(why))
    }
}

/// 打出时需要的几个数：来自配置（同名规则）与单局（全队等级）。
///
/// 打成一包传，而不是给 [`click_cell`] 再加三个散参数——它已经有五个了，
/// 而且这三个数的**来源**是同一处（`Session` + `shop.ron`），
/// 分开传会让"忘了传其中一个"变成编译期看得见、运行期看不出的事。
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeployCtx {
    /// 香火折算的**全队加成**（不含个人等级）。
    ///
    /// 新牌入场时个人等级由它自己的阶位和合成次数算，再加上这一个加成型。
    /// 不取绝对等级：那会让每张新买的牌白拿别人的成长，合成就永远没有正反馈。
    pub faith_bonus: u16,
    /// 商店阶位每阶给的个人等级。
    pub rank_levels: u16,
    /// 同名卡每次转化的等级。
    pub merge_levels: u16,
    /// 同名版本局最多叠几次。**叠满的那一张触发觉醒**。
    pub merge_max: u8,
    /// 觉醒后的面板乘区（`pools.awake_pv_mult`）。
    ///
    /// 出牌路径只拿它写提示（"面板 ×1.20"），真正乘法在开战组装时做。
    /// 放在同一包里是为了让"提示写的数"和"战斗里乘的数"只有一个来源。
    pub awake_mult: f32,
    /// 累计几次合成换一张锦囊（`shop.ron` 的 `pools.pact_need`）。
    ///
    /// 放在这里而不是让 `play_card` 去读配置：`play_card` 现在只有
    /// `roster` / `hand` / `deploy` 三样，为它引进整个 `GameData`
    /// 会让四个入口（点击、双击、拖拽、自动）全部多一条"配置必须存在"的依赖。
    pub pact_need: u8,
}

/// 一次出牌请求。
///
/// 手牌侧（`cards.rs`）只负责认出**手势**——双击还是拖拽，拖到哪个屏幕坐标；
/// 落点判定与状态变更全部留在本模块。用消息而不是把逻辑写进 observer 的理由：
/// observer 拿不到 `Commands` / `Assets<Mesh>` 这一套要用来生成模型的参数，
/// 而把"生成模型"再抄一遍到 cards.rs，等于让两个模块各自实现一次上阵。
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct PlayRequest {
    /// 手牌槽位。
    pub slot: usize,
    /// 打到哪儿。
    pub at: DropAt,
}

/// 布阵插件。
pub struct DeployPlugin;

impl Plugin for DeployPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Deploy>()
            // 整备阶段的随机源。与 `Deploy` 分开：它服务三个互不相干的
            // 消费者（自动选位 / 锦囊开奖 / 效果牌开装备），挂在布阵状态上
            // 会让别人为了摇一个数去借 `Deploy`（见 `resources/rand.rs`）。
            .init_resource::<Rng>()
            .add_message::<PlayRequest>()
            .add_systems(Startup, setup_hover_tile)
            .add_systems(
                Update,
                (
                    attach_tile_observers,
                    track_hover,
                    update_hover_tile,
                    hotkey_deploy,
                    auto_deploy,
                    handle_play_requests,
                )
                    .chain()
                    // 布阵会读写 `Roster`，而容量是派生量：整条链排在 `Derive`
                    // 之后执行，玩家点下去的那一刻看到的容量一定是最新的。
                    .in_set(crate::state::SimSet::Input),
            );
    }
}
