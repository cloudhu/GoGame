//! shop —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 一局里三个进种子的计数器。
///
/// # 为什么合成一个类型
///
/// 它们**总是一起被读**（[`shop_seed`] 一次要三个），却分三处被写：
/// 开局由 `deck` 清零、回合推进由 `round` 加一并清零、刷新与补货由本模块自增。
/// 于是"回合推进必须清掉本回合的刷新次数"这条不变量，得靠 `round.rs` 记得写
/// 那一行；漏一次的症状是"新回合第一刷和上一回合最后一刷同一手"，
/// 而没人会怀疑到少清了一个计数器头上。
///
/// 合成之后，加一与清零是同一句话（[`Ledger::next_turn`]），
/// [`Shop::seed`] 只收 `&Ledger`——将来加第五个分量时漏传是编译错误，
/// 不再是"商店偶尔不出好牌"。
#[derive(Default)]
pub(super) struct Ledger {
    /// 本局已推进的回合数。进种子，也当保底的"波"计数。
    turn: u32,
    /// 同一回合内第几次刷新。少了它，同一回合连刷会得到同一手牌。
    reroll: u32,
    /// 本局已补过几次货（买走一格补一格）。
    ///
    /// 进种子的第四个分量。少了它，同一回合连买两张会补出两张一样的牌——
    /// `turn` / `reroll` 在那两次之间一个都没变。
    refills: u32,
}

impl Ledger {
    /// 新的一局：三格归零。
    pub(super) fn begin(&mut self) {
        *self = Self::default();
    }

    /// 回合推进：计数加一，**同一回合的刷新次数归零**。
    ///
    /// 两件事写在一句里是有意的：它们曾经分在 `round.rs` 的两行，
    /// 而"推进了但没清零"是这里唯一可能的坏法。
    pub(super) fn next_turn(&mut self) {
        self.turn = self.turn.saturating_add(1);
        self.reroll = 0;
    }

    /// 同一回合内又刷了一次。
    pub(super) fn rerolled(&mut self) {
        self.reroll = self.reroll.saturating_add(1);
    }

    /// 买走一格、补了一次货。
    pub(super) fn refilled(&mut self) {
        self.refills = self.refills.saturating_add(1);
    }
}

/// 商店。
///
/// # 这里存的每一样东西都有消费者
///
/// [`Ledger`] 的三个计数进种子；`held` 决定持有上限；`table` 决定阶位与类别；
/// `pity` 决定保底。少一样，对应的机制就静默失效——
/// 而"商店偶尔不出好牌"这种症状，没人会怀疑到"种子少了一个分量"头上。
///
/// # 为什么它定义在 `shop` 模块里，而不是 `ui::cards` 的父模块
///
/// Rust 的可见性按**模块树**算：字段私有，则"定义所在模块及其子模块"能写。
/// `Shop` 原来定义在 `ui/cards.rs`（十四个子模块的父），于是那十四个模块
/// 全都有写权——`turn` 也就真的被三个文件各写一遍。
///
/// 搬到这里之后，写者只剩这一棵子树，外面的模块连 `shop.turn` 都读不到，
/// 必须走 [`Shop::turn`] 这类访问器。**这不是约定，是编译错误。**
#[derive(Resource)]
pub struct Shop {
    /// 是否展开。
    open: bool,
    /// 候选卡（已买走的位留 `None`，不塌缩——位置固定，玩家才不会扑空）。
    ///
    /// **私有**：写者只有本模块（`docs/43 §3`）。外部读点早就在走
    /// [`Shop::offers`] / [`Shop::offer`]，所以封它没让任何调用方改一行——
    /// 与 `Roster.gods` 同一条路（`docs/42 §2.2`）。
    ///
    /// 判据不是"有几处访问"，而是"这一格由谁决定"：抽卡、买走、补货
    /// 三件事都在本模块里，别处只该看见结果。
    offers: Vec<Option<Card>>,
    /// 刚买走、等着补货的格子下标。
    ///
    /// [`buy`] 只记账，补货由 [`refill_purchased`] 结算：`buy` 有三个调用点，
    /// 其中"点卡面"那个 observer 拿不到卡池与棋手，把补货塞进 `buy`
    /// 就要给它再加四个参数——而 `ctx.rs` 的规矩是不靠 allow 绕过参数上限。
    pub(crate) pending_refill: Vec<usize>,
    /// 每尊神本局已持有几张（手牌 + 场上）。
    pub(crate) held: std::collections::HashMap<String, u8>,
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
    /// 回合记账。**唯一可写它的就是本模块**（见上面"为什么定义在这里"）。
    ledger: Ledger,
}

