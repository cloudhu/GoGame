//! 棋盘域的运行期状态：谁在场上、棋盘多大、模型句柄。
//!
//! # 这个模块里没有“实体”
//!
//! ECS 的实体是 `Entity(u64)`，它自己不携带任何字段——区分两尊神的不是
//! 不同的结构体，而是挂在它们身上的**组件组合**（见 `components::god`）。
//! 所以原来那个叫 `entities` 的文件夹没有了：名字说“实体”，装的却全是
//! `#[derive(Resource)]` 和值对象，只会让人以为“实体是这里的结构体”。
//!
//! # 数据所有权
//!
//! - `tog-core` 持有规则真值（等级、血量、战报）；
//! - 本模块持有**表现状态**（格坐标、选中态、模型句柄）；
//! - 两边用 [`GodEntry::id`] 对齐，World 里的 `GodRoot` 只是它的视图。
//!
//! 每帧推进不在这里，见 `systems::board` / `systems::lifecycle`。
//!
//! # 七个文件各管一件事
//!
//! | 文件 | 管什么 | 一句话判据 |
//! |---|---|---|
//! | `shape` | 棋盘多大、格心在哪、点到了哪一格 | 只有它知道 `CELL` |
//! | `pantheon` | 一行的名字与颜色 | 改配色只开这一个文件 |
//! | `god` | 一尊神上阵那一刻的镜像 | 它的字段没有一个属于棋盘 |
//! | `merge` | 本局每尊合到第几级 | 只认 `MergeKey`，不认识阵位 |
//! | `roster` | 现在谁站在哪、还能不能再上 | 唯一能改 `gods` 的地方 |
//! | `demo` | `TOG_DEMO_LEVELS` 那套阵容怎么铺 | 全模块唯一读演示态的地方 |
//! | `assets` | 神像三个部件的网格句柄 | 与规则无关，只省 `meshes.add` |
//!
//! 依赖是单向的：`demo → roster → {god, merge, shape, pantheon}`。
//! `demo` 只是一个**装配脚本**（`Roster::from_config`），它认识 `Roster`，
//! 而 `Roster` 不认识演示态——`pinned` 那个位是外界写进来的，不是它去读的。
//!
//! 这条方向是有代价的（`Roster` 得把 `pinned` / `next_id` 开放成 `pub(super)`），
//! 但反过来（`roster` 里 `if 演示态 { ... }`）会让“容量是多少”又长出第二个实现，
//! 而那个缺陷本仓库已经修过两次（见 [`Roster::capacity_for`]）。

mod assets;
mod demo;
mod god;
mod merge;
mod pantheon;
mod roster;
mod shape;

pub(crate) use assets::*;
pub(crate) use god::*;
pub(crate) use merge::*;
pub(crate) use pantheon::*;
pub(crate) use roster::*;
pub(crate) use shape::*;

#[cfg(test)]
mod tests;
