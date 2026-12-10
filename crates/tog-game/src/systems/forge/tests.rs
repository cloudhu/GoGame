//! tests —— 铸造、升阶与掉落的测试。

use super::*;
fn data() -> GameData {
    GameData::load().expect("配置可加载")
}

/// 一局最小可用的 `Run`（一波、无神火）。
///
/// 只为让 `forge_once` / `upgrade_once` 能记薪火：这两个函数现在把
/// "铸成了"与"添了柴"写在同一个事务里，所以测试必须给它们一个 `Run`。
/// 波形与曲线都不参与薪火，取最简值即可。
fn bare_run() -> Run {
    use tog_core::level::{LevelCurve, LevelRange, LevelSegment, XpCurve};
    use tog_core::run::{RoomKind, WaveSpec};
    let curve = LevelCurve::new(
        LevelRange { min: 1, max: 999 },
        &[LevelSegment {
            from: 1,
            to: 999,
            per_level: 0.006,
        }],
    )
    .expect("夹具曲线覆盖完整");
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
}

/// 第一局的掉落必须真的落到玩家手里，而且**每一种材质都进得来**。
///
/// 这条测的是模块文档里那句"配置早就写好了、只是没人读"。
/// 若 `grant_room_drops` 只看 `ForgeStones` 而漏掉 `BasicGearForge`，
/// 第一局会只有淬炼石、没有基础件——而面板上写着"淬炼石 350"，
/// 玩家会以为装备系统就是攒钱，攒了也没东西可买。
#[test]
fn 战斗房掉基础件精英房还掉淬炼石() {
    let d = data();
    let mut f = Forge::new(&d);
    // 幕一房 1 是战斗房
    // 起手给一件（见 `starting_counts`），所以断言看**增量**。
    let start = f.total_materials();
    assert_eq!(start, 1, "起手一件基础件");

    let out = grant_room_drops(1, "battle", &d, &mut f);
    assert_eq!(
        f.total_materials(),
        start + 1,
        "战斗房该掉 1 件基础件：{out:?}"
    );
    assert_eq!(f.stones, 0, "战斗房不给淬炼石");
    assert!(out.iter().any(|l| l.contains("基础件")), "{out:?}");

    // 房 3 是精英房：基础件 + 350 石
    let out = grant_room_drops(3, "elite", &d, &mut f);
    assert_eq!(
        f.total_materials(),
        start + 2,
        "精英房也该掉基础件：{out:?}"
    );
    assert_eq!(
        f.stones, 350,
        "精英房 350 淬炼石（economy 与 rooms 两处一致）"
    );

    // 房 5 是 BOSS：只有 150 石，不掉基础件
    let out = grant_room_drops(5, "boss", &d, &mut f);
    assert_eq!(f.total_materials(), start + 2, "BOSS 不掉基础件：{out:?}");
    assert_eq!(f.stones, 500, "BOSS 150");
}