impl Shop {
    /// 唯一的构造入口。
    ///
    /// 收的是**已经算好的**值而不是 `Config`：概率表在 `deck` 那边验成 10000，
    /// 持有上限与货架格数来自 `shop.ron`，种子是常量。构造器不查配置，
    /// 于是单测可以造一个货架格数为 3 的商店，不必拉起整个配置。
    pub(crate) fn new(
        open: bool,
        offer_count: usize,
        hold_cap: u8,
        table: ShopTable,
        run_seed: u64,
    ) -> Self {
        Self {
            open,
            offers: Vec::new(),
            pending_refill: Vec::new(),
            held: std::collections::HashMap::new(),
            hold_cap,
            table,
            pity: PityStreak::default(),
            offer_count,
            run_seed,
            ledger: Ledger::default(),
        }
    }

    /// 新的一局：记账、待补、持有数、保底全部归位。
    ///
    /// 上一版这四行散在 `deck.rs` 里，其中三行是三个 `= 0`。
    /// 收成一个命名动作之后，"开局要清哪些"只有这一处答案。
    pub(crate) fn begin_run(&mut self) {
        self.ledger.begin();
        self.pending_refill.clear();
        self.held.clear();
        self.pity = PityStreak::default();
    }

    /// 是否展开。
    #[must_use]
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// 收起商店。**"关店"只有这一个动作**——上一版有五个地方各写 `open = false`。
    pub(crate) fn close(&mut self) {
        self.open = false;
    }

    /// 开/关，返回新的状态。
    pub(crate) fn toggle(&mut self) -> bool {
        self.open = !self.open;
        self.open
    }

    /// 货架（已买走的位是 `None`，不塌缩）。
    #[must_use]
    pub(crate) fn offers(&self) -> &[Option<Card>] {
        &self.offers
    }

    /// 某一格的候选卡。
    #[must_use]
    pub(crate) fn offer(&self, slot: usize) -> Option<&Card> {
        self.offers.get(slot).and_then(Option::as_ref)
    }

    /// 第一张买得起且还在货架上的卡。
    #[must_use]
    pub(crate) fn affordable(&self, stamina: u32) -> Option<usize> {
        self.offers
            .iter()
            .position(|o| o.as_ref().is_some_and(|c| c.cost <= stamina))
    }

    /// 某尊神本局已持有几张。
    #[must_use]
    pub(crate) fn held_of(&self, name: &str) -> u8 {
        self.held.get(name).copied().unwrap_or(0)
    }

    /// 出售：把这张牌退回牌堆。返回是否真的减了。
    ///
    /// # 为什么单独成函数
    /// 这一行是"牌回牌组"这条需求的**全部实现**。埋在 `handle_sells` 里的话，
    /// 它只能靠实机观察（"卖掉之后商店一整局不出它"）来验证，而那需要打完一局。
    /// 抽成命名动作，`出售后同名卡重新可抽` 就能把它钉住。
    ///
    /// # 为什么不减到负数
    /// `held` 记的是"买过几张"。出售一张就是交还一张，减到 0 为止：
    /// 继续往下减会让一尊**从没买过**的神凭空多出一次抽取机会——
    /// 那是玩家看不见、但会改变商店分布的一类偏差。
    pub(crate) fn return_to_pool(&mut self, name: &str) -> bool {
        match self.held.get_mut(name) {
            Some(h) if *h > 0 => {
                *h -= 1;
                true
            }
            _ => false,
        }
    }

    /// 本局已推进的回合数。
    #[must_use]
    pub(crate) fn turn(&self) -> u32 {
        self.ledger.turn
    }

    /// 同一回合内第几次刷新。
    #[must_use]
    pub(crate) fn rerolled(&self) -> u32 {
        self.ledger.reroll
    }

    /// 本局已补过几次货。
    #[must_use]
    pub(crate) fn refilled(&self) -> u32 {
        self.ledger.refills
    }

    /// 回合推进：计数加一、刷新次数清零。
    pub(crate) fn next_turn(&mut self) {
        self.ledger.next_turn();
    }

