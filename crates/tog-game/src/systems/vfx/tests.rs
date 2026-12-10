//! 纯函数的护栏。
//!
//! 这个模块的绝大多数代码画不出东西就没人发现出错（错的是画面，不是类型），
//! 所以凡是能抽成纯函数的部分都抽了出来，并由这里钉住。

use super::*;
use tog_core::combat::{BattleEvent, Side};

fn attack(tick: u32) -> BattleEvent {
    BattleEvent::Attack {
        tick,
        attacker: 1,
        target: 100,
        damage: 42.0,
        crit: false,
        crushed: false,
        target_hp_left: 10.0,
    }
}

#[test]
fn 同一段战报只翻一次() {
    let log = vec![attack(1), attack(2)];
    let mut cursor = 0;
    let first = drain_events(&log, &mut cursor);
    assert_eq!(first.len(), 2);
    assert_eq!(cursor, 2);
    assert!(
        drain_events(&log, &mut cursor).is_empty(),
        "光标不动会让同一个飘字播两遍"
    );
}

#[test]
fn 新增战报接着上次的光标播() {
    let mut log = vec![attack(1)];
    let mut cursor = 0;
    assert_eq!(drain_events(&log, &mut cursor).len(), 1);
    log.push(BattleEvent::Death {
        tick: 2,
        unit: 100,
        side: Side::Enemy,
    });
    let next = drain_events(&log, &mut cursor);
    assert_eq!(next.len(), 1, "只该播新加的那条");
    assert!(matches!(next[0], VisualEvent::Death { unit: 100, .. }));
}

#[test]
fn 暴击与碾压各有独立信号() {
    let tint = slot_tint(0);
    let (plain, _, s0) = damage_label(12.0, false, false, tint);
    let (crit, _, s1) = damage_label(12.0, true, false, tint);
    let (crush, _, s2) = damage_label(12.0, false, true, tint);
    assert_eq!(plain, "-12");
    assert!(crit.starts_with('暴'));
    assert!(crush.starts_with('碾'));
    assert!(s2 > s1 && s1 > s0, "越重的击打字号越大");
}

/// 六个槽位的配色必须**两两不同**：同色等于没解决"谁打的"。
#[test]
fn 六个槽位配色互不相同() {
    let tints: Vec<Color> = (0..PLAYER_TINTS.len()).map(slot_tint).collect();
    for i in 0..tints.len() {
        for j in (i + 1)..tints.len() {
            let (a, b) = (tints[i].to_srgba(), tints[j].to_srgba());
            let d = (a.red - b.red).abs() + (a.green - b.green).abs() + (a.blue - b.blue).abs();
            assert!(
                d > 0.15,
                "槽位 {i} 与 {j} 的颜色太接近（差 {d:.3}），混战里读不出是谁"
            );
        }
    }
}

/// 越界槽位钳到最后一色，不 panic、不透明。
#[test]
fn 槽位越界不透明() {
    let c = slot_tint(99).to_srgba();
    assert!(
        c.alpha > 0.99,
        "兜底色不能是透明的：那会让「没画出来」和「没配色」变成同一帧"
    );
    assert_eq!(c.red, slot_tint(5).to_srgba().red);
}

/// 提亮：0 是原色，1 是白；单调。
#[test]
fn 提亮端点单调() {
    let base = slot_tint(0);
    let none = lighten(base, 0.0).to_srgba();
    let b = base.to_srgba();
    assert!((none.red - b.red).abs() < 1e-5 && (none.green - b.green).abs() < 1e-5);
    let full = lighten(base, 1.0).to_srgba();
    assert!(
        (full.red - 1.0).abs() < 1e-5 && (full.blue - 1.0).abs() < 1e-5,
        "k=1 应为纯白"
    );
    let half = lighten(base, 0.5).to_srgba();
    assert!(
        half.red > b.red && half.red < 1.0,
        "中间值应严格介于两者之间"
    );
}

/// 颜色编码归属：同一击里暴击只改亮度，不改色相。
///
/// 这条钉的是"颜色说谁打的、字形说多重"这个分工。若有人把暴击改回
/// 固定红色，六人混战里"这一下是谁打的"就又要靠数飘字的位置去猜。
#[test]
fn 谁打的不因暴击而变() {
    let tint = slot_tint(3);
    let plain = damage_label(10.0, false, false, tint).1.to_srgba();
    let crit = damage_label(10.0, true, false, tint).1.to_srgba();
    // 提亮只往白靠，不改变相对关系：红的占比高、蓝的低的格局保持
    assert!(crit.red >= plain.red - 1e-5, "提亮不该让任一通道变暗");
    assert!(crit.blue >= plain.blue - 1e-5);
    // 换一个人打，颜色必须变
    let other = damage_label(10.0, false, false, slot_tint(1)).1.to_srgba();
    let d = (plain.red - other.red).abs() + (plain.blue - other.blue).abs();
    assert!(d > 0.1, "换个人出手，颜色应该换");
}