/// 幕一整局（9 波、4 个战斗房）走下来，玩家手上的东西够不够穿满三件。
///
/// 这是 `docs/22 §8` 那条"第一局真实终点"的输入侧：装备线的产出量
/// 必须与 `slots.per_god = 3` 对得上。2026-12-04 `per_team` 退役后，
/// 这条测试的判据从"刚好三件"放宽成"**多于一个人的三槽**"——
/// 只有多于一个人的槽数，"给谁穿 / 穿哪件"才是第一局真正的取舍。
#[test]
fn 幕一的产出刚好够穿满三槽并留一次升阶() {
    let d = data();
    let mut f = Forge::new(&d);
    // 幕一：房 1 战斗、房 2 战斗、房 3 精英、房 4 商店（无波次）、房 5 BOSS
    for (room, kind) in [(1u8, "battle"), (2, "battle"), (3, "elite"), (5, "boss")] {
        // 这一条测的是**数量与金额**，不是提示文案；战报行由上面那条测。
        // 显式 `let _` 而不是去掉 `#[must_use]`——返回值在真实调用点
        // （`settle_battle`）必须被用上，那是"产出要不要写进战报"的开关。
        let _ = grant_room_drops(room, kind, &d, &mut f);
    }
    assert_eq!(
        f.total_materials(),
        4,
        "起手 1 件 + 幕一掉 3 件（房 1/2 战斗 + 房 3 精英）"
    );
    // 上限现在是"每神三槽"（2026-12-04 `per_team` 退役）。
    // 产出 4 件 > 单人三槽：一个人穿不满，得分散到两尊——
    // 取舍正好出现在这里。原来全队三件时，4 件产出等于全穿满，没有选择。
    assert_eq!(u32::from(d.config.equipment.slots.per_god), 3, "每神三槽");
    assert!(
        f.total_materials() > u32::from(d.config.equipment.slots.per_god),
        "产出 {} 件没超过单人三槽：一局里没有「给谁穿」的选择",
        f.total_materials()
    );
    assert_eq!(f.stones, 500, "精英 350 + BOSS 150");
    // 500 能做什么：一件升到 T3（50+150=200）后还剩 300，
    // 或三件各升一件 T2（50×3=150）。
    let cost_t2 = d.config.equipment.upgrade_cost(1).expect("T1 可升");
    assert_eq!(cost_t2, 50);
    assert!(f.stones >= cost_t2 * 3, "至少够三件各升一阶");
}

/// 同一房号掉同一种材质：可复现是量具能重放的前提。
#[test]
fn 掉落是确定性的() {
    let d = data();
    let mut a = Forge::new(&d);
    let mut b = Forge::new(&d);
    let _ = grant_room_drops(2, "battle", &d, &mut a);
    let _ = grant_room_drops(2, "battle", &d, &mut b);
    let pa: Vec<u32> = (0..d.config.equipment.materials.len())
        .map(|i| a.count(i))
        .collect();
    let pb: Vec<u32> = (0..d.config.equipment.materials.len())
        .map(|i| b.count(i))
        .collect();
    assert_eq!(pa, pb);
    // 起手 1 件 + 这一房掉的 1 件。
    assert_eq!(pa.iter().sum::<u32>(), 2);
}

/// 重开一局必须把铸造台一起清掉。
///
/// 不清理的症状很隐蔽：第二局开局就有 500 淬炼石和三件基础件，
/// 于是"精英房该不该打"这个判断在第二局不存在，而曲线会显得变简单。
#[test]
fn 重开清空铸造台() {
    let d = data();
    let mut f = Forge::new(&d);
    let _ = grant_room_drops(1, "battle", &d, &mut f);
    let _ = grant_room_drops(3, "elite", &d, &mut f);
    assert!(f.total_materials() > 0);
    f.reset(&d);
    assert_eq!(
        f.total_materials(),
        1,
        "重开后只剩起手那件基础件，局中获得的全清"
    );
    assert_eq!(f.stones, 0);
    assert_eq!(f.forged, 0);
}

