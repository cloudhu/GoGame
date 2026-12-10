//! 配置契约测试。
//!
//! 这些断言读的是**仓库里真实的 `config/*.ron`**，不是夹具。
//! 目的：让"文档说的数"和"程序用的数"只有一份。
//!
//! `tools/verify_config.py` 仍在（给不装 Rust 的策划用），但它是另一份实现——
//! 两份实现同时挂掉的概率远低于一份实现悄悄漂移，所以保留而不是取代。

use tog_config::Config;

fn config() -> Config {
    let dir = Config::default_dir();
    Config::load_dir(&dir).unwrap_or_else(|e| panic!("加载 {} 失败：{e}", dir.display()))
}

#[test]
fn 全部配置文件都能加载() {
    let c = config();
    assert_eq!(c.grades.schema_version, 1);
    // v2：新增 prototypes（六原型向量 + 伤害类型）。旧配置读不进新代码，
    // 因为 prototypes 是必填字段——这是刻意的破坏性变更，见 docs/17 §3。
    assert_eq!(c.combat.schema_version, 2);
    assert_eq!(c.enemies.schema_version, 1);
    assert_eq!(c.rooms.schema_version, 1);
    // v2：删 prep_point、CurrencyCfg 加 is_wallet、StaminaCfg 加
    // xp_cost/xp_per_buy/inject_cap —— 旧配置读不进新代码，属破坏性变更。
    assert_eq!(c.economy.schema_version, 2);
    // v2：GearCfg 从 `stat + t1` 换成 `target_proto + mods[]`，pv_t1 变成
    // 需要逐件对账的声明。旧配置读不进新代码（缺 target_proto / mods）。
    // v3：白值百分比化 + 条件结构化（删 effect/effect2 两个字符串）。
    // v4：`slots` 补 `per_team`——文档里到处写"一局三件"，但结构里只有 per_god，
    //     照着它实现会得到"六神各三件 = 18 个位置"，取舍与量具同时失效。
    assert_eq!(c.equipment.schema_version, 5);
    // v3（S1，2026-12-02）：8 神系 × 4 神 → 5 行 × 6 将；`element` 必填；
    //     `resonance` 从单档 {threshold,pct} 换成 `tiers` 数组。
    //     两处都是破坏性变更：旧配置读不进新代码（缺 element / 缺 tiers）。
    // v4（S2，2026-12-02）：30 尊白盒 → 108 尊全量名册；阶位分布 30/28/21/18/11；
    //     名册由 `tools/gen_roster.py` 生成。**结构性**变更：
    //     任何按"30 尊 / 每行 6 尊 / 全表 (原型,战技) 唯一"写死的数字全部失效。
    assert_eq!(c.factions.schema_version, 4);
    assert_eq!(c.meta.schema_version, 1);
    // v2（2026-12-08）：`xp_per_wave` 换成 `natural` 四元组（第 1 回合 / 战斗 /
    //     拍卖 / 拍卖时点表）。破坏性变更：旧配置缺 `natural`，读不进新代码。
    //     同时 economy 的 `xp_cost`/`xp_per_buy` 换成 `xp_per_energy`
    //     （补齐制，没有固定档）——但那仍是 economy 的 v2，字段集变了而已。
    assert_eq!(c.pilot.schema_version, 2);
    assert_eq!(c.shop.schema_version, 1);
    assert_eq!(c.audio.schema_version, 1);
    assert_eq!(c.narrative.schema_version, 1);
    // v1（2026-12-10）：提示时长从代码搬进配置。此前三个数散在
    //     `ToastKind::secs` 的三个分支里，改一个要重新编译。
    assert_eq!(c.ui.schema_version, 1);
    // 序章卡表不能空：空表在运行时是"黑屏等按键"，不是"跳过片头"。
    assert_eq!(c.narrative.cards.len(), 5);
}

#[test]
fn 跨文件一致性校验通过() {
    config().validate().expect("配置应通过一致性校验");
}

#[test]
fn 规则包锚点与文档一致() {
    let rules = config().rules().expect("规则包应可构造");

    // 999 级 = 27.39（docs/06 硬锚点）
    let top = rules.level.mult(999);
    assert!((top - 27.388).abs() < 0.01, "999 级倍率 {top}");

    // 五个质变节点 + 基础档
    assert_eq!(rules.grades.tier_count(), 6);
    assert_eq!(rules.grades.name(1), "凡神");
    assert_eq!(rules.grades.name(999), "神威碾压");
    assert_eq!(rules.grades.tag_slots(99), 1);
    assert_eq!(rules.grades.tag_slots(100), 2);

    // 单局香火 ≈ 300 级累计
    assert_eq!(rules.xp.cumulative(300), 58_305);

    // 战斗参数来自 combat.ron，不来自代码常量
    assert!((rules.battle.tick_hz - 60.0).abs() < f32::EPSILON);
    assert!((rules.battle.timeout_secs - 45.0).abs() < f32::EPSILON);
    assert!((rules.battle.mitigation.k - 300.0).abs() < f32::EPSILON);
    assert!((rules.battle.crushing.level_ratio - 0.5).abs() < f32::EPSILON);
    assert_eq!(rules.battle.crushing.min_level, 999);
    assert!((rules.base_stats.atk - 100.0).abs() < f32::EPSILON);
    assert!((rules.base_stats.max_hp - 1000.0).abs() < f32::EPSILON);

    rules.validate().expect("规则包内部一致");
}

#[test]
fn 减免锚点与文档一致() {
    let rules = config().rules().expect("规则包应可构造");
    // EDEF=50 → 14.29%，EDEF=300 → 50%，EDEF=900 → 封顶 75%
    let m50 = tog_core::combat::mitigation(50.0, 0.0, &rules.battle);
    let m300 = tog_core::combat::mitigation(300.0, 0.0, &rules.battle);
    let m900 = tog_core::combat::mitigation(900.0, 0.0, &rules.battle);
    assert!((m50 - 0.142857).abs() < 1e-4, "实际 {m50}");
    assert!((m300 - 0.5).abs() < 1e-6, "实际 {m300}");
    assert!((m900 - 0.75).abs() < 1e-6, "实际 {m900}");
}

#[test]
fn 五行各行二十余将且都有核心() {
    let c = config();
    // 【S2 后半段】`pantheons` 现在有 6 个：五行 + 1 个中立容器。
    // 中立不是"第六行"——它是 8 张江湖客的壳（卡面/棋盘都要一个 PantheonView）。
    // 所以这里的每条"五行约束"都必须显式过滤，否则：
    //   ① 行数断言会从 5 变 6；
    //   ② 中立 8 尊会被 21..=22 的规则判死；
    //   ③ 中立的占位 `element`（Metal）会让"五行各一"变成"金有两个"。
    // 用 `.elemental()` 而不是 `filter(|p| p.id != "Neutral")`：后者是拿 id
    // 字符串当类型用，改名即失效。
    assert_eq!(c.factions.elemental().count(), 5, "应是五行，不是八神系");
    assert_eq!(c.factions.neutral().map(|p| p.gods.len()), Some(8));

    let mut total = 0;
    for p in c.factions.elemental() {
        assert!(
            (21..=22).contains(&p.gods.len()),
            "行 {} 有 {} 尊，应在 21..=22——108 除不尽 5，设计案给的就是 21/22 分摊",
            p.id,
            p.gods.len()
        );
        total += p.gods.len();
        // Core **恰好一个**：`start_deck` 按角色位查人，两个 Core 就成了抽签
        // （查到哪个由配置顺序决定，而配置顺序是生成器决定的）。
        let cores = p.gods.iter().filter(|g| g.role == "Core").count();
        assert_eq!(cores, 1, "行 {} 有 {cores} 个 Core，应恰好 1 个", p.id);
    }
    assert_eq!(total, 108, "五行应是 108 尊（设计案名册）");

    // 五行必须各出现一次：重复会让相克环少一条边（木克土 那种"永远不克制"）。
    let mut els: Vec<&str> = c
        .factions
        .elemental()
        .map(|p| p.element.to_element().name())
        .collect();
    els.sort_unstable();
    assert_eq!(els, vec!["土", "木", "水", "火", "金"]);

    // 金行的 5 阶核心是关胜：这是"每行有改变规则级核心"的具体样本。
    let metal = c
        .factions
        .pantheons
        .iter()
        .find(|p| p.id == "Metal")
        .expect("应有金行");
    assert_eq!(metal.name, "金");
    assert_eq!(
        metal.god_by_role("Core").map(|g| g.name.as_str()),
        Some("关胜")
    );

    // 土行的 5 阶核心得有人：G1 缺口（土系 5 阶 = 0）就是靠这次调派补上的。
    // 名册原本土行一尊 5 阶都没有，靠 魏定国 4→5 与 呼延灼 金→土 补到 2 尊。
    let earth = c
        .factions
        .pantheons
        .iter()
        .find(|p| p.id == "Earth")
        .expect("应有土行");
    let r5 = earth.gods.iter().filter(|g| g.rank == 5).count();
    assert!(r5 >= 2, "土行只有 {r5} 尊 5 阶——docs/19 的 G1 又回来了");
}

#[test]
fn 棋盘尺寸来自配置而不是代码() {
    let c = config();
    assert_eq!(c.rooms.board.rows, 8);
    assert_eq!(c.rooms.board.cols, 8);
    // 【S2】棋盘只回答"有没有格子"：单边 `rows/2 × cols` = 4×8 = 32。
    //
    // 以前这里断言的是 `max_deployed == 6`。那个 6 被当成"设计上阵上限"用，
    // 于是任何 `+人口` 的修正都会被 `min()` 静默吞掉（docs/19 §12.2 ③）。
    // 现在容量由 `clamp(基础 + Σ修正, 1, 几何)` 算，棋盘只出上界。
    assert_eq!(c.rooms.board.geometric_capacity(), 32);

    // 河界夹在两个半场之间、不占格子，所以行数必须是偶数，
    // 否则会有一整行卡在河中间，红蓝两半也就不等大了。
    assert_eq!(
        c.rooms.board.rows % 2,
        0,
        "行数必须为偶数：河界是两个半场之间的间隙，不是一行格子"
    );

    // 每方 32 格（4 行 × 8 列）
    let per_side = u32::from(c.rooms.board.rows / 2) * u32::from(c.rooms.board.cols);
    assert_eq!(per_side, 32, "每方应有 32 格");

    // 承伤权重按"离己方前排第几行"给，长度必须与棋盘行数一致；
    // 首尾 6 倍是原九宫阵的锚（前排承伤是后排的 6 倍）
    let w = &c.rooms.board.row_hit_weight;
    assert_eq!(w.len(), usize::from(c.rooms.board.rows));
    assert!((w[0] - 3.0).abs() < f32::EPSILON);
    assert!((w[w.len() - 1] - 0.5).abs() < f32::EPSILON);
    assert!(w.windows(2).all(|p| p[0] >= p[1]), "承伤权重必须单调不增");
}

#[test]
fn 掉落节奏与实测结论一致() {
    let c = config();
    // docs/12：11 次 / 三选一 是对角 71% 的推荐档
    assert_eq!(c.factions.drop_pacing.count, 11);
    assert_eq!(c.factions.drop_pacing.draft, 3);
    // 锁定是加权器不是筛选器（docs/10 裁决）
    assert!((c.factions.faction_lock.weight_primary - 3.0).abs() < f64::EPSILON);
    assert!((c.factions.faction_lock.weight_other - 0.4).abs() < f64::EPSILON);
}

#[test]
fn 十五房推进图结构完整() {
    let c = config();
    let acts = &c.rooms.acts;
    assert_eq!(acts.len(), 3);
    for act in acts {
        assert_eq!(act.slots.len(), 5, "第 {} 幕应有 5 个位次", act.act);
        // 精英固定位 3，BOSS 固定位 5（保证强度单调）
        assert_eq!(act.slots[2].fixed, "elite");
        assert_eq!(act.slots[4].fixed, "boss");
        // 第 2 位是门，必须给出至少两个候选
        assert!(act.slots[1].gate.len() >= 2, "第 2 位应是二选一的门");
        assert!(act.slots[1].kind().is_some(), "位次类型必须可判定");
    }
}

#[test]
fn 装备阶梯与经济回收表一致() {
    let c = config();
    let gear: Vec<u32> = c
        .equipment
        .tiers
        .iter()
        .filter(|t| t.tier > 1)
        .map(|t| t.cost)
        .collect();
    assert_eq!(gear, c.economy.forge_stone.sink.tier_up);
    assert_eq!(c.equipment.pv_by_tier.t5, 170);
}

#[test]
fn 体力参数自洽且能撑起一个回合() {
    let c = config();
    let st = &c.economy.stamina;

    // 起手不能超过上限，否则 UI 会显示"9/8"这种不可能的数
    assert!(st.start <= st.max, "起手 {} > 上限 {}", st.start, st.max);
    // 上限必须容得下"起手 + 一次恢复"，否则"下回合 +N"第一次就被截断
    assert!(
        st.max >= st.start + st.per_turn,
        "上限 {} 装不下起手{} + 每回合{}",
        st.max,
        st.start,
        st.per_turn
    );
    // 起手至少要能买一张卡，否则第一回合商店是纯展示
    assert!(
        st.start >= st.card_cost,
        "起手 {} 买不起第一张卡（{}/张）",
        st.start,
        st.card_cost
    );
    // 每回合恢复要够买一张，否则进度只能靠攒，节奏会断
    assert!(
        st.per_turn >= st.card_cost,
        "每回合只恢复 {}，不够一张卡的 {}",
        st.per_turn,
        st.card_cost
    );
    // 卡牌栏格数与商店候选数是两件事，但都得为正
    assert!(st.hand_slots > 0, "卡牌栏至少要有一格");
    assert!(c.economy.shop.candidates > 0, "商店至少要有一个候选");
}

// ── 两层钱包（docs/05 §1）──────────────────────────────────
//
// 这组测试的存在理由：整备点当初就是"配置里有、文档里有、代码里零命中"
// 的典型。判据一旦只写在文档注释里，下一个人加资源时还会犯同样的错。

