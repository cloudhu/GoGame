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
fn 全部十个文件都能加载() {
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
    assert_eq!(c.equipment.schema_version, 4);
    assert_eq!(c.factions.schema_version, 2);
    assert_eq!(c.meta.schema_version, 1);
    assert_eq!(c.pilot.schema_version, 1);
    assert_eq!(c.shop.schema_version, 1);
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
fn 八阵营各四神且都有核心() {
    let c = config();
    assert_eq!(c.factions.pantheons.len(), 8);
    for p in &c.factions.pantheons {
        assert_eq!(p.gods.len(), 4, "阵营 {} 神祇数不对", p.id);
        assert!(p.god_by_role("Core").is_some(), "阵营 {} 缺 Core", p.id);
        assert!(p.god_by_role("Tactic").is_some(), "阵营 {} 缺 Tactic", p.id);
    }
    // 儒释道三系在配置里，且名字是最终采用的版本
    let confucian = c
        .factions
        .pantheons
        .iter()
        .find(|p| p.id == "Confucian")
        .expect("应有儒门");
    assert_eq!(confucian.name, "儒");
    assert_eq!(
        confucian.god_by_role("Core").map(|g| g.name.as_str()),
        Some("孔子")
    );
}

#[test]
fn 棋盘尺寸来自配置而不是代码() {
    let c = config();
    assert_eq!(c.rooms.board.rows, 8);
    assert_eq!(c.rooms.board.cols, 8);
    assert_eq!(c.rooms.board.max_deployed, 6);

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

    // docs/16 §1.3：8（起手）+ 22 波 × 3 = 74
    let base = st.start + 22 * st.per_turn;
    // 中位局：买 14 张 + 刷 8 次 + 买 8 次经验
    let spend = 14 * st.card_cost + 8 * st.reroll_cost + 8 * st.xp_cost;
    assert!(spend <= base, "中位局花 {spend} > 投放 {base}");
    assert!(
        base - spend <= 12,
        "余额 {} 太多，说明这笔账没算紧",
        base - spend
    );

    // 注入拉满、且仍保留同样的刷新与经验预算后，能买的卡数不该超过
    // 一局的平均抽数（8 次刷新 × 3 候选 = 24）。超过就是"有钱没货"。
    let spendable = base + st.inject_cap - 8 * st.reroll_cost - 8 * st.xp_cost;
    let max_cards = spendable / st.card_cost;
    assert!(
        max_cards <= 24,
        "注入 {inject} 后能买 {max_cards} 张，超过 24 抽；\
         多出来的体力无处可花，等于没有上限",
        inject = st.inject_cap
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
    assert_eq!(cost("buy_xp"), st.xp_cost as u8, "买经验价不一致");

    // 一次买牌的价格必须等于一回合的恢复量，否则"每回合一张牌"不成立
    assert_eq!(
        st.card_cost, st.per_turn,
        "买牌 {} != 每回合恢复 {}，节奏会被打破",
        st.card_cost, st.per_turn
    );
}

// ── 局外表：天赋树 / 符文 / 棋手铭文（docs/05 §4.5、§5）──────
//
// 这组测试的存在理由：`meta.ron` 从写出来到 2026-12-01 一直没被解析过，
// 于是攒下三处错误（符文池解锁 14 个而符文只有 10 枚、`pantheon: Norse`
// 不是八个阵营之一、32 节点价格无人对账）。断言放在这里，是为了让它
// 不会再悄悄回去变成一份"看起来很有道理"的文本。

/// 12 枚铭文，4 位棋手各 3 枚，且三层各一枚。
#[test]
fn 铭文十二枚且每棋手三层齐() {
    use std::collections::HashSet;
    use tog_config::meta::InscriptionLayer;
    use tog_config::pilot::PilotId;

    let c = config();
    let list = &c.meta.inscriptions;
    assert_eq!(list.len(), 12, "铭文应为 4 棋手 × 3 枚");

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
    assert_eq!(variants.len(), 4);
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
fn 三十二尊神的原型分布与设计表一致() {
    use std::collections::BTreeMap;
    use tog_config::combat::ProtoKeyCfg;

    let c = config();
    let mut count: BTreeMap<&str, u32> = BTreeMap::new();
    let mut total = 0;
    for p in &c.factions.pantheons {
        for g in &p.gods {
            // 这一行是游戏层 `init_cards` 里那句 `panic!` 的反面：
            // 只要这里能过，`prototype(god.proto)` 就一定拿得到值。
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
    assert_eq!(total, 32, "应有三十二尊神");
    assert_eq!(ProtoKeyCfg::ALL.len(), 6);
    assert_eq!(count.get("法师"), Some(&8), "法师数量与 docs/17 §4 不符");
    assert_eq!(count.get("辅助"), Some(&6));
    assert_eq!(count.get("坦克"), Some(&6));
    assert_eq!(count.get("游侠"), Some(&6));
    assert_eq!(count.get("战士"), Some(&3));
    assert_eq!(count.get("刺客"), Some(&3));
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
        }
        assert!(
            p.max_hp > 0.0 && p.atk_speed > 0.0,
            "原型 {} 缺基础项",
            p.key.name()
        );
    }
}

/// 纯推进的到达波次必须与 `docs/16 §1.2` 一致。
///
/// 这条与 `tog-sim pilot` 的对账段是同一件事，但作用不同：
/// 模拟器要人记得去跑，CI 每次都跑。若有人把 `xp_to_next` 或 `xp_per_wave`
/// 改了一位，那张"到达波次"表会集体失效——而那张表是
/// "Lv6 纯推进不可达"这条设计的**全部**证据。
#[test]
fn 棋手纯推进的到达波次与设计表一致() {
    use std::collections::BTreeMap;
    use tog_core::pilot::PilotProgress;

    let c = config();
    let curve: Vec<u32> = c.pilot.levels.iter().map(|l| l.xp_to_next).collect();
    let mut p = PilotProgress::new();
    let mut reached: BTreeMap<u8, u32> = BTreeMap::new();
    for wave in 1..=30u32 {
        for up in p.add_xp(c.pilot.xp_per_wave, &curve) {
            reached.entry(up.level).or_insert(wave);
        }
    }
    assert_eq!(reached.get(&2), Some(&2), "Lv2 应落在第 2 波");
    assert_eq!(reached.get(&3), Some(&5), "Lv3 应落在第 5 波");
    assert_eq!(reached.get(&4), Some(&10), "Lv4 应落在第 10 波");
    assert_eq!(reached.get(&5), Some(&16), "Lv5 应落在第 16 波");
    assert_eq!(reached.get(&6), Some(&25), "Lv6 应落在第 25 波");

    // 三档局长的分界：22 波差 6 点（3 次购买 = 2 张牌），27 波白送。
    assert_eq!(c.pilot.xp_cumulative_to(6), 50);
    assert!(
        c.pilot.xp_per_wave * 22 < 50,
        "22 波纯推进若已够满级，'中位局要花 2 张牌'这个标价就不成立了"
    );
    assert!(
        c.pilot.xp_per_wave * 27 >= 50,
        "27 波纯推进若到不了满级，上限局也失去了'刚好够'的含义"
    );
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
    let want = [
        [70u32, 30, 0, 0, 0, 0],
        [50, 35, 15, 0, 0, 0],
        [35, 35, 25, 5, 0, 0],
        [20, 30, 30, 18, 2, 0],
        [10, 20, 30, 25, 13, 2],
        [5, 12, 25, 30, 20, 8],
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

/// `docs/16 §4.2` 的阶位分配：每阶神数 4/8/4/6/5/5，每阵营跨度 ≥ 3。
///
/// 跨度那条不是审美：阵营锁定之后，若某阵营四尊神全挤在 4–6 阶，
/// 棋手 Lv1 就凑不出一套阵容，那是死局而不是难度。
#[test]
fn 阶位分配与设计稿一致() {
    let c = config();
    let mut per_rank = [0u32; 6];
    let mut total = 0u32;
    for p in &c.factions.pantheons {
        let ranks: Vec<u8> = p.gods.iter().map(|g| g.rank).collect();
        let lo = ranks.iter().copied().min().unwrap_or(0);
        let hi = ranks.iter().copied().max().unwrap_or(0);
        assert!(
            hi - lo >= 3,
            "阵营 {} 的阶位只有 {}–{}，跨度不足 3",
            p.id,
            lo,
            hi
        );
        for r in ranks {
            assert!((1..=6).contains(&r), "{} 的阶位 {r} 越界", p.id);
            per_rank[usize::from(r) - 1] += 1;
            total += 1;
        }
    }
    assert_eq!(total, 32);
    // 2026-12-02：4 尊 3 阶辅助降到 2 阶（Lv1 可抽池 8 → 12）。
    assert_eq!(per_rank, [4, 8, 4, 6, 5, 5], "每阶神数与设计稿不符");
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
fn 同系共鸣覆盖八阵营且都是真阵营() {
    let c = config();
    let ids: Vec<&str> = c.factions.pantheons.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids.len(), 8);
    assert_eq!(c.equipment.resonance.len(), 8, "每个阵营都该有一条共鸣");
    for key in c.equipment.resonance.keys() {
        assert!(
            ids.contains(&key.as_str()),
            "共鸣 key {key} 不是八阵营之一（合法的有 {ids:?}）"
        );
    }
    // 装备的 pantheon 与共鸣共用同一套 id，也要一起验。
    for g in &c.equipment.gear {
        assert!(
            ids.contains(&g.pantheon.as_str()),
            "{} 的神系 {} 不是八阵营之一",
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

/// 全队槽位必须小于库存：不然"选三件"变成了"全部穿上还差两个位置"。
///
/// 这条不是算术检查，是**取舍检查**。`docs/18 §6.0b` C 行的验收要穷举 20 选 3，
/// 而 20 选 3 只有意义的前提是 3 < 20 且 3 远小于 20。
/// 如果哪天有人把 per_team 调到 18（"六神各三件"的另一种写法），
/// 组合数还是 1140，但它描述的已经不是同一件事了——玩家没有选择，
/// 只是按顺序把槽填满。
#[test]
fn 全队槽位必须真能构成取舍() {
    let c = config();
    let s = &c.equipment.slots;
    assert!(
        usize::from(s.per_team) < c.equipment.gear.len(),
        "全队 {} 槽 vs {} 件库存：槽位不少于库存等于没有选择",
        s.per_team,
        c.equipment.gear.len()
    );
    assert!(
        usize::from(s.per_team) >= 1,
        "全队槽位为 0 会让整个装备系统静默失效"
    );
    // 上界：人头装得下的量。写 18 的第二条理由是它超过 6 尊神 × 3 槽没有意义。
    let cap = u32::from(s.per_god) * u32::from(c.rooms.board.max_deployed);
    assert!(
        u32::from(s.per_team) <= cap,
        "全队 {} 槽超过「每神 {} × 上阵上限 {}」= {cap}",
        s.per_team,
        s.per_god,
        c.rooms.board.max_deployed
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
fn 起手卡组放得下且含一对同名() {
    let c = config();
    let deck = &c.shop.start_deck;
    let total: u32 = deck.iter().map(|d| u32::from(d.count)).sum();
    let cap = u32::from(c.pilot.level(1).deploy_cap);
    assert!(total >= 2, "起手只有 {total} 张牌：布阵没有选择");
    assert!(
        total <= cap,
        "起手 {total} 张牌超过 Lv1 的人口上限 {cap}：开局就有牌放不下"
    );
    assert!(
        deck.iter().any(|d| d.count >= 2),
        "起手卡组没有一对同名：第一局里看不到合成"
    );
    assert_eq!(
        total,
        c.shop
            .start_deck
            .iter()
            .map(|d| u32::from(d.count))
            .sum::<u32>(),
        "张数自洽"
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
fn 每尊神都有战技且同阶同原型不重样() {
    use std::collections::{BTreeMap, HashMap};

    let c = config();
    let mut used: BTreeMap<&str, u32> = BTreeMap::new();
    let mut groups: HashMap<(u8, String), &str> = HashMap::new();
    let mut total = 0;

    for p in &c.factions.pantheons {
        for g in &p.gods {
            let art = g.art.to_art();
            *used.entry(art.name()).or_default() += 1;
            total += 1;

            let key = (g.rank, format!("{:?}", g.proto));
            if let Some(other) = groups.get(&key) {
                assert_ne!(
                    *other,
                    art.name(),
                    "{} 与另一尊同为 {} 阶 {:?} 的神都带「{}」：它们仍然逐位可互换",
                    g.name,
                    g.rank,
                    g.proto,
                    art.name()
                );
            } else {
                groups.insert(key, art.name());
            }
        }
    }
    assert_eq!(total, 32);
    // 五门都要有人用：少一门就是配置里的一条死档，卡面上写"五门"却是四门。
    for art in tog_core::Art::ALL {
        let n = used.get(art.name()).copied().unwrap_or(0);
        assert!(n > 0, "战技「{}」没有任何神使用", art.name());
    }
    // 不要求均匀，但任何一门占掉三分之一以上都说明分配时没在想节拍。
    for (name, n) in &used {
        assert!(*n >= 3, "战技「{name}」只有 {n} 尊神在用，太偏了");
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
    assert_eq!(pool.len(), 12, "Lv1 可抽池应是 12 尊，实际 {pool:?}");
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
}

/// 阵营共鸣的数值必须在"值得凑"和"不凑就别玩"之间。
#[test]
fn 阵营共鸣的门槛与加成在设计区间内() {
    let c = config();
    let res = c.factions.resonance;
    assert_eq!(res.threshold, 2, "共鸣门槛改了就重跑 tog-sim 的共鸣扫描");
    assert!(
        (res.pct - 0.06).abs() < 1e-6,
        "共鸣加成与 docs/18 §6.12 不符"
    );

    // 一尊不成共鸣，两尊才成；再多不再叠。
    assert!((tog_core::resonance_mult(1, res.threshold, res.pct) - 1.0).abs() < 1e-6);
    assert!((tog_core::resonance_mult(2, res.threshold, res.pct) - 1.06).abs() < 1e-6);
    assert!((tog_core::resonance_mult(4, res.threshold, res.pct) - 1.06).abs() < 1e-6);
}

/// **证红**：把同组两尊神改成同一门战技，加载期校验必须拒绝。
///
/// 没有这一条，"同组不重样"只是一句注释：谁也不知道那个 `return Err` 分支
/// 到底跑不跑得到。守卫要先在已知坏样本上报警，才配谈"它守住了"。
#[test]
fn 同组重样会被加载期校验拒绝() {
    let mut c = config();
    c.validate().expect("基线配置应当通过");

    // 孔子（5 阶 · 辅助）与……同组没有第二尊，改成和尼约德同组：
    // 直接构造一处必然违规——把老子（5 阶 · 法师）的战技改成与尼约德相同。
    let daoist = c
        .factions
        .pantheons
        .iter_mut()
        .find(|p| p.id == "Daoist")
        .expect("八阵营里应有 Daoist");
    let laozi = daoist
        .gods
        .iter_mut()
        .find(|g| g.name == "老子")
        .expect("道家应有老子");
    laozi.art = tog_config::factions::ArtCfg::Cleave;

    let err = c.validate().expect_err("同阶同原型重样必须报错");
    let msg = err.to_string();
    assert!(
        msg.contains("老子") && msg.contains("破军"),
        "报错信息没说清是哪两尊神、哪门战技：{msg}"
    );
}

/// **证红**：一门战技没人用，加载期校验必须拒绝。
///
/// 替换表是手写的，而且刻意选成"替换后不产生同组重样"——否则报出来的会是
/// 另一条错误，这条门到底跑不跑得动仍然没被证明（一次只证一道门）。
#[test]
fn 死档战技会被加载期校验拒绝() {
    use tog_config::factions::ArtCfg;
    let mut c = config();
    let swap = [
        ("伊米尔", ArtCfg::Charge),    // 6 阶坦克组：地藏 铁壁、伊米尔 背水 → 蓄势
        ("约翰·亨利", ArtCfg::Charge), // 4 阶坦克组：荀子 铁壁 → 蓄势
        ("观音", ArtCfg::Swift),       // 2 阶辅助组：周公 破军、张道陵 蓄势 → 疾风
        ("弗雷", ArtCfg::Charge),      // 4 阶辅助组只有他自己
        ("海姆达尔", ArtCfg::Cleave),  // 1 阶游侠组：安妮 疾风 → 破军
    ];
    let mut hit = 0;
    for p in &mut c.factions.pantheons {
        for g in &mut p.gods {
            if let Some((_, art)) = swap.iter().find(|(name, _)| *name == g.name) {
                g.art = *art;
                hit += 1;
            }
        }
    }
    assert_eq!(hit, swap.len(), "替换表里有名字没对上");

    let err = c.validate().expect_err("没有任何神使用的战技必须报错");
    assert!(err.to_string().contains("背水"), "报错信息没点名：{err}");
}

/// **防御不随战力缩放**（`def_growth = 0`）。
///
/// # 这一条为什么是硬断言，不是"建议"
///
/// `run::god_pv` 把全队 PV 除以人数，设计意图是"人多每人更薄，总量不变"。
/// 这句话在 DPS 腿恒成立，在 EHP 腿**只在减伤率与 PV 无关时才成立**——
/// 因为 `MIT = DEF/(DEF+k)` 是凹函数，`DEF` 跟着 `k` 缩，`MIT` 掉得更快。
///
/// 实测（`tog-sim curve`，Lv108，同一份总 PV）：
///
/// | def_growth | 1 尊总 EHP | 6 尊总 EHP | 漂移 | 总 DPS 漂移 |
/// |---|---|---|---|---|
/// | 1.0（旧口径） | 4621 | 3334 | **−27.8%** | 0.0% |
/// | 0.0（现口径） | 3861 | 3861 | 0.0% | 0.0% |
///
/// 于是旧口径下"上 1 尊"比"上 3 尊"更强：`SIM_UNITS=1` 首遍通关 BOSS 301，
/// `SIM_UNITS=3` 要烧一点神火。**上阵是负收益**，而商店与布阵循环全在鼓励上阵。
///
/// 这也是参考表（`docs/王者万象棋英雄属性数值表.xlsx`）的做法：防御只有
/// 10/40/100/150/200 五个节点跳变、200 级封顶，1→999 级只从 20 涨到 32，
/// 而生命涨了 100 倍。**防御在他们那儿本来就是绝对值。**
#[test]
fn 防御不随战力缩放() {
    let c = config();
    assert!(
        c.combat.def_growth.abs() < 1e-6,
        "def_growth = {} 不是 0：上阵更多人会变成负收益（见本测试文档）",
        c.combat.def_growth
    );
}

/// 999 级时六原型的减伤率仍互不相同，且没有一个撞上硬上限。
///
/// # 这条守的是"后期还有六个原型"
///
/// 旧口径下 `DEF = 原型防御 × 27.39`（999 级倍率）：
/// 坦克 92 × 27.39 = 2520，刺客 38 × 27.39 = 1041——两者都越过
/// `cap = 0.75` 所需的 900，于是**全部被削平成同一个 75%**。
/// 那一刻起，"坦克"与"刺客"在防御这一项上没有区别，而这不会有任何报错。
///
/// 现口径（`def_growth = 0`）下防御是绝对值，减伤率恒定：
/// 刺客 11.2% / 法师 12.3% / 辅助 13.8% / 战士 18.9% / 坦克 23.5%。
#[test]
fn 高等级下六原型减伤仍互不相同() {
    use tog_config::combat::ProtoKeyCfg;
    let c = config();
    let rules = c.rules().expect("grades.ron 应能折成规则包");
    let level = rules.level.range().max;
    let anchor = rules.base_stats.atk;
    let margin = f64::from(c.enemies.curve.player_headroom) as f32;

    // 一局终局与长线终局各看一次；人数取 6（最容易被摊薄到"减伤归零"的档）。
    for n in [3.0f32, 6.0] {
        let mut mits: Vec<(&str, f32)> = Vec::new();
        for key in ProtoKeyCfg::ALL {
            let model = c.combat.prototype_model(key).expect("六原型齐");
            let pv = anchor * margin * rules.level.mult(level) / n;
            let st = model.stats(pv);
            let md = tog_core::combat::mitigation(st.def, st.pen, &rules.battle);
            let mr = tog_core::combat::mitigation(st.res, st.pen, &rules.battle);
            // 不能只看物防：法师与游侠的 `def` 都是 42，它们的差别在 `res`。
            // 沿用 `power.rs` 的双腿几何平均口径——那才是"这尊神耐不耐打"。
            // 只看减伤不够：法师（42/78）与辅助（48/70）的双腿减伤几乎互补，
            // 它们的差别在血量（787 vs 934）。所以比的必须是**有效血量**本身。
            let ehp = st.max_hp / ((1.0 - md) * (1.0 - mr)).sqrt();
            assert!(
                md < rules.battle.mitigation.cap - 1e-4 && mr < rules.battle.mitigation.cap - 1e-4,
                "{} 在 {level} 级 / {n} 尊时减伤撞上了上限：六原型在这一项上被削平",
                key.name()
            );
            mits.push((key.name(), ehp));
        }
        for i in 0..mits.len() {
            for j in (i + 1)..mits.len() {
                assert!(
                    (mits[i].1 - mits[j].1).abs() > 0.01,
                    "{} 与 {} 在 {level} 级 / {n} 尊时耐打程度只差 {:.2} 倍，                     已经不是两个原型了",
                    mits[i].0,
                    mits[j].0,
                    mits[i].1 - mits[j].1
                );
            }
        }
    }
}

/// **证红**：把防御指数调回 1.0，加载期校验必须拒绝。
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
