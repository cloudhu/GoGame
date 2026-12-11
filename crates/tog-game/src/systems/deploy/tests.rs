//! tests —— 布阵规则、选位策略、拖拽状态的测试。

use super::*;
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
    let r = match hero_at(hand, slot) {
        Ok(card) => play_card(roster, card, deploy, slot, cell, ctx),
        Err(why) => PlayResult::rejected(why),
    };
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
    // 测试里的随机源独立于被测状态：落点只影响"打到哪一格"，
    // 而每条断言要么指定格子，要么只关心"打出去了没有"。
    let mut rng = Rng::default();
    let r = play_card_auto(roster, hand, deploy, &mut rng, shape, slot, ctx);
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
    assert_eq!(roster.gods().len(), 1);
    assert_eq!(roster.gods()[0].row, 0);
    assert_eq!(roster.gods()[0].col, 3);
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
        .gods()
        .iter()
        .find(|g| g.name == "法师甲")
        .expect("已有");
    let tank = roster
        .gods()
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
    deploy.begin_drag(1, PlayKind::Deploy);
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
        ClickOutcome::Rejected("上阵已满：凑四张同名觉醒回手，或按 S 出售，或按 E 升棋手涨人口",)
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
    let id = roster.gods()[0].id;
    let hand_len = hand.len();

    // 手上没牌 → 这一下是查看
    deploy.selected = None;
    let outcome = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 2, 4, ctx());
    assert_eq!(outcome, ClickOutcome::InspectGod(id));
    assert_eq!(roster.gods().len(), 1, "点单位绝不能把它撤下来");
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
    assert_eq!(roster.gods().len(), 1, "任何情况下都不能普通撤下");
}

/// 点空格且手上没牌：什么也不该发生，更不能误判成"撤下"。
#[test]
fn 点空格无操作() {
    let (mut roster, mut hand, pool) = fixture(6, 1);
    let mut deploy = Deploy::default();
    let outcome = click_cell_t(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, ctx());
    assert_eq!(outcome, ClickOutcome::Idle);
    assert!(roster.gods().is_empty());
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
    assert_eq!(roster.gods().len(), 1);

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
    assert_eq!(roster.gods().len(), 1, "同名转化绝不能新增单位");
    assert!(hand.slots[0].is_none(), "牌必须被消耗");
    assert_eq!(roster.gods()[0].merges, 1);
}

/// 三次合成 = 觉醒，而且觉醒的英雄**离场回手**。
/// 这是万象棋"4 张同名（1 本体 + 3 合成）"的对应实现。
#[test]
fn 第三次合成觉醒并回手() {
    let (mut roster, mut hand, pool) = fixture(6, 1);
    let mut deploy = Deploy::default();
    place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 3);
    let id = roster.gods()[0].id;

    for i in 0..2 {
        hand.slots[0] = Some(HandCard::Hero(card("神0")));
        let out = place(&mut roster, &mut hand, &pool, &mut deploy, 0, 0, 0);
        assert!(
            matches!(out, ClickOutcome::Merged { .. }),
            "第 {} 次合成不该觉醒，实际 {out:?}",
            i + 2
        );
    }
    assert_eq!(roster.gods()[0].merges, 2);
    assert!(!roster.gods()[0].awake, "两次合成不是觉醒点");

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
    assert!(roster.gods().is_empty(), "觉醒英雄必须离场，不能站在原地");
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
    assert!(roster.gods().is_empty(), "夹具本身要处于觉醒回手状态");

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
    assert_eq!(roster.gods()[0].merges, 1);

    let id = roster.gods()[0].id;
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
    assert_eq!(roster.gods()[0].merges, 2, "账本进度不随阵位改变");
    assert!(!roster.gods()[0].awake, "2 次合成还没到觉醒点");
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
    assert_eq!(roster.gods()[0].merges, 0, "被拒绝的合成不能算进账本");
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
    assert_eq!(roster.gods().len(), 1);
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
    assert_eq!(roster.gods().len(), 2);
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
    assert_eq!(roster.gods().len(), 1);
    assert!(hand.slots[0].is_none(), "打出去的牌必须离开手牌");
    let g = &roster.gods()[0];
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
    assert_eq!(roster.gods().len(), 1);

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
    assert_eq!(roster.gods().len(), 1, "升级不该多出一尊");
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
    let mut rng = Rng::default();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..24 {
        let cell = random_free_cell(&roster, &shape, &mut rng).expect("有空格");
        seen.insert(cell);
    }
    assert!(seen.len() > 1, "24 次落点全在 {seen:?}：随机源退化成了常量");
}

/// 按着抖一下不算拖拽，否则"点一下选牌"会被判成"拖过去松手"。
#[test]
fn 轻点不会被当成拖拽() {
    let mut deploy = Deploy::default();
    deploy.begin_drag(3, PlayKind::Deploy);
    assert_eq!(deploy.end_drag(), None, "没超过阈值的位移不算拖拽");
    assert!(!deploy.pending());

    deploy.begin_drag(2, PlayKind::Deploy);
    deploy.mark_drag_moved();
    assert_eq!(
        deploy.end_drag(),
        Some((2, PlayKind::Deploy)),
        "真的拖了要交出槽位"
    );
}

/// 拖拽开始会顶掉选中态：两条规则同时想处理同一张牌时，
/// 后发生的那一个（拖拽）说了算，否则松手那一刻会既放置又取消选中。
#[test]
fn 开始拖拽会清掉选中() {
    let mut deploy = Deploy {
        selected: Some(1),
        ..Deploy::default()
    };
    deploy.begin_drag(4, PlayKind::Deploy);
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
    let c = tog_config::Config::load_dir(&tog_config::Config::default_dir()).expect("配置应能加载");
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
        reversal_levels: 0,
        reversal_done: None,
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
        // 双击 / `Enter` 要"系统替玩家挑一格"，随机源在 `Deployer` 里。
        // 与上一条同理：漏插就是一条 Resource 校验失败，而报错里
        // 不会出现 "Rng" 三个字。
        .insert_resource(Rng::default())
        .insert_resource(State::new(AppState::Ready))
        .add_systems(Update, handle_play_requests);

    app.world_mut().write_message(PlayRequest {
        slot: 0,
        at: DropAt::Anywhere,
    });
    app.update();

    let roster = app.world().resource::<Roster>();
    assert_eq!(roster.gods().len(), 1, "消息应该真的把牌打出去了");
    assert!(
        app.world().resource::<Hand>().slots[0].is_none(),
        "手牌应该少一张"
    );
}