/// 判据：有存量 + 有价格 + 有选择权。缺一就不算钱包。
#[test]
fn 只有两层钱包且每层都有() {
    use tog_config::economy::CurrencyScopeCfg;

    let c = config();
    let mut in_run = Vec::new();
    let mut meta = Vec::new();

    for cur in &c.economy.currencies {
        if !cur.is_wallet {
            continue;
        }
        // "有价格"必须落在数据里，不能只在文档里
        assert!(
            cur.sole_use.chars().any(|ch| ch.is_ascii_digit()),
            "钱包 `{}` 的 sole_use 没写单价：{}",
            cur.id,
            cur.sole_use
        );
        match cur.scope {
            CurrencyScopeCfg::InRun => in_run.push(cur.id.as_str()),
            CurrencyScopeCfg::Meta => meta.push(cur.id.as_str()),
        }
    }

    assert_eq!(
        in_run.len(),
        2,
        "局内钱包应是体力 + 淬炼石，实际 {in_run:?}"
    );
    assert_eq!(meta.len(), 1, "局外钱包应只有神格，实际 {meta:?}");
}

/// 香火不是钱包：玩家只能设"按什么比例自动分"，不能决定买什么。
#[test]
fn 香火不是钱包() {
    let c = config();
    let faith = c
        .economy
        .currencies
        .iter()
        .find(|x| x.id == "faith")
        .expect("找不到香火");
    assert!(
        !faith.is_wallet,
        "香火没有价格也没有选择权，不该被标记为钱包"
    );
}

/// 外观不得与强度抢同一个钱包：玩法向消费占比必须 >= 80%。
///
/// 行业教训：皮肤一旦定价接近成长节点，玩家必然全选变强，皮肤形同虚设。
/// 与其做两套货币（违反铁律），不如把外观压到"顺手买"的价位。
#[test]
fn 局外消费以玩法向为主() {
    let c = config();
    let sink = &c.economy.essence.sink;
    assert!(!sink.is_empty(), "局外钱包必须有消费清单");

    let total: u32 = sink.iter().map(|s| s.total).sum();
    let strength: u32 = sink.iter().filter(|s| s.strength).map(|s| s.total).sum();
    let ratio = f64::from(strength) / f64::from(total);
    assert!(
        ratio >= 0.80,
        "玩法向占比 {:.1}% < 80%（{strength}/{total}），皮肤会挤占成长预算",
        ratio * 100.0
    );

    // 单价 × 条目数应等于总价，否则清单本身就是错的
    for s in sink {
        assert_eq!(
            s.unit_cost * s.count,
            s.total,
            "`{}` 的 {}×{} != {}",
            s.id,
            s.unit_cost,
            s.count,
            s.total
        );
    }
}

/// 体力账闭合，且额外注入的上限由**抽数**决定，不是拍的。
#[test]
fn 体力账闭合且注入上限对齐抽数() {
    let c = config();
    let st = &c.economy.stamina;

    let cand = u32::from(c.economy.shop.candidates);
    // 【2026-12-03】每回合恢复从 3 点提到 6 点（`config/economy.ron` 里有理由：
    // 起手不再送英雄牌，玩家必须自己买牌凑阵容）。所以这条账的**花法**也要重算：
    //
    //   投放 = 8（起手）+ 22 波 × 6 = 140
    //   花法（最省的一种）= 每波买 2 张 = 44 张 × 3 = 132
    //   余额 8 = 8 次刷新（1 点/次）
    //
    // 差 0 不是"配平得刚好"，是**每回合恢复量本身就是按"两张牌"定的**。
    //
    // "8 次刷新"不是一局刷新次数的上界，而是这条账里**余额的唯一去处**：
    // 刷新 1 点可以一次一点地花干净，所以任何余额都不是"花不掉的钱"。
    // 2026-12-04 的裁定从此而来——6 点/回合不算过剩，因为刷新本身就是出口
    // （`docs/21 §6.2`）。自动局曾连续出现 `体力 12 → 14 / 14`，
    // 那不是钱多，是自动路径从不刷新：**没有出口的钱当然会堆到上限**。
    let base = st.start + 22 * st.per_turn;
    let buys = 22 * (st.per_turn / st.card_cost);
    let spend = buys * st.card_cost + 8 * st.reroll_cost;
    assert!(spend <= base, "中位局花 {spend} > 投放 {base}");
    assert!(
        base - spend <= 12,
        "余额 {} 太多，说明这笔账没算紧",
        base - spend
    );

    // 上界不能按"8 次刷新 × 3 候选 = 24"算：**每一波开战时都会免费上货一次**
    // （`cards::start_round` → `reroll_offers`），所以一局能看到的牌是
    // （22 波 + 8 次刷新）× 候选数。旧写法漏了前一项，于是"能买的卡数 ≤ 24"
    // 在 6 点体力下会把一条**正常**的花法判成错误。
    let seen = (22 + 8) * cand;
    let spendable = base + st.inject_cap - 8 * st.reroll_cost;
    let max_cards = spendable / st.card_cost;
    assert!(
        max_cards <= seen,
        "注入 {inject} 后能买 {max_cards} 张，超过一局能看到的 {seen} 张；\
         多出来的体力无处可花，等于没有上限",
        inject = st.inject_cap
    );
}

/// 刷新必须比买一张牌便宜，且余额能一点一点花干净。
///
/// 这两条不是风格偏好，是"刷新能不能当出口"的前提：
/// - 刷新价 >= 买牌价时，同一个动作买牌永远更划算，刷新没人走；
/// - `per_turn` 除不尽 `reroll_cost` 时，每回合都会攒下花不掉的零头，
///   而"6 点 = 一张牌 + 三次刷新"这笔账就不成立了（`docs/21 §6.2`）。
#[test]
fn 刷新必须比买牌便宜() {
    let c = config();
    let st = &c.economy.stamina;
    assert!(st.reroll_cost > 0, "免费刷新 = 没有出口");
    assert!(
        st.reroll_cost < st.card_cost,
        "刷新 {} 点 >= 买牌 {} 点：刷新永远不如买，出口就废了",
        st.reroll_cost,
        st.card_cost
    );
    assert_eq!(
        st.per_turn % st.reroll_cost,
        0,
        "每回合 {} 点除不尽刷新价 {}，会攒下永远花不掉的零头",
        st.per_turn,
        st.reroll_cost
    );
}

/// 整备动作表与体力段必须同源。
///
/// `rooms.prep.actions[].cost` 是体力价，而单价定义在 `economy.stamina`。
/// 这正是"同一概念两个数"的温床：改一处忘一处，两个文件各自自洽。
#[test]
fn 整备动作单价与体力段一致() {
    let c = config();
    let st = &c.economy.stamina;
    let cost = |id: &str| -> u8 {
        c.rooms
            .prep
            .actions
            .iter()
            .find(|a| a.id == id)
            .unwrap_or_else(|| panic!("整备动作缺 `{id}`"))
            .cost
    };

    assert_eq!(cost("buy"), st.card_cost as u8, "买牌价不一致");
    assert_eq!(cost("reroll"), st.reroll_cost as u8, "刷新价不一致");
    // 买棋手经验**刻意不在这张表里**：补齐制下它没有固定单价，
    // 价格 = 本级缺口 × xp_per_energy。列一条 `cost: 2` 就是第二份真值，
    // 而症状是"动作表写 2、按钮写 13"。见 docs/29 §3。
    assert!(
        !c.rooms.prep.actions.iter().any(|a| a.id == "buy_xp"),
        "买经验不该有固定单价：它是补齐制，价格由等级缺口决定"
    );

    // 一回合的恢复量必须是**整数张牌**。
    //
    // 原来写的是 `card_cost == per_turn`（"每回合一张牌"）。2026-12-03 起
    // 每回合恢复 6 点 = 两张牌，等号不再成立；但这条要守的东西没变：
    // 恢复量除不尽卡价时，玩家每回合都会攒下一点**永远花不掉**的零头。
    assert_eq!(
        st.per_turn % st.card_cost,
        0,
        "每回合恢复 {} 不是卡价 {} 的整数倍：每回合会攒下花不掉的零头",
        st.per_turn,
        st.card_cost
    );
}

// ── 局外表：天赋树 / 符文 / 棋手铭文（docs/05 §4.5、§5）──────
//
// 这组测试的存在理由：`meta.ron` 从写出来到 2026-12-01 一直没被解析过，
// 于是攒下三处错误（符文池解锁 14 个而符文只有 10 枚、`pantheon: Norse`
// 不是八个阵营之一、32 节点价格无人对账）。断言放在这里，是为了让它
// 不会再悄悄回去变成一份"看起来很有道理"的文本。

/// 15 枚铭文，5 位棋手各 3 枚，且三层各一枚。
#[test]
fn 铭文十五枚且每棋手三层齐() {
    use std::collections::HashSet;
    use tog_config::meta::InscriptionLayer;
    use tog_config::pilot::PilotId;

    let c = config();
    let list = &c.meta.inscriptions;
    assert_eq!(
        list.len(),
        PilotId::ALL.len() * 3,
        "铭文应为 5 棋手 × 3 枚：这个数不写死，是因为它的真源是 PilotId::ALL"
    );

    let ids: HashSet<&str> = list.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids.len(), list.len(), "铭文 id 有重复");

    for pilot in PilotId::ALL {
        let mine: Vec<_> = list.iter().filter(|i| i.pilot == pilot).collect();
        assert_eq!(mine.len(), 3, "{pilot:?} 的铭文不是 3 枚");
        for layer in [
            InscriptionLayer::Deepen,
            InscriptionLayer::Redirect,
            InscriptionLayer::Signature,
        ] {
            assert!(
                mine.iter().any(|i| i.layer == layer),
                "{pilot:?} 缺 {layer:?} 层：三层不是可选项，缺一层就等于缺一种玩法"
            );
        }
    }
}

/// 铭文只许用专用的成对 trade / 技能改写，不许借天赋树的"凭空加资源"。
///
/// 判据不是"看起来平衡"，而是**能不能被无限叠加**：
/// 天赋树的 `GrantInitialFaith(2000)` 只能点一次，铭文却是三槽可换的。
#[test]
fn 铭文只用成对效果且写明代价() {
    let c = config();
    for i in &c.meta.inscriptions {
        assert!(
            i.effect.is_inscription_only(),
            "{} 用了天赋树效果 {:?}",
            i.id,
            i.effect
        );
        assert!(
            i.desc.contains('→'),
            "{} 的 desc 没写出代价（缺 `→`）：{}",
            i.id,
            i.desc
        );
    }
}

/// 技能铭只能改自己棋手的技能。四个变体也必须是四种不同性质，不能重复。
#[test]
fn 技能铭各改自家技能且形态不重复() {
    use std::collections::HashSet;
    use tog_config::meta::{InscriptionLayer, MetaEffect};
    use tog_config::pilot::{PilotId, SkillVariant};

    let c = config();
    let mut variants: HashSet<SkillVariant> = HashSet::new();
    for pilot in PilotId::ALL {
        let sig = c
            .meta
            .inscriptions
            .iter()
            .find(|i| i.pilot == pilot && i.layer == InscriptionLayer::Signature)
            .unwrap_or_else(|| panic!("{pilot:?} 没有技能铭"));
        match sig.effect {
            MetaEffect::AlterSkill { skill, variant } => {
                assert_eq!(skill, pilot.skill(), "{pilot:?} 的技能铭改错了技能");
                assert!(
                    variants.insert(variant),
                    "{variant:?} 被两位棋手共用：技能铭要的是四种不同的改写性质"
                );
            }
            other => panic!("{pilot:?} 的技能铭不是 AlterSkill：{other:?}"),
        }
    }
    // 不写死 4：真源是"一位棋手一枚技能铭，且互不共用变体"。
    // 写死的话，加第五位棋手时这条断言会红在一个与它要守的东西无关的数目上。
    assert_eq!(variants.len(), PilotId::ALL.len());
}

/// 符文池解锁数必须等于符文枚数，且三档是 4/3/3。
///
/// 原配置 4+4+6=14，D7 付 600 神格买不到任何东西——因为符文只有 10 枚。
#[test]
fn 符文池解锁数等于符文枚数() {
    let c = config();
    let m = &c.meta;
    assert_eq!(m.rune_count(), 10, "通用符文应为十枚");
    assert_eq!(
        m.unlocked_rune_total(),
        m.rune_count() as u32,
        "解锁总数与符文枚数不符：多出来的档位是空头支票"
    );

    let tiers: Vec<u32> = m
        .branches
        .iter()
        .flat_map(|b| b.nodes.iter())
        .filter_map(|n| match n.effect {
            tog_config::meta::MetaEffect::UnlockRuneCount(n) => Some(n),
            _ => None,
        })
        .collect();
    assert_eq!(tiers, vec![4, 3, 3], "三档解锁应为 4/3/3");
}

/// 32 节点的价格合计必须等于节奏表的 `total_cost`。
#[test]
fn 天赋树总价与节奏表一致() {
    let c = config();
    let m = &c.meta;
    let nodes: usize = m.branches.iter().map(|b| b.nodes.len()).sum();
    assert_eq!(nodes, 32, "天赋树应为 4 支 × 8 节点");
    assert_eq!(
        m.node_cost_total(),
        m.pacing.total_cost,
        "节点价格合计与 pacing.total_cost 不符"
    );
}

/// 铭文单价与条数必须落在局外消费清单里，不能只是文档里的 150×12。
#[test]
fn 铭文单价与条数进消费清单() {
    let c = config();
    let sink = c
        .economy
        .essence
        .sink
        .iter()
        .find(|s| s.id == "inscription")
        .expect("局外消费清单缺 inscription");
    assert_eq!(
        sink.count as usize,
        c.meta.inscriptions.len(),
        "清单条数与铭文枚数不一致"
    );
    assert_eq!(sink.unit_cost, 150, "铭文单价应为 150 神格");
    assert_eq!(sink.total, sink.unit_cost * sink.count);
}

