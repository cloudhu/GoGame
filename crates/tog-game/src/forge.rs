//! 装备的**获取与升阶**：掉落、定向铸造、淬炼升阶。
//!
//! # 这一层之前不存在，而配置层早就写好了
//!
//! `equipment.ron` 有六种基础件（带 `drops`）、二十件成装（带 `forge_dirs`）、
//! 五阶淬炼阶梯（带 `cost`）；`rooms.ron` 每个房型都写着 `grants`。
//! `docs/04 §1` 说得很清楚："基础件 → 定向铸造（3–4 方向）→ 成装，
//! 零失败、零金币、不可回退"。
//!
//! 但 `tog-game` 里一件都拿不到：`GearPool::from_config` 把 20 件全塞进库存，
//! 于是"装备从哪来"这个问题被绕过了——玩家开局就能穿三件，
//! 铸造、掉落、精英房的存在意义一起消失。那是**用一个假的库存掩盖零入口**。
//!
//! # 三层各管什么
//!
//! | 层 | 管什么 | 在哪 |
//! |---|---|---|
//! | 配置 | 掉哪种、能铸成哪几件、升一阶多少钱 | `equipment.ron` / `rooms.ron` |
//! | 规则 | 阶位怎么放大白值与条件 | `tog_core::gear::scale_*` |
//! | 本层 | 谁有货、铸了哪件、升到几阶 | [`Forge`] + [`GearPool`] |
//!
//! 分配规则（"这一件给谁"）不在本层——它在
//! `tog_config::equipment::next_auto_equip`，实机与量具共调同一份。
//!
//! # 掉落为什么是确定性的
//!
//! 同一次开局、同一个房号，掉的东西必须一样。理由不是"省事"，是
//! **可复现**：一局的曲线要能被量具重放，而重放的前提是输入相同。
//! 引入随机种子需要在 `Session` 里存它、在重开时重置它、在量具里模拟它——
//! 三处漏一处，"重开一局"就会变成"换一局"，而那正是 `restart_run`
//! 的注释里花了一整段去避免的事。
//!
//! 第一版用房号取模。它的副作用是"同一房号永远掉同一种材质"，
//! 而这在本作里不成立——房号是 1..=15 全局唯一，每局只会经过它一次。

use bevy::prelude::*;

use crate::board::Roster;
use crate::cards::Stamina;
use crate::data::GameData;
use crate::gear::GearPool;

/// 本局的铸造台：基础件篮 + 淬炼石。
///
/// 两个字段放在一起，是因为它们回答的是同一个问题——"我现在能铸什么、能升到几阶"。
/// 分开成两个资源会让"整备页显示铸造台"这个系统同时持有两份 `ResMut`，
/// 而那正是 `ctx.rs` 里警告的"凭空多一条独占边"。
#[derive(Resource)]
pub struct Forge {
    /// 基础件计数，下标与 `equipment.materials` 对齐。
    counts: Vec<u32>,
    /// 淬炼石余额。
    pub stones: u32,
    /// 本局铸出来的件数。战报里报一句，给"这局装备线走到哪"留个痕迹。
    pub forged: u32,
    /// 已经发过产出的房号。
    ///
    /// 存在的理由只有一条：**重打**。输了扣一点神火退回本房第一波，
    /// 再打赢时 `room_cleared` 会再一次为 `Some`——不记一笔，
    /// 同一个房会被发两次装备，而"烧神火重打"就变成了刷装备的手段。
    granted_rooms: Vec<u8>,
}

impl Forge {
    /// 起手给**一件**基础件。
    ///
    /// # 为什么不是零
    ///
    /// 零起手的量具曲线是：第 1 波血线 **23%**（三尊 Lv1、裸装打 115 PV），
    /// 而 `docs/22 §4` 给第 1 波的目标带是 55–65%。差的那一截全是装备——
    /// 三条命各 +50% 白值，就是"教学波"和"差点死"的差别。
    ///
    /// # 为什么只有一件，且必须是基础件
    ///
    /// 给成装是白送战力；给一件基础件是**白送一次铸造动作**。
    /// 后者正是第一局最需要被教的东西：玩家在第一次整备页按 F，
    /// 看到"陨铁 → 破军（战士件）"，就知道"这件是给谁的"。
    /// 而这个认知发生在第 1 波**之前**，比任何文字提示都早。
    ///
    /// 取 `materials[0]` 而不是随机：第一局的第一件必须是可预期的。
    /// 陨铁铸四件、全是战士向，而第一局的起手阵容里正好有战士。
    fn starting_counts(n: usize) -> Vec<u32> {
        let mut counts = vec![0; n];
        if let Some(first) = counts.first_mut() {
            *first = 1;
        }
        counts
    }