    /// 本回合的刷新种子。**唯一一处把三分量拼成种子**的地方。
    #[must_use]
    pub(crate) fn seed(&self, salt: u32) -> u64 {
        shop_seed(self.run_seed, self.ledger.turn, self.ledger.reroll, salt)
    }

    /// 还有格子等着补货吗。
    #[must_use]
    pub(crate) fn awaiting_refill(&self) -> bool {
        !self.pending_refill.is_empty()
    }

    /// 单测专用：直接摆一手牌。
    ///
    /// 这不是给生产代码留的后门——它挂在 `cfg(test)` 下，
    /// 而"摆货架"这件事生产路径只能经 `reroll_offers`，那条路要卡池与配置。
    #[cfg(test)]
    pub(crate) fn set_offers_for_test(&mut self, offers: Vec<Option<Card>>) {
        self.offers = offers;
    }

    /// 单测专用：换掉某一格。
    ///
    /// 比 [`Self::set_offers_for_test`] 更窄——"只换一格"的测试若走整表替换，
    /// 就得在测试里把另外两格也抄一遍，而那正是"换一格不动其余"这条
    /// 断言要证明的东西，抄一遍等于把前提写进断言。
    #[cfg(test)]
    pub(crate) fn set_offer_for_test(&mut self, slot: usize, card: Option<Card>) {
        if let Some(cell) = self.offers.get_mut(slot) {
            *cell = card;
        }
    }

    /// 单测专用：直接摆某尊神的本局持有数。
    #[cfg(test)]
    pub(crate) fn set_held_for_test(&mut self, name: &str, n: u8) {
        self.held.insert(name.to_string(), n);
    }

    /// 单测专用：把回合数摆在某一格。
    ///
    /// 生产路径只有 [`Shop::next_turn`] 这一条，而测试要直接构造"第 2 回合"。
    /// 给一个 `set` 而不是让测试自己调 `next_turn` 两次：后者会把
    /// "回合推进的样子"也一起带进断言里。
    #[cfg(test)]
    pub(crate) fn set_turn_for_test(&mut self, turn: u32) {
        self.ledger.turn = turn;
    }

    /// 单测专用：把开闭摆成某一态。
    #[cfg(test)]
    pub(crate) fn set_open_for_test(&mut self, open: bool) {
        self.open = open;
    }
}

