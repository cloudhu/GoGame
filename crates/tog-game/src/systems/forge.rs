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
    /// 已经助燃过的房号。
    ///
    /// # 为什么要按房限一次
    ///
    /// 薪火是一整局攒下来的，而整备页的自动路径**每帧都在跑**。
    /// 不按房限次的话，一次整备会在几十帧里把半局的柴全烧成装备——
    /// 日志上是一串"助燃"，而玩家在手动局里根本来不及看见它发生。
    /// 更糟的是它会和添薪抢同一笔薪火：火烧掉之后再也补不回来，
    /// 而补火恰恰是薪火存在的理由。
    ///
    /// 按房限一次同时是一个可读的设计：**一房一炉**。炉子要等换房才重新点得着。
    burned_rooms: Vec<u8>,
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
            burned_rooms: Vec::new(),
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
        self.burned_rooms.clear();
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

    /// 这一房是否已经助燃过。
    ///
    /// 给界面用：提示行不该在"按了必然失败"的时候还挂着 `J 助燃`。
    /// 一个永远失败的提示比没有提示更伤——玩家会以为是自己按错了。
    #[must_use]
    pub fn burned(&self, room: u8) -> bool {
        self.burned_rooms.contains(&room)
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
    /// 场上没有 `role: Core` 的神：助燃要用核心当炉子。
    ///
    /// 与 [`Self::NotDeployed`] 分开：后者是"还没选人"（点一下棋盘就好），
    /// 前者是"场上这几位都不是核心"（要换阵容）。下一步完全不同。
    NoCore,
    /// 薪火不够助燃。
    NotEnoughEmber { have: u8, need: u8 },
    /// 这一房已经助燃过了。
    ///
    /// 一房一炉：见 `Forge::burned_rooms` 的注释。它同时挡住
    /// "自动路径一帧一烧"和"玩家在同一房把半局薪火倒空"。
    BurnedThisRoom { room: u8 },
    /// 选中神这个方向（原型）的成装已经全铸过了，助燃无件可出。
    FreeAllForged { proto: String },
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
            Self::NoCore => write!(f, "场上没有核心：助燃要拿核心当炉子"),
            Self::NotEnoughEmber { have, need } => {
                write!(f, "助燃要 {need} 薪火，现有 {have}（铸件 +1、升阶 +2）")
            }
            Self::BurnedThisRoom { room } => {
                write!(f, "房 {room} 已经助燃过：一房一炉，换房才能再点")
            }
            Self::FreeAllForged { proto } => {
                write!(f, "{proto} 方向的成装已经全铸过了，助燃没有可出的件")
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
            pool.entries()[i].can_grant()
                && want.is_some_and(|p| pool.entries()[i].cfg.target_proto == p)
        })
        .or_else(|| {
            targets
                .iter()
                .copied()
                .find(|&i| pool.entries()[i].can_grant())
        })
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
/// `pilot` 在场时会把它改成 0（守炉人的 `ReforgeFree`），见下面那段注释。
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
// 8 个形参越了 clippy 的阈值（7）。这里不合并成结构体：八个参数里
// 五个是**互不相干**的可变资源（装备池、铸造台、体力、局、阵容），
// 打包只会多一层要单独维护的借用样板，而借用检查仍然要逐个可变借用。
#[allow(clippy::too_many_arguments)]
fn upgrade_once(
    pool: &mut GearPool,
    forge: &mut Forge,
    roster: &Roster,
    data: &GameData,
    pilot: &crate::pilot::Pilot,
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
    // 淬炼价过棋手：守炉人的全部收益就是"这一步不花体力"（`docs/16 §3`）。
    //
    // 这一条以前不存在，于是 `ReforgeFree` 从 S0 起就写在配置里、
    // 却从来没有被任何代码读过——守炉人只付了 `StaminaStart(-4)`，
    // 一分钱收益都没拿到。判据收在 `upgrade_once` 里而不是两个调用点各算一次：
    // 手动按 `T` 与 `TOG_AUTO_FORGE` 走的是同一笔账，分开算迟早分叉，
    // 而分叉的症状是"自动局淬炼免费、手动局收费"。
    //
    // 免费时**直接是 0**，不是"跳过检查"：下面的 `stamina.current < 0`
    // 恒为假，于是免费这条路连余额都不读——这正是"不消耗体力"该有的形状。
    let cost_stamina = if pilot.reforge_free(&data.config) {
        0
    } else {
        data.config
            .rooms
            .prep
            .actions
            .iter()
            .find(|a| a.id == "tier_up")
            .map_or(1, |a| u32::from(a.cost))
    };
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

/// 助燃：把薪火烧成**一件成装**（免基础件、免体力、一房一次）。
///
/// # 它补的是回路缺失的那条边
///
/// 薪火之前的流水线是单向的：整备 → 薪火 → 神火 → 重打 → 整备。
/// 这条边只回答"打不过时还有没有得退"，不回答"打之前要不要变强"。
/// 于是玩家攒到上限之后只剩一个出口（240 香火），而那个出口
/// 明显比"留着火"差——它不是一个选择，是一个收据。
///
/// 助燃把同一笔薪火接到**整备**上：6 点柴 → 一件成装。
/// 两个出口的代价可比（6 比 5），收益不可比（永久一件 vs 一次重打），
/// 所以答案取决于"这一房我需不需要保险"——那正是决策。
///
/// # 为什么需要核心
///
/// 核心是这套机制的炉心（`docs/18 §6.17`：整备喂养核心、核心放大收益）。
/// 加一条"炉心必须在场"，核心才不只是 +1 薪火的被动件，而是一个
/// 位置决策：把它换下去，薪火线就只剩一半。
///
/// # 为什么先给件、后扣柴
///
/// 与 [`forge_once`] 同一条理由：先扣后给，`grant` 一失败就是"付了柴、
/// 没拿到件"。这里的 `grant` 只可能在"已拥有/下标越界"时失败，
/// 而两者都被上面的 `find` 排除——但"被排除"是推理，不是结构。
/// 反过来，扣柴那一步同样不该失败（刚查过 `ember >= cost`），
/// 所以它失败时**退柴**，让"付了没拿到"这个状态在两边都不成立。
fn forge_free(
    pool: &mut GearPool,
    forge: &mut Forge,
    roster: &Roster,
    data: &GameData,
    run: &mut Run,
) -> Result<String, ForgeError> {
    let flame = &data.config.rooms.flame;
    // 炉心：场上任意一尊 `role: Core` 上阵。与 `add_ember` 读同一个字段——
    // 两处各查一次配置的话，"薪火加成认核心、助燃不认"这种分叉不会报错。
    if !roster.gods.iter().any(|g| g.is_core) {
        return Err(ForgeError::NoCore);
    }
    let god = roster
        .gods
        .get(roster.selected)
        .ok_or(ForgeError::NotDeployed)?;
    let want = god.proto;
    let proto_name = want.name().to_string();

    // 一房一炉。房号从 `Run` 的当前波次来，不从 `Forge` 另存一份——
    // 重打是同一房（不该重置），换房才重新点得着，这个语义由 `Run` 定义。
    let room = run.current().map(|w| w.room);
    if let Some(r) = room
        && forge.burned_rooms.contains(&r)
    {
        return Err(ForgeError::BurnedThisRoom { room: r });
    }

    if run.ember() < flame.ember_per_burn {
        return Err(ForgeError::NotEnoughEmber {
            have: run.ember(),
            need: flame.ember_per_burn,
        });
    }
    // 定向：只出选中神这个原型的件。与 `forge_once` 的方向规则同源，
    // 不另写一份"随便挑一件"——那会让助燃铸出玩家穿不上的东西。
    let (pick, name) = pool
        .entries()
        .iter()
        .enumerate()
        .find(|(_, e)| e.can_grant() && e.cfg.target_proto == want)
        .map(|(i, e)| (i, e.cfg.name.clone()))
        .ok_or_else(|| ForgeError::FreeAllForged {
            proto: proto_name.clone(),
        })?;

    if !pool.grant(pick, 1, &data.config.equipment.tiers) {
        return Err(ForgeError::TierRejected { name });
    }
    // 扣柴。失败只可能是"刚才那一查之后薪火被别处花掉了"，
    // 而这一整段是单线程、中间没有任何 `Run` 的写入者——
    // 所以它不该发生；真发生了就把件留下、柴退回去，宁可白送也不能收钱不出货。
    if let tog_core::run::EmberSpend::Spent { .. } = run.spend_ember(flame.ember_per_burn) {
        forge.forged += 1;
        if let Some(r) = room {
            forge.burned_rooms.push(r);
        }
        Ok(format!("助燃 · 铸成 {name}（T1 · {proto_name}件）"))
    } else {
        // 退件：把刚 grant 的那件标回未拥有。走 `GearPool::revoke`
        // 而不是在这里改字段——库存的"拥有/穿戴/阶位"三者是一组不变量，
        // 在消费方各改一半，下一次就会有人只改其中两个。
        let _ = pool.revoke(pick, &data.config.equipment.tiers);
        Err(ForgeError::NotEnoughEmber {
            have: run.ember(),
            need: flame.ember_per_burn,
        })
    }
}

/// 整备页按键：`F` 铸造、`T` 升阶、`H` 添薪（点火）、`J` 助燃（烧成成装）。
///
/// # 为什么"点火"是手动的
///
/// 薪火攒够就自动点火会更省事，但那样这套机制就只剩"数值补贴"了：
/// 玩家永远不会为了火改变任何决定，因为他没有决定可做。
/// 手动点火把"这 5 点柴现在烧，还是留到房 13"变成一个真实的取舍——
/// 而这一整套机制存在的理由，就是让"本房打不过"的时候手里还有东西。
///
/// # 为什么助燃也要手动
///
/// 自动助燃等于把"存还是花"这个决策删掉：火满时系统总是会把柴烧成件，
/// 而玩家永远不会知道自己放弃了什么。手动按下 `J` 的那一刻，
/// 玩家是拿"这一房的一次重打"换"一件永久装备"——这个交换必须由他做。
///
/// `H` / `J` 不是随手挑的：`F` 铸、`T` 升阶、`H` 添薪、`J` 助燃，
/// 四个整备键挨在键盘同一排，而 `G` 已被 `gear_hotkeys` 占用（换装）。
/// 自动路径（`TOG_AUTO_FORGE`）因为没法按键盘，退化成"够就点"，见 [`auto_forge`]。
///
/// # 为什么方向由"选中的神"决定，而不是弹一个列表
///
/// `docs/04 §8 R14` 要求装备卡面标 ΔPV，而真实的选择界面需要卡面。
/// 在那之前做一个"点开列表挑一件"的界面，玩家只能看到三四个名字，
/// 等于在瞎选——这与 `gear_hotkeys` 里 `G` 的做法是同一个判断：
/// **先让链路通，再谈选得准**。
// 10 个形参触发了 clippy 的默认阈值（7）。Bevy 系统的形参**就是它的依赖声明**，
// 把它们塞进一个 `SystemParam` 结构体只是把同样 10 行挪到别处，外加一层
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
    pilot: Res<crate::pilot::Pilot>,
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
            &pilot,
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
                println!("添薪：火已满，折成 {gained} 香火（全队 +{level} 级）");
                toast.show(format!("火已满 · 折 {gained} 香火（Lv{level}）"));
            }
            Ignite::NotEnough { have, need } => {
                toast.warn(format!("薪火不足：{have}/{need}（铸件 +1、升阶 +2）"));
            }
        }
    }
    // `J` 助燃：薪火的第二个出口。
    //
    // 与 `H` 并排而不是做成一个子菜单：两个出口是同一笔薪火的两个答案，
    // 玩家必须能在一眼之内比较它们。藏进菜单之后，"存还是花"就变成
    // "记不记得菜单里还有一项"，而那不是一个决策。
    if keys.just_pressed(KeyCode::KeyJ) {
        let cost = data.config.rooms.flame.ember_per_burn;
        match forge_free(&mut pool, &mut forge, &roster, &data, &mut session.run) {
            Ok(msg) => {
                println!("助燃：{msg}（薪火 -{cost} · 剩 {}）", session.run.ember());
                toast.show(format!("{msg} · 薪火 -{cost}"));
            }
            Err(e) => toast.warn(e.to_string()),
        }
    }
}

