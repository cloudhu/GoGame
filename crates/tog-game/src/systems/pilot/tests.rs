//! 棋手层的护栏。
//!
//! 这个模块错一次的代价不对称：算错人口是"这一局多一个人"，
//! 算错体力是"这一局多买一张牌"，而**算错默认棋手**会让所有历史读数
//! 都不再可比。所以凡是有"必须恰好等于基线"的地方，这里逐个点名。

use super::*;
use bevy::prelude::*;
use tog_config::Config;
use tog_config::pilot::{PilotId, TalentEffect, TalentTier};
use tog_core::pilot::{MAX_LEVEL, PilotProgress};

use crate::board::{GodEntry, PantheonView, Roster};
use crate::cards::{Card, Stamina};

fn config() -> Config {
    Config::load_dir(&Config::default_dir()).expect("配置应能加载")
}

/// 造一张只关心经验被动的卡。其余字段与"谁在场上"无关，给占位值。
fn xp_card(name: &str, xp_on_level_up: u32) -> Card {
    Card {
        name: name.to_string(),
        pantheon_id: "Earth".to_string(),
        pantheon: "土".to_string(),
        pantheon_full: "山河·土德".to_string(),
        role: "战术".to_string(),
        proto: tog_config::combat::ProtoKeyCfg::Mage,
        proto_label: "法师 · 法术".to_string(),
        tag: "阵图".to_string(),
        note: String::new(),
        resonance: String::new(),
        color: Color::WHITE,
        art: tog_core::Art::Bulwark,
        rank: 4,
        cost: 3,
        is_neutral: false,
        is_core: false,
        xp_on_level_up,
    }
}

/// 造一个上阵单位。名字是唯一被读的字段（在场判定按名字）。
fn god(name: &str, id: u32) -> GodEntry {
    GodEntry {
        id,
        name: name.to_string(),
        pantheon: PantheonView {
            id: "Earth".to_string(),
            name: "土".to_string(),
            color: Color::WHITE,
            is_neutral: false,
        },
        proto: tog_config::combat::ProtoKeyCfg::Mage,
        level: 1,
        merges: 0,
        awake: false,
        rank: 4,
        art: tog_core::Art::Bulwark,
        row: 0,
        col: 0,
        is_core: false,
    }
}

/// 一局只有一波的最小 `Run`：五点火、上限五格。
///
/// 抽出来是因为它有六行参数，而两个测试各抄一遍就会漂开——
/// 而"夹具漂开"的症状是两条本该一致的断言各自通过。
fn run_fixture() -> tog_core::run::Run {
    use tog_core::level::{LevelCurve, LevelRange, LevelSegment, XpCurve};
    use tog_core::run::{RoomKind, Run, WaveSpec};

    let curve = LevelCurve::new(
        LevelRange { min: 1, max: 999 },
        &[LevelSegment {
            from: 1,
            to: 999,
            per_level: 0.006,
        }],
    )
    .expect("夹具曲线");
    Run::new(
        vec![WaveSpec {
            room: 1,
            kind: RoomKind::Battle,
            index: 1,
            total: 1,
            enemy_pv: 100,
            faith: 100,
        }],
        XpCurve {
            base: 15.0,
            per_level: 1.2,
            bonus_divisor: 12,
        },
        &curve,
        0,
    )
    .expect("夹具一局")
    .with_flame(5)
    .with_flame_cap(5)
}

fn roster_of(names: &[&str]) -> Roster {
    let mut r = Roster::empty(6);
    for (i, name) in names.iter().enumerate() {
        r.deploy(god(name, i as u32 + 1));
    }
    r
}

// ── 经验与返还 ──────────────────────────────────────────────────────────

/// 只有朱武在场才给返还；同名上两张**不叠加**。
///
/// # 为什么钉"不叠加"
///
/// 允许叠加的话，"复制同名"会成为刷经验的最优解，而合成系统
/// （`MergeBook` 的 `same_name_max_stacks`）本来就在防这件事。
/// 占位成本翻倍、收益不翻倍，玩家才没有动机去钻这个洞。
#[test]
fn 只有朱武在场才给返还且同名不叠加() {
    let c = config();
    let pool = vec![xp_card("朱武", 2), xp_card("林冲", 0)];
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);

    me.sync_xp_bonus(&roster_of(&["林冲"]), &pool, &c);
    assert_eq!(me.xp_bonus.hero, 0, "林冲没有经验被动");

    me.sync_xp_bonus(&roster_of(&["朱武"]), &pool, &c);
    assert_eq!(me.xp_bonus.hero, 2, "朱武在场，每级返还 2");

    me.sync_xp_bonus(&roster_of(&["朱武", "朱武"]), &pool, &c);
    assert_eq!(me.xp_bonus.hero, 2, "同名两张不叠加：取最大，不求和");
}

