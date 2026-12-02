//! 布阵：把手牌打到棋盘上、再撤回来。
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
//! `click_cell` 不碰 ECS，只动 `Roster` / `Hand` / `Deploy` 三个数据结构。
//! 于是"上阵超编""格位已占""手牌满时回收"这些拒绝路径可以直接单测，
//! 不必拉起一个 App 再假装点了一下鼠标——后者在无头环境里根本点不出来。

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::board::{
    BoardShape, CELL, CellTile, GodAssets, GodEntry, GodRoot, MergeKey, PantheonView, Roster,
    spawn_god,
};
use crate::cards::{CardPool, Hand, Toast};
use crate::run::Session;
use crate::state::AppState;

/// 布阵状态。
#[derive(Resource)]
pub struct Deploy {
    /// 手上选中的手牌槽位。`None` 表示没有待放置的牌。
    pub selected: Option<usize>,
    /// 鼠标当前指向的己方格（相对行, 列）。只用于高亮，不参与判定。
    pub hover: Option<(u8, u8)>,
    /// 正在拖的那张牌。`None` 表示没在拖。
    drag: Option<DragState>,
    /// 自动选位的随机源。
    ///
    /// 自己带一个 LCG 而不是引 `rand`：第一，它要让落点**可复现**
    /// （同一个种子重跑，同一张牌落在同一格，测试才能断言）；
    /// 第二，整备阶段的随机不进战斗循环，不需要密码学强度——
    /// 战斗的确定性由 `tog-core` 保证，这里只是"系统替玩家挑一格"。
    rng: u64,
}

impl Default for Deploy {
    fn default() -> Self {
        Self {
            selected: None,
            hover: None,
            drag: None,
            // 非零种子。LCG 从 0 出发会永远输出 0（乘加都落在 0 上），
            // 于是"随机选位"会退化成"永远选第一个空格"——这种退化不报错，
            // 只在玩到第二十张牌时让人隐约觉得"怎么总放同一个角"。
            rng: 0x5DEE_CE66_D0C8_1B3F,
        }
    }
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

    pub(crate) fn begin_drag(&mut self, slot: usize) {
        // 拖拽优先于选中：手上已经选中另一张时开始拖，选中态会让位，
        // 否则松手那一刻会有两条规则同时想处理这一张牌。
        self.selected = None;
        self.drag = Some(DragState { slot, moved: false });
    }

    pub(crate) fn mark_drag_moved(&mut self) {
        if let Some(d) = self.drag.as_mut() {
            d.moved = true;
        }
    }

    /// 结束拖拽。返回 `Some(槽位)` 表示"这是一次真的拖拽，需要落点"；
    /// `None` 表示没在拖、或只是按着抖了一下（那一下由点击通路负责）。
    pub(crate) fn end_drag(&mut self) -> Option<usize> {
        let drag = self.drag.take()?;
        drag.moved.then_some(drag.slot)
    }
}