/// 种子：四项缺一不可（`docs/16 §6.3`）。
///
/// - `run_seed` —— 同一局内的连续性
/// - `turn` —— 不同回合不同结果（少了它，每回合的自动上货都是同一手牌）
/// - `reroll_count` —— 同一回合连刷不重复（少了它，连按 F 也是同一手）
/// - `salt` —— 同一回合内的**补货**序号（上货固定 0）
///
/// 第四项是"买一格补一格"接进来之后补的：前两项在那两次补货之间完全相同，
/// 少了 `salt`，一回合里连买两张会补出一模一样的两张牌。
pub(crate) fn shop_seed(run_seed: u64, turn: u32, reroll_count: u32, salt: u32) -> u64 {
    let mut s = run_seed ^ 0x9E37_79B9_7F4A_7C15;
    s = (s ^ u64::from(turn)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    s = (s ^ u64::from(reroll_count)).wrapping_mul(0x94D0_49BB_1331_11EB);
    // `salt = 0` 必须走**旧的那条路径**（异或 0 不改 s），否则加这一项的那一天，
    // 之前所有基线（止步点、血线、逐波 PV）全部作废——它们量的是另一条散列链。
    // 于是 0 被**整排上货**占住，补货从 1 起排（见 `refill_salt`）：
    // 谁也不能用 0，用了就是同一串散列，补货会补回刚买走的那张。
    s ^= u64::from(salt).wrapping_mul(0xA24B_AED4_963E_E407);
    s ^ (s >> 29)
}

/// 本命阵营：取阵中最多的那个。
///
/// `factions.ron` 的 `faction_lock.pick_count = 1` 意味着"玩家锁一个阵营"，
/// 但还没有选阵营的界面。用"阵中占比最高的阵营"代替，理由是它**可解释**：
/// 玩家看得见自己上了三个儒家单位，然后商店开始给儒家牌，因果链是通的。
/// 等选阵营的界面做出来，改这一处即可。
pub(crate) fn native_pantheon(roster: &crate::board::Roster) -> Option<&str> {
    let mut counts: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    for g in roster.gods() {
        *counts.entry(g.pantheon.id.as_str()).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(id, n)| (*n, *id))
        .map(|(id, _)| id)
}

/// 教学货架：挑一张"打出去就能合成"的牌。
///
/// # 它补的是哪一段
///
/// 起手不再发英雄牌之后（`shop.ron` 的 `start_deck: []`），
/// `docs/21 §4` 里第 2 波那句「教『并（合成）』」就落空了。
/// 原来它靠"起手两张关胜"，现在同名只能等货架随机刷——
/// 而 Lv1 的商店只出 1–2 阶，随机撞上同名的概率低到一局可能一次都没有。
/// 玩家于是会得出"这游戏没有合成"的结论，而合成恰好是这一轮的核心
/// （3 次合成换一张锦囊）。
///
/// # 为什么是"钉一张"，不是"多给几张"
///
/// 教学要的效果是**第一次合成发生在第 2 波**，不是"货架变好"。
/// 钉的那张必须满足合成契约三要素（同名 + 同阶 + 同形态，见 `deploy::play_card`），
/// 所以它从场上那尊的**镜像**里取，而不是重新抽：
///
/// - 重新抽要过概率表，而概率表按等阶给权重——抽到的同名卡未必同阶，
///   同阶也未必同形态，于是"教学牌买回来合不了"，比不给更糟。
/// - 镜像还顺带绕过了 `rank_cap`：场上那尊若是 3 阶而当前等级只到 2 阶，
///   按表永远抽不出来，但"补一张你能合的"本来就该抽得出。
///
/// 绕过 `rank_cap` 不等于开后门：候选仍要求 `g.rank <= top_rank`，
/// 所以教学货架不会成为买高阶卡的第二条路。
///
/// # 三条停止条件
///
/// 1. **超出窗口**（`tutor_waves`）：窗口外不给。
/// 2. **本局已经合成过**（`merged_total`）：教学的目标是"发生第一次合成"。
///    注意不能拿 `pact()` 判——它在换到锦囊时会被扣掉，于是玩家刚学会
///    "又变回没合过"，货架在第 3 波再塞一张。
/// 3. **已经买过两张同名**（`held >= 2`）：他手里那张打出去就是合成，
///    再给一张只会占格。
///
/// 第 3 条读的是 `shop.held`（买过几张）而不是"手牌里有没有"：
/// 后者会把"第 1 波买了一张但还没打出去"也算成"已经有了"，
/// 而那正是最该给第二张的时刻——他手上那只是本体候选，打出去不会合成。
///
/// # 为什么按叠得多的优先
///
/// 教的是"打出同名牌"这个动作。挑一尊已经叠了两次的，
/// 这一张打出去就同时教到"叠满 → 觉醒"——比把它均匀撒在几尊上
/// 更容易让玩家看见完整的那条线。
pub(crate) fn tutor_card(
    cfg: &Config,
    shop: &Shop,
    gods: &[crate::board::GodEntry],
    book: &crate::board::MergeBook,
    pool: &[Card],
    top_rank: u8,
) -> Option<Card> {
    let waves = cfg.shop.pools.tutor_waves;
    if waves == 0 || shop.turn() > u32::from(waves) || book.merged_total() > 0 {
        return None;
    }
    let max = cfg.shop.pools.same_name_max_stacks;
    let mut cands: Vec<&crate::board::GodEntry> = gods
        .iter()
        .filter(|g| !g.awake && g.merges < max && g.rank <= top_rank)
        .filter(|g| shop.held_of(&g.name) < 2)
        .collect();
    cands.sort_by_key(|g| std::cmp::Reverse(g.merges));
    cands.into_iter().find_map(|g| {
        pool.iter()
            .find(|c| c.name == g.name && c.rank == g.rank && c.proto == g.proto)
            .cloned()
    })
}

/// 把一张牌钉在货架第一格。
///
/// 先找随机结果里有没有**同名同阶同形态**的：有就把那张挪到第一格，
/// 没有才覆盖。直接覆盖的话，货架上会出现两张一样的——
/// 玩家买一张就够合成了，另一张是白占一格。
pub(crate) fn pin_offer(offers: &mut [Option<Card>], card: Card) {
    if offers.is_empty() {
        return;
    }
    let dup = offers.iter().position(|o| {
        o.as_ref()
            .is_some_and(|c| c.name == card.name && c.rank == card.rank && c.proto == card.proto)
    });
    match dup {
        Some(i) => offers.swap(0, i),
        None => offers[0] = Some(card),
    }
}

/// 一次抽货的全部输入。**上货（[`reroll_offers`]）与补货（[`refill_slot`]）共用。**
///
/// 抽货要的东西就这几样：卡池、分布（等级 + 阶位上限 + 本命阵营）、张数、
/// 种子的一项、保底。上货是"整排 + 吃保底"，补货是"一张 + 不吃保底"——
/// 差的是后两项的取值，不是另一套抽法。
///
/// 拆成两份实现的症状不会报错，只会让**同一个货架上出现两种水位**：
/// 补出来的牌比开战上货差一档，玩家觉得"刷新有好有坏，说不清为什么"。
#[derive(Clone, Copy)]
pub(crate) struct DrawCtx<'a> {
    /// 卡池。
    pub(crate) pool: &'a [Card],
    /// 棋手等级，决定阶位分布。
    pub(crate) level: u8,
    /// 当前最高可用阶。
    pub(crate) top_rank: u8,
    /// 本命阵营 id。
    pub(crate) native: Option<&'a str>,
    /// 抽几张：上货是整排（`offer_count`），补货是 1。
    pub(crate) count: usize,
    /// 种子的第四项。上货固定 0，补货用 [`refill_salt`]（从 1 起，避开上货占的 0）。
    pub(crate) salt: u32,
    /// 保底阈值。`None` = 这次抽货不借保底（补货走这条）。
    pub(crate) pity: Option<PityCfg>,
}

