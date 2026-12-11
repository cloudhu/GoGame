//! tests —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 测试侧的"塞一张进手牌"：与 `append_slot` 同一条规则。
///
/// 生产代码里这条路径有两条（`RecruitHero` 与拆装备），都只写视图，
/// 卡面实体由 `sync_hand_entities` 补建。测试没有实体，所以只断言视图。
fn push_t(hand: &mut Hand, card: HandCard) -> bool {
    match hand.append_slot() {
        Some(slot) => {
            hand.slots[slot] = Some(card);
            true
        }
        None => false,
    }
}

fn card(cost: u32) -> Card {
    Card {
        name: "试".to_string(),
        pantheon_id: "Metal".to_string(),
        pantheon: "儒".to_string(),
        pantheon_full: "礼乐·儒门".to_string(),
        role: "核心".to_string(),
        proto: ProtoKeyCfg::Mage,
        proto_label: "法师 · 法术".to_string(),
        tag: "礼序".to_string(),
        note: "位次加成源".to_string(),
        resonance: "礼法自然".to_string(),
        color: Color::srgb(0.78, 0.26, 0.22),
        art: tog_core::Art::Cleave,
        // 与下面的 `test_table` 对齐：夹具表只给 1 阶 100%，
        // 卡也就必须是 1 阶，否则"抽不出任何牌"——那测的是空池，不是刷新。
        rank: 1,
        cost,
        is_neutral: false,
        // 与上面 `role: "核心"` 一致。两个字段分开写是夹具的代价，
        // 但真实构造点（`CardPool::from_config`）用的是同一个 `god.role`。
        is_core: true,
        // 夹具卡没有经验被动。测"朱武在场返还"时单独构造，不靠改这一行。
        xp_on_level_up: 0,
    }
}

/// 测试用的概率表：与 `config/shop.ron` 同形，但刻意写小一点——
/// 夹具要能一眼看出"这一格该出什么"，用真实表会把断言变成抄写。
fn test_table() -> ShopTable {
    let rank = [
        [100, 0, 0, 0, 0, 0],
        [100, 0, 0, 0, 0, 0],
        [100, 0, 0, 0, 0, 0],
        [100, 0, 0, 0, 0, 0],
        [100, 0, 0, 0, 0, 0],
        [100, 0, 0, 0, 0, 0],
    ];
    let mut cat = [[0u32; 4]; 6];
    for row in &mut cat {
        row[CardKind::Hero.index()] = 100;
    }
    ShopTable::new(&rank, &cat).expect("夹具表应合法")
}

fn ctx() -> RerollCtx<'static> {
    RerollCtx {
        level: 1,
        top_rank: 1,
        pity: PityCfg {
            pantheon_misses: 4,
            rank_drought_waves: 6,
        },
        native: None,
        // 掷骰类测试要的是"纯随机货架"。教学货架由 `tutor_card` 单独测，
        // 混进这里会让"连续两回合不一样"这类断言依赖场上有没有人。
        pin: None,
    }
}

fn shop_with(cost: u32) -> Shop {
    let mut shop = Shop::new(true, 3, 3, test_table(), 0x1234_5678);
    shop.set_offers_for_test(vec![Some(card(cost)), None, None]);
    shop
}

/// 货架的名字快照。
///
/// `Card` 没有 `PartialEq`（它带 `Color` 与一堆展示字段），而这里要比的
/// 只是"换没换货"——比名字就够了，也让失败信息直接可读。
fn names(offers: &[Option<Card>]) -> Vec<String> {
    offers
        .iter()
        .map(|o| o.as_ref().map_or_else(String::new, |c| c.name.clone()))
        .collect()
}

/// `slots` 格、前 `filled` 格有卡。
fn hand(slots: usize, filled: usize) -> Hand {
    let mut s = vec![None; slots];
    for slot in s.iter_mut().take(filled) {
        *slot = Some(HandCard::Hero(card(9)));
    }
    Hand { slots: s }
}

fn stamina(current: u32) -> Stamina {
    Stamina {
        current,
        max: 12,
        per_turn: 3,
        reroll_cost: 1,
    }
}

#[test]
fn buy_moves_card_and_spends_stamina() {
    let mut shop = shop_with(3);
    let mut hand = hand(3, 0);
    let mut st = stamina(8);
    let mut toast = Toast::default();

    buy(&mut shop, &mut hand, &mut st, &mut toast, 0);

    assert_eq!(st.current, 5, "应扣 3 点体力");
    assert!(hand.slots[0].is_some(), "卡应进第一格");
    assert!(shop.offer(0).is_none(), "货架该位置应清空");
}

/// 按钮与 `E` 走的是同一条买经验规则：补齐制扣体力、升级、弹出天赋三选一。
///
/// 这条钉住的是**补齐制**：一次点击的价格 = 本级缺口，不是固定档。
/// 钉法用"两次点击"而不是"扣了多少钱"——第一次点击必然升到 Lv2
/// （缺口 7 全额付清），第二次点击的价格是 Lv2→3 的缺口 13，
/// 于是两次之后体力恰好少了 7+13。若哪天有人把它改回"2 体力买 2 经验"，
/// 这条会立刻红，而不是等到玩家发现"按钮写 13、扣了 2"。
#[test]
fn 买经验按补齐制一次付清本级缺口() {
    use crate::pilot::Pilot;
    use tog_config::pilot::PilotId;

    let data = GameData::load().expect("测试要能读到 config 目录");
    let mut p = Pilot::for_pilot(&data.config, PilotId::Traveler);
    let mut st = stamina(40);
    let mut toast = Toast::default();
    let rate = data.config.economy.stamina.xp_per_energy;

    // ① 第一次：Lv1→2 缺口 7，付 7×汇率，恰好升一级。
    let first = p.energy_to_next(&data.config).expect("Lv1 应可升级");
    assert_eq!(first, 7 * rate, "Lv1→2 的缺口是 7 经验");
    try_buy_pilot_xp(
        &mut st,
        &mut p,
        &crate::board::Roster::empty(3),
        &[],
        &data.config,
        &mut toast,
    );
    assert_eq!(p.level(), 2, "付清缺口必须升级");
    assert_eq!(st.current, 40 - first, "扣的必须是缺口，不是固定档");
    assert!(p.has_pending_talent(), "升级必须弹出天赋三选一");

    // ② 选掉天赋再买第二次：Lv2→3 缺口 13。
    let _ = p.pick_talent(0, &data.config);
    let second = p.energy_to_next(&data.config).expect("Lv2 应可升级");
    assert_eq!(second, 13 * rate, "Lv2→3 的缺口是 13 经验");
    try_buy_pilot_xp(
        &mut st,
        &mut p,
        &crate::board::Roster::empty(3),
        &[],
        &data.config,
        &mut toast,
    );
    assert_eq!(p.level(), 3);
    assert_eq!(st.current, 40 - first - second);
}

/// 体力不足时**一分不扣**，而且提示里要写出还差多少。
///
/// 补齐制把"差一点"变成一件很贵的事：缺口 13 而手上 12，点一下
/// 什么都不会发生。若不提示差额，玩家会以为按钮坏了——
/// 这是补齐制唯一的体感代价，必须由文案补上。
#[test]
fn 体力不足时不扣钱且提示差额() {
    use crate::pilot::Pilot;
    use tog_config::pilot::PilotId;

    let data = GameData::load().expect("测试要能读到 config 目录");
    let mut p = Pilot::for_pilot(&data.config, PilotId::Traveler);
    let mut toast = Toast::default();
    let cost = p.energy_to_next(&data.config).expect("Lv1 应可升级");
    let mut st = stamina(cost - 1);

    try_buy_pilot_xp(
        &mut st,
        &mut p,
        &crate::board::Roster::empty(3),
        &[],
        &data.config,
        &mut toast,
    );
    assert_eq!(st.current, cost - 1, "不够就必须一分不扣");
    assert_eq!(p.level(), 1, "不够就不该升级");
    assert!(
        toast.text.contains("还差 1"),
        "提示要说清差多少，实际是「{}」",
        toast.text
    );
}

/// 天赋面板要同时回答两件事：我已经拿到什么、下一条在哪一级。
#[test]
fn 天赋面板列出已解锁与还差几级() {
    use crate::pilot::Pilot;
    use tog_config::pilot::PilotId;

    let data = GameData::load().expect("测试要能读到 config 目录");
    let mut p = Pilot::for_pilot(&data.config, PilotId::Traveler);

    // 一条都没拿：先说清楚"怎么才能拿到"。
    let empty = talent_book_lines(&p, &data.config);
    assert!(
        empty.iter().any(|l| l.text.contains("尚未获得")),
        "空账必须给出下一步，而不是一片空白"
    );

    p.add_xp(data.config.pilot.level(1).xp_to_next, &data.config);
    let picked = p.pick_talent(0, &data.config).expect("应能选中一张");
    let name = picked.0.name.clone();
    let lines = talent_book_lines(&p, &data.config);
    let text: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert!(
        text.iter().any(|t| t.contains("已解锁天赋（1）")),
        "拿了一张就该写 1"
    );
    assert!(
        text.iter()
            .any(|t| t.contains(&name) && t.contains(&picked.0.desc)),
        "已解锁列表要带效果说明"
    );
    assert!(
        text.iter()
            .any(|t| t.contains("Lv2") && t.contains("已解锁")),
        "Lv2 的档位应标已解锁"
    );
    assert!(
        text.iter().any(|t| t.contains("还差")),
        "未到的等级应写清差几级，而不是只画一个灰点"
    );
}

