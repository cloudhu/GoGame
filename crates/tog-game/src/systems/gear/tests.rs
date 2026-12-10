//! tests —— 装备账本、穿戴规则与掉落的测试。

use super::*;
use bevy::prelude::Color;
use tog_config::combat::ProtoKeyCfg;

use crate::board::GodEntry;

fn slots(per_god: u8) -> GearSlotsCfg {
    GearSlotsCfg {
        per_god,
        mixed_allowed: true,
        removable: true,
        forge_irreversible: true,
    }
}

/// 用真实配置构造池子——装备数值是配置的属性，夹具另写一份等于测了个假系统。
///
/// **夹具里 20 件全部标为已拥有**。这是刻意的：下面这些测的是
/// "穿上之后对不对"（上限、同名、白值、触发器），而"装备从哪来"
/// 由 `forge::tests` 负责。让每个穿戴测试都先走一遍掉落，
/// 只会让它们因为掉落规则变化而一起红——那是两条不同的失败。
///
/// `未拥有的装备穿不上` 单独测拥有这一位的语义。
fn pool() -> GearPool {
    let d = crate::data::GameData::load().expect("配置可加载");
    let mut p = GearPool::from_config(&d.config);
    let n = p.entries().len();
    for i in 0..n {
        p.grant(i, 1, &d.config.equipment.tiers);
    }
    p
}

fn god(id: u32, proto: ProtoKeyCfg) -> GodEntry {
    GodEntry {
        id,
        name: format!("神{id}"),
        pantheon: crate::board::PantheonView {
            id: "Metal".to_string(),
            name: "儒".to_string(),
            color: Color::WHITE,
            is_neutral: false,
        },
        proto,
        level: 1,
        merges: 0,
        awake: false,
        rank: 1,
        art: tog_core::Art::Cleave,
        row: 0,
        col: u8::try_from(id).unwrap_or(0),
        is_core: false,
    }
}

fn roster(protos: &[ProtoKeyCfg]) -> Roster {
    let mut r = Roster::empty(protos.len());
    for (i, &p) in protos.iter().enumerate() {
        r.deploy(god(u32::try_from(i).unwrap_or(0) + 1, p));
    }
    r
}

/// 找一件目标原型是 `proto` 的装备。
fn gear_for(p: &GearPool, proto: ProtoKeyCfg) -> usize {
    p.entries()
        .iter()
        .position(|e| e.cfg.target_proto == proto)
        .expect("配置里必然有这个原型的装备")
}

/// 每神三槽是真上限。
///
/// 2026-12-04：全队上限（`per_team`）退役，只剩这一层。
/// 原来这里还断言"换一尊神也穿不上（全队满）"，那条随 `per_team` 一起删了——
/// 现在换一尊神就是穿得上，这正是"每个英雄三张"的字面意思。
#[test]
fn 每神三槽是真上限() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
    let s = slots(3);
    let id = r.gods()[0].id;
    for _ in 0..3 {
        let i = p
            .entries()
            .iter()
            .position(|e| e.free_copies() > 0)
            .unwrap();
        p.equip(i, id, &r, &s).expect("前三件应当穿得上");
    }
    let i = p
        .entries()
        .iter()
        .position(|e| e.free_copies() > 0)
        .unwrap();
    assert_eq!(p.equip(i, id, &r, &s), Err(EquipError::GodFull(3)));
    // 换一尊神就穿得上：每人三槽，别人还有三槽。
    let other = r.gods()[1].id;
    p.equip(i, other, &r, &s).expect("另一尊还有空槽");
    assert_eq!(p.total_worn(), 4);
}

