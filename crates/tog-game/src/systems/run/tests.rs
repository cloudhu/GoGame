//! 单局接线的护栏。
//!
//! 这里的每一条都守着"配置里写了、代码里没接"或"面板与实战两套口径"
//! 这两类洞——它们都不报错，只让玩家读到一句和实际不符的话。

use super::preview::counter_label;
use super::resonance::{resonance_counts, resonance_label};
use super::*;
use tog_config::Config;

use crate::board::{GodEntry, PantheonView, Roster};

fn config() -> Config {
    Config::load_dir(&Config::default_dir()).expect("配置应能加载")
}

/// 造一个"刚开一局"的 [`Session`]，供只关心回合号/经验闸门的测试用。
///
/// 不复用 `init_session`：它是 Bevy 系统，要 `Commands` 与整套资源。
/// 这里只要一个结构体，装配细节（波次、地图第一站）都不影响被测的那两个字段。
fn session_of(c: &Config) -> Session {
    let plan = c.full_run().expect("波次装配应成功");
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let run = crate::route::blank_run(&plan, c, &rules);
    let pools = &c.shop.pools;
    Session {
        run,
        plan,
        rank_levels: pools.rank_levels,
        merge_levels: pools.same_name_levels,
        merge_max: pools.same_name_max_stacks,
        awake_mult: pools.awake_pv_mult,
        pact_need: pools.pact_need,
        rallied: false,
        round_no: None,
        xp_round: 0,
        reversal_levels: 0,
        reversal_done: None,
    }
}

/// 同一回合只发一次经验：重打期间冻结，推进过最远点才恢复。
///
/// 这条钉的是"输 → 重打 → 再赢"不能刷经验。它不是假想漏洞：
/// 实机日志里出现过同一回合号连续两次 +1，才加的这道闸。
#[test]
fn 回合经验只发一次且重打期间冻结() {
    let c = config();
    let mut s = session_of(&c);

    // 还没打过任何一波：没有回合号可领。
    assert_eq!(s.claim_round(), None, "开局不该发经验");
    assert_eq!(s.xp_round, 0);

    // 打完第 1 波，推进到第 2 回合。
    s.round_no = Some(2);
    assert_eq!(s.claim_round(), Some(2), "第一次推进照常发");
    assert_eq!(s.claim_round(), None, "同一回合号不许领第二次");

    // 打完第 2 波推进到第 3 回合。
    s.round_no = Some(3);
    assert_eq!(s.claim_round(), Some(3));

    // 输掉第 3 波：`settle_battle` 写 `None`，不领。
    s.round_no = None;
    assert_eq!(s.claim_round(), None, "重打那一场不发");

    // 重打赢了，又回到第 4 回合？不——重打的是同一波，推进后仍是 4。
    // 这里造的是"赢回上一次已领过的回合号"，必须被挡住。
    s.round_no = Some(3);
    assert_eq!(s.claim_round(), None, "回头重打已领过的回合不许再发");

    // 真推进过最远点才恢复。
    s.round_no = Some(4);
    assert_eq!(s.claim_round(), Some(4), "推进过最远点之后恢复发放");
    assert_eq!(s.xp_round, 4);
}

/// 造一尊用于测试的单位。等级会在 `apply_levels` 里被覆盖，这里填 1 即可。
fn god(name: &str, row: u8, col: u8) -> GodEntry {
    let mut g = god_of(name, "Metal", row, col);
    g.id = 0;
    g
}

/// 同 [`god`]，但指定**行**——羁绊判的是行，夹具必须能造出"同一行三尊"。
///
/// 颜色取 `crate::board::pantheon_color`，不在这里另抄一份：
/// 抄一份的后果是相克/羁绊测试与卡面配色各说各话，而两边都不会报错。
fn god_of(name: &str, element: &str, row: u8, col: u8) -> GodEntry {
    let cn = match element {
        "Wood" => "木",
        "Water" => "水",
        "Fire" => "火",
        "Earth" => "土",
        _ => "金",
    };
    let color = crate::board::pantheon_color(element);
    GodEntry {
        id: 0,
        name: name.to_string(),
        pantheon: PantheonView {
            id: element.to_string(),
            name: cn.to_string(),
            color,
            is_neutral: false,
        },
        proto: tog_config::combat::ProtoKeyCfg::Warrior,
        level: 1,
        merges: 0,
        awake: false,
        rank: 1,
        art: tog_core::Art::Cleave,
        row,
        col,
        is_core: false,
    }
}

