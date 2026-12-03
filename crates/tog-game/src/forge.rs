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

use std::fmt;

use bevy::prelude::*;
use tog_config::rooms::EmberAction;
use tog_core::run::Run;

use crate::board::Roster;
use crate::cards::Stamina;
use crate::data::GameData;
use crate::gear::GearPool;
use crate::run::Session;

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

    /// 重开一局时清空。**不重建资源**：与
    /// [`crate::gear::GearPool::reset_run`] 是同一条理由的同一半——
    /// 重开要清的是"这一局的账"（基础件篮、淬炼石、已发过产出的房号），
    /// 而资源本身在进程里只有一个。两个函数必须成对调用：只清一边会让
    /// "局内资源"这个概念裂成两半（装备还在、材料没了，或反过来）。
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
        format!("淬炼石 {} · {stock} · 已铸 {} 件", self.stones, self.forged)
    }
}

/// 铸造台的一次失败。
///
/// # 为什么不是 `(String, bool)`
///
/// 上一版 `forge_once` / `upgrade_once` 都返回 `(String, bool)`。它有两个问题，
/// 第二个是根本性的：
///
/// 1. **`bool` 没有名字。** 调用方必须记住约定是 `(msg, ok)` 而不是 `(ok, msg)`。
///    类型不同所以写反了编译不过，但每个调用点都得回去看签名。
/// 2. **错误没有类别，只剩文案。** `auto_forge` 需要"原因变了才重报"
///    （它每帧都跑，不这样的话"淬炼石不够"会 60 行/秒刷屏），于是当时写的是
///    `reported.as_deref() != Some(line.as_str())`——**拿人类可读的提示语
///    当错误的身份**。而文案里还拼进了淬炼石/体力/上身件数，于是
///    "石头从 0 变成 350"也被当成"原因变了"重报一次。
///    那恰好是想要的行为，但它是字符串副作用的**巧合**：
///    谁把文案里那个数去掉，重报就静默失效，而且没有任何测试会红。
///
/// 分成枚举之后，"什么算同一个原因"变成一个必须显式回答的问题——
/// 见 [`Self::NotEnoughStones`] 为什么把 `have` 放进变体里：它参与相等性，
/// 所以"离够还差多少"一有进展就重报一行，而这是**声明**出来的，不是拼出来的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeError {
    /// 篮子里一件基础件都没有。
    NoMaterial,
    /// 这种材质能铸的方向都已经铸过了。
    ///
    /// 单独一个变体而不是并进 [`Self::NoMaterial`]：前者是"去打房"，
    /// 后者是"换个方向或换种材质"，玩家要做的下一步完全不同。
    AllForged { material: String, dirs: usize },
    /// 场上没有选中的神（玩家还没点任何一尊）。
    NotDeployed,
    /// 有神在场上，但没有一尊穿着装备——无从升阶。
    NoGodEquipped,
    /// 指定的那尊神身上没有装备。
    NoGearOnGod(String),
    /// 已经满阶。
    MaxTier { name: String, tier: u8 },
    /// 淬炼石不够。`have` 参与相等性，见类型文档。
    NotEnoughStones {
        name: String,
        next: u8,
        need: u32,
        have: u32,
    },
    /// 体力不够。`have` 参与相等性，同 [`Self::NotEnoughStones`]。
    NotEnoughStamina { need: u32, have: u32 },
    /// 价格查得到、阶位却升不上去：配置的两张表互相矛盾。
    ///
    /// 这个状态今天不该出现（`upgrade_cost` 返回 `Some` 隐含 `tier < max`）。
    /// 留着是因为"不该出现"的分支如果被并进别的原因，它就再也查不出来了。
    TierRejected { name: String },
}