/// 一份只能给一个人。同名的第二份要另外 grant（见叠加那条）。
///
/// 这条由 `free_copies` 保证，但结构保证的东西也要有断言——
/// 否则改天有人把 `wearers` 换成计数却忘了减，没人知道。
#[test]
fn 一份装备只有一个主人() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    p.equip(w, r.gods()[0].id, &r, &s).expect("第一次穿得上");
    let name = p.entries()[w].cfg.name.clone();
    assert_eq!(
        p.equip(w, r.gods()[1].id, &r, &s),
        Err(EquipError::AllWorn(name, 1)),
        "唯一件没有第二份可给"
    );
    assert_eq!(p.worn_on(r.gods()[1].id).len(), 0, "失败时不能留下痕迹");
}

#[test]
fn 卸下来还能再穿给别人() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    p.equip(w, r.gods()[0].id, &r, &s).unwrap();
    assert!(p.unequip(w, r.gods()[0].id));
    assert_eq!(p.total_worn(), 0);
    p.equip(w, r.gods()[1].id, &r, &s)
        .expect("卸下后应当能换人");
    assert_eq!(p.worn_on(r.gods()[1].id), vec![w]);
}

/// 拖拽转移的顺序：**必须先卸后穿**。
///
/// 这条钉的是 `gear_ui::gear_drag_end` 的实现前提。装备只有一份、
/// 正穿在 A 身上时，直接 `equip` 给 B 会报 `AllWorn`——`equip` 看不见
/// "这其实是同一个主人要搬家"。所以转移必须两步走。
///
/// 改天有人图省事写成"直接 equip 到目标"，游戏里的症状是"拖不过去"，
/// 而这条测试会立刻红。
#[test]
fn 转移必须先卸后穿() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    let (a, b) = (r.gods()[0].id, r.gods()[1].id);
    p.equip(w, a, &r, &s).expect("A 先穿上");

    let name = p.entries()[w].cfg.name.clone();
    let copies = p.entries()[w].copies;
    assert_eq!(
        p.equip(w, b, &r, &s),
        Err(EquipError::AllWorn(name, copies)),
        "只有一份且已穿走时，直接换人必须失败"
    );
    assert_eq!(p.worn_on(b).len(), 0, "失败不能给 B 留下痕迹");

    assert!(p.unequip(w, a));
    assert!(p.equip(w, b, &r, &s).is_ok(), "先卸后穿才是转移");
    assert_eq!(p.worn_on(a).len(), 0);
    assert_eq!(p.worn_on(b), vec![w]);
}

/// 拆下来 = 变成一张**装备牌**，不是"回库存待分配"。
///
/// 2026-12-07 改的口径：玩家要的是"拆下来回到手牌，再拖给别人"。
/// 这条钉住三件事同时发生——手上多一张牌、身上少一件、库存少一份。
#[test]
fn 拆下装备变成手牌() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let tiers = &d.config.equipment.tiers;
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    let a = r.gods()[0].id;
    p.equip(w, a, &r, &s).expect("先穿上");

    let mut hand = crate::cards::Hand {
        slots: vec![None; 2],
    };
    let tier = crate::gear_ui::return_worn_to_hand(&mut p, &mut hand, w, a, tiers)
        .expect("手牌有空位就能拆");

    assert_eq!(tier, 1, "T1 的件拆下来还是 T1");
    assert_eq!(p.worn_on(a).len(), 0, "身上不该还穿着");
    assert_eq!(p.entries()[w].copies, 0, "这一份离开了库存");
    assert_eq!(hand.len(), 1, "手牌里多了一张");
    let Some(crate::cards::HandCard::Gear(card)) = hand.cards().next() else {
        panic!("拆下来的必须是一张装备牌");
    };
    assert_eq!(card.idx, w, "牌要指向同一件装备");
    assert_eq!(card.tier, tier, "阶位要跟着牌走");
}