/// 货架高光只认"名字已经在场上"，不认手里有没有同名。
#[test]
fn 货架高光认已上阵的同名英雄() {
    use crate::resources::board::{GodEntry, PantheonView, Roster};

    let god = |name: &str| GodEntry {
        id: 1,
        name: name.to_string(),
        pantheon: PantheonView {
            id: "Metal".to_string(),
            name: "金".to_string(),
            color: Color::WHITE,
            is_neutral: false,
        },
        proto: ProtoKeyCfg::Warrior,
        level: 1,
        merges: 0,
        awake: false,
        rank: 1,
        art: tog_core::Art::Cleave,
        row: 0,
        col: 3,
        is_core: false,
    };
    let mut roster = Roster::empty(3);
    assert!(roster.deploy(god("关胜")).is_some());
    let mut same = card(3);
    same.name = "关胜".to_string();
    let mut other = card(3);
    other.name = "朱仝".to_string();
    assert!(offer_is_deployed(&same, &roster));
    assert!(!offer_is_deployed(&other, &roster));
    // 手里有同名但没上场时不高光：高光问的是"买来能不能合成"。
    let empty = Roster::empty(3);
    assert!(!offer_is_deployed(&same, &empty));
}

/// 新牌排在最右已有牌之后，不去填左边打出去留下的洞。
#[test]
fn 新牌追加到手牌最右侧() {
    let mut h = hand(4, 0);
    h.slots[0] = Some(HandCard::Hero(card(9)));
    h.slots[2] = Some(HandCard::Hero(card(10)));
    assert!(push_t(&mut h, HandCard::Hero(card(11))));
    assert!(h.slots[3].is_some(), "应落在第 3 格，不是空的第 1 格");
    assert!(
        h.slots[1].is_none(),
        "旧空位保持空，画面仍是左到右连续的一排"
    );

    // 右边顶到上限时才回退填洞，此时画面依然连贯。
    let mut full_right = hand(3, 0);
    full_right.slots[0] = Some(HandCard::Hero(card(9)));
    full_right.slots[2] = Some(HandCard::Hero(card(10)));
    assert!(push_t(&mut full_right, HandCard::Hero(card(11))));
    assert!(full_right.slots[1].is_some());
}

#[test]
fn buy_refuses_when_hand_full() {
    let mut shop = shop_with(3);
    let mut hand = hand(3, 3);
    let mut st = stamina(12);

    buy(&mut shop, &mut hand, &mut st, &mut Toast::default(), 0);

    assert_eq!(st.current, 12, "手牌满时不该扣体力");
    assert!(shop.offer(0).is_some(), "手牌满时货架不该清空");
}

#[test]
fn buy_refuses_when_stamina_short() {
    let mut shop = shop_with(3);
    let mut hand = hand(3, 0);
    let mut st = stamina(2);

    buy(&mut shop, &mut hand, &mut st, &mut Toast::default(), 0);

    assert_eq!(st.current, 2, "体力不足时不该扣");
    assert!(hand.slots[0].is_none(), "体力不足时不该进手牌");
}

// ── 补货：买走一格补一格（[`refill_slot`] / [`refill_pending`]）──
//
// 规则原文在 `economy.ron` 的 `shop.reroll`：买牌后自动刷新**被买走的那一格**，
// 不额外收费；整排刷新才花 1 点体力。这两条混成一条会写出两种都错的东西。

fn wide_pool(n: usize) -> Vec<Card> {
    (0..n)
        .map(|i| {
            let mut c = card(3);
            c.name = format!("神{i}");
            c
        })
        .collect()
}

/// 补货用的抽货输入：分布照抄上货，但不借保底。
fn refill_ctx(pool: &[Card]) -> DrawCtx<'_> {
    DrawCtx {
        pool,
        level: 1,
        top_rank: 2,
        native: None,
        count: 0,
        salt: 0,
        pity: None,
    }
}

/// 买走一格 → 那一格补一张新牌，**且只扣买牌的钱**。
#[test]
fn 买走一格之后补一张新牌() {
    let mut shop = shop_with(3);
    let mut hand = hand(3, 0);
    let mut st = stamina(8);
    buy(&mut shop, &mut hand, &mut st, &mut Toast::default(), 0);

    assert_eq!(st.current, 5, "只该扣买牌的 3 点");
    assert!(shop.offer(0).is_none(), "成交那一刻这一格是空的");
    assert_eq!(shop.pending_refill, vec![0], "买走的格子进补货队列");

    let pool = wide_pool(12);
    refill_pending(&mut shop, &refill_ctx(&pool));

    assert!(shop.offer(0).is_some(), "补货必须把那一格填回来");
    assert_eq!(shop.refilled(), 1, "补过一次");
    assert!(shop.pending_refill.is_empty(), "补完就该清队列");
    assert_eq!(st.current, 5, "补货不收费");
}

/// 补货的盐不能是 0。0 被整排上货占着，用了就是同一串散列——
/// 第一次补货会把玩家刚买走的那张原样补回来（实测买走侯健、补回侯健）。
#[test]
fn 补货的盐从1起() {
    let shop = shop_with(3);
    assert_eq!(shop.refilled(), 0, "refills 的初值是 0");

    let salt = refill_salt(&shop);
    assert_eq!(salt, 1, "上货占了 0，第一次补货必须从 1 起");

    // 盐不同，散列就必须不同；相同则等于这一项没加。
    assert_ne!(
        shop_seed(7, 1, 0, 0),
        shop_seed(7, 1, 0, salt),
        "补货的种子不能与上货的种子撞上"
    );
}

/// 手牌满时成交不了，也就不该有"待补货"。
#[test]
fn 手牌满时不进补货队列() {
    let mut shop = shop_with(3);
    let mut hand = hand(3, 3);
    buy(
        &mut shop,
        &mut hand,
        &mut stamina(8),
        &mut Toast::default(),
        0,
    );
    assert!(shop.pending_refill.is_empty());
}

/// 补货不是一次「上货」，不能推进保底。
///
/// 一回合最多补三格。让补货也吃保底，一次保底会在这个回合里被兑现三次，
/// 每张都是顶阶——那不是保底，是送。
#[test]
fn 补货不推进保底计数() {
    let mut shop = shop_with(3);
    shop.pity.note_rank(false, 99);
    shop.pity.note_pantheon(false, 99);
    let before = (shop.pity.rank_drought_waves, shop.pity.pantheon_misses);
    assert_ne!(before, (0, 0), "先攒出非零计数，否则这条测不出东西");

    shop.pending_refill.push(0);
    let pool = wide_pool(12);
    refill_pending(&mut shop, &refill_ctx(&pool));

    assert_eq!(
        (shop.pity.rank_drought_waves, shop.pity.pantheon_misses),
        before,
        "补货不该推进保底"
    );
}

/// 整排上货会清掉待补货的格子——旧下标已经指不到原来那一格了。
#[test]
fn 整排上货会丢掉待补的格子() {
    let mut shop = shop_with(3);
    shop.pending_refill.push(2);
    let pool = wide_pool(12);
    reroll_offers(
        &mut shop,
        &pool,
        1,
        2,
        PityCfg {
            pantheon_misses: 0,
            rank_drought_waves: 0,
        },
        None,
        None,
    );
    assert!(
        shop.pending_refill.is_empty(),
        "整排换过之后补货会覆盖刚上货的某一格"
    );
}

/// 阶位是门：Lv1 只该出 1–2 阶的牌。
///
/// 这条测的是"等级有没有真的影响商店"。老实现是均匀抽 3 张，
/// 抽到奥丁（6 阶）与海姆达尔（1 阶）概率相同——等级只在人口上限上有一点回报。
#[test]
fn 阶位门控按棋手等级生效() {
    // 池子里放 6 阶与 1 阶各一半，Lv1 只能看到 1 阶。
    let mut pool: Vec<Card> = (0..8)
        .map(|i| {
            let mut c = card(3);
            c.name = format!("神{i}");
            c.rank = if i % 2 == 0 { 1 } else { 6 };
            c
        })
        .collect();
    // 夹具表把 1 阶写死 100%，所以 Lv1 的每一格都必须是 1 阶。
    let mut shop = shop_with(3);
    let mut st = stamina(20);
    let mut seen6 = 0;
    for _ in 0..40 {
        reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());
        for o in shop.offers().iter().flatten() {
            if o.rank == 6 {
                seen6 += 1;
            }
        }
    }
    assert_eq!(seen6, 0, "Lv1 不该刷出 6 阶牌");

    // 换一张"1 阶也出"的表：Lv6 的行给 6 阶 100%，此时 6 阶该出现。
    let table = {
        let mut rank = [[0u32; 6]; 6];
        for row in &mut rank {
            row[5] = 100;
        }
        let mut cat = [[0u32; 4]; 6];
        for row in &mut cat {
            row[CardKind::Hero.index()] = 100;
        }
        ShopTable::new(&rank, &cat).expect("表应合法")
    };
    shop.table = table;
    // 上一段已经花掉 20 点体力，这里补满，否则 40 次刷新全是"体力不足"，
    // 断言会以"抽不到 6 阶"的形式失败——而真正的原因是没刷新。
    st.current = 100;
    let mut seen6 = 0;
    for _ in 0..40 {
        reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());
        for o in shop.offers().iter().flatten() {
            if o.rank == 6 {
                seen6 += 1;
            }
        }
    }
    assert!(seen6 > 0, "6 阶行给满之后仍抽不到，说明阶位根本没接");
    pool.clear();
}

/// 持有满 3 张的那尊神不再出现在货架上。
#[test]
fn 持有上限会过滤掉已满的神() {
    let mut pool: Vec<Card> = (0..10)
        .map(|i| {
            let mut c = card(3);
            c.name = format!("神{i}");
            c
        })
        .collect();
    let mut shop = shop_with(3);
    let mut st = stamina(60);
    // 只留第一位可出：其余全部计满。
    for (i, c) in pool.iter().enumerate() {
        if i > 0 {
            shop.held.insert(c.name.clone(), shop.hold_cap);
        }
    }
    for _ in 0..30 {
        reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());
        for o in shop.offers().iter().flatten() {
            assert_eq!(o.name, "神0", "已满的神不该再出现：{}", o.name);
        }
    }
    // 把最后一位也计满 → 一格都抽不出，说明过滤真的在起作用。
    shop.held.insert("神0".to_string(), shop.hold_cap);
    reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());
    assert!(
        shop.offers().iter().all(Option::is_none),
        "全员持满时应抽不出牌，而不是无视上限照出"
    );
    pool.clear();
}

