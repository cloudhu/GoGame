//! 键盘选神：数字键 1–6 → `Roster.selected`。
//!
//! 这是**输入翻译层**。它只把按键变成“选中第几尊”，不推进规则、不画界面。
//! 为什么单独一层：选神要跟 `sync_roster_capacity` 抢 `Roster`，
//! 而“谁先写”必须在调度里看得见（`SimSet::Input`），藏进 UI 系统就看不见了。

use bevy::prelude::*;
use tog_core::Rules;

use crate::data::GameData;
use crate::resources::board::{GodEntry, Roster};

// 2026-12-07：`march_out`（开战时全场朝河推一格）已删除。
//
// 它原本是表现层对"位置推进"的**模拟**，而规则层一直没有位置概念。
// 射程上线后规则层有了 `Unit::front`，推进由 `Battle::step` 写入战报
//（`BattleEvent::Advance`），表现层照着播即可。
// 保留两个来源的后果不是报错，而是"画面上已经冲到河岸、规则上还在后排"——
// 两者各自都说得通，只有玩家看出来的那一下才露馅。
/// 输入处理。整备阶段唯一的可变入口。
pub(crate) fn handle_input(
    keys: Res<ButtonInput<KeyCode>>,
    mut roster: ResMut<Roster>,
    data: Res<GameData>,
    pilot: Res<crate::pilot::Pilot>,
) {
    // 天赋三选一占用着 1/2/3，而这里用 1–6 选神——必须让路。
    if crate::pilot::talent_locked(&pilot) {
        return;
    }
    let digit_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
    ];
    for (i, key) in digit_keys.iter().enumerate() {
        if keys.just_pressed(*key) && i < roster.gods().len() {
            roster.selected = i;
            if let Some(g) = roster.gods().get(i) {
                println!(
                    "选中 {}（{}系）Lv {} {} ×{:.2}",
                    g.name,
                    g.pantheon.name,
                    g.level,
                    data.rules.grades.name(g.level),
                    data.rules.level.mult(g.level)
                );
            }
        }
    }

    let i = roster.selected;
    if i >= roster.gods().len() {
        return;
    }
    // 先把 id 取出来：下面的写入按 id 走，下标只用来读当前值。
    // 用 id 而不是下标，是因为写错下标不会报错——`roster.gods()[9]` 会 panic，
    // 而 `roster.gods()[2] = …` 只会安静地改错人。
    let id = roster.gods()[i].id;

    let max_level = data.rules.level.range().max;
    if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
        let next = roster.gods()[i].level.saturating_add(50).min(max_level);
        roster.set_level(id, next);
        report(&roster.gods()[i], &data.rules);
    }
    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
        let next = roster.gods()[i]
            .level
            .saturating_sub(50)
            .max(data.rules.level.range().min);
        roster.set_level(id, next);
        report(&roster.gods()[i], &data.rules);
    }

    // 跳到下一个质变节点——用来快速验证各档视觉差异。
    // 用 Tab 而不是空格：空格是"推进阶段"（开战/继续），归状态机管。
    if keys.just_pressed(KeyCode::Tab) {
        let next = data
            .rules
            .grades
            .tiers()
            .iter()
            .map(|t| t.level)
            .find(|&lv| lv > roster.gods()[i].level)
            .unwrap_or(data.rules.level.range().min);
        roster.set_level(id, next);
        report(&roster.gods()[i], &data.rules);
    }
}

fn report(g: &GodEntry, rules: &Rules) {
    println!(
        "  → {} Lv {:<3} {:<5} 倍率 ×{:.2}  词条槽 {}  原型 {}",
        g.name,
        g.level,
        rules.grades.name(g.level),
        rules.level.mult(g.level),
        rules.grades.tag_slots(g.level),
        g.proto.name()
    );
}