/// 拆下来的那张牌再穿上，**库存不多出一份**。
///
/// `cards::resolve_equip_requests` 穿牌时会 `grant` 一份——所以拆卸那一侧
/// 必须先把这份从库里撤走。两侧口径不一致的症状是"同名上限莫名变成 2"，
/// 而它在界面上只表现为"某天能穿两件了"。
#[test]
fn 拆下的牌再穿上不多出一份() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let tiers = &d.config.equipment.tiers;
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    let (a, b) = (r.gods()[0].id, r.gods()[1].id);
    p.equip(w, a, &r, &s).expect("先穿上");
    let mut hand = crate::cards::Hand {
        slots: vec![None; 2],
    };
    let tier = crate::gear_ui::return_worn_to_hand(&mut p, &mut hand, w, a, tiers).unwrap();
    assert_eq!(p.entries()[w].copies, 0);

    // 穿回去：与 `resolve_equip_requests` 同两步（先 grant，再 equip）。
    assert!(p.grant(w, tier, tiers));
    p.equip(w, b, &r, &s).expect("这一份应当穿得上");
    assert_eq!(p.entries()[w].copies, 1, "来回一趟仍然只有一份");
    assert_eq!(p.total_worn(), 1);
    assert_eq!(p.worn_on(b), vec![w]);
}

/// 手牌满时**拒绝拆卸**，而且什么都不改。
///
/// 顺序反了（先 `unequip` 再发现放不下）就等于玩家点一下双击，
/// 装备凭空消失——这是最难被原谅的一类 bug。
#[test]
fn 手牌满时拆不下来且装备还在身上() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let tiers = &d.config.equipment.tiers;
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    let a = r.gods()[0].id;
    p.equip(w, a, &r, &s).expect("先穿上");

    let mut hand = crate::cards::Hand {
        slots: vec![Some(crate::cards::HandCard::Trick); 2],
    };
    assert_eq!(
        crate::gear_ui::return_worn_to_hand(&mut p, &mut hand, w, a, tiers),
        Err(crate::gear_ui::ReturnErr::HandFull(2))
    );
    assert_eq!(p.worn_on(a), vec![w], "拒绝时不能把装备摘下来");
    assert_eq!(p.entries()[w].copies, 1, "库存也不能少一份");
}

/// 撤回只动**指定那一尊**的份，不碰别人身上的同名件。
///
/// `revoke` 会 `wearers.pop()`（它是退款路径，一份没到手的装备不该还被穿着）。
/// 拆卸若图省事复用 `revoke`，三尊各穿一件同名装备时，会静默摘掉最后一个人。
#[test]
fn 撤回不动别人身上的同名份() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let tiers = &d.config.equipment.tiers;
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank, ProtoKeyCfg::Mage]);
    let s = slots(3);
    // 找一件可叠三份的：撤一份之后另外两份必须还在。
    let w = p
        .entries()
        .iter()
        .position(|e| e.cfg.stack_limit >= 3)
        .expect("配置里必然有可叠三份的装备");
    let (a, b, c) = (r.gods()[0].id, r.gods()[1].id, r.gods()[2].id);
    for id in [a, b, c] {
        p.grant(w, 1, tiers);
        p.equip(w, id, &r, &s).expect("三尊各穿一件");
    }
    assert_eq!(p.total_worn(), 3);

    let mut hand = crate::cards::Hand {
        slots: vec![None; 2],
    };
    crate::gear_ui::return_worn_to_hand(&mut p, &mut hand, w, a, tiers).expect("拆得下来");
    assert_eq!(p.worn_on(a).len(), 0, "拆的那一尊不再穿");
    assert_eq!(p.worn_on(b).len(), 1, "B 身上的那一份必须还在");
    assert_eq!(p.worn_on(c).len(), 1, "C 身上的那一份必须还在");
    assert_eq!(p.total_worn(), 2);
    assert_eq!(p.entries()[w].copies, 2, "库存撤走一份，剩两份");
}

