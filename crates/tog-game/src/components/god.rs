//! 神祇（上阵角色）实体的组件。
//!
//! # 一个角色由什么组成
//!
//! ```text
//! GodRoot{id}                 身份：指向 Roster 里那一尊
//! ├─ PrepareState             状态：整备期（可布阵、可查看）
//! ├─ WarState                 状态：战斗中（可出手、可被击）
//! ├─ DiedState                状态：本波阵亡（不再出手、不再被选靶）
//! ├─ March(Vec3)              意图：正朝某个坐标行军
//! ├─ DeadGod{age,base,...}    过程：阵亡表现的进度（只活 0.56 秒）
//! └─ Transform / Visibility   表现：由 systems/lifecycle.rs 独家写
//! ```
//!
//! 状态用**三个零尺寸标记组件**而不是一个枚举字段：查询 `With<DiedState>`
//! 时不需要再比一次枚举，也不会出现"字段说是 Died、却没挂对应组件"的双份真相。
//! 三者互斥这条不变量由 `sync_god_lifecycle` 独家维护。
//!
//! # 为什么 `DeadGod` 是过程而不是状态
//!
//! 状态回答"他是不是死了"（`DiedState`），过程回答"倒下动画播到第几秒"。
//! 混成一个组件，复活时就得同时判断"已复活但动画没播完"这种中间态，
//! 而那个状态在规则上并不存在。

use bevy::prelude::*;

/// 神祇根实体。部件通过 `ChildOf` 挂在它下面。
#[derive(Component)]
pub struct GodRoot {
    /// 对应 `GodEntry::id`。**不是 `Vec` 下标**——增删会让下标失效。
    pub id: u32,
}

/// 神祇部件。`Crown` 会随等级改变发光。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum GodPart {
    /// 躯干。
    Body,
    /// 头。
    Head,
    /// 冠：质变的视觉锚点。
    Crown,
}

/// 己方格子。挂 `Pickable`，点击时由 `deploy.rs` 的 observer 接手。
///
/// 存的是**相对行**（0 = 贴河那一排），与 `BoardPos` 同一套，
/// 布阵逻辑不需要再减一次 `rows_per_side`。
#[derive(Component, Clone, Copy)]
pub struct CellTile {
    /// 相对行。
    pub row: u8,
    /// 列。
    pub col: u8,
}

/// 选中环。移动它表示当前选中的神祇。
#[derive(Component)]
pub struct SelectionRing;

/// 行军目标。挂上即表示"正在往这个坐标走"，走到了也不会自动摘——
/// 留着它反而有用：`march` 系统每帧只是在做一次"靠近"，无需状态机。
#[derive(Component)]
pub struct March(pub Vec3);

/// 整备状态：还没开打，或本波已经结束。
///
/// 允许布阵、换位、查看属性；不参与出手与被选靶。
#[derive(Component)]
pub struct PrepareState;

/// 战斗状态：本波正在打。
///
/// 与规则层的 `BattleSession` 同生共死，但**不是**它的镜像：
/// 规则层一帧内可能推进多个 tick，表现层的状态只在 `sync_god_lifecycle`
/// 那一帧对齐一次。
#[derive(Component)]
pub struct WarState;

/// 阵亡状态：本波已经倒下。
///
/// 它同时是表现层的"允许躺着"许可：只有挂着这个组件的实体，
/// `animate_deaths` 才会推进倒下动画。规则层的 `alive` 是判据来源，
/// 这个组件是判据在实体上的落点。
#[derive(Component)]
pub struct DiedState;

/// 阵亡表现的进度。
///
/// # 为什么记 `age` 和 `base`，不用 `Timer`
///
/// `age` 让这条动画能脱开 Bevy 单测（同 [`crate::systems::lifecycle::tilt`]
/// 收 `dt` 的理由）；`base` 是倒下瞬间的位置与缩放——每帧从 `Transform`
/// 现算的话，下沉与缩小会**逐帧累积**，最后模型沉到棋盘外面去。
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct DeadGod {
    /// 进入阵亡表现后过了多久（秒）。
    pub(crate) age: f32,
    /// 倒下瞬间的位置。化掉阶段以它为基准，不读当前 `Transform`。
    pub(crate) base: Vec3,
    /// 倒下瞬间的缩放（含等级放大）。恢复时按等级重算，不用它。
    pub(crate) base_scale: f32,
}