/// 升阶的账：**成功了才扣**，且扣的正好是配置里那两个数。
///
/// # 为什么这条要存在
///
/// `upgrade_once` 上一版先 `stones -= cost` / `stamina -= cost_stamina`，
/// 再 `match raise_tier { None => 报"升不上去" }`。那个分支今天不可达
/// （价格查得到隐含 `tier < max`），但"付了钱、没升阶、日志说升不上去"
/// 这个状态在结构上是写得出来的。现在顺序反了，而反过来的顺序
/// **如果没有这条测试**，下一个人"顺手"把它挪回去也不会红。
///
/// 顺带钉住错误分层：石头为 0 时报的是 `NotEnoughStones { next: 2 }`，
/// 升到 T2 之后再报是 `next: 3`——两个错误**不相等**，所以
/// `auto_forge` 的"原因变了才重报"会正确重报一行。
/// 上一版靠的是提示语文案里恰好拼了石头数，删掉那个数就静默失效。
/// 升阶夹具：一尊穿着一件战士件的阵容 + 一个全新铸造台。
///
/// 返回 `(数据、装备池、阵容、槽位配置、那件装备的下标)`。
///
/// 抽成夹具而不是各测各的复制一遍：现在有两条测试要用它（照价付体力 /
/// 守炉人免费），而两份复制粘贴的夹具会在"`per_god` 改成 2"那天只改一份——
/// 于是两条测试跑在不同的棋盘上，其中一条永远是绿的。
fn upgrade_fixture() -> (
    crate::data::GameData,
    GearPool,
    Roster,
    tog_config::equipment::GearSlotsCfg,
    usize,
) {
    use crate::board::GodEntry;
    use tog_config::combat::ProtoKeyCfg;
    use tog_config::equipment::GearSlotsCfg;

    let d = data();
    let mut pool = GearPool::from_config(&d.config);
    let slots = GearSlotsCfg {
        per_god: 3,
        mixed_allowed: true,
        removable: true,
        forge_irreversible: true,
    };
    let mut roster = Roster::empty(1);
    roster.deploy(GodEntry {
        id: 1,
        name: "关胜".to_string(),
        pantheon: crate::board::PantheonView {
            id: "Metal".to_string(),
            name: "儒".to_string(),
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
        col: 0,
        is_core: false,
    });
    let idx = pool
        .entries()
        .iter()
        .position(|e| e.cfg.target_proto == ProtoKeyCfg::Warrior)
        .expect("配置里必然有战士件");
    assert!(pool.grant(idx, 1, &d.config.equipment.tiers));
    // 用 `deploy` 分配出来的 id，不要硬编码：`Roster::deploy` 会用
    // 自己的 `next_id` **覆盖**传进来的 `GodEntry.id`，硬编码 1 会得到
    // 一个不存在的 god_id（本测试第一版就是这样红的）。
    let god_id = roster.gods()[0].id;
    pool.equip(idx, god_id, &roster, &slots).expect("能穿上");
    (d, pool, roster, slots, idx)
}

#[test]
fn 升阶成功才扣费且原因能区分() {
    let (d, mut pool, roster, _slots, idx) = upgrade_fixture();
    let mut forge = Forge::new(&d);
    // 默认棋手是苦修者（淬炼照价收费）。这条测试测的是"扣款与账面一致"，
    // 所以它要的正是那条**不免费**的路径；免费那条另有测试。
    let pilot = crate::pilot::Pilot::from_config(&d.config);
    let mut stamina = Stamina {
        current: 12,
        max: 12,
        per_turn: 0,
        reroll_cost: 0,
    };

    // 1. 石头为 0：报"不够"，且**一样东西都不能动**。
    let mut run = bare_run();
    let err = upgrade_once(
        &mut pool,
        &mut forge,
        &roster,
        &d,
        &pilot,
        &mut stamina,
        &mut run,
        None,
    )
    .expect_err("0 石头升不了");
    assert!(
        matches!(
            err,
            ForgeError::NotEnoughStones {
                have: 0,
                next: 2,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(forge.stones, 0);
    assert_eq!(stamina.current, 12, "失败不能扣体力");
    assert_eq!(pool.entries()[idx].tier, 1, "失败不能升阶");

    // 2. 给够钱：成功，账目对上。
    let cost = d.config.equipment.upgrade_cost(1).expect("T1 可升");
    let cost_stamina = d
        .config
        .rooms
        .prep
        .actions
        .iter()
        .find(|a| a.id == "tier_up")
        .map_or(1, |a| u32::from(a.cost));
    forge.stones = cost;
    let (msg, ember) = upgrade_once(
        &mut pool,
        &mut forge,
        &roster,
        &d,
        &pilot,
        &mut stamina,
        &mut run,
        None,
    )
    .expect("石头够了就该成功");
    assert!(msg.contains("T2"), "{msg}");
    assert_eq!(forge.stones, 0, "花的正好是 T1→T2 的价");
    assert_eq!(stamina.current, 12 - cost_stamina, "体力也正好扣一次");
    assert_eq!(pool.entries()[idx].tier, 2);
    // 薪火与升阶是同一个事务：成功了就必须记上，且金额来自配置。
    // 断言 `ember` 与 `run.ember()` 两个数一致，是因为只查其中一个时
    // "算了但没记"与"记了但算错"分别都能通过。
    assert_eq!(
        ember, d.config.rooms.flame.ember_on_tier_up,
        "升一阶的薪火该等于配置值"
    );
    assert_eq!(run.ember(), ember, "算出来的数必须真的记进 Run");

    // 3. 同一个变体、不同的目标阶：两个错误必须不相等。
    let err2 = upgrade_once(
        &mut pool,
        &mut forge,
        &roster,
        &d,
        &pilot,
        &mut stamina,
        &mut run,
        None,
    )
    .expect_err("又没钱了");
    assert!(
        matches!(
            err2,
            ForgeError::NotEnoughStones {
                have: 0,
                next: 3,
                ..
            }
        ),
        "{err2:?}"
    );
    assert_ne!(
        err, err2,
        "升到 T2 之后目标变了，该被当成新的失败原因重报一行"
    );
}

/// 守炉人的淬炼是免费的：体力为 0 也升得上去，且一分都不扣。
///
/// # 为什么起点是 0 体力而不是 8
///
/// 这是这条测试唯一有意义的写法。起点给 8 的话，"免费"与"照价但付得起"
/// 都通向成功，两者在断言上分不开——而 `ReforgeFree` 的全部内容
/// 恰恰是**越过那道余额检查**。同理，断言"扣完之后还是 0"
/// 比断言"扣了 0"更强：它同时排掉"扣了又退"这种看起来一样的实现。
///
/// 这条测试存在之前，`ReforgeFree` 从 S0 起就写在 `pilot.ron` 里，
/// 全仓零消费者——守炉人付了 `StaminaStart(-4)` 却什么收益都没拿到
/// （`docs/18 §6.19`）。
#[test]
fn 守炉人淬炼不花体力() {
    let (d, mut pool, roster, _slots, idx) = upgrade_fixture();
    let mut forge = Forge::new(&d);
    let mut run = bare_run();
    let pilot = crate::pilot::Pilot::for_pilot(&d.config, tog_config::pilot::PilotId::Keeper);
    assert!(pilot.reforge_free(&d.config), "守炉人的收益就是这一条");

    let mut stamina = Stamina {
        current: 0,
        max: 12,
        per_turn: 0,
        reroll_cost: 0,
    };
    forge.stones = d.config.equipment.upgrade_cost(1).expect("T1 可升");
    let (msg, _ember) = upgrade_once(
        &mut pool,
        &mut forge,
        &roster,
        &d,
        &pilot,
        &mut stamina,
        &mut run,
        None,
    )
    .expect("免费淬炼不该被体力拦住");
    assert!(msg.contains("T2"), "{msg}");
    assert_eq!(stamina.current, 0, "免费就是不扣，不是扣了再退");
    assert_eq!(forge.stones, 0, "淬炼石照扣：免费的只有体力");
    assert_eq!(pool.entries()[idx].tier, 2);
}

/// 助燃的夹具：一尊战士（可选是不是核心）。
fn warrior(core: bool) -> crate::board::GodEntry {
    use crate::board::GodEntry;
    use tog_config::combat::ProtoKeyCfg;
    GodEntry {
        id: 0,
        name: "关胜".to_string(),
        pantheon: crate::board::PantheonView {
            id: "Metal".to_string(),
            name: "儒".to_string(),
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
        col: 0,
        is_core: core,
    }
}

/// 两房各一波：用来验"换房之后才能再助燃"。
fn two_room_run() -> Run {
    use tog_core::level::{LevelCurve, LevelRange, LevelSegment, XpCurve};
    use tog_core::run::{RoomKind, WaveSpec};
    let curve = LevelCurve::new(
        LevelRange { min: 1, max: 999 },
        &[LevelSegment {
            from: 1,
            to: 999,
            per_level: 0.006,
        }],
    )
    .expect("夹具曲线覆盖完整");
    Run::new(
        vec![
            WaveSpec {
                room: 1,
                kind: RoomKind::Battle,
                index: 1,
                total: 1,
                enemy_pv: 100,
                faith: 100,
            },
            WaveSpec {
                room: 2,
                kind: RoomKind::Battle,
                index: 1,
                total: 1,
                enemy_pv: 100,
                faith: 100,
            },
        ],
        XpCurve {
            base: 15.0,
            per_level: 1.2,
            bonus_divisor: 12,
        },
        &curve,
        0,
    )
    .expect("夹具两房")
}

/// 助燃：**一房一次**，且第二房可以再点。
///
/// # 为什么要测"换房"这一半
///
/// 只测"第二下被拒"的话，一个把 `burned_rooms` 写成
/// "整局只许一次"的实现也能过——而那个实现会让助燃在整局里
/// 只能用一次，等于把第二个出口焊死。
#[test]
fn 助燃一房一次且换房可再点() {
    let d = data();
    let mut pool = GearPool::from_config(&d.config);
    let mut forge = Forge::new(&d);
    let mut roster = Roster::empty(1);
    roster.deploy(warrior(true));
    let mut run = two_room_run().with_flame(3).with_flame_cap(5);
    let cost = d.config.rooms.flame.ember_per_burn;
    run.add_ember(cost * 2);

    let materials = forge.total_materials();
    let owned = pool.owned_count();
    let msg = forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect("应能助燃");
    assert!(msg.contains("助燃"), "{msg}");
    assert_eq!(run.ember(), cost, "扣的正好是配置里的价");
    assert_eq!(
        forge.total_materials(),
        materials,
        "助燃免基础件：一件材料都不该少"
    );
    assert_eq!(pool.owned_count(), owned + 1, "多了一件成装");
    assert_eq!(forge.forged, 1, "它也是铸造，计数要算上");

    // 同一房再来一次：拒绝，且什么都不动。
    let err = forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect_err("一房一炉");
    assert!(
        matches!(err, ForgeError::BurnedThisRoom { room: 1 }),
        "{err:?}"
    );
    assert_eq!(run.ember(), cost, "被拒不能扣柴");
    assert_eq!(pool.owned_count(), owned + 1, "被拒不能出件");

    // 换房：可以再点。
    run.settle(true);
    forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect("换房应能再助燃");
    assert_eq!(run.ember(), 0);
    assert_eq!(pool.owned_count(), owned + 2);
}

/// 没有核心就没有炉子：拒绝，且**先检查再扣柴**。
///
/// 顺序反过来的症状是"付了柴、没出件"——而玩家看到的提示会是
/// "场上没有核心"，他不会想到柴已经被扣了。
#[test]
fn 助燃要核心在场() {
    let d = data();
    let mut pool = GearPool::from_config(&d.config);
    let mut forge = Forge::new(&d);
    let mut roster = Roster::empty(1);
    roster.deploy(warrior(false));
    let mut run = two_room_run().with_flame(3).with_flame_cap(5);
    run.add_ember(20);

    let err = forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect_err("没有核心点不着");
    assert_eq!(err, ForgeError::NoCore);
    assert_eq!(run.ember(), 20, "被拒不能扣柴");
    assert_eq!(pool.owned_count(), 0, "被拒不能出件");
}

/// 薪火不够：拒绝，且不 grant 再退款（那条路径只该在不可达时走）。
#[test]
fn 助燃薪火不够时什么都不动() {
    let d = data();
    let mut pool = GearPool::from_config(&d.config);
    let mut forge = Forge::new(&d);
    let mut roster = Roster::empty(1);
    roster.deploy(warrior(true));
    let mut run = two_room_run().with_flame(3).with_flame_cap(5);
    let cost = d.config.rooms.flame.ember_per_burn;
    run.add_ember(cost - 1);

    let err = forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect_err("差一点也不能烧");
    assert!(
        matches!(err, ForgeError::NotEnoughEmber { have, need } if have == cost - 1 && need == cost),
        "{err:?}"
    );
    assert_eq!(pool.owned_count(), 0, "被拒不能出件");
    assert_eq!(forge.forged, 0);
    assert_eq!(run.ember(), cost - 1);
}