/// 每神上限独立生效：`per_god = 1` 时，第二件穿给同一尊必须报"该神满"。
#[test]
fn 每神上限独立生效() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(1);
    let id = r.gods()[0].id;
    let a = p
        .entries()
        .iter()
        .position(|e| e.free_copies() > 0)
        .unwrap();
    p.equip(a, id, &r, &s).unwrap();
    let b = p
        .entries()
        .iter()
        .position(|e| e.free_copies() > 0)
        .unwrap();
    assert_eq!(p.equip(b, id, &r, &s), Err(EquipError::GodFull(1)));
}

/// 同名上限 1：唯一件连"再有一份"都做不到。
///
/// 两条判据分别挡在两处：`grant` 挡"再铸一份"，`equip` 挡"再穿一次"。
/// 少任何一条，唯一件都会在某条路径上被叠成两件。
#[test]
fn 同名上限为1时穿不上第二件() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    let limit = p.entries()[w].cfg.stack_limit;
    assert_eq!(limit, 1, "战士输出件应当是唯一件");
    assert!(
        !p.grant(w, 1, &d.config.equipment.tiers),
        "唯一件不能再铸出第二份"
    );
    let id = r.gods()[0].id;
    p.equip(w, id, &r, &s).expect("第一件穿得上");
    let name = p.entries()[w].cfg.name.clone();
    assert_eq!(
        p.equip(w, id, &r, &s),
        Err(EquipError::SameName(name, 1)),
        "唯一件穿第二次必须被同名上限挡住"
    );
}

/// 同名上限 3：同一尊能叠三件，白值也叠三倍。
///
/// 白值那条是这条测试的重点：`worn_on` 若在展开时去重，
/// "能叠三件"就只剩卡面文案——装备穿上了，属性一分不涨。
#[test]
fn 同名三件能叠在同一尊身上() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let mut p = GearPool::from_config(&d.config);
    let w = p
        .entries()
        .iter()
        .position(|e| e.cfg.stack_limit >= 3)
        .expect("配置里应有可叠三件的生存/功能件");
    for n in 0..3 {
        assert!(
            p.grant(w, 1, &d.config.equipment.tiers),
            "第 {} 份应当能到手",
            n + 1
        );
    }
    assert!(
        !p.grant(w, 1, &d.config.equipment.tiers),
        "第四份越过 stack_limit，必须被拒"
    );
    let r = roster(&[ProtoKeyCfg::Tank]);
    let s = slots(3);
    let id = r.gods()[0].id;
    for _ in 0..3 {
        p.equip(w, id, &r, &s).expect("三份都该叠得上");
    }
    assert_eq!(p.worn_on(id), vec![w, w, w], "同一件出现三次");
    let name = p.entries()[w].cfg.name.clone();
    assert_eq!(
        p.equip(w, id, &r, &s),
        Err(EquipError::SameName(name, 3)),
        "叠满三件后，第四件同时撞同名上限与槽上限——报更具体的那条"
    );
    let base = p.entries()[w].white.len();
    assert_eq!(
        p.white_for_god(id).len(),
        base * 3,
        "三份同名的白值都该累加进同一尊"
    );
}

/// **物理件穿给法师，法强一分不涨。**
///
/// 这是这一层最容易写错的一处：如果条件按穿戴者的腿定价，
/// "每 4 击 ×2.25" 会折成 `Mag +31%`，于是破军变成法师的毕业装——
/// 而它的白值 `Atk +35%` 在法师身上其实一分不值。
#[test]
fn 物理件给法师不涨法强() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Mage]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    p.equip(w, r.gods()[0].id, &r, &s)
        .expect("规则上允许，只是弱");
    let st = p.white_for_god(r.gods()[0].id);
    assert!(
        st.iter().all(|m| m.stat != tog_core::gear::GearStat::Mag),
        "物理件的任何一条都不该折成法强，实际 {st:?}"
    );
    // 而生命那一半照常生效——它不是"废装备"，只是给错了人
    assert!(
        st.iter()
            .any(|m| m.stat == tog_core::gear::GearStat::Hp && m.pct > 0.0),
        "生命白值应当仍然生效"
    );
}