/// 六原型的有效战力必须落在 100 ± 8。
///
/// 这条断言守的是「原型只定形状，不定强弱」：任何一次"顺手把坦克血量写大一点"
/// 都会让选坦克凭空变强，而卡面上完全看不出来。
/// 公式与 `docs/17 §3` 逐项相同——两处不一致，配平表就是谎言。
#[test]
fn 六原型有效战力差不超过八个百分点() {
    let c = config();
    let k = c.combat.mitigation.k;
    let cap = c.combat.mitigation.cap;
    let mit = |d: f32| (d / (d + k)).min(cap);
    let pv = |s: &tog_core::combat::Stats| {
        let surv = (1.0 - mit(s.def)) * (1.0 - mit(s.res));
        let ehp = s.max_hp / surv.sqrt();
        let crit = 1.0 + s.crit_rate / 100.0 * (s.crit_dmg - 1.0);
        (ehp * s.atk_speed * s.atk.max(s.mag) * crit).sqrt()
    };
    let base = pv(&c.combat.base_stats.to_stats());
    for p in &c.combat.prototypes {
        let ratio = pv(&p.to_stats()) / base * 100.0;
        assert!(
            (92.0..=108.0).contains(&ratio),
            "原型 {} 的有效战力 {ratio:.1}，应落在 92–108",
            p.key.name()
        );
    }
}

/// 两条腿都必须有原型在走，否则分流是空转。
#[test]
fn 两种伤害类型都有原型() {
    use tog_config::combat::DamageKindCfg;
    let c = config();
    let has = |k: DamageKindCfg| c.combat.prototypes.iter().any(|p| p.damage == k);
    assert!(has(DamageKindCfg::Physical), "没有物理原型");
    assert!(
        has(DamageKindCfg::Magical),
        "没有法术原型：mag/res 仍是装饰"
    );
}

/// 32 尊神的原型分布必须与 `docs/17 §4` 的表一致。
///
/// 写死分布是刻意的：这张表决定了"哪个阵营能打法系"。
/// 改分布等于改玩法，那就该同时改文档并在这里显式更新一次。
#[test]
fn 一百零八尊的原型分布与设计表一致() {
    use std::collections::BTreeMap;
    use tog_config::combat::ProtoKeyCfg;
    let c = config();
    let mut count: BTreeMap<&str, u32> = BTreeMap::new();
    let mut total = 0;
    // 只统计五行：下面那张 29/22/19/14/13/11 是**名册**的分布，
    // 8 张江湖客不在名册里。混进来会让每个原型都 +0~2，六个数全错。
    for p in c.factions.elemental() {
        for g in &p.gods {
            assert!(
                c.combat.prototype(g.proto).is_some(),
                "{} 的原型 {:?} 在 combat.ron 里找不到",
                g.name,
                g.proto
            );
            *count.entry(g.proto.name()).or_default() += 1;
            total += 1;
        }
    }
    assert_eq!(total, 108, "应有 108 尊将");
    assert_eq!(ProtoKeyCfg::ALL.len(), 6);

    // 逐原型对表。这不是"分配得好看"，是名册的**事实**：
    // 水浒是步战故事，29 个近战好汉是素材决定的。把 8 个战士改判成法师，
    // 只会得到"披着法师皮的战士"——`combat.ron` 里法师的 atk = 0，
    // 这不是换了个形状，是直接变废牌。
    //
    // 想改这张表：先改 `tools/gen_roster.py` 的 `PROTO`，再同步这里。
    // 只改一处会红，是因为"名册与设计表不一致"没有任何运行时表现。
    for (proto, want) in [
        ("战士", 29),
        ("刺客", 22),
        ("坦克", 19),
        ("法师", 14),
        ("辅助", 13),
        ("游侠", 11),
    ] {
        assert_eq!(
            count.get(proto).copied().unwrap_or(0),
            want,
            "{proto} 的尊数变了（名册应由 gen_roster.py 重新生成）"
        );
    }
}

/// 每个原型都要能给出一套能进战斗的属性：输出腿为正、反向腿为 0。
#[test]
fn 每个原型的输出腿为正且没有装饰属性() {
    use tog_config::combat::DamageKindCfg;
    let c = config();
    for p in &c.combat.prototypes {
        assert!(p.offense() > 0.0, "原型 {} 的输出腿为 0", p.key.name());
        match p.damage {
            DamageKindCfg::Physical => assert_eq!(p.mag, 0.0, "物理原型的 mag 该是 0"),
            DamageKindCfg::Magical => assert_eq!(p.atk, 0.0, "法术原型的 atk 该是 0"),
            // 真伤不进原型：它是逐人的身份（`factions.ron` 的 damage 覆盖）。
            // 走到这里说明有人往 combat.ron 里加了一个真伤原型——
            // 那会让整行二十多尊一起变真伤，而配置校验本该在加载期拦住。
            DamageKindCfg::True => panic!("原型 {} 不应是真伤", p.key.name()),
        }
        assert!(
            p.max_hp > 0.0 && p.atk_speed > 0.0,
            "原型 {} 缺基础项",
            p.key.name()
        );
    }
}

/// 自然经验的三条规则必须与策划案一致，且**纯自然到不了满级**。
///
/// 这条与 `tog-sim pilot` 的对账段是同一件事，但作用不同：
/// 模拟器要人记得去跑，CI 每次都跑。若有人把 `xp_to_next` 或 `natural`
/// 改了一位，整条节奏会集体失效——而"自然经验只是保底、其余必须靠体力"
/// 是这套系统唯一的**证据链**。
///
/// 老版本这条钉的是"27 波纯推进刚好够 Lv6"。现在反过来：纯自然
/// **必须到不了**，否则"买等级还是买牌"这个决策就不存在了。
#[test]
fn 自然经验按回合规则发放且到不了满级() {
    use std::collections::BTreeMap;
    use tog_core::pilot::PilotProgress;

    let c = config();
    let n = &c.pilot.natural;
    let curve: Vec<u32> = c.pilot.levels.iter().map(|l| l.xp_to_next).collect();

    // ── 规则本身 ──
    assert_eq!(n.for_round(0), 0, "漏传回合号时按第 1 回合处理：宁可少发");
    assert_eq!(
        n.for_round(1),
        0,
        "第 1 回合不发经验：开局必须是 Lv1 / 0 经验"
    );
    assert_eq!(n.for_round(2), n.battle, "普通回合发战斗经验");
    for &r in &n.auction_rounds {
        assert_eq!(
            n.for_round(r),
            n.auction,
            "第 {r} 回合是拍卖回合，应只发 {}（不是 {}+{}）",
            n.auction,
            n.battle,
            n.auction
        );
    }
    // 拍卖回合与普通回合的差必须真的存在，否则"拍卖前别乱升级"这句运营
    // 知识就没有依据。取一个肯定不在表里的回合来对照。
    assert!(n.for_round(3) < n.for_round(4), "拍卖回合必须比普通回合多");

    // ── 纯自然的到达波次（策划案附录 A：拍卖 4/8/12）──
    let mut p = PilotProgress::new();
    let mut reached: BTreeMap<u8, u32> = BTreeMap::new();
    for wave in 1..=40u32 {
        let round = u8::try_from(wave).unwrap_or(u8::MAX);
        for up in p.add_xp(n.for_round(round), &curve) {
            reached.entry(up.level).or_insert(wave);
        }
    }
    assert_eq!(reached.get(&2), Some(&6), "Lv2 应落在第 6 波（附录 A）");
    assert_eq!(reached.get(&3), Some(&15), "Lv3 应落在第 15 波（附录 A）");
    // Lv4 起附录按三次拍卖算，本作配了五次，实测必然更早——
    // 所以这里不钉具体波次，只钉"到得了、而且比附录早"。
    assert!(
        reached.get(&4).is_some_and(|w| *w < 32),
        "本作五次拍卖，Lv4 应早于附录的 R32，实际 {:?}",
        reached.get(&4)
    );

    // ── 累计 87，且纯自然填不满 ──
    assert_eq!(c.pilot.xp_cumulative_to(6), 87, "曲线合计应为 87");
    let natural_22: u32 = (1..=22).map(|w| n.for_round(w)).sum();
    assert!(
        natural_22 < 87,
        "22 波纯自然就有 {natural_22} 点，已够满级：买等级这条决策不存在了"
    );
    // 反过来也要成立：自然经验不能少到"连 Lv2 都到不了"，
    // 否则整条轨变成装饰品。
    assert!(natural_22 >= 20, "22 波纯自然只有 {natural_22} 点，太少");
}

/// 四个主动技的次数必须与 `docs/16 §3` 逐条一致。
///
/// 次数是这套设计的强度旋钮里最容易被随手改的一个：
/// 把"每局 2 次"改成 3 次，卡面上只差一个数字，实际等于凭空多一次翻盘。
#[test]
fn 四位棋手的主动技次数与设计表一致() {
    use tog_config::pilot::SkillId;
    use tog_config::pilot::{PilotId, SkillCharges};

    let c = config();
    let want = [
        (SkillId::BurnBody, SkillCharges::PerRun(2)),
        (SkillId::Prayer, SkillCharges::PerRun(4)),
        (SkillId::CloudStep, SkillCharges::PerWave(1)),
        (SkillId::AddFuel, SkillCharges::PerRun(3)),
    ];
    for (id, charges) in want {
        let skill = c
            .pilot
            .skill(id)
            .unwrap_or_else(|| panic!("缺少主动技 {id:?}"));
        assert_eq!(skill.charges, charges, "{} 的次数与设计表不符", skill.name);
    }
    // 每位棋手都能找到自己的技能，且四个技能互不重复
    let mut seen = std::collections::HashSet::new();
    for pilot in PilotId::ALL {
        assert!(c.pilot.skill(pilot.skill()).is_some());
        assert!(seen.insert(pilot.skill()), "两位棋手共用了同一个技能");
    }
}

// ══ 商店 ═══════════════════════════════════════════════════════

/// `docs/16 §4.3` 的阶位概率表，逐格写死。
///
/// 这不是"从配置里推一遍配置"，是把**文档那张表**搬进 CI：
/// 表改了而文档没改、或文档改了表没改，任何一种都会在这里红。
/// 概率表是等级门控的全部证据，它漂了不会报错，只会让"升到 Lv5 能刷 6 阶"
/// 变成一句没有事实支撑的话。
#[test]
fn 阶位概率表与设计稿逐格一致() {
    let c = config();
    // 【S1】6 列 → 5 列，整张表重画（不是删一列）。
    // Lv3 与 Lv4 的阶位上限相同（都是 4 阶），这是 6 级配 5 阶的必然平台期；
    // 5 阶从 Lv5 的 4% 爬到 Lv6 的 10%，单张 5.5%（×55% 英雄占重），
    // 24 抽见到一张 ≈ 74%——够"惊喜"，但不至于整局看不到。
    let want = [
        [70u32, 30, 0, 0, 0],
        [50, 35, 15, 0, 0],
        [35, 35, 25, 5, 0],
        [22, 30, 30, 18, 0],
        [15, 25, 34, 22, 4],
        [8, 15, 27, 40, 10],
    ];
    assert_eq!(c.shop.rank_table.len(), 6);
    for (i, row) in c.shop.rank_table.iter().enumerate() {
        assert_eq!(row.level, u8::try_from(i + 1).unwrap_or(0));
        assert_eq!(
            row.ranks,
            want[i].to_vec(),
            "Lv{} 的阶位分布与设计稿不符",
            i + 1
        );
        assert_eq!(row.sum(), 100);
    }
}

/// `docs/16 §4.4` 的类别权重表，逐格写死。
///
/// 同时钉住三条语义：天赋恒 0、英雄 ≥ 55%、Lv1 不出装备与效果。
/// 它们各自对应一个具体的失败：天赋牌没有消费点、阵容停止成长、
/// 第一回合拿到用不上的牌。
#[test]
fn 类别权重表与设计稿逐格一致() {
    let c = config();
    let want = [
        [100u32, 0, 0, 0],
        [85, 0, 15, 0],
        [72, 16, 12, 0],
        [65, 23, 12, 0],
        [60, 27, 13, 0],
        [55, 30, 15, 0],
    ];
    for (i, row) in c.shop.category_table.iter().enumerate() {
        let got = [row.hero, row.gear, row.effect, row.talent];
        assert_eq!(got, want[i], "Lv{} 的类别权重与设计稿不符", i + 1);
        assert_eq!(row.sum(), 100);
        assert_eq!(row.talent, 0, "天赋不走商店");
        if row.level >= 2 {
            assert!(row.hero >= 55, "Lv{} 英雄权重低于 55%", row.level);
        }
    }
}

/// 阶位分配：每阶 10/5/5/5/5，每行跨度 ≥ 3。
///
/// 跨度那条不是审美：阵营锁定之后，若某行六尊全挤在 4–5 阶，
/// 棋手 Lv1（rank_cap 2）就凑不出一套阵容，那是死局而不是难度。
///
/// 【S1】6 阶 → 5 阶，硬表从 4/8/4/6/5/5 换成 10/5/5/5/5。
/// 1 阶 10 尊（33%）不是拍出来的：白盒每行 6 尊、阶位取 1,1,2,3,4,5，
/// 五行一加就是 1 阶 10 尊——这个分布是"每行两个 1 阶"的直接后果，
/// 而"每行两个 1 阶"是为了保证 Lv1 就能凑出同系三人羁绊（验收②）。
#[test]
fn 阶位分配与设计稿一致() {
    let c = config();
    let mut per_rank = [0u32; 5];
    let mut total = 0u32;
    for p in &c.factions.pantheons {
        let ranks: Vec<u8> = p.gods.iter().map(|g| g.rank).collect();
        // 跨度 ≥3 只对五行成立。中立 [0,2,3,2,1] 的跨度恰好也是 3，
        // 但那是巧合而不是要求——要求中立覆盖全阶位，等于要求它取代主流。
        if !p.is_neutral {
            let lo = ranks.iter().copied().min().unwrap_or(0);
            let hi = ranks.iter().copied().max().unwrap_or(0);
            assert!(
                hi - lo >= 3,
                "行 {} 的阶位只有 {}–{}，跨度不足 3",
                p.id,
                lo,
                hi
            );
        }
        for r in ranks {
            assert!(
                (1..=5).contains(&r),
                "{} 的阶位 {r} 越界（S1 只到 5 阶）",
                p.id
            );
            per_rank[usize::from(r) - 1] += 1;
            total += 1;
        }
    }
    // 【S2 后半段】统计口径从"名册 108"变成"公共牌池 116"。
    // 这是商店真正能刷到的集合，`shop.rank_table` 的列是它切出来的。
    // 只报 108 会让"Lv1 抽到中立的概率"在任何断言里都不存在。
    assert_eq!(total, 116, "公共牌池 = 108 将 + 8 中立");
    // 30/28/21/18/11（五行 108）+ [0,2,3,2,1]（中立 8）= 30/30/24/20/12。
    // 一阶给中立 0 张：一阶中立会占掉 Lv1 商店里"同行第二尊"的位置，
    // 而它不计数——起手凑三人羁绊的方差会被放大（见 check_factions）。
    assert_eq!(per_rank, [30, 30, 24, 20, 12], "每阶将数与设计稿不符");
}