/// 天赋的「勤学」也进同一个账，且与英雄被动**相加**。
#[test]
fn 勤学天赋与英雄被动相加() {
    let c = config();
    let pool = vec![xp_card("朱武", 2)];
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    me.taken.push("silver_study".to_string());

    me.sync_xp_bonus(&roster_of(&["朱武"]), &pool, &c);
    assert_eq!(me.xp_bonus.hero, 2);
    assert_eq!(me.xp_bonus.talent, 2, "银档勤学 = 每级 +2");
    assert_eq!(me.xp_bonus.total(), 4, "两个来源相加，不是取最大");
}

/// 升一级只返还一次，返还量进**下一级**的进度。
#[test]
fn 升级返还一次且进下一级进度() {
    let c = config();
    let need = c.pilot.level(1).xp_to_next;
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    me.xp_bonus = XpBonus { hero: 2, talent: 0 };

    // 恰好够一级：升级后返还 2 点，落在 Lv2 的进度里。
    let gain = me.add_xp(need, &c);
    assert_eq!(gain.ups.len(), 1, "刚好一级，不该连锁");
    assert_eq!(me.level(), 2);
    assert_eq!(gain.refunded, 2, "一级返还 2 点");
    assert_eq!(me.progress.xp(), 2, "返还要真的进 Lv2 的进度，不能只记账");
}

/// 返还可以连锁，但**不会自举**：2 点换不来一级（最小需求 7）。
///
/// 这条钉的是"正反馈必须收敛"。若哪天有人把返还调到 ≥ 每级需求，
/// 这里会从"多升一级"变成挂死——`MAX_CHAIN` 是兜底，这条测试是预警。
#[test]
fn 返还可以连锁但不会自举() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    me.xp_bonus = XpBonus { hero: 2, talent: 2 };
    // 给足"Lv1 + Lv2"两级再多一点：Lv1→2 后返还 4，Lv2→3 后返还 4，
    // 之后 4 点不足以撑起 Lv3→4（17），连锁停在这里。
    let two = c.pilot.level(1).xp_to_next + c.pilot.level(2).xp_to_next;
    let gain = me.add_xp(two + 1, &c);
    assert_eq!(me.level(), 3, "两级本金 + 返还不足以进 Lv4");
    assert_eq!(gain.refunded, 8, "升两级 × 每级 4 点返还");
    assert!(
        gain.ups.len() <= 3,
        "连锁次数应很少，实际 {} 次",
        gain.ups.len()
    );
}

/// 满级之后返还立刻停：不能出现"经验一直涨、等级不动"的假账。
#[test]
fn 满级后不再返还() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    me.progress = PilotProgress::at_level(MAX_LEVEL);
    me.xp_bonus = XpBonus { hero: 2, talent: 2 };
    let gain = me.add_xp(100, &c);
    assert!(gain.ups.is_empty(), "满级不该再有升级事件");
    assert_eq!(gain.refunded, 0, "没升级就没有返还");
}

// ── 人口 ────────────────────────────────────────────────────────────────

#[test]
fn 一级棋手只能上三个人满级才能铺满() {
    let c = config();
    let me = Pilot::for_pilot(&c, PilotId::Ascetic);
    assert_eq!(me.deploy_cap(&c), 3, "Lv1 人口上限应与 pilot.ron 一致");
    assert_eq!(me.rank_cap(&c), 2, "Lv1 只出 1–2 阶");
    // 需求从配置读，不写死 7：曲线本身由 `config_contract` 钉，
    // 这里钉的是"Lv1 的上限与需求接得上"。
    assert_eq!(me.to_next(&c), Some(c.pilot.level(1).xp_to_next));

    let mut max = Pilot::for_pilot(&c, PilotId::Ascetic);
    max.progress = PilotProgress::at_level(MAX_LEVEL);
    assert_eq!(max.deploy_cap(&c), 6, "满级应能铺满 6 格");
    assert_eq!(max.to_next(&c), None);
}

