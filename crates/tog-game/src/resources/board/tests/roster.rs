//! 阵容与账本：容量、上阵、合成换锦囊、收兵落点。

use super::shape;
use crate::board::GodEntry;
use crate::board::{MergeBook, PantheonView, ROSTER_SEATS, Roster};
use tog_core::combat::Side;

use crate::systems::lifecycle::home_seat;

/// 起手必须是空棋盘，人口取棋手等级给的那个数。
///
/// 这条钉的是试玩版的核心承诺：第一分钟的三步（布阵 → 合成 → 开战）
/// 里，第一步是**玩家**做的。系统先摆好三尊的话，"布阵"就退化成了
/// "双击手牌看它去哪"——而玩家连这里本来可以摆都不知道。
///
/// 人口单独断言，是因为"空棋盘 + 容量 0"也能让上面那句通过，
/// 而那样的开局是一张牌都打不出去。
#[test]
fn 起手是空棋盘且人口等于棋手等级() {
    let c = tog_config::Config::load_dir(&tog_config::Config::default_dir()).expect("配置应能加载");
    let roster = Roster::from_config(&c, &crate::pilot::Pilot::from_config(&c));
    assert!(
        roster.gods().is_empty(),
        "起手应当空棋盘，实际站着 {} 尊",
        roster.gods().len()
    );
    assert_eq!(
        roster.capacity,
        usize::from(c.pilot.level(1).deploy_cap),
        "起手人口应取棋手 Lv1 的 deploy_cap"
    );
    assert!(roster.capacity > 0, "容量为 0：一张牌都打不出去");
}