/// 两张表必须互相印证：每行最高非零列 == 该级的 `rank_cap`。
///
/// 这条是整个商店层里最容易漂的一处：`pilot.ron` 写一个数、
/// `shop.ron` 写一整行，两边各自"看起来对"。只有把它们绑在一起，
/// "升级能刷到更好的牌"才是一句可验证的话。
#[test]
fn 阶位表与棋手等级上限互相印证() {
    let c = config();
    for lv in &c.pilot.levels {
        let row = c
            .shop
            .rank_row(lv.level)
            .unwrap_or_else(|| panic!("shop.ron 缺 Lv{} 的阶位行", lv.level));
        assert_eq!(
            row.max_rank(),
            lv.rank_cap,
            "Lv{} 的阶位表最高非零列与 rank_cap 不符",
            lv.level
        );
    }
}

/// 牌池库存必须闭合：`docs/16 §5` 的三种"数量"各算一遍。
///
/// 库存不是"越少越紧张"的审美问题：装备真库存 36 + 20 + 20，
/// 效果 36，英雄按持有上限计。写错任何一格，
/// 都会让"这一阶刷不出装备"变成运行时的空指针，而不是加载期的错误。
#[test]
fn 牌池库存闭合() {
    let c = config();
    let p = &c.shop.pools;

    let materials = u32::try_from(c.equipment.materials.len()).unwrap_or(0);
    let gears = u32::try_from(c.equipment.gear.len()).unwrap_or(0);
    assert_eq!(materials, 6, "六种基础件");
    assert_eq!(gears, 20, "二十件成装");
    assert_eq!(
        materials * u32::from(p.material_stock),
        36,
        "基础件库存应为 6 种 × 6 张"
    );
    assert_eq!(gears * u32::from(p.t2_gear_stock), 20, "T2 成装每件 1 张");
    assert_eq!(gears * u32::from(p.t4_gear_stock), 20, "T4 成装每件 1 张");

    // 效果牌：6 种 × 3 + 6 种 × 2 + 6 种 × 1
    let effects = u32::try_from(c.shop.effects.len()).unwrap_or(0);
    let per_bracket = effects / 3;
    let stock: u32 = p
        .effect_stock
        .iter()
        .map(|n| u32::from(*n) * per_bracket)
        .sum();
    assert_eq!(effects, 18);
    assert_eq!(stock, 36, "效果牌库存应为 36 张");

    // 持有上限与"最多叠几次"必须对得上：1 张上阵 + N 张可叠。
    assert_eq!(
        p.same_name_max_stacks + 1,
        p.hero_hold_cap,
        "持有上限应等于 1 + 可叠次数"
    );
}

/// 十八张效果牌：三档各六种、id 唯一、说明非空。
#[test]
fn 效果牌十八张三档各六() {
    use std::collections::HashSet;
    let c = config();
    let mut ids = HashSet::new();
    for e in &c.shop.effects {
        assert!(ids.insert(e.id.as_str()), "效果牌 id 重复：{}", e.id);
        assert!((1..=3).contains(&e.bracket), "{} 的档位越界", e.name);
        assert!(!e.desc.trim().is_empty(), "{} 没有说明", e.name);
        let (lo, hi) = e.rank_range();
        assert!(lo <= hi && hi <= 6);
    }
    for b in 1..=3u8 {
        assert_eq!(c.shop.effects_of(b).count(), 6, "第 {b} 档效果牌应为 6 种");
    }
}

/// 二十件装备的「声明 PV」必须与「实算 PV」一致（容差 ±15%）。
///
/// 这一条修的是 `docs/18` 第 6 条。旧表里 `pv_t1` 恒为 50 但没有任何程序验它：
/// 破军 75 ATK 只值 37 PV、冰心 50 DEF 只值 7 PV、雷罚 12% 暴击只值 3 PV——
/// 同一张表里的装备实际强度差 5 倍，玩家会自发收敛到 2–3 件。
///
/// 这里**故意重写一遍公式**（不调 `check_equipment` 用的那个函数），
/// 与 `六原型有效战力差不超过八个百分点` 同样的理由：两份实现同时挂掉的
/// 概率远低于一份实现悄悄漂移。
#[test]
fn 二十件装备的声明与实算一致() {
    let c = config();
    let k = c.combat.mitigation.k;
    let cap = c.combat.mitigation.cap;
    let mit = |d: f32| (d / (d + k)).min(cap);
    let pv = |s: &tog_core::combat::Stats, kind: tog_core::combat::DamageKind| {
        let surv = (1.0 - mit(s.def)) * (1.0 - mit(s.res));
        let ehp = s.max_hp / surv.sqrt();
        let crit = 1.0 + s.crit_rate / 100.0 * (s.crit_dmg - 1.0);
        (ehp * s.atk_speed * kind.offense(s) * crit).sqrt()
    };

    assert_eq!(c.equipment.gear.len(), 20, "docs/04 §3 是 20 件");
    for g in &c.equipment.gear {
        let p = c
            .combat
            .prototype(g.target_proto)
            .unwrap_or_else(|| panic!("{} 的目标原型不存在", g.name));
        let kind = p.damage.to_kind();
        let base = p.to_stats();
        let pool = g
            .standing_pool(kind)
            .unwrap_or_else(|| panic!("{} 有条件不可定价", g.name));
        let after = tog_core::gear::apply_standing(base, &pool);
        let got = (pv(&after, kind) / pv(&base, kind) - 1.0) * 100.0;
        let want = f32::from(u16::try_from(g.pv_t1).unwrap_or(0));
        assert!(
            (got - want).abs() <= want * 0.15,
            "{} 声明 {want} PV，实算 {got:.1} PV，超出 ±15%",
            g.name
        );
        // 20 件都该是同一档强度（T1 基准 50），不是"写得像"。
        assert_eq!(want, 50.0, "{} 的 pv_t1 不是 T1 基准 50", g.name);
    }
}

/// 装备的目标原型分布必须与 `docs/17 §5.2` 的适配列一致。
///
/// 写死分布是刻意的：它决定"哪一类原型有装备可穿"。若把 5 件坦克装挪给法师，
/// 法师会变强而坦克变弱，而这件事在卡面上看不出来。
#[test]
fn 装备的目标原型分布与设计表一致() {
    use std::collections::BTreeMap;
    let c = config();
    let mut count: BTreeMap<&str, u32> = BTreeMap::new();
    for g in &c.equipment.gear {
        *count.entry(g.target_proto.name()).or_default() += 1;
        assert!(
            c.combat.prototype(g.target_proto).is_some(),
            "{} 的目标原型在 combat.ron 里找不到",
            g.name
        );
    }
    assert_eq!(count.get("战士"), Some(&3));
    assert_eq!(count.get("法师"), Some(&4));
    assert_eq!(count.get("坦克"), Some(&5));
    assert_eq!(count.get("刺客"), Some(&2));
    assert_eq!(count.get("游侠"), Some(&2));
    assert_eq!(count.get("辅助"), Some(&4));
}

/// 同系共鸣必须正好覆盖八阵营，且 key 都是真阵营 id。
///
/// 这条抓过一个真实的静默失效：`resonance` 原来**没有进 Rust 结构体**，
/// 于是 `"Norse"`（八阵营里没有这个，北欧叫 `Aesir`）在里面躺了很久，
/// 20 件装备的 `pantheon` 也一起写错——"神系适配 +25%" 从来没生效过。
#[test]
fn 同系共鸣覆盖五行且都是真行() {
    let c = config();
    let ids: Vec<&str> = c.factions.elemental().map(|p| p.id.as_str()).collect();
    assert_eq!(ids.len(), 5, "装备相性只认五行，中立不该有专属装备");
    assert_eq!(c.equipment.resonance.len(), 5, "每一行都该有一条共鸣");
    for key in c.equipment.resonance.keys() {
        assert!(
            ids.contains(&key.as_str()),
            "共鸣 key {key} 不是五行之一（合法的有 {ids:?}）"
        );
    }
    // 装备的 pantheon 与共鸣共用同一套 id，也要一起验。
    for g in &c.equipment.gear {
        assert!(
            ids.contains(&g.pantheon.as_str()),
            "{} 的行归属 {} 不是五行之一",
            g.name,
            g.pantheon
        );
    }
}

/// 白值限五个线性属性——速率类只能在条件里用绝对值。
///
/// 这条挡的不是笔误，是**单位口径不一致**：白值按百分比给，
/// `暴击 ×1.25` 在暴击 15 的刺客身上是 +3.75pp、在暴击 0 的战士身上是 0。
/// 同一句"暴击 +25%"两个意思，就不可能有一个 PV。
#[test]
fn 装备白值不含速率类与不可定价属性() {
    let c = config();
    for g in &c.equipment.gear {
        for m in g.standing.iter().chain(g.drawback.iter()) {
            assert!(
                m.stat.is_white_stat(),
                "{} 的白值/代价写了 {}：速率类与穿透/冷却只能进 cond",
                g.name,
                m.stat.name()
            );
        }
    }
}

/// 每件装备的同腿跨度必须很小——这是"百分比白值"存在的全部理由。
///
/// **只算同腿。** 物理件落到法师身上收益为 0，那是设计分工不是缺陷；
/// 把跨腿计入，跨度永远在 60% 以上，这个指标就失去意义。
/// B 阶段（绝对值白值）同腿跨度中位 34%，C 阶段（百分比）实测 0–2%。
#[test]
fn 二十件装备的同腿跨度不超过二十个百分点() {
    let c = config();
    let k = c.combat.mitigation.k;
    let cap = c.combat.mitigation.cap;
    let mit = |d: f32| (d / (d + k)).min(cap);
    let pv = |s: &tog_core::combat::Stats, kind: tog_core::combat::DamageKind| {
        let surv = (1.0 - mit(s.def)) * (1.0 - mit(s.res));
        (s.max_hp / surv.sqrt()
            * s.atk_speed
            * kind.offense(s)
            * (1.0 + s.crit_rate / 100.0 * (s.crit_dmg - 1.0)))
            .sqrt()
    };

    for g in &c.equipment.gear {
        let p = c.combat.prototype(g.target_proto).expect("目标原型存在");
        let kind = p.damage.to_kind();
        let pool = g.standing_pool(kind).expect("可定价");
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        for key in tog_config::combat::ProtoKeyCfg::ALL {
            let Some(other) = c.combat.prototype(key) else {
                continue;
            };
            if other.damage != p.damage {
                continue;
            }
            let b = other.to_stats();
            let q0 = pv(&b, kind);
            let q1 = pv(&tog_core::gear::apply_standing(b, &pool), kind);
            let d = (q1 / q0 - 1.0) * 100.0;
            lo = lo.min(d);
            hi = hi.max(d);
        }
        let spread = (hi - lo) / hi.max(1e-6) * 100.0;
        assert!(
            spread <= 20.0,
            "{} 同腿跨度 {spread:.0}%：百分比白值不该有这么大的原型依赖",
            g.name
        );
    }
}

/// 三件同款叠起来必须是 ×(1+3×pct)，不是 ×(1+pct)³。
///
/// 这条是 `pv_t1` 能否相加的开关：加法池下"三件 = 150 PV"成立，
/// 乘性下三件会是 ×2.46 而 150 PV 只对应 ×2.5——数字近了，
/// 但再叠第四第五件就会分叉，而装备槽是可以打到 3 个以上的。
#[test]
fn 同属性百分比走加法池() {
    let c = config();
    let Some(g) = c
        .equipment
        .gear
        .iter()
        .find(|g| g.standing.iter().any(|m| m.stat.name() == "生命"))
    else {
        panic!("至少有一件加生命的装备");
    };
    let pct = g
        .standing
        .iter()
        .find(|m| m.stat.name() == "生命")
        .unwrap()
        .pct;
    let base = c.combat.prototype(g.target_proto).unwrap().to_stats();
    let one = tog_core::gear::apply_standing(
        base,
        &[tog_core::gear::Standing::new(
            tog_core::gear::GearStat::Hp,
            pct,
        )],
    );
    let three = tog_core::gear::apply_standing(
        base,
        &[
            tog_core::gear::Standing::new(tog_core::gear::GearStat::Hp, pct),
            tog_core::gear::Standing::new(tog_core::gear::GearStat::Hp, pct),
            tog_core::gear::Standing::new(tog_core::gear::GearStat::Hp, pct),
        ],
    );
    let additive = base.max_hp * (1.0 + 3.0 * pct);
    let multiplicative = base.max_hp * (1.0 + pct).powi(3);
    assert!(
        (three.max_hp - additive).abs() < 1e-2,
        "三件应为加法 {}，实际 {}",
        additive,
        three.max_hp
    );
    assert!(
        (multiplicative - additive).abs() > 1.0,
        "这条断言要能区分两种叠加方式，否则它没有意义"
    );
    assert!(one.max_hp > base.max_hp);
}

/// 配置里的条件必须能原样翻译成引擎触发器，且条数一致。
///
/// 这条测的是**翻译链**，不是数值：`TriggerCfg` / `BurstCfg` → `tog_core::gear`。
/// 少了它，`triggers()` 就是一段没人调的方法，而"没人调"正是
/// `effect` 那两个字符串字段在里面躺了两个 schema 的原因。
#[test]
fn 每件装备的条件都能翻译成引擎触发器() {
    let c = config();
    for g in &c.equipment.gear {
        let ts = g.triggers();
        assert_eq!(
            ts.len(),
            g.cond.len(),
            "{} 有 {} 条条件，只翻译出 {} 条",
            g.name,
            g.cond.len(),
            ts.len()
        );
        for t in &ts {
            // 周期为 0 的触发器永远不会生效，翻译能过但配置不该允许。
            match t.when {
                tog_core::gear::Trigger::EveryNthHit(n)
                | tog_core::gear::Trigger::EveryNthHurt(n) => assert!(n > 0),
                _ => {}
            }
        }
        // 一个真实的 GearState 能吃得下这些触发器（长度一致，不会索引越界）。
        let state = tog_core::gear::GearState::new(ts);
        assert!(state.is_empty() == g.cond.is_empty());
    }
}