    /// 开局：一件基础件，零淬炼石。
    ///
    /// 第一局的淬炼石**全部来自房间**（精英 350 / BOSS 150）。
    /// 不给起手值是有意的：起手给 500 会让"精英房值不值得打"这个判断消失。
    #[must_use]
    pub fn new(data: &GameData) -> Self {
        Self {
            counts: Self::starting_counts(data.config.equipment.materials.len()),
            stones: 0,
            forged: 0,
            granted_rooms: Vec::new(),
        }
    }

    /// 重开一局时清空。**不重建资源**：与 `GearPool::unequip_all` 同一条理由——
    /// 重建会顺带换掉别的字段，而"重开应该回到起手"这件事只该有一个实现。
    pub fn reset(&mut self, data: &GameData) {
        self.counts = Self::starting_counts(data.config.equipment.materials.len());
        self.stones = 0;
        self.forged = 0;
        self.granted_rooms.clear();
    }

    /// 第 `i` 种基础件有几件。
    #[must_use]
    pub fn count(&self, i: usize) -> u32 {
        self.counts.get(i).copied().unwrap_or(0)
    }

    /// 入手 `n` 件。
    pub fn add(&mut self, i: usize, n: u32) {
        if let Some(c) = self.counts.get_mut(i) {
            *c = c.saturating_add(n);
        }
    }

    /// 用掉一件。没货返回 `false`。
    pub fn take(&mut self, i: usize) -> bool {
        match self.counts.get_mut(i) {
            Some(c) if *c > 0 => {
                *c -= 1;
                true
            }
            _ => false,
        }
    }

    /// 第一种有货的材质下标。
    #[must_use]
    pub fn first_stock(&self) -> Option<usize> {
        self.counts.iter().position(|c| *c > 0)
    }

    /// 库存总数。
    #[must_use]
    pub fn total_materials(&self) -> u32 {
        self.counts.iter().sum()
    }

    /// 面板一行字：`淬炼石 350 · 陨铁×2 星砂×1`。
    ///
    /// 空的时候写"还没有基础件"而不是留白——留白会让人以为这一行是坏的，
    /// 而它恰恰是玩家需要知道"我下一步该打哪个房"的地方。
    #[must_use]
    pub fn label(&self, data: &GameData) -> String {
        let mats: Vec<String> = data
            .config
            .equipment
            .materials
            .iter()
            .enumerate()
            .filter(|(i, _)| self.count(*i) > 0)
            .map(|(i, m)| format!("{}×{}", m.name, self.count(i)))
            .collect();
        let stock = if self.total_materials() == 0 {
            "还没有基础件".to_string()
        } else {
            mats.join(" ")
        };
        format!(
            "淬炼石 {} · {stock} · 已铸 {} 件",
            self.stones, self.forged
        )
    }
}

/// 铸造台插件：整备页的 `F` / `T` 两个键。
///
/// 排在 `SimSet::Input`（与 `gear_hotkeys` 同集）：它们都读"当前选中的神"，
/// 而 `SimSet::Equip` 里的自动装备会在这一帧之后才动 `GearPool`。
/// 顺序反过来时，玩家按 F 铸出来的那件会被同一帧的自动装备抢去穿——
/// 而自动装备的日志会写"自动穿上 1 件"，看起来一切正常。
pub struct ForgePlugin;

impl Plugin for ForgePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, init_forge)
            .add_systems(Update, forge_hotkeys.in_set(crate::state::SimSet::Input))
            // 自动铸造排在 `Input` 之后、`Equip` 之前：它读玩家这一帧的选神，
            // 而自动装备要能立刻穿上刚铸出来的那件。见 `auto_forge` 的注释。
            .add_systems(
                Update,
                auto_forge
                    .after(crate::state::SimSet::Input)
                    .before(crate::state::SimSet::Equip),
            );
    }
}

