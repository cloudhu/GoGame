//! rules —— 上阵规则：这一张牌打得出去吗，打出去之后世界怎么变。
//!
//! 这里全是**纯函数**：不碰 ECS，只动 `Roster` / `Hand` / `Deploy` 三个数据结构。
//! 于是"上阵超编""格位已占""同名合成""觉醒回手"这些拒绝与结果路径
//! 可以直接单测，不必拉起一个 App 再假装点了一下鼠标。
//!
//! 入口是 [`play_card`]：点击、双击、拖拽、自动布阵四条路最终都走它。

use super::*;
use crate::board::MergeState;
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
        Some(slot) => match hero_at(hand, slot) {
            Ok(card) => play_card(roster, card, deploy, slot, (row, col), ctx),
            Err(why) => {
                deploy.selected = None;
                PlayResult::rejected(why)
            }
        },
        // 上阵不再直接撤下；点单位等价于"我要看它"。
        None => PlayResult::pure(
            roster
                .occupant(row, col)
                .map_or(ClickOutcome::Idle, |g| ClickOutcome::InspectGod(g.id)),
        ),
    }
}

/// 从手牌槽位取出**这一下要打出去的那张英雄牌**。
///
/// # 为什么单独一个取值点
///
/// 五条入口（点击格、双击、拖拽、`Enter`、自动布阵）与四个测试夹具都要先回答
/// "这一格现在是什么"。答案只有三种，而**三种里有两句拒绝话术**——
/// 分散写五遍，某一条改了口径，玩家就会在某个入口看到另一套说法。
///
/// # 为什么返回 `Result<&Card, &'static str>`
///
/// 失败要带一句能显示的拒绝理由。返回 `Option` 会把理由丢掉；
/// 返回 `Result<_, PlayResult>` 会让 `Err` 变成 144 字节的大对象
/// （`PlayResult` 里挂着 `Vec<HandOp>`），clippy 的 `result_large_err`
/// 正是冲着这个来的——而"为了少写一行 match 去撑大一个 Result"不值得。
///
/// # 这是"交出那一张"，不是"交出整个手牌"
///
/// [`play_card`] 此前签名里是 `hand: &Hand`，然后再用 `slot` 反查回来——
/// 它其实只需要**一张卡**。把模型当参数传，等于给这个纯函数发了一张
/// "你可以顺手改点别的"的许可证；而它要证明的事情只有一件：
/// 这一张牌打得出去吗。见 `docs/38 §7.2`。
pub(crate) fn hero_at(hand: &Hand, slot: usize) -> Result<&Card, &'static str> {
    match hand.slots.get(slot).and_then(Option::as_ref) {
        Some(HandCard::Hero(card)) => Ok(card),
        // 非英雄牌没有落点：点它就结算，不该走到"选格子"这条路。
        Some(_) => Err("这张牌直接点它就能用，不用选格子"),
        // 选中的槽位被别处清空：状态自愈，不要让玩家卡在"手上没牌却说要放置"。
        None => Err("这张牌已经打出去了"),
    }
}