/// 一次拖拽的进行态。
#[derive(Debug, Clone, Copy)]
struct DragState {
    /// 被拖的手牌槽位。
    slot: usize,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DropAt {
    /// 随机挑一个空格（双击、Enter、自动布阵）。
    Anywhere,
    /// 指定的格子（拖拽落点）。
    Cell(u8, u8),
}

/// 一次点击的后果。系统按它决定要不要生成/销毁模型。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ClickOutcome {
    /// 新上阵了一尊（需要生成模型）。
    Deployed(GodEntry),
    /// 撤下了一尊（需要按 id 销毁模型）。
    Undeployed(u32),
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
    /// 被拒绝，附带要显示给玩家的一句话。
    Rejected(&'static str),
    /// 没事发生（点到了空格且手上没牌）。
    Idle,
}

/// 打出时需要的几个数：来自配置（同名规则）与单局（全队等级）。
///
/// 打成一包传，而不是给 [`click_cell`] 再加三个散参数——它已经有五个了，
/// 而且这三个数的**来源**是同一处（`Session` + `shop.ron`），
/// 分开传会让"忘了传其中一个"变成编译期看得见、运行期看不出的事。
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeployCtx {
    /// 新上阵单位的等级。
    ///
    /// 取单局推进的全队等级，不取 1：第 5 波买的新牌若是 1 级，
    /// 在全员 120 级的场上等于废牌，而卡面并不会告诉玩家这一点。
    pub level: u16,
    /// 同名卡每次转化的等级。
    pub merge_levels: u16,
    /// 同名版本局最多叠几次。**叠满的那一张触发觉醒**。
    pub merge_max: u8,
    /// 觉醒后的面板乘区（`pools.awake_pv_mult`）。
    ///
    /// 出牌路径只拿它写提示（"面板 ×1.20"），真正乘法在开战组装时做。
    /// 放在同一包里是为了让"提示写的数"和"战斗里乘的数"只有一个来源。
    pub awake_mult: f32,
}

/// 处理一次格子点击。
///
/// 两态语义，不需要"模式切换"按钮：
/// - 手上有选中的牌 → 放置（同名则转化；格子已占或超编则拒绝）
/// - 手上没选牌 → 撤下该格的单位
///
/// # 同名卡为什么在"放置"里处理
/// 玩家点的还是那个空格、手上还是那张牌，**唯一的差别是场上已有同名**。
/// 把它做成另一个按键或另一种模式，等于要求玩家先记住"这张是不是重复的"——
/// 而这件事卡面和棋盘都已经写着，游戏没有理由再问一遍。
///
/// # 和双击 / 拖拽的关系
/// 这一支是"先选牌、再选格"的两段式，落点由玩家点的那一下决定。
/// 双击与拖拽走 [`play_card_auto`] / [`play_card`]，**判定完全一样**，
/// 差别只在"格子从哪来"。三条通路共用一份规则，是这个函数存在的理由。
pub(crate) fn click_cell(
    roster: &mut Roster,
    hand: &mut Hand,
    pool: &CardPool,
    deploy: &mut Deploy,
    row: u8,
    col: u8,
    ctx: DeployCtx,
) -> ClickOutcome {
    match deploy.selected {
        Some(slot) => play_card(roster, hand, deploy, slot, (row, col), ctx),
        None => withdraw_at(roster, hand, pool, row, col),
    }
}

/// 把一张手牌打到**指定格子**。这是三条出牌通路（点击 / 双击 / 拖拽）的唯一落点。
///
/// 三条通路只差"位置从哪来"：点击是玩家点的格、拖拽是松手处的格、
/// 双击由系统随机挑一格。**"同名就升级、没空地就拒绝"这三条完全一样**——
/// 所以它们必须汇到同一个函数里。分开写的话，第一条通路加了"同名叠满了就拒绝"，
/// 第二条忘了加，玩家会遇到"双击能升级、拖过去不能"这种只在特定操作下复现的 bug。
fn play_card(
    roster: &mut Roster,
    hand: &mut Hand,
    deploy: &mut Deploy,
    slot: usize,
    cell: (u8, u8),
    ctx: DeployCtx,
) -> ClickOutcome {
    let (row, col) = cell;
    // ① 同名卡：转化为等级；**叠满的那一张同时觉醒**，不新增单位。
    //
    // 这条**必须在"格子已占"检查之前**。顺序反过来的话，玩家想把同名卡
    // 打给已站人的格子会先被"该格已有单位"挡住，于是他必须找一个空格
    // 才能升级——而升级不该和位置有关。拖拽同理：拖到任何地方，
    // 只要场上有同名，这一次就是合成。
    if let Some(card) = hand.slots.get(slot).cloned().flatten()
        && let Some(idx) = roster.gods.iter().position(|g| g.name == card.name)
    {
        // 材料判定三要素（万象棋）：名字已对，还要阶位与形态一致。
        // 本作当前每尊神只有一种形态，这两条恒真——它是为"将来加同英雄不同形态"
        // 准备的闸门：不一致时**当场拒绝**，而不是把两种形态的进度合到一起，
        // 让玩家看到"我明明没合这尊，它却自己金了"。
        let target = &roster.gods[idx];
        if target.rank != card.rank || target.proto != card.proto {
            return ClickOutcome::Rejected("同名但不是同一形态，不能合成");
        }
        let key = Roster::merge_key(target);
        let state = roster.book.state(&key);
        if state.merges() >= ctx.merge_max {
            // 叠满即觉醒，也不会再有第 5 张（持有上限 = 1 + max）。
            // 这个分支实际进不来，但它是"上限写错"时唯一不会静默的地方。
            return ClickOutcome::Rejected("已觉醒：这张同名卡不再生效");
        }
        if hand.take(slot).is_none() {
            deploy.selected = None;
            return ClickOutcome::Rejected("这张牌已经打出去了");
        }
        let state = roster.book.record_copy(key, ctx.merge_max);
        let god = &mut roster.gods[idx];
        god.merges = state.merges();
        god.awake = state.awake;
        // 立即加到等级上，不必等下一次结算重算——玩家在这一拍就该看到数字变了。
        // 下一次 `apply_levels` 会用账本里的合成次数重算，结果相同。
        god.level = god.level.saturating_add(ctx.merge_levels).max(ctx.level);
        let out = if state.awake {
            ClickOutcome::Awakened {
                god: god.clone(),
                mult: ctx.awake_mult,
            }
        } else {
            ClickOutcome::Merged {
                id: god.id,
                name: god.name.clone(),
                level: god.level,
                stacks: god.merges,
                max: ctx.merge_max,
            }
        };
        deploy.selected = None;
        return out;
    }

    if roster.occupant(row, col).is_some() {
        return ClickOutcome::Rejected("该格已有单位");
    }
    if !roster.has_room() {
        // 提示必须带**下一步动作**。Lv1 的人口上限是 3，而开局正好站着 3 尊——
        // 也就是说这张牌在开局必然打不出去，玩家会遇到的第一件事就是被拒绝。
        // 只说"已满"他会以为按钮坏了；说出两条出路（撤一尊 / 按 E 升棋手）
        // 他才知道这是一个规则，不是一次故障。
        return ClickOutcome::Rejected("上阵已满：点场上单位可撤下，或按 E 升棋手涨人口");
    }
    let Some(card) = hand.take(slot) else {
        // 选中的槽位被别处清空了：状态自愈，不要让玩家卡在"手上没牌却说要放置"
        deploy.selected = None;
        return ClickOutcome::Rejected("这张牌已经打出去了");
    };
    // 这尊神本局可能已经打过牌（撤下、换位、再上阵）：账本里记着进度。
    // 这一张同样算"又打出一张同名卡"，进度继续走——否则玩家换个位置
    // 就要白交一张牌，而他没有任何理由预期这件事。
    //
    // 第一张（copies 从 0 到 1）是本体，`merges()` 仍是 0，不会凭空多出等级。
    let state = roster.book.record_copy(
        MergeKey::of(&card.name, card.rank, card.proto),
        ctx.merge_max,
    );
    let god = GodEntry {
        id: 0,
        name: card.name.clone(),
        pantheon: PantheonView {
            id: card.pantheon_id.clone(),
            name: card.pantheon.clone(),
            color: card.color,
            is_neutral: card.is_neutral,
        },
        proto: card.proto,
        // 等级 = 当前全队等级 + 账本里已经攒下的合成次数。
        // 少了这一项，"撤下再上阵"会让一尊合过 2 次的神退回裸等级，
        // 而牌已经交出去了——这是本轮之前就存在的缺陷，觉醒把它放大成致命伤。
        level: ctx
            .level
            .saturating_add(u16::from(state.merges()) * ctx.merge_levels),
        merges: state.merges(),
        awake: state.awake,
        rank: card.rank,
        // 战技跟着卡走：卡是"招募入口"，它带的东西就是这一尊神的样子。
        art: card.art,
        row,
        col,
    };
    match roster.deploy(god) {
        Some(id) => {
            deploy.selected = None;
            // 按 id 回查而不是取 `last()`：`deploy` 把新单位追加到末尾是当前实现细节，
            // 一旦以后改成按行排序，`last()` 就会拿到别的单位。
            match roster.find(id).and_then(|i| roster.gods.get(i)) {
                // 这一张既是上阵又是最后一次合成：两件事都要发生，
                // 所以交给 `Awakened`（它会先补模型再播提示）。
                Some(placed) if placed.awake => ClickOutcome::Awakened {
                    god: placed.clone(),
                    mult: ctx.awake_mult,
                },
                Some(placed) => ClickOutcome::Deployed(placed.clone()),
                None => ClickOutcome::Idle,
            }
        }
        None => {
            // 前两道检查已经拦过，走到这里说明 `Roster::deploy` 的不变量变了。
            // 无论谁错，卡都不能凭空消失——放回手牌，让玩家能重试。
            // 账本那一次 `record_copy` 也要退回去，否则这一张会"没打出去却算过"。
            roster.book.rollback_copy(
                &MergeKey::of(&card.name, card.rank, card.proto),
                ctx.merge_max,
            );
            hand.push(card);
            ClickOutcome::Rejected("上阵失败")
        }
    }
}

/// 自动选位出牌：**随机挑一个空格**（双击 / Enter / 自动布阵）。
///
/// # 为什么是随机，而不是"最靠前"
/// 这两者的区别不是手感，是谁在做决定。系统替玩家挑位时，固定挑最前排
/// 会让每一次"双击"都做出同一个决定：前排挤满近战、后排空着，
/// 而玩家**从未参与**那个决定，也就不会想到去改它。
/// 随机至少让"再买一张"不总是同一个结果，玩家看到位置不对就会去拖——
/// 于是他从"没在布阵"变成"开始布阵"。
///
/// # 为什么先查同名
/// 同名是升级，与落点无关。若先挑格子，棋盘满时会被"没有空位"拒绝，
/// 而这一次明明是升级——升级不需要空位。
fn play_card_auto(
    roster: &mut Roster,
    hand: &mut Hand,
    deploy: &mut Deploy,
    shape: &BoardShape,
    slot: usize,
    ctx: DeployCtx,
) -> ClickOutcome {
    let merged_elsewhere = hand
        .slots
        .get(slot)
        .and_then(Option::as_ref)
        .is_some_and(|c| roster.gods.iter().any(|g| g.name == c.name));
    if merged_elsewhere {
        // 落点对升级无意义，传任何一个格子都不影响结果。
        return play_card(roster, hand, deploy, slot, (0, 0), ctx);
    }

    let Some(cell) = random_free_cell(roster, shape, &mut deploy.rng) else {
        return ClickOutcome::Rejected("棋盘上没有空位了");
    };
    play_card(roster, hand, deploy, slot, cell, ctx)
}

/// 随机挑一个空格。返回 `None` 表示满盘。
fn random_free_cell(roster: &Roster, shape: &BoardShape, rng: &mut u64) -> Option<(u8, u8)> {
    let mut free = Vec::new();
    for row in 0..shape.rows_per_side() {
        for col in 0..shape.cols {
            if roster.occupant(row, col).is_none() {
                free.push((row, col));
            }
        }
    }
    if free.is_empty() {
        return None;
    }
    let idx = (next_rand(rng) % free.len() as u64) as usize;
    Some(free[idx])
}

/// 线性同余随机数。参数取自 Numerical Recipes，够用且只占一行。
fn next_rand(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    // 取高位：LCG 的低位周期短，直接用 `% n` 会看到明显的交替规律。
    *state >> 33
}

/// 撤下某格的单位，牌回手牌。
fn withdraw_at(
    roster: &mut Roster,
    hand: &mut Hand,
    pool: &CardPool,
    row: u8,
    col: u8,
) -> ClickOutcome {
    let Some((id, name)) = roster.occupant(row, col).map(|g| (g.id, g.name.clone())) else {
        return ClickOutcome::Idle;
    };
    let Some(card) = pool.by_name(&name).cloned() else {
        return ClickOutcome::Rejected("卡池里找不到这张牌");
    };
    // 先回手牌、再删单位：反过来的话，手牌满时会出现"人没了、牌也没了"。
    if !hand.push(card) {
        return ClickOutcome::Rejected("手牌已满，无法回收");
    }
    if roster.undeploy(id).is_none() {
        return ClickOutcome::Rejected("下阵失败");
    }
    ClickOutcome::Undeployed(id)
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

/// 一次出牌的结果落到世界（生成/销毁模型）与提示上。
///
/// 四条入口共用：点击格子、`Enter`、自动布阵、双击/拖拽。
/// 曾经这四处的 `match` 各写一遍，加"同名转化"提示时漏了一处，
/// 玩家就会遇到"这个入口有反馈、那个入口没有"。
#[allow(clippy::too_many_arguments)]
fn apply_outcome(
    outcome: ClickOutcome,
    commands: &mut Commands,
    assets: &GodAssets,
    materials: &mut Assets<StandardMaterial>,
    shape: &BoardShape,
    roots: &Query<(Entity, &GodRoot)>,
    toast: &mut Toast,
) {
    match outcome {
        ClickOutcome::Deployed(god) => {
            spawn_god(commands, assets, materials, shape, &god);
            toast.show(format!("{} 上阵", god.name));
        }
        ClickOutcome::Merged {
            name,
            level,
            stacks,
            max,
            ..
        } => toast.show(format!("{name} 同名转化：Lv{level}（{stacks}/{max}）")),
        ClickOutcome::Awakened { god, mult } => {
            // 两种来历都要覆盖：原地叠满（已在场）与"这一张既是上阵又叠满"（不在场）。
            // 按 id 查模型，缺了才建——无条件 `spawn_god` 会让原地觉醒的英雄多出一尊。
            if !roots.iter().any(|(_, root)| root.id == god.id) {
                spawn_god(commands, assets, materials, shape, &god);
            }
            toast.awake(format!("{} 觉醒！面板 ×{mult:.2}，金冠加身", god.name));
        }
        ClickOutcome::Undeployed(id) => {
            if let Some((entity, _)) = roots.iter().find(|(_, root)| root.id == id) {
                commands.entity(entity).despawn();
            }
            toast.show("已撤下，回到手牌");
        }
        ClickOutcome::Rejected(reason) => toast.warn(reason),
        ClickOutcome::Idle => {}
    }
}

/// 处理手牌侧发来的出牌请求。
#[allow(clippy::too_many_arguments)]
fn handle_play_requests(
    mut requests: MessageReader<PlayRequest>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    assets: Res<GodAssets>,
    session: Res<Session>,
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    pilot: Res<crate::pilot::Pilot>,
    roots: Query<(Entity, &GodRoot)>,
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // 不在整备阶段就把队列读空：留着的话，下一轮整备会突然补上一张牌，
    // 玩家会看到"我什么都没点，怎么多了一尊"。
    // 三选一没选完时也走"不可用"这条路——但**仍然要把消息读掉**：
    // 留在队列里，选完天赋的那一帧会一次性补上两三次布阵，
    // 而玩家看到的是"我没点，怎么多了两尊"。
    let ready = *state.get() == AppState::Ready && !crate::pilot::talent_locked(&pilot);
    let ctx = session.deploy_ctx();
    for req in requests.read() {
        if !ready {
            continue;
        }
        let outcome = match req.at {
            DropAt::Anywhere => {
                play_card_auto(&mut roster, &mut hand, &mut deploy, &shape, req.slot, ctx)
            }
            DropAt::Cell(row, col) => play_card(
                &mut roster,
                &mut hand,
                &mut deploy,
                req.slot,
                (row, col),
                ctx,
            ),
        };
        trace(format!("请求 {:?} → {:?}", req, outcome));
        apply_outcome(
            outcome,
            &mut commands,
            &assets,
            &mut materials,
            &shape,
            &roots,
            &mut toast,
        );
    }
}

/// 布阵插件。
pub struct DeployPlugin;

impl Plugin for DeployPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Deploy>()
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

/// 鼠标当前指向的格子。用射线与地面求交，**不依赖 mesh picking**。
///
/// 高亮只是提示，允许它比点击"宽一点"：即使鼠标停在 UI 面板上，
/// 只要射线穿过的是己方格，格子照样亮。这比"鼠标一进面板高亮就消失"更稳定，
/// 也不会因为 UI 层级调整而出现闪烁。
fn track_hover(
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    shape: Res<BoardShape>,
    state: Res<State<AppState>>,
    mut deploy: ResMut<Deploy>,
) {
    let next = if *state.get() == AppState::Ready {
        cursor_cell(&windows, &cameras, &shape)
    } else {
        None
    };
    // 只在变化时写：每帧无条件赋值会把 `Deploy` 标记成 changed，
    // 下游所有 `is_changed()` 判断都会退化成"每帧都跑"。
    if deploy.hover != next {
        deploy.hover = next;
    }
}

fn cursor_cell(
    windows: &Query<&Window, With<PrimaryWindow>>,
    cameras: &Query<(&Camera, &GlobalTransform)>,
    shape: &BoardShape,
) -> Option<(u8, u8)> {
    let window = windows.iter().next()?;
    let cursor = window.cursor_position()?;
    let (camera, cam_transform) = cameras.iter().next()?;
    cell_at_screen(cursor, camera, cam_transform, shape)
}

/// 屏幕坐标 → 己方格。屏幕外或落在对方半场时返回 `None`。
///
/// 拖拽松手点也用这一份：手牌拖动的事件里带的是**屏幕坐标**，
/// 而落点是格子。如果拖拽另写一套换算，"松手点"和"高亮的那一格"
/// 会有一个像素级的偏差——玩家看到的是绿格，落下去却是相邻格。
pub(crate) fn cell_at_screen(
    cursor: Vec2,
    camera: &Camera,
    cam_transform: &GlobalTransform,
    shape: &BoardShape,
) -> Option<(u8, u8)> {
    let ray = camera.viewport_to_world(cam_transform, cursor).ok()?;

    let dir = ray.direction.as_vec3();
    if dir.y.abs() < 1e-5 {
        return None;
    }
    let distance = -ray.origin.y / dir.y;
    if distance <= 0.0 {
        return None;
    }
    let hit = ray.origin + dir * distance;
    shape.player_cell_at(hit.x, hit.z)
}

/// 高亮方块。比格子略小，压在上面一点点——与格子同尺寸会在边缘产生 z-fighting。
#[derive(Component)]
struct HoverTile;

fn setup_hover_tile(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        HoverTile,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(CELL * 0.9, CELL * 0.9))),
        // 高亮块要**完全不参与拾取**。
        //
        // 它是压在格子上方 0.015 的一片平面，而网格拾取默认"所有网格都可拾取且遮挡"：
        // 一旦它可见（鼠标移上去它就可见），射线打中的就是它，脚下的格子再也收不到点击。
        // 症状极其难受——鼠标停在某格上时那一格点不动，移到没高亮的格上又能点。
        // 这是那种"偶发、换个位置就好"的 bug，靠手感几乎查不出来。
        Pickable::IGNORE,
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(1.0, 1.0, 1.0, 0.2),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.015, 0.0),
        Visibility::Hidden,
    ));
}