impl fmt::Display for ForgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMaterial => write!(f, "没有基础件：打战斗房或精英房才有掉落"),
            Self::AllForged { material, dirs } => {
                write!(f, "{material} 能铸的 {dirs} 件都已经铸过了")
            }
            Self::NotDeployed => write!(f, "先在场上选一尊神"),
            Self::NoGodEquipped => write!(f, "场上没有一尊神穿着装备"),
            Self::NoGearOnGod(name) => write!(f, "{name} 身上还没有装备"),
            Self::MaxTier { name, tier } => write!(f, "{name} 已经是 T{tier}，满阶了"),
            Self::NotEnoughStones {
                name,
                next,
                need,
                have,
            } => write!(f, "{name} 升 T{next} 要 {need} 淬炼石，现有 {have}"),
            Self::NotEnoughStamina { need, have } => {
                write!(f, "升阶要 {need} 体力，现有 {have}")
            }
            Self::TierRejected { name } => {
                write!(f, "{name} 升不上去（阶位表与价格表不一致）")
            }
        }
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

    let Some(rt) = data.config.rooms.room_types.iter().find(|r| r.id == kind) else {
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
/// 返回 `(提示语, 这一下产了几点薪火)`。
///
/// # 为什么薪火在这里记账，而不是由调用方记
///
/// "铸成了"和"添了柴"是同一个事件的两面。让调用方各自 `add_ember`，
/// 手动路径与 `TOG_AUTO_FORGE` 就有了两个记账点——而漏掉其中一个的症状
/// 是"自动局一整局点不着火、手动局能点"，两边曲线悄悄分开，且不报错。
/// 这正是 `docs/18 §6.15` 里那类"两个读数各掩盖一半事实"的问题。
///
/// 抽成函数是因为它有两个调用方——人按 `F`，和 `TOG_AUTO_FORGE` 的自动路径。
/// 两处各写一遍的话，"自动铸造"和"手动铸造"迟早会铸出不同的东西，
/// 而两边都不会报错。
fn forge_once(
    pool: &mut GearPool,
    forge: &mut Forge,
    roster: &Roster,
    data: &GameData,
    run: &mut Run,
) -> Result<(String, u8), ForgeError> {
    let mi = forge.first_stock().ok_or(ForgeError::NoMaterial)?;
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
        .or_else(|| targets.iter().copied().find(|&i| !pool.entries()[i].owned))
        .ok_or_else(|| ForgeError::AllForged {
            material: mat.name.clone(),
            dirs: targets.len(),
        })?;
    // 这个 clone 是**必要**的，不是多余：下面 `pool.grant` 要可变借用，
    // 而提示语里要用名字。删掉它会卡在借用检查上，然后有人会去改
    // 提示语而不是理解这里的顺序。
    let name = pool.entries()[pick].cfg.name.clone();
    let proto = pool.entries()[pick].cfg.target_proto;

    // **先 grant 再 take。** 顺序反过来的话（先消耗基础件），`grant` 一旦
    // 返回 false，那件基础件就凭空消失了，而玩家只看到"铸造没成"。
    // `grant` 只在"已拥有"或"下标越界"时失败，两者都被上面的 `pick` 排除——
    // 但"被排除"是推理，不是结构。
    if !pool.grant(pick, 1, &data.config.equipment.tiers) {
        return Err(ForgeError::TierRejected { name });
    }
    // `first_stock()` 刚确认过有货，而 `forge` 在这两个调用之间是独占可变借用，
    // 没有第二个修改者——所以 `take` 不可能失败。用 `debug_assert` 而不是
    // 回滚分支：回滚要新加一个 `revoke`，而一个不可达的状态不值得新 API。
    // 注意 `debug_assert!` 的表达式在 release 下**不求值**，所以先赋值再断言。
    let took = forge.take(mi);
    debug_assert!(took, "first_stock() 刚说有货，take 不该失败");
    if !took {
        return Err(ForgeError::NoMaterial);
    }
    forge.forged += 1;
    let ember = add_ember(run, &data.config.rooms.flame, EmberAction::Forge, roster);
    Ok((format!("铸成 {name}（T1 · {}件）", proto.name()), ember))
}

/// 把一次整备动作折成薪火并记进 `Run`。
///
/// `core` 不在函数入参里、而是在这里从阵容算：`ember_core_bonus` 的定义是
/// "场上有一尊核心"，不是"玩家选中了核心"——两者在整备时经常不是同一尊。
fn add_ember(
    run: &mut Run,
    flame: &tog_config::rooms::FlameCfg,
    kind: EmberAction,
    roster: &Roster,
) -> u8 {
    let core = roster.gods.iter().any(|g| g.is_core);
    let gained = flame.ember_for(kind, core);
    run.add_ember(gained);
    gained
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
    run: &mut Run,
    only: Option<u32>,
) -> Result<(String, u8), ForgeError> {
    let god = match only {
        Some(id) => roster
            .gods
            .iter()
            .find(|g| g.id == id)
            .ok_or(ForgeError::NotDeployed)?,
        // `first_worn_on` 而不是 `worn_on(..).is_empty()`：这个分支每帧为全队
        // 每一尊各问一次"有没有"，而 `worn_on` 会为每一尊收集一个 `Vec`
        // 再把它丢掉。见 `GearPool::first_worn_on`。
        None => roster
            .gods
            .iter()
            .find(|g| pool.first_worn_on(g.id).is_some())
            .ok_or(ForgeError::NoGodEquipped)?,
    };
    let god_id = god.id;
    let idx = pool
        .first_worn_on(god_id)
        .ok_or_else(|| ForgeError::NoGearOnGod(god.name.clone()))?;
    let tier = pool.entries()[idx].tier;
    let name = pool.entries()[idx].cfg.name.clone();
    let cost = data
        .config
        .equipment
        .upgrade_cost(tier)
        .ok_or_else(|| ForgeError::MaxTier {
            name: name.clone(),
            tier,
        })?;
    if forge.stones < cost {
        return Err(ForgeError::NotEnoughStones {
            name,
            next: tier + 1,
            need: cost,
            have: forge.stones,
        });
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
        return Err(ForgeError::NotEnoughStamina {
            need: cost_stamina,
            have: stamina.current,
        });
    }

    // **先升阶，成功了再扣。** 上一版是反过来的：先 `stones -= cost` 与
    // `stamina -= cost`，再 `match raise_tier { None => 报"升不上去" }`。
    // 那个分支今天不可达（价格查得到隐含 `tier < max`），但它意味着
    // "付了钱、没升阶、日志说升不上去"——读起来像玩家自己没满足条件。
    // 把扣款放在成功之后，这个状态在结构上写不出来。
    let max = data.config.equipment.max_tier();
    let now = pool
        .raise_tier(idx, max, &data.config.equipment.tiers)
        .ok_or_else(|| ForgeError::TierRejected { name: name.clone() })?;
    forge.stones -= cost;
    stamina.current -= cost_stamina;
    let ember = add_ember(run, &data.config.rooms.flame, EmberAction::TierUp, roster);
    Ok((format!("{name} 升到 T{now}（花 {cost} 淬炼石）"), ember))
}

/// 整备页按键：`F` 铸造、`T` 升阶、`H` 添薪（点火）。
///
/// # 为什么"点火"是手动的
///
/// 薪火攒够就自动点火会更省事，但那样这套机制就只剩"数值补贴"了：
/// 玩家永远不会为了火改变任何决定，因为他没有决定可做。
/// 手动点火把"这 5 点柴现在烧，还是留到房 13"变成一个真实的取舍——
/// 而这一整套机制存在的理由，就是让"本房打不过"的时候手里还有东西。
///
/// `H` 不是随手挑的：`F` 铸、`T` 升阶、`H` 火，三个键在键盘同一排，
/// 而 `G` 已被 `gear_hotkeys` 占用（换装）。自动路径
/// （`TOG_AUTO_FORGE`）因为没法按键盘，退化成"够就点"，见 [`auto_forge`]。
///
/// # 为什么方向由"选中的神"决定，而不是弹一个列表
///
/// `docs/04 §8 R14` 要求装备卡面标 ΔPV，而真实的选择界面需要卡面。
/// 在那之前做一个"点开列表挑一件"的界面，玩家只能看到三四个名字，
/// 等于在瞎选——这与 `gear_hotkeys` 里 `G` 的做法是同一个判断：
/// **先让链路通，再谈选得准**。
// 9 个形参触发了 clippy 的默认阈值（7）。Bevy 系统的形参**就是它的依赖声明**，
// 把它们塞进一个 `SystemParam` 结构体只是把同样 9 行挪到别处，外加一层
// 需要单独维护的 View/ViewMut 样板。这属于框架形态，不是函数太长。
#[allow(clippy::too_many_arguments)]
fn forge_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<crate::state::AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
    mut forge: ResMut<Forge>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<crate::cards::Toast>,
    mut session: ResMut<Session>,
) {
    use crate::state::AppState;
    use tog_core::run::Ignite;
    if *state.get() != AppState::Ready {
        return;
    }
    let Some(mut pool) = pool else { return };

    if keys.just_pressed(KeyCode::KeyF) {
        match forge_once(&mut pool, &mut forge, &roster, &data, &mut session.run) {
            Ok((msg, ember)) => {
                println!("铸造：{msg}（薪火 +{ember}）");
                toast.show(format!("{msg} · 薪火 +{ember}"));
            }
            Err(e) => toast.warn(e.to_string()),
        }
    }
    if keys.just_pressed(KeyCode::KeyT) {
        let only = roster.gods.get(roster.selected).map(|g| g.id);
        match upgrade_once(
            &mut pool,
            &mut forge,
            &roster,
            &data,
            &mut stamina,
            &mut session.run,
            only,
        ) {
            Ok((msg, ember)) => {
                println!("升阶：{msg}（薪火 +{ember} · 淬炼石余 {}）", forge.stones);
                toast.show(format!("{msg} · 薪火 +{ember}"));
            }
            Err(e) => toast.warn(e.to_string()),
        }
    }
    if keys.just_pressed(KeyCode::KeyH) {
        let flame = &data.config.rooms.flame;
        match session
            .run
            .ignite(flame.ember_per_ignite, flame.ember_to_faith)
        {
            Ignite::Flame { left, cap } => {
                println!("添薪：神火 {left}/{cap}");
                toast.show(format!("添薪 · 神火 {left}/{cap}"));
            }
            Ignite::Faith { gained, level } => {
                println!("添薪：火已满，折成 {gained} 香火（全队 Lv{level}）");
                toast.show(format!("火已满 · 折 {gained} 香火（Lv{level}）"));
            }
            Ignite::NotEnough { have, need } => {
                toast.warn(format!("薪火不足：{have}/{need}（铸件 +1、升阶 +2）"));
            }
        }
    }
}