/// 同种子同结果、不同回合不同结果——种子的三个分量各管一件事。
#[test]
fn 种子三项缺一不可() {
    let a = shop_seed(42, 7, 0, 0);
    let b = shop_seed(42, 7, 0, 0);
    assert_eq!(a, b, "同输入必须同结果（录像要能复现）");
    assert_ne!(a, shop_seed(42, 8, 0, 0), "回合变了，种子必须变");
    assert_ne!(a, shop_seed(42, 7, 1, 0), "同回合连刷，种子必须变");
    assert_ne!(
        a,
        shop_seed(42, 7, 0, 1),
        "同一回合的第二次补货，种子必须变"
    );
    assert_ne!(a, shop_seed(43, 7, 0, 0), "换局，种子必须变");
}

#[test]
fn reroll_charges_and_refills() {
    let pool: Vec<Card> = (1..=6).map(card).collect();
    let mut shop = shop_with(3);
    let mut st = stamina(5);

    reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());

    assert_eq!(st.current, 4, "刷新应扣 1 点");
    assert_eq!(shop.offers().len(), 3, "货架应补满");
    assert!(shop.offers().iter().all(Option::is_some), "三格都该有卡");
}

#[test]
fn reroll_refuses_when_stamina_short() {
    let pool: Vec<Card> = (1..=6).map(card).collect();
    let mut shop = shop_with(3);
    let mut st = stamina(0);
    let before: Vec<Option<Card>> = shop.offers().to_vec();

    reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());

    assert_eq!(st.current, 0, "体力不足时不该扣");
    assert_eq!(shop.offers().len(), before.len());
}

/// 六张以内不重叠：间距就是卡宽 + 间距本身。
#[test]
fn 手牌六张以内不折叠() {
    for n in 1..=6 {
        assert!(
            (hand_step(n, HAND_CARD_W) - (HAND_CARD_W + HAND_GAP)).abs() < 1e-3,
            "{n} 张时不该折叠"
        );
    }
}

/// 超宽之后按公式压缩：既不溢出上限，也不缩成一堆。
#[test]
fn 手牌超宽时折叠且不溢出() {
    let n = 8usize;
    let step = hand_step(n, HAND_CARD_W);
    assert!(step < HAND_CARD_W, "八张必须开始重叠");
    let span = (n - 1) as f32 * step + HAND_CARD_W;
    assert!(
        span <= HAND_MAX_SPAN + 1e-3,
        "折叠后总宽 {span} 不该超过上限"
    );
    assert!(
        span + HAND_CARD_W + HAND_GAP > HAND_MAX_SPAN,
        "折叠后应尽量铺满，别缩成一堆"
    );
}

#[test]
fn affordable_picks_the_first_buyable() {
    let mut shop = shop_with(5);
    shop.set_offer_for_test(1, Some(card(2)));
    assert_eq!(shop.affordable(3), Some(1), "5 买不起，应选中第 2 张");
    assert_eq!(shop.affordable(5), Some(0), "够钱时先买第一张");
    assert_eq!(shop.affordable(1), None, "都买不起时返回 None");
}

/// 逐回合开张：第 1 回合 0、拍卖回合 3、其余 1，且**只发一次**。
///
/// 这条钉的是**接线**而不是规则。`config_contract` 已经钉住
/// `natural.for_round` 返回什么，但"返回的那个数有没有真的加到棋手身上"
/// 是另一段代码（`start_round` → `add_natural_xp`）。那一段写错的样子有三种：
/// 忘加、加两遍、把拍卖回合算成 1+3=4——三种都不报错，
/// 只有玩家那边的等级表会慢慢偏，而偏差会被归因成"数值没调好"。
///
/// 走真接口而不是直接调 `add_natural_xp`：这个测试存在的理由，
/// 就是它经过的路径必须和 `grant_stamina` 完全一样。
#[test]
fn 逐回合开张按规则发经验且不叠加拍卖() {
    let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
    let pool: Vec<Card> = (0..8)
        .map(|i| {
            let mut k = card(3);
            k.name = format!("神{i}");
            k
        })
        .collect();
    let mut shop = shop_with(3);
    // 上限给足：这里要看的是经验，不是体力被截断后的分支。
    let mut stamina = Stamina {
        current: 0,
        max: 999,
        per_turn: 3,
        reroll_cost: 1,
    };
    let mut pilot = Pilot::from_config(&c);
    let roster = crate::board::Roster::empty(6);
    let curve = crate::pilot::xp_curve(&c);

    let mut total = 0;
    for round in 1..=22u8 {
        let r = start_round(
            &mut stamina,
            &mut pilot,
            &mut shop,
            &pool,
            &roster,
            &c,
            RoundOpen::Advance(round),
        );
        let want = c.pilot.natural.for_round(round);
        assert_eq!(
            r.xp_gained, want,
            "第 {round} 回合：报出来的经验与配置不一致"
        );
        total += want;
        assert_eq!(
            pilot.progress.xp_total(&curve),
            total,
            "第 {round} 回合：加到棋手身上的经验不是 Σ for_round"
        );
        // 策划案 §4.2 的第一条：第 1 回合开局必须是 Lv1 / 0 经验。
        if round == 1 {
            assert_eq!(pilot.level(), 1, "第 1 回合不许开局就升级");
            assert_eq!(pilot.progress.xp(), 0, "第 1 回合不发经验");
        }
    }

    // 22 波里拍卖落在 4/8/12/16/20 共 5 次，其余 16 次是普通回合：
    // Σ = 0 + 5×3 + 16×1 = 31。若把拍卖写成 1+3=4，这里会是 36。
    assert_eq!(
        total,
        5 * c.pilot.natural.auction + 16 * c.pilot.natural.battle,
        "Σ 应等于 5 次拍卖 + 16 次普通（第 1 回合 0）"
    );
    assert_eq!(total, 31, "22 波纯自然经验的累计值");
    assert!(
        pilot.progress.xp_total(&curve) < 87,
        "22 波纯自然经验不该够到满级（累计需求 87）"
    );
}

/// 朱武在场时，升级会返还经验，且**从自然经验这条路上也享受**。
///
/// 这条钉的是接线的第三处：`start_round` 必须走 `gain_natural_xp`
/// （先 `sync_xp_bonus` 再结算），而不是裸的 `add_xp`。
/// 写错的样子很具体：花钱买的经验有返还、每波自然经验没有——
/// 同一套规则两个价，而玩家只会觉得"返还时有时无"。
#[test]
fn 自然经验也享受升级返还() {
    use crate::resources::board::{GodEntry, PantheonView};

    let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
    let mut pool: Vec<Card> = (0..8)
        .map(|i| {
            let mut k = card(3);
            k.name = format!("神{i}");
            k
        })
        .collect();
    // 第一张挂上经验被动，模拟"朱武"。
    pool[0].xp_on_level_up = 2;

    let mut roster = crate::board::Roster::empty(6);
    roster.deploy(GodEntry {
        id: 1,
        name: pool[0].name.clone(),
        pantheon: PantheonView {
            id: "Metal".to_string(),
            name: "金".to_string(),
            color: Color::WHITE,
            is_neutral: false,
        },
        proto: ProtoKeyCfg::Mage,
        level: 1,
        merges: 0,
        awake: false,
        rank: 4,
        art: tog_core::Art::Bulwark,
        row: 0,
        col: 0,
        is_core: false,
    });

    let mut shop = shop_with(3);
    let mut stamina = Stamina {
        current: 0,
        max: 999,
        per_turn: 3,
        reroll_cost: 1,
    };
    let mut pilot = Pilot::from_config(&c);
    let curve = crate::pilot::xp_curve(&c);

    let mut natural = 0;
    let mut refunded = 0;
    for round in 1..=22u8 {
        let r = start_round(
            &mut stamina,
            &mut pilot,
            &mut shop,
            &pool,
            &roster,
            &c,
            RoundOpen::Advance(round),
        );
        natural += r.xp_gained;
        refunded += r.xp_refunded;
    }

    assert!(refunded > 0, "朱武在场，22 波里必然有升级，返还不能是 0");
    assert_eq!(
        pilot.progress.xp_total(&curve),
        natural + refunded,
        "进度 = 自然经验 + 升级返还，不能有第三个来源"
    );
    // 返还是"每升一级 +2"，所以它必然是偶数、且不超过 2×升级次数。
    assert_eq!(refunded % 2, 0, "每级返还 2 点，总量必为偶数");
    assert!(
        refunded <= 2 * u32::from(tog_core::pilot::MAX_LEVEL),
        "返还量 {refunded} 超过「每级 2 点 × 最多 5 次升级」"
    );
}

/// 新回合必须换货。
/// 这条钉的是"回合之所以是回合"：只加体力不换货的话，第二波看到的
/// 三张牌和第一波一模一样，整备就退化成"看旧货架"。
///
/// 断言用"连续两回合的货架不同"而不是"与开局那手不同"：开局那手只有
/// 两格是 `None`，换不换货都会"不同"——那种断言永远绿，也永远没用。
#[test]
fn 每回合开张会换货() {
    let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
    let pool: Vec<Card> = (0..8)
        .map(|i| {
            let mut k = card(3);
            k.name = format!("神{i}");
            k
        })
        .collect();
    let mut shop = shop_with(3);
    let mut stamina = Stamina {
        current: 0,
        max: 12,
        per_turn: 3,
        reroll_cost: 1,
    };
    let mut pilot = Pilot::from_config(&c);
    let roster = crate::board::Roster::empty(6);

    let first = start_round(
        &mut stamina,
        &mut pilot,
        &mut shop,
        &pool,
        &roster,
        &c,
        RoundOpen::Advance(2),
    );
    assert_eq!(first.gained, 3, "常规回合按 per_turn 恢复");
    assert_eq!(shop.turn(), 1);
    assert_eq!(shop.rerolled(), 0, "换了回合，手动刷新计数要归零");
    let a: Vec<String> = names(shop.offers());

    start_round(
        &mut stamina,
        &mut pilot,
        &mut shop,
        &pool,
        &roster,
        &c,
        RoundOpen::Advance(3),
    );
    let b: Vec<String> = names(shop.offers());
    assert_ne!(a, b, "连续两回合的货架不该一模一样");
}

