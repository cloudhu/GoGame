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

use tog_core::combat::Side;

use crate::gear::WornGearVisual;
use crate::resources::board::{BoardShape, GodAssets, GodEntry};

/// 神祇根实体。部件通过 `ChildOf` 挂在它下面。
///
/// # 为什么带 `#[require]`
///
/// `march` / `sync_god_lifecycle` / `animate_deaths` / `sync_plates` 全都按
/// `(&GodRoot, &mut Transform)` 或 `&GlobalTransform` 查。一个只有 `GodRoot`
/// 的实体**不会报错**——它只是悄悄不参与行军、不倒下、不挂牌。
/// 这类失效没有日志、没有 panic，只有"这尊神好像不动"。
///
/// `#[require]` 把"有根就有时空"写成类型的一部分，于是"忘了写全"从
/// 一个运行期症状变成一个编译期不可能。`Visibility` 同理：漏了它，
/// 模型建得出来，但 `animate_deaths` 写 `Visibility::Hidden` 时无处可写。
#[derive(Component)]
#[require(Transform, Visibility)]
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

/// 已彻底退出战场视野的角色。**这是一个"禁用组件"，不是一个普通标记。**
///
/// # 它和 `DiedState` 差在哪
///
/// `DiedState` 是标记：它说"本波倒下了"，但**任何查询照样看得见这个实体**。
/// 漏写 `Without<DiedState>` 的系统会去处理一具尸体——代价是"错误地看到"。
///
/// `Fallen` 在 `main` 里经 [`App::register_disabling_component`] 注册成
/// **默认查询过滤器**（`bevy_ecs::entity_disabling`）：所有不显式提及它的查询
/// 都看不见这个实体。漏写的代价是"看不到"——方向是安全的。
///
/// # 时间线（四档降级，不是一步到位）
///
/// 1. 规则层 `alive = false` → `sync_god_lifecycle` 换成 `DiedState`
/// 2. `animate_deaths` 播倒下 + 化掉（**此时还没有 `Fallen`，看得见**）
/// 3. 化完 → 写 `Visibility::Hidden`，**但这一帧不禁用**：可见性传播系统
///    （`visibility_propagate_system`）用的也是默认查询，禁用之后整棵子树
///    进不去，`Hidden` 传不到三层子实体，它们会照旧画在冻住的
///    `GlobalTransform` 上——和"尸体站着不动"是同一个病根。
/// 4. 下一帧（`Visibility` 已是 `Hidden`）→ 挂 `Fallen`，退出全部默认查询
/// 5. 下一波开战 → `sync_god_lifecycle` **先移除 `Fallen`**，再切回 `PrepareState`
///
/// 第 3、4 步的顺序由 [`crate::systems::lifecycle::gone_step`] 独占表达。
///
/// 第 5 步的"先移除"是硬约束：`sync_god_lifecycle` 自己的查询也带默认过滤器，
/// 不显式提及 `Fallen` 的话，它**再也看不见**这具尸体，角色将永远无法复活。
/// 所以它的查询里必须有 `Option<&Fallen>`（`Option<&T>` 算显式提及）。
///
/// # 为什么不是"销毁再重建"
///
/// 销毁会丢掉 `GodRoot{id}` 与模型实体的绑定，重建要重新 spawn 三层子实体、
/// 重新贴材质、重新算等级缩放。而"倒下的角色"和"活着的角色"**组件组合本来就
/// 只差一个标记**——用禁用组件表达，零分配、零重算。
///
/// 卖出仍然走 `despawn`：`EntityCommands` 不经查询过滤，对 `Fallen` 实体同样有效。
#[derive(Component, Debug)]
pub struct Fallen;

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

/// 神像的基准缩放（**表现参数**）。
///
/// 0.45：角色高 1.3 × 0.45 = 0.585 世界单位，约等于 0.45 个格宽。
/// 再大前后排就会互相遮挡，站位读不出来；再小则看不清等级带来的放大。
pub const GOD_BASE_SCALE: f32 = 0.45;

/// 生成一尊神祇的表现体，返回根实体。
///
/// 起手阵容与"打出上阵"共用这一个函数。分开写两份的后果不是多几行代码，
/// 而是有一处加了新部件、另一处没加——玩家会看到两种长得不一样的神，
/// 而且只有其中一种会随等级发光。
pub(crate) fn spawn_god(
    commands: &mut Commands,
    assets: &GodAssets,
    materials: &mut Assets<StandardMaterial>,
    shape: &BoardShape,
    god: &GodEntry,
) -> Entity {
    let base = shape.seat(Side::Player, god.row, god.col);
    let color = god.pantheon.color;

    let root = commands
        .spawn((
            GodRoot { id: god.id },
            // 身上画着哪几件装备。默认空，`sync_gear_visuals` 会在第一帧
            // 按 `GearPool` 补齐——上阵时已经穿着装备的那一尊不会裸着出现。
            WornGearVisual::default(),
            // 初始就按基准缩放：`apply_level_visuals` 只在 `Roster` 变化时跑，
            // 第一帧之前若不设，会闪一下"人跟格子一样高"的原尺寸。
            Transform::from_translation(base).with_scale(Vec3::splat(GOD_BASE_SCALE)),
            Visibility::default(),
        ))
        .id();

    // 躯干
    //
    // 三个部件的 `Pickable::IGNORE` 不是省事：网格拾取默认**所有网格都可拾取且遮挡**，
    // 于是站在格子上的神会把脚下的格子挡掉——点他身上什么都收不到，
    // 而"点单位 = 查看属性"这条规则就永远触发不了。让射线穿过去、落到格子上，
    // 点击语义就统一成"点格子"：左键放置/查看，右键拖拽换位/出售。
    commands.spawn((
        Mesh3d(assets.body.clone()),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.7,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.65, 0.0),
        GodPart::Body,
        Pickable::IGNORE,
        ChildOf(root),
    ));

    // 头
    commands.spawn((
        Mesh3d(assets.head.clone()),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.90, 0.82, 0.68),
            perceptual_roughness: 0.8,
            ..default()
        })),
        Transform::from_xyz(0.0, 1.58, 0.0),
        GodPart::Head,
        Pickable::IGNORE,
        ChildOf(root),
    ));

    // 冠：唯一随等级发光的部件，作为"变强"的视觉锚点
    commands.spawn((
        Mesh3d(assets.crown.clone()),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.95, 0.84, 0.45),
            emissive: LinearRgba::rgb(0.0, 0.0, 0.0),
            perceptual_roughness: 0.3,
            ..default()
        })),
        Transform::from_xyz(0.0, 2.02, 0.0),
        GodPart::Crown,
        Pickable::IGNORE,
        ChildOf(root),
    ));

    root
}