/// 抽货的"分布"部分：卡池、等级、阶位上限、本命阵营。
///
/// `count` / `salt` / `pity` 留给调用方补——那三项正是上货与补货的差别，
/// 前面四项是两者**必须一致**的东西。
fn draw_ctx<'a>(
    cfg: &Config,
    roster: &'a crate::board::Roster,
    pool: &'a [Card],
    pilot: &Pilot,
) -> DrawCtx<'a> {
    DrawCtx {
        pool,
        level: pilot.level(),
        top_rank: pilot.rank_cap(cfg),
        native: native_pantheon(roster),
        count: 0,
        salt: 0,
        pity: None,
    }
}

/// 按 `ctx` 抽 `ctx.count` 张，返回（牌位、是否命中顶阶、是否命中本命）。
///
/// **不写 `shop.pity`**：保底的计数由调用方决定记不记——
/// 上货记（它是"每 N 次上货"的承诺），补货不记（见 [`refill_slot`]）。
fn draw_batch(shop: &Shop, ctx: &DrawCtx<'_>) -> (Vec<Option<Card>>, bool, bool) {
    if ctx.pool.is_empty() {
        return (vec![None; ctx.count], false, false);
    }

    // 保底判定读的是**上一轮**攒下的计数，所以在本次抽取之前决定。
    let force_pantheon = ctx.pity.is_some_and(|p| {
        p.pantheon_misses > 0
            && shop.pity.pantheon_misses >= p.pantheon_misses
            && ctx.native.is_some()
    });
    let force_rank = ctx.pity.is_some_and(|p| {
        p.rank_drought_waves > 0
            && shop.pity.rank_drought_waves >= p.rank_drought_waves
            && ctx.top_rank > 0
    });

    let table = shop.table.clone();
    let src = HeroSource::new(ctx.pool, shop.held.clone(), shop.hold_cap);

    // 两条保底合成一个谓词：满足任一条就算数。
    // 分两次抽会让张数变多，那不是保底是补偿。
    let top_rank = ctx.top_rank;
    let native = ctx.native;
    let pred = |_kind: CardKind, rank: u8, idx: usize| {
        if force_rank && rank == top_rank {
            return true;
        }
        if force_pantheon {
            return src
                .resolve(rank, idx)
                .is_some_and(|c| Some(c.pantheon_id.as_str()) == native);
        }
        false
    };

    let mut state = shop.seed(ctx.salt);
    let mut roll = move |upper: u32| -> u32 {
        if upper == 0 {
            return 0;
        }
        u32::try_from(next_u64(&mut state) % u64::from(upper)).unwrap_or(0)
    };

    let prefer: Option<&dyn Fn(CardKind, u8, usize) -> bool> = if force_rank || force_pantheon {
        Some(&pred)
    } else {
        None
    };
    let picked = tog_core::shop::draw(
        &table,
        &Request {
            level: ctx.level,
            count: ctx.count,
            prefer,
        },
        &src,
        &mut roll,
    );

    let told = picked
        .iter()
        .map(|p| src.resolve(p.rank, p.idx))
        .collect::<Vec<_>>();
    let hit_top = picked.iter().any(|p| p.rank == top_rank);
    let hit_native =
        native.is_some_and(|want| told.iter().flatten().any(|c| c.pantheon_id == want));

    let mut offers: Vec<Option<Card>> = told.into_iter().flatten().cloned().map(Some).collect();
    offers.resize(ctx.count, None);
    (offers, hit_top, hit_native)
}

