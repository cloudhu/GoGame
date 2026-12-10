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

// ── 子模块 ────────────────────────────────────────────────────────────

mod auto;
mod craft;
mod drops;
mod hotkeys;

#[cfg(test)]
mod tests;

// 与 `ui/cards.rs` 同一条约定：子模块统一 `use super::*;`，这里把它们的项
// 收回门面，于是 `crate::forge::X` 的历史路径全部照旧。
pub(crate) use auto::*;
pub(crate) use craft::*;
pub(crate) use drops::*;
pub(crate) use hotkeys::*;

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
