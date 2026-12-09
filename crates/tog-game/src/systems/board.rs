//! 棋盘装配系统：建 `Roster` / `BoardShape`，挂演示阵容。
//!
//! 界面构造在 `ui::board_view`，键盘选神在 `delegates::board_input`，
//! 行军与阵亡在 `systems::lifecycle`。这里只做“开局把数据准备好”。

use bevy::prelude::*;
use tog_core::Rules;

use crate::data::GameData;
use crate::delegates::board_input::handle_input;
use crate::resources::board::{BoardShape, Roster};
use crate::ui::board_view::{apply_level_visuals, setup_board, update_selection_ring};

/// 棋盘插件。
pub struct BoardPlugin;

impl Plugin for BoardPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreStartup, (build_roster, build_shape))
            .add_systems(Startup, (apply_demo_levels, setup_board).chain())
            .add_systems(
                Update,
                (
                    // 选神用数字键 1–6，与三选一共用按键；它读的是 `Roster`，
                    // 而 `sync_roster_capacity` 写容量——两者必须在同一个集合里排队，
                    // 否则"按了没反应 / 按了选错人"只会以概率出现。
                    handle_input.in_set(crate::state::SimSet::Input),
                    apply_level_visuals,
                    update_selection_ring,
                    // 行军、阵亡、复活、收兵都在 `systems/lifecycle.rs`：
                    // 它们共用 `Transform`，必须彼此串行，放在一个插件里
                    // 才看得见这条约束。
                ),
            );
    }
}

fn build_roster(mut commands: Commands, data: Res<GameData>, pilot: Res<crate::pilot::Pilot>) {
    let roster = Roster::from_config(&data.config, &pilot);
    println!(
        "上阵 {} 尊：{}",
        roster.gods.len(),
        roster
            .gods
            .iter()
            .map(|g| format!("{}({})", g.name, g.pantheon.id))
            .collect::<Vec<_>>()
            .join(" / ")
    );
    commands.insert_resource(roster);
}

fn build_shape(mut commands: Commands, data: Res<GameData>) {
    commands.insert_resource(BoardShape::from_config(&data.config));
}

/// 视觉验证入口：设 `TOG_DEMO_LEVELS=1` 时把每尊神依次摆到各质变节点
/// （1 / 100 / 200 / 300 / 500 / 999），一张截图即可对比全部档位。
///
/// 这不是调试残留——它是"质变是否可感知"这条验收标准的唯一可复现证据。
fn apply_demo_levels(mut roster: ResMut<Roster>, data: Res<GameData>) {
    if std::env::var("TOG_DEMO_LEVELS").is_err() {
        return;
    }
    let levels = demo_levels(&data.rules);
    for (i, god) in roster.gods.iter_mut().enumerate() {
        if let Some(level) = levels.get(i) {
            god.level = *level;
        }
    }
    println!("▶ 已应用 demo 等级：{levels:?}");
}

/// 依次取「基础档 + 每个质变节点的等级」，够摆满棋盘时截断。
fn demo_levels(rules: &Rules) -> Vec<u16> {
    let mut levels = vec![rules.level.range().min];
    levels.extend(rules.grades.tiers().iter().map(|t| t.level));
    levels
}