/// 每神槽位必须真能构成取舍：槽数严格小于库存。
///
/// 这条原来按 `per_team`（全队三件）写，2026-12-04 那个字段退役，
/// 上限变成"每神三件 × 上阵数"。取舍的强度因此变弱了——
/// 四尊 = 12 个位置配 20 件库存，仍然有选择，但没有"三件"那么锋利。
/// 所以这里只守底线：**槽数少于库存**，且至少 1 个。
///
/// 若哪天要恢复"一局三件"的锋利度，正确的做法不是把 `per_team` 加回来
/// （它会和每神三槽互相抵消），而是减少一局能拿到的装备份数。
#[test]
fn 每神槽位必须真能构成取舍() {
    let c = config();
    let s = &c.equipment.slots;
    assert!(
        usize::from(s.per_god) < c.equipment.gear.len(),
        "每神 {} 槽 vs {} 件库存：槽位不少于库存等于没有选择",
        s.per_god,
        c.equipment.gear.len()
    );
    assert!(
        usize::from(s.per_god) >= 1,
        "槽位为 0 会让整个装备系统静默失效"
    );
}

/// 同名上限落在 `1..=per_god`，且两类装备都要有。
///
/// 0 是"这件永远穿不上"，超过槽数是"这条限制永不生效"——两种写法都不会报错，
/// 只会让玩家在某件装备上遇到一个说不清的上限。
#[test]
fn 同名上限落在槽数以内() {
    let c = config();
    let per_god = c.equipment.slots.per_god;
    for g in &c.equipment.gear {
        assert!(
            (1..=per_god).contains(&g.stack_limit),
            "{} 的 stack_limit = {} 越界（每神 {per_god} 槽）",
            g.name,
            g.stack_limit
        );
    }
    // 设计意图是"有的能叠、有的不能"。两类都必须存在：
    // 全是 1 等于叠加没做，全是 3 等于这个设定消失了。
    let stackable = c
        .equipment
        .gear
        .iter()
        .filter(|g| g.stack_limit > 1)
        .count();
    assert!(stackable > 0, "没有任何一件可叠：叠加机制等于没接上");
    assert!(
        stackable < c.equipment.gear.len(),
        "全部可叠：唯一件这个设定消失了"
    );
}

/// 六原型每个都要有装备可穿。
///
/// 装备的 `target_proto` 是**坐标系**，不是标签：物理件落到法师身上，白值里
/// 那一半会安静地归零。所以"某个原型只有 1 件装备"不是审美问题，
/// 是那个原型的神在整个装备层里只有一个选择。
#[test]
fn 六原型都有足够的装备落点() {
    let c = config();
    use std::collections::BTreeMap;
    let mut by_proto: BTreeMap<String, usize> = BTreeMap::new();
    for g in &c.equipment.gear {
        *by_proto
            .entry(g.target_proto.name().to_string())
            .or_default() += 1;
    }
    assert_eq!(by_proto.len(), 6, "六原型应各有着落，实际 {by_proto:?}");
    for (proto, n) in &by_proto {
        assert!(
            *n >= 2,
            "{proto} 只有 {n} 件装备：那个原型的神在装备层只有一个选择"
        );
    }
    // 任何原型都不该占掉三分之一以上。当前最多的是坦克 5 件，
    // 而 20 件的 30% 是 6——留一格余量，是因为"再多一件坦克装"
    // 意味着装备层开始向一个原型倾斜，那时"穿给谁"就不再是决策。
    let most = by_proto.values().copied().max().unwrap_or(0);
    assert!(
        most * 3 <= c.equipment.gear.len(),
        "最多的原型有 {most} 件，超过 20 件的三分之一：装备层在向一个原型倾斜"
    );
}

/// 一局必须能被装配成一条闭合的序列。
///
/// 这条断言守的是"四张表对得上"：`rooms.acts` 说三幕各五个位次、
/// `room_types` 说每种房型打几波、`enemies.rooms` 说每房多强、
/// `economy.faith` 说第 k 波给多少香火。任何一处改了忘了另一处，
/// 都不会在加载时报错——只会变成"第 11 房突然打不动"这类怪现象。
/// 装配 + 对账是唯一能当场抓住它的地方。
#[test]
fn 单局装配成一条闭合的波次序列() {
    let c = config();
    let full = c.full_run().expect("三幕应能装配成一条序列");
    // 幕一 3+3+2+0+1 = 9 波：房 4 是商店房，没有战斗。
    let act1 = c.run_plan(1).expect("幕一应能装配");
    assert_eq!(act1.len(), 9, "幕一应为 9 波，实际 {}", act1.len());
    assert_eq!(full.len(), 27, "三幕应为 27 波，实际 {}", full.len());
    for act in 1..=3 {
        let p = c
            .run_plan(act)
            .unwrap_or_else(|e| panic!("第 {act} 幕装配失败：{e}"));
        assert_eq!(p.len(), 9, "第 {act} 幕应为 9 波");
        assert!(p.faith_total() > 0, "第 {act} 幕的香火为 0：波次公式没接上");
    }
    // 三幕的香火必须正好等于 `run_total`。多一分少一分都说明
    // 波次公式、房间奖励、房型波数三者之中有一个和总量脱了钩。
    assert_eq!(
        full.faith_total(),
        u64::from(c.economy.faith.run_total),
        "三幕香火合计与 faith.run_total 不符"
    );
    assert_eq!(
        full.start_faith,
        u64::from(c.economy.faith.start_faith),
        "起手香火没从配置传进装配结果"
    );
    // 每一波的房号单调不减，房内波号从 1 数到 total。
    let mut last_room = 0;
    for w in &full.waves {
        assert!(w.room >= last_room, "房号回退：{} → {}", last_room, w.room);
        last_room = w.room;
        assert!(
            w.index >= 1 && w.index <= w.total,
            "波号越界：{}/{}",
            w.index,
            w.total
        );
    }
}

/// 香火 → 等级：用局内同一条曲线，不另算一套。
fn level_for_faith(c: &Config, faith: u64) -> u16 {
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let (min, max) = (rules.level.range().min, rules.level.range().max);
    let mut level = min;
    while level < max && rules.xp.cumulative(level + 1) <= faith {
        level += 1;
    }
    level
}

/// 起手不白送等级：第一波必须落在**一支 Lv1 满编队**的射程内。
///
/// 这条断言在 2026-12-02 之前钉的是「起手香火 > 0」（当时给 2,000 = 全队 Lv47）。
/// 那一版把开局三步全跳过了：一睁眼就有 47 级和满员阵容，
/// 布阵、合成、开战没有一步是玩家做的决定。
///
/// 现在钉反向的约束。后半段才是这条断言真正的价值：它把
/// "Lv1 能不能打过第一波"从手感变成一个**加载期就报错**的数——
/// 数值一旦往上调，第一回合变成必输局，这里先炸，而不是等玩家输。
#[test]
fn 起手不白送等级且第一波打得过() {
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let start = u64::from(c.economy.faith.start_faith);
    assert_eq!(start, 0, "起手香火应当为 0：试玩版从最原始的全队 Lv1 起步");

    let (min, max) = (rules.level.range().min, rules.level.range().max);
    assert_eq!(
        level_for_faith(&c, start),
        min,
        "0 香火应折合等级下限，否则起手等级还有别的来源"
    );
    assert!(min < max, "等级区间上下限相同：一局里没有成长空间");

    // 口径与 `state.rs::begin_battle` 一致：团队 PV = 基准 × 平均倍率 × 1.15。
    // 人数不影响团队 PV（同样的战力摊薄到更多人），所以"满编"取的是
    // 等级倍率而不是人数。
    let first = c
        .run_plan(1)
        .expect("幕一应能装配")
        .waves
        .first()
        .copied()
        .expect("幕一至少一波");
    let team_pv = rules.base_stats.atk * rules.level.mult(min) * 1.15;
    assert!(
        f32::from(u16::try_from(first.enemy_pv).unwrap_or(u16::MAX)) <= team_pv,
        "第 1 波敌人 {} 高于 Lv1 满编队的 {team_pv:.0}：起手就是必输局",
        first.enemy_pv
    );
}

/// 起手卡组必须"全部放得下"，而且里面有一对同名。
///
/// 两条对应两个具体的失败：
/// - **放不下**：牌躺在手里、人口已满，玩家第一回合就遇到"买了用不了"。
/// - **没有同名**：合成是本作唯一的纵向成长，而 Lv1 商店只出 1–2 阶，
///   起手的神是 5–6 阶——随机永远凑不出第二张，这条线整局都不会出现。
#[test]
fn 起手放得下且有牌可打() {
    let c = config();
    let deck = &c.shop.start_deck;
    let heroes: u32 = deck.iter().map(|d| u32::from(d.count)).sum();
    let gears = u32::from(c.shop.start_gear);
    let total = heroes + gears;
    let slots = u32::from(c.economy.stamina.hand_slots);

    // 起手至少一张：0 张等于开局无事可做（空棋盘 + 空手牌）。
    //
    // 2026-12-04：起手定成**一件装备**，不再是三件。"布阵有没有选择"
    // 不再由起手这一条判——第一波商店用 6 体力买两张牌，选择发生在那里。
    // 起手三件反而是把商店与铸造两段一起跳过了。
    assert!(total >= 1, "起手一张牌都没有：开局无事可做");
    assert!(
        total <= slots,
        "起手 {total} 张（装备 {gears} + 英雄 {heroes}）超过手牌格数 {slots}：多出来的牌无处安放"
    );
    // 「一对同名」只在**有英雄牌**时要求，判据与 `check_shop` ③b 同源。
    // 2026-12-03 起起手默认只发装备牌，合成教学改由「每累计 3 次合成得一张锦囊」
    // 承担（`MergeBook::take_pact`）。
    if !deck.is_empty() {
        assert!(
            deck.iter().any(|d| d.count >= 2),
            "起手有英雄牌却没有一对同名：第一局里看不到合成"
        );
    }
}

/// 起手必须**开局就能看见第一档羁绊**（U9 的验收）。
///
/// # 判据全部从配置推导，不写死数字
///
/// - 门槛读 `factions.resonance.tiers[0].count`：档位表改了，这条跟着改判定，
///   而不是退化成一句过期的"起手要有 3 尊"。
/// - 人口读 `pilot.level(1).deploy_cap`：Lv1 装不下就等于没凑出来。
///
/// # 为什么必须折叠同名
///
/// 同名的两张在布阵时合成一尊，`resonance_counts` 数的是 `roster.gods` 的条目。
/// 拿"起手 4 张"去对门槛会得到一个偏乐观的结论——4 张里有一对同名，
/// 场上只有 3 尊。这条差别正是 U9 一直没被发现的原因。
///
/// # 为什么跨行也算失败
///
/// 羁绊按行计数。三张牌分属两行时每行都不够门槛，而玩家看到的是"我有三张牌"。
#[test]
fn 起手开局就能凑出第一档羁绊() {
    let c = config();
    let deck = &c.shop.start_deck;

    // 2026-12-03 起，起手默认只发装备牌（`shop.ron` 的 `start_gear`），
    // 棋盘开局是空的。这条测试守的是"给了英雄牌就必须凑得出第一档"，
    // 所以没有英雄牌时它无事可做——直接返回，而不是把判据删掉。
    if c.shop.start_deck.is_empty() {
        return;
    }

    // ① 每项恰好定位到一尊，且全部同一行。
    let mut names: Vec<&str> = Vec::new();
    let mut row: Option<&str> = None;
    for item in deck {
        let pantheon = c
            .factions
            .pantheons
            .iter()
            .find(|p| p.id == item.pantheon)
            .unwrap_or_else(|| panic!("起手卡组引用了不存在的行 {}", item.pantheon));
        let hits = item.candidates(pantheon);
        assert_eq!(
            hits.len(),
            1,
            "{} 定位到 {} 尊（{}）——`check_shop` 本该先报错，这里独立复核",
            item.locator(),
            hits.len(),
            hits.iter()
                .map(|g| g.name.as_str())
                .collect::<Vec<_>>()
                .join(" / ")
        );
        let god = hits[0];
        match row {
            None => row = Some(pantheon.id.as_str()),
            Some(r) => assert_eq!(
                r, pantheon.id,
                "起手跨行：{} 与 {r} 不属同一行",
                pantheon.id
            ),
        }
        if !names.contains(&god.name.as_str()) {
            names.push(&god.name);
        }
    }

    // ② 折叠同名后够得着第一档。
    let need = usize::from(c.factions.resonance.tiers[0].count);
    assert!(
        names.len() >= need,
        "起手折叠同名后只有 {} 尊不同名（{}），第一档要 {need} 尊——开局见不到羁绊",
        names.len(),
        names.join(" / ")
    );

    // ③ 而且真的上得去：Lv1 人口装得下。
    let cap = c.pilot.level(1).deploy_cap;
    assert!(
        names.len() <= usize::from(cap),
        "起手 {} 尊但 Lv1 人口只有 {cap}：多出来的只能在手里等升级",
        names.len()
    );
}

/// 定位不唯一必须**在加载期报错**（U9 的另一半）。
///
/// 这是"隐式取第一个"的反面。改之前 `role: "Support"` 在金行匹配到朱仝与燕青，
/// 而校验只问"有没有人"——于是静默拿了配置顺序里的第一个，策划与玩家都不知道。
///
/// 断言要点名"定位不唯一"，因为 0 与 >1 的修法完全不同：
/// 前者是角色位写错，后者是条件不够窄。报同一句话等于让策划自己猜。
#[test]
fn 起手定位不唯一会被加载期拒绝() {
    let mut c = config();
    c.validate().expect("基线配置应当通过");

    let role = {
        // 找一项带收窄条件的，把它放宽到只剩角色位。
        // 2026-12-03 起 `start_deck` 默认为空（起手只发装备牌）。
        // 这条守的是"收窄条件不足必须报错"，不是"配置里恰好有一项带收窄"，
        // 所以先造一项——否则它会红在一个与判据无关的 `.expect` 上。
        if c.shop.start_deck.is_empty() {
            c.shop.start_deck.push(tog_config::shop::StartCardCfg {
                pantheon: "Metal".to_string(),
                role: "Support".to_string(),
                rank: Some(2),
                proto: None,
                count: 1,
            });
        }
        let item = c
            .shop
            .start_deck
            .iter_mut()
            .find(|d| d.rank.is_some() || d.proto.is_some())
            .expect("起手卡组应有至少一项带收窄条件（否则 U9 没修）");
        item.rank = None;
        item.proto = None;
        item.role.clone()
    };

    let err = c.validate().expect_err("放宽到只剩角色位后必须报错");
    let msg = err.to_string();
    assert!(msg.contains("定位不唯一"), "报错没说清是定位不唯一：{msg}");
    assert!(
        msg.contains(&role),
        "报错没带上是哪个角色位（{role}）：{msg}"
    );
}