/// 起手装备牌：张数对、互不相同、一律 T1、至少覆盖两个原型。
///
/// "互不相同"这条不是洁癖：两张牌指向同一件库存时，第二张点下去
/// `GearPool::grant` 会说"已经在库里，按 G 换人穿"——**一张点了没反应的牌**。
/// 它只在"原型数 < 张数"时才会出现（第二轮从同一个 `order` 重头扫），
/// 而现在 20 件只有 5 个原型，所以只有把 `start_gear` 调大才会撞上。
#[test]
fn 起手装备牌不重复且全是一阶() {
    fn idxs(slots: &[Option<HandCard>]) -> Vec<usize> {
        slots
            .iter()
            .flatten()
            .map(|h| match h {
                HandCard::Gear(g) => {
                    assert_eq!(g.tier, 1, "起手一律 T1：给 T2 等于白送一次淬炼");
                    g.idx
                }
                other => panic!("起手只该发装备牌，实际 {}", other.kind_label()),
            })
            .collect()
    }

    let mut c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
    let mut slots = vec![None; 8];
    let n = fill_start_gear(&c, &mut slots, 0x5EED_0C0F_FEE1_D00D);
    assert_eq!(
        n,
        usize::from(c.shop.start_gear),
        "起手张数应等于 start_gear"
    );
    let a = idxs(&slots);
    assert_eq!(a.len(), n);
    let uniq: std::collections::BTreeSet<usize> = a.iter().copied().collect();
    assert_eq!(uniq.len(), a.len(), "两张牌指向同一件库存：{a:?}");

    // 张数超过原型数：第二轮必须跳过第一轮已经拿过的下标。
    let total = c.equipment.gear.len();
    assert!(total > 5, "夹具假设装备库不止 5 件，实际 {total}");
    c.shop.start_gear = u8::try_from(total).unwrap();
    let mut many = vec![None; total];
    let m = fill_start_gear(&c, &mut many, 0x5EED_0C0F_FEE1_D00D);
    assert_eq!(m, total);
    let b = idxs(&many);
    let uniq: std::collections::BTreeSet<usize> = b.iter().copied().collect();
    assert_eq!(uniq.len(), b.len(), "第二轮把自己又发了一遍：{b:?}");
}

/// 这条钉住用户报的"每次都是冰心"：20 件成装必须件件有机会当起手牌。
///
/// 只用一条种子测不出这个问题——原来的写死种子在任何单条断言里都是
/// "确定且合法"的。必须枚举足够多种子，看抽到的下标集合是否覆盖全部装备。
#[test]
fn 换种子能抽到全部二十件装备() {
    let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
    let total = c.equipment.gear.len();
    assert!(total >= 20, "夹具假设至少 20 件成装，实际 {total}");
    let mut seen = std::collections::BTreeSet::new();
    // start_gear=1：每种子的第一件由洗牌顺序决定，20 件都该露面。
    for seed in 0..512u64 {
        let mut slots = vec![None; 1];
        assert_eq!(fill_start_gear(&c, &mut slots, seed), 1);
        if let Some(HandCard::Gear(g)) = &slots[0] {
            seen.insert(g.idx);
        }
    }
    assert_eq!(
        seen.len(),
        total,
        "512 颗种子只抽到 {} 件（共 {total} 件），有牌永远发不到",
        seen.len()
    );
}

/// 固定种子 = 固定起手，这是截图能逐像素 diff 的前提。
#[test]
fn 同一种子发出同一张牌() {
    let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
    let mut a = vec![None; 1];
    let mut b = vec![None; 1];
    fill_start_gear(&c, &mut a, 2026);
    fill_start_gear(&c, &mut b, 2026);
    let name = |s: &[Option<HandCard>]| match &s[0] {
        Some(HandCard::Gear(g)) => g.name.clone(),
        other => panic!("起手只该发装备牌，实际 {other:?}"),
    };
    assert_eq!(name(&a), name(&b));
}

// ── 自动购买的挑选判据（[`auto_buy_pick`]）──
//
// 这四条规则是在三局全自动局里一条一条撞出来的，每一局的症状都一样：
// 日志里没有一行「锦囊」。抽成纯函数之后，它们各自是一条 `assert`。

fn board_hero(name: &str, proto: ProtoKeyCfg, awake: bool) -> crate::board::GodEntry {
    crate::board::GodEntry {
        id: 1,
        name: name.to_string(),
        pantheon: crate::board::PantheonView {
            id: "Metal".to_string(),
            name: "金".to_string(),
            color: Color::WHITE,
            is_neutral: false,
        },
        proto,
        level: 1,
        merges: 0,
        awake,
        rank: 1,
        art: tog_core::Art::Cleave,
        row: 0,
        col: 0,
        is_core: false,
    }
}

fn offered(name: &str, proto: ProtoKeyCfg, cost: u32) -> Option<Card> {
    let mut c = card(cost);
    c.name = name.to_string();
    c.proto = proto;
    Some(c)
}

/// 人口满了，货架上只有新面孔 → 不买。
///
/// 买了它打不出去（`auto_deploy` 只挑能落地的），一波压一张，
/// 手牌 8 格封死之后连同名都买不了——实测 20 波只成交 8 笔。
#[test]
fn 人口满时不买新面孔() {
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let offers = [offered("乙", ProtoKeyCfg::Mage, 3)];
    assert_eq!(auto_buy_pick(&offers, &gods, 9, false), None);
}

/// 人口满了，但货架上有同名 → 买，因为合并不需要空位。
#[test]
fn 人口满但有同名就买() {
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let offers = [
        offered("乙", ProtoKeyCfg::Mage, 3),
        offered("甲", ProtoKeyCfg::Mage, 3),
    ];
    assert_eq!(auto_buy_pick(&offers, &gods, 9, false), Some(1));
}

/// 同名但**已觉醒** → 不买：那张牌打不出去，只会永远占着一格。
#[test]
fn 已觉醒的同名不再买() {
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, true)];
    let offers = [offered("甲", ProtoKeyCfg::Mage, 3)];
    assert_eq!(auto_buy_pick(&offers, &gods, 9, false), None);
}

/// 同名但形态不同 → 不买：`play_card` 会把它退回来（"同名但不是同一形态"），
/// 买了等于白花 3 点体力。
#[test]
fn 同名不同形态不买() {
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let offers = [offered("甲", ProtoKeyCfg::Warrior, 3)];
    assert_eq!(auto_buy_pick(&offers, &gods, 9, false), None);
}

/// 手里没人、场上站得下 → 买"买得起的第一张"（空格跳过）。
#[test]
fn 站得下人时买第一张买得起的() {
    let gods: [crate::board::GodEntry; 0] = [];
    let offers = [None, offered("乙", ProtoKeyCfg::Mage, 3)];
    assert_eq!(auto_buy_pick(&offers, &gods, 9, true), Some(1));
}

/// 同名优先于新面孔：这是"合成能不能发生"的唯一开关。
#[test]
fn 同名优先于新面孔() {
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let offers = [
        offered("乙", ProtoKeyCfg::Mage, 3),
        offered("甲", ProtoKeyCfg::Mage, 3),
    ];
    assert_eq!(auto_buy_pick(&offers, &gods, 9, true), Some(1));
}

// ── 自动刷新的判据（[`auto_should_refresh`]）──
//
// 这套判据存在的理由只有一个：刷新是 1 点体力，是每回合那 6 点的
// 主要去处之一。自动路径不刷，就会把"钱没花掉"量成"钱给多了"。

fn hero_with_merges(merges: u8) -> crate::board::GodEntry {
    let mut g = board_hero("甲", ProtoKeyCfg::Mage, false);
    g.merges = merges;
    g
}

/// 本回合刷满 3 次就不再刷——不封顶的话这个系统每帧刷一次，
/// 6 点体力在 6 帧里烧光，日志上像"体力凭空消失"。
#[test]
fn 刷够三次就不再刷() {
    let gods = [hero_with_merges(0)];
    assert!(auto_should_refresh(&gods, 2, 9, 3, 1, 3));
    assert!(!auto_should_refresh(&gods, 3, 9, 3, 1, 3));
}

/// 刷完还得买得起一张：否则那 1 点只买到"看过一次货架"。
#[test]
fn 刷完买不起就不刷() {
    let gods = [hero_with_merges(0)];
    assert!(
        !auto_should_refresh(&gods, 0, 3, 3, 1, 3),
        "3 点只够买一张，刷了就买不起"
    );
    assert!(
        auto_should_refresh(&gods, 0, 4, 3, 1, 3),
        "4 点 = 刷一次（1）+ 买一张（3）"
    );
}

/// 没有可合的目标就不刷：觉醒后同名不再生效，刷出来也合不了。
#[test]
fn 全场觉醒后不再刷() {
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, true)];
    assert!(!auto_should_refresh(&gods, 0, 9, 3, 1, 3));
}

/// 叠满（`same_name_max_stacks`）的同名不再算可合。
#[test]
fn 叠满之后不再刷() {
    let gods = [hero_with_merges(3)];
    assert!(!auto_should_refresh(&gods, 0, 9, 3, 1, 3));
    assert!(auto_should_refresh(&gods, 0, 9, 3, 1, 4));
}

/// 买不起就不买（哪怕它是同名）。
#[test]
fn 买不起就不买() {
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let offers = [offered("甲", ProtoKeyCfg::Mage, 3)];
    assert_eq!(auto_buy_pick(&offers, &gods, 2, true), None);
}