#[test]
fn 升一级之后人口上限才涨() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    // 恰好一级：需求量从配置读，不写死
    let gain = me.add_xp(c.pilot.level(1).xp_to_next, &c);
    assert_eq!(gain.ups.len(), 1);
    assert_eq!(me.level(), 2);
    assert_eq!(me.deploy_cap(&c), 4, "Lv2 人口 4");
    assert_eq!(me.rank_cap(&c), 3, "Lv2 起能刷 3 阶");
}

/// 祭司的人口 −1 必须真的生效：满级 6 → 5。
///
/// 这条以前不可能通过——`DeployCap(-1)` 在配置里写了两轮，
/// 却从来没有消费者，祭司只拿到了体力、没付代价（docs/19 §12.6）。
#[test]
fn 祭司真的少一格人口() {
    let c = config();
    let mut priest = Pilot::for_pilot(&c, PilotId::Priest);
    priest.progress = PilotProgress::at_level(MAX_LEVEL);
    assert_eq!(priest.base_deploy_cap(&c), 6, "基础仍是 6");
    assert_eq!(priest.deploy_cap(&c), 5, "祭司的人口上限应比基础少一格");
    assert_eq!(
        priest.capacity_breakdown(&c),
        (6, -1, 5),
        "拆解应能归因到修正上，否则界面上无法解释为什么少一格"
    );
}

/// 天赋的正修正把人口推上去，且**同来源覆盖不叠加**。
///
/// 叠加会让同一枚天赋被重复应用时静默涨人口——而那不报错，
/// 只会在某局里出现一个多出来的位子。
#[test]
fn 天赋正修正推高人口且不重复叠加() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    me.progress = PilotProgress::at_level(MAX_LEVEL);
    for i in ["阵位扩展 I", "阵位扩展 II", "阵位扩展 III"] {
        me.set_capacity_mod(format!("天赋·{i}"), 1);
    }
    assert_eq!(me.deploy_cap(&c), 9, "基础 6 + 三格天赋 = 9");
    me.set_capacity_mod("天赋·阵位扩展 I", 1);
    assert_eq!(me.deploy_cap(&c), 9, "同来源应覆盖，不是叠加");
}

// ── 天赋 ────────────────────────────────────────────────────────────────

/// 升级会排一次三选一，档位跟着等级表走。
#[test]
fn 升级排一次三选一且档位跟着等级() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    assert!(me.offers.is_empty(), "Lv1 不该有待选");

    let gain = me.add_xp(c.pilot.level(1).xp_to_next, &c); // Lv1→Lv2
    assert_eq!(gain.ups.len(), 1);
    assert_eq!(me.offers.len(), 1, "升一级应排一次");
    let offer = me.pending_talent().expect("应有一次待选");
    assert_eq!(offer.tier, TalentTier::Silver, "Lv2 给银档");
    assert_eq!(offer.ids.len(), 3, "三选一 = 三张候选");
    assert_eq!(offer.level, 2);
}

/// 连升两级要排两次，而且两组候选**不许重叠**。
///
/// 重叠的后果不是崩溃：玩家从第一组选走「淬火」，第二组还摆着一张淬火，
/// 选它就是拿第二遍——而"同档不重复"是设计里的一条硬规则。
#[test]
fn 连升两级排两次且两组候选不重叠() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    // 一次给够两级：Lv1→2 与 Lv2→3 的需求之和。
    let two = c.pilot.level(1).xp_to_next + c.pilot.level(2).xp_to_next;
    let gain = me.add_xp(two, &c);
    assert_eq!(gain.ups.len(), 2, "{two} 点经验应连升两级");
    assert_eq!(me.offers.len(), 2, "两级应排两次，不许互相覆盖");

    let a = &me.offers[0].ids;
    let b = &me.offers[1].ids;
    let overlap: Vec<&String> = a.iter().filter(|id| b.contains(id)).collect();
    assert!(overlap.is_empty(), "两次候选出现重叠：{overlap:?}");
}