/// 同名卡的额外等级不能盖过香火主轴。
///
/// 同名卡是"把一尊神往上抬一点"的补充手段，香火买全队等级才是主轴。
/// 两者的区别在于**口径**：同名卡是定点加成，香火是平均加成；
/// 而团队战力读的是平均倍率——定点加成在平均口径下永远更划算。
/// 所以只要同名卡能给的等级逼近一幕的成长幅度，最优解就会变成
/// "只买同名卡、不管香火"，而那条路上没有"整队变强"的体验。
#[test]
fn 同名卡加成不盖过香火主轴() {
    let c = config();
    let pools = &c.shop.pools;
    assert_eq!(
        pools.same_name_levels, 8,
        "同名卡 +8 级与 docs/16 §4.5 不符"
    );
    assert_eq!(
        pools.same_name_max_stacks, 3,
        "同名卡上限 3 次（第三次即觉醒）与 docs/16 §4.5 不符"
    );
    assert!(
        pools.same_name_max_stacks < pools.hero_hold_cap,
        "叠加上限 {} 不小于持有上限 {}：最后一张打出去必然溢出",
        pools.same_name_max_stacks,
        pools.hero_hold_cap
    );
    assert!(
        (pools.awake_pv_mult - 1.2).abs() < 1e-6,
        "觉醒乘区 {} 与 docs/16 §4.5.3 的 1.20 不符",
        pools.awake_pv_mult
    );

    // 一幕里香火能把全队抬高几级。这是"主轴"的量级。
    let start = u64::from(c.economy.faith.start_faith);
    let act1 = c.run_plan(1).expect("幕一应能装配").faith_total();
    let climb = level_for_faith(&c, start + act1).saturating_sub(level_for_faith(&c, start));
    let bonus = pools.same_name_levels * u16::from(pools.same_name_max_stacks);
    assert!(
        climb > 0,
        "幕一香火没能把全队抬高一级：这一局的成长链条是断的"
    );
    assert!(
        bonus < climb,
        "同名卡叠满给 {bonus} 级，而幕一香火才抬 {climb} 级：主次颠倒了"
    );
}

/// 战技：32 尊神都要有，同 (阶位, 原型) 组内不得重样，五门都要有人用。
///
/// # 这条测试在守什么
///
/// `docs/18 §6.12` 之前，一尊神进战斗只带 `proto` + 等级折算的属性，
/// 于是 32 尊神只有 6 种打法：同阶同原型的两尊（老子 / 尼约德，同为 5 阶法师，
/// 属性逐位相同）在战斗里可以二进制位互换。卡面写着两个名字，打起来一模一样。
///
/// 战技把"节奏"补进去，而**同组重样就等于没补**——所以这一条必须是硬断言，
/// 不能是"提醒一下"。
#[test]
fn 每尊神都有战技且同阶位同原型不超两张同门() {
    use std::collections::{BTreeMap, HashMap};

    let c = config();
    let mut used: BTreeMap<&str, u32> = BTreeMap::new();
    let mut triple: HashMap<(u8, String, &str), Vec<&str>> = HashMap::new();
    let mut total = 0;

    for p in &c.factions.pantheons {
        for g in &p.gods {
            let art = g.art.to_art();
            *used.entry(art.name()).or_default() += 1;
            total += 1;
            triple
                .entry((g.rank, format!("{:?}", g.proto), art.name()))
                .or_default()
                .push(g.name.as_str());
        }
    }
    // 【S2 后半段】116：中立卡同样进战斗、同样有 (阶位,原型,战技) 三元组，
    // 若把它们排除在这张表外，某组可能从 6 涨到 8 而没有任何东西报警。
    assert_eq!(total, 116);

    // 【S2 口径】同一 (阶位, 原型, 战技) 最多 2 张。
    //
    // S1 要求"同阶同原型不得共用战技"（完全不许重复）。108 之后那条
    // **算术上不可能**：一阶刺客有 9 尊，战技只有 5 门，鸽笼原理直接否掉。
    // 硬留着那条断言，唯一的下场是有人把它删掉——所以换成一条能成立的：
    // 5 门 × 2 = 10 ≥ 9，最挤的那一组也放得下。
    for ((rank, proto, art), names) in &triple {
        assert!(
            names.len() <= 2,
            "{rank} 阶 {proto} 的「{art}」有 {} 张 {names:?}——\
             这几尊进战斗后完全一样，卡面写多个名字没有意义",
            names.len()
        );
    }

    // 五门都要有人用：少一门就是配置里的一条死档，卡面上写"五门"却是四门。
    for art in tog_core::Art::ALL {
        let n = used.get(art.name()).copied().unwrap_or(0);
        assert!(n > 0, "战技「{}」没有任何神使用", art.name());
    }
}

/// Lv1 可抽池必须够宽：12 尊，且六原型都在。
///
/// # 为什么量的是"池子有多宽"，不是"牌有多强"
///
/// Lv1 商店一次出三张候选（`economy.ron` 的 `candidates`）。池子只有 8 尊、
/// 且集中在两三个原型上时，三选一里"同一个原型出现两次"是常态——
/// 玩家看到的三张牌在战斗里是同一尊，选择是假的。
///
/// 2026-12-02：4 尊 3 阶辅助降到 2 阶，池子 8 → 12。
/// 降的不是强度（阶位只决定"能不能刷到"，价格一律 3 体力），是**可达性**。
#[test]
fn 一阶可抽池够宽() {
    use std::collections::BTreeMap;
    let c = config();
    let cap = c
        .pilot
        .levels
        .iter()
        .find(|l| l.level == 1)
        .map_or(0, |l| l.rank_cap);
    assert_eq!(cap, 2, "Lv1 的阶位上限变了，这条测试的前提没了");

    let mut pool: Vec<&str> = Vec::new();
    let mut protos: BTreeMap<&str, u32> = BTreeMap::new();
    for p in &c.factions.pantheons {
        for g in &p.gods {
            if g.rank <= cap {
                pool.push(&g.name);
                *protos.entry(g.proto.name()).or_default() += 1;
            }
        }
    }
    // 【S2】15 → 58：108 尊里 1 阶 30 + 2 阶 28。
    // 【S2 后半段】58 → 60：中立 2 阶有 2 尊（王伦 / 洪教头）。
    //
    // 这个数的意义不是"凑够就好"：Lv1 的商店只出 1–2 阶，
    // 而五行羁绊第一档要**同属一行 3 尊**。池子越大，"同门撞车"越少，
    // 三选一才真的在做选择。真正卡住下限的是下面那条"每行 ≥3 尊"，
    // 而不是这个总数——总数只是它被满足后的结果。
    //
    // 中立只占 2/60 ≈ 3.3%：**刻意压得很低**。它在 Lv1 是"抽不到想要的同行卡
    // 时的第三张"，不是"开局主力"——因为 Lv1 场上还没有任何一行凑够 3 尊，
    // 借势借不到，中立在这段时间就是白板。让它在那时候频繁出现，
    // 等于教玩家"这游戏的前两回合有一半是废牌"。
    assert_eq!(pool.len(), 60, "Lv1 可抽池应是 60 尊（1 阶 30 + 2 阶 30）");
    assert!(
        protos.len() >= 5,
        "Lv1 可抽池只覆盖 {} 种原型（{protos:?}）：三选一里会反复撞同一个形状",
        protos.len()
    );
    // 每门战技在 Lv1 池里都要露过面——否则新手整局见不到其中几门。
    let arts: std::collections::BTreeSet<&str> = c
        .factions
        .pantheons
        .iter()
        .flat_map(|p| p.gods.iter())
        .filter(|g| g.rank <= cap)
        .map(|g| g.art.to_art().name())
        .collect();
    assert_eq!(arts.len(), 5, "Lv1 池里只出现了 {} 门战技", arts.len());

    // 每一行都要有 ≥3 尊低级牌：这是"开局任何一行都能凑出三人羁绊"的硬条件，
    // 也是验收②（五行的 3 人档都能成型）在配置层的版本。
    //
    // 只查五行：中立不计数，它有多少尊低阶牌都**不影响**任何一行的开局可凑性。
    // 把中立也算进来，这条断言就会变成"中立也该有 3 尊低级牌"——那是另一条
    // 完全不同的要求，而且与"中立是过渡格"的定位冲突。
    for p in c.factions.elemental() {
        let low = p.gods.iter().filter(|g| g.rank <= cap).count();
        assert!(
            low >= 3,
            "行 {} 在 Lv1 只有 {low} 尊可抽：开局凑不出同系三人，这一行的羁绊是死的",
            p.name
        );
    }
}

/// 五行羁绊的三档必须在"值得凑"和"不凑就别玩"之间。
///
/// 【S1 改动】单档（阈值 2 / 6%）→ 三档（3/5/7 → 6%/12%/20%）。
/// 三档之后，"门槛与幅度"这两个数各自都能独立配错：
/// 门槛写 2 会让一个人也算羁绊，幅度写 0.30 会让"不凑就别玩"。
#[test]
fn 五行羁绊的三档在设计区间内() {
    let c = config();
    let tiers: Vec<(u8, f32)> = c
        .factions
        .resonance
        .tiers
        .iter()
        .map(|t| (t.count, t.pct))
        .collect();
    assert_eq!(
        tiers.len(),
        3,
        "羁绊应为 3/5/7 三档（设计案 §2.6），改档数就重跑 tog-sim 的羁绊扫描"
    );
    assert_eq!(
        tiers[0],
        (3, 0.06),
        "第一档取 3 人 / 6%：门槛从 v2 的 2 抬到 3，幅度不动，是这次迁移里唯一有意的偏紧"
    );
    assert_eq!(tiers[1].0, 5);
    assert_eq!(tiers[2].0, 7);

    // 两尊不成羁绊，三尊成一档；四尊仍是一档，六尊不到七人档。
    assert!((tog_core::resonance_mult(2, &tiers) - 1.0).abs() < 1e-6);
    assert!((tog_core::resonance_mult(3, &tiers) - 1.06).abs() < 1e-6);
    assert!((tog_core::resonance_mult(4, &tiers) - 1.06).abs() < 1e-6);
    assert!((tog_core::resonance_mult(5, &tiers) - 1.12).abs() < 1e-6);
    assert!((tog_core::resonance_mult(7, &tiers) - 1.20).abs() < 1e-6);

    // 7 人档不是"不可达"，而是**要投资才够得着**：
    // 基础顶格 6 到不了 7，天赋树的阵位扩展才把人数推上去。
    // 这一条同时钉住两件事——
    //   · 基础不许偷偷涨到 7（否则第三档变免费，`+人口` 天赋当场失去价值）；
    //   · 修正确实能推到 7 以上（否则第三档是死配置，与 U6 同一个病）。
    let base = c.pilot.levels.last().expect("有满级").deploy_cap;
    assert_eq!(
        base, 6,
        "基础人口顶格应是 6：再往上要靠修正，不能白送（docs/19 §12.7 方案 A）"
    );
    let geo = c.rooms.board.geometric_capacity();
    let invested = tog_config::pilot::effective_capacity(base, [1, 1, 1], geo);
    assert_eq!(
        invested, 9,
        "基础 6 + 天赋树三格 = 9——这是设计案里\"有的棋手能到 9 人\"的那条线"
    );
    assert!(invested >= 7, "修正后仍然够不到 7，第三档羁绊就是死配置");

    // 配置里真的存在这些正修正，不是测试里凭空写的 [1,1,1]。
    // 正修正总数 = 天赋树 3 格 + 符文「兵符」1 格 = 4，顶到 10 人。
    let talent_slots = c
        .meta
        .branches
        .iter()
        .flat_map(|b| &b.nodes)
        .filter_map(|n| n.effect.deploy_delta())
        .filter(|d| *d > 0)
        .count() as i32;
    let rune_slots = c
        .meta
        .runes
        .iter()
        .filter_map(|r| r.effect.deploy_delta())
        .filter(|d| *d > 0)
        .count() as i32;
    assert_eq!(
        talent_slots + rune_slots,
        4,
        "正修正共 4 格（天赋 3 + 符文 1）；改这个数等于改人口上限的可达峰值"
    );
    assert!(
        i32::from(base) + talent_slots + rune_slots <= i32::from(geo),
        "满配人口超过几何容量，多出来的位子放不下"
    );
}

