//! strategy —— 打哪一格。
//!
//! 上阵规则只有一份（[`play_card`]），分叉的只有"打哪一格"。三个入口
//! 刻意各有策略，理由见每个函数的注释——它们的差别不是手感，
//! 是**谁在做决定**。

use super::*;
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
pub(crate) fn play_card_auto(
    roster: &mut Roster,
    hand: &Hand,
    deploy: &mut Deploy,
    rng: &mut Rng,
    shape: &BoardShape,
    slot: usize,
    ctx: DeployCtx,
) -> PlayResult {
    let card = match hero_at(hand, slot) {
        Ok(card) => card,
        Err(why) => {
            deploy.selected = None;
            return PlayResult::rejected(why);
        }
    };
    if let Some(out) = merge_if_present(roster, card, deploy, slot, ctx) {
        return out;
    }
    let Some(cell) = random_free_cell(roster, shape, rng) else {
        return PlayResult::rejected("棋盘上没有空位了");
    };
    play_card(roster, card, deploy, slot, cell, ctx)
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
pub(crate) fn play_card_by_plan(
    roster: &mut Roster,
    hand: &Hand,
    deploy: &mut Deploy,
    shape: &BoardShape,
    slot: usize,
    ctx: DeployCtx,
) -> PlayResult {
    // 一张牌取一次：此前这里为了拿 `proto` 又把 `hand.slots[slot]` 查了一遍，
    // 而 `merge_if_present` 与 `play_card` 各自还要再查——同一个槽位四条路径
    // 四次反查，任何一次口径不同都会让三条入口对同一张牌给出不同结论。
    let card = match hero_at(hand, slot) {
        Ok(card) => card,
        Err(why) => {
            deploy.selected = None;
            return PlayResult::rejected(why);
        }
    };
    if let Some(out) = merge_if_present(roster, card, deploy, slot, ctx) {
        return out;
    }
    let Some(cell) = planned_free_cell(roster, shape, card.proto) else {
        return PlayResult::rejected("棋盘上没有空位了");
    };
    play_card(roster, card, deploy, slot, cell, ctx)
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
pub(crate) fn planned_free_cell(
    roster: &Roster,
    shape: &BoardShape,
    proto: ProtoKeyCfg,
) -> Option<(u8, u8)> {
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
            let crowd = roster.gods().iter().filter(|g| g.col == col).count();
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
pub(crate) fn random_free_cell(
    roster: &Roster,
    shape: &BoardShape,
    rng: &mut Rng,
) -> Option<(u8, u8)> {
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
    Some(free[rng.below(free.len())])
}

/// 手牌里第一张非空槽位。三个"不指定牌"的入口共用这一条取法。
///
/// 单独抽出来是因为它是**一条规则**（"取最靠左的那张"），而不是一次取值：
/// 将来若改成"取最便宜的"或"取最后打出的那张"，只改这里一处。
pub(crate) fn first_hand_slot(hand: &Hand) -> Option<usize> {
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
pub(crate) fn next_deployable(roster: &Roster, hand: &Hand, shape: &BoardShape) -> Option<usize> {
    // 有没有空格的算法与 `random_free_cell` 同一条：一行一行数。
    // 只问"有没有"，不挑是哪一个。
    let any_free = (0..shape.rows_per_side())
        .any(|row| (0..shape.cols).any(|col| roster.occupant(row, col).is_none()));
    hand.slots.iter().position(|slot| {
        let Some(card) = slot.as_ref().and_then(HandCard::as_hero) else {
            return false;
        };
        roster.gods().iter().any(|g| g.name == card.name) || (roster.has_room() && any_free)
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
            .is_some_and(|n| roster.gods().len() >= n)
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
pub(crate) fn push_card_anywhere(
    roster: &mut Roster,
    hand: &Hand,
    deploy: &mut Deploy,
    rng: &mut Rng,
    shape: &BoardShape,
    ctx: DeployCtx,
) -> PlayResult {
    let Some(slot) = first_hand_slot(hand) else {
        return PlayResult::rejected("手牌已空");
    };
    play_card_auto(roster, hand, deploy, rng, shape, slot, ctx)
}
