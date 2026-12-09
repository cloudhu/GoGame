//! 敌方模型的标记组件。
//!
//! 只标“这是敌人的模型”“它对应哪个战斗单位 id”。位置、材质、存活都在
//! 别处——`Transform` 由 `ui::enemy_view` 建，存活由 `systems::state` 判。

use bevy::prelude::*;

/// 敌方模型标记。离开战斗 / 换房时清掉，避免上一场的敌人留在棋盘上。
#[derive(Component)]
pub(crate) struct EnemyView;

/// 模型对应的敌方单位 id。受击特效与属性面板都按 id 反查，
/// 不靠「第几个实体」——实体顺序在 despawn 之后就不再可靠。
#[derive(Component)]
pub(crate) struct EnemyMarker(pub u32);
