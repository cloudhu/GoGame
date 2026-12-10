//! 面板文案的单测。

use super::*;
use bevy::color::Color;
use tog_config::combat::ProtoKeyCfg;
use tog_core::combat::{DamageKind, Stats};

fn stats() -> Stats {
    Stats {
        atk: 105.0,
        mag: 0.0,
        max_hp: 979.0,
        def: 70.0,
        res: 28.0,
        atk_speed: 0.78,
        crit_rate: 0.0,
        crit_dmg: 1.5,
        pen: 0.0,
    }
}

#[test]
fn 九项属性按固定顺序排版() {
    let lines = stats_lines(&stats(), DamageKind::Physical);
    assert_eq!(lines.len(), 8, "九项里的法攻/物攻是同一行，共八行");
    assert!(lines[0].starts_with("血量"));
    assert!(lines[1].contains("行动条") && !lines[1].contains("蓝量"));
    assert!(lines[2].starts_with("物攻"));
    assert!(lines[3].starts_with("物防"));
    assert!(lines[4].starts_with("魔抗"));
    assert!(lines[5].starts_with("攻速"));
    assert!(lines[6].starts_with("暴击率"));
    assert!(lines[7].starts_with("暴击效果"));
}

#[test]
fn 法师面板写法攻不写物攻() {
    let lines = stats_lines(&stats(), DamageKind::Magical);
    assert!(lines[2].starts_with("法攻"));
}

#[test]
fn 钉住同一目标两次解除() {
    let mut i = Inspector::default();
    let t = Target::Hand(0);
    i.toggle(t);
    assert_eq!(i.shown(), Some(t));
    assert!(i.is_pinned());
    i.toggle(t);
    assert_eq!(i.shown(), None);
}

#[test]
fn 钉住时悬停别的目标不抢面板() {
    let mut i = Inspector::default();
    i.toggle(Target::Hand(0));
    i.enter(Target::Hand(1));
    assert_eq!(i.shown(), Some(Target::Hand(0)));
}

#[test]
fn 悬停离开清空未钉住的目标() {
    let mut i = Inspector::default();
    let t = Target::God(7);
    i.enter(t);
    i.leave(t);
    assert_eq!(i.shown(), None);
}

#[test]
fn 正文有行数上限() {
    let lines: Vec<String> = (0..40).map(|i| format!("行 {i}")).collect();
    let out = cap(lines);
    assert!(out.lines().count() <= MAX_LINES + 1);
    assert!(out.ends_with("…"));
}

#[test]
fn 原型枚举可用于属性测试() {
    let _ = ProtoKeyCfg::Warrior;
    let _ = Color::WHITE;
}