/// 造一尊中立「江湖客」。
///
/// 走的是**真配置的开关**（`pantheon.is_neutral = true`），
/// 不是"随便给个 element 再假装它是中立"：
/// 后者测不到 `element_of` 返回 `None` 那条路径，
/// 而"中立不吃相克"恰恰完全依赖那一条。
fn guest_of(name: &str, row: u8, col: u8) -> GodEntry {
    let mut g = god_of(name, "Neutral", row, col);
    g.pantheon.is_neutral = true;
    g
}

/// 中立「江湖客」：不凑羁绊、不推进档位。
///
/// # 这三条机制为什么必须分开测
///
/// 设计上中立同时满足"不计入"与"吃最高档"，这两句听起来像同一件事，
/// 实现却是两段代码（`resonance_counts` 过滤 / `god_pv` 取 max）。
/// 只测其中一段，另一段可以整段删掉而不红——而删掉任意一段的后果都是
/// 骨架塌掉：删过滤 → 8 张中立能凑满羁绊；删 max → 中立在中后期是白板。
#[test]
fn 中立不凑羁绊也不推进档位() {
    let c = config();
    let t1 = c.factions.resonance.tiers[0].pct;

    // ① 三尊中立：不该存在任何"行"。
    // 若 `resonance_counts` 没过滤，这里会得到一个 key 为 Neutral 的条目，
    // 而面板会写出 `Neutral×3 +6%`——一个玩家永远无法理解的行名。
    let mut all_guest = Roster::empty(6);
    all_guest.deploy(guest_of("晁盖", 0, 2));
    all_guest.deploy(guest_of("王伦", 0, 3));
    all_guest.deploy(guest_of("洪教头", 0, 4));
    assert!(
        resonance_counts(&all_guest).is_empty(),
        "三尊中立凑出了一个不存在的行：{:?}",
        resonance_counts(&all_guest)
    );
    assert_eq!(
        resonance_label(&all_guest, &c),
        "",
        "中立不该出现在羁绊行里"
    );

    // ② 三金 + 三中立：金仍是 ×3。
    // 这一条挡的是"中立计了数但面板没显示"的中间态：
    // 那会让金悄悄变成 6 尊（越过第二档门槛 5），而 HUD 写着 ×3。
    let mut mixed = Roster::empty(6);
    mixed.deploy(god_of("关胜", "Metal", 0, 2));
    mixed.deploy(god_of("秦明", "Metal", 0, 3));
    mixed.deploy(god_of("张清", "Metal", 1, 3));
    mixed.deploy(guest_of("晁盖", 0, 4));
    mixed.deploy(guest_of("王伦", 0, 5));
    mixed.deploy(guest_of("洪教头", 1, 5));
    assert_eq!(
        resonance_label(&mixed, &c),
        format!("羁绊 金×3 +{:.0}%", t1 * 100.0),
        "中立把金的尊数推高了——五行的『凑同行』被绕开"
    );
}

