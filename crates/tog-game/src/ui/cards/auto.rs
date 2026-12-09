//! auto —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 自动路径：手牌里没有英雄牌时，买一张买得起的。
///
/// # 为什么这条直到 2026-12-03 才需要
///
/// 起手从"四张英雄牌"改成"三张装备牌"之前，自动局第一波就有牌可打，
/// **商店链路在自动局里一次都没被走过**。现在开局是空阵容：
/// 没有这条，`auto_advance` 会一秒一秒地重试开战，每一次都被
/// "先把手牌打到场上"挡回来——日志上只剩一行停在原地，跑一夜也出不了第一波。
///
/// # 为什么判据是"手里有没有英雄牌"
///
/// 买牌在这套经济里只有一个动机：凑阵容。手里已经有英雄还继续买，
/// 会在第 1 波之前把体力花光，而场上还是空的。
/// 装备牌与锦囊**不参与**这个判断：它们占同一条手牌格，但不能开战——
/// "手里有装备"不等于"不用买人"。
///
/// # 买哪一张：同名同形态优先（2026-12-03 第二次返工）
///
/// 第一版买"货架上第一张买得起的"，跑完整局之后发现日志里**一行锦囊都没有**——
/// 它永远在补新面孔，从不买同名，于是合成一次也不发生，
/// "每 3 次合成换一张锦囊"这条规则在唯一的全自动路径上一次都没被走到。
/// 换成"场上已有的同名优先"之后，自动局才真的会去合成。
pub(crate) fn auto_buy(
    state: Res<State<AppState>>,
    mut hand: ResMut<Hand>,
    mut shop: ResMut<Shop>,
    roster: Res<Roster>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<Toast>,
) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    if !hand.has_room() {
        // 手牌满时 `buy` 每帧都会拒绝并弹一条提示——自动局里那是每秒几十条
        // 同一条 toast。这里挡一下，顺带让"手牌满"这件事在自动路径上是静默的。
        return;
    }
    // 判据全在 [`auto_buy_pick`] 里：它是纯函数，三局返工踩出来的四条规则
    // 都钉在那一处，改动不用重跑一整局才知道有没有走反。
    let want_new = hand.heroes().next().is_none() && roster.has_room();
    let Some(index) = auto_buy_pick(&shop.offers, &roster.gods, stamina.current, want_new) else {
        return;
    };
    buy(&mut shop, &mut hand, &mut stamina, &mut toast, index);
}

/// 自动购买挑哪一张：**同名同形态、未觉醒的优先**，否则才买"买得起的第一张"。
///
/// # 为什么抽成纯函数
///
/// 这段判据在三局全自动局里改过三次，每一次的症状都长得一样——
/// **日志里一行「锦囊」都没有**——而原因分别是"从来不买同名"、
/// "人口满了连同名都不买"、"买来的新面孔把手牌塞死"。
/// 留在系统里就只能靠跑一整局（8 分钟）来验证，抽出来之后是几条 `assert`。
///
/// # 四条规则
///
/// 1. **同名 + 同形态**：`merge_if_present` 只按名字找，然后 `play_card`
///    用"同名但不是同一形态"把它退回来——买了也是白花 3 点体力。
/// 2. **未觉醒**：觉醒后那张同名卡不再生效（"已觉醒：这张同名卡不再生效"），
///    买进来就是一张永远打不出去的牌，而它会一直占着手牌格。
/// 3. **买得起**：价格统一 3 点，但仍然读 `cost`，因为分档定价迟早会来。
/// 4. **新面孔只在 `want_new` 时买**：手里有英雄（还没出去）或人口已满
///    （打不出去）时，买新牌等于往手牌里塞一张永远用不上的东西。
///    实测有一次 20 波只成交 8 笔、手牌 8 格在第 12 波前后封死——
///    连"同名可合"的机会也一起封掉了。**同名卡不受这条限制**：
///    它不需要空位，而人口满的时候合成恰好是唯一还能做的事。
pub(crate) fn auto_buy_pick(
    offers: &[Option<Card>],
    gods: &[crate::board::GodEntry],
    budget: u32,
    want_new: bool,
) -> Option<usize> {
    let affordable = |c: &Card| c.cost <= budget;
    let dup = offers.iter().position(|o| {
        o.as_ref().is_some_and(|c| {
            affordable(c)
                && gods
                    .iter()
                    .any(|g| g.name == c.name && g.proto == c.proto && !g.awake)
        })
    });
    if dup.is_some() {
        return dup;
    }
    if !want_new {
        return None;
    }
    // 挑"第一张"而不是"最便宜的"：货架只有 3 格、价格统一，
    // 挑法在这里没有区别；而"最便宜"会因为价格将来分档而多一条要维护的规则。
    offers
        .iter()
        .position(|o| o.as_ref().is_some_and(&affordable))
}

/// 本回合最多刷几次：正好是**一张牌的钱**。
///
/// 6 点/回合的两种花法本来就是"两张牌"或"一张牌 + 三次刷新"，
/// 上限取 3 就是后者。取别的数没有依据——而这个数必须在代码里有个名字，
/// 否则"自动路径刷几次"会变成一个只有日志才能反推出来的隐参数。
const AUTO_REFRESH_PER_TURN: u32 = 3;