fn update_hover_tile(
    deploy: Res<Deploy>,
    roster: Res<Roster>,
    hand: Res<Hand>,
    shape: Res<BoardShape>,
    mut tiles: Query<
        (
            &mut Transform,
            &mut Visibility,
            &MeshMaterial3d<StandardMaterial>,
        ),
        With<HoverTile>,
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !deploy.is_changed() {
        return;
    }
    for (mut transform, mut visibility, material) in &mut tiles {
        let Some((row, col)) = deploy.hover else {
            *visibility = Visibility::Hidden;
            continue;
        };
        *visibility = Visibility::Visible;
        let pos = shape.seat(tog_core::combat::Side::Player, row, col);
        transform.translation = Vec3::new(pos.x, 0.015, pos.z);

        // 三种颜色，回答三个不同的问题：
        // - 金色：手上这张是场上已有的同名英雄 → 任何格子都是**升级**，位置无关
        // - 绿色：空格 → 会放上去
        // - 红色：放了没用（没选牌、格子已占、或上阵已满）
        //
        // 金色这一档是必需的：同名卡拖到已站人的格子上，红色会告诉玩家
        // "这里不能放"，而实际上这一下会升级那个英雄。**用错颜色比不显示更糟**，
        // 因为它是明确的否定信号。
        let slot = deploy.dragging().or(deploy.selected);
        let merging = slot
            .and_then(|s| hand.slots.get(s).and_then(Option::as_ref))
            .is_some_and(|c| roster.gods.iter().any(|g| g.name == c.name));
        let color = if merging {
            Color::srgba(1.00, 0.82, 0.42, 0.34)
        } else if deploy.pending() && roster.occupant(row, col).is_none() {
            Color::srgba(0.30, 1.0, 0.60, 0.32)
        } else {
            Color::srgba(1.0, 0.35, 0.28, 0.22)
        };
        if let Some(mut m) = materials.get_mut(&material.0) {
            m.base_color = color;
        }
    }
}