/// 选一张：入账、出队、并立刻进入聚合账。
#[test]
fn 选一张会记账并出队() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    me.add_xp(c.pilot.level(1).xp_to_next, &c);

    let before = me.offers.len();
    let (picked, tier) = me.pick_talent(0, &c).expect("应能选中");
    assert_eq!(me.taken, vec![picked.id.clone()], "选中的 id 必须入账");
    assert_eq!(tier, TalentTier::Silver, "Lv2 的候选是银档");
    assert_eq!(me.offers.len(), before - 1, "选完应出队");

    // 账要立刻反映出来：不需要"再启动一次"才生效。
    let bonus = me.talent_bonus(&c);
    let any = bonus.crit_pp != 0
        || bonus.faith_per_wave != 0
        || bonus.reroll_delta != 0
        || bonus.hand_delta != 0
        || bonus.stat_pct(true, tog_config::pilot::StatKind::Atk) != 0
        || bonus.stat_pct(true, tog_config::pilot::StatKind::Mag) != 0
        || bonus.stat_pct(true, tog_config::pilot::StatKind::Def) != 0
        || bonus.stat_pct(true, tog_config::pilot::StatKind::Res) != 0
        || bonus.stat_pct(true, tog_config::pilot::StatKind::Hp) != 0
        || bonus.stat_pct(true, tog_config::pilot::StatKind::AtkSpeed) != 0;
    assert!(any, "刚拿的天赋在账上是空的：{}", picked.name);
}

/// 拿过的银档不会再出现在银档候选里（跨档不受影响——但本作 id 不跨档）。
#[test]
fn 同档不会重复给已拿的() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    me.add_xp(c.pilot.level(1).xp_to_next, &c);
    let taken = me.pick_talent(0, &c).expect("应能选中").0.id.clone();

    // 越过金档直接再要一组银档候选：它不该包含已经拿过的那张。
    let again = me.make_offer(&c, 2).expect("银档池子还够");
    assert!(
        again.ids.iter().all(|id| *id != taken),
        "已拿的「{taken}」又出现在候选里"
    );
}

/// 天赋乘区真的落到属性上，且前排/后排各拿各的。
///
/// 这条测的是"接上了"，不是"数值对不对"——数值在 config 的契约测试里。
/// 两处分开的理由：乘区写错（比如乘成加法）在配置层看不出来。
#[test]
fn 天赋乘区落到属性且分前后排() {
    use tog_config::pilot::TalentBonus;
    use tog_core::combat::Stats;

    let c = config();
    let mut bonus = TalentBonus::default();
    // 直接用配置里的两条真效果，不手编数字：手编的数字会和配置漂开。
    for id in ["gold_vanguard", "silver_edge"] {
        let t = c
            .pilot
            .talents
            .items
            .iter()
            .find(|t| t.id == id)
            .expect("配置里应有这条");
        bonus.add(t.effect);
    }

    let base = |atk: f32| Stats {
        atk,
        mag: 0.0,
        max_hp: 100.0,
        def: 0.0,
        res: 0.0,
        atk_speed: 1.0,
        crit_rate: 0.0,
        crit_dmg: 1.5,
        pen: 0.0,
    };

    let mut front = base(100.0);
    bonus.apply(&mut front, true);
    assert!((front.atk - 120.0).abs() < 1e-4, "前排应 +20% ATK");
    assert!((front.crit_rate - 8.0).abs() < 1e-4, "暴击率是绝对百分点");

    let mut back = base(100.0);
    bonus.apply(&mut back, false);
    assert!((back.atk - 100.0).abs() < 1e-4, "后排不该吃到先锋");
    assert!(
        (back.crit_rate - 8.0).abs() < 1e-4,
        "暴击率对全队，不分前后"
    );

    // 空账必须是恒等：否则"没拿天赋"的局会凭空变强一点，
    // 而那点偏差会一路滚进曲线标定。
    let mut plain = base(100.0);
    TalentBonus::default().apply(&mut plain, true);
    assert!((plain.atk - 100.0).abs() < 1e-6);
    assert!((plain.crit_rate - 0.0).abs() < 1e-6);
}

// ── 装配与重开 ──────────────────────────────────────────────────────────

