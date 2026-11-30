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
fn 全部七个文件都能加载() {
    let c = config();
    assert_eq!(c.grades.schema_version, 1);
    assert_eq!(c.combat.schema_version, 1);
    assert_eq!(c.enemies.schema_version, 1);
    assert_eq!(c.rooms.schema_version, 1);
    assert_eq!(c.economy.schema_version, 1);
    assert_eq!(c.equipment.schema_version, 1);
    assert_eq!(c.factions.schema_version, 2);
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