/// 把一张手牌打到**指定格子**。这是三条出牌通路（点击 / 双击 / 拖拽）的唯一落点。
///
/// 三条通路只差"位置从哪来"：点击是玩家点的格、拖拽是松手处的格、
/// 双击由系统随机挑一格。**"同名就升级、没空地就拒绝"这三条完全一样**——
/// 所以它们必须汇到同一个函数里。分开写的话，第一条通路加了"同名叠满了就拒绝"，
/// 第二条忘了加，玩家会遇到"双击能升级、拖过去不能"这种只在特定操作下复现的 bug。
pub(crate) fn play_card(
    roster: &mut Roster,
    card: &Card,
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
    // 根本没有落点。它们早在 `hero_at` 那一步就被拒了，走不到这里。
    if let Some(idx) = roster.gods().iter().position(|g| g.name == card.name) {
        // 材料判定三要素（万象棋）：名字已对，还要阶位与形态一致。
        // 本作当前每尊神只有一种形态，这两条恒真——它是为"将来加同英雄不同形态"
        // 准备的闸门：不一致时**当场拒绝**，而不是把两种形态的进度合到一起，
        // 让玩家看到"我明明没合这尊，它却自己金了"。
        let target = &roster.gods()[idx];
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
            // 觉醒这一下同样算一次合成：锦囊照常结算。
            let state = record_merge(roster, key, ctx, &mut ops);
            let id = roster.gods()[idx].id;
            let name = roster.gods()[idx].name.clone();
            let rank = roster.gods()[idx].rank;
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

        // 这里曾经还有一条 `hand.slots[slot].is_none() → 自愈` 的守卫。
        // 它消失了，不是被删掉，而是被**类型消掉**：`card: &Card` 是
        // `hero_at` 从这一格里取出来的，取到它就意味着那一格此刻有这张牌。
        // 判据：能靠签名排除的状态，不要靠运行时再查一遍。

        // 牌在这一刻离手。写进 ops 而不是立刻改，是为了让"合成了"与
        // "牌真的没了"由同一个施加点保证——中间任何一步 panic，世界不变。
        ops.push(HandOp::Take(slot));
        // ── 合成契约：攒够 `pact_need` 次合成，换一张锦囊牌 ──
        //
        // 这里恰好不会满——同名牌刚从槽里被 `take` 走，至少空出一格。
        // 于是"牌发不出去、计数却已清"那条风险不成立，`record_merge`
        // 里"扣在发牌成功这一侧"的守卫在这条路径上是白付的，但保留它
        // 比让两条路径各有一套扣账时机便宜。
        let state = record_merge(roster, key, ctx, &mut ops);
        // 先读、再算、最后一次写完：`mirror_merge` 收的是算好的结果，
        // 于是"账本读了一半、英雄已经改了一半"这种中间态不存在。
        let id = roster.gods()[idx].id;
        let rank = roster.gods()[idx].rank;
        let name = roster.gods()[idx].name.clone();
        let merges = state.merges();
        // 立即重算个人等级，不必等下一次结算——玩家在这一拍就该看到数字变了。
        // 用完整公式而不是在原等级上 +8：原等级里含香火加成，直接加会重复计一份。
        let own = tog_core::personal_level(rank, merges, ctx.rank_levels, ctx.merge_levels);
        // saturating_add 在 u16 上已封顶，等价于 min(u16::MAX)；
        // 下一次 apply_levels 会按 rules 的 max（999）再收一次。
        let level = own.saturating_add(ctx.faith_bonus);
        roster.mirror_merge(id, merges, state.awake, level);
        // 打一行账：合成是玩家唯一能主动刷个人等级的操作，必须能对出来。
        // 只写 toast 的话，自动局跑完看不到"合成到底有没有兑现等级"。
        println!(
            "▶ 合成：{name} 第 {} 张 → 个人 Lv{own}（阶位 {}+{} · 合成 {}+{}）+ 香火 {} = Lv{}",
            merges,
            rank,
            u16::from(rank).saturating_mul(ctx.rank_levels),
            merges,
            u16::from(merges).saturating_mul(ctx.merge_levels),
            ctx.faith_bonus,
            level,
        );
        let out = ClickOutcome::Merged {
            id,
            name: name.clone(),
            level,
            stacks: merges,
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
    // 这里曾经是两条守卫：「槽位被清空了」与「这不是英雄牌，放回去而不是吞掉」。
    // 两条都由 `hero_at` 在入口处挡掉，`card` 到了这里就一定是英雄牌、
    // 一定还在那一格里。牌之所以"不会被吞掉"，现在由**取不到就不往下走**
    // 保证，而不是由"取错了再放回"保证——后者永远需要一个回滚分支，
    // 而回滚分支是"牌凭空消失"这类 bug 的唯一产地。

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
            // 失败那条分支要把牌放回去，先 Take 再 Push 会让这一帧的手牌
            // 在中途短暂地少一张，而同一帧里后面的判定（自动布阵的下一张、
            // 持有上限）读的正是它。
            ops.push(HandOp::Take(slot));
            // 按 id 回查而不是取 `last()`：`deploy` 把新单位追加到末尾是当前实现细节，
            // 一旦以后改成按行排序，`last()` 就会拿到别的单位。
            let outcome = match roster.find(id).and_then(|i| roster.gods().get(i)) {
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
                ops: vec![HandOp::Push(Box::new(HandCard::Hero(card.clone())))],
            }
        }
    }
}