/// 中立「借势」：按**全场最高一行**吃加成，自己不计入。
///
/// 三个档位各测一次，因为三段分支都要能被单独证红：
///   3 尊（第一档）→ 与金同酬；一行都不到 3 → 白板；5 尊（第二档）→ 跟到 12%。
#[test]
fn 中立借势吃全场最高一档() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");

    // ① 3 金 + 1 木（无羁绊的木，作对照）
    let mut a = Roster::empty(6);
    a.deploy(god_of("关胜", "Metal", 0, 2));
    a.deploy(god_of("秦明", "Metal", 0, 3));
    a.deploy(god_of("张清", "Metal", 1, 3));
    a.deploy(god_of("吴用", "Wood", 0, 4));
    let pv_a = god_pv(&a, &rules, &c);

    // ② 3 金 + 1 客：客应与金那三尊同酬
    let mut b = Roster::empty(6);
    b.deploy(god_of("关胜", "Metal", 0, 2));
    b.deploy(god_of("秦明", "Metal", 0, 3));
    b.deploy(god_of("张清", "Metal", 1, 3));
    b.deploy(guest_of("晁盖", 0, 4));
    let pv_b = god_pv(&b, &rules, &c);

    assert!(
        (pv_b[3] - pv_a[0]).abs() < 1e-3,
        "客没借到第一档：{:.2} vs 金行的 {:.2}",
        pv_b[3],
        pv_a[0]
    );
    // 证红用：若客完全不吃羁绊，它会与①里的木一样弱（pv_b[3] == pv_a[3]）。
    assert!(
        pv_b[3] > pv_a[3] + 1e-3,
        "借势没生效：客 {:.2} 与一个不相干的行 {:.2} 同酬",
        pv_b[3],
        pv_a[3]
    );

    // ③ 一行都不够 3 尊 → 客是白板（与不相干的行同酬）。
    // 这是它的代价，也是"江湖客必须投靠山寨"：全中立阵容集体退化成白板。
    let mut d = Roster::empty(6);
    d.deploy(god_of("关胜", "Metal", 0, 2));
    d.deploy(god_of("秦明", "Metal", 0, 3));
    d.deploy(god_of("宋江", "Water", 0, 4));
    d.deploy(guest_of("晁盖", 0, 5));
    let pv_d = god_pv(&d, &rules, &c);
    assert!(
        (pv_d[2] - pv_d[3]).abs() < 1e-3,
        "场上无羁绊时客应为白板：{:.2} vs 水行 {:.2}",
        pv_d[3],
        pv_d[2]
    );

    // ④ 5 金（第二档 +12%）→ 客也跟到 12%。
    // 只测第一档的话，"取 max"写成"恒定 3 档"或"恒定 0 档"都能过。
    let mut e = Roster::empty(6);
    e.deploy(god_of("关胜", "Metal", 0, 2));
    e.deploy(god_of("秦明", "Metal", 0, 3));
    e.deploy(god_of("张清", "Metal", 1, 3));
    e.deploy(god_of("徐宁", "Metal", 1, 4));
    e.deploy(god_of("董平", "Metal", 2, 4));
    e.deploy(guest_of("晁盖", 0, 5));
    let pv_e = god_pv(&e, &rules, &c);
    assert!(
        (pv_e[5] - pv_e[0]).abs() < 1e-3,
        "客没跟到第二档：{:.2} vs 金行的 {:.2}",
        pv_e[5],
        pv_e[0]
    );
}

/// 中立「不吃相克」：`element_of` 必须返回 `None`。
///
/// 只测 `element_of` 还不够——它返回 `None` 之后，消费端有没有正确跳过
/// 是另一件事。所以这里同时走一遍 `counter_label`：
/// 一个全中立的阵容，面对任何敌人都不该出现相克提示。
#[test]
fn 中立不参与相克() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    assert_eq!(
        c.factions.element_of("Neutral"),
        None,
        "中立行不该有五行——有了就会同时吃 +15% 和 -10%"
    );

    let mut only_guest = Roster::empty(6);
    only_guest.deploy(guest_of("晁盖", 0, 2));
    only_guest.deploy(guest_of("史文恭", 0, 3));
    // 火克金：若中立被当成金（它的 `element` 占位就是 Metal），
    // 这里会写出「相克 金-10%」——于是玩家看到一条他无法归因的减益。
    assert_eq!(
        counter_label(&only_guest, Some(tog_core::Element::Fire), &c, &rules),
        "",
        "中立出现在了相克提示里"
    );
}

/// 上阵等级必须含上香火加成——否则"看到的"和"打出去的"不是同一个数。
///
/// 这条守的是一个真的犯过的错：`init_session` 建完局没有把等级写进阵容，
/// 于是那一场用的是 `Roster` 里的起步等级，而 HUD 写着香火折算的等级。
/// 起手香火归零之后两者都是 0，但第 2 波会原样复现：
/// 结算把加成抬到 +2，新上阵的人却还拿 0。
#[test]
fn 上阵等级等于香火折算的全队等级() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let plan = c.run_plan(1).expect("幕一应能装配");
    let mut run = build_run(&plan, &rules);
    let start = run.level();
    assert_eq!(start, 0, "起手香火为 0：加成从 0 起算");

    // 赢一波：香火进来，全队等级被抬起来——这是"起手不白送等级"之后
    // 唯一的成长来源，所以它必须真的动。
    run.settle(true);
    assert!(run.level() > start, "赢一波之后全队等级应当上涨");

    let session = Session {
        run,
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
    let mut roster = Roster::empty(6);
    roster.deploy(god("关胜", 0, 2));
    roster.deploy(god("宋江", 0, 4));
    apply_levels(&mut roster, &session, &rules);
    let expect = session.run.level() + c.shop.pools.rank_levels;
    for g in roster.gods() {
        assert_eq!(g.level, expect, "{} 的等级没跟上香火加成加自身底子", g.name);
    }
    // 新上阵的人走的是 `deploy_ctx`：必须是**当前**全队等级，
    // 而不是建局那一刻的快照——那正是上面那个错的老形态。
    assert_eq!(
        session.deploy_ctx().faith_bonus,
        session.run.level(),
        "出牌用的是当前香火加成，个人底子由牌自己算"
    );
}