/// 三件的百分比走加法池，不是逐件相乘。改回乘性这条会从 ×2.05 变 ×2.46。
#[test]
fn 三件的同属性百分比相加() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let id = r.gods()[0].id;
    for _ in 0..3 {
        let i = p
            .entries()
            .iter()
            .position(|e| e.free_copies() > 0)
            .unwrap();
        p.equip(i, id, &r, &s).unwrap();
    }
    let st = p.white_for_god(id);
    let hp: f32 = st
        .iter()
        .filter(|m| m.stat == tog_core::gear::GearStat::Hp)
        .map(|m| m.pct)
        .sum();
    let base = tog_core::combat::Stats {
        atk: 0.0,
        mag: 0.0,
        max_hp: 1000.0,
        def: 0.0,
        res: 0.0,
        atk_speed: 0.0,
        crit_rate: 0.0,
        crit_dmg: 0.0,
        pen: 0.0,
    };
    let got = tog_core::gear::apply_standing(base, &st);
    assert!(
        (got.max_hp - 1000.0 * (1.0 + hp)).abs() < 0.01,
        "应当是 1000×(1+{hp}) = {}，实际 {}",
        1000.0 * (1.0 + hp),
        got.max_hp
    );
    assert!(hp.gt(&0.0), "三件总有生命白值，否则这条测了个空");
}

#[test]
fn 条件触发器随装备一起进来() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    p.equip(w, r.gods()[0].id, &r, &s).unwrap();
    assert!(
        !p.triggers_for_god(r.gods()[0].id).is_empty(),
        "战士件的核心是条件，触发器没跟着进来等于只穿了一半"
    );
    assert!(
        p.triggers_for_god(r.gods()[0].id).len() <= 2,
        "单件最多两条"
    );
}

/// 适配度只影响文案，不影响数值——但文案要说对。
#[test]
fn 适配度按目标原型判定() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Mage]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    assert_eq!(p.equip(w, r.gods()[0].id, &r, &s), Ok(Fit::Native));
    assert!(p.unequip(w, r.gods()[0].id));
    assert_eq!(p.equip(w, r.gods()[1].id, &r, &s), Ok(Fit::OffProto));
}

#[test]
fn 不存在的装备与神都有话说() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    assert_eq!(
        p.equip(999, r.gods()[0].id, &r, &s),
        Err(EquipError::NoSuchGear)
    );
    assert_eq!(p.equip(0, 999, &r, &s), Err(EquipError::NoSuchGod));
    assert!(
        !p.unequip(999, r.gods()[0].id),
        "越界卸载不报错，只说没卸成"
    );
}

/// **`n` 是全队件数，不是每神件数**：四尊阵容也只穿三件，且一人一件。
///
/// 这条钉的是 2026-12-03 对账查出的第三处口径差：`TOG_AUTO_EQUIP=n`
/// 的 `n` 是全队件数（`docs/04 §3.12` 的"20 选 3"），
/// 而量具曾经按"每神 n 件"分配——四尊就是四件，一个游戏里不存在的状态。
/// 若哪天有人把 `auto_equip` 改回"逐神发 n 件"，这里立刻红。
///
/// 注意它钉的是**旋钮语义**，不是上限规则。2026-12-04 全队上限（`per_team`）
/// 退役之后，"谁能穿几件"只剩 `per_god: 3` 一条；这条断言之所以还留着，
/// 是因为 `n` 一旦被读成"每神 n 件"，`TOG_AUTO_EQUIP=3` 就会变成
/// "三尊各三件"——那是另一个游戏。
#[test]
fn 自动装备按全队件数封顶() {
    let mut p = pool();
    let r = roster(&[
        ProtoKeyCfg::Warrior,
        ProtoKeyCfg::Tank,
        ProtoKeyCfg::Mage,
        ProtoKeyCfg::Support,
    ]);
    let s = slots(3);
    assert_eq!(p.auto_equip(&r, &s, 3), 3, "四尊也只穿三件");
    assert_eq!(p.total_worn(), 3);
    for g in r.gods() {
        assert!(
            p.worn_on(g.id).len() <= 1,
            "{} 不该拿到第二件：三件要分给三个人",
            g.name
        );
    }
    assert_eq!(p.auto_equip(&r, &s, 3), 0, "已经满了就不再动");
}