/// 自动路径该不该刷新货架。
///
/// # 为什么这是必需品，不是优化
///
/// 刷新是 1 点体力，而 `economy.ron` 把每回合的 6 点定义成
/// 「一张牌（3）+ 三次刷新（3）」或「两张牌（6）」——**刷新是这笔钱的主要去处**。
/// 自动路径原先从不刷新，于是同一个事实在两个方向上被读错：
///
/// 1. **读成"体力过剩"。** 日志里连续 `体力 12 → 14 / 14`：买不到牌
///    （人口满、货架没同名）时剩下的钱无处可去，看着像 6 点给多了。
///    实际是有一半的钱没有出口——给出口，它就被花掉。
/// 2. **读成"玩家不合成"。** 同名卡只能靠每波免费上货撞上，而真人会刷。
///    自动局因此把合成次数记成玩家的**下界**（`docs/18 §6.23.5`）。
///
/// # 三条停止条件
///
/// 1. **本回合刷够 [`AUTO_REFRESH_PER_TURN`]**：`shop.reroll_count` 每回合在
///    `start_round` 里清零，正好是"这一回合刷了几次"。不封顶的话这个系统
///    每帧刷一次，6 点体力在 6 帧里烧光——日志上看像"体力凭空消失"。
/// 2. **留够买一张牌的钱**：`budget >= card_cost + reroll_cost`。刷出好牌
///    却买不起，等于把 1 点体力换成一次看货。
/// 3. **场上还有能合的目标**：刷新的目的是找同名。全都觉醒了或都叠满了，
///    刷出来的同名也合不了（`已觉醒：这张同名卡不再生效` / 叠满即觉醒）。
pub(crate) fn auto_should_refresh(
    gods: &[crate::board::GodEntry],
    refreshes_this_turn: u32,
    budget: u32,
    card_cost: u32,
    reroll_cost: u32,
    max_merges: u8,
) -> bool {
    if refreshes_this_turn >= AUTO_REFRESH_PER_TURN {
        return false;
    }
    if budget < card_cost + reroll_cost {
        return false;
    }
    gods.iter().any(|g| !g.awake && g.merges < max_merges)
}

/// 自动路径：货架上没有值得买的，就刷一次（判据见 [`auto_should_refresh`]）。
///
/// 与 `auto_buy` 共用 `TOG_AUTO_DEPLOY`——能自动布阵的人才谈得上自动刷新。
pub(crate) fn auto_refresh(state: Res<State<AppState>>, mut wallet: CardWallet) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    if !wallet.hand.has_room() {
        // 买不了，刷也白刷：`auto_buy` 也在同一处挡住。
        return;
    }
    let cfg = &wallet.data.config;
    let st = &cfg.economy.stamina;
    let want_new = wallet.hand.heroes().next().is_none() && wallet.roster.has_room();
    // 货架上已经有值得买的那一张（同名，或该补的新面孔），先让 `auto_buy` 成交。
    // 这条同时保证两个系统不会抢同一回合的那几点体力：
    // 能买就不刷，刷完再买。
    if auto_buy_pick(
        &wallet.shop.offers,
        &wallet.roster.gods,
        wallet.stamina.current,
        want_new,
    )
    .is_some()
    {
        return;
    }
    if !auto_should_refresh(
        &wallet.roster.gods,
        wallet.shop.reroll_count,
        wallet.stamina.current,
        st.card_cost,
        st.reroll_cost,
        cfg.shop.pools.same_name_max_stacks,
    ) {
        return;
    }
    let ctx = reroll_ctx(
        cfg,
        &wallet.shop,
        &wallet.roster,
        &wallet.pool.0,
        &wallet.pilot,
    );
    reroll(
        &mut wallet.shop,
        &wallet.pool.0,
        &mut wallet.stamina,
        &mut wallet.toast,
        &ctx,
    );
}

/// 自动路径：把手牌里的非英雄牌用掉。
///
/// # 没有它会怎样
///
/// `auto_deploy` 只挑英雄牌（`next_deployable`），永远不会点装备牌。
/// 起手那三张装备牌于是躺在手里占满三格，而且**永远不会被用掉**——
/// 自动局正是本项目唯一能跑完整局的地方，症状就是"装备牌在日志里
/// 一次都不出现，而玩家一上手就能用"。
/// 与薪火接线、助燃接线是同一个形状：量的和玩的是两个游戏。
///
/// # 为什么不需要节流
///
/// 每帧只发一条，而结算会把那张牌消耗掉。三张牌 = 三帧。
/// 加一个 0.6 秒计时器只会让"装备什么时候上身"变成一件要读代码才知道的事。
pub(crate) fn auto_use_special(
    state: Res<State<AppState>>,
    hand: Res<Hand>,
    mut special: MessageWriter<SpecialPlay>,
    mut equip: MessageWriter<EquipRequest>,
) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    let Some((slot, is_gear)) = hand.slots.iter().enumerate().find_map(|(i, s)| {
        let c = s.as_ref()?;
        // 英雄牌走布阵，不在这条路上。
        if c.as_hero().is_some() {
            return None;
        }
        Some((i, matches!(c, HandCard::Gear(_))))
    }) else {
        return;
    };
    if is_gear {
        // 自动路径没有"拖给谁"这一步，交给结算自选：挑穿得最少的一尊
        // （`god_id: None`）。**不能**走 `SpecialPlay`——那条路现在只负责
        // 提示玩家"装备要拖到英雄身上"，牌不会被消耗，于是每帧重发同一条，
        // 装备在自动局里永远上不了身。
        equip.write(EquipRequest { slot, god_id: None });
    } else {
        special.write(SpecialPlay { slot });
    }
}