/// 同名卡的额外等级叠在香火等级之上，且不越上限。
#[test]
fn 同名卡等级叠在香火等级之上() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let plan = c.run_plan(1).expect("幕一应能装配");
    let step = c.shop.pools.same_name_levels;
    let session = Session {
        run: build_run(&plan, &rules),
        plan,
        rank_levels: c.shop.pools.rank_levels,
        merge_levels: step,
        merge_max: c.shop.pools.same_name_max_stacks,
        awake_mult: c.shop.pools.awake_pv_mult,
        pact_need: 3,
        rallied: false,
        round_no: None,
        xp_round: 0,
        reversal_levels: 0,
        reversal_done: None,
    };
    let base = session.run.level();

    // 进度走账本：`GodEntry::merges` 只是镜像，`apply_levels` 会用账本覆盖它。
    // 直接写镜像的测试会假通过——它验证的是"我写进去的值还在"，不是规则。
    // 直接造三尊，不走 `from_config`：起手是空棋盘（那是有意的），
    // 而这条测的是"等级怎么算"，需要一个有多尊、可比的阵容。
    let mut roster = Roster::empty(6);
    roster.deploy(god("关胜", 0, 2));
    roster.deploy(god("宋江", 0, 4));
    roster.deploy(god("呼延灼", 1, 3));
    let max = session.merge_max;
    for _ in 0..2 {
        roster
            .book
            .record_copy(Roster::merge_key(&roster.gods()[0]), max);
    }
    // 4 张 = 1 本体 + 3 次合成 = 觉醒点。
    for _ in 0..4 {
        roster
            .book
            .record_copy(Roster::merge_key(&roster.gods()[1]), max);
    }
    apply_levels(&mut roster, &session, &rules);
    // 三尊都是 1 阶：个人底子相同，差距只来自合成
    let own = c.shop.pools.rank_levels;
    assert_eq!(roster.gods()[0].level, base + own + step);
    assert_eq!(roster.gods()[1].level, base + own + 3 * step);
    assert_eq!(roster.gods()[2].level, base + own, "没叠卡的不该跟着涨");
    assert!(!roster.gods()[0].awake, "2 次合成还没到觉醒点");
    assert!(roster.gods()[1].awake, "3 次合成应当觉醒");

    // 顶到等级上限时钳住，不溢出。
    roster.book.clear();
    let top = roster.gods()[0].id;
    roster.set_level(top, rules.level.range().max);
    apply_levels(&mut roster, &session, &rules);
    assert!(roster.gods()[0].level <= rules.level.range().max);
}

/// 三档判定的阈值必须与 `tools/sim` 的实测对齐。
///
/// 这条测试的价值不在"再算一遍除法"，而在**把 1.15 / 0.85 这两个数
/// 钉在代码里**：它们是从九波实测反推出来的，改一个就得重跑量具，
/// 而不是"觉得太严了顺手调松"。
#[test]
fn 敌情三档的阈值与实测对齐() {
    assert_eq!(Verdict::of(300.0, 218.0), Verdict::Edge, "1.38 倍 = 优势");
    assert_eq!(
        Verdict::of(115.0, 100.0),
        Verdict::Edge,
        "1.15 是优势的下沿（含）"
    );
    assert_eq!(Verdict::of(114.0, 100.0), Verdict::Even);
    assert_eq!(Verdict::of(100.0, 100.0), Verdict::Even);
    assert_eq!(Verdict::of(85.0, 100.0), Verdict::Even, "0.85 倍是苦战下沿");
    assert_eq!(Verdict::of(84.0, 100.0), Verdict::Thin);
    // 敌人为 0 不能除以 0：NaN 在两次比较里都是 false，会静默落到"劣势"。
    assert_eq!(Verdict::of(100.0, 0.0), Verdict::Edge);
}