/// 记一次合成，并结算"攒够几次换一张锦囊"。**两条出牌路径共用这一份**。
///
/// # 为什么必须是一处
///
/// 觉醒回手（第 4 张同名）与普通合成（第 2、3 张）走的是两条分支，
/// 但"记一次账、加一次计数、够了就发锦囊"是**同一件事**。上一版两条分支
/// 各写一遍，连 `println!` 都一字不差——于是改"锦囊扣在什么时机"要改两处，
/// 漏一处的症状是"觉醒那一次不给锦囊"，而它只在第四次合成时出现。
///
/// # 顺序是"先加、再取"两件事
///
/// [`crate::board::MergeBook::bump_pact`] 无条件 +1；
/// [`crate::board::MergeBook::take_pact`] 只在**够了**的时候扣 `need`。于是不够时计数留着等下一次合成——这正是"攒"
/// 的字面意思。扣在**发牌成功**这一侧（`take_pact` 与 `push` 紧挨着）：
/// 手牌满时牌发不出去，若计数已经清掉，那几次合成就是白费。
///
/// # `ops` 由调用方持有
///
/// 手牌变更只往 `ops` 里记，最后由 [`apply_hand_ops`] 一次施加
/// （"要么全做、要么全不做"）。本函数只**追加**，不施加。
fn record_merge(
    roster: &mut Roster,
    key: MergeKey,
    ctx: DeployCtx,
    ops: &mut Vec<HandOp>,
) -> MergeState {
    let state = roster.book.record_copy(key, ctx.merge_max);
    roster.book.bump_pact();
    if roster.book.take_pact(ctx.pact_need) {
        ops.push(HandOp::Push(Box::new(HandCard::Trick)));
        // 自动路径靠这一行回答"锦囊到底有没有发出来"；
        // 玩家看到的是手牌栏里多了一张金色的「锦囊」。
        println!("▶ 锦囊：累计 {} 次合成 → 得一张锦囊牌", ctx.pact_need);
    }
    state
}

/// 同名即升级：场上已有这尊，落点无意义。
///
/// 返回 `Some` 表示"这一张是升级，已经处理完"；`None` 表示需要挑格子。
///
/// # 为什么先查同名
/// 同名是升级，与落点无关。若先挑格子，棋盘满时会被"没有空位"拒绝，
/// 而这一次明明是升级——升级不需要空位。
pub(crate) fn merge_if_present(
    roster: &mut Roster,
    card: &Card,
    deploy: &mut Deploy,
    slot: usize,
    ctx: DeployCtx,
) -> Option<PlayResult> {
    if !roster.gods().iter().any(|g| g.name == card.name) {
        return None;
    }
    // 落点对升级无意义，传任何一个格子都不影响结果。
    Some(play_card(roster, card, deploy, slot, (0, 0), ctx))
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
/// # 它只写视图，不碰实体
///
/// `Take` 只清掉 `Hand.slots` 那一格。**卡面实体的死活归
/// `ui::cards::sync_hand_entities`**——那条系统是"实体存在与否"的唯一写者，
/// 它看到这一格空了就把实体删掉（同一帧，`SimSet::Project` 排在布阵之后）。
///
/// 以前这里还顺手 `despawn` 一次，于是"打出一张牌"和"对齐手牌"两处都能
/// 删同一个实体。那正是 `OfferBg` 那个"同一实体 despawn 两次"缺陷
/// （`docs/38 §7.4`）的同一类形状：**同一件事有两个写者，谁也不报错。**
pub(crate) fn apply_hand_ops(ex: &mut Deployer, ops: Vec<HandOp>) {
    if ops.is_empty() {
        return;
    }
    let Deployer { hand, .. } = ex;
    for op in ops {
        match op {
            HandOp::Take(slot) => {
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

pub(crate) fn apply_outcome(result: PlayResult, ex: &mut Deployer, shape: &BoardShape) {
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