/// 启动时把铸造台放进资源。
///
/// 与 `GearPool` 一样在 `Startup`：两者都是"一局的容器"，
/// 而 `restart_run` 只清内容、不重建资源——见 `Forge::reset`。
fn init_forge(mut commands: Commands, data: Res<GameData>) {
    commands.insert_resource(Forge::new(&data));
}

/// 房间结算的产出。返回给战报用的几行人话。
///
/// `room` 是 `enemies.ron` 的房号，`kind` 是房型 id（`battle` / `elite` / `boss`）。
/// 两样都要：`kind` 决定给什么，`room` 决定给哪一种材质（确定性掉落）。
#[must_use]
pub(crate) fn grant_room_drops(
    room: u8,
    kind: &str,
    data: &GameData,
    forge: &mut Forge,
) -> Vec<String> {
    use tog_config::rooms::GrantCfg;

    // 重打会再走一次 `room_cleared`，所以房号要记账。见 `granted_rooms`。
    if forge.granted_rooms.contains(&room) {
        return Vec::new();
    }
    forge.granted_rooms.push(room);

    let Some(rt) = data
        .config
        .rooms
        .room_types
        .iter()
        .find(|r| r.id == kind)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();

    // 淬炼石：**金额取 rooms.ron 的 reward**，不取 economy 的。
    // 两处数值由 `check_rooms` 钉死（写错一处加载期就炸），
    // 所以取哪一份都对；取房型上的那一份是因为它就在"这个房给什么"的上下文里。
    if rt.grants.contains(&GrantCfg::ForgeStones) && rt.reward.forge_stones > 0 {
        forge.stones = forge.stones.saturating_add(rt.reward.forge_stones);
        out.push(format!("> 淬炼石 +{}", rt.reward.forge_stones));
    }

    // 基础件：掉哪一种由房号决定，理由见模块文档。
    if rt.grants.contains(&GrantCfg::BasicGearForge) {
        let cands = data.config.equipment.materials_dropping(&rt.id);
        if !cands.is_empty() {
            let pick = cands[(usize::from(room) * 7) % cands.len()];
            let m = &data.config.equipment.materials[pick];
            forge.add(pick, 1);
            out.push(format!("> 基础件 {} ×1（按 F 定向铸造）", m.name));
        }
    }

    out
}

/// 铸一件：用第一种有货的基础件，铸成**选中神能用的**那件成装。
///
/// 返回 `(提示语, 是否成功)`。抽成函数是因为它有两个调用方——
/// 人按 `F`，和 `TOG_AUTO_FORGE` 的自动路径。两处各写一遍的话，
/// "自动铸造"和"手动铸造"迟早会铸出不同的东西，而两边都不会报错。
fn forge_once(
    pool: &mut GearPool,
    forge: &mut Forge,
    roster: &Roster,
    data: &GameData,
) -> (String, bool) {
    let Some(mi) = forge.first_stock() else {
        return ("没有基础件：打战斗房或精英房才有掉落".to_string(), false);
    };
    let mat = &data.config.equipment.materials[mi];
    let targets = data.config.equipment.forge_targets(&mat.id);
    // 优先铸当前选中神能用的那件；没有对应该原型的，取第一件还没铸的。
    //
    // 方向必须由"选中神"决定，不能是"配置顺序第一件"：那样
    // `forge_dirs: 4` 就退化成 1，而"定向铸造"正是这套机制的全部内容。
    let want = roster.gods.get(roster.selected).map(|g| g.proto);
    let pick = targets
        .iter()
        .copied()
        .find(|&i| {
            !pool.entries()[i].owned
                && want.is_some_and(|p| pool.entries()[i].cfg.target_proto == p)
        })
        .or_else(|| targets.iter().copied().find(|&i| !pool.entries()[i].owned));
    let Some(idx) = pick else {
        return (
            format!("{} 能铸的 {} 件都已经铸过了", mat.name, targets.len()),
            false,
        );
    };
    let name = pool.entries()[idx].cfg.name.clone();
    let proto = pool.entries()[idx].cfg.target_proto;
    if !forge.take(mi) || !pool.grant(idx, 1, &data.config.equipment.tiers) {
        return ("铸造没成：基础件或装备状态对不上".to_string(), false);
    }
    forge.forged += 1;
    (
        format!("铸成 {name}（T1 · {}件）", proto.name()),
        true,
    )
}