/// 同一行三尊 → 这三人各 +6%，总战力正好是"四行各一尊"的对应倍数。
///
/// # 这条测试守的是"羁绊真的进了战力"
///
/// 羁绊是这一版唯一一条**玩家看得见、但配置里只有三个数**的规则。
/// 它有三个可能失效且都不报错的形态：
/// ① 只写在 `factions.ron` 里，没人读（`flame` 那个洞的老形态）；
/// ② 读了，但只进了面板 `team_pv`，开战装配没进——面板说 +6%，打起来没有；
/// ③ 反过来：装配进了，面板没进。
/// 这条断言同时钉住 ① 和 ②（它直接比 `god_pv` 的和），
/// 面板与装配共用同一个函数则钉住 ③。
///
/// # 与旧版（两尊成共鸣）的差别不只是数字
///
/// 门槛从 2 抬到 3 之后，"两尊"不再有任何效果，而**六尊同行只有 +12%**——
/// 第三档要 7 尊，人口上限是 6，够不到。这两件事都是设计，不是漏配，
/// 所以下面各有一条断言把它们钉在代码里；哪天有人把第三档的门槛改成 6、
/// 或者把人口上限改成 7，这里会红。
#[test]
fn 同一行三尊吃到羁绊() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let t1 = c.factions.resonance.tiers[0].pct;
    let t2 = c.factions.resonance.tiers[1].pct;
    let t3 = c.factions.resonance.tiers[2].pct;
    // 第三档的存在感只在这两行断言里——它在本轮**够不到**，所以没有别的地方
    // 会用到 `t3`。不写这两行的话，它就是一个"配置里有、代码里没人读"的数，
    // 而那正是 `flame` 那个洞的老形态。
    assert_eq!(
        c.factions.resonance.tiers[2].count, 7,
        "第三档门槛是 7 尊；人口上限 6，本轮结构性不可达（docs/19 §7 U6）"
    );
    assert!(t3 > t2 && t2 > t1, "三档必须严格递增");

    // 基线：四行各一尊，谁都不成羁绊。
    let mut mixed = Roster::empty(6);
    mixed.deploy(god_of("关胜", "Metal", 0, 2));
    mixed.deploy(god_of("吴用", "Wood", 0, 3));
    mixed.deploy(god_of("宋江", "Water", 0, 4));
    mixed.deploy(god_of("李逵", "Fire", 0, 5));
    let base = team_pv(&mixed, &rules, &c);
    assert_eq!(resonance_label(&mixed, &c), "", "四行各一尊不该有羁绊");

    // 两尊金：门槛是 3，所以**什么都不该发生**。
    // 这一条单独立出来，是因为旧版门槛是 2；门槛改了而测试没改，
    // 会表现为"明明没凑够却涨了"，而那比不涨更难发现。
    let mut pair = Roster::empty(6);
    pair.deploy(god_of("关胜", "Metal", 0, 2));
    pair.deploy(god_of("秦明", "Metal", 0, 3));
    pair.deploy(god_of("吴用", "Wood", 0, 4));
    assert_eq!(resonance_label(&pair, &c), "", "两尊金还没到第一档");

    // 三尊金 + 一尊木：金那三尊各 ×(1+t1)。
    let mut stacked = Roster::empty(6);
    stacked.deploy(god_of("关胜", "Metal", 0, 2));
    stacked.deploy(god_of("秦明", "Metal", 0, 3));
    stacked.deploy(god_of("张清", "Metal", 1, 3));
    stacked.deploy(god_of("吴用", "Wood", 0, 4));
    let pvs = god_pv(&stacked, &rules, &c);
    let expect = base / 4.0; // 四尊同级、同余量时每人一份
    for (i, pv) in pvs.iter().enumerate().take(3) {
        assert!(
            (pv - expect * (1.0 + t1)).abs() < 1e-3,
            "第 {i} 尊金没吃到第一档：{pv} vs {}",
            expect * (1.0 + t1)
        );
    }
    assert!((pvs[3] - expect).abs() < 1e-3, "不同行的那一尊不涨");
    // 总和 = 基线 × (3×(1+t1) + 1) / 4
    let ratio = (3.0 * (1.0 + t1) + 1.0) / 4.0;
    assert!(
        (team_pv(&stacked, &rules, &c) - base * ratio).abs() < 1e-2,
        "羁绊没有进战力：{:.1} vs {:.1}",
        team_pv(&stacked, &rules, &c),
        base * ratio
    );
    assert_eq!(
        resonance_label(&stacked, &c),
        format!("羁绊 金×3 +{:.0}%", t1 * 100.0)
    );

    // 五尊金：跳到第二档，且**不是**两档相加。
    // 相加在这里是最容易写出来的错（把 `count>=threshold` 的倍率全乘一遍），
    // 而且它只在"刚好跨两档"时露头，平时的三尊档完全看不出来。
    //
    // 基线换成**同样 6 人**的阵容：`god_pv` 按人数摊，5 尊和 6 尊的
    // 个人战力不是同一个基数，拿 4 人的 `expect` 直接比会得到一个
    // 看起来像"第二档没生效"的假红（0.747 倍）。
    let mut mixed6 = Roster::empty(6);
    mixed6.deploy(god_of("关胜", "Metal", 0, 2));
    mixed6.deploy(god_of("秦明", "Metal", 0, 3));
    mixed6.deploy(god_of("吴用", "Wood", 0, 4));
    mixed6.deploy(god_of("宋江", "Water", 1, 2));
    mixed6.deploy(god_of("李逵", "Fire", 1, 3));
    mixed6.deploy(god_of("呼延灼", "Earth", 1, 4));
    let per6 = team_pv(&mixed6, &rules, &c) / 6.0;
    // 两尊金还没到门槛，所以 6 人基线的每人份就是纯净的基数。
    assert_eq!(resonance_label(&mixed6, &c), "", "两尊金不该成羁绊");

    let mut five = Roster::empty(6);
    for (i, n) in ["关胜", "秦明", "张清", "朱仝", "鲁智深"]
        .iter()
        .enumerate()
    {
        five.deploy(god_of(n, "Metal", u8::try_from(i).unwrap_or(0), 2));
    }
    five.deploy(god_of("吴用", "Wood", 1, 4));
    let p5 = god_pv(&five, &rules, &c);
    assert!(
        (p5[0] - per6 * (1.0 + t2)).abs() < 1e-3,
        "五尊金应当只有第二档 +{:.0}%，实际 ×{:.3}",
        t2 * 100.0,
        p5[0] / per6
    );
    assert!(
        p5[0] < per6 * (1.0 + t1 + t2),
        "两档相乘了：第二档是绝对值，不是在第一档之上再加一档"
    );

    // 六尊金（人口上限）：仍然只有 +12%——第三档要 7 尊，够不到。
    //
    // 这条断言的作用不是"验数值"，是**把不可达写进代码**。
    // 不写的话，`tier3` 就是一个只有配置文件里存在、永远不生效的数，
    // 而"配置里有、实机没有"正是这一版被反复咬的那类洞。
    let mut six = Roster::empty(6);
    for (i, n) in ["关胜", "秦明", "张清", "朱仝", "鲁智深", "武松"]
        .iter()
        .enumerate()
    {
        six.deploy(god_of(n, "Metal", u8::try_from(i).unwrap_or(0), 2));
    }
    let p6 = god_pv(&six, &rules, &c);
    assert!(
        (p6[0] - per6 * (1.0 + t2)).abs() < 1e-3,
        "六尊金应当停在第二档 +{:.0}%，实际 ×{:.3}",
        t2 * 100.0,
        p6[0] / per6
    );
}