/// **证红**：把同一 (阶位, 原型, 战技) 堆到 3 张，加载期校验必须拒绝。
///
/// 没有这一条，"最多两张"只是一句注释：谁也不知道那个 `return Err`
/// 分支到底跑不跑得到。守卫要先在已知坏样本上报警，才配谈"它守住了"。
///
/// # 为什么样本是动态挑的
///
/// 名册由 `tools/gen_roster.py` 生成。写死"关胜 + 曹正"这种样本，
/// 下一次改名册就会变成"找不到这尊神"的假红——而假红比没测更糟，
/// 它教人习惯性地去改测试。
///
/// # 两个筛选条件缺一不可
///
/// `validate()` 是按顺序跑的，先炸的那一条会遮住后面所有的：
///   ① 目标 (原型, 战技) 全局 ≤5 张 → 加一张仍 ≤6，`check_factions`
///      的组合上限不会先炸；
///   ② 被改的那尊原战技全局 ≥2 张 → 挪走一张不会让那个组合空档，
///      否则报的会是"缺少某组机制签名"。
#[test]
fn 同阶位同原型同战技三张会被加载期校验拒绝() {
    use std::collections::HashMap;
    let mut c = config();
    c.validate().expect("基线配置应当通过");

    // 样本挑选整段包在一个块里：`all` 借的是 `c`，不 drop 就没法改 `c`。
    let (target, victim, art) = {
        let all: Vec<&tog_config::factions::GodCfg> = c
            .factions
            .pantheons
            .iter()
            .flat_map(|p| p.gods.iter())
            .collect();

        let mut combo: HashMap<(String, &str), usize> = HashMap::new();
        let mut triple: HashMap<(u8, String, &str), usize> = HashMap::new();
        for g in &all {
            let proto = format!("{:?}", g.proto);
            let art = g.art.to_art().name();
            *combo.entry((proto.clone(), art)).or_default() += 1;
            *triple.entry((g.rank, proto, art)).or_default() += 1;
        }

        let mut pair: Option<(&str, &str, tog_config::factions::ArtCfg)> = None;
        'outer: for g in &all {
            let proto = format!("{:?}", g.proto);
            let art = g.art.to_art().name();
            if triple
                .get(&(g.rank, proto.clone(), art))
                .copied()
                .unwrap_or(0)
                != 2
            {
                continue;
            }
            if combo.get(&(proto.clone(), art)).copied().unwrap_or(0) > 5 {
                continue;
            }
            for h in &all {
                if h.name == g.name || h.rank != g.rank || format!("{:?}", h.proto) != proto {
                    continue;
                }
                let ha = h.art.to_art().name();
                if ha == art {
                    continue;
                }
                if combo.get(&(proto.clone(), ha)).copied().unwrap_or(0) < 2 {
                    continue;
                }
                pair = Some((g.name.as_str(), h.name.as_str(), g.art));
                break 'outer;
            }
        }
        let (target, victim, art) =
            pair.expect("108 张里应存在可构造的三张同门样本（一阶刺客有 9 尊）");
        (target.to_string(), victim.to_string(), art)
    };

    for p in c.factions.pantheons.iter_mut() {
        for g in p.gods.iter_mut() {
            if g.name == victim {
                g.art = art;
            }
        }
    }

    let err = c.validate().expect_err("三张同门必须报错");
    let msg = err.to_string();
    assert!(
        msg.contains("完全一样") && msg.contains(&target) && msg.contains(&victim),
        "报错信息没说清是哪几尊：{msg}"
    );
}

/// 30 种机制签名必须全覆盖，且五门战技都不能是死档。
///
/// # 这条测试的口径换过一次，换的理由本身是信息
///
/// S1 时这条叫「战技死档在当前约束下不可达」，写的是**证明型**断言：
/// 每行 6 尊、六原型各一、(原型,战技) 全表唯一 ⇒ 每个原型恰好 5 尊 ⇒
/// 每门战技被用 6 次，**必有**，不可能为 0。那时没有任何输入能让
/// `check_arts` 里那个分支触发，把它当"已测过"是自欺。
///
/// S2 扩到 108 之后唯一性不成立了（108 > 30），于是这条重新**可测**：
/// 现在真的可以配出一门没人用的战技。断言也从"证明不可达"变回"验事实"。
#[test]
fn 三十种机制签名全覆盖且五门战技都不是死档() {
    use std::collections::HashMap;
    use tog_config::combat::ProtoKeyCfg;

    let c = config();
    let mut used: HashMap<&str, usize> = HashMap::new();
    let mut combo: HashMap<(&str, &str), usize> = HashMap::new();
    let mut total = 0;
    for p in &c.factions.pantheons {
        for g in &p.gods {
            total += 1;
            *used.entry(g.art.to_art().name()).or_default() += 1;
            *combo
                .entry((g.proto.name(), g.art.to_art().name()))
                .or_default() += 1;
        }
    }
    // 116 = 108 将 + 8 中立。分母必须用**牌池**而不是名册：
    // "一门战技占四成"说的是玩家在商店里的感知，中立卡同样会被抽到。
    assert_eq!(total, 116);

    // 五门都有人用，且没有一门吃掉超过 40% 的牌池。
    // 40% 这个上界的意义：一门战技占四成，等于"这游戏只有一种打法"，
    // 而卡面上还写着五门——那是配置在撒谎。
    for art in tog_core::Art::ALL {
        let n = used.get(art.name()).copied().unwrap_or(0);
        assert!(
            n >= 10,
            "战技「{}」只有 {n} 尊在用（牌池的 9%）",
            art.name()
        );
        assert!(
            n * 100 <= total * 40,
            "战技「{}」占 {n}/{total}，超过 40%——打法塌成一种了",
            art.name()
        );
    }

    // 30 组全覆盖：S2 验收①「可区分组合数 ≥30」在配置层的形态。
    for p in ProtoKeyCfg::ALL {
        for art in tog_core::Art::ALL {
            assert!(
                combo.get(&(p.name(), art.name())).copied().unwrap_or(0) > 0,
                "缺少 ({}, 「{}」) 这组机制签名——这类打法一张牌都没有",
                p.name(),
                art.name()
            );
        }
    }
}

#[test]
fn 防御指数越界会被加载期校验拒绝() {
    let mut c = config();
    c.validate().expect("基线配置应当通过");
    // 0.5 是**合法**的（区间是 [0,1]，留给将来"防御随等级缓慢成长"的可能性），
    // 所以证红要拿真正越界的值：1.5 会让"堆防御"变成平方增长。
    c.combat.def_growth = 1.5;
    let err = c
        .rules()
        .expect_err("def_growth = 1.5 必须被拒绝（见 check 里的理由）");
    assert!(
        err.to_string().contains("def_growth") || err.to_string().contains("防御"),
        "报错信息没点名：{err}"
    );
}

/// 敌人的五行标签必须"该有的有、不该有的没有、五行都得露面"。
///
/// # 这条守的是相克能不能真的被玩家用上
///
/// `tog-core` 那边已经验过"金克木、木克土的倍率是 1.15 / 0.90"，
/// 但那验的是公式。公式对而配置空，实机里每一场都是 ×1.0——
/// 相克就成了一个只存在于文档里的机制。三种具体坏法：
///
/// 1. **战斗房没标签**：那一房相克恒为 1.0，玩家选哪一行都一样。
/// 2. **歇脚位有标签**：那儿根本没有敌人，"敌人属火"是一句假话。
/// 3. **五行塌成两三行**：整局要么全程占便宜、要么全程吃亏，
///    相克从"战术"退化成"开局抽签"。
#[test]
fn 敌人五行按房分配且五行都露面() {
    let c = config();
    let mut fighting = 0;
    for room in &c.enemies.rooms {
        if room.kind == "none" {
            assert!(
                room.element.is_none(),
                "第 {} 房是歇脚位，不该有五行标签",
                room.room
            );
            continue;
        }
        fighting += 1;
        assert!(
            room.element.is_some(),
            "第 {} 房（{}）没有五行标签：相克在这一房恒为 1.0",
            room.room,
            room.kind
        );
    }
    assert_eq!(fighting, 12, "15 房里应有 12 个战斗位（3 个歇脚）");

    // 每一幕至少 3 种不同五行。
    //
    // 为什么是"每幕"而不是"整局"：整局 5 种很好凑，但只要某一幕只有 1–2 种，
    // 那一幕的阵容选择就退化成"选对一行、之后无脑推"。而幕是决策的单位。
    let acts = u8::try_from(c.rooms.acts.len()).unwrap_or(0);
    for act in 1..=acts {
        let mut kinds: Vec<tog_core::Element> = c
            .enemies
            .rooms
            .iter()
            .filter(|r| r.act == act && r.kind != "none")
            .filter_map(|r| r.element.map(tog_config::factions::ElementCfg::to_element))
            .collect();
        kinds.sort_by_key(|e| format!("{e:?}"));
        kinds.dedup();
        assert!(
            kinds.len() >= 3,
            "第 {act} 幕只有 {} 种敌人五行（{kinds:?}）：一幕之内阵容没有可换的余地",
            kinds.len()
        );
    }

    // 五行都得露面，且每个至少两房（整局口径）。1 房等于"没有对照组"。
    for el in tog_core::Element::ALL {
        let n = c
            .enemies
            .rooms
            .iter()
            .filter(|r| r.element.map(tog_config::factions::ElementCfg::to_element) == Some(el))
            .count();
        assert!(n >= 2, "{el:?} 只占 {n} 个战斗房，至少要 2 个才能对照");
    }
}

/// 同一房重打，敌人五行不变。
///
/// 相克若是每场随机，玩家就学不会它——赢了不知道为什么赢。
/// 五行挂在房上（而不是挂在"敌人"上）就是为了这条：
/// 重打是**带着已知答案再打一次**，不是重新抽签。
#[test]
fn 敌人五行跟着房走而不是跟着局走() {
    let c = config();
    let first: Vec<Option<tog_core::Element>> =
        (1..=15).map(|r| c.enemies.room_element(r)).collect();
    let second: Vec<Option<tog_core::Element>> =
        (1..=15).map(|r| c.enemies.room_element(r)).collect();
    assert_eq!(first, second, "同一份配置两次查询给出了不同的五行");
    assert_eq!(
        c.enemies.room_element(5),
        Some(tog_core::Element::Earth),
        "第 5 房（幕一 BOSS）应属土——金行玩家在这一房拿不到相克便宜"
    );
    assert_eq!(c.enemies.room_element(4), None, "第 4 房是商店房");
    assert_eq!(
        c.enemies.room_element(99),
        None,
        "未知房号应当是 None 而不是 panic"
    );
}

/// 人口是**表达式**，不是常数：`clamp(基础 + Σ修正, 1, 几何上限)`。
///
/// 这一条的存在理由：这条轴曾经定义了三处效果类型（`PilotEffect::DeployCap`、
/// `MetaEffect::GrantDeploySlot`、`TradeDeploySlotForStamina`），却**没有一个消费者**——
/// `Pilot::deploy_cap` 只是一行查表。后果不是"少一个功能"，是祭司这个棋手是纯收益：
/// 配置标价"人口 −1"，实拿"起手 +3 体力、每波 +1"，那一格从来没扣过。
///
/// 所以这里同时验三件事：修正真的生效、两端真的被夹住、几何上界不是 6 也不是 8。
#[test]
fn 人口是表达式且两端被夹住() {
    let c = config();
    let base = c.pilot.levels.last().expect("有满级").deploy_cap;
    let geo = c.rooms.board.geometric_capacity();

    // ① 祭司的 −1 必须真的扣掉一格。满级 6 → 5。
    let priest = c
        .pilot
        .pilots
        .iter()
        .find(|p| p.name == "祭司")
        .expect("配置里应有祭司");
    let priest_mods: Vec<i8> = priest.deploy_mods().into_iter().map(|(_, d)| d).collect();
    assert_eq!(priest_mods, vec![-1], "祭司的代价应恰好是人口 −1");
    assert_eq!(
        tog_config::pilot::effective_capacity(base, priest_mods.iter().copied(), geo),
        5,
        "满级 6 被祭司扣成 5——这条以前从来没生效过"
    );

    // ①-b 祭司真正的代价不是"少一份战力"，是**掉一个档位**。
    // 人多不加战力（god_pv 除以人数），所以那一格的痛点在羁绊：
    // 满级 5 席够得着第二档（5），永远够不着第三档（7）。
    let tier3 = c.factions.resonance.tiers.last().expect("有三档").count;
    assert!(
        base - 1 < tier3,
        "祭司满级 {}(=6-1) 席仍够到第三档（{tier3}），那它的代价就白写了",
        base - 1
    );

    // ② 负修正不能把 Lv1 压到 0：3 − 1 = 2，仍然放得下。
    assert_eq!(tog_config::pilot::effective_capacity(3, [-1], geo), 2);

    // ③ 上界是几何的：修正堆到 30 也只会停在 32，不会溢出、也不会被某个常数截在 6。
    assert_eq!(tog_config::pilot::effective_capacity(base, [30], geo), 32);

    // ④ 下界是 1：任何负修正都不能让发牌直接死。
    assert_eq!(tog_config::pilot::effective_capacity(1, [-9], geo), 1);

    // ⑤ 默认棋手（苦行僧）的代价不碰人口：它不该动基线。
    let ascetic = c
        .pilot
        .pilots
        .iter()
        .find(|p| p.name == "苦修者")
        .expect("配置里应有苦修者");
    assert!(
        ascetic.deploy_mods().is_empty(),
        "苦修者的人口修正应为空（它的代价是香火 −30%），否则默认量具的读数会自己漂"
    );
}

/// 天赋的账只认「有落点」的效果，且前后排的方向不许写反。
///
/// 这条测试盯的是两类**不会报错**的错：
/// ① 把 Pending 效果算进账 → 玩家拿到一张写着 +12% 但结算里没有的牌；
/// ② 前后排判据反了 → 「先锋」加给站得最远的两排，数值全对、卡面也对，
///    只有战报里的血量曲线看得出来。
#[test]
fn 天赋聚合账只认已实装效果且分前后排() {
    use tog_config::pilot::StatKind;

    let c = config();
    let pf = &c.pilot;

    // 淬火：全队 ATK +10%（前后排一样）
    let b = pf.talent_bonus(&["silver_forge"]);
    assert_eq!(b.stat_pct(true, StatKind::Atk), 10);
    assert_eq!(b.stat_pct(false, StatKind::Atk), 10);
    assert_eq!(b.stat_pct(true, StatKind::Def), 0, "ATK 的账不该串到 DEF");

    // 先锋：**只给前排**。这条的方向由 `pick_target` 与 `BoardShape::seat` 共同定义。
    let b = pf.talent_bonus(&["gold_vanguard"]);
    assert_eq!(b.stat_pct(true, StatKind::Atk), 20, "前排应拿到先锋的 +20%");
    assert_eq!(
        b.stat_pct(false, StatKind::Atk),
        0,
        "后排拿不到先锋——拿得到就是前后排写反了"
    );

    // 后阵：只给后排。
    let b = pf.talent_bonus(&["gold_backline"]);
    assert_eq!(b.stat_pct(false, StatKind::Mag), 20);
    assert_eq!(b.stat_pct(true, StatKind::Mag), 0);

    // 两条叠起来是相加，不是相乘：同一条腿上的百分比加成语义是"多给 30 个点"。
    let b = pf.talent_bonus(&["silver_forge", "gold_vanguard"]);
    assert_eq!(b.stat_pct(true, StatKind::Atk), 30);
    assert_eq!(b.stat_pct(false, StatKind::Atk), 10);

    // 未实装的一条都不许入账。`prism_twin`（复制最高单位）与
    // `gold_resonance`（同阵营加成）都还是 Pending。
    let b = pf.talent_bonus(&["gold_resonance", "prism_twin"]);
    assert!(
        b.is_empty(),
        "Pending 效果进了账：{b:?}——玩家会拿到一张什么都没有的牌，而日志里没有痕迹"
    );

    // 非属性的三种也要真的记上，否则"香火/刷新/手牌"三条会静默失效。
    let b = pf.talent_bonus(&["silver_tithe", "silver_thrift", "silver_slot"]);
    assert_eq!(b.faith_per_wave, 300);
    assert_eq!(b.reroll_delta, -1);
    assert_eq!(b.hand_delta, 2);
    let b = pf.talent_bonus(&["silver_edge"]);
    assert_eq!(b.crit_pp, 8, "暴击率走绝对百分点，不是乘区");
}