/// 升一阶：给选中神穿的第一件装备。
///
/// `F` 与自动路径共用。体力价读 `rooms.prep.actions` 里 `tier_up` 那一行，
/// 不写死 1——写死的话，改配置的人会发现"体力扣得和面板上写的不一样"。
/// `only = Some(id)` 只给那一尊升（玩家按 `T` 时的语义）；
/// `None` 则挑**第一个身上有装备**的（自动路径的语义）。
///
/// # 为什么要这个参数
///
/// 自动路径里"选中的是哪尊"是 `auto_deploy` 布的最后一尊，
/// 而 `TOG_AUTO_EQUIP` 的三件是分给"穿得最少的那几尊"——两者经常不是同一尊。
/// 只看 `selected` 的话，自动路径会一直回报"这尊身上还没有装备"，
/// 于是淬炼石攒到 500 也一件都升不上去，而日志上看不出为什么
/// （2026-12-03 实机第一局就是这样：三件都铸了、一次升阶都没有）。
fn upgrade_once(
    pool: &mut GearPool,
    forge: &mut Forge,
    roster: &Roster,
    data: &GameData,
    stamina: &mut Stamina,
    only: Option<u32>,
) -> (String, bool) {
    let god = match only {
        Some(id) => roster.gods.iter().find(|g| g.id == id),
        None => roster
            .gods
            .iter()
            .find(|g| !pool.worn_on(g.id).is_empty()),
    };
    let Some(god) = god else {
        return match only {
            Some(_) => ("先在场上选一尊神".to_string(), false),
            None => ("场上没有一尊神穿着装备".to_string(), false),
        };
    };
    let god_id = god.id;
    let Some(&idx) = pool.worn_on(god_id).first() else {
        return (format!("{} 身上还没有装备", god.name), false);
    };
    let tier = pool.entries()[idx].tier;
    let name = pool.entries()[idx].cfg.name.clone();
    let Some(cost) = data.config.equipment.upgrade_cost(tier) else {
        return (format!("{name} 已经是 T{tier}，满阶了"), false);
    };
    if forge.stones < cost {
        return (
            format!(
                "{name} 升 T{} 要 {cost} 淬炼石，现有 {}",
                tier + 1,
                forge.stones
            ),
            false,
        );
    }
    let cost_stamina = data
        .config
        .rooms
        .prep
        .actions
        .iter()
        .find(|a| a.id == "tier_up")
        .map_or(1, |a| u32::from(a.cost));
    if stamina.current < cost_stamina {
        return (
            format!("升阶要 {cost_stamina} 体力，现有 {}", stamina.current),
            false,
        );
    }
    let max = data.config.equipment.max_tier();
    forge.stones -= cost;
    stamina.current -= cost_stamina;
    match pool.raise_tier(idx, max, &data.config.equipment.tiers) {
        Some(now) => (
            format!("{name} 升到 T{now}（花 {cost} 淬炼石）"),
            true,
        ),
        None => (format!("{name} 升不上去"), false),
    }
}

/// 整备页按键：`F` 铸造、`T` 升阶。
///
/// # 为什么方向由"选中的神"决定，而不是弹一个列表
///
/// `docs/04 §8 R14` 要求装备卡面标 ΔPV，而真实的选择界面需要卡面。
/// 在那之前做一个"点开列表挑一件"的界面，玩家只能看到三四个名字，
/// 等于在瞎选——这与 `gear_hotkeys` 里 `G` 的做法是同一个判断：
/// **先让链路通，再谈选得准**。
fn forge_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<crate::state::AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
    mut forge: ResMut<Forge>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<crate::cards::Toast>,
) {
    use crate::state::AppState;
    if *state.get() != AppState::Ready {
        return;
    }
    let Some(mut pool) = pool else { return };

    if keys.just_pressed(KeyCode::KeyF) {
        let (msg, ok) = forge_once(&mut pool, &mut forge, &roster, &data);
        if ok {
            println!("铸造：{msg}");
            toast.show(msg);
        } else {
            toast.warn(msg);
        }
    }
    if keys.just_pressed(KeyCode::KeyT) {
        let only = roster.gods.get(roster.selected).map(|g| g.id);
        let (msg, ok) = upgrade_once(&mut pool, &mut forge, &roster, &data, &mut stamina, only);
        if ok {
            println!("升阶：{msg}（淬炼石余 {}）", forge.stones);
            toast.show(msg);
        } else {
            toast.warn(msg);
        }
    }
}