/// 相克提示只列已上阵的行，且方向不能反。
///
/// # 为什么方向最容易写反
///
/// 五行里有两条关系同时成立且**指向相反**：木克土（木打土 +15%）、
/// 土克水（水打土 −10%）。同一条 `beats()` 一条边，
/// 站在"我是木"和"我是水"两侧读出来的结论完全相反。
/// 写反了不会 panic、不会报错，只会在面板上给玩家一个恰好错的建议——
/// 这是最难被发现的一类错，因为面板本身"看起来是对的"。
#[test]
fn 相克提示按我方行分方向() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");

    // 第 5 房（幕一 BOSS）五行是土。
    let enemy = c.enemies.room_element(5).expect("第 5 房应有五行");
    assert_eq!(enemy, tog_core::Element::Earth);

    // 木克土 → 木行 +15%；土克水 → 水行 −10%；金与土互不相克 → 不出现。
    let mut roster = Roster::empty(6);
    roster.deploy(god_of("吴用", "Wood", 0, 2));
    roster.deploy(god_of("宋江", "Water", 0, 3));
    roster.deploy(god_of("关胜", "Metal", 0, 4));
    assert_eq!(
        counter_label(&roster, Some(enemy), &c, &rules),
        "相克 木+15% 水-10%"
    );

    // 整行只写一次：三尊金也只写"金"，不是"金金金"。
    let mut three = Roster::empty(6);
    for (i, n) in ["关胜", "秦明", "张清"].iter().enumerate() {
        three.deploy(god_of(n, "Metal", u8::try_from(i).unwrap_or(0), 2));
    }
    assert_eq!(
        counter_label(&three, Some(enemy), &c, &rules),
        "",
        "金与土互不相克：这一格必须是空串，让调用方整行不显示"
    );

    // 敌人无五行：整行不显示，而不是"相克 全部 0%"。
    assert_eq!(counter_label(&three, None, &c, &rules), "");
}