/// 把手牌第一张**随机**打到某个空格。返回新上阵的那一尊。
///
/// `Enter`、`TOG_AUTO_DEPLOY`、以及未来的"自动补齐"都走这一个函数：
/// 三个入口各写一份，规则迟早分叉——最典型的是有一处忘了查上阵上限。
///
/// 以前这里借 `deploy.selected` 中转（先设选中态，再调 `click_cell`），
/// 为的是复用同名分支。现在同名分支本身就在 [`play_card`] 里，
/// 中转就不必了——而"为了复用而临时改一个全局状态"会在任何一条提前
/// return 的路径上留下脏选中态，那种脏状态玩家看到的是"没点过牌，却有一张亮着"。
fn push_card_anywhere(
    roster: &mut Roster,
    hand: &mut Hand,
    deploy: &mut Deploy,
    shape: &BoardShape,
    ctx: DeployCtx,
) -> ClickOutcome {
    let Some(slot) = hand.slots.iter().position(Option::is_some) else {
        return ClickOutcome::Rejected("手牌已空");
    };
    play_card_auto(roster, hand, deploy, shape, slot, ctx)
}

/// `Enter`：把手牌第一张随机放到某个空格。
///
/// 这是布阵的**键盘兜底**。鼠标点击依赖 picking 命中 3D 格子，
/// 而命中链路在无头环境里验证不了；如果它哪天因为相机或层级改动而失效，
/// 至少还有一条能走通的路径，不至于"游戏打不开"。
#[allow(clippy::too_many_arguments)]
fn hotkey_deploy(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    assets: Res<GodAssets>,
    session: Res<Session>,
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    pilot: Res<crate::pilot::Pilot>,
    roots: Query<(Entity, &GodRoot)>,
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::Enter) {
        return;
    }
    if crate::pilot::talent_locked(&pilot) {
        return;
    }
    let ctx = session.deploy_ctx();
    let outcome = push_card_anywhere(&mut roster, &mut hand, &mut deploy, &shape, ctx);
    apply_outcome(
        outcome,
        &mut commands,
        &assets,
        &mut materials,
        &shape,
        &roots,
        &mut toast,
    );
}

