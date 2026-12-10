//! drop —— 装备从哪儿来：开局铺货、房间掉落、按上限补货。
//!
//! 三个入口都是"往池子里加一份"，差别只有数量与凭据。

use super::*;
/// 启动时把配置里的 20 件搬进资源。
///
/// `TOG_GEAR_ALL` 会让它们**立刻全部可穿**——那是给"裸装 vs 三件"
/// 对照实验用的，理由见 `flags::Flags::gear_all`。
pub(crate) fn init_pool(
    mut commands: Commands,
    data: Res<crate::data::GameData>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mut pool = GearPool::from_config(&data.config);

    // 六种外形的网格与材质：一次建好，之后每件装备只是 clone handle。
    let shapes = [
        meshes.add(Cuboid::new(0.06, 0.62, 0.06)),
        meshes.add(Cuboid::new(0.24, 0.30, 0.07)),
        meshes.add(Cuboid::new(0.52, 0.50, 0.10)),
        meshes.add(Cuboid::new(0.34, 0.44, 0.08)),
        meshes.add(Torus::new(0.10, 0.16)),
        meshes.add(Sphere::new(0.11)),
    ];
    let mats = GearShape::ALL.map(|s| materials.add(gear_material(s)));
    commands.insert_resource(GearVisualAssets {
        meshes: shapes,
        materials: mats,
    });
    if crate::flags::get().gear_all {
        let n = pool.entries().len();
        for i in 0..n {
            // 刚构造的池子里 `owned` 全是 false，所以每一条都该成功。
            let _ok = pool.grant(i, 1, &data.config.equipment.tiers);
            debug_assert!(_ok, "刚构造的池子里每件都该是未拥有的");
        }
        println!("▶ TOG_GEAR_ALL：20 件全部标为已拥有（仅用于对照实验）");
    }
    println!(
        "▶ 装备池就绪：{} 件定义 / {} 份已拥有，每神 {} 槽（全队上限已退役）",
        pool.entries().len(),
        pool.owned_count(),
        data.config.equipment.slots.per_god
    );
    commands.insert_resource(pool);
}

/// `TOG_AUTO_EQUIP=n`：整备页把全队**铺开**到 n 件。
///
/// # 为什么整备页只铺开、不叠满
/// 整备页还不知道玩家这一局会带几个人上场。若按 `per_god: 3` 直接补满，
/// 只上了一尊神的那一帧就会把三件全穿给他，后面再上场的人永远拿不到——
/// 实测过：`TOG_AUTO_EQUIP=3` 第一次布阵后日志是"关胜 ← 破军·弑神·破空"，
/// 另外两尊一行没有。
///
/// 所以这里把 `per_god` 临时收到 1：**人人先有一件**。阵容定下来之后，
/// 剩下的由 [`fill_gear`] 在开战前补——那时"你有几个人"已经不是猜测。
pub(crate) fn auto_equip(
    data: Res<crate::data::GameData>,
    state: Res<State<crate::state::AppState>>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
) {
    let n = crate::flags::get().auto_equip;
    if n == 0 || *state.get() != crate::state::AppState::Ready {
        return;
    }
    let Some(mut pool) = pool else { return };
    top_up(
        &mut pool,
        &roster,
        &GearSlotsCfg {
            per_god: 1,
            ..data.config.equipment.slots
        },
        n,
        "整备铺开",
    );
}

/// 开战前把全队补到 `TOG_AUTO_EQUIP` 件（真 `per_god`，可以叠给同一尊）。
///
/// 挂在 `OnEnter(AppState::Battle)`、排在 `begin_battle` 之前：
/// 那一刻阵容与手牌都已经定下来，是**唯一**能回答"这局带了几个人"的时刻。
/// 装备本身在 `begin_battle` 里只会被读一次，所以这里补完就赶得上。
pub(crate) fn fill_gear(
    data: Res<crate::data::GameData>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
) {
    let n = crate::flags::get().auto_equip;
    if n == 0 {
        return;
    }
    let Some(mut pool) = pool else { return };
    top_up(
        &mut pool,
        &roster,
        &data.config.equipment.slots,
        n,
        "开战前补齐",
    );
}

/// 补到全队 `n` 件；只在新穿上了东西时打日志。
pub(crate) fn top_up(
    pool: &mut GearPool,
    roster: &Roster,
    slots: &GearSlotsCfg,
    n: usize,
    why: &str,
) {
    let before = pool.total_worn();
    let added = pool.auto_equip(roster, slots, n);
    if added == 0 {
        return;
    }
    println!(
        "▶ TOG_AUTO_EQUIP（{why}）：{before} → {} 件（目标 {n}）",
        pool.total_worn()
    );
    for g in roster.gods() {
        println!("    {} ← {}", g.name, pool.describe(g.id));
    }
}