/// 这一条钉的是"棋盘上人没了"那次事故：玩家阵亡走溶解 → `despawn`，
/// 下一波 `begin_battle` 重建了战斗单位却没重建模型，于是那尊神永久消失，
/// 同名卡也没法拖上去合成。规则层从头到尾是对的，错的是表现层。
#[test]
fn 玩家阵亡不销毁模型敌人阵亡才销毁() {
    assert!(!disposes_on_death(Side::Player));
    assert!(disposes_on_death(Side::Enemy));
}

/// 三种远程角色拿到三种弹道，近战没有弹道。
#[test]
fn 弹道按角色分流() {
    use tog_config::combat::ProtoKeyCfg;
    use tog_core::combat::DamageKind;
    assert_eq!(
        ballistic_of(ProtoKeyCfg::Ranger, DamageKind::Physical, 3),
        Ballistic::Arrow,
        "游侠/弓手应抛射"
    );
    assert_eq!(
        ballistic_of(ProtoKeyCfg::Warrior, DamageKind::Physical, 2),
        Ballistic::Bolt,
        "远程物理（枪手/弩手）应直射"
    );
    assert_eq!(
        ballistic_of(ProtoKeyCfg::Mage, DamageKind::Magical, 3),
        Ballistic::Spell,
        "法师应走曲线"
    );
    assert_eq!(
        ballistic_of(ProtoKeyCfg::Support, DamageKind::Magical, 2),
        Ballistic::Spell,
        "辅助的法术腿也是曲线，不按射程改形态"
    );
    assert_eq!(
        ballistic_of(ProtoKeyCfg::Assassin, DamageKind::Physical, 1),
        Ballistic::Melee,
        "近战不该画飞行物"
    );
}

/// 三种弹道的数值参数各司其职，且都落得出像样的尾迹。
///
/// 钉三件事：**近战没有飞行物**、**尾迹不能稀到只剩两点**、
/// **弧高与侧弯的排序**（弓手比枪手高、只有法术拐弯）。
/// 最后一条尤其容易改坏——把 `arc` 抄错一个数，
/// 画面上是"箭飞得有点平"，而没有任何报错。
#[test]
fn 弹道参数按角色分流且尾迹不稀() {
    assert!(
        ballistic_spec(Ballistic::Melee).is_none(),
        "近战不该有飞行物"
    );
    for style in [Ballistic::Arrow, Ballistic::Bolt, Ballistic::Spell] {
        let spec = ballistic_spec(style).expect("远程都该有参数");
        assert!(spec.dur > 0.0, "{style:?} 的飞行时长为零");
        assert!(spec.gap > 0.0, "{style:?} 的尾迹间隔为零");
        assert!(spec.dot_r > 0.0, "{style:?} 的尾迹点半径为零");
        // 比值是 `hold` 无关量：`TOG_VFX_HOLD` 同时放大 dur 与 gap，
        // 所以这条断言在开不开截图开关时都成立。
        let dots = spec.dur / spec.gap;
        assert!(dots >= 6.0, "{style:?} 全程只落 {dots:.1} 颗尾迹点，太稀");
    }
    let arrow = ballistic_spec(Ballistic::Arrow).expect("弓手");
    let bolt = ballistic_spec(Ballistic::Bolt).expect("枪手");
    let spell = ballistic_spec(Ballistic::Spell).expect("法师");
    assert!(arrow.arc > bolt.arc, "弓手该比枪手抛得更高");
    assert_eq!(bolt.lateral, 0.0, "直射不该拐弯");
    assert!(spell.lateral > 0.0, "法术该有侧弯");
}

/// 弓手：两端在地面，中段明显抬高。
#[test]
fn 弓手弹道中段最高() {
    let (from, to) = (Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0));
    let start = ballistic_point(from, to, 1.05, 0.0, 0.0);
    let mid = ballistic_point(from, to, 1.05, 0.0, 0.5);
    let end = ballistic_point(from, to, 1.05, 0.0, 1.0);
    assert!(start.y.abs() < 1e-4 && end.y.abs() < 1e-4);
    assert!((mid.y - 1.05).abs() < 1e-4, "中段应抬到 arc 高度");
    assert!(mid.z > start.z && mid.z < end.z, "水平方向应匀速推进");
}

/// 枪手：几乎是一条直线，抬升不超过 0.15。
#[test]
fn 直射弹道几乎贴直线() {
    let (from, to) = (Vec3::ZERO, Vec3::new(0.0, 0.0, 8.0));
    for i in 0..=10 {
        let t = i as f32 / 10.0;
        let p = ballistic_point(from, to, 0.10, 0.0, t);
        assert!(p.y <= 0.11, "直射在 t={t} 抬得太高：{}", p.y);
        assert!(p.x.abs() < 1e-5, "直射不该有侧向偏移");
    }
}

/// 法师：中段侧向偏出去，终点必须回到目标身上。
#[test]
fn 法术弹道先弯出去再回到目标() {
    let (from, to) = (Vec3::ZERO, Vec3::new(0.0, 0.0, 8.0));
    let mid = ballistic_point(from, to, 0.45, 0.55, 0.5);
    let end = ballistic_point(from, to, 0.45, 0.55, 1.0);
    assert!(mid.x.abs() > 0.4, "中段应明显偏离直线：{}", mid.x);
    assert!((end - to).length() < 1e-4, "终点必须落在目标上");
}