/// 重掷候选。刷新是"重开货架"，不是"补货"——买走的位也一起重掷。
///
/// # 为什么这里要"阶位"
///
/// 老实现是"从 32 张里均匀抽 3 张"，等于**没有等级门控**：
/// Lv1 抽到奥丁与抽到海姆达尔的概率相同，"升级"只在人口上限上有一点回报。
/// 现在阶位由 `shop.ron` 的概率表决定，而概率表与棋手等级挂钩——
/// **这是"升到 Lv5 就能刷 6 阶"唯一的实现点**。
///
/// # 第 7 个参数 `pin`
///
/// 教学货架（[`tutor_card`]）算出的一张牌，钉在第一格。
/// 钉在"抽完之后"而不是"少抽一张"：`draw` 的 `count` 决定随机序列的长度，
/// 改它会让同一颗种子的货架在"有没有教学"两种情况下整排不同——
/// 而种子固定本来是为了"同一局的录像能复现"。
pub(crate) fn reroll_offers(
    shop: &mut Shop,
    pool: &[Card],
    level: u8,
    top_rank: u8,
    pity_cfg: PityCfg,
    native: Option<&str>,
    pin: Option<Card>,
) {
    let ctx = DrawCtx {
        pool,
        level,
        top_rank,
        native,
        count: shop.offer_count,
        salt: 0,
        pity: Some(pity_cfg),
    };
    let (mut offers, hit_top, hit_native) = draw_batch(shop, &ctx);
    offers.resize(shop.offer_count, None);
    if let Some(card) = pin {
        pin_offer(&mut offers, card);
    }
    shop.offers = offers;
    // 整排换掉之后，"第 3 格买走了"这条待办已经指不到原来那一格。
    // 不清的话，下一帧的补货会拿一张新牌去覆盖刚上货的某一格。
    shop.pending_refill.clear();

    // 记这一轮，供下一轮判定。
    shop.pity.note_rank(hit_top, pity_cfg.rank_drought_waves);
    shop.pity
        .note_pantheon(hit_native, pity_cfg.pantheon_misses);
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
///
/// # 打开时顺手关掉天赋册
///
/// 商店面板在屏幕上方居中（`top: 9%`），天赋册在屏幕正中（`560 × 78%`）——
/// 两块同时打开时，商店的货架行正好压在天赋册的标题上，两个面板都读不全。
/// 互斥比"把一块往下挪"更彻底：挪开之后它们仍然会争同一片区域，
/// 而玩家只会记住"这两个面板打不开"。
pub(crate) fn toggle_shop(shop: &mut Shop, toast: &mut Toast) {
    let opened = shop.toggle();
    toast.show(if opened {
        "商店已打开"
    } else {
        "商店已关闭"
    });
}

/// 刷新的全部输入。
///
/// 打成一个结构体而不是七个参数：`reroll` 的每个入参都影响结果，
/// 而七个位置参数里插错一个不会报错——只会让"该扣体力时没扣"这种 bug。
pub(crate) struct RerollCtx<'a> {
    /// 棋手等级，决定阶位分布。
    pub(crate) level: u8,
    /// 当前最高可用阶，保底盯着它。
    pub(crate) top_rank: u8,
    /// 保底阈值。
    pub(crate) pity: PityCfg,
    /// 本命阵营 id。
    pub(crate) native: Option<&'a str>,
    /// 教学货架要钉在第一格的牌（[`tutor_card`]）。
    ///
    /// 放在 `ctx` 里而不是给 `reroll` 加第 6 个参数：`RerollCtx` 本来就是
    /// "刷新的全部输入"的载体，而刷新与回合开战必须走同一套判据——
    /// 玩家按 `F` 刷一下就把教学牌刷没了，他会以为刷新是"刷掉好东西"。
    pub(crate) pin: Option<Card>,
}

