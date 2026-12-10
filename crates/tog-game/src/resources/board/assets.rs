//! 神祇三个部件的网格句柄。
//!
//! 与规则无关，只为一件事：`meshes.add` 每次都会往 `Assets<Mesh>` 里塞一份
//! 新网格，而运行期"打出"会随时生成模型。句柄留在这里，装配时就建好一次。

use bevy::prelude::*;

/// 神祇三个部件的网格句柄。
///
/// 之前每次 `setup_board` 现算一份就够了；现在"打出"会在运行期随时生成模型，
/// 每上阵一尊都 `meshes.add` 一遍，`Assets<Mesh>` 里会累积一串没人引用的网格。
#[derive(Resource, Clone)]
pub(crate) struct GodAssets {
    pub(crate) body: Handle<Mesh>,
    pub(crate) head: Handle<Mesh>,
    pub(crate) crown: Handle<Mesh>,
}