/// 空阵容的战力是 0，判定必须是劣势——空盘上去就是输，没必要说得好听。
#[test]
fn 空阵容的战力为零() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let roster = Roster::empty(3);
    assert_eq!(team_pv(&roster, &rules, &c), 0.0);
    assert_eq!(Verdict::of(0.0, 100.0), Verdict::Thin);
}

/// 敌方等级必须跟着**整队战力**走，不能被夹成 Lv1。
///
/// 这条钉的是 2026-12-08 用户报的「Lv1 弓手打赢我 Lv18」：
/// 旧口径按「单兵战力 ÷ 基准攻击」反查，110 那一队算出 0.37，
/// 低于 1.0 一律夹成 Lv1；而棋手打出一张装备牌之后整队涨到 162，
/// 卡面还是 Lv1。输赢与数字完全反向，玩家只能判定"数值坏了"。
#[test]
fn 敌方等级跟着整队战力走而不是被夹成一级() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");

    assert_eq!(
        level_of_team_pv(110.0, &rules, &c),
        1,
        "110 就是起手那一队的水平，写 Lv1 是对的"
    );
    let grown = level_of_team_pv(162.0, &rules, &c);
    assert!(
        grown > 1,
        "162 比 110 强 47%，等级不能还是 Lv1（实得 Lv{grown}）"
    );

    // 单调：战力涨了，等级不能跌。
    let mut last = 0;
    for pv in [80.0f32, 110.0, 137.0, 162.0, 228.0, 347.0, 644.0, 1937.0] {
        let lv = level_of_team_pv(pv, &rules, &c);
        assert!(
            lv >= last,
            "战力涨了等级反而跌：{pv} → Lv{lv}，上一个 Lv{last}"
        );
        last = lv;
    }
}

/// 反查是 `team_pv` 的逆函数：按某个等级造出一队战力，反查必须回到那一级。
#[test]
fn 等级与整队战力互逆() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let anchor = rules.base_stats.atk * c.enemies.curve.player_headroom as f32;
    for lv in [1u16, 2, 18, 100, 300, 999] {
        let pv = anchor * rules.level.mult(lv);
        let got = level_of_team_pv(pv, &rules, &c);
        // 允许差一级：`anchor × m / anchor` 在浮点下可能比 `m` 小一个 ulp，
        // 而 `level_for_mult` 取的是"第一个 ≥ mult 的格子"，一个 ulp 就掉一级。
        // 这里要钉的不是浮点精度，是"不要偏出几十级"——旧口径偏了 30 级。
        assert!(
            got <= lv && got + 1 >= lv,
            "Lv{lv} 的整队战力反查偏了：实得 Lv{got}"
        );
    }
}

// ════════════════════════════════════════════════════════════
// 倒转链（对标「三分倒转」）
// ════════════════════════════════════════════════════════════

/// 土、金、木三行各自就位。
///
/// # 这条钉的是"绑词条"这件事真的成立
///
/// `reversal.ron` 里写的是四个**词条 id**，而将身上带什么词条由
/// `native_tag`（按 `mult_axis` 命中）决定。两者对不上时，
/// 链永远接不上——不会报错，只是"凑齐三行一级都不涨"。
///
/// 更具体地说：`offering`（供奉）与 `reincarnation`（轮转）名字最贴这套机制，
/// 但它们不是任何一行的本命，**永远不会出现在将身上**。
/// 这条测试就是用来接住"有人凭名字挑词条"这个错误的。
#[test]
fn 土金木三行各就各位() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let mut roster = Roster::empty(6);
    // 土 → 礼序 → 引擎；金 → 显圣 → 登场；木 → 丰饶 → 观察者。
    roster.deploy(god_of("呼延灼", "Earth", 0, 0));
    roster.deploy(god_of("关胜", "Metal", 0, 2));
    roster.deploy(god_of("吴用", "Wood", 0, 4));

    let units = reversal::chain_units(&roster, &rules, &c);
    assert_eq!(units.len(), 3, "三尊都该折出来");
    assert_eq!(
        units.iter().filter(|u| u.roles.engine).count(),
        1,
        "引擎应当且只有土行那一尊"
    );
    assert_eq!(
        units.iter().filter(|u| u.roles.epiphany).count(),
        1,
        "登场应当且只有金行那一尊"
    );
    assert_eq!(
        units.iter().filter(|u| u.roles.amplifier).count(),
        1,
        "观察者应当且只有木行那一尊"
    );
    assert_eq!(
        units.iter().filter(|u| u.roles.detonator).count(),
        0,
        "水行没上阵，引爆位不该有人"
    );
}