/// 组装一次刷新的全部输入：**所有刷新入口共用**（`F` 键与自动路径）。
///
/// # 为什么必须共用
///
/// 刷新有三件事只有"一处知道"才不会出错：阶位分布按棋手等级、保底按
/// `shop.ron` 的阈值、教学牌按 [`tutor_card`] 重算。各写一遍的症状分别是
/// "刷新出的货比开战上货差一档"、"保底被刷新冲掉"、
/// "按一下 F 就把唯一一张能合的刷没了"——三者都不报错。
pub(crate) fn reroll_ctx<'a>(
    cfg: &Config,
    shop: &Shop,
    roster: &'a crate::board::Roster,
    pool: &'a [Card],
    pilot: &Pilot,
) -> RerollCtx<'a> {
    let d = draw_ctx(cfg, roster, pool, pilot);
    RerollCtx {
        level: d.level,
        top_rank: d.top_rank,
        native: d.native,
        pity: PityCfg {
            pantheon_misses: cfg.shop.pity.pantheon_misses,
            rank_drought_waves: cfg.shop.pity.rank_drought_waves,
        },
        // 刷新也要给教学牌：玩家按 `F` 一下就把唯一一张能合的刷没了，
        // 他会以为"刷新是刷掉好东西"——那是与教学相反的学习结果。
        pin: tutor_card(cfg, shop, roster.gods(), &roster.book, pool, d.top_rank),
    }
}

/// 刷新：扣费、重掷、提示。所有刷新入口都必须走这里。
pub(crate) fn reroll(
    shop: &mut Shop,
    pool: &[Card],
    stamina: &mut Stamina,
    toast: &mut Toast,
    ctx: &RerollCtx<'_>,
) {
    if stamina.current < stamina.reroll_cost {
        toast.warn(format!("体力不足，刷新要 {} 点", stamina.reroll_cost));
        return;
    }
    stamina.current -= stamina.reroll_cost;
    shop.ledger.rerolled();
    reroll_offers(
        shop,
        pool,
        ctx.level,
        ctx.top_rank,
        ctx.pity,
        ctx.native,
        ctx.pin.clone(),
    );
    toast.show("货架已刷新");
    // 与「购入 …」同一格式：刷新是本局的主要花法之一，必须能被 diff。
    // 少这一行，"体力为什么少了一点"只能靠猜——而猜出来的账不会有人复算。
    println!(
        "刷新 · 本回合第 {} 次 · 体力 → {}",
        shop.rerolled(),
        stamina.current
    );
}

/// 购买：检查空位与体力、移动卡、扣费。所有购买入口都必须走这里。
/// 补一格货：买走一格之后，那一格立刻补一张新牌，**不收费**。
///
/// # 为什么补的是"一格"，不是"整排"
///
/// `economy.ron` 里这两条本来就是分开的：`shop.reroll` 是"买牌后自动刷新
/// （被买走的那一格），不额外收费"，整体刷新花 1 点体力。
/// 混成一条会得出两种都错的实现——免费换整排（刷新键没人按），
/// 或者买完留个空位（玩家以为货架被买空了）。**这一格是补货，那一排是刷新。**
///
/// # 为什么不吃保底
///
/// 保底是"每 N 次**上货**必出一张"的承诺，`rank_drought_waves` 这个量纲就是波数。
/// 一回合最多能补三格：让补货也吃保底，一次保底会在同一回合里被兑现三次，
/// 每张都是顶阶——那不是保底，是送。所以补货按**同一个阶位分布**抽，
/// 但既不借用保底、也不推进计数。
///
/// # 种子第四项
///
/// 见 [`refill_salt`]：**不能**直接拿 `shop.refills` 当盐。
pub(crate) fn refill_slot(shop: &mut Shop, base: &DrawCtx<'_>, index: usize) {
    let ctx = DrawCtx {
        count: 1,
        salt: refill_salt(shop),
        pity: None,
        ..*base
    };
    let (drawn, _, _) = draw_batch(shop, &ctx);
    shop.ledger.refilled();
    let Some(Some(card)) = drawn.into_iter().next() else {
        // 抽不出来（池空，或可抽的神都到了持有上限）就留空位。
        // 硬填一张已经拿满的牌，等于给玩家一张打不出去的卡。
        return;
    };
    println!("补货 {}（{}）", card.name, card_subtitle(&card));
    shop.offers[index] = Some(card);
}