/// 阵容是边长边补的：`auto_equip` 必须能重复调用，且只补差额。
///
/// 原实现挂在 `Startup`——那时阵容是空的，于是它整局都在日志里说
/// "自动穿上 0 件"，而实机全程裸装。这条测的就是"随阵容增长补齐"。
///
/// 夹具用 `per_god: 1`：默认的 `per_god: 3` 允许**一尊神穿满全队三件**
/// （这是合法配置，不是 bug），那样"补齐"就测不出来了——
/// 一条断言必须先让规则在样本上真的会生效。
#[test]
fn 自动装备随阵容增长补齐() {
    let mut p = pool();
    let s = slots(1);
    let mut r = Roster::empty(4);
    r.deploy(god(1, ProtoKeyCfg::Warrior)).expect("站得下");
    assert_eq!(p.auto_equip(&r, &s, 3), 1, "只有一尊，而它只有 1 个槽");

    r.deploy(god(2, ProtoKeyCfg::Tank)).expect("站得下");
    r.deploy(god(3, ProtoKeyCfg::Mage)).expect("站得下");
    assert_eq!(p.auto_equip(&r, &s, 3), 2, "补到全队三件");
    assert_eq!(p.total_worn(), 3);
}

/// **引擎只用白值，条件由触发器真兑现。**
///
/// 两样都吃会重复计算：一件带"每 3 击 ×1.6"的装备，属性里已经按期望值
/// 抬了攻击，战斗里又真的多打那一下。这条钉住 `white_for_god` 的入口
/// 是 `base_pool` 而不是 `standing_pool`。
#[test]
fn 白值不含条件折算() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    let cfg = p.entries()[w].cfg.clone();
    p.equip(w, r.gods()[0].id, &r, &s).expect("穿得上");

    let white = p.white_for_god(r.gods()[0].id);
    let base = cfg.base_pool().expect("白值恒可定价");
    assert_eq!(white.len(), base.len(), "引擎侧不该多出条件那几条");
    let data = crate::data::GameData::load().expect("配置可加载");
    let proto = data
        .config
        .combat
        .prototype(cfg.target_proto)
        .expect("原型存在");
    let priced = cfg
        .standing_pool(proto.damage.to_kind())
        .expect("check_equipment 已验可定价");
    assert!(
        priced.len() > white.len(),
        "这件装备带条件，定价池应当比白值池长"
    );
    assert!(
        !p.triggers_for_god(r.gods()[0].id).is_empty(),
        "条件必须留在触发器上，否则它从'吃两遍'变成'一遍都不吃'"
    );
}

