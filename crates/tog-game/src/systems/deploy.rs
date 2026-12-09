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

use tog_config::combat::ProtoKeyCfg;

use crate::cards::{CardPool, Hand, HandCard};
use crate::components::god::{CellTile, spawn_god};
use crate::ctx::Deployer;
use crate::resources::board::{BoardShape, CELL, GodEntry, MergeKey, PantheonView, Roster};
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
    /// 取一个随机数。与自动布阵共用同一个 LCG 源。
    ///
    /// 开这个口子而不是让调用方自己造种子：`Deploy.rng` 是**这一局唯一**的
    /// 随机源，截图与量具的可复现性全靠它。第二处随机源一旦出现，
    /// "同一份配置跑两次不一样"就会变成一件没法归因的事。
    pub(crate) fn next_rand(&mut self) -> u64 {
        next_rand(&mut self.rng)
    }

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

/// 处理一次格子点击。
///
/// 两态语义，不需要"模式切换"按钮：
/// - 手上有选中的牌 → 放置（同名则转化；格子已占或超编则拒绝）
/// - 手上没选牌 → 点该格的单位只是**查看属性**，不再撤下
///
/// # 上阵为什么不能再撤下
/// 2026-12-06 的规则改为"上阵是承诺"：撤下的代价（免费换位 + 白嫖人口）
/// 让布阵退化成每回合的反复横跳。英雄离场只剩两条路——
/// ① 四张同名觉醒后自动回手（见 [`play_card`] 的 `AwakenedToHand`）；
/// ② 选中后 `S` / 拖到商店出售（见 `sale.rs`）。
/// 右键拖拽只改站位，不动编队。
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
    hand: &Hand,
    _pool: &CardPool,
    deploy: &mut Deploy,
    row: u8,
    col: u8,
    ctx: DeployCtx,
) -> PlayResult {
    match deploy.selected {
        Some(slot) => play_card(roster, hand, deploy, slot, (row, col), ctx),
        // 上阵不再直接撤下；点单位等价于"我要看它"。
        None => PlayResult::pure(
            roster
                .occupant(row, col)
                .map_or(ClickOutcome::Idle, |g| ClickOutcome::InspectGod(g.id)),
        ),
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
    hand: &Hand,
    deploy: &mut Deploy,
    slot: usize,
    cell: (u8, u8),
    ctx: DeployCtx,
) -> PlayResult {
    let (row, col) = cell;
    // 手牌的变更只往这里记，最后由 [`apply_hand_ops`] 一次施加。
    // 中途任何一条拒绝路径都直接 `return`，`ops` 随之丢弃——
    // 这就是"要么全做、要么全不做"，不需要手写回滚。
    let mut ops = Vec::new();
    // ① 同名卡：转化为等级；**叠满的那一张同时觉醒**，不新增单位。
    //
    // 这条**必须在"格子已占"检查之前**。顺序反过来的话，玩家想把同名卡
    // 打给已站人的格子会先被"该格已有单位"挡住，于是他必须找一个空格
    // 才能升级——而升级不该和位置有关。拖拽同理：拖到任何地方，
    // 只要场上有同名，这一次就是合成。
    // 非英雄牌（装备 / 锦囊 / 效果）不走这条路：它们**点击那一刻就结算**
    // （`cards::resolve_special_plays`），因为装备是穿在人身上、锦囊和效果
    // 根本没有落点。这里先过滤成英雄，是为了让"把装备牌拖到格子上"
    // 落到下面那个 `Rejected`，而不是让它静默地什么都不发生。
    let hero = hand
        .slots
        .get(slot)
        .and_then(Option::as_ref)
        .and_then(HandCard::as_hero)
        .cloned();
    if let Some(card) = hero
        && let Some(idx) = roster.gods.iter().position(|g| g.name == card.name)
    {
        // 材料判定三要素（万象棋）：名字已对，还要阶位与形态一致。
        // 本作当前每尊神只有一种形态，这两条恒真——它是为"将来加同英雄不同形态"
        // 准备的闸门：不一致时**当场拒绝**，而不是把两种形态的进度合到一起，
        // 让玩家看到"我明明没合这尊，它却自己金了"。
        let target = &roster.gods[idx];
        if target.rank != card.rank || target.proto != card.proto {
            return PlayResult::rejected("同名但不是同一形态，不能合成");
        }
        let key = Roster::merge_key(target);
        let before = roster.book.state(&key);
        if before.merges() >= ctx.merge_max {
            // 叠满即觉醒，也不会再有第 5 张（持有上限 = 1 + max）。
            // 这个分支实际进不来，但它是"上限写错"时唯一不会静默的地方。
            return PlayResult::rejected("已觉醒：这张同名卡不再生效");
        }
        // 觉醒点只由"这一张记完账之后是否叠满"决定。
        // **记录只做一次**：曾经在这里记一次、普通合成分支再记一次，
        // 于是第 2 张同名就拿到 2 次合成的等级，第 3 张就觉醒——
        // 症状是"觉醒提前一张"，而单元测试是唯一能稳定抓到它的地方。
        let will_awake = before.merges().saturating_add(1) >= ctx.merge_max;

        // ── 觉醒：英雄带账本回手，牌**不消耗** ──
        // 第 4 张同名打出的瞬间，英雄从棋盘撤下回到手牌区，账本记着 merges=3 /
        // awake=true。玩家重新打出它时走的是下面的"上阵"分支（场上已无同名），
        // 于是觉醒英雄重新上阵，带金身与觉醒后的等级。
        //
        // 为什么牌不消耗：这是"回手"而不是"再交一张换回原来的卡"。牌本就
        // 还在手里（take 之前就 clone 出来了），这一下只动账本与场上单位。
        // 手牌满时锦囊可能发不出来，但英雄卡绝不丢——它从未离开手牌。
        if will_awake {
            let state = roster.book.record_copy(key, ctx.merge_max);
            let id = roster.gods[idx].id;
            let name = roster.gods[idx].name.clone();
            let rank = roster.gods[idx].rank;
            // 觉醒这一下同样算一次合成：锦囊照常结算。
            roster.book.bump_pact();
            if roster.book.take_pact(ctx.pact_need) {
                ops.push(HandOp::Push(Box::new(HandCard::Trick)));
                println!("▶ 锦囊：累计 {} 次合成 → 得一张锦囊牌", ctx.pact_need);
            }
            let own =
                tog_core::personal_level(rank, state.merges(), ctx.rank_levels, ctx.merge_levels);
            println!(
                "▶ 觉醒回手：{name} 第 {} 张 → 个人 Lv{own}（阶位 {}+{} · 合成 {}+{}）+ 香火 {} = Lv{} · 面板 ×{:.2}",
                state.merges(),
                rank,
                u16::from(rank).saturating_mul(ctx.rank_levels),
                state.merges(),
                u16::from(state.merges()).saturating_mul(ctx.merge_levels),
                ctx.faith_bonus,
                own.saturating_add(ctx.faith_bonus),
                ctx.awake_mult,
            );
            // 这里只管把人从阵容拿掉；装备与面板的收尾在 `apply_outcome`
            // 统一做——纯函数不碰 ECS，也不依赖装备池。
            let _ = roster.undeploy(id);
            deploy.selected = None;
            return PlayResult {
                outcome: ClickOutcome::AwakenedToHand {
                    id,
                    name,
                    mult: ctx.awake_mult,
                },
                ops,
            };
        }

        if hand.slots.get(slot).and_then(Option::as_ref).is_none() {
            deploy.selected = None;
            return PlayResult::rejected("这张牌已经打出去了");
        }
        // 牌在这一刻离手。写进 ops 而不是立刻改，是为了让"合成了"与
        // "牌真的没了"由同一个施加点保证——中间任何一步 panic，世界不变。
        ops.push(HandOp::Take(slot));
        let state = roster.book.record_copy(key, ctx.merge_max);
        // ── 合成契约：攒够 `pact_need` 次合成，换一张锦囊牌 ──
        //
        // 顺序是"先加、再取"两件事，不是一行：
        //   `bump_pact` 无条件 +1；`take_pact` 只在**够了**的时候扣 `need`。
        // 于是不够时计数留着等下一次合成——这正是"攒"的字面意思。
        //
        // 扣在**发牌成功**这一侧（`take_pact` 与 `push` 紧挨着）：
        // 手牌满时牌发不出去，若计数已经清掉，那三次合成就是白费。
        // 这里恰好不会满——同名牌刚从槽里被 `take` 走，至少空出一格。
        roster.book.bump_pact();
        if roster.book.take_pact(ctx.pact_need) {
            ops.push(HandOp::Push(Box::new(HandCard::Trick)));
            // 自动路径靠这一行回答"锦囊到底有没有发出来"；
            // 玩家看到的是手牌栏里多了一张金色的「锦囊」。
            println!("▶ 锦囊：累计 {} 次合成 → 得一张锦囊牌", ctx.pact_need);
        }
        let god = &mut roster.gods[idx];
        god.merges = state.merges();
        god.awake = state.awake;
        // 立即重算个人等级，不必等下一次结算——玩家在这一拍就该看到数字变了。
        // 用完整公式而不是在原等级上 +8：原等级里含香火加成，直接加会重复计一份。
        let own = tog_core::personal_level(god.rank, god.merges, ctx.rank_levels, ctx.merge_levels);
        // saturating_add 在 u16 上已封顶，等价于 min(u16::MAX)；
        // 下一次 apply_levels 会按 rules 的 max（999）再收一次。
        god.level = own.saturating_add(ctx.faith_bonus);
        // 打一行账：合成是玩家唯一能主动刷个人等级的操作，必须能对出来。
        // 只写 toast 的话，自动局跑完看不到"合成到底有没有兑现等级"。
        println!(
            "▶ 合成：{name} 第 {} 张 → 个人 Lv{own}（阶位 {}+{} · 合成 {}+{}）+ 香火 {} = Lv{}",
            god.merges,
            god.rank,
            u16::from(god.rank).saturating_mul(ctx.rank_levels),
            god.merges,
            u16::from(god.merges).saturating_mul(ctx.merge_levels),
            ctx.faith_bonus,
            god.level,
            name = god.name
        );
        let out = ClickOutcome::Merged {
            id: god.id,
            name: god.name.clone(),
            level: god.level,
            stacks: god.merges,
            max: ctx.merge_max,
        };
        deploy.selected = None;
        return PlayResult { outcome: out, ops };
    }

    if roster.occupant(row, col).is_some() {
        return PlayResult::rejected("该格已有单位");
    }
    if !roster.has_room() {
        // 提示必须带**下一步动作**。Lv1 的人口上限是 3，而开局正好站着 3 尊——
        // 也就是说这张牌在开局必然打不出去，玩家会遇到的第一件事就是被拒绝。
        // 只说"已满"他会以为按钮坏了；说出三条出路（凑四张同名觉醒回手 /
        // 选中后按 S 卖一尊 / 按 E 升棋手）他才知道这是规则，不是故障。
        return PlayResult::rejected(
            "上阵已满：凑四张同名觉醒回手，或按 S 出售，或按 E 升棋手涨人口",
        );
    }
    let Some(taken) = hand.slots.get(slot).and_then(Option::as_ref).cloned() else {
        // 选中的槽位被别处清空了：状态自愈，不要让玩家卡在"手上没牌却说要放置"
        deploy.selected = None;
        return PlayResult::rejected("这张牌已经打出去了");
    };
    let HandCard::Hero(card) = taken else {
        // 兜底。上面的 `as_hero` 已经把它挡住了，正常走不到这里。
        // **放回去而不是吞掉**：吞掉会让一张牌凭空消失，
        // 而玩家看到的是"我点了它，然后它就没了"——查不到任何日志。
        // 没有 ops：牌本来就没被拿走，`return` 丢弃清单即等于"什么都没发生"。
        deploy.selected = None;
        return PlayResult::rejected("这张牌直接点它就能用，不用选格子");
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
        // 等级 = 香火全队加成 + 这张牌自己的个人等级（阶位 + 账本里的合成次数）。
        // 少了个人等级这一项，"撤下再上阵"会让一尊合过 2 次的神退回裸等级，
        // 而牌已经交出去了——这是本轮之前就存在的缺陷，觉醒把它放大成致命伤。
        level: ctx.faith_bonus.saturating_add(tog_core::personal_level(
            card.rank,
            state.merges(),
            ctx.rank_levels,
            ctx.merge_levels,
        )),
        merges: state.merges(),
        awake: state.awake,
        rank: card.rank,
        // 战技跟着卡走：卡是"招募入口"，它带的东西就是这一尊神的样子。
        art: card.art,
        row,
        col,
        // 核心身份同样跟着卡走：薪火加成问的是"场上有没有核心"，
        // 而"这张卡是不是核心"在卡池构造时就从 `god.role` 判过了。
        is_core: card.is_core,
    };
    match roster.deploy(god) {
        Some(id) => {
            deploy.selected = None;
            // 上阵成功：牌离手。放在这里而不是更早，是因为 `deploy` 可能失败——
            // 失败那条分支要把牌放回去，先 Take 再 Push 会让中间那一帧
            // 手牌里凭空少一张（投影是每帧重算的，玩家会看到牌闪一下）。
            ops.push(HandOp::Take(slot));
            // 按 id 回查而不是取 `last()`：`deploy` 把新单位追加到末尾是当前实现细节，
            // 一旦以后改成按行排序，`last()` 就会拿到别的单位。
            let outcome = match roster.find(id).and_then(|i| roster.gods.get(i)) {
                // 这一张既是上阵又是最后一次合成：两件事都要发生，
                // 所以交给 `Awakened`（它会先补模型再播提示）。
                Some(placed) if placed.awake => ClickOutcome::Awakened {
                    god: placed.clone(),
                    mult: ctx.awake_mult,
                },
                Some(placed) => ClickOutcome::Deployed(placed.clone()),
                None => ClickOutcome::Idle,
            };
            PlayResult { outcome, ops }
        }
        None => {
            // 前两道检查已经拦过，走到这里说明 `Roster::deploy` 的不变量变了。
            // 无论谁错，卡都不能凭空消失——放回手牌，让玩家能重试。
            // 账本那一次 `record_copy` 也要退回去，否则这一张会"没打出去却算过"。
            roster.book.rollback_copy(
                &MergeKey::of(&card.name, card.rank, card.proto),
                ctx.merge_max,
            );
            // `ops` 里此刻还是空的（Take 只在成功分支压入），所以这里
            // 只描述"把牌放回手牌"，净效果与过去 `hand.push` 一致。
            PlayResult {
                outcome: ClickOutcome::Rejected("上阵失败"),
                ops: vec![HandOp::Push(Box::new(HandCard::Hero(card)))],
            }
        }
    }
}

/// 同名即升级：场上已有这尊，落点无意义。
///
/// 返回 `Some` 表示"这一张是升级，已经处理完"；`None` 表示需要挑格子。
///
/// # 为什么先查同名
/// 同名是升级，与落点无关。若先挑格子，棋盘满时会被"没有空位"拒绝，
/// 而这一次明明是升级——升级不需要空位。
fn merge_if_present(
    roster: &mut Roster,
    hand: &Hand,
    deploy: &mut Deploy,
    slot: usize,
    ctx: DeployCtx,
) -> Option<PlayResult> {
    let card = hand.slots.get(slot).and_then(Option::as_ref)?.as_hero()?;
    if !roster.gods.iter().any(|g| g.name == card.name) {
        return None;
    }
    // 落点对升级无意义，传任何一个格子都不影响结果。
    Some(play_card(roster, hand, deploy, slot, (0, 0), ctx))
}

/// 自动选位出牌：**随机挑一个空格**（双击 / `Enter`）。
///
/// # 为什么是随机，而不是"最靠前"
/// 这两者的区别不是手感，是谁在做决定。系统替玩家挑位时，固定挑最前排
/// 会让每一次"双击"都做出同一个决定：前排挤满近战、后排空着，
/// 而玩家**从未参与**那个决定，也就不会想到去改它。
/// 随机至少让"再买一张"不总是同一个结果，玩家看到位置不对就会去拖——
/// 于是他从"没在布阵"变成"开始布阵"。
///
/// 这条理由只对**玩家按下的一次操作**成立。它不是"系统该怎么布阵"的答案——
/// 那个问题由 [`play_card_by_plan`] 回答，两者刻意不共用选位策略。
fn play_card_auto(
    roster: &mut Roster,
    hand: &Hand,
    deploy: &mut Deploy,
    shape: &BoardShape,
    slot: usize,
    ctx: DeployCtx,
) -> PlayResult {
    if let Some(out) = merge_if_present(roster, hand, deploy, slot, ctx) {
        return out;
    }
    let Some(cell) = random_free_cell(roster, shape, &mut deploy.rng) else {
        return PlayResult::rejected("棋盘上没有空位了");
    };
    play_card(roster, hand, deploy, slot, cell, ctx)
}

/// 自动选位出牌：**按原型排位**（`TOG_AUTO_DEPLOY` 专用）。
///
/// # 为什么不复用 [`play_card_auto`] 的随机
/// 那条随机的理由是"不替玩家做决定"——它成立的前提是**有个玩家在旁边看着**，
/// 看到位置不对会去拖。自动布阵没有玩家：它是量具，要回答的是
/// "这套配置、这条曲线，能不能打过这一波"。
/// 随机选位让同一个配置每次跑出不同结果，这个问题就永远没有答案。
///
/// 于是两个入口各自持有自己的选位策略，而上阵规则仍是同一份
/// [`play_card`]——分叉的只有"打哪一格"。
fn play_card_by_plan(
    roster: &mut Roster,
    hand: &Hand,
    deploy: &mut Deploy,
    shape: &BoardShape,
    slot: usize,
    ctx: DeployCtx,
) -> PlayResult {
    if let Some(out) = merge_if_present(roster, hand, deploy, slot, ctx) {
        return out;
    }
    let Some(proto) = hand
        .slots
        .get(slot)
        .and_then(Option::as_ref)
        .and_then(HandCard::as_hero)
        .map(|c| c.proto)
    else {
        // 槽位在手牌被别处清空后才轮到：与 `play_card` 里同一条自愈路径。
        deploy.selected = None;
        return PlayResult::rejected("这张牌已经打出去了");
    };
    let Some(cell) = planned_free_cell(roster, shape, proto) else {
        return PlayResult::rejected("棋盘上没有空位了");
    };
    play_card(roster, hand, deploy, slot, cell, ctx)
}

/// 排位键。**字段顺序就是优先级**：分列 → 深浅 → 列心距 → 行 → 列。
///
/// 起一个名字而不是直接写元组，是因为这个顺序本身就是规则：
/// 想看"凭什么挑这一格"，读这一行就够，不必去数五元组。
type SeatKey = (usize, u8, u32, u8, u8);

/// 按原型挑一个空格：扛得住的往前站，扛不住的往后站，各列人数先拉平。
///
/// # 依据有两条（2026-12-07 加了第二条）
///
/// 1. `Battle::pick_target` 同列取 row 最小者——同一列里站在前面的那尊替后面的挡刀。
/// 2. **射程**：近战（射程 1）站前排，远程站后排。射手站在最后一排也能打，
///    而近战站在最后一排要先走三步（`Unit::front`），那三步是白送的输出。
///
/// 第 2 条让"谁站前面"不再只是防御问题——它直接决定这一尊头两轮有没有输出。
/// 刺客因此从后排挪到前排：它脆，但射程 1，摆在后排等于让它先散步再打架。
///
/// 于是：
/// - **行**：坦克/战士/刺客取最小可用行，其余三种取最大可用行；
/// - **列**：挑当前己方人数最少的列。集火也是按列发生的，
///   全队挤一列等于让所有敌人打同一个目标；
/// - 再比到中线的距离、行、列，只为让结果确定且队伍不歪。
///
/// 这不是"最优布阵"，是一份**能被量具复现**的布阵。真正的最优要等
/// 玩家自己的选择——这里只需要一个不随机的起点。
fn planned_free_cell(roster: &Roster, shape: &BoardShape, proto: ProtoKeyCfg) -> Option<(u8, u8)> {
    let last_row = shape.rows_per_side().saturating_sub(1);
    let cols = shape.cols;
    // 到中线的**两倍**距离，整数比较：`f32` 不能当 `min_by_key` 的键。
    let mid2 = u32::from(cols.saturating_sub(1));
    let off = |col: u8| (u32::from(col) * 2).abs_diff(mid2);
    // 与 `combat.ron` 的 `range: 1` 一一对应。这里写死三个键而不是去查配置：
    // `planned_free_cell` 是纯函数（不拿 `GameData`），而"哪几个原型是近战"
    // 是原型表的**定义**，不是可调参数。射程真改了，这条也该一起改——
    // 单测 `自动布阵把近战放前排远程放后排` 会红。
    let front = matches!(
        proto,
        ProtoKeyCfg::Tank | ProtoKeyCfg::Warrior | ProtoKeyCfg::Assassin
    );

    let mut best: Option<(SeatKey, (u8, u8))> = None;
    for row in 0..shape.rows_per_side() {
        for col in 0..cols {
            if roster.occupant(row, col).is_some() {
                continue;
            }
            let crowd = roster.gods.iter().filter(|g| g.col == col).count();
            // 近战要让 row 最小，远程要让 row 最大：翻转一下，同一个比较方向。
            let depth = if front { row } else { last_row - row };
            let key: SeatKey = (crowd, depth, off(col), row, col);
            if best.as_ref().is_none_or(|(bk, _)| key < *bk) {
                best = Some((key, (row, col)));
            }
        }
    }
    best.map(|(_, cell)| cell)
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
///
/// 参数从七个收成两个（`ex` 是 [`Deployer`]，见 `ctx.rs`）：这七个里有五个
/// 是"把结果画出来"要用的同一组东西，而它们的来源永远是同一个系统。
/// 把手牌变更施加到世界。**这是手牌唯一的写入口。**
///
/// # 为什么写在这里而不是散在 `play_card` 里
///
/// `play_card` 有三个调用点（点击 / 双击 / 拖拽）与三个测试入口。过去每处
/// 都直接 `hand.take()` / `hand.push()`，于是"打出去要扣牌"这条规则要在
/// 六个地方各写一遍——漏一个就是"拖过去能白嫖一张"。现在纯函数只描述意图，
/// 施加只有这一处。
///
/// # 视图先行
///
/// `Take` 会**同时** despawn 实体并清掉 `Hand.slots` 那一格。两者都做，是因为
/// 同一帧里后面的逻辑（自动布阵的下一张、`Shop` 的持有上限判定）读的是视图，
/// 而界面画的是实体。只改一个就会出现"牌在界面上没了、判定却以为还在"。
/// 下一帧 `project_hand_view` 从实体重算，两者重新对齐。
fn apply_hand_ops(ex: &mut Deployer, ops: Vec<HandOp>) {
    if ops.is_empty() {
        return;
    }
    let Deployer {
        commands,
        hand,
        hand_cards,
        ..
    } = ex;
    for op in ops {
        match op {
            HandOp::Take(slot) => {
                if let Some((entity, _)) = hand_cards.iter().find(|(_, s)| s.0 == slot) {
                    commands.entity(entity).despawn();
                }
                if let Some(cell) = hand.slots.get_mut(slot) {
                    *cell = None;
                }
            }
            HandOp::Push(card) => {
                let Some(slot) = hand.append_slot() else {
                    // 手牌满：牌真的发不出来。打一行日志而不是静默丢弃——
                    // 玩家看到的是"说好的锦囊呢"，而这是他唯一能查的线索。
                    println!("▶ 手牌已满：{} 未能发出", card.name());
                    continue;
                };
                // 只写视图。实体的补建交给 `ui::cards::sync_hand_entities`——
                // 它每帧把"视图里有、实体里没有"的牌补上，比在这里
                // 跨模块 spawn 卡面干净：布阵系统不该知道一张牌画多宽。
                hand.slots[slot] = Some(*card);
            }
        }
    }
}

fn apply_outcome(result: PlayResult, ex: &mut Deployer, shape: &BoardShape) {
    // **先施加手牌变更，再处理表现。**
    //
    // 顺序不能反：`Deployed` 分支要 spawn 模型，而模型生成失败时玩家该看到的是
    // "牌没了、人也没了"还是"牌还在、可以重试"？后者才是可解释的。先改世界、
    // 再改表现，意味着任何一处表现层 panic 都不会让手牌停在"半张"状态。
    let PlayResult { outcome, ops } = result;
    apply_hand_ops(ex, ops);
    match outcome {
        ClickOutcome::Deployed(god) => {
            spawn_god(&mut ex.commands, &ex.assets, &mut ex.materials, shape, &god);
            ex.toast.show(format!("{} 上阵", god.name));
        }
        ClickOutcome::Merged {
            name,
            level,
            stacks,
            max,
            ..
        } => {
            // 控制台那一行由 `play_card` 里的「▶ 合成：... 个人 Lv.. + 香火 ..」
            // 统一出（带完整账目），这里不再重复打一遍——两条并排会让
            // 自动局的读数像合成发生了两次。
            // toast 仍要显示：它带 {stacks}/{max} 进度，玩家靠它看到锦囊还差几次。
            ex.toast
                .show(format!("{name} 同名转化：Lv{level}（{stacks}/{max}）"));
        }
        ClickOutcome::Awakened { god, mult } => {
            // 只在"这一张既是上阵又叠满"时到达（原地叠满已改走回手）。
            // 按 id 查模型，缺了才建——无条件 `spawn_god` 会让同一尊多出一尊。
            if !ex.roots.iter().any(|(_, root)| root.id == god.id) {
                spawn_god(&mut ex.commands, &ex.assets, &mut ex.materials, shape, &god);
            }
            println!("▶ 觉醒：{} 面板 ×{mult:.2}", god.name);
            ex.toast
                .awake(format!("{} 觉醒！面板 ×{mult:.2}，金冠加身", god.name));
        }
        ClickOutcome::AwakenedToHand { id, name, mult } => {
            // 四张同名的终点：金身英雄离场，卡留在手牌区。
            // 必须销毁模型——留着它就成了"卡在手、人还在场"的两份真相。
            if let Some((entity, _)) = ex.roots.iter().find(|(_, root)| root.id == id) {
                ex.commands.entity(entity).despawn();
            }
            // 离场三件套：模型销毁 + 装备归还 + 面板清钉。
            // 少任何一件都会留下"人已走、状态还在他身上"的脏账。
            let n = ex.gear.unequip_departed(id);
            if ex.insp.selected_target() == Some(crate::inspect::Target::God(id)) {
                ex.insp.clear_target();
            }
            println!("▶ 觉醒回手：{name} 面板 ×{mult:.2}，脱下 {n} 件装备，重新打出即可上阵");
            ex.toast
                .awake(format!("{name} 觉醒回手！面板 ×{mult:.2}，重新打出上阵"));
        }
        ClickOutcome::InspectGod(_) => {
            // 面板由 `click_tile` 的 observer 直接钉住；这里只负责不落到 Rejected。
        }
        ClickOutcome::Rejected(reason) => ex.toast.warn(reason),
        ClickOutcome::Idle => {}
    }
}

/// 处理手牌侧发来的出牌请求。
fn handle_play_requests(
    mut requests: MessageReader<PlayRequest>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    session: Res<Session>,
    pilot: Res<crate::pilot::Pilot>,
    mut ex: Deployer,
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
            DropAt::Anywhere => play_card_auto(
                &mut ex.roster,
                &ex.hand,
                &mut ex.deploy,
                &shape,
                req.slot,
                ctx,
            ),
            DropAt::Cell(row, col) => play_card(
                &mut ex.roster,
                &ex.hand,
                &mut ex.deploy,
                req.slot,
                (row, col),
                ctx,
            ),
        };
        trace(format!("请求 {:?} → {:?}", req, outcome));
        apply_outcome(outcome, &mut ex, &shape);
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
            .and_then(HandCard::as_hero)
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

/// 手牌里第一张非空槽位。三个"不指定牌"的入口共用这一条取法。
///
/// 单独抽出来是因为它是**一条规则**（"取最靠左的那张"），而不是一次取值：
/// 将来若改成"取最便宜的"或"取最后打出的那张"，只改这里一处。
fn first_hand_slot(hand: &Hand) -> Option<usize> {
    // 只找**英雄牌**：这条是"不指定牌"的三个入口共用的取法，
    // 而装备/锦囊/效果走的是点击即结算（`cards::resolve_special_plays`）。
    // 取到一张装备牌再交给 `play_card`，结果是每 0.6 秒报一次
    // "这张牌不用选格子"，把真正的提示刷掉。
    hand.slots
        .iter()
        .position(|s| s.as_ref().is_some_and(|c| c.as_hero().is_some()))
}

/// 手牌里第一张**打得出去**的牌。`None` 表示这一波已经布完。
///
/// 三件事任一成立就算能打：同名（升级，不看人口与空位）、或者还有人口且有空格。
///
/// # 为什么不是"第一张非空"
/// 人口满了、手上又是一张新牌时，"第一张非空"会被拒绝，而后面那张**同名可升级**
/// 的牌永远轮不到；自动布阵每 0.6 秒重试一次，于是提示每 0.6 秒刷一遍。
/// 玩家看到的是"屏幕上一直在喊上阵已满"，而实际上他手上就有一张能打的牌。
fn next_deployable(roster: &Roster, hand: &Hand, shape: &BoardShape) -> Option<usize> {
    // 有没有空格的算法与 `random_free_cell` 同一条：一行一行数。
    // 只问"有没有"，不挑是哪一个。
    let any_free = (0..shape.rows_per_side())
        .any(|row| (0..shape.cols).any(|col| roster.occupant(row, col).is_none()));
    hand.slots.iter().position(|slot| {
        let Some(card) = slot.as_ref().and_then(HandCard::as_hero) else {
            return false;
        };
        roster.gods.iter().any(|g| g.name == card.name) || (roster.has_room() && any_free)
    })
}

/// 自动布阵的下一步（开关 + 上限 + 可打，三者合一）。
///
/// 判据只有这一份：布阵系统拿它决定"还布不布"，`auto_advance` 拿它决定
/// "整备该不该等"。两处各写一遍的后果是"布到一半就开战"——
/// 而少上几尊正好会污染"自动布阵能不能通关"这个验收项。
pub(crate) fn auto_deploy_step(roster: &Roster, hand: &Hand, shape: &BoardShape) -> Option<usize> {
    let flags = crate::flags::get();
    if !flags.auto_deploy
        || flags
            .auto_deploy_max
            .is_some_and(|n| roster.gods.len() >= n)
    {
        return None;
    }
    next_deployable(roster, hand, shape)
}

/// 把手牌第一张**随机**打到某个空格。返回新上阵的那一尊。
///
/// `Enter` 与未来的"自动补齐"走这里。上阵规则只在 [`play_card`] 一份，
/// 这里只负责"打哪一格"——多入口各写一份规则，迟早会有一处忘了查上阵上限。
///
/// 以前这里借 `deploy.selected` 中转（先设选中态，再调 `click_cell`），
/// 为的是复用同名分支。现在同名分支本身就在 [`merge_if_present`] 里，
/// 中转就不必了——而"为了复用而临时改一个全局状态"会在任何一条提前
/// return 的路径上留下脏选中态，那种脏状态玩家看到的是"没点过牌，却有一张亮着"。
fn push_card_anywhere(
    roster: &mut Roster,
    hand: &Hand,
    deploy: &mut Deploy,
    shape: &BoardShape,
    ctx: DeployCtx,
) -> PlayResult {
    let Some(slot) = first_hand_slot(hand) else {
        return PlayResult::rejected("手牌已空");
    };
    play_card_auto(roster, hand, deploy, shape, slot, ctx)
}

/// `Enter`：把手牌第一张随机放到某个空格。
///
/// 这是布阵的**键盘兜底**。鼠标点击依赖 picking 命中 3D 格子，
/// 而命中链路在无头环境里验证不了；如果它哪天因为相机或层级改动而失效，
/// 至少还有一条能走通的路径，不至于"游戏打不开"。
fn hotkey_deploy(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    session: Res<Session>,
    pilot: Res<crate::pilot::Pilot>,
    mut ex: Deployer,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::Enter) {
        return;
    }
    if crate::pilot::talent_locked(&pilot) {
        return;
    }
    let ctx = session.deploy_ctx();
    let outcome = push_card_anywhere(&mut ex.roster, &ex.hand, &mut ex.deploy, &shape, ctx);
    apply_outcome(outcome, &mut ex, &shape);
}

/// 开发期自动布阵：`TOG_AUTO_DEPLOY=1` 时每隔 0.6 秒把手牌第一张**按原型排位**打出去。
///
/// # 两个用途，一个开关
/// 1. **链路验证**：鼠标事件在无头环境里点不出来，但"手牌减少 → 棋盘多一尊 →
///    全队数 +1"是可以自动验证的。它走的是与真实操作**同一个** [`play_card`]，
///    差别只在"打哪一格"。所以它能证明链路通，证明不了"鼠标能点中"——
///    后者仍然只能人眼确认一次。
/// 2. **量具**：答案是"这套配置能不能打过这一波"时，落点必须可复现，
///    所以这里用 [`planned_free_cell`] 而不是随机（理由见 [`play_card_by_plan`]）。
///
/// 这两件事共用一个开关是有意的：能自动布阵的玩家，才谈得上"自动通关"。
///
/// # 0.6 秒不是随手写的
/// 它要小于 [`auto_advance`] 在整备页的等待（1 秒），否则每次整备只来得及布一张。
/// 而"布完才开战"这条约束由 `auto_advance` 读 [`auto_deploy_step`] 保证——
/// 节流只决定**布得多快**，不决定**布几张**。
fn auto_deploy(
    time: Res<Time>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    session: Res<Session>,
    mut timer: Local<f32>,
    mut ex: Deployer,
) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    *timer += time.delta_secs();
    if *timer < 0.6 {
        return;
    }
    *timer = 0.0;

    let Some(slot) = auto_deploy_step(&ex.roster, &ex.hand, &shape) else {
        // 布完了（手牌没有打得出的牌、或到了 `TOG_AUTO_DEPLOY_MAX`）。
        // 这里不写提示：它是"这一波结束"，不是一次失败。
        return;
    };
    let ctx = session.deploy_ctx();
    let outcome = play_card_by_plan(&mut ex.roster, &ex.hand, &mut ex.deploy, &shape, slot, ctx);
    // `TOG_DEBUG_INPUT=1` 时把落点打出来：排位规则是"看得见才敢信"的那一类，
    // 而无声的自动布阵只能靠"结果不对再去查"发现问题。
    if let ClickOutcome::Deployed(god) | ClickOutcome::Awakened { god, .. } = &outcome.outcome {
        trace(format!(
            "自动布阵：{} {:?} → ({}, {})",
            god.name, god.proto, god.row, god.col
        ));
    }
    apply_outcome(outcome, &mut ex, &shape);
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
///
/// 比其余三个布阵入口多一个 `pool`：只有"撤回"这条路要按牌池反查卡面。
/// 它没有进 [`Deployer`]——那会让另外三个入口凭空依赖牌池（见 `ctx.rs` 的说明）。
fn click_tile(
    event: On<PointerClick>,
    tiles: Query<&CellTile>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    session: Res<Session>,
    pool: Res<CardPool>,
    mut ex: Deployer,
) {
    // 右键交给布阵拖拽（sale.rs），这里只认左键。
    if event.button != PointerButton::Primary || *state.get() != AppState::Ready {
        return;
    }
    let Ok(tile) = tiles.get(event.entity) else {
        return;
    };
    let (row, col) = (tile.row, tile.col);

    trace(format!(
        "tile ({row},{col}) 被点 · 选中 {:?}",
        ex.deploy.selected
    ));
    let ctx = session.deploy_ctx();
    let outcome = click_cell(
        &mut ex.roster,
        &ex.hand,
        &pool,
        &mut ex.deploy,
        row,
        col,
        ctx,
    );
    trace(format!("tile ({row},{col}) → {outcome:?}"));
    // 单击场上英雄 = 钉住属性面板。走 Inspector 的同一条 toggle 通路，
    // 与点头顶牌一致：第二次点同一尊收起，点别人换目标。
    if let ClickOutcome::InspectGod(id) = outcome.outcome {
        let target = crate::inspect::Target::God(id);
        ex.insp.toggle(target);
        if let Some(i) = ex.roster.find(id) {
            ex.roster.selected = i;
        }
        return;
    }
    apply_outcome(outcome, &mut ex, &shape);
}

#[cfg(test)]
mod tests {
    // ── 测试侧的"施加器" ──────────────────────────────────────────────
    //
    // 生产环境里 `apply_hand_ops` 做这件事（它还要 despawn 实体）。
    // 测试没有 World，只改视图——断言的对象仍是同一份 `hand.slots`，
    // 于是"打出去的牌有没有离开手牌"这类断言一个字都不用改。
    fn apply_ops_to_view(hand: &mut Hand, ops: Vec<HandOp>) {
        for op in ops {
            match op {
                HandOp::Take(slot) => {
                    if let Some(cell) = hand.slots.get_mut(slot) {
                        *cell = None;
                    }
                }
                HandOp::Push(card) => {
                    if let Some(slot) = append_slot_of(hand) {
                        hand.slots[slot] = Some(*card);
                    }
                }
            }
        }
    }

    /// 与 `Hand::append_slot` 同一口径：最右一张之后，右边没位置再回填。
    fn append_slot_of(hand: &Hand) -> Option<usize> {
        match hand.slots.iter().rposition(Option::is_some) {
            None => (!hand.slots.is_empty()).then_some(0),
            Some(last) if last + 1 < hand.slots.len() => Some(last + 1),
            Some(_) => hand.slots.iter().position(Option::is_none),
        }
    }

    fn click_cell_t(
        roster: &mut Roster,
        hand: &mut Hand,
        pool: &CardPool,
        deploy: &mut Deploy,
        row: u8,
        col: u8,
        ctx: DeployCtx,
    ) -> ClickOutcome {
        let r = click_cell(roster, hand, pool, deploy, row, col, ctx);
        apply_ops_to_view(hand, r.ops);
        r.outcome
    }

    fn play_card_t(
        roster: &mut Roster,
        hand: &mut Hand,
        deploy: &mut Deploy,
        slot: usize,
        cell: (u8, u8),
        ctx: DeployCtx,
    ) -> ClickOutcome {
        let r = play_card(roster, hand, deploy, slot, cell, ctx);
        apply_ops_to_view(hand, r.ops);
        r.outcome
    }

    fn auto_t(
        roster: &mut Roster,
        hand: &mut Hand,
        deploy: &mut Deploy,
        shape: &BoardShape,
        slot: usize,
        ctx: DeployCtx,
    ) -> ClickOutcome {
        let r = play_card_auto(roster, hand, deploy, shape, slot, ctx);
        apply_ops_to_view(hand, r.ops);
        r.outcome
    }

    fn plan_t(
        roster: &mut Roster,
        hand: &mut Hand,
        deploy: &mut Deploy,
        shape: &BoardShape,
        slot: usize,
        ctx: DeployCtx,
    ) -> ClickOutcome {
        let r = play_card_by_plan(roster, hand, deploy, shape, slot, ctx);
        apply_ops_to_view(hand, r.ops);
        r.outcome
    }

    use super::*;
    use crate::cards::{Card, Toast};

    fn card(name: &str) -> Card {
        card_with(name, tog_config::combat::ProtoKeyCfg::Mage)
    }

    /// 指定原型。原型是排位的唯一依据，所以布阵测试必须能控制它。
    fn card_with(name: &str, proto: ProtoKeyCfg) -> Card {
        Card {
            name: name.to_string(),
            pantheon_id: "Metal".to_string(),
            pantheon: "儒".to_string(),
            pantheon_full: "礼乐·儒门".to_string(),
            role: "核心".to_string(),
            proto,
            proto_label: proto.name().to_string(),
            tag: "礼序".to_string(),
            note: "位次加成源".to_string(),
            resonance: "礼法自然".to_string(),
            color: Color::srgb(0.78, 0.26, 0.22),
            art: tog_core::Art::Cleave,
            rank: 5,
            cost: 3,
            is_neutral: false,
            is_core: true,
            xp_on_level_up: 0,
        }
    }

    /// 与 `shop.ron` 的 `same_name_levels = 8` / `same_name_max_stacks = 3` /
    /// `awake_pv_mult = 1.2` 一致。
    fn ctx() -> DeployCtx {
        DeployCtx {
            faith_bonus: 100,
            rank_levels: 2,
            merge_levels: 8,
            merge_max: 3,
            awake_mult: 1.2,
            pact_need: 3,
        }
    }

    fn fixture(capacity: usize, hand_cards: usize) -> (Roster, Hand, CardPool) {
        let roster = Roster::empty(capacity);
        let mut hand = Hand {
            slots: vec![None; 8],
        };
        for i in 0..hand_cards {
            hand.slots[i] = Some(HandCard::Hero(card(&format!("神{i}"))));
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
        let outcome = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 0, 3, ctx());
        assert!(matches!(outcome, ClickOutcome::Deployed(_)));
        assert_eq!(roster.gods.len(), 1);
        assert_eq!(roster.gods[0].row, 0);
        assert_eq!(roster.gods[0].col, 3);
        assert!(hand.slots[0].is_none(), "打出去的牌必须离开手牌");
        assert!(!deploy.pending(), "放置成功后要清掉选中态");
    }

    /// 自动布阵要按原型排位：近战前排，其余后排。
    ///
    /// 这条断言钉的不是"手感"，是一条**机制**：`pick_target` 同列取 row 最小者，
    /// 所以站在前面的那尊替后面的挡刀。把法师放在前排，等于让最脆的那个先挨打。
    /// 自动布阵若随机选位，这条机制就会被随机数掩盖——量出来的胜率不可复现。
    #[test]
    fn 自动布阵把近战放前排远程放后排() {
        let shape = BoardShape { rows: 8, cols: 8 };
        let roster = Roster::empty(6);
        let last_row = shape.rows_per_side() - 1;

        for proto in [
            ProtoKeyCfg::Tank,
            ProtoKeyCfg::Warrior,
            ProtoKeyCfg::Assassin,
        ] {
            let (row, _) = planned_free_cell(&roster, &shape, proto).expect("空棋盘必有空格");
            assert_eq!(
                row,
                0,
                "{} 是近战（射程 1），站后排等于先白走几步",
                proto.name()
            );
        }
        for proto in [ProtoKeyCfg::Mage, ProtoKeyCfg::Ranger, ProtoKeyCfg::Support] {
            let (row, _) = planned_free_cell(&roster, &shape, proto).expect("空棋盘必有空格");
            assert_eq!(row, last_row, "{} 射程够，站最后一排也能打", proto.name());
        }
    }

    /// 走一遍自动布阵：挑"第一张打得出的牌"→ 按原型排位打出去。
    ///
    /// 与 `auto_deploy` 系统同一对函数（`next_deployable` + `play_card_by_plan`），
    /// 但不经过 ECS：那一层要的是时间与实体，这里要的是规则。
    fn auto_step(
        roster: &mut Roster,
        hand: &mut Hand,
        deploy: &mut Deploy,
        shape: &BoardShape,
    ) -> ClickOutcome {
        let Some(slot) = next_deployable(roster, hand, shape) else {
            return ClickOutcome::Idle;
        };
        plan_t(roster, hand, deploy, shape, slot, ctx())
    }

    /// 自动布阵要把新单位放进**空列**，不往已经站人的列上加。
    ///
    /// 集火按列发生（`pick_target`）：一列两尊，等于替敌人省下一个"换目标"的回合。
    /// 这条测试用"一尊法师先站中央列，再放一尊坦克"制造冲突——
    /// 没有分列规则时，坦克会跟着法师落进同一列（列心距更小）。
    #[test]
    fn 自动布阵不把新单位放进已经站人的列() {
        // 单边 4 行、4 列：中央两列的列心距并列，落点因此可预期。
        let shape = BoardShape { rows: 8, cols: 4 };
        let (mut roster, mut hand, _pool) = fixture(6, 2);
        hand.slots[0] = Some(HandCard::Hero(card_with("法师甲", ProtoKeyCfg::Mage)));
        hand.slots[1] = Some(HandCard::Hero(card_with("坦克乙", ProtoKeyCfg::Tank)));
        let mut deploy = Deploy::default();

        for i in 0..2 {
            let out = auto_step(&mut roster, &mut hand, &mut deploy, &shape);
            assert!(
                matches!(out, ClickOutcome::Deployed(_)),
                "第 {} 张：{out:?}",
                i + 1
            );
        }

        let mage = roster
            .gods
            .iter()
            .find(|g| g.name == "法师甲")
            .expect("已有");
        let tank = roster
            .gods
            .iter()
            .find(|g| g.name == "坦克乙")
            .expect("已有");
        assert_eq!(mage.row, shape.rows_per_side() - 1, "法师该在后排");
        assert_eq!(tank.row, 0, "坦克该在前排");
        assert_ne!(
            tank.col, mage.col,
            "新单位要避开已站人的列：法师在 ({}, {})，坦克落到了 ({}, {})",
            mage.row, mage.col, tank.row, tank.col
        );
    }

    /// 满盘时自动布阵应当"停手"，而不是每 0.6 秒被拒绝一次。
    ///
    /// 停手（`Idle`）与失败（`Rejected`）的区别不是文案：`Rejected` 会写提示，
    /// 而自动布阵每 0.6 秒重试一次，用 `Rejected` 就是每 0.6 秒刷一条提示。
    #[test]
    fn 棋盘满了自动布阵会停手而不是丢牌() {
        let shape = BoardShape { rows: 2, cols: 1 };
        let (mut roster, mut hand, _pool) = fixture(4, 2);
        let mut deploy = Deploy::default();

        let first = auto_step(&mut roster, &mut hand, &mut deploy, &shape);
        assert!(matches!(first, ClickOutcome::Deployed(_)), "{first:?}");

        let second = auto_step(&mut roster, &mut hand, &mut deploy, &shape);
        assert_eq!(second, ClickOutcome::Idle, "满盘该停手");
        assert_eq!(
            hand.slots.iter().flatten().count(),
            1,
            "停手时那张牌必须留在手上"
        );
    }

    /// 人口满了以后，自动布阵要跳过打不出的新牌，去打后面那张同名的。
    ///
    /// 这是"取第一张非空"真实坑过的地方：人口 3 满了、手牌第 1 张是新神、
    /// 第 2 张是同名可升级的。按"第一张非空"取，会一直重试第 1 张、
    /// 一直提示上阵已满，而那张**能打出去**的牌永远轮不到。
    #[test]
    fn 人口满了自动布阵会跳过打不出的牌() {
        let shape = BoardShape { rows: 8, cols: 8 };
        let (mut roster, mut hand, _pool) = fixture(1, 3);
        hand.slots[0] = Some(HandCard::Hero(card_with("关胜", ProtoKeyCfg::Warrior)));
        hand.slots[1] = Some(HandCard::Hero(card_with("朱仝", ProtoKeyCfg::Support)));
        hand.slots[2] = Some(HandCard::Hero(card_with("关胜", ProtoKeyCfg::Warrior)));
        let mut deploy = Deploy::default();
        // 先按正常路径上一尊，占满容量 1。
        let first = plan_t(&mut roster, &mut hand, &mut deploy, &shape, 0, ctx());
        assert!(matches!(first, ClickOutcome::Deployed(_)), "{first:?}");
        assert!(!roster.has_room(), "夹具本身要处于人口满的状态");

        let slot = next_deployable(&roster, &hand, &shape).expect("同名那张能打出去");
        assert_eq!(slot, 2, "要跳过第 1 张新牌，选后面那张同名的");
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
            click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx()),
            ClickOutcome::Deployed(_)
        ));

        // 容量 1，再放一尊（不同的格子）→ 超编
        deploy.selected = Some(1);
        let full = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 1, 1, ctx());
        assert_eq!(
            full,
            ClickOutcome::Rejected(
                "上阵已满：凑四张同名觉醒回手，或按 S 出售，或按 E 升棋手涨人口",
            )
        );
        assert!(hand.slots[1].is_some(), "被拒绝时牌必须留在手里");

        // 换一个容量足够的阵容，点已经站人的格子 → 占位
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            ..Deploy::default()
        };
        click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
        deploy.selected = Some(1);
        let taken = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
        assert_eq!(taken, ClickOutcome::Rejected("该格已有单位"));
    }

    /// 上阵是承诺：没选牌时点自己人只查看属性，绝不撤下。
    /// 这条断言钉的是新规则最容易回退的一处——旧的撤下分支删掉后，
    /// 很容易有人为了让"点错了想反悔"而把它悄悄加回来。
    #[test]
    fn 没选牌时点单位只查看不撤下() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            ..Deploy::default()
        };
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 2, 4);
        let id = roster.gods[0].id;
        let hand_len = hand.len();

        // 手上没牌 → 这一下是查看
        deploy.selected = None;
        let outcome = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 2, 4, ctx());
        assert_eq!(outcome, ClickOutcome::InspectGod(id));
        assert_eq!(roster.gods.len(), 1, "点单位绝不能把它撤下来");
        assert_eq!(hand.len(), hand_len, "点单位也不能凭空多出一张牌");
    }

    #[test]
    fn 手牌满时点单位也不能撤下() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            ..Deploy::default()
        };
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 1, 1);
        // 把手牌全部填满
        for (i, slot) in hand.slots.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(HandCard::Hero(card(&format!("填充{i}"))));
            }
        }
        let outcome = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 1, 1, ctx());
        assert!(matches!(outcome, ClickOutcome::InspectGod(_)));
        assert_eq!(roster.gods.len(), 1, "任何情况下都不能普通撤下");
    }

    /// 点空格且手上没牌：什么也不该发生，更不能误判成"撤下"。
    #[test]
    fn 点空格无操作() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();
        let outcome = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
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
        let outcome = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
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
        click_cell_t(roster, hand, pool, deploy, row, col, ctx())
    }

    #[test]
    fn 同名卡转化为等级而不新增单位() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy::default();

        let first = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);
        let ClickOutcome::Deployed(god) = first else {
            panic!("第一张应当上阵，实际 {first:?}");
        };
        // 香火加成 100 + 阶位 5×2 = 110；新牌自带阶位底子，不是白拿全队等级
        assert_eq!(god.level, 100 + 5 * 2, "新上阵单位取香火加成加自身阶位底子");
        assert_eq!(roster.gods.len(), 1);

        // 第二张同名：转化，不新增。
        hand.slots[0] = Some(HandCard::Hero(card("神0")));
        let merged = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 1, 1);
        let ClickOutcome::Merged {
            level, stacks, max, ..
        } = merged
        else {
            panic!("同名应当转化，实际 {merged:?}");
        };
        assert_eq!(stacks, 1);
        assert_eq!(max, 3);
        assert_eq!(level, 100 + 5 * 2 + 8, "香火加成 + 阶位底子 + 8");
        assert_eq!(roster.gods.len(), 1, "同名转化绝不能新增单位");
        assert!(hand.slots[0].is_none(), "牌必须被消耗");
        assert_eq!(roster.gods[0].merges, 1);
    }

    /// 三次合成 = 觉醒，而且觉醒的英雄**离场回手**。
    /// 这是万象棋"4 张同名（1 本体 + 3 合成）"的对应实现。
    #[test]
    fn 第三次合成觉醒并回手() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);
        let id = roster.gods[0].id;

        for i in 0..2 {
            hand.slots[0] = Some(HandCard::Hero(card("神0")));
            let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
            assert!(
                matches!(out, ClickOutcome::Merged { .. }),
                "第 {} 次合成不该觉醒，实际 {out:?}",
                i + 2
            );
        }
        assert_eq!(roster.gods[0].merges, 2);
        assert!(!roster.gods[0].awake, "两次合成不是觉醒点");

        hand.slots[0] = Some(HandCard::Hero(card("神0")));
        let third = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        let ClickOutcome::AwakenedToHand {
            id: gone,
            name,
            mult,
        } = third
        else {
            panic!("第三次合成应当觉醒回手，实际 {third:?}");
        };
        assert_eq!(gone, id);
        assert_eq!(name, "神0");
        assert!((mult - 1.2).abs() < 1e-6, "乘区来自 ctx，不是写死的");
        assert!(roster.gods.is_empty(), "觉醒英雄必须离场，不能站在原地");
        assert_eq!(roster.book.awake_count(), 1, "账本要记住这尊已觉醒");
        let c = card("神0");
        let state = roster.book.state(&MergeKey::of(&c.name, c.rank, c.proto));
        assert_eq!(state.merges(), 3);
        assert!(state.awake);
        assert_eq!(
            tog_core::personal_level(5, 3, 2, 8),
            5 * 2 + 3 * 8,
            "香火加成 + 阶位底子 + 3×8：觉醒这一张同样 +8 级"
        );
        // 觉醒这一下同样算合成，锦囊照发；英雄卡本身**没有**被消耗。
        assert!(
            hand.slots
                .iter()
                .flatten()
                .any(|c| matches!(c, HandCard::Trick)),
            "第 3 次合成应发一张锦囊"
        );
        assert!(
            hand.slots.iter().flatten().any(|c| c.name() == "神0"),
            "回手的英雄卡必须还在手牌区"
        );
    }

    /// 觉醒回手后重新上阵：金身与账本进度一起带回来。
    #[test]
    fn 觉醒回手后重新上阵保留觉醒状态() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);
        for _ in 0..3 {
            hand.slots[0] = Some(HandCard::Hero(card("神0")));
            place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        }
        assert!(roster.gods.is_empty(), "夹具本身要处于觉醒回手状态");

        // 打出的还是那张留在手里的同名卡（这里取回同一槽位）。
        hand.slots[0] = Some(HandCard::Hero(card("神0")));
        let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 2, 1);
        // 账本里已有觉醒标记，重新上阵走的是"既是上阵又叠满"那条：
        // 返回 `Awakened`（生成金身模型）而不是普通 `Deployed`。
        let ClickOutcome::Awakened { god, .. } = out else {
            panic!("觉醒后重新上阵应当成功，实际 {out:?}");
        };
        assert!(god.awake, "金身必须跟着英雄，而不是随离场丢失");
        assert_eq!(god.merges, 3);
        assert_eq!(god.level, 100 + 5 * 2 + 3 * 8);
        assert_eq!((god.row, god.col), (2, 1));
    }

    /// 合成进度跟着**英雄**走，不跟着阵位走。
    ///
    /// 右键换位只改 `row/col`（`sale::move_unit`），不动账本。
    /// 于是"换个前排位置"不该把攒下的合成白送回去。
    #[test]
    fn 换位后合成了的进度不丢() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();

        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        hand.slots[0] = Some(HandCard::Hero(card("神0")));
        place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        assert_eq!(roster.gods[0].merges, 1);

        let id = roster.gods[0].id;
        assert_eq!(
            crate::sale::move_unit(&mut roster, id, (2, 4)),
            crate::sale::MoveOutcome::Moved {
                id,
                from: (0, 0),
                to: (2, 4),
                swapped: None
            }
        );

        hand.slots[0] = Some(HandCard::Hero(card("神0")));
        let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        assert!(
            matches!(out, ClickOutcome::Merged { .. }),
            "换位后同名卡仍应合成，实际 {out:?}"
        );
        assert_eq!(roster.gods[0].merges, 2, "账本进度不随阵位改变");
        assert!(!roster.gods[0].awake, "2 次合成还没到觉醒点");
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
        hand.slots[0] = Some(HandCard::Hero(other));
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

        hand.slots[0] = Some(HandCard::Hero(card("神0")));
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
        let out = auto_t(&mut roster, &mut hand, &mut deploy, &shape8(), 0, ctx());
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
        play_card_t(&mut roster, &mut hand, &mut deploy, 0, (0, 0), ctx());
        assert_eq!(roster.gods.len(), 1);

        // 第二张也是"神0"：容量 1 已满，但这是一次升级。
        hand.slots[1] = Some(HandCard::Hero(card("神0")));
        let out = auto_t(&mut roster, &mut hand, &mut deploy, &shape8(), 1, ctx());
        match out {
            ClickOutcome::Merged { stacks, level, .. } => {
                assert_eq!(stacks, 1);
                // 个人等级 = 阶位 5×2 + 合成 1 次×8 = 18，再加香火加成 100。
                assert_eq!(level, 100 + 5 * 2 + 8);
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
        play_card_t(&mut roster, &mut hand, &mut deploy, 0, (1, 2), ctx());

        hand.slots[1] = Some(HandCard::Hero(card("神0")));
        let out = play_card_t(&mut roster, &mut hand, &mut deploy, 1, (1, 2), ctx());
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
            rank_levels: c.shop.pools.rank_levels,
            merge_levels: c.shop.pools.same_name_levels,
            merge_max: c.shop.pools.same_name_max_stacks,
            awake_mult: c.shop.pools.awake_pv_mult,
            pact_need: 3,
            rallied: false,
            round_no: None,
            xp_round: 0,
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
            // `Deployer` 还带着装备池与属性面板：觉醒回手要脱装、清钉住，
            // 夹具漏插任何一个都会让整个系统因 Resource 校验失败而静默不跑。
            .insert_resource(crate::gear::GearPool::from_config(&c))
            .insert_resource(crate::inspect::Inspector::default())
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