/// 补货的种子第四项。**从 1 起排，不是从 0。**
///
/// # 为什么不能直接拿 `shop.refills`
///
/// `refills` 初值是 0，而 0 这个盐已经被**整排上货**占着
/// （[`reroll_offers`] 里 `salt = 0`）。本局第一次补货若也用 0，
/// 它的种子就与这一排上货那次**逐位相同**——同一串散列、同一个排列，
/// 补回来的正是玩家刚买走的那一张。
///
/// 这不是推演，是跑出来的：17 笔成交里唯一一次「补货同名」就发生在第一笔
/// （买走侯健、补回侯健），当时 17 笔的其余 16 笔盐都不为 0。
/// 危害不止是难看——买一张等于白得一张同名，合成进度白送。
///
/// 上货占 0，补货从 1 起排，两条散列链才不相交。
#[must_use]
pub(crate) fn refill_salt(shop: &Shop) -> u32 {
    shop.refilled().saturating_add(1)
}

/// 把这一帧买走的格子依次补满。
pub(crate) fn refill_pending(shop: &mut Shop, base: &DrawCtx<'_>) {
    let pending = std::mem::take(&mut shop.pending_refill);
    for index in pending {
        refill_slot(shop, base, index);
    }
}

/// 结算补货：买走 → 补上，同一帧内完成。
///
/// # 为什么补货不写在 `buy` 里
///
/// `buy` 有三个调用点（快捷键、自动路径、点卡面），其中"点卡面"那个 observer
/// 手里只有 `Shop`/`Hand`/`Stamina`/`Toast`——要补货就得再给卡池、棋手、配置、
/// 阵容四样，参数表越过 `clippy` 的 7 项线，而 `ctx.rs` 立的规矩是**不靠 allow 绕过**。
///
/// 走一条"买走的格子"队列之后，抽货的全部输入只在这里构造一次，
/// 三个入口只管成交——与 `SpecialPlay` → `resolve_special_plays` 同一个形状。
pub(crate) fn refill_purchased(mut wallet: CardWallet) {
    if !wallet.shop.awaiting_refill() {
        return;
    }
    let base = draw_ctx(
        &wallet.data.config,
        &wallet.roster,
        &wallet.pool.0,
        &wallet.pilot,
    );
    refill_pending(&mut wallet.shop, &base);
}

pub(crate) fn buy(
    shop: &mut Shop,
    hand: &mut Hand,
    stamina: &mut Stamina,
    toast: &mut Toast,
    index: usize,
) {
    let Some(Some(card)) = shop.offers.get(index).cloned() else {
        toast.warn("这个位置已经买走了");
        return;
    };
    let Some(slot) = hand.append_slot() else {
        toast.warn("卡牌栏已满（先把牌打出去）");
        return;
    };
    if stamina.current < card.cost {
        toast.warn(format!("体力不足：需要 {} 点", card.cost));
        return;
    }
    stamina.current -= card.cost;
    hand.slots[slot] = Some(HandCard::Hero(card.clone()));
    shop.offers[index] = None;
    // 这一格要补一张（[`refill_purchased`] 结算，不收费）。
    // 不在这里补：补货要卡池、棋手、配置、阵容，而 `buy` 的三个调用点里
    // 有一个（点卡面）只拿得到四个资源。
    shop.pending_refill.push(index);
    // 持有数按"买过几张"记，不按"手里几张"记：下阵回手牌、单位阵亡都不减，
    // 因为上限防的是"把同一尊神抽到 8 张堆等级"，而它是否在场与此无关
    // （`docs/16 §6.2`）。
    *shop.held.entry(card.name.clone()).or_insert(0) += 1;
    toast.show(format!("已购入 {}", card.name));
    println!(
        "购入 {}（{}）· 体力 → {}",
        card.name,
        card_subtitle(&card),
        stamina.current
    );
}