// ── 教学货架（[`tutor_card`] / [`pin_offer`]）──
//
// 起手不发英雄牌之后，`docs/21 §4` 第 2 波那句「教『并（合成）』」落空了：
// 同名只能等货架随机刷，而 Lv1 只出 1–2 阶，一局可能一次都不撞上。
// 教学货架把它接回来：前几波把一张"打出去就能合成"的牌钉在第一格。
//
// 三条停止条件各一条 assert。它们的失效方式都长一样——**多给了一张**——
// 而多给一张在实机里看不出来（货架本来就是随机的）。

fn tutor_cfg(waves: u8) -> Config {
    let mut c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
    c.shop.pools.tutor_waves = waves;
    c
}

fn named_card(name: &str, rank: u8, proto: ProtoKeyCfg) -> Card {
    let mut c = card(3);
    c.name = name.to_string();
    c.rank = rank;
    c.proto = proto;
    c
}

#[test]
fn 教学货架给一张能合的牌() {
    let c = tutor_cfg(3);
    let mut shop = shop_with(3);
    shop.set_turn_for_test(1);
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let book = crate::board::MergeBook::default();
    let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
    let got = tutor_card(&c, &shop, &gods, &book, &pool, 2)
        .expect("窗口内、没合过、手牌空 —— 应当给一张");
    assert_eq!(got.name, "甲");
    assert_eq!(got.rank, 1, "必须同阶：合成要求名字 + 阶位 + 形态三者一致");
    assert_eq!(got.proto, ProtoKeyCfg::Mage, "形态也要一致");
}

#[test]
fn 教学窗口之外不给() {
    let c = tutor_cfg(3);
    let mut shop = shop_with(3);
    shop.set_turn_for_test(4);
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let book = crate::board::MergeBook::default();
    let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
    assert!(
        tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
        "第 4 波已经在教学窗口外"
    );
}

#[test]
fn 配置为零等于关闭() {
    let c = tutor_cfg(0);
    let mut shop = shop_with(3);
    shop.set_turn_for_test(1);
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let book = crate::board::MergeBook::default();
    let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
    assert!(
        tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
        "tutor_waves = 0 是关闭，不是「窗口为 0 波」的特例"
    );
}

#[test]
fn 已经合过就不再给() {
    let c = tutor_cfg(3);
    let mut shop = shop_with(3);
    shop.set_turn_for_test(1);
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
    let mut book = crate::board::MergeBook::default();
    let key = || crate::board::MergeKey::of("甲", 1, ProtoKeyCfg::Mage);
    book.record_copy(key(), 3); // 本体，不算合成
    assert!(
        tutor_card(&c, &shop, &gods, &book, &pool, 2).is_some(),
        "打出本体还不算学会合成"
    );
    book.record_copy(key(), 3); // 第一次合成
    assert!(
        tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
        "合过一次之后教学就该停"
    );
}

#[test]
fn 已经买过两张同名就不再给() {
    let c = tutor_cfg(3);
    let mut shop = shop_with(3);
    shop.set_turn_for_test(1);
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
    let book = crate::board::MergeBook::default();
    let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
    // 只买过一张 = 手上/场上那张是本体候选，他正需要第二张才能合。
    *shop.held.entry("甲".to_string()).or_insert(0) = 1;
    assert!(
        tutor_card(&c, &shop, &gods, &book, &pool, 2).is_some(),
        "只买过本体那张时，第二张正是要给的"
    );
    // 买过两张 = 那张打出去就是合成，再给只会占一格。
    *shop.held.entry("甲".to_string()).or_insert(0) = 2;
    assert!(
        tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
        "已经有一对本名，再给就是白占一格"
    );
}

#[test]
fn 已觉醒的不教() {
    let c = tutor_cfg(3);
    let mut shop = shop_with(3);
    shop.set_turn_for_test(1);
    let gods = [board_hero("甲", ProtoKeyCfg::Mage, true)];
    let book = crate::board::MergeBook::default();
    let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
    assert!(
        tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
        "觉醒后的同名卡不再生效，给一张等于给一张永远打不出去的牌"
    );
}

#[test]
fn 超出当前阶位上限的不教() {
    let c = tutor_cfg(3);
    let mut shop = shop_with(3);
    shop.set_turn_for_test(1);
    let mut god = board_hero("甲", ProtoKeyCfg::Mage, false);
    god.rank = 5;
    let book = crate::board::MergeBook::default();
    let pool = [named_card("甲", 5, ProtoKeyCfg::Mage)];
    assert!(
        tutor_card(&c, &shop, &[god], &book, &pool, 2).is_none(),
        "教学货架不能成为买高阶卡的第二条路"
    );
}

#[test]
fn 钉住时随机结果里已有同一张就挪到第一格() {
    let a = named_card("甲", 1, ProtoKeyCfg::Mage);
    let b = named_card("乙", 1, ProtoKeyCfg::Warrior);
    let mut offers = vec![Some(b), Some(a.clone()), None];
    pin_offer(&mut offers, a);
    assert_eq!(
        offers[0].as_ref().map(|c| c.name.as_str()),
        Some("甲"),
        "教学牌要在第一格"
    );
    let dup = offers
        .iter()
        .filter(|o| o.as_ref().is_some_and(|c| c.name == "甲"))
        .count();
    assert_eq!(dup, 1, "货架上只该有一张能合的，另一格是白占");
}

#[test]
fn 钉住时没有重复就覆盖第一格() {
    let a = named_card("甲", 1, ProtoKeyCfg::Mage);
    let b = named_card("乙", 1, ProtoKeyCfg::Warrior);
    let mut offers = vec![Some(b), None, None];
    pin_offer(&mut offers, a);
    assert_eq!(offers[0].as_ref().map(|c| c.name.as_str()), Some("甲"));
    assert!(offers[1].is_none(), "只占第一格，不塌缩其余位置");
}

/// 端到端：`start_round` 必须真的把教学牌钉上去。
///
/// 单测 `tutor_card` 与 `pin_offer` 都过，也可能一行都没接上——
/// 本项目在 `docs/18 §6.18.6` / §6.22.6 栽过两次，症状都是"规则写好了，没人调它"。
#[test]
fn 开战前的货架第一格是教学牌() {
    let c = tutor_cfg(3);
    let mut shop = shop_with(3);
    let mut stamina = Stamina {
        current: 6,
        max: 14,
        per_turn: 6,
        reroll_cost: 1,
    };
    let mut pilot = Pilot::from_config(&c);
    let mut roster = crate::board::Roster::empty(3);
    roster
        .deploy(board_hero("甲", ProtoKeyCfg::Mage, false))
        .expect("空棋盘应当放得下");
    let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
    start_round(
        &mut stamina,
        &mut pilot,
        &mut shop,
        &pool,
        &roster,
        &c,
        RoundOpen::Advance(1),
    );
    assert_eq!(
        shop.offer(0).map(|c| c.name.as_str()),
        Some("甲"),
        "第 1 波开战前的货架第一格应当是那尊神的同名卡"
    );
}

/// 背水那一次是补满，不是 +per_turn。
///
/// 这一条与上一条分开写：`refill` 与"换货"是两件事，
/// 合在一个测试里的话，`refill` 写错会被"货架换了"的绿色掩盖过去。
#[test]
fn 背水补满体力而不是加几点() {
    let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
    let pool: Vec<Card> = (0..8)
        .map(|i| {
            let mut k = card(3);
            k.name = format!("神{i}");
            k
        })
        .collect();
    let mut shop = shop_with(3);
    let mut stamina = Stamina {
        current: 2,
        max: 12,
        per_turn: 3,
        reroll_cost: 1,
    };
    let mut pilot = Pilot::from_config(&c);
    let roster = crate::board::Roster::empty(6);

    // `None`：背水重打同一波，不结算自然经验。
    let r = start_round(
        &mut stamina,
        &mut pilot,
        &mut shop,
        &pool,
        &roster,
        &c,
        RoundOpen::Retry { refill: true },
    );
    assert_eq!(stamina.current, 12, "背水 = 补满");
    assert_eq!(r.gained, 10);
    assert!(r.refilled);
}

/// 天赋的三条非战斗效果必须真的落到运行时：刷新价、手牌格、每波香火。
///
/// 这三条曾经是"配置里写着 Live、代码里没人读"的典型：
/// `TalentEffect::is_live` 判它们能承接，但没有任何系统去读。
/// 症状是玩家抽到「节用」之后刷新还是要 1 点体力，而界面说降了。
///
/// 这条测试跑的是**系统本身**（不是它内部的算式）：
/// 只有这样才能证明"接线接上了"，而不只是"加减法没写错"。
#[test]
fn 天赋的刷新价手牌格与香火会真的变() {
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

    let base_reroll = c.economy.stamina.reroll_cost;
    let base_slots = usize::from(c.economy.stamina.hand_slots);

    let mut pilot = Pilot::for_pilot(&c, tog_config::pilot::PilotId::Ascetic);
    pilot.taken = vec![
        "silver_thrift".to_string(), // 刷新 −1
        "silver_slot".to_string(),   // 手牌 +2
        "silver_tithe".to_string(),  // 每波香火 +300
    ];

    let mut app = App::new();
    app.insert_resource(crate::data::GameData {
        config: c.clone(),
        rules,
        dir: tog_config::Config::default_dir(),
    })
    .insert_resource(pilot)
    .insert_resource(Stamina {
        current: 8,
        max: 12,
        per_turn: 3,
        reroll_cost: base_reroll,
    })
    .insert_resource(Hand {
        slots: vec![None; base_slots],
    })
    .insert_resource(session)
    .add_systems(Update, sync_talent_effects);
    app.update();

    let stamina = app.world().resource::<Stamina>();
    assert_eq!(
        stamina.reroll_cost,
        base_reroll - 1,
        "「节用」应把刷新价降 1"
    );

    let hand = app.world().resource::<Hand>();
    assert_eq!(
        hand.slots.len(),
        base_slots + 2,
        "「扩席」应加两格，且原有格不许动"
    );

    let s = app.world().resource::<crate::run::Session>();
    assert_eq!(
        s.run.faith_bonus_per_wave(),
        300,
        "「什一税」的每波香火应写进 Run，而不是在结算后补一笔"
    );
}