/// 开发期自动布阵：`TOG_AUTO_DEPLOY=1` 时每隔 0.6 秒把手牌第一张随机打到某个空格。
///
/// 为什么需要它：鼠标事件在无头环境里点不出来，但"手牌减少 → 棋盘多一尊 →
/// 全队数 +1"这条链路是可以自动验证的。它走的是与真实点击**同一个**
/// [`click_cell`]，唯一的差别是不经过 picking。所以这条开关能证明链路通，
/// 证明不了"鼠标能点中"——后者仍然只能人眼确认一次。
#[allow(clippy::too_many_arguments)]
fn auto_deploy(
    time: Res<Time>,
    shape: Res<BoardShape>,
    state: Res<State<AppState>>,
    assets: Res<GodAssets>,
    session: Res<Session>,
    mut timer: Local<f32>,
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    roots: Query<(Entity, &GodRoot)>,
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    // `TOG_AUTO_DEPLOY_MAX=n`：最多只布 n 尊。
    //
    // 用来量"少布阵"这条真实的失败路径——它是**唯一能自动制造一场败仗**的
    // 手段（`TOG_SIM_INPUT` 的脚本布几个是写死的），而神火、背水、
    // 重打这一整条分支在此之前没有任何自动化验证。
    if let Some(n) = crate::flags::get().auto_deploy_max
        && roster.gods.len() >= n
    {
        return;
    }
    *timer += time.delta_secs();
    if *timer < 0.6 {
        return;
    }
    *timer = 0.0;

    let ctx = session.deploy_ctx();
    let outcome = push_card_anywhere(&mut roster, &mut hand, &mut deploy, &shape, ctx);
    apply_outcome(
        outcome,
        &mut commands,
        &assets,
        &mut materials,
        &shape,
        &roots,
        &mut toast,
    );
}

/// 给新出现的己方格挂点击观察者。
///
/// 不在 `setup_board` 里直接 `.observe(...)`：那会让 `board.rs` 反过来依赖布阵模块，
/// 而棋盘几何本不该知道"点击之后会发生什么"。用 `Added<CellTile>` 统一挂，
/// 以后动态加格子（换房间、换棋盘尺寸）也不用再补一遍。
fn attach_tile_observers(mut commands: Commands, tiles: Query<Entity, Added<CellTile>>) {
    for entity in &tiles {
        commands.entity(entity).observe(click_tile);
    }
}

