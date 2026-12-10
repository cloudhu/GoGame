//! 单测。

use super::*;
use crate::hud::INK;
use crate::resources::board::Roster;
use crate::resources::enemy::EnemyPreview;

#[test]
fn 己方未觉醒画三格合成进度() {
    let face = player_face("关胜", 138, false, 1);
    assert_eq!(face.text, "关胜 Lv138 ●○○");
    assert_eq!(face.color, INK);
}

#[test]
fn 己方觉醒后换符号也换色() {
    let face = player_face("关胜", 138, true, 3);
    assert_eq!(face.text, "关胜 Lv138 ★");
    assert_eq!(
        face.color, AWAKE_INK,
        "金身必须换色，只换符号扫一眼看不出来"
    );
}

#[test]
fn 进度超过三格也只画三格() {
    // 觉醒那一张会再记一次账，账本里可能出现 4；牌上画第四个点会撑破 88px。
    assert_eq!(player_face("关胜", 90, false, 9).text, "关胜 Lv90 ●●●");
}

#[test]
fn 敌方未觉醒也留一个可读的星位() {
    let face = enemy_face("帷幕守卫", 21, false);
    assert_eq!(face.text, "帷幕守卫 Lv21 ☆");
    assert_eq!(face.color, ENEMY_INK);
}

#[test]
fn 两边的金身要能分开() {
    let boss = enemy_face("帷幕守卫", 21, true);
    assert_eq!(boss.text, "帷幕守卫 Lv21 ★");
    assert_eq!(boss.color, ENEMY_AWAKE_INK);
    assert_ne!(
        boss.color, AWAKE_INK,
        "两边都用白金的话，扫一眼分不清是谁家的金身"
    );
}

#[test]
fn 敌方名字色必须与己方不同() {
    // 敌我识别的第一眼信号：己方饱和、敌方去色（与模型配色同一条规则）。
    // 只守"不同且更暗"这一条，具体数值可以调。
    assert_ne!(ENEMY_INK, INK);
    let sum = |c: Color| {
        let s = c.to_srgba();
        s.red + s.green + s.blue
    };
    assert!(sum(ENEMY_INK) < sum(INK), "敌方名字不能比己方还亮");
}

#[test]
fn 预览缺失时敌方牌不消失() {
    let roster = Roster::empty(6);
    let preview = EnemyPreview::default();
    let face = face_of(PlateKey::enemy(101), &roster, &preview);
    assert_eq!(
        face.text, "敌兵 #101",
        "没有名字也要留一块牌——牌凭空消失会被读成\"这尊已经死了\""
    );
    assert_eq!(face.color, ENEMY_INK);
}

/// 牌位只在真动了的时候才重写。
///
/// 这条钉的是"整备期每帧重排整棵 UI"：位置写进 `Node.left/top` 会让
/// `bevy_ui` 把布局标脏，而整备期单位是静止的。修之前这里是无条件赋值，
/// 拆掉 `needs_move` 的阈值判断这条测试就会红。
#[test]
fn 位置变化不到半像素不重写() {
    // 亚像素抖动：静止单位因投影误差产生的噪声，不该触发重排。
    assert!(!needs_move(Val::Px(100.0), 100.0));
    assert!(!needs_move(Val::Px(100.0), 100.004));

    // 真的动了。
    assert!(needs_move(Val::Px(100.0), 101.0));
    assert!(needs_move(Val::Px(100.0), 99.9));

    // 还没写过（建牌时是 `-999` 之外的其他变体）：必须写。
    assert!(needs_move(Val::Auto, 100.0), "非 Px 一律视为需要写");
}