// ── 货架同步：多退少补 ────────────────────────────────────────────────
//
// 这一组钉的是"整排重建"消失之后的两条契约：
// 内容没变 → **实体一个都不换**（双击计数靠它）；变了一格 → 只换那一格，
// 且仍然按槽位插在正确的位置（货架是 Row，子实体顺序就是左右顺序）。

/// 世界里的货架行：子实体的（槽位, 实体）对，按**子实体顺序**。
fn row_slots(world: &World, row: Entity) -> Vec<(usize, Entity)> {
    let Some(children) = world.get::<Children>(row) else {
        return Vec::new();
    };
    children
        .iter()
        .filter_map(|e| world.get::<SlotIndex>(e).map(|s| (s.0, e)))
        .collect()
}

#[test]
fn 货架内容没变就不换实体() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.insert_resource(shop_with(3));
    let row = world.spawn(ShopRow).id();

    world
        .run_system_once(sync_shop_entities)
        .expect("货架同步应能跑");
    let first = row_slots(&world, row);
    assert_eq!(
        first.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
        vec![0, 1, 2],
        "三格都要铺出来（第 2 格是已购入占位）"
    );

    world
        .run_system_once(sync_shop_entities)
        .expect("货架同步应能跑");
    assert_eq!(
        row_slots(&world, row),
        first,
        "内容没变时一个实体都不许换——换了就等于把 picking 的连击计数清掉"
    );
}

#[test]
fn 货架只换变了的那一格且按槽位插入() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.insert_resource(shop_with(3));
    let row = world.spawn(ShopRow).id();
    world.run_system_once(sync_shop_entities).expect("首铺");

    let before = row_slots(&world, row);
    assert_eq!(before.len(), 3);

    // 只换第 0 格：另外两格必须原样，且新实体要插回**最左边**。
    let mut other = card(3);
    other.name = "丙".to_string();
    world
        .resource_mut::<Shop>()
        .set_offer_for_test(0, Some(other));

    world.run_system_once(sync_shop_entities).expect("改一格");
    let after = row_slots(&world, row);

    assert_eq!(
        after.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
        vec![0, 1, 2],
        "换牌之后顺序仍必须是 0,1,2：`ChildOf` 会把它追加到末尾，那是错的"
    );
    assert_ne!(after[0].1, before[0].1, "第 0 格换了内容，实体应当换新");
    assert_eq!(
        &after[1..],
        &before[1..],
        "其余两格没变，实体不该动（它们是双击与拖拽的载体）"
    );
}

#[test]
fn 买走一格会补占位而不是塌缩() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.insert_resource(shop_with(3));
    let row = world.spawn(ShopRow).id();
    world.run_system_once(sync_shop_entities).expect("首铺");

    world.resource_mut::<Shop>().set_offer_for_test(0, None);
    world.run_system_once(sync_shop_entities).expect("买走");

    let slots = row_slots(&world, row);
    assert_eq!(
        slots.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
        vec![0, 1, 2],
        "买走一格不能塌缩：位置固定，玩家才不会觉得刷新后牌跳了位"
    );
    assert!(
        world.get::<OfferBg>(slots[0].1).is_some(),
        "被买走的那一格应当变成「已购入」占位"
    );
}

#[test]
fn 描边优先级是选中压过已上阵() {
    let base = Color::srgb(0.1, 0.2, 0.3);
    let (c, w) = edge_style(true, true, base);
    assert_eq!((c, w), (INK_HOT, 2.0), "操作态必须压过提示态");

    let (c, w) = edge_style(false, true, base);
    assert_eq!((c, w), (DEPLOYED_EDGE, DEPLOYED_EDGE_W));

    let (c, w) = edge_style(false, false, base);
    assert_eq!((c, w), (base, 1.0), "什么都不发生时回到阵营色");
}

/// 手牌补建必须**按槽位插入**，而不是追加到末尾。
///
/// 这条在"同一帧补两张、中间还空着"时才会暴露：`existing` 看不到本帧的
/// `Commands`，只按它算下标的话两张会插到同一处，顺序直接反过来。
/// 而 `sync_hand_layout` 的负边距仍按槽位算——于是间距与位置各说一套。
#[test]
fn 手牌按槽位插入而不是追加() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    let mut h = hand(4, 0);
    // 第 0 格与第 2 格有牌，中间空一格：这正是"买回一张填空"的形状。
    h.slots[0] = Some(HandCard::Trick);
    h.slots[2] = Some(HandCard::Trick);
    world.insert_resource(h);
    let root = world.spawn(HandRoot).id();
    // 空提示是常驻的第一个子实体，它没有 `SlotIndex`，不参与排序。
    world.spawn((HandEmptyHint, Node::default(), ChildOf(root)));

    world.run_system_once(sync_hand_entities).expect("补建手牌");

    let slots: Vec<usize> = world
        .get::<Children>(root)
        .map(|kids| {
            kids.iter()
                .filter_map(|e| world.get::<SlotIndex>(e).map(|s| s.0))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(slots, vec![0, 2], "子实体顺序必须是槽位顺序");
}

/// 内容变了必须**换实体**，不能只留旧牌面。
///
/// # 它盯的是"重开一局"
///
/// `reset_run_start` 把 `Hand.slots` 换成新的起手牌，而上一局的实体还在、
/// 槽位也还有牌。只比"这一格有没有牌"的话，两者被当成一致，
/// 屏幕上就留着一整排上一局的牌。旧实现靠反方向投影把视图改回去，
/// 症状是"重开之后手牌没变"——而没有任何日志会指向那里。
#[test]
fn 手牌内容变了要换实体() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    let mut new = card(2);
    new.name = "换".to_string();
    let mut h = hand(2, 0);
    h.slots[0] = Some(HandCard::Hero(new.clone()));
    world.insert_resource(h);
    let root = world.spawn(HandRoot).id();
    world.spawn((
        CardRoot,
        SlotIndex(0),
        InHand,
        HeroFace(card(9)),
        ChildOf(root),
    ));

    world.run_system_once(sync_hand_entities).expect("同步手牌");

    let faces: Vec<_> = world
        .query_filtered::<&HeroFace, With<InHand>>()
        .iter(&world)
        .map(|f| f.0.clone())
        .collect();
    assert_eq!(faces.len(), 1, "换牌不能留下两张");
    assert_eq!(
        faces[0], new,
        "槽位上的牌面必须是视图里那一张，否则重开后手牌还是上一局的"
    );
}

/// 内容没变就**一个实体都不换**。
///
/// 换实体不是免费的：picking 的连击计数按实体记（`PointerState.clicking`），
/// 拖拽中的实体被换掉则 `PointerDragEnd` 不会触发。所以"内容一致"这条
/// 早退分支不是优化，是双击与拖拽能不能用的前提。
#[test]
fn 手牌内容一致时不换实体() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    let h = hand(2, 1);
    world.insert_resource(h);
    let root = world.spawn(HandRoot).id();
    world.spawn((
        CardRoot,
        SlotIndex(0),
        InHand,
        HeroFace(card(9)),
        ChildOf(root),
    ));

    world.run_system_once(sync_hand_entities).expect("同步手牌");
    let first: Vec<Entity> = world
        .query_filtered::<Entity, With<InHand>>()
        .iter(&world)
        .collect();

    world
        .run_system_once(sync_hand_entities)
        .expect("再同步一次");
    let second: Vec<Entity> = world
        .query_filtered::<Entity, With<InHand>>()
        .iter(&world)
        .collect();

    assert_eq!(
        first, second,
        "内容一致时实体必须原地不动（双击与拖拽靠它）"
    );
}

// ── 触发条件：`run_if(resource_changed::<T>)` 的两个方向 ────────────────
//
// 本轮把四条"每帧无条件对账"的系统挂上了 `run_if`（`docs/38 §4`）。
// 这类改动最危险的失败方式不是"慢"，而是**首帧不跑**：
// 界面一片空白，直到玩家买第一张牌，而它不报错。
//
// `resource_changed` 在首次运行是否成立，取决于资源插入那一刻的 change tick
// 与系统 `last_run` 的比较——Bevy 里 `Tick(0)` 是个边界，读文档判断不了。
// 所以下面的测试**实际把系统挂进 schedule 跑 `app.update()`**，
// 而不是 `run_system_once`：后者会绕过 `run_if`，测了个寂寞。

/// `show_shop` 挂着 `run_if(resource_changed::<Shop>)`。
///
/// 两个方向都要测：
/// - **首帧必须画**：`Shop` 是插入进来的，这一帧就该按它收起；
/// - **资源没动必须不画**：把 `display` 手动改成一个脏值，它要原样留着。
///   "留着"才证明确实跳过了；"改回去了"只证明它还在跑。
#[test]
fn 商店显隐只在开关变过时才写() {
    let mut shop = shop_with(1);
    shop.set_open_for_test(false);

    let mut app = App::new();
    app.insert_resource(shop);
    app.add_systems(Update, show_shop.run_if(resource_changed::<Shop>));
    let root = app.world_mut().spawn((ShopRoot, Node::default())).id();

    app.update();
    assert_eq!(
        app.world().get::<Node>(root).map(|n| n.display),
        Some(Display::None),
        "首帧就该按 open=false 收起。这里是 Flex，说明 `resource_changed` \
         把「刚插入」当成了「没变过」——那会让商店永远打不开"
    );

    // 不碰 `Shop`，手动写一个既不是 Flex 也不是 None 的值。
    app.world_mut().get_mut::<Node>(root).unwrap().display = Display::Grid;
    app.update();
    assert_eq!(
        app.world().get::<Node>(root).map(|n| n.display),
        Some(Display::Grid),
        "`Shop` 没变，这条系统不该跑"
    );

    app.world_mut()
        .resource_mut::<Shop>()
        .set_open_for_test(true);
    app.update();
    assert_eq!(
        app.world().get::<Node>(root).map(|n| n.display),
        Some(Display::Flex),
        "开关变了必须重画"
    );
}