/// `TOG_AUTO_FORGE`：整备页自动铸一件、再试着升一阶。
///
/// 排在 `SimSet::Equip` **之前**（`Input` 集之后）：自动装备会读刚铸出来的那件。
/// 反过来时，这一帧铸出来的装备要等下一帧才会被穿上，而 `auto_advance`
/// 只等 1 秒——4 倍速下那"一帧"会变成"最后一件裸装进 BOSS 战"。
fn auto_forge(
    state: Res<State<crate::state::AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
    mut forge: ResMut<Forge>,
    mut stamina: ResMut<Stamina>,
    // "停在哪一步"要报，但**只在原因变化时**报。
    //
    // 这里原本用 `Local<bool>`（只报第一次）。那是错的，而且错得很安静：
    // 第一帧阵容还是空的，第一次失败必然是"场上没有一尊神穿着装备"，
    // 于是这一句占掉了唯一的名额——之后"淬炼石不够"、"体力不够"
    // 这些**真正**的阻塞原因全部被吞掉。2026-12-03 实机第一局就撞上了：
    // 三件都铸了、350 淬炼石到手，日志上却只有开局那一句，看起来像升阶根本不存在。
    //
    // 改成记"上一次报的那句话"：同一条原因仍然只报一次（不会 60 行/秒刷屏），
    // 但原因一变就立刻再报。这才是这个开关承诺的东西——**断在哪一步可被日志回答**。
    mut reported: Local<Option<String>>,
) {
    use crate::state::AppState;
    if *state.get() != AppState::Ready {
        return;
    }
    if !crate::flags::get().auto_forge {
        return;
    }
    let Some(mut pool) = pool else { return };
    // 先铸满所有能铸的，再升阶——顺序不能反：
    // 升阶要求"这件已经穿在身上"，而没铸出来就没有可穿的东西。
    while forge.first_stock().is_some() {
        let (msg, ok) = forge_once(&mut pool, &mut forge, &roster, &data);
        if !ok {
            break;
        }
        println!("▶ TOG_AUTO_FORGE：{msg}");
    }
    // 每次调用只升一阶：这个系统每帧都跑，一帧多升几阶没有意义，
    // 而"一帧升满"会让日志上三行挤在一起，看不出是哪一次整备升的。
    let (msg, ok) = upgrade_once(&mut pool, &mut forge, &roster, &data, &mut stamina, None);
    if ok {
        *reported = None;
        println!("▶ TOG_AUTO_FORGE：{msg}");
    } else {
        // 失败行带上判断所需的三个数：没有它们，"升阶没发生"仍然要再猜一次
        // 是没石头、没体力，还是没人身上有装备。日志只在原因变化时出现，
        // 所以这几个数字不构成噪音。
        let line = format!(
            "{msg}（淬炼石 {} · 体力 {}/{} · 上身 {} 件）",
            forge.stones,
            stamina.current,
            stamina.max,
            pool.total_worn()
        );
        if reported.as_deref() != Some(line.as_str()) {
            println!("▶ TOG_AUTO_FORGE（停）：{line}");
            *reported = Some(line);
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> GameData {
        GameData::load().expect("配置可加载")
    }

    /// 第一局的掉落必须真的落到玩家手里，而且**每一种材质都进得来**。
    ///
    /// 这条测的是模块文档里那句"配置早就写好了、只是没人读"。
    /// 若 `grant_room_drops` 只看 `ForgeStones` 而漏掉 `BasicGearForge`，
    /// 第一局会只有淬炼石、没有基础件——而面板上写着"淬炼石 350"，
    /// 玩家会以为装备系统就是攒钱，攒了也没东西可买。
    #[test]
    fn 战斗房掉基础件精英房还掉淬炼石() {
        let d = data();
        let mut f = Forge::new(&d);
        // 幕一房 1 是战斗房
        // 起手给一件（见 `starting_counts`），所以断言看**增量**。
        let start = f.total_materials();
        assert_eq!(start, 1, "起手一件基础件");

        let out = grant_room_drops(1, "battle", &d, &mut f);
        assert_eq!(
            f.total_materials(),
            start + 1,
            "战斗房该掉 1 件基础件：{out:?}"
        );
        assert_eq!(f.stones, 0, "战斗房不给淬炼石");
        assert!(out.iter().any(|l| l.contains("基础件")), "{out:?}");

        // 房 3 是精英房：基础件 + 350 石
        let out = grant_room_drops(3, "elite", &d, &mut f);
        assert_eq!(f.total_materials(), start + 2, "精英房也该掉基础件：{out:?}");
        assert_eq!(f.stones, 350, "精英房 350 淬炼石（economy 与 rooms 两处一致）");

        // 房 5 是 BOSS：只有 150 石，不掉基础件
        let out = grant_room_drops(5, "boss", &d, &mut f);
        assert_eq!(f.total_materials(), start + 2, "BOSS 不掉基础件：{out:?}");
        assert_eq!(f.stones, 500, "BOSS 150");
    }

    /// 幕一整局（9 波、4 个战斗房）走下来，玩家手上的东西够不够穿满三件。
    ///
    /// 这是 `docs/22 §8` 那条"第一局真实终点"的输入侧：装备线的产出量
    /// 必须与 `slots.per_team = 3` 对得上。少了，三槽永远空一格；
    /// 多了，第一局的取舍消失（反正都会穿满）。
    #[test]
    fn 幕一的产出刚好够穿满三槽并留一次升阶() {
        let d = data();
        let mut f = Forge::new(&d);
        // 幕一：房 1 战斗、房 2 战斗、房 3 精英、房 4 商店（无波次）、房 5 BOSS
        for (room, kind) in [(1u8, "battle"), (2, "battle"), (3, "elite"), (5, "boss")] {
            grant_room_drops(room, kind, &d, &mut f);
        }
        assert_eq!(
            f.total_materials(),
            4,
            "起手 1 件 + 幕一掉 3 件（房 1/2 战斗 + 房 3 精英）"
        );
        assert_eq!(
            u32::from(d.config.equipment.slots.per_team),
            3,
            "全队三槽，产出正好三件——这是刻意的，不多不少"
        );
        assert_eq!(f.stones, 500, "精英 350 + BOSS 150");
        // 500 能做什么：一件升到 T3（50+150=200）后还剩 300，
        // 或三件各升一件 T2（50×3=150）。
        let cost_t2 = d.config.equipment.upgrade_cost(1).expect("T1 可升");
        assert_eq!(cost_t2, 50);
        assert!(f.stones >= cost_t2 * 3, "至少够三件各升一阶");
    }

    /// 同一房号掉同一种材质：可复现是量具能重放的前提。
    #[test]
    fn 掉落是确定性的() {
        let d = data();
        let mut a = Forge::new(&d);
        let mut b = Forge::new(&d);
        grant_room_drops(2, "battle", &d, &mut a);
        grant_room_drops(2, "battle", &d, &mut b);
        let pa: Vec<u32> = (0..d.config.equipment.materials.len()).map(|i| a.count(i)).collect();
        let pb: Vec<u32> = (0..d.config.equipment.materials.len()).map(|i| b.count(i)).collect();
        assert_eq!(pa, pb);
        // 起手 1 件 + 这一房掉的 1 件。
        assert_eq!(pa.iter().sum::<u32>(), 2);
    }

    /// 重开一局必须把铸造台一起清掉。
    ///
    /// 不清理的症状很隐蔽：第二局开局就有 500 淬炼石和三件基础件，
    /// 于是"精英房该不该打"这个判断在第二局不存在，而曲线会显得变简单。
    #[test]
    fn 重开清空铸造台() {
        let d = data();
        let mut f = Forge::new(&d);
        grant_room_drops(1, "battle", &d, &mut f);
        grant_room_drops(3, "elite", &d, &mut f);
        assert!(f.total_materials() > 0);
        f.reset(&d);
        assert_eq!(
            f.total_materials(),
            1,
            "重开后只剩起手那件基础件，局中获得的全清"
        );
        assert_eq!(f.stones, 0);
        assert_eq!(f.forged, 0);
    }
}