/// `TOG_AUTO_FORGE`：整备页自动铸一件、再试着升一阶。
///
/// 排在 `SimSet::Equip` **之前**（`Input` 集之后）：自动装备会读刚铸出来的那件。
/// 反过来时，这一帧铸出来的装备要等下一帧才会被穿上，而 `auto_advance`
/// 只等 1 秒——4 倍速下那"一帧"会变成"最后一件裸装进 BOSS 战"。
// 8 个形参：与 `forge_hotkeys` 同一条理由——Bevy 系统的形参就是它的依赖声明，
// 收进 `SystemParam` 只是把同样几行挪到别处，外加一层要单独维护的样板。
#[allow(clippy::too_many_arguments)]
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
    // 记"上一次报的那个错误"：同一条原因仍然只报一次（不会 60 行/秒刷屏），
    // 但原因一变就立刻再报。这才是这个开关承诺的东西——**断在哪一步可被日志回答**。
    //
    // 类型是 `ForgeError` 而不是 `String`：用字符串比较时，"石头从 0 变 350"
    // 之所以能触发重报，是因为文案里恰好拼了石头数。换成枚举后这件事由
    // `NotEnoughStones::have` 参与相等性来保证，见该变体的文档。
    mut reported: Local<Option<ForgeError>>,
    mut session: ResMut<Session>,
) {
    use crate::state::AppState;
    use tog_core::run::Ignite;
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
        match forge_once(&mut pool, &mut forge, &roster, &data, &mut session.run) {
            Ok((msg, ember)) => println!("▶ TOG_AUTO_FORGE：{msg}（薪火 +{ember}）"),
            Err(e) => {
                // 上一版这里是静默 `break`。有 4 件基础件却一件新装备都没铸出来，
                // 日志上只会看到"4 件基础件、0 次铸造"，和"系统坏了"长得一样。
                // 现在把原因写出来：`AllForged` 意味着这种材质的每个方向都满了，
                // 那是玩家该知道的（"这堆陨铁已经没用了"），也是改配置的人该知道的。
                println!("▶ TOG_AUTO_FORGE（停）：{e}");
                break;
            }
        }
    }
    // 每次调用只升一阶：这个系统每帧都跑，一帧多升几阶没有意义，
    // 而"一帧升满"会让日志上三行挤在一起，看不出是哪一次整备升的。
    match upgrade_once(
        &mut pool,
        &mut forge,
        &roster,
        &data,
        &mut stamina,
        &mut session.run,
        None,
    ) {
        Ok((msg, ember)) => {
            *reported = None;
            println!("▶ TOG_AUTO_FORGE：{msg}（薪火 +{ember}）");
        }
        // 失败行带上判断所需的三个数：没有它们，"升阶没发生"仍然要再猜一次
        // 是没石头、没体力，还是没人身上有装备。
        //
        // 去重条件从"文案字符串相等"变成"错误相等"：`NotEnoughStones` 的
        // `have` 参与相等性，所以石头一变就重报一行；而 `NoGodEquipped`
        // 不含数值，石头从 0 涨到 500 也不会重报——因为原因确实没变。
        // 这个区分是**声明**出来的，不是文案碰巧拼出来的。
        Err(e) => {
            if reported.as_ref() != Some(&e) {
                println!(
                    "▶ TOG_AUTO_FORGE（停）：{e}（淬炼石 {} · 体力 {}/{} · 上身 {} 件）",
                    forge.stones,
                    stamina.current,
                    stamina.max,
                    pool.total_worn()
                );
                *reported = Some(e);
            }
        }
    }

    // 自动点火：一帧最多一次，理由与"一帧只升一阶"相同——否则一次整备
    // 会把攒了半局的薪火在一帧里烧完，日志上四行挤在一起，
    // 而"是哪一房点的火"就没法回答了。
    //
    // **自动路径"够就点"不是偷懒，是它没有选择能力**：`TOG_AUTO_FORGE`
    // 存在的理由是让"装备线/薪火线断在哪一步"可被日志回答，而不是替玩家
    // 做最优决策。手动局的决策点（现在烧还是留到房 13）在这里不存在。
    let flame = &data.config.rooms.flame;
    if session.run.ember() >= flame.ember_per_ignite {
        match session
            .run
            .ignite(flame.ember_per_ignite, flame.ember_to_faith)
        {
            Ignite::Flame { left, cap } => println!("▶ TOG_AUTO_FORGE：添薪 · 神火 {left}/{cap}"),
            Ignite::Faith { gained, level } => {
                println!("▶ TOG_AUTO_FORGE：添薪 · 火已满，折 {gained} 香火（全队 Lv{level}）")
            }
            Ignite::NotEnough { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> GameData {
        GameData::load().expect("配置可加载")
    }

    /// 一局最小可用的 `Run`（一波、无神火）。
    ///
    /// 只为让 `forge_once` / `upgrade_once` 能记薪火：这两个函数现在把
    /// "铸成了"与"添了柴"写在同一个事务里，所以测试必须给它们一个 `Run`。
    /// 波形与曲线都不参与薪火，取最简值即可。
    fn bare_run() -> Run {
        use tog_core::level::{LevelCurve, LevelRange, LevelSegment, XpCurve};
        use tog_core::run::{RoomKind, WaveSpec};
        let curve = LevelCurve::new(
            LevelRange { min: 1, max: 999 },
            &[LevelSegment {
                from: 1,
                to: 999,
                per_level: 0.006,
            }],
        )
        .expect("夹具曲线覆盖完整");
        Run::new(
            vec![WaveSpec {
                room: 1,
                kind: RoomKind::Battle,
                index: 1,
                total: 1,
                enemy_pv: 100,
                faith: 100,
            }],
            XpCurve {
                base: 15.0,
                per_level: 1.2,
            },
            &curve,
            0,
        )
        .expect("夹具一局")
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
        assert_eq!(
            f.total_materials(),
            start + 2,
            "精英房也该掉基础件：{out:?}"
        );
        assert_eq!(
            f.stones, 350,
            "精英房 350 淬炼石（economy 与 rooms 两处一致）"
        );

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
            // 这一条测的是**数量与金额**，不是提示文案；战报行由上面那条测。
            // 显式 `let _` 而不是去掉 `#[must_use]`——返回值在真实调用点
            // （`settle_battle`）必须被用上，那是"产出要不要写进战报"的开关。
            let _ = grant_room_drops(room, kind, &d, &mut f);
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
        let _ = grant_room_drops(2, "battle", &d, &mut a);
        let _ = grant_room_drops(2, "battle", &d, &mut b);
        let pa: Vec<u32> = (0..d.config.equipment.materials.len())
            .map(|i| a.count(i))
            .collect();
        let pb: Vec<u32> = (0..d.config.equipment.materials.len())
            .map(|i| b.count(i))
            .collect();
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
        let _ = grant_room_drops(1, "battle", &d, &mut f);
        let _ = grant_room_drops(3, "elite", &d, &mut f);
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

    /// 升阶的账：**成功了才扣**，且扣的正好是配置里那两个数。
    ///
    /// # 为什么这条要存在
    ///
    /// `upgrade_once` 上一版先 `stones -= cost` / `stamina -= cost_stamina`，
    /// 再 `match raise_tier { None => 报"升不上去" }`。那个分支今天不可达
    /// （价格查得到隐含 `tier < max`），但"付了钱、没升阶、日志说升不上去"
    /// 这个状态在结构上是写得出来的。现在顺序反了，而反过来的顺序
    /// **如果没有这条测试**，下一个人"顺手"把它挪回去也不会红。
    ///
    /// 顺带钉住错误分层：石头为 0 时报的是 `NotEnoughStones { next: 2 }`，
    /// 升到 T2 之后再报是 `next: 3`——两个错误**不相等**，所以
    /// `auto_forge` 的"原因变了才重报"会正确重报一行。
    /// 上一版靠的是提示语文案里恰好拼了石头数，删掉那个数就静默失效。
    #[test]
    fn 升阶成功才扣费且原因能区分() {
        use crate::board::GodEntry;
        use tog_config::combat::ProtoKeyCfg;
        use tog_config::equipment::GearSlotsCfg;

        let d = data();
        let mut pool = GearPool::from_config(&d.config);
        let slots = GearSlotsCfg {
            per_god: 3,
            per_team: 3,
            mixed_allowed: true,
            same_name_stacking: false,
            removable: true,
            forge_irreversible: true,
        };
        let mut roster = Roster::empty(1);
        roster.deploy(GodEntry {
            id: 1,
            name: "关胜".to_string(),
            pantheon: crate::board::PantheonView {
                id: "Metal".to_string(),
                name: "儒".to_string(),
                color: Color::WHITE,
                is_neutral: false,
            },
            proto: ProtoKeyCfg::Warrior,
            level: 1,
            merges: 0,
            awake: false,
            rank: 1,
            art: tog_core::Art::Cleave,
            row: 0,
            col: 0,
            is_core: false,
        });
        let idx = pool
            .entries()
            .iter()
            .position(|e| e.cfg.target_proto == ProtoKeyCfg::Warrior)
            .expect("配置里必然有战士件");
        assert!(pool.grant(idx, 1, &d.config.equipment.tiers));
        // 用 `deploy` 分配出来的 id，不要硬编码：`Roster::deploy` 会用
        // 自己的 `next_id` **覆盖**传进来的 `GodEntry.id`，硬编码 1 会得到
        // 一个不存在的 god_id（本测试第一版就是这样红的）。
        let god_id = roster.gods[0].id;
        pool.equip(idx, god_id, &roster, &slots).expect("能穿上");

        let mut forge = Forge::new(&d);
        let mut stamina = Stamina {
            current: 12,
            max: 12,
            per_turn: 0,
            reroll_cost: 0,
        };

        // 1. 石头为 0：报"不够"，且**一样东西都不能动**。
        let mut run = bare_run();
        let err = upgrade_once(
            &mut pool,
            &mut forge,
            &roster,
            &d,
            &mut stamina,
            &mut run,
            None,
        )
        .expect_err("0 石头升不了");
        assert!(
            matches!(
                err,
                ForgeError::NotEnoughStones {
                    have: 0,
                    next: 2,
                    ..
                }
            ),
            "{err:?}"
        );
        assert_eq!(forge.stones, 0);
        assert_eq!(stamina.current, 12, "失败不能扣体力");
        assert_eq!(pool.entries()[idx].tier, 1, "失败不能升阶");

        // 2. 给够钱：成功，账目对上。
        let cost = d.config.equipment.upgrade_cost(1).expect("T1 可升");
        let cost_stamina = d
            .config
            .rooms
            .prep
            .actions
            .iter()
            .find(|a| a.id == "tier_up")
            .map_or(1, |a| u32::from(a.cost));
        forge.stones = cost;
        let (msg, ember) = upgrade_once(
            &mut pool,
            &mut forge,
            &roster,
            &d,
            &mut stamina,
            &mut run,
            None,
        )
        .expect("石头够了就该成功");
        assert!(msg.contains("T2"), "{msg}");
        assert_eq!(forge.stones, 0, "花的正好是 T1→T2 的价");
        assert_eq!(stamina.current, 12 - cost_stamina, "体力也正好扣一次");
        assert_eq!(pool.entries()[idx].tier, 2);
        // 薪火与升阶是同一个事务：成功了就必须记上，且金额来自配置。
        // 断言 `ember` 与 `run.ember()` 两个数一致，是因为只查其中一个时
        // "算了但没记"与"记了但算错"分别都能通过。
        assert_eq!(
            ember, d.config.rooms.flame.ember_on_tier_up,
            "升一阶的薪火该等于配置值"
        );
        assert_eq!(run.ember(), ember, "算出来的数必须真的记进 Run");

        // 3. 同一个变体、不同的目标阶：两个错误必须不相等。
        let err2 = upgrade_once(
            &mut pool,
            &mut forge,
            &roster,
            &d,
            &mut stamina,
            &mut run,
            None,
        )
        .expect_err("又没钱了");
        assert!(
            matches!(
                err2,
                ForgeError::NotEnoughStones {
                    have: 0,
                    next: 3,
                    ..
                }
            ),
            "{err2:?}"
        );
        assert_ne!(
            err, err2,
            "升到 T2 之后目标变了，该被当成新的失败原因重报一行"
        );
    }
}