/// 重开一局必须把"铸出来了什么、升到几阶"一起清掉。
///
/// # 这条防的是"第二局比第一局强"
///
/// 只把手上的装备卸下来（清 `wearer`）、不清 `owned` / `tier` 的症状极其隐蔽：
/// 第二局开局库存里躺着一件 T3 破军，玩家一按 `G` 就能穿，
/// 而面板上"淬炼石 0、已铸 0 件"看起来完全正常。
///
/// 后果不是"第二局简单 5%"，是 `docs/22` 的整张第一局表作废——
/// 那张表每一个数都建立在"起手一件基础件、零淬炼石"上。
#[test]
fn 重开把库存和阶位一起清掉() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let tiers = &d.config.equipment.tiers;
    let mut p = pool();
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    p.equip(w, r.gods()[0].id, &r, &s).expect("能穿上");
    let t1_white = p.entries()[w].white.clone();
    p.raise_tier(w, d.config.equipment.max_tier(), tiers)
        .expect("T1 能升");
    assert_ne!(
        p.entries()[w].white,
        t1_white,
        "升阶必须改白值缓存——否则下面\"重开回到 T1\"就成了一条空断言"
    );

    let off = p.reset_run(tiers);
    assert_eq!(off, 1, "重开要报出卸下了几件");
    assert_eq!(p.total_worn(), 0);
    assert_eq!(p.owned_count(), 0, "重开后一件都不该还留在库存里");
    assert_eq!(p.entries()[w].tier, 1, "阶位要回到 T1");
    assert_eq!(
        p.entries()[w].white,
        t1_white,
        "白值缓存要跟着阶位一起退回 T1，否则面板写 T1、打起来是 T2"
    );
    assert_eq!(
        p.entries()[w].white,
        p.entries()[w].cfg.base_pool().unwrap_or_default(),
        "T1 的白值就是配置原值"
    );
}

/// 没铸出来的装备穿不上。
///
/// # 这条是"零入口"的护栏
///
/// `from_config` 把 20 件全塞进库存的那一版里，这个状态根本不存在——
/// 玩家开局就能穿三件，于是掉落、铸造、精英房全都没有存在的必要。
/// 现在库存是空的，`equip` 必须给出"还没铸出来"而不是"穿上了"。
#[test]
fn 未拥有的装备穿不上() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let mut p = GearPool::from_config(&d.config);
    assert_eq!(p.owned_count(), 0, "开局一件都不该有");
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    let name = p.entries()[w].cfg.name.clone();
    assert_eq!(
        p.equip(w, r.gods()[0].id, &r, &s),
        Err(EquipError::NotOwned(name)),
        "没铸出来的装备要说清楚是没铸，不是不存在"
    );
    assert_eq!(p.total_worn(), 0, "失败不能留下痕迹");
}

/// 铸造产出是 T1，且 T1 的白值就是配置白值（阶位表 T1 的倍数都是 1.0）。
///
/// 若 `derive` 漏了乘 `stat_mult`，T1 恰好还是对的——所以这条只能证明
/// "T1 没被多乘一次"。真正的缩放验证在下面那条升阶的测试里。
#[test]
// 中文测试名是本仓约定（见 `docs/20` 的测试命名一节），而 `T1` 里的
// 大写字母会触发 `non_snake_case`。改名成 `_t1` 会让这条测试的名字
// 不再与它测的东西（T1 阶位）字面一致，所以按约定放行。
#[allow(non_snake_case)]
fn 铸造产出是未放大的_T1() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let mut p = GearPool::from_config(&d.config);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    assert!(p.grant(w, 1, &d.config.equipment.tiers));
    assert!(p.entries()[w].owned());
    assert_eq!(p.entries()[w].copies, 1);
    assert_eq!(p.entries()[w].tier, 1);
    let base = p.entries()[w].cfg.base_pool().expect("白值恒可定价");
    let got = &p.entries()[w].white;
    assert_eq!(got.len(), base.len());
    for (a, b) in got.iter().zip(base.iter()) {
        assert!(
            (a.pct - b.pct).abs() < 1e-6,
            "T1 不该放大白值：{:?} vs {:?}",
            a,
            b
        );
    }
}

