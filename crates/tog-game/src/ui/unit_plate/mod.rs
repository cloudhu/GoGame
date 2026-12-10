//! 单位名牌：血条 + 充能条 + 名字，浮在每一个单位头上。
//!
//! # 四个文件
//!
//! | 文件 | 管什么 | 一句话判据 |
//! |---|---|---|
//! | `plate` | 一块牌子由哪些部件组成 | 只有它定义尺寸与配色 |
//! | `spawn` | 一块牌子怎么建出来 | 只有它 `spawn` |
//! | `sync` | 每帧把牌子对齐到单位 | 只有它写 `Transform` / `Visibility` |
//! | `face` | 这块牌子该显示什么 | 纯函数，输入数据、输出 `PlateFace` |
//!
//! # 为什么牌子要“按需增删”而不是固定一批
//!
//! 单位来自两个互不相干的来源（我方 `Roster`、敌方 `EnemyPreview`），
//! 数量随波次变。固定一批牌子再按需隐藏，会出现“第 9 波多出来的两个敌人
//! 共用一块牌子”——因为谁也没规定哪块牌子归谁。所以牌子以 [`PlateKey`]
//! 为身份增删，`sync` 只负责让“有单位的”与“有牌子的”两个集合对齐。

/// 单位牌插件。
mod face;
mod plate;
mod spawn;
mod sync;

pub(crate) use face::*;
pub(crate) use plate::*;
pub(crate) use spawn::*;
pub(crate) use sync::*;

#[cfg(test)]
mod tests;

use bevy::prelude::*;

pub struct UnitPlatePlugin;

impl Plugin for UnitPlatePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup_layer)
            .add_systems(PostUpdate, sync_plates.after(TransformSystems::Propagate));
    }
}