/// 新一局必须把棋手退回开局：等级、天赋都要清。
#[test]
fn 重开一局会清掉等级与天赋() {
    let c = config();
    let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
    me.add_xp(c.pilot.level(1).xp_to_next, &c);
    let _ = me.pick_talent(0, &c);
    assert!(me.level() > 1 && !me.taken.is_empty());

    me.reset_for_new_run(&c);
    assert_eq!(me.level(), 1, "重开应回到 Lv1");
    assert!(me.taken.is_empty(), "重开应清掉天赋");
    assert!(me.offers.is_empty(), "重开应清掉待选");
}

// ── 体力与神火 ──────────────────────────────────────────────────────────

/// 棋手的体力两条腿真的落地：起手、每回合。
///
/// # 为什么默认棋手那两行最重要
///
/// 苦修者不碰体力。它必须恰好等于 `economy.ron` 的基值——
/// 因为它是默认棋手，而**整条量具基线、每一份历史日志、
/// 每一个既有夹具都建立在那两个数上**。这一条红了意味着
/// 所有"和上一轮对得上"的读数都不再可比，而症状是
/// "曲线突然变了"，没人会想到是棋手。
#[test]
fn 体力修正按棋手落地() {
    let c = config();
    let base_start = c.economy.stamina.start;
    let base_turn = c.economy.stamina.per_turn;
    let of = |id| Pilot::for_pilot(&c, id);

    let ascetic = of(PilotId::Ascetic);
    assert_eq!(ascetic.stamina_start(&c), base_start, "苦修者不碰起手体力");
    assert_eq!(ascetic.stamina_per_turn(&c), base_turn, "也不碰每回合");

    let priest = of(PilotId::Priest);
    assert_eq!(
        priest.stamina_start(&c),
        base_start + 3,
        "祭司起手 +3（配置的 gain）"
    );
    assert_eq!(
        priest.stamina_per_turn(&c),
        base_turn + 1,
        "祭司每回合 +1——少了这一条，那 3 点在第 3 回合就花完了"
    );

    let keeper = of(PilotId::Keeper);
    assert_eq!(
        keeper.stamina_start(&c),
        base_start - 4,
        "守炉人起手 −4：只够买一张牌，这是四条棋手里唯一一个立刻兑现的代价"
    );
    assert_eq!(keeper.stamina_per_turn(&c), base_turn, "守炉人不碰每回合");

    // 穿越者是默认棋手，它的代价必须**当场**兑现——这条红了意味着
    // 第一局起手还是 8 点，而界面上写着"起手 −2"。
    let traveler = of(PilotId::Traveler);
    assert_eq!(
        traveler.stamina_start(&c),
        base_start - 2,
        "穿越者起手 −2（他是 1997 年的普通人，不是练家子）"
    );
    assert_eq!(traveler.stamina_per_turn(&c), base_turn, "不碰每回合");

    // 游方僧两侧都没接（等换位限制与装备槽系统），所以它在体力上是恒等。
    // 断言它而不是删掉，是为了让"第四位棋手存在但无事发生"这件事
    // 在测试里明说一次，而不是留给读者去猜。
    let wanderer = of(PilotId::Wanderer);
    assert_eq!(
        (wanderer.stamina_start(&c), wanderer.stamina_per_turn(&c)),
        (base_start, base_turn)
    );
}

/// 穿越者的收益：神火上限 +1，而且**只有他一个人**碰这根轴。
///
/// # 为什么这条要逐个棋手点名
///
/// 默认棋手从苦修者换成穿越者，是**第一次有默认棋手真的改动局内资源**。
/// 若接线写错（比如 `flame_max_delta` 读错了人），症状是全队每一局都多一格火，
/// 而那看起来像配平，不像 bug。所以这里逐个点名，而不是只断言穿越者。
#[test]
fn 只有穿越者改动神火上限() {
    let c = config();
    for id in PilotId::ALL {
        let want = if id == PilotId::Traveler { 1 } else { 0 };
        assert_eq!(
            Pilot::for_pilot(&c, id).flame_max_delta(&c),
            want,
            "{id:?} 对神火上限的修正不对"
        );
    }
    assert_eq!(
        PilotId::default_pilot(),
        PilotId::Traveler,
        "默认棋手是穿越者：第一局玩家看到的应该是他"
    );
}