/// 倒转攒下的等级叠在"香火 + 个人"之上。
///
/// 等级是派生量（`faith + own`），倒转是**第三条线**。
/// 这条测试守的是"记了但没用"——`reversal_levels` 涨了而 `apply_levels`
/// 不认它，症状是日志写着"全队 +6 级"而面板一级没动。
#[test]
fn 倒转等级叠在香火与个人等级之上() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let plan = c.run_plan(1).expect("幕一应能装配");
    let bonus = 7u16;
    let session = Session {
        run: build_run(&plan, &rules),
        plan,
        rank_levels: c.shop.pools.rank_levels,
        merge_levels: c.shop.pools.same_name_levels,
        merge_max: c.shop.pools.same_name_max_stacks,
        awake_mult: c.shop.pools.awake_pv_mult,
        pact_need: 3,
        rallied: false,
        round_no: None,
        xp_round: 0,
        reversal_levels: bonus,
        reversal_done: None,
    };
    let mut roster = Roster::empty(6);
    roster.deploy(god("关胜", 0, 2));
    apply_levels(&mut roster, &session, &rules);
    // 夹具的 rank 是 1，所以 own = 1 × rank_levels。
    let expect = session.run.level() + c.shop.pools.rank_levels + bonus;
    for g in roster.gods() {
        assert_eq!(g.level, expect, "倒转攒下的 {bonus} 级没进等级");
    }
}

/// 同一波只认领一次倒转，推进到下一波才能再认领。
///
/// # 这条钉的是"输一次白涨一次级"
///
/// 倒转挂在 `OnExit(Ready)`。输一波退回本房重打，"回整备 → 再点开战"
/// 同样会离开 `Ready`。没有这道闸，故意输就能无限刷级——
/// 而它的症状只是"某些局升级特别快"，归因不到任何一处。
#[test]
fn 同一波只认领一次倒转() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let plan = c.run_plan(1).expect("幕一应能装配");
    let mut session = Session {
        run: build_run(&plan, &rules),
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
    assert!(session.claim_reversal(), "第一次应当认领成功");
    assert!(!session.claim_reversal(), "同一波不该认领第二次");

    let first = session.run.wave_no();
    session.run.settle(true);
    assert_ne!(session.run.wave_no(), first, "赢一波应当推进波次");
    assert!(session.claim_reversal(), "新的一波应当能再认领");
}

/// 土、金、木三行凑齐 → 真的滚起 6 级，且同一波不重复。
///
/// # 这条是端到端的
///
/// 它走的是 [`reversal::settle`]——认领、折角色、跑链、写回，四步全在。
/// 上面那条 `土金木三行各就各位` 只验到"角色折对了"，
/// 这条验的是"折对之后真的涨了、涨的级真的进了等级表"。
///
/// 三个数一起钉：2 跳（`engine_count`）× (2 级登场 + 1 级观察者) = 6。
/// 任何一个数被改动，这条都会红——这正是它存在的意义：
/// 这套机制的强度只有三个旋钮，而它们都在 `reversal.ron` 里。
#[test]
fn 土金木凑齐就滚六级且不重复() {
    let data = crate::data::GameData::load().expect("配置应能加载");
    let c = &data.config;
    let plan = c.run_plan(1).expect("幕一应能装配");
    let mut session = Session {
        run: build_run(&plan, &data.rules),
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
    let mut roster = Roster::empty(6);
    roster.deploy(god_of("呼延灼", "Earth", 0, 0));
    roster.deploy(god_of("关胜", "Metal", 0, 2));
    roster.deploy(god_of("吴用", "Wood", 0, 4));

    let gained = reversal::settle(&mut session, &roster, &data);
    let cfg = &c.reversal;
    let expect = u16::from(cfg.engine_count) * (cfg.epiphany_levels + cfg.amplifier_levels);
    assert_eq!(gained, expect, "三行凑齐应当滚满一整轮");
    assert_eq!(session.reversal_levels, expect);

    // 同一波再来一次：认领失败，一级都不该涨。
    let again = reversal::settle(&mut session, &roster, &data);
    assert_eq!(again, 0, "同一波不该重复结算");
    assert_eq!(session.reversal_levels, expect, "累计量也不该变");

    // 攒下的级数必须真的进等级表，否则日志写着涨了、面板一级没动。
    let before = roster.gods()[0].level;
    apply_levels(&mut roster, &session, &data.rules);
    assert!(
        roster.gods()[0].level >= before + expect,
        "倒转的 {expect} 级没进等级：{} → {}",
        before,
        roster.gods()[0].level
    );
}