fn god_at(id: u32, row: u8, col: u8) -> GodEntry {
    GodEntry {
        id,
        name: format!("试{id}"),
        pantheon: PantheonView {
            id: "Metal".to_string(),
            name: "金".to_string(),
            color: bevy::prelude::Color::WHITE,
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
        // 夹具默认不是核心：薪火的核心加成是**可选**的一层，
        // 让它默认关掉，测试里要验它时各自显式打开。
        is_core: false,
    }
}

/// **缩上限不踢人**：容量可以因为棋手/铭文的负修正变小，但已在场的单位不动。
///
/// `sync_roster_capacity` 原来只放大，理由是"不能凭空少一个人"。担心是对的，
/// 结论错了：只放大等于让所有负修正静默失效（`docs/19 §12.6`）。
/// 正确的行为是——改上限、不动人、超编时禁止继续上阵。
#[test]
fn 容量缩小时不踢人但禁止再上阵() {
    let mut roster = Roster::empty(3);
    for (i, (row, col)) in [(0, 3), (0, 4), (1, 2)].into_iter().enumerate() {
        let id = u32::try_from(i).unwrap();
        assert!(roster.deploy(god_at(id, row, col)).is_some());
    }
    assert!(!roster.has_room(), "三尊上满后不该还有空位");

    roster.set_capacity(2);
    assert_eq!(roster.gods().len(), 3, "缩容量不得把单位踢下去");
    assert!(!roster.has_room(), "超编时应禁止继续上阵，而不是允许再上");
}

/// 演示阵容的容量必须等于它自己的人数。
///
/// # 这条钉的是「全队 6/3」
///
/// 装配那边按阵位数铺满六尊（演示态要给每个质变档位各摆一尊），
/// `sync_roster_capacity` 那边按棋手等级把上限压回 3——同一个量两个实现，
/// 开局第一帧面板就自相矛盾，日志还写着"撤到 3 以内前无法再上阵"，
/// 而"撤下"这条路在"上阵是承诺"那次改动之后已经不存在了。
///
/// 顺带钉住试玩态的口径没被演示分支带偏：不钉住时仍然读棋手等级。
#[test]
fn 演示阵容的容量等于阵位数() {
    let data = crate::data::GameData::load().expect("测试要能读到 config 目录");
    let pilot = crate::pilot::Pilot::from_config(&data.config);
    assert_eq!(
        Roster::capacity_for(&data.config, &pilot, true),
        ROSTER_SEATS.len(),
        "演示态容量必须等于它自己铺的阵位数，否则 n/cap 会出现 n > cap"
    );
    assert_eq!(
        Roster::capacity_for(&data.config, &pilot, false),
        usize::from(pilot.deploy_cap(&data.config)),
        "试玩态的容量仍由棋手等级（含天赋与铭文修正）决定"
    );
    // 测试夹具给多少就是多少：`empty` 必须钉住，否则它会跟着棋手等级漂。
    assert!(Roster::empty(3).pinned_capacity());
}

/// 容量能到 9，而棋盘只有 8 列——**同列重叠从"选择"变成"算术"**。
///
/// 这是人口超过列数后唯一新增的战术层：9 尊里必有两尊共列，
/// 而 `pick_target` 是按列选目标的，所以"集火"从此不可避免。
/// 这条测试钉的是这个前提本身（8 列 < 9 尊），不是散列算法。
#[test]
fn 九尊在八列上必有一列两人() {
    let s = shape();
    assert_eq!(s.cols, 8);
    let mut roster = Roster::empty(9);
    // 前排铺满 8 列，再在最后一列叠一尊。
    for col in 0..8u8 {
        let id = u32::from(col);
        assert!(roster.deploy(god_at(id, 0, col)).is_some());
    }
    assert!(
        roster.deploy(god_at(99, 1, 7)).is_some(),
        "容量 9 时第九尊必须放得下"
    );
    let stacked = roster.gods().iter().filter(|g| g.col == 7).count();
    assert_eq!(
        stacked, 2,
        "9 尊在 8 列上必然有一列两人——同列集火从此不可避免"
    );
}

/// 合成契约：攒 3 次换 1 张，不够时不扣。
///
/// 两个方向都要钉住：
///   · 不够就扣 → 玩家白丢两次合成，而手里没有锦囊；
///   · 够了不扣 → 一次合成换出很多张，锦囊变成流水。
#[test]
fn 合成三次换一张锦囊且不够时不扣() {
    let mut book = MergeBook::default();
    assert_eq!(book.pact(), 0, "开局计数应当是 0");

    book.bump_pact();
    book.bump_pact();
    assert!(!book.take_pact(3), "两次合成不够");
    assert_eq!(book.pact(), 2, "不够的时候不许扣");

    book.bump_pact();
    assert!(book.take_pact(3), "第三次够了");
    assert_eq!(book.pact(), 0, "扣掉 3 次之后清零");

    // 清账本要连计数一起清：漏了这一行，第二局开局会带着上一局的 2/3。
    book.bump_pact();
    book.clear();
    assert_eq!(book.pact(), 0, "重开一局要清零");
}

/// 收兵落点只认布阵表：战斗里推进到哪、攻击前冲到哪，都不参与。
#[test]
fn 收兵落点是布阵时的阵位而不是战斗位置() {
    let s = shape();
    let mut roster = Roster::empty(3);
    let first = roster.deploy(god_at(1, 0, 3)).expect("第一尊上阵");
    let second = roster.deploy(god_at(2, 1, 5)).expect("第二尊上阵");
    assert_eq!(
        home_seat(&roster, &s, first),
        Some(s.seat(Side::Player, 0, 3))
    );
    assert_eq!(
        home_seat(&roster, &s, second),
        Some(s.seat(Side::Player, 1, 5))
    );
    assert_eq!(home_seat(&roster, &s, 999), None, "没有这个 id 就不动");
}

/// 换座位只动 `row`/`col`：id、等级、账本都跟着人走。
///
/// `swap_seats` 是"两个人互换"这条规则的唯一实现。写成两处
/// `gods[a].row = …` 时，最典型的坏法是两次赋值顺序颠倒，结果两人落到同一格——
/// 而那种错只在渲染时才看得出来（两个模型叠在一起）。
#[test]
fn 换座位不动身份与账本() {
    let mut roster = Roster::empty(3);
    let a = roster.deploy(god_at(1, 0, 3)).expect("甲上阵");
    let b = roster.deploy(god_at(2, 1, 5)).expect("乙上阵");
    roster.set_level(a, 42);
    roster.mirror_merge(a, 2, false, 42);

    assert!(roster.swap_seats(a, b));
    let ga = roster.gods().iter().find(|g| g.id == a).expect("甲还在");
    let gb = roster.gods().iter().find(|g| g.id == b).expect("乙还在");
    assert_eq!((ga.row, ga.col), (1, 5), "甲去乙原来的位置");
    assert_eq!((gb.row, gb.col), (0, 3), "乙去甲原来的位置");
    assert_eq!(ga.level, 42, "换座位不该动等级");
    assert_eq!(ga.merges, 2, "换座位不该动合成账本");
}

/// 写等级按 id 走：给一个不存在的 id 什么也不改。
///
/// 上一版是 `roster.gods[i].level = …`。下标算错时它会安静地改到别人身上，
/// 而这正是"演示档位截图里有一尊等级不对"这类问题的来源——
/// 画面看起来正常，只有那一个数字是错的。
#[test]
fn 写等级找不到人就不改任何人() {
    let mut roster = Roster::empty(3);
    let a = roster.deploy(god_at(1, 0, 3)).expect("甲上阵");
    let before = roster.gods()[0].level;

    assert!(!roster.set_level(9999, 99), "不存在的 id 必须返回 false");
    assert_eq!(roster.gods()[0].level, before, "谁都不该被改");

    assert!(roster.set_level(a, 99));
    assert_eq!(roster.gods()[0].level, 99);
}

/// 清阵容只清人，账本与选中位各自归位。
#[test]
fn 清阵容之后画面上没有多余的人() {
    let mut roster = Roster::empty(3);
    roster.deploy(god_at(1, 0, 3)).expect("上阵");
    roster.selected = 1;

    roster.clear();
    assert!(roster.gods().is_empty(), "人必须清空");
    assert_eq!(roster.selected, 0, "选中下标要归零，否则下一次点格子会指空");
    assert!(roster.has_room(), "清空之后一定还有位置");
}
