//! tests —— 流程、结算与预览数值的测试。

use super::*;
use tog_config::pilot::{StatKind, StatScope, TalentBonus, TalentEffect};

fn base(atk: f32) -> tog_core::combat::Stats {
    tog_core::combat::Stats {
        atk,
        mag: 100.0,
        max_hp: 1000.0,
        def: 100.0,
        res: 100.0,
        atk_speed: 1.0,
        crit_rate: 0.0,
        crit_dmg: 1.5,
        pen: 0.0,
    }
}

fn atk_talent(pct: i16, scope: StatScope) -> TalentBonus {
    let mut b = TalentBonus::default();
    b.add(TalentEffect::Stats {
        scope,
        stat: StatKind::Atk,
        pct,
    });
    b
}

/// 五道乘区一道都不许漏，且天赋的两个前后排分支都要真的落地。
///
/// `carve_ratio = 0.0` 让战技切出成为恒等（切出比例乘 0），
/// 于是这条测的只是"装备 + 觉醒 + 天赋三层叠起来等于逐层相乘"，
/// 而不是某个战技的定价——那是 `tog-core` 的事。
#[test]
fn 属性五道乘区一道都不许漏() {
    use tog_core::Art;
    use tog_core::combat::DamageKind;
    use tog_core::gear::{GearStat, Standing};

    let gear = [Standing::new(GearStat::Atk, 0.50)]; // +50%
    let awake_mult = 2.0; // ×2
    let talent = atk_talent(20, StatScope::All); // +20%

    let s = layered_stats(
        base(100.0),
        &StatLayers {
            art: Art::Cleave,
            kind: DamageKind::Physical,
            carve_ratio: 0.0,
            standing: &gear,
            awake: true,
            awake_mult,
            talent: &talent,
            is_front: true,
        },
    );
    // 100 × 1.5 × 2 × 1.2 = 360
    assert!(
        (s.atk - 360.0).abs() < 1e-3,
        "三层应当逐层相乘，实得 {}",
        s.atk
    );
    // 没有战技切出时，别的腿只被觉醒碰（×2），不该被天赋的 ATK 载重影响。
    assert!((s.mag - 200.0).abs() < 1e-3, "天赋的 ATK 不该串到 MAG");
}

/// 单位编号两段不重叠。
///
/// 这条钉的是 `unwrap_or(0)` 的老毛病：越界时它把编号变成 1 / 100，
/// 于是两尊单位共用一个 id——`player_ids` 里记的是 id，战报里
/// "最重一击打在单位 102"会指向两个实体，而**没有任何东西会报错**。
/// 现在编号由 `unit_id` 一处给出，己方落在 `1..100`、敌方从 100 起。
#[test]
fn 单位编号两段不重叠() {
    // 32 = 棋盘几何上限（`rooms.ron` 的 rows/2 × cols）。
    let player: Vec<u32> = (0..32).map(|i| unit_id(PLAYER_ID_BASE, i)).collect();
    let enemy: Vec<u32> = (0..32).map(|i| unit_id(ENEMY_ID_BASE, i)).collect();

    assert_eq!(player.first(), Some(&1), "己方从 1 号起");
    assert_eq!(player.last(), Some(&32));
    assert_eq!(enemy.first(), Some(&100), "敌方从 100 号起");
    assert!(
        player.iter().all(|id| *id < ENEMY_ID_BASE),
        "己方编号不许侵进敌方的段"
    );

    let mut all = player;
    all.extend(enemy);
    let uniq: std::collections::BTreeSet<u32> = all.iter().copied().collect();
    assert_eq!(uniq.len(), all.len(), "编号必须唯一：撞号的表现是血条错人");
}

/// 天赋的前后排分支：同一份账，前排吃到、后排吃不到。
///
/// 这条钉的是 `is_front` 的传参有没有接反——接反的症状是
/// 「先锋」加给了后排，而所有数值都对、日志也正常。
#[test]
fn 天赋的前后排由阵位决定() {
    use tog_core::Art;
    use tog_core::combat::DamageKind;

    let talent = atk_talent(20, StatScope::Front);
    // 两份只差 `is_front` 一个字段——这正是这条测试要的：
    // 除阵位之外一切都相同，差异只能来自阵位。
    let plain = |is_front| StatLayers {
        art: Art::Cleave,
        kind: DamageKind::Physical,
        carve_ratio: 0.0,
        standing: &[],
        awake: false,
        awake_mult: 1.0,
        talent: &talent,
        is_front,
    };
    let front = layered_stats(base(100.0), &plain(true));
    let back = layered_stats(base(100.0), &plain(false));
    assert!((front.atk - 120.0).abs() < 1e-3, "前排应 +20%");
    assert!((back.atk - 100.0).abs() < 1e-3, "后排不该 +20%");
}

/// 敌方 HUD 的血条必须与己方走同一条除法。
///
/// 这条守的是"两处各写一遍除法"：己方按自身 `max_hp` 归一、敌方若写成
/// 绝对值或者别的分母，症状是残血时两边看着死期不同——而那时玩家正在下判断。
#[test]
fn 敌方血条与行动条也走同一条除法() {
    let data = crate::data::GameData::load().expect("测试要能读到 config 目录");
    let mut enemy = Unit::new(100, Side::Enemy, 5, base(100.0), BoardPos::new(0, 2));
    // 40% 血、行动条 55/100。
    enemy.hp = enemy.stats.max_hp * 0.40;
    enemy.atb = 55.0;

    let session = BattleSession {
        battle: Battle::new(vec![enemy], data.rules.battle),
        acc: 0.0,
        room: 1,
        wave_no: 1,
        enemy_pv: 0.0,
        player_pv: 0.0,
        player_ids: Vec::new(),
    };

    let (hp, atb) = session.bars_of(100).expect("敌方 id 必须查得到");
    assert!((hp - 0.40).abs() < 1e-3, "血量比按自身上限归一，实得 {hp}");
    assert!((atb - 0.55).abs() < 1e-3, "行动条上限是 100，实得 {atb}");
    assert!(
        session.bars_of(1).is_none(),
        "敌方牌不能顺手查到玩家单位身上"
    );
}

/// 结算之后去哪：**本房还有波就整备，本房打完才上地图**。
///
/// 这条钉的是多波房里那个不显然的分叉。判据写成"路线走没走完"看起来
/// 更自然，但它在地图上永远先把游标推完——于是玩家打完第 1 波就被送回
/// 图上再选一次路，而这一步在画面上完全说得通（"我在选下一站"），
/// 只是那一站的第 2、3 波被悄悄排到了后面。
#[test]
fn 结算之后按当前波决定去哪() {
    let data = crate::data::GameData::load().expect("测试要能读到 config 目录");
    let plan = data.config.run_plan(1).expect("幕一应能装配");
    let pools = &data.config.shop.pools;
    let mut session = Session {
        run: crate::run::build_run(&plan, &data.rules),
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
    };

    // ① 刚建成：还有当前波 → 回整备接着打。
    assert!(session.run.current().is_some(), "幕一建局后必有当前波");
    assert_eq!(after_reward(Some(&session)), AppState::Ready);

    // ② 打光这一段的全部波次：没有当前波 → 上地图。
    let n = session.run.total_waves();
    for _ in 0..n {
        session.run.settle(true);
    }
    assert!(session.run.current().is_none(), "波次打光了");
    assert_eq!(after_reward(Some(&session)), AppState::Map);

    // ③ 没有局（菜单/启动瞬间）也不许留在结算页。
    assert_eq!(after_reward(None), AppState::Map);
}