/// 点击己方格。
#[allow(clippy::too_many_arguments)]
fn click_tile(
    event: On<PointerClick>,
    tiles: Query<&CellTile>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    assets: Res<GodAssets>,
    session: Res<Session>,
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    mut deploy: ResMut<Deploy>,
    pool: Res<CardPool>,
    mut toast: ResMut<Toast>,
    roots: Query<(Entity, &GodRoot)>,
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    let Ok(tile) = tiles.get(event.entity) else {
        return;
    };
    let (row, col) = (tile.row, tile.col);

    trace(format!(
        "tile ({row},{col}) 被点 · 选中 {:?}",
        deploy.selected
    ));
    let ctx = session.deploy_ctx();
    let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, row, col, ctx);
    trace(format!("tile ({row},{col}) → {outcome:?}"));
    apply_outcome(
        outcome,
        &mut commands,
        &assets,
        &mut materials,
        &shape,
        &roots,
        &mut toast,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::Card;

    fn card(name: &str) -> Card {
        Card {
            name: name.to_string(),
            pantheon_id: "Metal".to_string(),
            pantheon: "儒".to_string(),
            pantheon_full: "礼乐·儒门".to_string(),
            role: "核心".to_string(),
            proto: tog_config::combat::ProtoKeyCfg::Mage,
            proto_label: "法师 · 法术".to_string(),
            tag: "礼序".to_string(),
            note: "位次加成源".to_string(),
            resonance: "礼法自然".to_string(),
            color: Color::srgb(0.78, 0.26, 0.22),
            art: tog_core::Art::Cleave,
            rank: 5,
            cost: 3,
            is_neutral: false,
        }
    }

    /// 与 `shop.ron` 的 `same_name_levels = 8` / `same_name_max_stacks = 3` /
    /// `awake_pv_mult = 1.2` 一致。
    fn ctx() -> DeployCtx {
        DeployCtx {
            level: 100,
            merge_levels: 8,
            merge_max: 3,
            awake_mult: 1.2,
        }
    }

    fn fixture(capacity: usize, hand_cards: usize) -> (Roster, Hand, CardPool) {
        let roster = Roster::empty(capacity);
        let mut hand = Hand {
            slots: vec![None; 8],
        };
        for i in 0..hand_cards {
            hand.slots[i] = Some(card(&format!("神{i}")));
        }
        let pool = CardPool::for_test(vec![card("神0"), card("神1"), card("神2"), card("神3")]);
        (roster, hand, pool)
    }

    #[test]
    fn 选中的牌能打到空格上() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            ..Deploy::default()
        };
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 3, ctx());
        assert!(matches!(outcome, ClickOutcome::Deployed(_)));
        assert_eq!(roster.gods.len(), 1);
        assert_eq!(roster.gods[0].row, 0);
        assert_eq!(roster.gods[0].col, 3);
        assert!(hand.slots[0].is_none(), "打出去的牌必须离开手牌");
        assert!(!deploy.pending(), "放置成功后要清掉选中态");
    }

    /// 重开一局要把"待放置"清干净。
    ///
    /// `selected` 是槽位号而不是牌的标识：起手手牌一换，同一个槽位号指向的是
    /// 另一张牌。留着它，玩家点一下己方格就会上阵一个他没选过的人——
    /// 而 `take` 对越界槽位只是返回 `None`，不会 panic，所以这事只能靠断言盯。
    #[test]
    fn 重开一局要清掉待放置的牌() {
        let mut deploy = Deploy {
            selected: Some(2),
            ..Deploy::default()
        };
        deploy.begin_drag(1);
        assert!(deploy.pending(), "夹具本身要先处于待放置状态");

        deploy.cancel_pending();

        assert!(!deploy.pending(), "选中与拖拽都要清掉");
        assert_eq!(deploy.dragging(), None);
    }

    /// 占位与超编是两条独立拒绝路径。写成一条 `if` 的话，
    /// "满了但格子是空的"会走到"格子已占"的提示上，玩家会以为自己点错了格。
    #[test]
    fn 占位与超编分别拒绝() {
        let (mut roster, mut hand, pool) = fixture(1, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            ..Deploy::default()
        };
        assert!(matches!(
            click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx()),
            ClickOutcome::Deployed(_)
        ));

        // 容量 1，再放一尊（不同的格子）→ 超编
        deploy.selected = Some(1);
        let full = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 1, 1, ctx());
        assert_eq!(
            full,
            ClickOutcome::Rejected("上阵已满：点场上单位可撤下，或按 E 升棋手涨人口")
        );
        assert!(hand.slots[1].is_some(), "被拒绝时牌必须留在手里");

        // 换一个容量足够的阵容，点已经站人的格子 → 占位
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            ..Deploy::default()
        };
        click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
        deploy.selected = Some(1);
        let taken = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
        assert_eq!(taken, ClickOutcome::Rejected("该格已有单位"));
    }

    #[test]
    fn 没选牌时点单位等于撤下() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            ..Deploy::default()
        };
        click_cell(&mut roster, &mut hand, &pool, &mut deploy, 2, 4, ctx());
        assert_eq!(roster.gods.len(), 1);

        // 手上没牌 → 这一下是撤下
        deploy.selected = None;
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 2, 4, ctx());
        assert!(matches!(outcome, ClickOutcome::Undeployed(_)));
        assert!(roster.gods.is_empty());
        assert!(hand.slots.iter().flatten().any(|c| c.name == "神0"));
    }

    #[test]
    fn 手牌满时撤不下来() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            ..Deploy::default()
        };
        click_cell(&mut roster, &mut hand, &pool, &mut deploy, 1, 1, ctx());
        // 把手牌全部填满
        for (i, slot) in hand.slots.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(card(&format!("填充{i}")));
            }
        }
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 1, 1, ctx());
        assert_eq!(outcome, ClickOutcome::Rejected("手牌已满，无法回收"));
        assert_eq!(roster.gods.len(), 1, "被拒绝时单位不能凭空消失");
    }

    /// 点空格且手上没牌：什么也不该发生，更不能误判成"撤下"。
    #[test]
    fn 点空格无操作() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
        assert_eq!(outcome, ClickOutcome::Idle);
        assert!(roster.gods.is_empty());
    }

    /// 选中态指向的槽位被清空时，状态要自愈，否则玩家会卡在"手上有牌"的假状态里。
    #[test]
    fn 选中槽已空时自愈() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy {
            selected: Some(5),
            ..Deploy::default()
        };
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
        assert_eq!(outcome, ClickOutcome::Rejected("这张牌已经打出去了"));
        assert!(!deploy.pending());
    }

    /// 把一张指定的牌放到场上，返回结果。测试里"先站一个，再打同名"要重复很多次。
    fn place(
        roster: &mut Roster,
        hand: &mut Hand,
        pool: &CardPool,
        deploy: &mut Deploy,
        slot: usize,
        row: u8,
        col: u8,
    ) -> ClickOutcome {
        deploy.selected = Some(slot);
        click_cell(roster, hand, pool, deploy, row, col, ctx())
    }

    #[test]
    fn 同名卡转化为等级而不新增单位() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy::default();

        let first = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);
        let ClickOutcome::Deployed(god) = first else {
            panic!("第一张应当上阵，实际 {first:?}");
        };
        assert_eq!(god.level, 100, "新上阵单位取单局等级，不是 1 级");
        assert_eq!(roster.gods.len(), 1);

        // 第二张同名：转化，不新增。
        hand.slots[0] = Some(card("神0"));
        let merged = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 1, 1);
        let ClickOutcome::Merged {
            level, stacks, max, ..
        } = merged
        else {
            panic!("同名应当转化，实际 {merged:?}");
        };
        assert_eq!(stacks, 1);
        assert_eq!(max, 3);
        assert_eq!(level, 108, "100 级 + 8");
        assert_eq!(roster.gods.len(), 1, "同名转化绝不能新增单位");
        assert!(hand.slots[0].is_none(), "牌必须被消耗");
        assert_eq!(roster.gods[0].merges, 1);
    }

    /// 三次合成 = 觉醒。这是万象棋"4 张同名（1 本体 + 3 合成）"的对应实现。
    #[test]
    fn 第三次合成触发觉醒() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);

        for i in 0..2 {
            hand.slots[0] = Some(card("神0"));
            let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
            assert!(
                matches!(out, ClickOutcome::Merged { .. }),
                "第 {} 次合成不该觉醒，实际 {out:?}",
                i + 2
            );
        }
        assert_eq!(roster.gods[0].merges, 2);
        assert!(!roster.gods[0].awake, "两次合成不是觉醒点");

        hand.slots[0] = Some(card("神0"));
        let third = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        let ClickOutcome::Awakened { god, mult } = third else {
            panic!("第三次合成应当觉醒，实际 {third:?}");
        };
        assert!(god.awake);
        assert_eq!(god.merges, 3);
        assert_eq!(god.level, 124, "100 + 3 × 8：觉醒这一张同样 +8 级");
        assert!((mult - 1.2).abs() < 1e-6, "乘区来自 ctx，不是写死的");
        assert!(hand.slots[0].is_none(), "觉醒也是打出一张牌，牌必须被消耗");
        assert_eq!(roster.gods.len(), 1, "觉醒不新增单位");
        assert!(roster.book.awake_count() == 1, "账本要记住这尊已觉醒");
    }

    /// 觉醒之后再打同名卡：牌留在手上，进度不动。
    ///
    /// 正常流程走不到（持有上限 = 1 + max，凑不出第 5 张），但它是"上限写错"
    /// 时唯一不会静默的地方——没有这条，上限被误调成 5 就会变成"继续叠级"，
    /// 而玩家会以为觉醒只是个特效。
    #[test]
    fn 觉醒后同名卡不再生效且牌留在手上() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);
        for _ in 0..3 {
            hand.slots[0] = Some(card("神0"));
            place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        }
        assert!(roster.gods[0].awake);

        hand.slots[0] = Some(card("神0"));
        let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        assert!(
            matches!(out, ClickOutcome::Rejected(_)),
            "觉醒后不该再转化，实际 {out:?}"
        );
        assert!(
            hand.slots[0].is_some(),
            "被拒绝时牌不能消失——玩家会以为它被吞了"
        );
        assert_eq!(roster.gods[0].merges, 3);
    }

    /// 合成进度跟着**英雄**走，不跟着阵位走。
    ///
    /// 这条守的是一个真实存在过的缺陷：撤下时单位被还原成原始卡放回手牌，
    /// 而进度存在单位上，于是"换个前排位置"等于把攒下的合成白送回去。
    /// 觉醒要三次合成，这条缺陷会把整条成长线吃掉。
    #[test]
    fn 撤下再上阵合成了的进度不丢() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();

        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        hand.slots[0] = Some(card("神0"));
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        assert_eq!(
            roster.gods[0].merges, 1,
            "第 1 张是本体，第 2 张才是第 1 次合成"
        );

        // 撤下：**必须先把选中清掉**。`place` 总是带选中，
        // 带着选中点自己人走的是"把这张牌打给这一格"，会被"该格已有单位"挡住。
        deploy.selected = None;
        let out = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
        assert!(
            matches!(out, ClickOutcome::Undeployed(_)),
            "点自己人应当撤下，实际 {out:?}"
        );
        assert!(roster.gods.is_empty());
        assert!(hand.len() == 1, "撤下的牌要回到手里");

        // 换个格子重新上阵：等级与进度都该跟着回来。
        let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 1, 0);
        let ClickOutcome::Deployed(god) = out else {
            panic!("应当重新上阵，实际 {out:?}");
        };
        // 撤下时攒了 1 次合成；重新打出的这一张继续推进，所以现在是 2 次。
        // **这是有意的**：那一张牌不能白交，否则"换位置"等于扣一次合成。
        assert_eq!(god.merges, 2, "账本里的进度必须跟着英雄，且新牌继续推进");
        assert_eq!(
            god.level,
            100 + 16,
            "上阵等级要点算已攒的合成，否则换位置等于白交牌"
        );
        assert!(!god.awake, "2 次合成还没到觉醒点");
    }

    /// 同名但原型不同（"形态不一致"）不能合成。
    ///
    /// 本作当前每尊神只有一种形态，运行时走不到；但三要素是万象棋明写的规则，
    /// 而"走不到"恰恰是最容易静默串味的地方——等真的加了第二形态，
    /// 两种形态会共用同一份额外等级，玩家会发现"金身提前亮了"。
    #[test]
    fn 同名但形态不同不能合成() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);

        let mut other = card("神0");
        other.proto = tog_config::combat::ProtoKeyCfg::Warrior;
        hand.slots[0] = Some(other);
        let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        assert!(
            matches!(out, ClickOutcome::Rejected(_)),
            "形态不同的同名卡不该合成，实际 {out:?}"
        );
        assert!(hand.slots[0].is_some(), "被拒绝时牌不能消失");
        assert_eq!(roster.gods[0].merges, 0, "被拒绝的合成不能算进账本");
    }

    /// 满员时也该能升级：同名转化与"还有没有空位"无关。
    /// 这条是最容易被"先查上阵上限"的写法挡住的路径。
    #[test]
    fn 满员时同名卡仍能转化() {
        let (mut roster, mut hand, pool) = fixture(1, 1);
        let mut deploy = Deploy::default();
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);
        assert!(!roster.has_room(), "容量 1 且已有 1 尊，应当满员");

        hand.slots[0] = Some(card("神0"));
        let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 1, 1);
        assert!(
            matches!(out, ClickOutcome::Merged { .. }),
            "满员不该挡住同名转化，实际 {out:?}"
        );
        assert_eq!(roster.gods.len(), 1);
    }

    /// 场上没有同名时，同名分支不能误伤普通放置。
    #[test]
    fn 不同名的牌仍走正常上阵() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy::default();
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);
        // 槽 0 已经空了，第二张在槽 1——用同一个槽会命中"这张牌已经打出去了"，
        // 那是另一条路径，测不到这里想测的东西。
        let second = place(&mut roster, &mut hand, &pool, &mut deploy, 1, 1, 3);
        assert!(
            matches!(second, ClickOutcome::Deployed(_)),
            "神1 与神0 不同名，应当正常上阵，实际 {second:?}"
        );
        assert_eq!(roster.gods.len(), 2);
    }

    // ── 双击 / 拖拽通路 ──────────────────────────────────────────

    fn shape8() -> BoardShape {
        BoardShape { rows: 8, cols: 8 }
    }

    /// 双击走的是"自动选位"：不需要玩家先点格子。
    #[test]
    fn 自动出牌落在空格上并消耗手牌() {
        let (mut roster, mut hand, _pool) = fixture(6, 2);
        let mut deploy = Deploy::default();
        let out = play_card_auto(&mut roster, &mut hand, &mut deploy, &shape8(), 0, ctx());
        assert!(matches!(out, ClickOutcome::Deployed(_)));
        assert_eq!(roster.gods.len(), 1);
        assert!(hand.slots[0].is_none(), "打出去的牌必须离开手牌");
        let g = &roster.gods[0];
        assert!(
            roster.occupant(g.row, g.col).is_some(),
            "落点必须真的站着人"
        );
    }

    /// **满员时同名卡仍然能升级。**
    ///
    /// 这条是"双击/拖拽"通路上最容易写错的一处：如果先挑空位再判同名，
    /// 上阵已满时会被"上阵已满"挡掉，而这一次明明是升级——升级不占人口。
    /// 幕一只有 9 波，玩家很快就会遇到满员，几乎一定会踩到。
    #[test]
    fn 满员时同名卡仍能升级() {
        let (mut roster, mut hand, _pool) = fixture(1, 2);
        let mut deploy = Deploy::default();
        play_card(&mut roster, &mut hand, &mut deploy, 0, (0, 0), ctx());
        assert_eq!(roster.gods.len(), 1);

        // 第二张也是"神0"：容量 1 已满，但这是一次升级。
        hand.slots[1] = Some(card("神0"));
        let out = play_card_auto(&mut roster, &mut hand, &mut deploy, &shape8(), 1, ctx());
        match out {
            ClickOutcome::Merged { stacks, level, .. } => {
                assert_eq!(stacks, 1);
                assert_eq!(level, ctx().level + ctx().merge_levels);
            }
            other => panic!("满员时同名卡应升级，实际 {other:?}"),
        }
        assert_eq!(roster.gods.len(), 1, "升级不该多出一尊");
        assert!(hand.slots[1].is_none());
    }

    /// 拖拽是"指定位置"：同名英雄拖到**已站人**的格子上，是升级而不是"该格已有单位"。
    #[test]
    fn 同名拖到已占格是升级() {
        let (mut roster, mut hand, _pool) = fixture(6, 2);
        let mut deploy = Deploy::default();
        play_card(&mut roster, &mut hand, &mut deploy, 0, (1, 2), ctx());

        hand.slots[1] = Some(card("神0"));
        let out = play_card(&mut roster, &mut hand, &mut deploy, 1, (1, 2), ctx());
        assert!(
            matches!(out, ClickOutcome::Merged { .. }),
            "同名卡拖到已站人的格子应该升级，实际 {out:?}"
        );
    }

    /// 自动选位必须是**随机**的，否则每次双击都往同一个角落堆。
    ///
    /// 这条测的是随机源本身没有退化：LCG 从 0 出发会永远输出 0，
    /// 于是"随机选位"会悄悄变成"永远选第一格"——不报错、不崩溃，
    /// 只是玩到第十张牌时让人觉得"怎么总放那儿"。
    #[test]
    fn 自动选位不是每次都同一格() {
        let shape = shape8();
        let roster = Roster::empty(6);
        let mut deploy = Deploy::default();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..24 {
            let cell = random_free_cell(&roster, &shape, &mut deploy.rng).expect("有空格");
            seen.insert(cell);
        }
        assert!(seen.len() > 1, "24 次落点全在 {seen:?}：随机源退化成了常量");
    }

    /// 按着抖一下不算拖拽，否则"点一下选牌"会被判成"拖过去松手"。
    #[test]
    fn 轻点不会被当成拖拽() {
        let mut deploy = Deploy::default();
        deploy.begin_drag(3);
        assert_eq!(deploy.end_drag(), None, "没超过阈值的位移不算拖拽");
        assert!(!deploy.pending());

        deploy.begin_drag(2);
        deploy.mark_drag_moved();
        assert_eq!(deploy.end_drag(), Some(2), "真的拖了要交出槽位");
    }

    /// 拖拽开始会顶掉选中态：两条规则同时想处理同一张牌时，
    /// 后发生的那一个（拖拽）说了算，否则松手那一刻会既放置又取消选中。
    #[test]
    fn 开始拖拽会清掉选中() {
        let mut deploy = Deploy {
            selected: Some(1),
            ..Deploy::default()
        };
        deploy.begin_drag(4);
        assert_eq!(deploy.selected, None);
        assert_eq!(deploy.dragging(), Some(4));
    }

    /// 一条 `PlayRequest` 能不能真的走完"消息 → 出牌 → 建模型"整条链路。
    ///
    /// 这是**双击与拖拽唯一没被别的测试覆盖的一段**：`play_card_auto` 的判定
    /// 有单测，但"手势写出的消息，有没有系统在读、读的时候资源齐不齐"
    /// 只能靠把 App 拉起来跑一帧。漏了 `add_message` 或系统没注册，
    /// 表现是"双击完全没反应"——而那种失败没有任何日志，最难查。
    #[test]
    fn 出牌请求能走完整条链路() {
        let c =
            tog_config::Config::load_dir(&tog_config::Config::default_dir()).expect("配置应能加载");
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let plan = c.run_plan(1).expect("幕一应能装配");
        let session = crate::run::Session {
            run: crate::run::build_run(&plan, &rules),
            plan,
            merge_levels: c.shop.pools.same_name_levels,
            merge_max: c.shop.pools.same_name_max_stacks,
            awake_mult: c.shop.pools.awake_pv_mult,
            rallied: false,
        };

        let (roster, mut hand, _pool) = fixture(6, 2);
        hand.slots[1] = None;

        let mut app = App::new();
        app.add_message::<PlayRequest>()
            .insert_resource(session)
            .insert_resource(BoardShape { rows: 8, cols: 8 })
            .insert_resource(crate::board::GodAssets {
                body: Handle::default(),
                head: Handle::default(),
                crown: Handle::default(),
            })
            .insert_resource(roster)
            .insert_resource(hand)
            .insert_resource(Deploy::default())
            .insert_resource(Toast::default())
            // `handle_play_requests` 读棋手来判断"天赋三选一是否还没选完"，
            // 所以夹具里必须有一个棋手——没有它，系统参数校验就会失败，
            // 而那堆报错里不会出现"Pilot"三个字（Bevy 的 Resource 校验只说"不存在"）。
            .insert_resource(crate::pilot::Pilot::from_config(&c))
            // `spawn_god` 会为躯干/头/冠各建一份材质，所以这个 `Assets` 必须在场。
            .insert_resource(Assets::<StandardMaterial>::default())
            .insert_resource(State::new(AppState::Ready))
            .add_systems(Update, handle_play_requests);

        app.world_mut().write_message(PlayRequest {
            slot: 0,
            at: DropAt::Anywhere,
        });
        app.update();

        let roster = app.world().resource::<Roster>();
        assert_eq!(roster.gods.len(), 1, "消息应该真的把牌打出去了");
        assert!(
            app.world().resource::<Hand>().slots[0].is_none(),
            "手牌应该少一张"
        );
    }
}