/// 升阶后白值与触发器**同时**变强。
///
/// # 为什么两样都要断言
///
/// `derive` 里白值走 `stat_mult`、触发器走 `effect_mult`，
/// 只乘其中一个是最容易发生的半成品：白值涨了而条件不动，
/// 玩家会看到"攻击变高了，但那一下好像没变多"——
/// 而 `equipment.ron` 的 `effect_mult` 那一列就变成了装饰。
#[test]
fn 升阶同时放大白值与触发器() {
    let d = crate::data::GameData::load().expect("配置可加载");
    let mut p = GearPool::from_config(&d.config);
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let w = gear_for(&p, ProtoKeyCfg::Warrior);
    p.grant(w, 1, &d.config.equipment.tiers);
    p.equip(w, r.gods()[0].id, &r, &s).expect("穿得上");

    let t1_hp: f32 = p
        .white_for_god(r.gods()[0].id)
        .iter()
        .filter(|m| m.stat == tog_core::gear::GearStat::Hp)
        .map(|m| m.pct)
        .sum();
    let t1_hit = p.entries()[w].triggers.first().map(|t| t.burst);

    let max = d.config.equipment.max_tier();
    assert_eq!(
        p.raise_tier(w, max, &d.config.equipment.tiers),
        Some(2),
        "T1 应能升到 T2"
    );

    let t2_hp: f32 = p
        .white_for_god(r.gods()[0].id)
        .iter()
        .filter(|m| m.stat == tog_core::gear::GearStat::Hp)
        .map(|m| m.pct)
        .sum();
    assert!(
        t2_hp > t1_hp * 1.2,
        "T2 的白值该按 stat_mult 1.30 涨：{t1_hp:.3} → {t2_hp:.3}"
    );
    assert_ne!(
        p.entries()[w].triggers.first().map(|t| t.burst),
        t1_hit,
        "条件效果该按 effect_mult 1.10 涨，实际没变"
    );

    // 满阶之后升不上去，且返回 None 而不是"成功但没变"。
    assert_eq!(p.raise_tier(w, 2, &d.config.equipment.tiers), None);
}

/// 英雄出售/觉醒回手后，穿在他身上的所有份数都要回到库存。
/// 只脱一份的话，同名可叠三份的装备会永久少一份可用份数。
#[test]
fn 离场英雄脱下全部装备() {
    let mut p = pool();
    let r = roster(&[ProtoKeyCfg::Warrior]);
    let s = slots(3);
    let id = r.gods()[0].id;
    let free_before: u32 = p.entries().iter().map(|e| u32::from(e.free_copies())).sum();

    // 找两件不同装备，各穿一份，验证按 id 全脱。
    let indices: Vec<usize> = p
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, e)| e.free_copies() > 0)
        .map(|(i, _)| i)
        .take(2)
        .collect();
    assert_eq!(indices.len(), 2, "夹具至少要有两件可穿的装备");
    for &i in &indices {
        p.equip(i, id, &r, &s).expect("穿得上");
    }
    assert_eq!(p.worn_on(id).len(), 2);

    assert_eq!(p.unequip_departed(id), 2);
    assert!(p.worn_on(id).is_empty());
    let free_after: u32 = p.entries().iter().map(|e| u32::from(e.free_copies())).sum();
    assert_eq!(free_after, free_before, "脱下的份数必须回到库存");
}

/// 六种材质各有外形；未登记的材质不能变成"隐形装备"。
#[test]
fn 六种材质各有外形且未知材质有兜底() {
    for (material, want) in [
        ("meteor", GearShape::Blade),
        ("starsand", GearShape::Tome),
        ("divinewood", GearShape::Armor),
        ("frostiron", GearShape::Shield),
        ("thunder", GearShape::Ring),
        ("moonlight", GearShape::Orb),
    ] {
        assert_eq!(shape_of(material), want, "{material} 的外形不对");
    }
    assert_eq!(
        shape_of("新材质"),
        GearShape::Armor,
        "未登记材质应回落到护甲，而不是什么都不画"
    );
}

/// 同名叠三件时，三份实体不能完全重合——重合等于只画了一件。
#[test]
fn 同名叠三件的实体位置不重合() {
    for shape in GearShape::ALL {
        let a = gear_transform(shape, 0).translation;
        let b = gear_transform(shape, 2).translation;
        assert!(
            (a - b).length() > 0.1,
            "{shape:?} 的第一份与第三份几乎重合，叠三件看起来仍是一件"
        );
    }
}
