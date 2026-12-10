//! visual —— 穿上身的那些件要看得见：形状、材质、挂点、同步。
//!
//! 二十件成装共用六种形状、六种材质，形状由 id 推导。
//! 这里只读 [`super::pool`]，从不改账本——模型是投影。

use super::*;
// ── 装备实体：穿在身上的那一件，要看得见 ────────────────────────────

/// 装备的六种外形，按 `equipment.ron` 的 `material` 分。
///
/// # 为什么按材质而不是按 id
///
/// 20 件成装共用 6 种材质，材质本来就是"它长什么样"的语义
/// （陨铁是兵刃、星砂是书、神木是甲）。按 id 写 20 个分支，
/// 下一次加一件装备就会漏一支，而症状只是"新装备穿上去看不见"。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GearShape {
    Blade,
    Tome,
    Armor,
    Shield,
    Ring,
    Orb,
}

impl GearShape {
    pub(crate) const ALL: [Self; 6] = [
        Self::Blade,
        Self::Tome,
        Self::Armor,
        Self::Shield,
        Self::Ring,
        Self::Orb,
    ];

    fn index(self) -> usize {
        match self {
            Self::Blade => 0,
            Self::Tome => 1,
            Self::Armor => 2,
            Self::Shield => 3,
            Self::Ring => 4,
            Self::Orb => 5,
        }
    }
}

/// 材质 id → 外形。未登记的材质回落到护甲：**宁可多一块甲，不要看不见**。
pub(crate) fn shape_of(material: &str) -> GearShape {
    match material {
        "meteor" => GearShape::Blade,
        "starsand" => GearShape::Tome,
        "divinewood" => GearShape::Armor,
        "frostiron" => GearShape::Shield,
        "thunder" => GearShape::Ring,
        "moonlight" => GearShape::Orb,
        _ => GearShape::Armor,
    }
}

/// 第 `copy` 份同一外形的偏移。三份同名叠在同一尊身上时不能完全重合，
/// 否则玩家只看到一件，"叠三件"又变回卡面文案。
pub(crate) fn gear_transform(shape: GearShape, copy: usize) -> Transform {
    let n = copy as f32;
    let (translation, rotation) = match shape {
        // 右手侧握刀，略向前倾。
        GearShape::Blade => (
            Vec3::new(0.46 + 0.10 * n, 0.95, 0.06),
            Quat::from_rotation_z(-0.38),
        ),
        // 左手侧托书，封面朝外。
        GearShape::Tome => (
            Vec3::new(-0.44 - 0.09 * n, 1.02, 0.16),
            Quat::from_rotation_y(0.45),
        ),
        // 胸甲：挂在躯干**正面**，不是套在身上；叠第二件时向外让一点。
        //
        // 第一版写的是 `z = 0.02`、方块 0.50 宽——而躯干半径 0.36，
        // 整块甲被包在圆柱里面，截图里什么都看不见。装备实体存在的意义
        // 就是"一眼能认出"，藏进模型等于没做。
        GearShape::Armor => (Vec3::new(0.0, 0.82, 0.34 + 0.08 * n), Quat::IDENTITY),
        // 左臂盾。x 挪到 0.46：躯干半径 0.36，贴太近只露一条边。
        GearShape::Shield => (
            Vec3::new(-0.46 - 0.08 * n, 0.85, 0.10),
            Quat::from_rotation_y(0.25),
        ),
        // 头顶光环，平放。
        GearShape::Ring => (
            Vec3::new(0.30 + 0.09 * n, 1.92, 0.0),
            Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        ),
        // 肩侧浮球。
        GearShape::Orb => (Vec3::new(0.40 + 0.09 * n, 1.42, 0.18), Quat::IDENTITY),
    };
    Transform {
        translation,
        rotation,
        scale: Vec3::ONE,
    }
}

/// 挂在角色根实体下的装备实体。卸下时按它清场。
#[derive(Component)]
pub(crate) struct GearPart;