/// 神火上限的修正确实落到 `Run` 上，且正负两支都走。
///
/// 负那一支现在没有棋手用，但它必须是通的：只接正侧的话，
/// 将来有人写一条 `FlameMax(-1)` 当代价，配置能过、审计数得出、
/// 打开游戏却什么都没少——`DeployCap` 就这样空转过两轮。
#[test]
fn 神火上限修正落到局里且两侧都走() {
    let c = config();
    let mut run = run_fixture();

    let traveler = Pilot::for_pilot(&c, PilotId::Traveler);
    assert_eq!(traveler.apply_flame_max(&mut run, &c), (5, 6));
    assert_eq!(run.flame(), 5, "上限涨了，当前火不动");

    // 苦修人：不碰这根轴，`before == after`——基线局靠这一条守住。
    let ascetic = Pilot::for_pilot(&c, PilotId::Ascetic);
    assert_eq!(ascetic.apply_flame_max(&mut run, &c), (6, 6));
}

/// 起手体力夹在 `0..=max` 内：`u32` 上回绕会变成四十多亿点。
#[test]
fn 起手体力夹在上限之内() {
    let c = config();
    // 直接改一份配置太贵（Config 不是随便构造的），所以这里验的是
    // `clamp` 的两个边界本身：任何棋手的修正都落在同一个夹取里，
    // 而"哪一位棋手 +N"是配置的事，不是这段代码的事。
    let start = Pilot::for_pilot(&c, PilotId::Priest).stamina_start(&c);
    assert!(
        start <= c.economy.stamina.max,
        "起手 {start} 超过了上限 {}：超过意味着第一回合就能花掉整局预算",
        c.economy.stamina.max
    );
}

/// 只有守炉人的淬炼免费。
///
/// 这条用一个**否定**断言把另外三位钉住：`reforge_free` 若是写成
/// "配置里有 `ReforgeFree` 就免费"之外的口径（比如按 `gain` 非空判断），
/// 祭司与苦修人也会免费，而那会让整条淬炼经济线失效——
/// 症状是"淬炼石永远够用"，看起来像配平宽松。
#[test]
fn 只有守炉人淬炼免费() {
    let c = config();
    for id in PilotId::ALL {
        let want = id == PilotId::Keeper;
        assert_eq!(
            Pilot::for_pilot(&c, id).reforge_free(&c),
            want,
            "{id:?} 的淬炼免费状态不对"
        );
    }
}

// ── 即时效果 ────────────────────────────────────────────────────────────

/// 赊账的即时结算：**一次**换体力、降上限，而不是每帧一次。
///
/// # 为什么这条必须存在
///
/// 即时效果最可能的错法不是"没生效"，是"生效太多次"：把它塞进
/// `TalentBonus` 之后，任何一个按帧读账的消费点都会变成每帧 +20 体力，
/// 而症状是"体力怎么花不完"——玩家会以为是自己算错了。
/// 这条钉住"调用一次只发生一次"，并且钉住非即时效果在同一个入口上是恒等。
#[test]
fn 赊账即时结算一次且其它效果不动体力() {
    let mut run = run_fixture();
    let mut stamina = Stamina {
        current: 8,
        max: 12,
        per_turn: 3,
        reroll_cost: 1,
    };

    let line = apply_instant(
        TalentEffect::BorrowStamina {
            amount: 20,
            flame_cost: 1,
        },
        &mut stamina,
        &mut run,
    )
    .expect("赊账是即时效果");
    assert!(line.contains("体力 +20"), "{line}");
    assert_eq!(
        stamina.current, 28,
        "可以超过上限：这张牌的卖点就是本回合多花"
    );
    assert_eq!(run.flame_max(), 4, "上限降 1");
    assert_eq!(run.flame(), 4, "当前火跟着降到新上限");

    // 再来一次就再扣一次——"一次"指的是"每次调用一次"，
    // 而不是"整局只许一次"；次数由 `offers` 与 `taken` 保证。
    apply_instant(
        TalentEffect::BorrowStamina {
            amount: 20,
            flame_cost: 1,
        },
        &mut stamina,
        &mut run,
    );
    assert_eq!(run.flame_max(), 3);

    // 非即时效果：不动体力、不动火。
    let before = (stamina.current, run.flame(), run.flame_max());
    assert!(
        apply_instant(TalentEffect::CritRateFlat { pp: 8 }, &mut stamina, &mut run).is_none(),
        "持续效果不该走即时入口"
    );
    assert_eq!((stamina.current, run.flame(), run.flame_max()), before);
}