/// 数一下场上有几张手牌实体。
fn hand_entities(app: &mut App) -> usize {
    let world = app.world_mut();
    let mut q = world.query_filtered::<Entity, With<InHand>>();
    q.iter(world).count()
}

/// `sync_hand_entities` 挂着 `run_if(resource_changed::<Hand>)`。
///
/// 与上面同一个机制，但赌注更大：它写的是**卡牌实体本身**。
/// 首帧不跑 = 开局手牌区永远空白；数据变了不跑 = 买到的牌不上屏。
///
/// # 它同时钉住本轮**接受的那个代价**
///
/// 对账不再修复"脱轨的删除"。以前这条系统每帧跑，谁把一张手牌实体删掉，
/// 下一帧就会补回来；现在只有 `Hand` 变过才补。
///
/// 这条代价之所以可以接受，是因为**规则层已经不再直接删实体**（本轮
/// 删掉了 `drop_hand_entity` 与 `apply_hand_ops` 里那句 despawn）：
/// 四个消费者（开锦囊 / 用效果 / 穿装备 / 布阵）都只写 `Hand.slots`，
/// 实体的生死只由这条系统决定。下面那段断言就是那句"只有一个写者"的凭据：
/// 将来若有人新增一条"只删实体不写视图"的路径，这条测试会在这里拦住。
#[test]
fn 手牌实体只在视图变过时才对齐() {
    let mut app = App::new();
    app.insert_resource(Hand {
        slots: vec![None; 3],
    });
    app.add_systems(Update, sync_hand_entities.run_if(resource_changed::<Hand>));
    app.world_mut().spawn((HandRoot, Node::default()));
    app.world_mut().spawn((HandEmptyHint, Node::default()));

    app.update();
    assert_eq!(hand_entities(&mut app), 0, "空手牌不该建卡");

    app.world_mut().resource_mut::<Hand>().slots[0] = Some(HandCard::Trick);
    app.update();
    assert_eq!(hand_entities(&mut app), 1, "视图里有牌就该补一张实体");

    // 只删实体、不碰 `Hand`：这一帧不该补回来。
    let victim = {
        let world = app.world_mut();
        let mut q = world.query_filtered::<Entity, With<InHand>>();
        q.iter(world).next().expect("上一段刚建了一张")
    };
    app.world_mut().entity_mut(victim).despawn();
    app.update();
    assert_eq!(
        hand_entities(&mut app),
        0,
        "`Hand` 没变，这一帧不该跑——`0` 说明 run_if 生效；\
         若这里是 1，说明对账仍在每帧兜底，而生产代码并不依赖那条兜底"
    );

    // 视图再变一次：它要一次把两格都对齐（不只看变的那一格）。
    app.world_mut().resource_mut::<Hand>().slots[1] = Some(HandCard::Trick);
    app.update();
    assert_eq!(
        hand_entities(&mut app),
        2,
        "视图一变就该整排对齐：第 0 格被删掉的实体要补回来，第 1 格要新建"
    );
}

/// 货架每一格恰好一个实体；**空框与卡面靠正面标记区分**。
///
/// # 缺陷的形状
///
/// `OfferBg` 被两个读者共用：卡面（`click_offer` 反查下标）、空框（`tint_offer_bg`
/// 上底色）。于是生产里**两种实体**都有它：`build_hero_face` 把它插在卡牌根实体，
/// `spawn_empty_slot` 把它插在空框。
///
/// `sync_shop_entities` 的 `slots` 查询原本是 `With<OfferBg>`，于是它会命中卡面。
/// 后果：`(Some(want), _)` 分支先 `despawn(card)`、再 `despawn(slot_box)`，
/// 而 `slot_box` 就是那张卡本身——同一实体 despawn 两次。真正该删的空框
/// （如果存在）反被跳过。
///
/// # 它为什么钉得住
///
/// 这个缺陷**没有状态后果**：第二次 `despawn` 被 Bevy 的错误处理器吞掉，
/// 场上结果一样。可见症状只有日志——实测修复前自动局 45 秒 **27 条**
/// `Encountered an error in command: Entity despawned`，改用正面标记后 **0 条**。
/// 状态断言抓不住，于是这条测试改钉**使修法成立的那条不变量**：
/// 「空框带 `EmptyOfferSlot`，卡面不带」。少了这个标记，`slots` 查询就只能
/// 退回去认 `OfferBg`，而那就必然认到牌。
///
/// 白盒的地方只有一处：裸 World 里没有 observer，`build_hero_face` 不会跑，
/// 所以手工把 `OfferBg` 补到卡面上——不补，两种实体在测试里就不长得一样。
#[test]
fn 货架每格恰好一个实体且空框带正面标记() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.insert_resource(shop_with(3));
    let row = world.spawn(ShopRow).id();
    world.run_system_once(sync_shop_entities).expect("首铺");

    // 让卡面的组件形状与生产一致（见上面"白盒的地方"）。
    for (slot, e) in row_slots(&world, row) {
        if world.get::<CardRoot>(e).is_some() {
            world.entity_mut(e).insert(OfferBg(slot));
        }
    }

    let slots = row_slots(&world, row);
    assert_eq!(
        slots.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
        vec![0, 1, 2],
        "每一格一个实体，按槽位排"
    );

    for (slot, e) in slots {
        if world.get::<CardRoot>(e).is_some() {
            assert!(
                world.get::<EmptyOfferSlot>(e).is_none(),
                "第 {slot} 格是牌，不该带空框标记——带了就会被 `slots` 查询认成空框"
            );
        } else {
            assert!(
                world.get::<EmptyOfferSlot>(e).is_some(),
                "第 {slot} 格是空框，必须带 `EmptyOfferSlot`。\
                 否则 `slots` 查询只能退回认 `OfferBg`，而那只会在卡面上认到牌自己\
                 （同一实体 despawn 两次，实机每局几十条 WARN）"
            );
        }
    }
}

// ── 消费者抽象：`PlayKind` + 三种请求 ────────────────────────────────
//
// 这一组钉的是 `docs/38 §2.3` 那条改动的两条契约：
//
// 1. **分派只有一处**：`Intents::poke` 只处理"没有落点"的牌（锦囊 / 效果），
//    布阵与装备返回 `false`，落点由调用方按输入形状决定。
// 2. **三种牌各有一个消费者**：开锦囊只写手牌，用效果牌只落账 + 清槽。
//    它们互不相识——加一种牌不会回到这两条系统里改 match。

/// 拨一下四种牌，看哪两种被"就地处理"了。
///
/// # 它为什么值得一条测试
///
/// `poke` 是点击、拖拽结束、自动局三条入口共用的**唯一分派点**。它一旦
/// 开始对布阵牌返回 `true`，双击与拖拽就会被一条"松手即出牌"的暗规则
/// 抢走落点——而症状是"拖到空格松手，牌却打到了随机格"。
#[test]
fn 拨一下只处理没有落点的两种牌() {
    #[derive(Resource, Default)]
    struct Seen {
        handled: Vec<bool>,
        opened: Vec<usize>,
        used: Vec<usize>,
    }

    fn poke_all(mut intents: Intents, mut seen: ResMut<Seen>) {
        for kind in [
            PlayKind::Deploy,
            PlayKind::Equip,
            PlayKind::Open,
            PlayKind::Use,
        ] {
            let handled = intents.poke(kind, 7);
            seen.handled.push(handled);
        }
    }

    fn record(
        mut open: MessageReader<OpenTrick>,
        mut used: MessageReader<UseEffect>,
        mut seen: ResMut<Seen>,
    ) {
        seen.opened.extend(open.read().map(|m| m.slot));
        seen.used.extend(used.read().map(|m| m.slot));
    }

    let mut app = App::new();
    app.init_resource::<Seen>()
        .add_message::<PlayRequest>()
        .add_message::<OpenTrick>()
        .add_message::<UseEffect>()
        .add_message::<EquipRequest>()
        .add_systems(Update, (poke_all, record).chain());
    app.update();

    let seen = app.world().resource::<Seen>();
    assert_eq!(
        seen.handled,
        vec![false, false, true, true],
        "只有锦囊与效果牌该被就地处理：布阵要落点、装备要对象。\
         这里若变成 [true, ..]，拖到空格松手会被一条「松手即出牌」的暗规则抢走落点"
    );
    assert_eq!(seen.opened, vec![7], "锦囊请求没发出去");
    assert_eq!(seen.used, vec![7], "效果牌请求没发出去");
}

/// 开一张锦囊：**同一格**换出一张效果牌，档位按打开这一刻的等级。
///
/// # 为什么断言"同一格"而不是"手牌多了一张"
///
/// 同格替换是这个机制的语义。换成"腾出一格再加一张"的话，玩家会看到
/// 手牌栏抖一下，而他要的东西没有出现在原处——这类改动不会让任何
/// 状态断言变红，只会让手感变差，所以必须钉住槽位。
#[test]
fn 开锦囊换出同格的效果牌() {
    let data = GameData::load().expect("测试要能读到 config 目录");
    let pilot = Pilot::from_config(&data.config);
    let mut app = App::new();
    app.insert_resource(data)
        .insert_resource(pilot)
        .insert_resource(Hand {
            slots: vec![Some(HandCard::Trick)],
        })
        .insert_resource(Rng::default())
        .insert_resource(Toast::default())
        .insert_resource(State::new(AppState::Ready))
        .add_message::<OpenTrick>()
        .add_systems(Update, resolve_open_trick);

    app.world_mut().write_message(OpenTrick { slot: 0 });
    app.update();

    let hand = app.world().resource::<Hand>();
    match hand.slots[0].as_ref() {
        Some(HandCard::Effect(e)) => {
            assert!(!e.id.is_empty(), "效果牌要带上配置 id，日志靠它归因");
        }
        other => panic!("第 0 格应该是一张效果牌，实际是 {other:?}"),
    }
}