/// 这尊神当前画着哪几件。与 `GearPool::worn_on` 比对，变了才重建。
#[derive(Component, Default)]
pub(crate) struct WornGearVisual {
    shown: Vec<usize>,
}

/// 六种外形共用的网格与材质。建一次，之后只 clone handle。
#[derive(Resource)]
pub(crate) struct GearVisualAssets {
    pub(crate) meshes: [Handle<Mesh>; 6],
    pub(crate) materials: [Handle<StandardMaterial>; 6],
}

/// 按材质配六种颜色。颜色是**识别**用的，不承担任何数值语义。
pub(crate) fn gear_material(shape: GearShape) -> StandardMaterial {
    let (color, glow) = match shape {
        GearShape::Blade => (Color::srgb(0.78, 0.72, 0.62), 0.10),
        GearShape::Tome => (Color::srgb(0.55, 0.42, 0.95), 0.22),
        GearShape::Armor => (Color::srgb(0.72, 0.54, 0.30), 0.10),
        GearShape::Shield => (Color::srgb(0.45, 0.72, 0.85), 0.14),
        GearShape::Ring => (Color::srgb(0.95, 0.82, 0.35), 0.35),
        GearShape::Orb => (Color::srgb(0.55, 0.68, 1.00), 0.30),
    };
    let c = color.to_linear();
    StandardMaterial {
        base_color: color,
        emissive: LinearRgba::new(c.red * glow, c.green * glow, c.blue * glow, 1.0),
        perceptual_roughness: 0.55,
        ..default()
    }
}

/// 把「谁穿着哪几件」画到角色身上。
///
/// # 唯一真源仍是 `GearPool`
///
/// 这里不记账、不判断能不能穿：`worn_on(id)` 给出这一尊当前穿着哪些下标，
/// 与上一帧画过的比对，变了才拆旧建新。于是所有改变装备的路径
/// （`G` 键、装备牌、自动补齐、出售离场、重开一局）都**自动**同步，
/// 不需要在每个入口各写一句"别忘了更新模型"。
///
/// # 为什么每帧跑
///
/// 全队最多六尊、每尊最多三件，比对是几次整数比较。加 `is_changed` 判据
/// 反而会漏掉"新上阵的神在资源没变时生成"这条路径——那正是
/// `docs/27` 里说的"判据写在自己构造的夹具上，只验证夹具自己"。
pub(crate) fn sync_gear_visuals(
    mut commands: Commands,
    pool: Option<Res<GearPool>>,
    assets: Option<Res<GearVisualAssets>>,
    mut roots: Query<(Entity, &GodRoot, &mut WornGearVisual)>,
    parts: Query<(Entity, &ChildOf), With<GearPart>>,
) {
    let (Some(pool), Some(assets)) = (pool, assets) else {
        return;
    };
    for (root, god, mut visual) in &mut roots {
        let wanted = pool.worn_on(god.id);
        if wanted == visual.shown {
            continue;
        }
        // 先拆：不拆的话，卸下一件之后模型还挂在身上，
        // 玩家会以为"卸了但还在生效"——而那正是数值与画面分叉。
        for (entity, child_of) in &parts {
            if child_of.parent() == root {
                commands.entity(entity).despawn();
            }
        }
        let mut copies = [0usize; 6];
        for idx in &wanted {
            let Some(entry) = pool.entries().get(*idx) else {
                continue;
            };
            let shape = shape_of(&entry.cfg.material);
            let slot = shape.index();
            commands.spawn((
                Mesh3d(assets.meshes[slot].clone()),
                MeshMaterial3d(assets.materials[slot].clone()),
                gear_transform(shape, copies[slot]),
                GearPart,
                // 装备实体不参与拾取：它挂在角色身上，点它应该等于点角色，
                // 而"点角色 = 查看属性"由脚下的格子承担。
                Pickable::IGNORE,
                ChildOf(root),
            ));
            copies[slot] += 1;
        }
        visual.shown = wanted;
    }
}