/// 实装盘点是**可对账的常数**，不是"看起来差不多"。
///
/// 这三个数改一次就要在这里改一次，于是任何一条天赋的状态变化都会留下痕迹。
/// 没有这条，把 Pending 悄悄改成 Live（或反过来）不会有任何东西报错——
/// 而 `check_pilot_talents` 只校验 status 与 `is_live()` 自洽，
/// 它不知道**总共有几条**该是 live 的。
#[test]
fn 天赋实装盘点是可对账的常数() {
    use tog_config::pilot::{TalentStatus, TalentTier};

    let c = config();
    let live = |tier: TalentTier| {
        c.pilot
            .talents
            .items
            .iter()
            .filter(|t| t.tier == tier && t.status == TalentStatus::Live)
            .count()
    };
    assert_eq!(
        live(TalentTier::Silver),
        11,
        "银档 11 条应全部实装（2026-12-08 新增「勤学」，见 docs/29 §7）"
    );
    assert_eq!(
        live(TalentTier::Gold),
        2,
        "金档只有「先锋」「后阵」两条有落点——囤积因\"余额本来就全额结转\"已改回 Pending"
    );
    assert_eq!(
        live(TalentTier::Prism),
        1,
        "彩档只有「赊账」有落点（选牌那一刻降神火上限换体力）；\
         其余四条在等复制/波内升级/阵亡钩子/商店阶位"
    );
}

/// 棋手改写的实装盘点：8 条里 4 条有落点。
///
/// # 为什么这个数必须被钉住
///
/// 2026-12-03 之前，8 条 `PilotEffect` 里只有 `DeployCap` 有消费者——
/// 四位棋手三位"只有收益没代价"或反之。那不是"少做了点功能"，
/// 是**配置在说谎**：`pilot.ron` 写着"起手 −4 体力"，玩家一分没少。
///
/// 钉住总数的意义与天赋那张盘点表相同：接线的进度必须可对账。
/// 加一条落点要改这个数，而改这个数的人会被迫读一遍这段注释。
#[test]
fn 棋手效果实装盘点是可对账的常数() {
    use tog_config::pilot::PilotEffect as E;

    // 每个变体各举一个实例（占位数值不影响 `is_live`）。
    let all = [
        E::FaithPct(-30),
        E::TagsPerGod(1),
        E::DeployCap(-1),
        E::StaminaStart(-4),
        E::StaminaPerTurn(1),
        E::GearSlotsPerGod(-1),
        E::FreeSwapPerRoom(1),
        E::ReforgeFree,
    ];
    assert_eq!(all.len(), 8, "PilotEffect 的变体数变了，这张盘点表要重写");
    let live: Vec<&E> = all.iter().filter(|e| e.is_live()).collect();
    assert_eq!(
        live.len(),
        4,
        "已实装的是 DeployCap / StaminaStart / StaminaPerTurn / ReforgeFree；\
         另外 4 条的另一半还没建（词条槽、香火百分比口径、装备槽每神、免费换位）"
    );
    // 逐条点名，而不是只数个数：只数个数的话，"把 A 的落点删了、给 B 补一个"
    // 也能让这条测试保持绿色，而那正是最坏的一种回归。
    assert!(
        !E::FaithPct(-30).is_live(),
        "香火百分比：苦修者的收益（词条槽）不在，先不接代价"
    );
    assert!(!E::TagsPerGod(1).is_live(), "词条槽至今只是显示用的数");
    assert!(
        E::DeployCap(-1).is_live(),
        "人口：sync_roster_capacity 读它"
    );
    assert!(E::StaminaStart(-4).is_live(), "起手体力：装配与重开都读它");
    assert!(
        E::StaminaPerTurn(1).is_live(),
        "每回合体力：start_round 读它"
    );
    assert!(
        !E::GearSlotsPerGod(-1).is_live(),
        "装备槽每神：游方僧的收益（换位限制）不在"
    );
    assert!(
        !E::FreeSwapPerRoom(1).is_live(),
        "换位本来就是免费的，写出来等于没写"
    );
    assert!(E::ReforgeFree.is_live(), "淬炼免费：upgrade_once 读它");
}

/// 每位棋手的改写**要么两侧全接，要么两侧全不接**。
///
/// 这条与 `check_pilot` 里那条校验同源，但存在理由不同：校验拦的是
/// "配置被人改坏"，这条钉的是"当前这一组棋手到底谁活着"。
/// 只接一侧的棋手既不是做完了也不是没做——它是一张单边兑付的合同。
#[test]
fn 棋手改写两侧的实装程度必须一致() {
    use tog_config::pilot::PilotId;

    let c = config();
    let mut wired = Vec::new();
    let mut dormant = Vec::new();
    for id in PilotId::ALL {
        let p = c.pilot.pilot(id).expect("四位棋手齐");
        let (cost, gain) = p.live_axes();
        let fully = cost.len() == p.cost.len() && gain.len() == p.gain.len();
        let none = cost.is_empty() && gain.is_empty();
        assert!(
            fully || none,
            "{} 只接了一半：代价 {}/{}、收益 {}/{} 已实装",
            p.name,
            cost.len(),
            p.cost.len(),
            gain.len(),
            p.gain.len()
        );
        if fully {
            wired.push(p.name.as_str());
        } else {
            dormant.push(p.name.as_str());
        }
    }
    assert_eq!(
        wired,
        vec!["穿越者", "祭司", "守炉人"],
        "已接线的是穿越者（起手 −2 换神火上限 +1）、祭司（人口 −1 换体力）\
         与守炉人（起手 −4 换淬炼免费）；顺序跟着 PilotId::ALL，换了顺序要一起改"
    );
    assert_eq!(
        dormant,
        vec!["苦修者", "游方僧"],
        "这两位两侧都没接。默认棋手自 2026-12-03 起是穿越者（两侧都接），\
         所以量具基线的护栏改由「穿越者确实改了数」这条测试来守"
    );
}

/// 只接一半的棋手会被校验拦住。
///
/// 这条测的是**校验本身**，不是配置：把苦修人的收益换成一条已实装的效果，
/// 它就成了"只接收益"——而那正是本轮之前四位棋手里三位的状态。
/// 若校验不拦，下一次有人只接代价时也不会有人知道。
#[test]
fn 只接一半的棋手会被校验拦住() {
    use tog_config::pilot::{PilotEffect, PilotId};

    let mut c = config();
    let ascetic = c
        .pilot
        .pilots
        .iter_mut()
        .find(|p| p.id == PilotId::Ascetic)
        .expect("苦修者在表里");
    // 代价仍是 `FaithPct(-30)`（未实装），收益换成一条已实装的。
    ascetic.gain = vec![PilotEffect::StaminaStart(3)];
    let err = c.validate().expect_err("单边兑付必须被拦住");
    let msg = err.to_string();
    assert!(msg.contains("只接了一半"), "{msg}");
    assert!(msg.contains("苦修者"), "{msg}");
}

/// 池子：排除已拿的，但**保留 Pending**。
#[test]
fn 天赋池排除已拿但保留待实装() {
    use tog_config::pilot::{TalentStatus, TalentTier};

    let c = config();
    let all = c.pilot.talent_pool(TalentTier::Gold, &[]);
    assert_eq!(all.len(), 9, "金档应有 9 条");

    let after = c.pilot.talent_pool(TalentTier::Gold, &["gold_vanguard"]);
    assert_eq!(after.len(), 8);
    assert!(
        after.iter().all(|t| t.id != "gold_vanguard"),
        "已拿的不该再出现"
    );

    assert!(
        after.iter().any(|t| t.status == TalentStatus::Pending),
        "Pending 必须留在池子里：金档只有 2 条 live，滤掉之后三选一会变成二选一，\
         而彩档会一张都抽不出来——那等于告诉玩家\"你的升级没了\""
    );
}

/// 房型产出与装备获取入口必须真的接得上。
///
/// # 这条测的是"声明有没有人读"
///
/// 补这一节之前，`rooms.ron` 的 `grants` 和 `equipment.ron` 的 `materials[].drops`
/// 都只是 RON 里的字：结构体里没有对应字段，serde 静默忽略，
/// 于是"装备零入口"这件事在配置里看起来完全正常——每个房型都写着它给什么。
///
/// 所以这里不测数值，测**通路**：每一种材质都必须至少有一个房型会掉它，
/// 且每一个"给基础件"的房型都必须真的能在掉落表里找到东西。
#[test]
fn 每种材质都进得了游戏() {
    use std::collections::HashSet;
    let c = config();
    let rooms: HashSet<&str> = c.rooms.room_types.iter().map(|r| r.id.as_str()).collect();

    for m in &c.equipment.materials {
        assert!(!m.drops.is_empty(), "{} 没有任何掉落房型", m.name);
        for d in &m.drops {
            assert!(
                rooms.contains(d.as_str()),
                "{} 的 drops 写着 `{d}`，而 room_types 里没有这个房型",
                m.name
            );
        }
        let targets = c.equipment.forge_targets(&m.id);
        assert_eq!(
            targets.len(),
            usize::from(m.forge_dirs),
            "{} 的 forge_dirs = {}，成装却 {} 件",
            m.name,
            m.forge_dirs,
            targets.len()
        );
    }

    // 反过来：写了"给基础件"的房型，必须真有材质在那里掉。
    for r in &c.rooms.room_types {
        if r.grants
            .contains(&tog_config::rooms::GrantCfg::BasicGearForge)
        {
            assert!(
                !c.equipment.materials_dropping(&r.id).is_empty(),
                "{} 声明给基础件，但没有任何材质写它会在这里掉",
                r.name
            );
        }
    }
}

/// 未接线的产出清单必须与 `docs/18 §6` 的债务表逐条对得上。
///
/// # 为什么用一条硬编码的断言
///
/// 这条看起来像"把实现抄了一遍"，但它拦的正是最容易发生的事：
/// **实现了一条产出，却没更新债务表**，或者反过来——债务表写着"未实现"，
/// 而代码其实已经接了。两种都会让人按错误的现状做决定。
///
/// 白名单变更时这里会红，于是改的人必须同时改 `docs/18 §6` 第 13 条。
/// 这不是形式主义：`docs/18` 的 21 条断链里有好几条就是"文档说已闭合、
/// 代码里其实还是死的"。
#[test]
fn 未接线产出清单与债务表对得上() {
    use tog_config::rooms::GrantCfg;
    let c = config();
    let got = c.unwired_grants();
    assert_eq!(
        got,
        vec![
            GrantCfg::AdvancedGear,
            GrantCfg::CursedGear,
            GrantCfg::God,
            GrantCfg::Tag,
            GrantCfg::BuyWithStamina,
            GrantCfg::AltarSacrifice,
            GrantCfg::GodChoice3,
        ],
        "未接线产出的清单变了：先确认代码真的接了，再改 docs/18 §6 第 13 条"
    );
}

/// 默认棋手必须有开场白，其余四位必须没有。
///
/// # 这条在守什么
///
/// 穿越者的设定（1997 年生 / 108 张卡 / 嘉祐三年）唯一的载体就是这段文本。
/// 它在 2026-12-03 之前只活在 `pilot.ron` 的注释里——注释不会被打印，
/// 所以"第一局有代入感"这件事当时没有任何证据。
///
/// 后半句同样是断言：给其余四位各写一段开场白，会把第一局那一段的重量稀释掉。
/// 他们本来就是这个世界的人，不需要解释来处。
#[test]
fn 默认棋手有开场白其余没有() {
    use tog_config::pilot::PilotId;

    let c = config();
    let default = c
        .pilot
        .pilot(PilotId::default_pilot())
        .expect("默认棋手必须在配置里");
    let intro = default.intro.as_deref().unwrap_or("");
    assert!(!intro.trim().is_empty(), "默认棋手缺开场白");
    assert!(
        intro.contains("一百零八"),
        "开场白要落在那 108 张卡上，否则它和任何一个穿越故事没有区别：{intro}"
    );

    for id in PilotId::ALL {
        if id == PilotId::default_pilot() {
            continue;
        }
        assert!(
            c.pilot.pilot(id).is_some_and(|p| p.intro.is_none()),
            "{id:?} 不该有开场白"
        );
    }
}

#[test]
fn 提示时长按阅读负担递增() {
    let c = config();
    let t = &c.ui.toast;

    // 这条断言守的是**顺序**，不是三个数字本身（`docs/43 §2`）。
    // 拒绝提示附带一条"接下来该怎么做"，玩家此刻正在疑惑，读得比平常慢；
    // 觉醒一局只发生几次，停短了玩家会错过，而错过没有第二次。
    // 哪天有人把 awake 调到比 info 还短，它就不再是"庆祝"，
    // 只是又一条流水账——那种改动必须在这里被看见一次。
    assert!(
        t.info < t.refused,
        "拒绝提示必须比普通提示停得久（info {} / refused {}）",
        t.info,
        t.refused
    );
    assert!(
        t.refused < t.awake,
        "觉醒提示必须停得最久（refused {} / awake {}）",
        t.refused,
        t.awake
    );

    // 绝对值也要钉一下，但钉的是**量级**不是数值：三个数都在
    // "一秒以上、五秒以内"这个区间里，说明它们还是"提示"。
    // 全部挤到 0.5 秒或全部拉到 8 秒，上面两条顺序断言照样通过。
    for (name, v) in [("info", t.info), ("refused", t.refused), ("awake", t.awake)] {
        assert!(
            (1.0..=5.0).contains(&v),
            "{name} = {v} 秒不在「人类读得完」的量级里（1..=5）"
        );
    }
}