/// 用一张效果牌：**先清账再结算**，账上加上了、牌离手了。
///
/// # 它同时钉住"只写视图"
///
/// 这条系统不再自己 despawn 卡面（`commands` / `cards` 两个参数已经删掉），
/// 实体的生死归 `sync_hand_entities`。所以这里的世界里根本没有卡面实体，
/// 它也必须正常工作——这正是"规则层不认识表现层"的意思。
#[test]
fn 用掉效果牌就落账并清槽() {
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
    let data = crate::data::GameData {
        config: c.clone(),
        rules,
        dir: tog_config::Config::default_dir(),
    };

    let forge = crate::forge::Forge::new(&data);
    let mut app = App::new();
    app.insert_resource(data)
        .insert_resource(Pilot::from_config(&c))
        .insert_resource(session)
        .insert_resource(forge)
        .insert_resource(crate::gear::GearPool::from_config(&c))
        .insert_resource(CardPool::for_test(Vec::new()))
        .insert_resource(Roster::empty(6))
        .insert_resource(Stamina {
            current: 3,
            max: 9,
            per_turn: 3,
            reroll_cost: 1,
        })
        .insert_resource(Hand {
            slots: vec![Some(HandCard::Effect(EffectCard {
                id: "test_stamina".to_string(),
                name: "试".to_string(),
                desc: "体力 +4".to_string(),
                kind: EffectKind::Stamina(4),
            }))],
        })
        .insert_resource(Rng::default())
        .insert_resource(Toast::default())
        .insert_resource(State::new(AppState::Ready))
        .add_message::<UseEffect>()
        .add_systems(Update, resolve_use_effect);

    app.world_mut().write_message(UseEffect { slot: 0 });
    app.update();

    assert!(
        app.world().resource::<Hand>().slots[0].is_none(),
        "打出即消耗：牌必须离手"
    );
    assert_eq!(
        app.world().resource::<Stamina>().current,
        7,
        "体力 +4 要真的落到账上（3 → 7）。这里若还是 3，说明 `poke` 发出了请求\
         但消费者没认出来——两条系统之间只靠消息类型对齐，没有任何一处共享状态"
    );
    assert!(
        app.world().resource::<Toast>().text.contains("体力"),
        "提示行要说明落了什么账，实际是 {:?}",
        app.world().resource::<Toast>().text
    );
}

#[test]
fn 三种提示各停各的时长且拒绝比普通久() {
    // 这条测试钉的是**一张表的顺序**，不是三个数字本身。
    // 顺序有意义：拒绝附带"接下来该怎么做"，玩家此刻正在疑惑，读得慢；
    // 觉醒是一局里最重的一次正反馈，要留到玩家看见。哪天有人把觉醒调到
    // 2.0 秒，它就不再是"庆祝"，只是又一条流水账——那种改动必须红。
    //
    // 数字本身住在 `config/ui.ron`，顺序由 `config_contract.rs`
    // 的 `提示时长按阅读负担递增` 守着。这里用的是**出厂默认值**
    // （`ToastCfg::default()`），与 `Toast::default()` 同一份——
    // 于是这条测试不依赖磁盘上的配置文件，改 RON 不会让它红。
    let cfg = ToastCfg::default();
    assert!(
        ToastKind::Refused.secs(&cfg) > ToastKind::Info.secs(&cfg),
        "拒绝提示必须比普通提示停得久"
    );
    assert!(
        ToastKind::Awake.secs(&cfg) > ToastKind::Refused.secs(&cfg),
        "觉醒提示必须停得最久"
    );
    assert_eq!(
        ToastKind::default(),
        ToastKind::Info,
        "缺省必须是普通态：`Toast::default()` 不该一出生就是警告色"
    );
}

#[test]
fn 三个入口各自写对分类与时长() {
    // `put` 一个入口同时写 kind 与 ttl，于是"分类是拒绝、时长是普通"这种
    // 半旧半新的一帧不可能出现。这里从三个入口各走一遍，钉住配对关系。
    let cfg = ToastCfg::default();
    let mut toast = Toast::default();
    assert_eq!(toast.ttl, 0.0, "刚出生的提示不该有心跳");

    toast.show("已购入");
    assert_eq!(toast.kind, ToastKind::Info);
    assert_eq!(toast.ttl, ToastKind::Info.secs(&cfg));

    toast.warn("手牌已满");
    assert_eq!(toast.kind, ToastKind::Refused);
    assert_eq!(toast.ttl, ToastKind::Refused.secs(&cfg));

    toast.awake("关胜 觉醒！");
    assert_eq!(toast.kind, ToastKind::Awake);
    assert_eq!(toast.ttl, ToastKind::Awake.secs(&cfg));
    // 上一态的两个 bool 换成枚举后，这里不存在"还是拒绝"这种残留：
    // kind 是单值，覆盖即清空。
}

#[test]
fn 配置里的时长真的落到了提示上() {
    // 上一条用的是出厂默认值，它证明不了"配置生效"——两个默认值相等，
    // 用代码里的常数和用 RON 里的数会得到同一个结果。这里给一份
    // **故意不同**的配置，确认 `from_config` 真的把数拷进去了。
    //
    // 这是"搬进配置"这件事唯一会被漏掉的环节：`ToastKind::secs` 改对了、
    // `ui.ron` 也读进来了，但 `deck.rs` 若仍写 `Toast::default()`，
    // 一切编译通过、测试全绿，而配置**没有生效**。
    let ui = UiFile {
        schema_version: 1,
        toast: ToastCfg {
            info: 1.0,
            refused: 1.5,
            awake: 2.0,
        },
    };
    let mut toast = Toast::from_config(&ui);
    toast.show("已购入");
    assert_eq!(toast.ttl, 1.0, "普通提示应读 ui.ron 的 info");
    toast.warn("手牌已满");
    assert_eq!(toast.ttl, 1.5, "拒绝提示应读 ui.ron 的 refused");
    toast.awake("关胜 觉醒！");
    assert_eq!(toast.ttl, 2.0, "觉醒提示应读 ui.ron 的 awake");
}

#[test]
fn 出售后同名卡重新可抽() {
    // 抽卡的过滤条件是 `held < cap`（`shop::HeroSource`）。
    // 用上限 2 模拟"已经抽到顶"：卖掉一张，牌堆里必须重新有空位。
    let mut shop = Shop::new(true, 3, 2, test_table(), 0x1234_5678);
    shop.set_held_for_test("武松", 2);
    assert_eq!(shop.held_of("武松"), 2);

    assert!(shop.return_to_pool("武松"), "买过一张就该退掉一张");
    assert_eq!(shop.held_of("武松"), 1);
    assert!(
        shop.held_of("武松") < 2,
        "退一张之后，商店必须能再刷出这尊神"
    );
}

#[test]
fn 出售没买过的牌不减成负数() {
    // 从没买过的牌不该因为一次出售而"多出一次机会"：
    // 那是玩家看不见、但会改变商店分布的偏差。
    let mut shop = Shop::new(true, 3, 2, test_table(), 0x1234_5678);
    shop.set_held_for_test("林冲", 0);

    assert!(!shop.return_to_pool("林冲"), "已经是 0 就不该再退");
    assert_eq!(shop.held_of("林冲"), 0);
    assert!(!shop.return_to_pool("从没买过"));
    assert_eq!(
        shop.held_of("从没买过"),
        0,
        "不存在的条目不该被创建（创建了就是凭空多一次抽取机会）"
    );
}

/// 种子的金值：重构记账结构时，这串数字**一个都不许变**。
///
/// 它守的不是"散列写得好不好"，而是"截图与录像可复现"这条约束——
/// 种子变一位，之前所有基线（止步点、血线、逐波 PV）量的就是另外一局。
/// 把 `turn` / `reroll_count` / `refills` 合成 `Ledger` 时，允许变的只有
/// "谁把参数递进来"，不是"算出什么"。
#[test]
fn 货架种子的金值不许变() {
    const RUN: u64 = 0x5EED_0C0F_FEE1_D00D;
    assert_eq!(shop_seed(RUN, 0, 0, 0), 0x1678_4E75_2E24_DC64, "开局上货");
    assert_eq!(
        shop_seed(RUN, 0, 0, 1),
        0xB433_E0A4_AA47_4EC7,
        "本局第一次补货"
    );
    assert_eq!(
        shop_seed(RUN, 0, 1, 0),
        0xAB48_9835_EB53_0036,
        "同一回合第二刷"
    );
    assert_eq!(
        shop_seed(RUN, 1, 0, 0),
        0x594D_3288_C0C6_4DCB,
        "第 2 回合上货"
    );
}

/// 商店的种子只认账本：三分量由 `Ledger` 一次交出，`Shop::seed` 是唯一拼装点。
///
/// 顺带钉住 `next_turn` 的两件事写在一句里这件事：推进要加一，**而且要清零**。
/// 上一版这两行分在 `round.rs`，漏掉后一行时症状是"新回合第一刷与上一回合
/// 最后一刷同一手"，看起来像"随机性不够"。
#[test]
fn 商店的种子只认账本() {
    const RUN: u64 = 0x5EED_0C0F_FEE1_D00D;
    let mut shop = Shop::new(true, 3, 3, test_table(), RUN);
    assert_eq!(shop.seed(0), shop_seed(RUN, 0, 0, 0), "开局");

    shop.next_turn();
    assert_eq!(shop.turn(), 1);
    assert_eq!(shop.rerolled(), 0, "推进回合必须清掉刷新计数");
    assert_eq!(shop.seed(0), shop_seed(RUN, 1, 0, 0), "换回合必须换种子");
}