/// `TOG_AUTO_FORGE`：整备页自动铸一件、再试着升一阶。
///
/// 排在 `SimSet::Equip` **之前**（`Input` 集之后）：自动装备会读刚铸出来的那件。
/// 反过来时，这一帧铸出来的装备要等下一帧才会被穿上，而 `auto_advance`
/// 只等 1 秒——4 倍速下那"一帧"会变成"最后一件裸装进 BOSS 战"。
// 11 个形参：与 `forge_hotkeys` 同一条理由——Bevy 系统的形参就是它的依赖声明，
// 收进 `SystemParam` 只是把同样几行挪到别处，外加一层要单独维护的样板。
#[allow(clippy::too_many_arguments)]
fn auto_forge(
    state: Res<State<crate::state::AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
    mut forge: ResMut<Forge>,
    // 只为淬炼价（守炉人的 `ReforgeFree`）。与 `forge_hotkeys` 读同一个方法，
    // 手动与自动才不会在两套价格上各走一条路。
    pilot: Res<crate::pilot::Pilot>,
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
    // 助燃那一步的"上一次报的原因"。与 `reported` 分开而不是共用：
    // 两步在同一次调用里都会失败（升阶没石头 + 助燃差柴），
    // 共用一个 `Local` 会让后一步把前一步的原因覆盖掉，
    // 于是升阶的阻塞原因**永远不会**被报第二次。
    mut burn_reported: Local<Option<ForgeError>>,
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
        &pilot,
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
    // # 2026-12-03：火满时先试助燃，而且**差柴时要等**
    //
    // 第一版只加了"火满 → 试助燃 → 失败就折香火"。实机跑完一整局，
    // `助燃` 那一行**一次都没出现**：`ember_per_ignite = 5`、
    // `ember_per_burn = 6`，而自动路径一到 5 就折香火，柴永远攒不到 6。
    // 这正是上一轮薪火接线的翻版——量的和玩的是两个游戏。
    //
    // 错不在阈值，在**分支的顺序**：火满之后 `添薪` 只剩 240 香火
    // （Lv155 时不到 2% 一级），那是代码注释里写过的"收据"；
    // 而 `助燃` 是一件永久成装。两者不等价，所以自动路径在
    // "再铸一件就够"的时候**必须停手等一等**，不能把差的那一点柴
    // 换成一张收据。手工玩家面对的是同一个判断，只是他看得见 `6/5` 那个数。
    //
    // 三条分支因此必须分开：
    // - `NotEnoughEmber`：差一点 → 等（什么都不做）
    // - `NoCore` / `BurnedThisRoom` / `FreeAllForged`：这一房换不出来 → 折香火
    // - `Ok`：烧成功 → 直接返回，不再添薪
    let flame = &data.config.rooms.flame;
    if session.run.ember() >= flame.ember_per_ignite {
        if session.run.flame() >= session.run.flame_max() {
            match forge_free(&mut pool, &mut forge, &roster, &data, &mut session.run) {
                Ok(msg) => {
                    // `msg` 自带"助燃 · "前缀（来自 `forge_free` 的返回），
                    // 这里不再加一遍——第一版加了，日志里出现"助燃 · 助燃 · 铸成"。
                    println!("▶ TOG_AUTO_FORGE：{msg}");
                    return;
                }
                Err(e @ ForgeError::NotEnoughEmber { .. }) => {
                    // 只在原因变化时报：`NotEnoughEmber` 的 `have` 参与相等性，
                    // 所以每铸一件会重报一行（那正是"还差多少"在变），
                    // 而同一帧循环里只报一次。
                    if burn_reported.as_ref() != Some(&e) {
                        println!("▶ TOG_AUTO_FORGE：助燃（等）：{e} —— 攒够就换成装，不折香火");
                        *burn_reported = Some(e);
                    }
                    return;
                }
                Err(e) => {
                    if burn_reported.as_ref() != Some(&e) {
                        println!("▶ TOG_AUTO_FORGE：助燃（换不出）：{e} —— 这一房改折香火");
                        *burn_reported = Some(e);
                    }
                }
            }
        }
        match session
            .run
            .ignite(flame.ember_per_ignite, flame.ember_to_faith)
        {
            Ignite::Flame { left, cap } => println!("▶ TOG_AUTO_FORGE：添薪 · 神火 {left}/{cap}"),
            Ignite::Faith { gained, level } => {
                println!("▶ TOG_AUTO_FORGE：添薪 · 火已满，折 {gained} 香火（全队 +{level} 级）")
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
                bonus_divisor: 12,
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
    /// 必须与 `slots.per_god = 3` 对得上。2026-12-04 `per_team` 退役后，
    /// 这条测试的判据从"刚好三件"放宽成"**多于一个人的三槽**"——
    /// 只有多于一个人的槽数，"给谁穿 / 穿哪件"才是第一局真正的取舍。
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
        // 上限现在是"每神三槽"（2026-12-04 `per_team` 退役）。
        // 产出 4 件 > 单人三槽：一个人穿不满，得分散到两尊——
        // 取舍正好出现在这里。原来全队三件时，4 件产出等于全穿满，没有选择。
        assert_eq!(u32::from(d.config.equipment.slots.per_god), 3, "每神三槽");
        assert!(
            f.total_materials() > u32::from(d.config.equipment.slots.per_god),
            "产出 {} 件没超过单人三槽：一局里没有「给谁穿」的选择",
            f.total_materials()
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
    /// 升阶夹具：一尊穿着一件战士件的阵容 + 一个全新铸造台。
    ///
    /// 返回 `(数据、装备池、阵容、槽位配置、那件装备的下标)`。
    ///
    /// 抽成夹具而不是各测各的复制一遍：现在有两条测试要用它（照价付体力 /
    /// 守炉人免费），而两份复制粘贴的夹具会在"`per_god` 改成 2"那天只改一份——
    /// 于是两条测试跑在不同的棋盘上，其中一条永远是绿的。
    fn upgrade_fixture() -> (
        crate::data::GameData,
        GearPool,
        Roster,
        tog_config::equipment::GearSlotsCfg,
        usize,
    ) {
        use crate::board::GodEntry;
        use tog_config::combat::ProtoKeyCfg;
        use tog_config::equipment::GearSlotsCfg;

        let d = data();
        let mut pool = GearPool::from_config(&d.config);
        let slots = GearSlotsCfg {
            per_god: 3,
            mixed_allowed: true,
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
        (d, pool, roster, slots, idx)
    }

    #[test]
    fn 升阶成功才扣费且原因能区分() {
        let (d, mut pool, roster, _slots, idx) = upgrade_fixture();
        let mut forge = Forge::new(&d);
        // 默认棋手是苦修者（淬炼照价收费）。这条测试测的是"扣款与账面一致"，
        // 所以它要的正是那条**不免费**的路径；免费那条另有测试。
        let pilot = crate::pilot::Pilot::from_config(&d.config);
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
            &pilot,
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
            &pilot,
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
            &pilot,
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

    /// 守炉人的淬炼是免费的：体力为 0 也升得上去，且一分都不扣。
    ///
    /// # 为什么起点是 0 体力而不是 8
    ///
    /// 这是这条测试唯一有意义的写法。起点给 8 的话，"免费"与"照价但付得起"
    /// 都通向成功，两者在断言上分不开——而 `ReforgeFree` 的全部内容
    /// 恰恰是**越过那道余额检查**。同理，断言"扣完之后还是 0"
    /// 比断言"扣了 0"更强：它同时排掉"扣了又退"这种看起来一样的实现。
    ///
    /// 这条测试存在之前，`ReforgeFree` 从 S0 起就写在 `pilot.ron` 里，
    /// 全仓零消费者——守炉人付了 `StaminaStart(-4)` 却什么收益都没拿到
    /// （`docs/18 §6.19`）。
    #[test]
    fn 守炉人淬炼不花体力() {
        let (d, mut pool, roster, _slots, idx) = upgrade_fixture();
        let mut forge = Forge::new(&d);
        let mut run = bare_run();
        let pilot = crate::pilot::Pilot::for_pilot(&d.config, tog_config::pilot::PilotId::Keeper);
        assert!(pilot.reforge_free(&d.config), "守炉人的收益就是这一条");

        let mut stamina = Stamina {
            current: 0,
            max: 12,
            per_turn: 0,
            reroll_cost: 0,
        };
        forge.stones = d.config.equipment.upgrade_cost(1).expect("T1 可升");
        let (msg, _ember) = upgrade_once(
            &mut pool,
            &mut forge,
            &roster,
            &d,
            &pilot,
            &mut stamina,
            &mut run,
            None,
        )
        .expect("免费淬炼不该被体力拦住");
        assert!(msg.contains("T2"), "{msg}");
        assert_eq!(stamina.current, 0, "免费就是不扣，不是扣了再退");
        assert_eq!(forge.stones, 0, "淬炼石照扣：免费的只有体力");
        assert_eq!(pool.entries()[idx].tier, 2);
    }

    /// 助燃的夹具：一尊战士（可选是不是核心）。
    fn warrior(core: bool) -> crate::board::GodEntry {
        use crate::board::GodEntry;
        use tog_config::combat::ProtoKeyCfg;
        GodEntry {
            id: 0,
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
            is_core: core,
        }
    }

    /// 两房各一波：用来验"换房之后才能再助燃"。
    fn two_room_run() -> Run {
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
            vec![
                WaveSpec {
                    room: 1,
                    kind: RoomKind::Battle,
                    index: 1,
                    total: 1,
                    enemy_pv: 100,
                    faith: 100,
                },
                WaveSpec {
                    room: 2,
                    kind: RoomKind::Battle,
                    index: 1,
                    total: 1,
                    enemy_pv: 100,
                    faith: 100,
                },
            ],
            XpCurve {
                base: 15.0,
                per_level: 1.2,
                bonus_divisor: 12,
            },
            &curve,
            0,
        )
        .expect("夹具两房")
    }

    /// 助燃：**一房一次**，且第二房可以再点。
    ///
    /// # 为什么要测"换房"这一半
    ///
    /// 只测"第二下被拒"的话，一个把 `burned_rooms` 写成
    /// "整局只许一次"的实现也能过——而那个实现会让助燃在整局里
    /// 只能用一次，等于把第二个出口焊死。
    #[test]
    fn 助燃一房一次且换房可再点() {
        let d = data();
        let mut pool = GearPool::from_config(&d.config);
        let mut forge = Forge::new(&d);
        let mut roster = Roster::empty(1);
        roster.deploy(warrior(true));
        let mut run = two_room_run().with_flame(3).with_flame_cap(5);
        let cost = d.config.rooms.flame.ember_per_burn;
        run.add_ember(cost * 2);

        let materials = forge.total_materials();
        let owned = pool.owned_count();
        let msg = forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect("应能助燃");
        assert!(msg.contains("助燃"), "{msg}");
        assert_eq!(run.ember(), cost, "扣的正好是配置里的价");
        assert_eq!(
            forge.total_materials(),
            materials,
            "助燃免基础件：一件材料都不该少"
        );
        assert_eq!(pool.owned_count(), owned + 1, "多了一件成装");
        assert_eq!(forge.forged, 1, "它也是铸造，计数要算上");

        // 同一房再来一次：拒绝，且什么都不动。
        let err = forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect_err("一房一炉");
        assert!(
            matches!(err, ForgeError::BurnedThisRoom { room: 1 }),
            "{err:?}"
        );
        assert_eq!(run.ember(), cost, "被拒不能扣柴");
        assert_eq!(pool.owned_count(), owned + 1, "被拒不能出件");

        // 换房：可以再点。
        run.settle(true);
        forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect("换房应能再助燃");
        assert_eq!(run.ember(), 0);
        assert_eq!(pool.owned_count(), owned + 2);
    }

    /// 没有核心就没有炉子：拒绝，且**先检查再扣柴**。
    ///
    /// 顺序反过来的症状是"付了柴、没出件"——而玩家看到的提示会是
    /// "场上没有核心"，他不会想到柴已经被扣了。
    #[test]
    fn 助燃要核心在场() {
        let d = data();
        let mut pool = GearPool::from_config(&d.config);
        let mut forge = Forge::new(&d);
        let mut roster = Roster::empty(1);
        roster.deploy(warrior(false));
        let mut run = two_room_run().with_flame(3).with_flame_cap(5);
        run.add_ember(20);

        let err =
            forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect_err("没有核心点不着");
        assert_eq!(err, ForgeError::NoCore);
        assert_eq!(run.ember(), 20, "被拒不能扣柴");
        assert_eq!(pool.owned_count(), 0, "被拒不能出件");
    }

    /// 薪火不够：拒绝，且不 grant 再退款（那条路径只该在不可达时走）。
    #[test]
    fn 助燃薪火不够时什么都不动() {
        let d = data();
        let mut pool = GearPool::from_config(&d.config);
        let mut forge = Forge::new(&d);
        let mut roster = Roster::empty(1);
        roster.deploy(warrior(true));
        let mut run = two_room_run().with_flame(3).with_flame_cap(5);
        let cost = d.config.rooms.flame.ember_per_burn;
        run.add_ember(cost - 1);

        let err =
            forge_free(&mut pool, &mut forge, &roster, &d, &mut run).expect_err("差一点也不能烧");
        assert!(
            matches!(err, ForgeError::NotEnoughEmber { have, need } if have == cost - 1 && need == cost),
            "{err:?}"
        );
        assert_eq!(pool.owned_count(), 0, "被拒不能出件");
        assert_eq!(forge.forged, 0);
        assert_eq!(run.ember(), cost - 1);
    }
}
