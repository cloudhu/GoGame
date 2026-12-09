//! 装备接线：把 `config/equipment.ron` 的 20 件成装搬进一局。
//!
//! # 这一层之前不存在，而配置层已经完整了
//!
//! `docs/18 §6.0b` 的 C 行原文是"`GearSlots` 有结构没消费者"。更准确的说法是
//! **配置层跑得比游戏层远了一整轮**：20 件装备有声明强度、有加载期对账、
//! 有条件运行时、有 1140 种的量具待建，而玩家在游戏里一件都穿不上。
//!
//! 这种状态的危险不是"功能没做完"，而是**上游会按"它已经能用"来做决定**——
//! 比如以为装备已经在影响通关率，于是把 `docs/14` 的基线归因给别的东西。
//!
//! # 三个必须在这里裁决的问题
//!
//! ## 一、一局能穿几件：每神三槽，全队上限已退役
//! 配置里一直有 `slots.per_god: 3`，2026-12-04 起它是**唯一**的件数上限。
//! 之前还压着一层 `per_team: 3`（全队合计三件），结果 `per_god` 一次也没生效——
//! 三尊上场的阵容里"给谁穿"从来不是选择，因为只发三件。那个字段已删，
//! 裁定与代价写在 `docs/04 §7.4`、`docs/18 §6.26.4`。
//!
//! 现在 `check_equipment` 验的是**逐件**的同名上限 `stack_limit`（默认 1，
//! 生存/功能件填 3），它必须落在 `1..=per_god` 之内：比槽数还大的上限
//! 是永远兑现不了的数，换个人就会当成"能叠四件"写进卡面。
//!
//! ## 二、条件定价用「装备自己的腿」，不是「穿戴者的腿」
//! `tog_core::gear::price` 需要知道输出腿（`Atk` 还是 `Mag`）才能把
//! "每 4 击 ×2.25" 折成"输出 +31%"。
//!
//! 如果按**穿戴者**的腿定价，物理件穿给法师时会发生一件很荒谬的事：
//! 白值里的 `Atk +35%` 因为法师 `atk = 0` 归零（正确），
//! 但条件被折成 `Mag +31%` 却全额生效（错误）——
//! 于是"给错人"反而吃到了它最值钱的那一半。破军会变成法师的毕业装。
//!
//! 所以 [`GearPool::white_for_god`] **不接受 `kind` 参数**：腿从装备的
//! `target_proto` 里取，写不出错。这条与"百分比白值"是同一个思路——
//! 把正确性放进签名，而不是放进注释。
//!
//! ## 三、`native_gear_bonus` 与 `resonance` 这一轮不接
//! 两个字段都在配置里，都读得出来，但**都不接线**，各有各的理由：
//!
//! - `native_gear_bonus: 0.25`（神系适配 +25%）：一旦生效，装备在适配神系身上
//!   就值 62.5 PV，`check_equipment` 的"实算 = 声明"当场对不上。要接它，
//!   得先给"混搭三件 vs 同系共鸣"重新定一条验收线（`docs/04 §5.1` 的目标带
//!   是共鸣占比 40–60%，而这条线一次都没被量过）。**先接机制再调平衡，
//!   会让两件事同时不可归因。**
//! - `resonance`（八条同系共鸣）：八条里只有三条能落地——"全队攻击 +15%"、
//!   "全队最大生命 +10%"、"全队抗性 +10%"。剩下五条依赖技能系统、回蓝、
//!   香火获取、敌方攻速，四样东西引擎里都还没有。接三条留五条，
//!   等于把"共鸣"这个机制做成三条能用、五条静默失效的样子——正是
//!   `docs/18` 里那 21 条断链的老病。
//!
//! 两项都记进 `docs/18` 的断链清单，标明"配置有、引擎无"。
//!
//! # 分工
//! - [`GearPool`] 持有"谁穿着哪件"这一份真值，**不碰 ECS**
//! - `state::begin_battle` 读它，把白值一次性写进 `Stats`、把触发器交给 `Unit`
//! - `hud` 只读它排版，不重算任何数值
//!
//! # 2026-12-03：两处"看着对"的口径错
//!
//! 对账时实机 225 打 294 全灭，量具 209 打 294 通关 24%。查完是三件事：
//!
//! 1. `TOG_AUTO_EQUIP` 挂在 `Startup`，而那时 `Roster` 里**一尊神都没有**
//!    （神要靠打牌上场）。于是这条开关一直在打日志"自动穿上 0 件"，
//!    实机全程裸装——量具却穿着装备。它现在挂在 `Update` 的 Ready 态里补齐。
//! 2. 白值池把条件折算和真触发器**都算了一份**，同一个条件吃两遍（实机偏强）。
//! 3. `n` 的口径两边不同：实机"全队 n 件"，量具"每神 n 件"。
//!
//! 三处的共同点不是算错，而是**两边各有一份自己的理解**。
//! 所以分配规则收进了 `tog_config::equipment::next_auto_equip`，
//! 白值池收进了 `GearCfg::base_pool`——两边调同一个函数，分叉不了。

use bevy::prelude::*;
use tog_config::Config;
use tog_config::equipment::{GearCfg, GearSlotsCfg, TierCfg};
use tog_core::gear::{GearTrigger, Standing};

use crate::components::god::GodRoot;
use crate::resources::board::Roster;

/// 一件装备在本局里的状态。
///
/// 白值与触发器在构造时就从配置翻译好，运行期零解析：
/// 它们只会因"配置改了"或"这件升了阶"而变化。
#[derive(Debug, Clone)]
pub struct GearEntry {
    /// 配置原文（名字、目标原型、适配神系、条件原文都在这里）。
    pub cfg: GearCfg,
    /// 已经到手的**份数**。0 = 还没到手。
    ///
    /// # 为什么库存不再是"20 件全在"
    ///
    /// 第一版 `from_config` 把 20 件全部塞进库存，于是"装备从哪来"
    /// 这个问题被跳过了——玩家开局就能穿满三件，铸造、掉落、精英房
    /// 全都没有存在的必要。那是**用一个假的库存掩盖了零入口**。
    ///
    /// 现在只有铸造与掉落拿到的才算拥有。`equip` 与 `auto_equip` 都读它。
    ///
    /// # 为什么是计数而不是布尔（2026-12-04）
    ///
    /// 同名装备可以有多份（`GearCfg::stack_limit`，1 或 3）。一个 `bool`
    /// 回答不了"还能再叠一份吗"——而那正是叠加机制的全部内容。
    pub copies: u8,
    /// 淬炼阶位，1..=5。
    pub tier: u8,
    /// 白值 + 代价的等效加成，**不含条件**，已按 [`Self::tier`] 放大。
    ///
    /// # 为什么不是"全部等效加成"
    /// 条件在引擎里是真的会触发的（`triggers` → `Unit::with_gear`），
    /// 若这里再放一份 `price()` 的期望值，同一个条件就吃两遍。
    /// 2026-12-03 对账查出来的三处口径差里，这一处是实机**偏强**的方向：
    /// 量具只吃折算不执行触发器，实机两头都吃。
    ///
    /// 定价（`check_equipment` 的"实算 = 声明"）仍然用
    /// `GearCfg::standing_pool`——那要一个与出手机制无关的常数。
    ///
    /// 定价用的伤害腿取自 `cfg.target_proto`，与穿戴者无关——理由见本模块
    /// 文档的第二条。这里不留 `kind` 字段是刻意的：留了就会有人按它去换算，
    /// 而那正是写错的那个方向。
    pub white: Vec<Standing>,
    /// 条件触发器（给 `Unit::with_gear`），已按 [`Self::tier`] 放大。
    pub triggers: Vec<GearTrigger>,
    /// 穿戴者（`GodEntry::id`），长度 ≤ [`Self::copies`]。
    ///
    /// 同一个 id 可以出现多次：三份同名装备叠在同一尊身上时，
    /// 这个列表里就有三个相同的 id。用列表而不是 `Option`，是因为
    /// "一件装备只能被一个人穿"在叠加规则下已经不成立。
    pub wearers: Vec<u32>,
}

impl GearEntry {
    /// 到手的份数是否为 0。
    #[must_use]
    pub fn owned(&self) -> bool {
        self.copies > 0
    }

    /// 还能不能再铸/掉落一份（未到 `stack_limit`）。
    ///
    /// 铸造与掉落走这个判据，不是 [`Self::owned`]：同名可叠三件的世界里，
    /// "已经有一件"不等于"不能再铸一件"。用 `owned` 的话，
    /// 可叠装备永远只能铸出一份，而卡面写着能叠三件。
    #[must_use]
    pub fn can_grant(&self) -> bool {
        self.copies < self.cfg.stack_limit
    }

    /// 还没穿出去的份数。0 = 这件没货可给了。
    ///
    /// 自动分配（`next_auto_equip`）读它，`equip` 也用同一条判据——
    /// 两个地方算同一个数会分叉，所以只在这里算一次。
    #[must_use]
    pub fn free_copies(&self) -> u8 {
        let worn = u8::try_from(self.wearers.len()).unwrap_or(u8::MAX);
        self.copies.saturating_sub(worn)
    }

    /// 这尊神身上穿了几份同名。
    ///
    /// 同名上限（`cfg.stack_limit`）判的就是它，不是"有没有穿过"。
    #[must_use]
    pub fn worn_by(&self, god_id: u32) -> u8 {
        u8::try_from(self.wearers.iter().filter(|&&w| w == god_id).count()).unwrap_or(u8::MAX)
    }
}

impl GearEntry {
    /// 按当前阶位重算白值与触发器。
    ///
    /// 阶位一变就必须调它：`white` / `triggers` 是**派生缓存**，
    /// 缓存过期不会报错，只会让"这件我升到 T4 了"在战斗里还是 T2 的数值。
    /// 2026-12-03 之前的 `standing_for_god` 就是这类缓存的一种：
    /// 它每次从头算，所以不会有这个问题——代价是每次开战重解析一遍配置。
    /// 现在阶位是运行时数据，缓存是必要的，于是"什么时候失效"必须写在一处。
    fn derive(&mut self, tiers: &[TierCfg]) {
        let (stat_mult, effect_mult) = tiers
            .iter()
            .find(|t| t.tier == self.tier)
            .map_or((1.0, 1.0), |t| (t.stat_mult, t.effect_mult));
        let base = self.cfg.base_pool().unwrap_or_default();
        self.white = tog_core::gear::scale_standing(&base, stat_mult);
        self.triggers = tog_core::gear::scale_triggers(&self.cfg.triggers(), effect_mult);
    }
}

/// 适配度。只影响提示文案，不影响数值——数值的差异由 `standing` 自己表达。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// 穿给了它设计时的原型。
    Native,
    /// 穿给了别的原型：白值里不相关的那一半会归零，条件也不会换腿。
    OffProto,
}

/// 穿戴失败的原因。每条都要能翻成一句人话——玩家点了一下没反应，
/// 比给一句"穿不上"糟得多。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EquipError {
    /// 装备下标越界。
    NoSuchGear,
    /// 阵容里没有这个 id。
    NoSuchGod,
    /// 这件还没有到玩家手里。
    ///
    /// 与 [`Self::NoSuchGear`] 分开：越界是"程序问了一件不存在的东西"，
    /// 没到手是"这件存在，但你还没铸出来"。两者对玩家是两种完全不同的信息。
    NotOwned(String),
    /// 这尊神身上同名装备已到上限（第二项是上限值）。
    SameName(String, u8),
    /// 这件到手的份数全都穿出去了（第二项是总份数）。
    AllWorn(String, u8),
    /// 该神的槽位满了。
    GodFull(u8),
}

impl EquipError {
    /// 翻成提示语。
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::NoSuchGear => "没有这件装备".to_string(),
            Self::NoSuchGod => "这尊神不在阵容里".to_string(),
            Self::NotOwned(n) => format!("{n} 还没到手"),
            Self::SameName(n, limit) => format!("{n} 在这尊身上最多 {limit} 件"),
            Self::AllWorn(n, copies) => format!("{n} 的 {copies} 份都穿出去了，先卸一件"),
            Self::GodFull(n) => format!("该神 {n} 个槽已满"),
        }
    }
}

// ── 装备实体：穿在身上的那一件，要看得见 ────────────────────────────

/// 装备的六种外形，按 `equipment.ron` 的 `material` 分。
///
/// # 为什么按材质而不是按 id
///
/// 20 件成装共用 6 种材质，材质本来就是"它长什么样"的语义
/// （陨铁是兵刃、星砂是书、神木是甲）。按 id 写 20 个分支，
/// 下一次加一件装备就会漏一支，而症状只是"新装备穿上去看不见"。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GearShape {
    Blade,
    Tome,
    Armor,
    Shield,
    Ring,
    Orb,
}

impl GearShape {
    const ALL: [Self; 6] = [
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
fn shape_of(material: &str) -> GearShape {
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
fn gear_transform(shape: GearShape, copy: usize) -> Transform {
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
struct GearVisualAssets {
    meshes: [Handle<Mesh>; 6],
    materials: [Handle<StandardMaterial>; 6],
}

/// 按材质配六种颜色。颜色是**识别**用的，不承担任何数值语义。
fn gear_material(shape: GearShape) -> StandardMaterial {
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

/// 本局的装备池。
///
/// 一件装备可以有多份（`GearCfg::stack_limit`），每份各自找穿戴者，
/// 且**允许同一尊穿多份同名**——这就是"同名叠加"。
/// 用"每神一个 3 槽数组"的模型也能做到，但那要在 `equip` 里遍历全队查重，
/// 查漏一处就是一件装备两份属性；反过来把穿戴者记在装备上，
/// `worn_on` 是唯一真源，漏不掉。
#[derive(Resource)]
pub struct GearPool {
    entries: Vec<GearEntry>,
}

impl GearPool {
    /// 从配置构造。20 件全部**未拥有**，无人穿戴。
    ///
    /// # 2026-12-03：库存不再是满的
    ///
    /// 原来这里把 20 件全部塞进库存。那让"装备从哪来"这个问题根本不存在——
    /// 玩家开局就能穿三件，铸造与精英房的存在意义一起消失。
    /// 现在开局是 0 件，第一件来自第 1 房的掉落。
    ///
    /// 调试用 `TOG_GEAR_ALL=1` 可以把 20 件全部标为已拥有，
    /// 那是给"三件 vs 裸装"对照实验用的（见 `flags.rs`）。
    ///
    /// # Panics
    /// 装备的 `target_proto` 查不到、或条件不可定价时 panic。
    /// 两者都是 `Config::validate` 已经拦过的启动期不变量，走到这里只可能是
    /// 有人改了配置却跳过了校验——那种情况下"带着半份数值开打"比崩溃更糟。
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        let tiers = &config.equipment.tiers;
        let entries = config
            .equipment
            .gear
            .iter()
            .map(|g| {
                let mut e = GearEntry {
                    cfg: g.clone(),
                    copies: 0,
                    // 铸造即 T1。`tiers` 里 T1 的 `stat_mult` / `effect_mult`
                    // 都是 1.0，所以这里的 `derive` 恰好等于 `base_pool` 原样。
                    tier: 1,
                    white: Vec::new(),
                    triggers: Vec::new(),
                    wearers: Vec::new(),
                };
                e.derive(tiers);
                e
            })
            .collect();
        Self { entries }
    }

    /// 再到手一份。返回 `false` 表示已经到叠加上限（`stack_limit`）。
    ///
    /// 阶位取**高的那个**：先铸出一件 T1、之后又掉落一件 T3 时，
    /// 把已有的降回 T1 等于把玩家花掉的淬炼石吞掉。
    pub fn grant(&mut self, idx: usize, tier: u8, tiers: &[TierCfg]) -> bool {
        let max = tiers.iter().map(|t| t.tier).max().unwrap_or(1);
        let Some(entry) = self.entries.get_mut(idx) else {
            return false;
        };
        if entry.copies >= entry.cfg.stack_limit {
            return false;
        }
        entry.copies += 1;
        entry.tier = entry.tier.max(tier.clamp(1, max));
        entry.derive(tiers);
        true
    }

    /// 撤回一份 [`Self::grant`]。返回 `false` 表示本来就没有。
    ///
    /// 只给"钱付了、货没出成"的退款路径用（`forge::forge_free` 的唯一调用点）。
    /// 撤走一份时一并退掉一个穿戴者：一份没到手的装备不该还被谁穿着，
    /// 而那个状态只可能来自这一条路径——留着它在结构上写不出来，但清掉是免费的。
    pub fn revoke(&mut self, idx: usize, tiers: &[TierCfg]) -> bool {
        let Some(entry) = self.entries.get_mut(idx) else {
            return false;
        };
        if entry.copies == 0 {
            return false;
        }
        entry.copies -= 1;
        entry.wearers.pop();
        if entry.copies == 0 {
            entry.tier = 1;
            entry.derive(tiers);
        }
        true
    }

    /// 把一份装备从库存里撤出，交到玩家手里（手牌）。返回这一份的**淬炼阶**。
    ///
    /// # 与 [`Self::revoke`] 差一行，但不是同一件事
    ///
    /// `revoke` 是"钱付了、货没出成"的退款，它顺手 `wearers.pop()` 掉一个穿戴者。
    /// 拆卸是玩家把**已经穿在身上**的那一份收回：调用方已经用 [`Self::unequip`]
    /// 摘掉了指定的那个穿戴者，这里再 pop 一次会摘掉别人身上的同名份——
    /// 同名可叠三份、且常常三个人各穿一件时，那份是真的会被静默删掉。
    ///
    /// # 为什么返回阶位
    ///
    /// 这份装备离开库存之后，手牌上那张 `GearCard` 是它唯一的身份。
    /// 阶位不跟着牌走，一件 T5 拆下来再穿回去就变成 T1——玩家花掉的淬炼石
    /// 被静默吞掉，而且任何日志里都不会出现"阶位丢了"这句话。
    ///
    /// 库存侧的 `tier` 仍按 `revoke` 的规矩在 `copies == 0` 时归 1，
    /// 否则"随便铸一件新的 T1"能白捡回 T5。
    pub fn withdraw(&mut self, idx: usize, tiers: &[TierCfg]) -> Option<u8> {
        let entry = self.entries.get_mut(idx)?;
        if entry.copies == 0 {
            return None;
        }
        // 不变式：`copies` 覆盖所有穿戴者。调用方必须先 `unequip`，
        // 否则这里撤走的是"别人正穿着的那一份"，而结构上看不出来。
        debug_assert!(
            usize::from(entry.copies) >= entry.wearers.len(),
            "撤回前必须先 unequip：copies={} 却还有 {} 个穿戴者",
            entry.copies,
            entry.wearers.len()
        );
        let tier = entry.tier;
        entry.copies -= 1;
        if entry.copies == 0 {
            entry.tier = 1;
            entry.derive(tiers);
        }
        Some(tier)
    }

    /// 升一阶。返回新阶位；`None` 表示满阶或未拥有。
    ///
    /// 花不花得起由调用方判断——这里只管记账。价格与阶位表在
    /// `equipment.ron`，`GearPool` 不该有第二个真源。
    pub fn raise_tier(&mut self, idx: usize, max: u8, tiers: &[TierCfg]) -> Option<u8> {
        let entry = self.entries.get_mut(idx)?;
        if !entry.owned() || entry.tier >= max {
            return None;
        }
        entry.tier += 1;
        entry.derive(tiers);
        Some(entry.tier)
    }

    /// 已拥有的**总份数**：同名三份算三件。
    ///
    /// 2026-12-04 之前它是"拥有的装备种类数"。叠加接进来之后，
    /// "我有几件装备"和"我有几种装备"是两个数，而 HUD 要的是前者。
    #[must_use]
    pub fn owned_count(&self) -> usize {
        self.entries.iter().map(|e| usize::from(e.copies)).sum()
    }

    /// 全部装备。
    #[must_use]
    pub fn entries(&self) -> &[GearEntry] {
        &self.entries
    }

    /// 某尊神身上的装备下标，按下标升序。
    ///
    /// 升序是刻意的：触发器顺序决定战报顺序，而战报必须可复现。
    ///
    /// **同一个下标可能出现多次**：三份同名装备叠在同一尊身上时，
    /// 这里就返回三个相同的下标。这不是冗余，而是刻意的——
    /// `white_for_god` / `triggers_for_god` 靠它把同一件的白值累加三次，
    /// 叠三件的强度就是这么来的。若在这里去重，"可叠三件"就只剩卡面文案。
    #[must_use]
    pub fn worn_on(&self, god_id: u32) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            for _ in 0..e.worn_by(god_id) {
                out.push(i);
            }
        }
        out
    }

    /// 某尊神身上**第一件**装备的下标，零分配。
    ///
    /// # 为什么要有这个"复数方法的单数版"
    ///
    /// `worn_on(id).first()` 会先为一尊神收集一个 `Vec`、再丢掉除第一个之外的
    /// 全部元素。只调用一次时这只是浪费；但 `TOG_AUTO_FORGE` 的自动路径
    /// **每帧**对全队每一尊都问一次"你身上有装备吗、是哪件"，而它要的
    /// 只是"有没有、是哪个"。一个每帧产生 σ(全队) 次堆分配的系统，
    /// 会在 profile 里被归因到别的地方——而它存在的理由恰恰是"让自动路径
    /// 的行为可被日志回答"，不该顺带成为噪音源。
    ///
    /// 要全部的时候仍然用 [`Self::worn_on`]（`describe` 与 `auto_equip` 需要）。
    #[must_use]
    pub fn first_worn_on(&self, god_id: u32) -> Option<usize> {
        self.entries.iter().position(|e| e.worn_by(god_id) > 0)
    }

    /// 全队已穿**份数**（同名三件算三件）。
    #[must_use]
    pub fn total_worn(&self) -> usize {
        self.entries.iter().map(|e| e.wearers.len()).sum()
    }

    /// 某尊神的白值加成（白值 + 代价，**不含条件**）。
    ///
    /// 三件一起返回，交给 [`tog_core::gear::apply_standing`] 做加法池——
    /// 不是逐件 apply：逐件会退化成乘性，三件 +35% 会变成 ×2.46 而不是 ×2.05。
    #[must_use]
    pub fn white_for_god(&self, god_id: u32) -> Vec<Standing> {
        let mut out = Vec::new();
        for i in self.worn_on(god_id) {
            out.extend_from_slice(&self.entries[i].white);
        }
        out
    }

    /// 某尊神的全部触发器。
    #[must_use]
    pub fn triggers_for_god(&self, god_id: u32) -> Vec<GearTrigger> {
        let mut out = Vec::new();
        for i in self.worn_on(god_id) {
            out.extend_from_slice(&self.entries[i].triggers);
        }
        out
    }

    /// 穿戴。返回适配度；失败时 `self` 不变。
    ///
    /// # 检查顺序
    /// 越界 → 神是否存在 → 一件都没到手 → 该神同名到上限 → 没有空闲份数
    /// → 该神槽位满。
    ///
    /// 顺序不是随意的：玩家点的是"给这尊神穿"，所以"这尊身上的同名满了"
    /// 必须排在"三槽满了"前面——否则他会去卸别的装备，而问题出在
    /// 他正点的那一件上。
    ///
    /// 同名上限排在"有没有空闲份数"前面，是因为这两句话对玩家的指向不同：
    /// 前者说"这尊穿不下了"，后者说"这件没货了"。若反过来，
    /// 一个人已经叠满两件、手里还有第三份时，会被告知"没货"，
    /// 而他明明看见库存里有一件。
    ///
    /// 全队上限那一层 2026-12-04 退役（`GearSlotsCfg::per_god` 是唯一上限）。
    pub fn equip(
        &mut self,
        gear: usize,
        god_id: u32,
        roster: &Roster,
        slots: &GearSlotsCfg,
    ) -> Result<Fit, EquipError> {
        let Some(entry) = self.entries.get(gear) else {
            return Err(EquipError::NoSuchGear);
        };
        let Some(god) = roster.gods.iter().find(|g| g.id == god_id) else {
            return Err(EquipError::NoSuchGod);
        };
        // 没到手排在"神在不在"之后：玩家点的是"给这尊神穿"，
        // 神都不在阵容里时，说"这件还没到手"会把他引到错误的下一步。
        if !entry.owned() {
            return Err(EquipError::NotOwned(entry.cfg.name.clone()));
        }
        let limit = entry.cfg.stack_limit;
        let name = entry.cfg.name.clone();
        if entry.worn_by(god_id) >= limit {
            return Err(EquipError::SameName(name, limit));
        }
        if entry.free_copies() == 0 {
            return Err(EquipError::AllWorn(name, entry.copies));
        }
        if self.worn_on(god_id).len() >= usize::from(slots.per_god) {
            return Err(EquipError::GodFull(slots.per_god));
        }

        let fit = if god.proto == entry.cfg.target_proto {
            Fit::Native
        } else {
            Fit::OffProto
        };
        self.entries[gear].wearers.push(god_id);
        Ok(fit)
    }

    /// 从这尊神身上卸下**一份**。返回 `false` 表示这尊本来就没穿这件。
    ///
    /// `removable = false` 时由调用方拦——这里不看配置，因为"能不能卸"
    /// 是规则层的事，`GearPool` 只管记账。调用方是
    /// [`GearPool::unequip`] 的唯一入口 `gear_hotkeys`，那里读配置。
    ///
    /// 带 `god_id` 而不是"卸这件"：同名可以叠，同一件可能同时穿在三个人身上，
    /// 只说"卸这件"根本不知道卸谁的。
    pub fn unequip(&mut self, gear: usize, god_id: u32) -> bool {
        let Some(entry) = self.entries.get_mut(gear) else {
            return false;
        };
        let Some(pos) = entry.wearers.iter().position(|&w| w == god_id) else {
            return false;
        };
        entry.wearers.remove(pos);
        true
    }

    /// 英雄离场（觉醒回手 / 出售）时，把他身上所有装备脱回库存。
    ///
    /// 为什么按 id 而不是按阵位：id 才是稳定身份（见 `GodEntry::id` 的注释），
    /// 阵位会被换位/新上阵复用。漏掉这一条，装备会永远穿在一个已消失的 id 上：
    /// `free_copies()` 把它算作"已穿出去"，于是库存里那件装备再也给不了任何人，
    /// 玩家只看到"我有装备，却怎么也分配不出去"。
    ///
    /// 同名可叠三份，所以要脱到 `worn_on` 为空为止，而不是只脱一次。
    pub fn unequip_departed(&mut self, god_id: u32) -> usize {
        let mut n = 0;
        while let Some(i) = self.first_worn_on(god_id) {
            if !self.unequip(i, god_id) {
                break;
            }
            n += 1;
        }
        n
    }

    /// 卸下全部装备并清空本局的铸造进度，返回卸下的件数。
    ///
    /// # 这条的语义在 2026-12-03 反了一次
    ///
    /// 上一版叫 `unequip_all`，注释写着"重建 `GearPool` 会把库存重置成初始状态，
    /// 而玩家这一局已经打造的进度不该因为重开被悄悄抹掉，卸下 ≠ 清空库存"。
    ///
    /// 那时的"库存"是 `from_config` 塞满的 20 件——**开局就满**，
    /// 所以"重开保留库存"等于什么都没变，而"清空库存"会让第二局一件装备都没有。
    /// 铸造接通之后，库存不再是一个常量，而是**这一局铸出来的东西**：
    /// `owned` 与 `tier` 和 `Forge` 里的基础件篮、淬炼石是同一笔资产。
    ///
    /// 于是正确的语义正好相反：重开必须把 `owned` 与 `tier` 一起清掉。
    /// 只卸不铸位（把 `wearer` 清掉、`owned` 留着）的症状是
    /// **第二局开局就有一件 T3 破军在库存里**——它比第一局还强，
    /// 而 `docs/22` 的整张第一局表都建立在"起手一件基础件、零淬炼石"上。
    ///
    /// 与 [`crate::forge::Forge::reset`] 必须成对调用：两者清的是同一笔账，
    /// 只清一边会让"局内资源"这个概念裂成两半。
    pub fn reset_run(&mut self, tiers: &[TierCfg]) -> usize {
        let mut n = 0;
        for entry in &mut self.entries {
            n += entry.wearers.len();
            entry.wearers.clear();
            entry.copies = 0;
            entry.tier = 1;
            // 白值与触发器是按阶位算出来的**缓存**，阶位回到 1 就必须一起重算，
            // 否则面板上是一件 T1、打起来是 T3。
            // 调 `derive` 而不是在这里写一遍 T1 的倍率：T1 的 `stat_mult` 现在是 1.0，
            // 但这种"当前配置下恰好相等"的实现，正是它在配置改动时变成两条规则的地方。
            entry.derive(tiers);
        }
        n
    }

    /// 把库存里的装备补到全队 `n` 件，返回这次新穿上的件数。
    ///
    /// # `n` 仍然是**全队**件数
    ///
    /// 2026-12-04 全队上限（`per_team`）退役之后，`n` 只剩一个来源：
    /// `TOG_AUTO_EQUIP` 这个调试开关。玩家的手穿路径不走这里，
    /// 所以"每英雄三槽"不会被它限制——它只是"自动路径铺几件"的旋钮。
    ///
    /// 不给 `n` 一个默认上限是刻意的：`per_team` 退役的理由就是
    /// "别让一个隐藏常数替玩家决定他能穿几件"。
    ///
    /// # 分配规则不在这里
    /// 挑谁挑哪件由 [`tog_config::equipment::next_auto_equip`] 决定，
    /// 量具调的是同一个函数。2026-12-03 对账查出的分叉（实机一尊一件、
    /// 量具把一尊填满）就是各自实现一遍的结果。
    ///
    /// 可重复调用：已经穿着的不会被重复计入，所以它同时是"补齐"。
    pub fn auto_equip(&mut self, roster: &Roster, slots: &GearSlotsCfg, n: usize) -> usize {
        let god_protos: Vec<_> = roster.gods.iter().map(|g| g.proto).collect();
        let god_ids: Vec<u32> = roster.gods.iter().map(|g| g.id).collect();
        let gear_protos: Vec<_> = self.entries.iter().map(|e| e.cfg.target_proto).collect();
        // 分配给这一件、但 `equip` 拒了（该神同名到上限 / 三槽满），
        // 就把它在本轮标成 0。不加这个掩码的话，`next_auto_equip` 只看
        // "还有没有空闲份数"，会一直返回同一对 (件, 神)，循环不终止。
        let mut skip = vec![false; self.entries.len()];
        let mut worn = 0;
        while self.total_worn() < n {
            let free: Vec<u8> = self
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| if skip[i] { 0 } else { e.free_copies() })
                .collect();
            let per_god: Vec<u8> = god_ids
                .iter()
                .map(|id| u8::try_from(self.worn_on(*id).len()).unwrap_or(u8::MAX))
                .collect();
            let Some((gear, gi)) = tog_config::equipment::next_auto_equip(
                &god_protos,
                &per_god,
                &gear_protos,
                &free,
                slots,
            ) else {
                break;
            };
            if self.equip(gear, god_ids[gi], roster, slots).is_err() {
                skip[gear] = true;
                continue;
            }
            worn += 1;
        }
        worn
    }

    /// 单件装备的显示名：T1 只写名字，T2 起带中文阶位。
    ///
    /// # 为什么单独成一个方法
    /// HUD 摘要（[`Self::describe`]）与详情面板都要这一句，两处各拼一遍的话，
    /// "T1 不带罗马数字"这条约定迟早只在其中一处成立——症状是同一件装备
    /// 在右侧摘要里叫"破军"、点开却叫"破军I"，玩家会以为是两件。
    #[must_use]
    pub fn name_at(&self, index: usize) -> Option<String> {
        let e = self.entries.get(index)?;
        Some(if e.tier > 1 {
            format!("{}{}", e.cfg.name, roman(e.tier))
        } else {
            e.cfg.name.clone()
        })
    }

    /// 一尊神身上的装备名，给 HUD 用。没有则返回 `—`。
    ///
    /// 带阶位（`破军II`）：装备的强度有一半在阶位上，只写名字会让
    /// "我这件升到 T4 了"在面板上完全看不出来。
    #[must_use]
    pub fn describe(&self, god_id: u32) -> String {
        // `worn_on` 会把同一件重复 n 次（叠三件），直接 join 会得到
        // "破军·破军·破军"。合并成"破军×3"——玩家要读的是"我穿了三件同名"，
        // 而不是数三遍同一个名字。`worn_on` 按下标升序，同下标必然相邻。
        let mut counts: Vec<(usize, u8)> = Vec::new();
        for i in self.worn_on(god_id) {
            match counts.last_mut() {
                Some(last) if last.0 == i => last.1 += 1,
                _ => counts.push((i, 1)),
            }
        }
        let names: Vec<String> = counts
            .into_iter()
            .map(|(i, n)| {
                let base = self.name_at(i).unwrap_or_default();
                if n > 1 { format!("{base}×{n}") } else { base }
            })
            .collect();
        if names.is_empty() {
            "—".to_string()
        } else {
            names.join("·")
        }
    }

    /// 全队已穿装备的总战力当量（按阶位查 `pv_by_tier`）。
    ///
    /// 给 HUD 的"装备 150 PV"用。**它不是战斗数值**——战斗里的装备是
    /// 白值乘进属性 + 触发器真兑现。这个数只是让玩家知道"我这三件值多少"，
    /// 与 `docs/04 §4.2` 的当量口径同源。
    ///
    /// 按**份数**累加：叠三件同名就是三倍的 PV，与战斗里三份白值相加一致。
    #[must_use]
    pub fn pv_total(&self, pv: &tog_config::equipment::PvByTierCfg) -> u32 {
        self.entries
            .iter()
            .map(|e| {
                pv.get(e.tier)
                    .saturating_mul(u32::try_from(e.wearers.len()).unwrap_or(0))
            })
            .sum()
    }
}

/// 阶位的中文数字（1..=5）。超出范围原样返回阿拉伯数字。
///
/// 返回 [`Cow`] 而不是 `String`：1..=5 是编译期就知道的字面量，
/// 原来写 `match { 1 => "I", … }.to_string()` —— 先分配一次 `String`，
/// 调用方再 `format!` 又分配一次。这里是每件装备每次刷新面板两次分配，
/// 而这五次分支一个字节都不需要堆。
fn roman(tier: u8) -> std::borrow::Cow<'static, str> {
    use std::borrow::Cow;
    match tier {
        1 => Cow::Borrowed("I"),
        2 => Cow::Borrowed("II"),
        3 => Cow::Borrowed("III"),
        4 => Cow::Borrowed("IV"),
        5 => Cow::Borrowed("V"),
        // 走到这里说明阶位表的 `max_tier()` 超过 5，而 `roman` 没跟上。
        // 不 panic：面板上一件装备显示"6"比整个 HUD 崩掉好。
        _ => Cow::Owned(tier.to_string()),
    }
}

/// 装备插件：只有键盘交互，没有渲染。
///
/// 装备在棋盘上没有模型——20 件挂到六尊神身上会让本就只剩 0.45 格宽的神像
/// 再叠一层看不清的东西。装备状态走 HUD 文字，与"等级只打到控制台"那一步
/// （`docs/13 I5`）同一个判断：先让它是**可读的**，再谈好看。
pub struct GearPlugin;

impl Plugin for GearPlugin {
    fn build(&self, app: &mut App) {
        // `auto_equip` 原本挂在 `Startup`，理由是"`TOG_AUTOBATTLE` 在第一个
        // 状态转换时就进战斗"。那个理由只对了一半：**`Startup` 时阵容是空的**，
        // 神要靠打牌上场，所以它每次都在日志里说"自动穿上 0 件"，
        // 然后整局裸装——而量具穿着装备。2026-12-03 的对账树就长在这上面。
        //
        // 现在分两步，各自负责一个时刻：
        // - 整备页（`Update` 的 Ready 态）**铺开**：人人先有一件；
        // - 开战前（`OnEnter(Battle)`，排在 `begin_battle` 之前）**补齐**：
        //   那时阵容已定，剩下的可以叠给同一尊。
        //
        // 两处都调同一个 [`GearPool::auto_equip`]，与量具共用
        // `tog_config::equipment::next_auto_equip` 一条分配规则。
        app.add_systems(Startup, init_pool)
            .add_systems(Update, auto_equip.in_set(crate::state::SimSet::Equip))
            .add_systems(
                Update,
                // 排在补装备之后：同一帧里刚穿上的那件也要当场长出来。
                sync_gear_visuals
                    .in_set(crate::state::SimSet::Equip)
                    .after(auto_equip),
            )
            .add_systems(Update, gear_hotkeys.in_set(crate::state::SimSet::Input));
    }
}

/// 启动时把配置里的 20 件搬进资源。
///
/// `TOG_GEAR_ALL` 会让它们**立刻全部可穿**——那是给"裸装 vs 三件"
/// 对照实验用的，理由见 `flags::Flags::gear_all`。
fn init_pool(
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
fn auto_equip(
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
fn top_up(pool: &mut GearPool, roster: &Roster, slots: &GearSlotsCfg, n: usize, why: &str) {
    let before = pool.total_worn();
    let added = pool.auto_equip(roster, slots, n);
    if added == 0 {
        return;
    }
    println!(
        "▶ TOG_AUTO_EQUIP（{why}）：{before} → {} 件（目标 {n}）",
        pool.total_worn()
    );
    for g in &roster.gods {
        println!("    {} ← {}", g.name, pool.describe(g.id));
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
fn sync_gear_visuals(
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

/// 整备阶段的装备按键：`G` 给选中神穿下一件，`Shift+G` 卸下最后一件。
///
/// # 为什么是"穿下一件"而不是"选一件"
/// 真正的装备选择界面需要卡面（ΔPV、条件、代价），那是 `docs/04 §8 R14`
/// 要求的"卡面必须标 ΔPV"。在那之前做一个"点开列表 → 挑一件"的界面，
/// 玩家只能看到 20 个名字，等于在瞎选。
///
/// 所以这一步只做**链路**：`G` 证明"穿得上、战斗里生效"，顺序无所谓——
/// 顺序甚至故意是配置顺序，让玩家知道这不是推荐顺序。
#[allow(clippy::too_many_arguments)]
fn gear_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<crate::state::AppState>>,
    data: Res<crate::data::GameData>,
    pilot: Res<crate::pilot::Pilot>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
    mut hand: ResMut<crate::cards::Hand>,
    mut toast: ResMut<crate::cards::Toast>,
) {
    use crate::state::AppState;
    if *state.get() != AppState::Ready {
        return;
    }
    // 三选一的面板在正中，装备面板在右侧——两者同时响应按键会让
    // "选天赋"和"换装备"混成一件事。
    if crate::pilot::talent_locked(&pilot) {
        return;
    }
    let Some(mut pool) = pool else { return };
    let slots = &data.config.equipment.slots;
    let Some(god) = roster.gods.get(roster.selected) else {
        return;
    };
    let god_id = god.id;
    let god_name = god.name.clone();

    if keys.just_pressed(KeyCode::KeyG) {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        if shift {
            let Some(&last) = pool.worn_on(god_id).last() else {
                toast.show(format!("{god_name} 身上没有装备"));
                return;
            };
            if !slots.removable {
                toast.show("本局规则不允许拆卸装备");
                return;
            }
            let name = pool.entries()[last].cfg.name.clone();
            // 与双击、拖出面板走**同一个出口**：拆下来的是一张装备牌。
            // 在这里自己 `unequip` 一句的话，"手牌满了怎么办"就只有另两条路处理。
            let returned = crate::gear_ui::return_worn_to_hand(
                &mut pool,
                &mut hand,
                last,
                god_id,
                &data.config.equipment.tiers,
            );
            match returned {
                Ok(_) => toast.show(format!(
                    "{god_name} 卸下 {name} · 已回手牌 · 拖到英雄身上重穿"
                )),
                Err(e) => toast.warn(e.message()),
            }
            return;
        }

        // 找一件**还有空闲份数、且这尊还没到同名上限**的。
        //
        // `free_copies` 而不是 `owned`：同名的三份可能已经全穿出去了，
        // 那件仍然"已拥有"，但给不出第二份。
        // `worn_by < stack_limit` 而不是 `wearer.is_none()`：同名上限为 1 的件
        // 穿上一件后就该跳过，上限为 3 的件则要允许同一尊再穿两次。
        let next = pool
            .entries()
            .iter()
            .position(|e| e.free_copies() > 0 && e.worn_by(god_id) < e.cfg.stack_limit);
        let Some(index) = next else {
            // 没有可穿的了。给一句能指导下一步的话——按键静默失效
            // 在玩家那里与"坏了"没有区别。
            let worn_here = pool.worn_on(god_id).len();
            if worn_here >= usize::from(slots.per_god) {
                toast.show(format!(
                    "{god_name} 已穿满 {} 槽（Shift+G 卸下）",
                    slots.per_god
                ));
            } else {
                toast.show("手里没有空闲装备：先在整备页按 F 用基础件铸一件");
            }
            return;
        };
        let name = pool.entries()[index].cfg.name.clone();
        match pool.equip(index, god_id, &roster, slots) {
            Ok(Fit::Native) => toast.show(format!("{god_name} 穿上 {name}（适配）")),
            Ok(Fit::OffProto) => {
                let want = pool.entries()[index].cfg.target_proto.name();
                toast.show(format!("{god_name} 穿上 {name}（本是{want}件，收益打折）"))
            }
            Err(err) => toast.show(err.message()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::Color;
    use tog_config::combat::ProtoKeyCfg;

    use crate::board::GodEntry;

    fn slots(per_god: u8) -> GearSlotsCfg {
        GearSlotsCfg {
            per_god,
            mixed_allowed: true,
            removable: true,
            forge_irreversible: true,
        }
    }

    /// 用真实配置构造池子——装备数值是配置的属性，夹具另写一份等于测了个假系统。
    ///
    /// **夹具里 20 件全部标为已拥有**。这是刻意的：下面这些测的是
    /// "穿上之后对不对"（上限、同名、白值、触发器），而"装备从哪来"
    /// 由 `forge::tests` 负责。让每个穿戴测试都先走一遍掉落，
    /// 只会让它们因为掉落规则变化而一起红——那是两条不同的失败。
    ///
    /// `未拥有的装备穿不上` 单独测拥有这一位的语义。
    fn pool() -> GearPool {
        let d = crate::data::GameData::load().expect("配置可加载");
        let mut p = GearPool::from_config(&d.config);
        let n = p.entries().len();
        for i in 0..n {
            p.grant(i, 1, &d.config.equipment.tiers);
        }
        p
    }

    fn god(id: u32, proto: ProtoKeyCfg) -> GodEntry {
        GodEntry {
            id,
            name: format!("神{id}"),
            pantheon: crate::board::PantheonView {
                id: "Metal".to_string(),
                name: "儒".to_string(),
                color: Color::WHITE,
                is_neutral: false,
            },
            proto,
            level: 1,
            merges: 0,
            awake: false,
            rank: 1,
            art: tog_core::Art::Cleave,
            row: 0,
            col: u8::try_from(id).unwrap_or(0),
            is_core: false,
        }
    }

    fn roster(protos: &[ProtoKeyCfg]) -> Roster {
        let mut r = Roster::empty(protos.len());
        for (i, &p) in protos.iter().enumerate() {
            r.deploy(god(u32::try_from(i).unwrap_or(0) + 1, p));
        }
        r
    }

    /// 找一件目标原型是 `proto` 的装备。
    fn gear_for(p: &GearPool, proto: ProtoKeyCfg) -> usize {
        p.entries()
            .iter()
            .position(|e| e.cfg.target_proto == proto)
            .expect("配置里必然有这个原型的装备")
    }

    /// 每神三槽是真上限。
    ///
    /// 2026-12-04：全队上限（`per_team`）退役，只剩这一层。
    /// 原来这里还断言"换一尊神也穿不上（全队满）"，那条随 `per_team` 一起删了——
    /// 现在换一尊神就是穿得上，这正是"每个英雄三张"的字面意思。
    #[test]
    fn 每神三槽是真上限() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
        let s = slots(3);
        let id = r.gods[0].id;
        for _ in 0..3 {
            let i = p
                .entries()
                .iter()
                .position(|e| e.free_copies() > 0)
                .unwrap();
            p.equip(i, id, &r, &s).expect("前三件应当穿得上");
        }
        let i = p
            .entries()
            .iter()
            .position(|e| e.free_copies() > 0)
            .unwrap();
        assert_eq!(p.equip(i, id, &r, &s), Err(EquipError::GodFull(3)));
        // 换一尊神就穿得上：每人三槽，别人还有三槽。
        let other = r.gods[1].id;
        p.equip(i, other, &r, &s).expect("另一尊还有空槽");
        assert_eq!(p.total_worn(), 4);
    }

    /// 一份只能给一个人。同名的第二份要另外 grant（见叠加那条）。
    ///
    /// 这条由 `free_copies` 保证，但结构保证的东西也要有断言——
    /// 否则改天有人把 `wearers` 换成计数却忘了减，没人知道。
    #[test]
    fn 一份装备只有一个主人() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        p.equip(w, r.gods[0].id, &r, &s).expect("第一次穿得上");
        let name = p.entries()[w].cfg.name.clone();
        assert_eq!(
            p.equip(w, r.gods[1].id, &r, &s),
            Err(EquipError::AllWorn(name, 1)),
            "唯一件没有第二份可给"
        );
        assert_eq!(p.worn_on(r.gods[1].id).len(), 0, "失败时不能留下痕迹");
    }

    #[test]
    fn 卸下来还能再穿给别人() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        p.equip(w, r.gods[0].id, &r, &s).unwrap();
        assert!(p.unequip(w, r.gods[0].id));
        assert_eq!(p.total_worn(), 0);
        p.equip(w, r.gods[1].id, &r, &s).expect("卸下后应当能换人");
        assert_eq!(p.worn_on(r.gods[1].id), vec![w]);
    }

    /// 拖拽转移的顺序：**必须先卸后穿**。
    ///
    /// 这条钉的是 `gear_ui::gear_drag_end` 的实现前提。装备只有一份、
    /// 正穿在 A 身上时，直接 `equip` 给 B 会报 `AllWorn`——`equip` 看不见
    /// "这其实是同一个主人要搬家"。所以转移必须两步走。
    ///
    /// 改天有人图省事写成"直接 equip 到目标"，游戏里的症状是"拖不过去"，
    /// 而这条测试会立刻红。
    #[test]
    fn 转移必须先卸后穿() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        let (a, b) = (r.gods[0].id, r.gods[1].id);
        p.equip(w, a, &r, &s).expect("A 先穿上");

        let name = p.entries()[w].cfg.name.clone();
        let copies = p.entries()[w].copies;
        assert_eq!(
            p.equip(w, b, &r, &s),
            Err(EquipError::AllWorn(name, copies)),
            "只有一份且已穿走时，直接换人必须失败"
        );
        assert_eq!(p.worn_on(b).len(), 0, "失败不能给 B 留下痕迹");

        assert!(p.unequip(w, a));
        assert!(p.equip(w, b, &r, &s).is_ok(), "先卸后穿才是转移");
        assert_eq!(p.worn_on(a).len(), 0);
        assert_eq!(p.worn_on(b), vec![w]);
    }

    /// 拆下来 = 变成一张**装备牌**，不是"回库存待分配"。
    ///
    /// 2026-12-07 改的口径：玩家要的是"拆下来回到手牌，再拖给别人"。
    /// 这条钉住三件事同时发生——手上多一张牌、身上少一件、库存少一份。
    #[test]
    fn 拆下装备变成手牌() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let tiers = &d.config.equipment.tiers;
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        let a = r.gods[0].id;
        p.equip(w, a, &r, &s).expect("先穿上");

        let mut hand = crate::cards::Hand {
            slots: vec![None; 2],
        };
        let tier = crate::gear_ui::return_worn_to_hand(&mut p, &mut hand, w, a, tiers)
            .expect("手牌有空位就能拆");

        assert_eq!(tier, 1, "T1 的件拆下来还是 T1");
        assert_eq!(p.worn_on(a).len(), 0, "身上不该还穿着");
        assert_eq!(p.entries()[w].copies, 0, "这一份离开了库存");
        assert_eq!(hand.len(), 1, "手牌里多了一张");
        let Some(crate::cards::HandCard::Gear(card)) = hand.cards().next() else {
            panic!("拆下来的必须是一张装备牌");
        };
        assert_eq!(card.idx, w, "牌要指向同一件装备");
        assert_eq!(card.tier, tier, "阶位要跟着牌走");
    }

    /// 拆下来的那张牌再穿上，**库存不多出一份**。
    ///
    /// `cards::resolve_equip_requests` 穿牌时会 `grant` 一份——所以拆卸那一侧
    /// 必须先把这份从库里撤走。两侧口径不一致的症状是"同名上限莫名变成 2"，
    /// 而它在界面上只表现为"某天能穿两件了"。
    #[test]
    fn 拆下的牌再穿上不多出一份() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let tiers = &d.config.equipment.tiers;
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        let (a, b) = (r.gods[0].id, r.gods[1].id);
        p.equip(w, a, &r, &s).expect("先穿上");
        let mut hand = crate::cards::Hand {
            slots: vec![None; 2],
        };
        let tier = crate::gear_ui::return_worn_to_hand(&mut p, &mut hand, w, a, tiers).unwrap();
        assert_eq!(p.entries()[w].copies, 0);

        // 穿回去：与 `resolve_equip_requests` 同两步（先 grant，再 equip）。
        assert!(p.grant(w, tier, tiers));
        p.equip(w, b, &r, &s).expect("这一份应当穿得上");
        assert_eq!(p.entries()[w].copies, 1, "来回一趟仍然只有一份");
        assert_eq!(p.total_worn(), 1);
        assert_eq!(p.worn_on(b), vec![w]);
    }

    /// 手牌满时**拒绝拆卸**，而且什么都不改。
    ///
    /// 顺序反了（先 `unequip` 再发现放不下）就等于玩家点一下双击，
    /// 装备凭空消失——这是最难被原谅的一类 bug。
    #[test]
    fn 手牌满时拆不下来且装备还在身上() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let tiers = &d.config.equipment.tiers;
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        let a = r.gods[0].id;
        p.equip(w, a, &r, &s).expect("先穿上");

        let mut hand = crate::cards::Hand {
            slots: vec![Some(crate::cards::HandCard::Trick); 2],
        };
        assert_eq!(
            crate::gear_ui::return_worn_to_hand(&mut p, &mut hand, w, a, tiers),
            Err(crate::gear_ui::ReturnErr::HandFull(2))
        );
        assert_eq!(p.worn_on(a), vec![w], "拒绝时不能把装备摘下来");
        assert_eq!(p.entries()[w].copies, 1, "库存也不能少一份");
    }

    /// 撤回只动**指定那一尊**的份，不碰别人身上的同名件。
    ///
    /// `revoke` 会 `wearers.pop()`（它是退款路径，一份没到手的装备不该还被穿着）。
    /// 拆卸若图省事复用 `revoke`，三尊各穿一件同名装备时，会静默摘掉最后一个人。
    #[test]
    fn 撤回不动别人身上的同名份() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let tiers = &d.config.equipment.tiers;
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank, ProtoKeyCfg::Mage]);
        let s = slots(3);
        // 找一件可叠三份的：撤一份之后另外两份必须还在。
        let w = p
            .entries()
            .iter()
            .position(|e| e.cfg.stack_limit >= 3)
            .expect("配置里必然有可叠三份的装备");
        let (a, b, c) = (r.gods[0].id, r.gods[1].id, r.gods[2].id);
        for id in [a, b, c] {
            p.grant(w, 1, tiers);
            p.equip(w, id, &r, &s).expect("三尊各穿一件");
        }
        assert_eq!(p.total_worn(), 3);

        let mut hand = crate::cards::Hand {
            slots: vec![None; 2],
        };
        crate::gear_ui::return_worn_to_hand(&mut p, &mut hand, w, a, tiers).expect("拆得下来");
        assert_eq!(p.worn_on(a).len(), 0, "拆的那一尊不再穿");
        assert_eq!(p.worn_on(b).len(), 1, "B 身上的那一份必须还在");
        assert_eq!(p.worn_on(c).len(), 1, "C 身上的那一份必须还在");
        assert_eq!(p.total_worn(), 2);
        assert_eq!(p.entries()[w].copies, 2, "库存撤走一份，剩两份");
    }

    /// 每神上限独立生效：`per_god = 1` 时，第二件穿给同一尊必须报"该神满"。
    #[test]
    fn 每神上限独立生效() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(1);
        let id = r.gods[0].id;
        let a = p
            .entries()
            .iter()
            .position(|e| e.free_copies() > 0)
            .unwrap();
        p.equip(a, id, &r, &s).unwrap();
        let b = p
            .entries()
            .iter()
            .position(|e| e.free_copies() > 0)
            .unwrap();
        assert_eq!(p.equip(b, id, &r, &s), Err(EquipError::GodFull(1)));
    }

    /// 同名上限 1：唯一件连"再有一份"都做不到。
    ///
    /// 两条判据分别挡在两处：`grant` 挡"再铸一份"，`equip` 挡"再穿一次"。
    /// 少任何一条，唯一件都会在某条路径上被叠成两件。
    #[test]
    fn 同名上限为1时穿不上第二件() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        let limit = p.entries()[w].cfg.stack_limit;
        assert_eq!(limit, 1, "战士输出件应当是唯一件");
        assert!(
            !p.grant(w, 1, &d.config.equipment.tiers),
            "唯一件不能再铸出第二份"
        );
        let id = r.gods[0].id;
        p.equip(w, id, &r, &s).expect("第一件穿得上");
        let name = p.entries()[w].cfg.name.clone();
        assert_eq!(
            p.equip(w, id, &r, &s),
            Err(EquipError::SameName(name, 1)),
            "唯一件穿第二次必须被同名上限挡住"
        );
    }

    /// 同名上限 3：同一尊能叠三件，白值也叠三倍。
    ///
    /// 白值那条是这条测试的重点：`worn_on` 若在展开时去重，
    /// "能叠三件"就只剩卡面文案——装备穿上了，属性一分不涨。
    #[test]
    fn 同名三件能叠在同一尊身上() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let mut p = GearPool::from_config(&d.config);
        let w = p
            .entries()
            .iter()
            .position(|e| e.cfg.stack_limit >= 3)
            .expect("配置里应有可叠三件的生存/功能件");
        for n in 0..3 {
            assert!(
                p.grant(w, 1, &d.config.equipment.tiers),
                "第 {} 份应当能到手",
                n + 1
            );
        }
        assert!(
            !p.grant(w, 1, &d.config.equipment.tiers),
            "第四份越过 stack_limit，必须被拒"
        );
        let r = roster(&[ProtoKeyCfg::Tank]);
        let s = slots(3);
        let id = r.gods[0].id;
        for _ in 0..3 {
            p.equip(w, id, &r, &s).expect("三份都该叠得上");
        }
        assert_eq!(p.worn_on(id), vec![w, w, w], "同一件出现三次");
        let name = p.entries()[w].cfg.name.clone();
        assert_eq!(
            p.equip(w, id, &r, &s),
            Err(EquipError::SameName(name, 3)),
            "叠满三件后，第四件同时撞同名上限与槽上限——报更具体的那条"
        );
        let base = p.entries()[w].white.len();
        assert_eq!(
            p.white_for_god(id).len(),
            base * 3,
            "三份同名的白值都该累加进同一尊"
        );
    }

    /// **物理件穿给法师，法强一分不涨。**
    ///
    /// 这是这一层最容易写错的一处：如果条件按穿戴者的腿定价，
    /// "每 4 击 ×2.25" 会折成 `Mag +31%`，于是破军变成法师的毕业装——
    /// 而它的白值 `Atk +35%` 在法师身上其实一分不值。
    #[test]
    fn 物理件给法师不涨法强() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Mage]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        p.equip(w, r.gods[0].id, &r, &s)
            .expect("规则上允许，只是弱");
        let st = p.white_for_god(r.gods[0].id);
        assert!(
            st.iter().all(|m| m.stat != tog_core::gear::GearStat::Mag),
            "物理件的任何一条都不该折成法强，实际 {st:?}"
        );
        // 而生命那一半照常生效——它不是"废装备"，只是给错了人
        assert!(
            st.iter()
                .any(|m| m.stat == tog_core::gear::GearStat::Hp && m.pct > 0.0),
            "生命白值应当仍然生效"
        );
    }

    /// 三件的百分比走加法池，不是逐件相乘。改回乘性这条会从 ×2.05 变 ×2.46。
    #[test]
    fn 三件的同属性百分比相加() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let id = r.gods[0].id;
        for _ in 0..3 {
            let i = p
                .entries()
                .iter()
                .position(|e| e.free_copies() > 0)
                .unwrap();
            p.equip(i, id, &r, &s).unwrap();
        }
        let st = p.white_for_god(id);
        let hp: f32 = st
            .iter()
            .filter(|m| m.stat == tog_core::gear::GearStat::Hp)
            .map(|m| m.pct)
            .sum();
        let base = tog_core::combat::Stats {
            atk: 0.0,
            mag: 0.0,
            max_hp: 1000.0,
            def: 0.0,
            res: 0.0,
            atk_speed: 0.0,
            crit_rate: 0.0,
            crit_dmg: 0.0,
            pen: 0.0,
        };
        let got = tog_core::gear::apply_standing(base, &st);
        assert!(
            (got.max_hp - 1000.0 * (1.0 + hp)).abs() < 0.01,
            "应当是 1000×(1+{hp}) = {}，实际 {}",
            1000.0 * (1.0 + hp),
            got.max_hp
        );
        assert!(hp.gt(&0.0), "三件总有生命白值，否则这条测了个空");
    }

    #[test]
    fn 条件触发器随装备一起进来() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        p.equip(w, r.gods[0].id, &r, &s).unwrap();
        assert!(
            !p.triggers_for_god(r.gods[0].id).is_empty(),
            "战士件的核心是条件，触发器没跟着进来等于只穿了一半"
        );
        assert!(p.triggers_for_god(r.gods[0].id).len() <= 2, "单件最多两条");
    }

    /// 适配度只影响文案，不影响数值——但文案要说对。
    #[test]
    fn 适配度按目标原型判定() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior, ProtoKeyCfg::Mage]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        assert_eq!(p.equip(w, r.gods[0].id, &r, &s), Ok(Fit::Native));
        assert!(p.unequip(w, r.gods[0].id));
        assert_eq!(p.equip(w, r.gods[1].id, &r, &s), Ok(Fit::OffProto));
    }

    #[test]
    fn 不存在的装备与神都有话说() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        assert_eq!(
            p.equip(999, r.gods[0].id, &r, &s),
            Err(EquipError::NoSuchGear)
        );
        assert_eq!(p.equip(0, 999, &r, &s), Err(EquipError::NoSuchGod));
        assert!(!p.unequip(999, r.gods[0].id), "越界卸载不报错，只说没卸成");
    }

    /// **`n` 是全队件数，不是每神件数**：四尊阵容也只穿三件，且一人一件。
    ///
    /// 这条钉的是 2026-12-03 对账查出的第三处口径差：`TOG_AUTO_EQUIP=n`
    /// 的 `n` 是全队件数（`docs/04 §3.12` 的"20 选 3"），
    /// 而量具曾经按"每神 n 件"分配——四尊就是四件，一个游戏里不存在的状态。
    /// 若哪天有人把 `auto_equip` 改回"逐神发 n 件"，这里立刻红。
    ///
    /// 注意它钉的是**旋钮语义**，不是上限规则。2026-12-04 全队上限（`per_team`）
    /// 退役之后，"谁能穿几件"只剩 `per_god: 3` 一条；这条断言之所以还留着，
    /// 是因为 `n` 一旦被读成"每神 n 件"，`TOG_AUTO_EQUIP=3` 就会变成
    /// "三尊各三件"——那是另一个游戏。
    #[test]
    fn 自动装备按全队件数封顶() {
        let mut p = pool();
        let r = roster(&[
            ProtoKeyCfg::Warrior,
            ProtoKeyCfg::Tank,
            ProtoKeyCfg::Mage,
            ProtoKeyCfg::Support,
        ]);
        let s = slots(3);
        assert_eq!(p.auto_equip(&r, &s, 3), 3, "四尊也只穿三件");
        assert_eq!(p.total_worn(), 3);
        for g in &r.gods {
            assert!(
                p.worn_on(g.id).len() <= 1,
                "{} 不该拿到第二件：三件要分给三个人",
                g.name
            );
        }
        assert_eq!(p.auto_equip(&r, &s, 3), 0, "已经满了就不再动");
    }

    /// 阵容是边长边补的：`auto_equip` 必须能重复调用，且只补差额。
    ///
    /// 原实现挂在 `Startup`——那时阵容是空的，于是它整局都在日志里说
    /// "自动穿上 0 件"，而实机全程裸装。这条测的就是"随阵容增长补齐"。
    ///
    /// 夹具用 `per_god: 1`：默认的 `per_god: 3` 允许**一尊神穿满全队三件**
    /// （这是合法配置，不是 bug），那样"补齐"就测不出来了——
    /// 一条断言必须先让规则在样本上真的会生效。
    #[test]
    fn 自动装备随阵容增长补齐() {
        let mut p = pool();
        let s = slots(1);
        let mut r = Roster::empty(4);
        r.deploy(god(1, ProtoKeyCfg::Warrior)).expect("站得下");
        assert_eq!(p.auto_equip(&r, &s, 3), 1, "只有一尊，而它只有 1 个槽");

        r.deploy(god(2, ProtoKeyCfg::Tank)).expect("站得下");
        r.deploy(god(3, ProtoKeyCfg::Mage)).expect("站得下");
        assert_eq!(p.auto_equip(&r, &s, 3), 2, "补到全队三件");
        assert_eq!(p.total_worn(), 3);
    }

    /// **引擎只用白值，条件由触发器真兑现。**
    ///
    /// 两样都吃会重复计算：一件带"每 3 击 ×1.6"的装备，属性里已经按期望值
    /// 抬了攻击，战斗里又真的多打那一下。这条钉住 `white_for_god` 的入口
    /// 是 `base_pool` 而不是 `standing_pool`。
    #[test]
    fn 白值不含条件折算() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        let cfg = p.entries()[w].cfg.clone();
        p.equip(w, r.gods[0].id, &r, &s).expect("穿得上");

        let white = p.white_for_god(r.gods[0].id);
        let base = cfg.base_pool().expect("白值恒可定价");
        assert_eq!(white.len(), base.len(), "引擎侧不该多出条件那几条");
        let data = crate::data::GameData::load().expect("配置可加载");
        let proto = data
            .config
            .combat
            .prototype(cfg.target_proto)
            .expect("原型存在");
        let priced = cfg
            .standing_pool(proto.damage.to_kind())
            .expect("check_equipment 已验可定价");
        assert!(
            priced.len() > white.len(),
            "这件装备带条件，定价池应当比白值池长"
        );
        assert!(
            !p.triggers_for_god(r.gods[0].id).is_empty(),
            "条件必须留在触发器上，否则它从'吃两遍'变成'一遍都不吃'"
        );
    }

    /// 重开一局必须把"铸出来了什么、升到几阶"一起清掉。
    ///
    /// # 这条防的是"第二局比第一局强"
    ///
    /// 只把手上的装备卸下来（清 `wearer`）、不清 `owned` / `tier` 的症状极其隐蔽：
    /// 第二局开局库存里躺着一件 T3 破军，玩家一按 `G` 就能穿，
    /// 而面板上"淬炼石 0、已铸 0 件"看起来完全正常。
    ///
    /// 后果不是"第二局简单 5%"，是 `docs/22` 的整张第一局表作废——
    /// 那张表每一个数都建立在"起手一件基础件、零淬炼石"上。
    #[test]
    fn 重开把库存和阶位一起清掉() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let tiers = &d.config.equipment.tiers;
        let mut p = pool();
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        p.equip(w, r.gods[0].id, &r, &s).expect("能穿上");
        let t1_white = p.entries()[w].white.clone();
        p.raise_tier(w, d.config.equipment.max_tier(), tiers)
            .expect("T1 能升");
        assert_ne!(
            p.entries()[w].white,
            t1_white,
            "升阶必须改白值缓存——否则下面\"重开回到 T1\"就成了一条空断言"
        );

        let off = p.reset_run(tiers);
        assert_eq!(off, 1, "重开要报出卸下了几件");
        assert_eq!(p.total_worn(), 0);
        assert_eq!(p.owned_count(), 0, "重开后一件都不该还留在库存里");
        assert_eq!(p.entries()[w].tier, 1, "阶位要回到 T1");
        assert_eq!(
            p.entries()[w].white,
            t1_white,
            "白值缓存要跟着阶位一起退回 T1，否则面板写 T1、打起来是 T2"
        );
        assert_eq!(
            p.entries()[w].white,
            p.entries()[w].cfg.base_pool().unwrap_or_default(),
            "T1 的白值就是配置原值"
        );
    }

    /// 没铸出来的装备穿不上。
    ///
    /// # 这条是"零入口"的护栏
    ///
    /// `from_config` 把 20 件全塞进库存的那一版里，这个状态根本不存在——
    /// 玩家开局就能穿三件，于是掉落、铸造、精英房全都没有存在的必要。
    /// 现在库存是空的，`equip` 必须给出"还没铸出来"而不是"穿上了"。
    #[test]
    fn 未拥有的装备穿不上() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let mut p = GearPool::from_config(&d.config);
        assert_eq!(p.owned_count(), 0, "开局一件都不该有");
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        let name = p.entries()[w].cfg.name.clone();
        assert_eq!(
            p.equip(w, r.gods[0].id, &r, &s),
            Err(EquipError::NotOwned(name)),
            "没铸出来的装备要说清楚是没铸，不是不存在"
        );
        assert_eq!(p.total_worn(), 0, "失败不能留下痕迹");
    }

    /// 铸造产出是 T1，且 T1 的白值就是配置白值（阶位表 T1 的倍数都是 1.0）。
    ///
    /// 若 `derive` 漏了乘 `stat_mult`，T1 恰好还是对的——所以这条只能证明
    /// "T1 没被多乘一次"。真正的缩放验证在下面那条升阶的测试里。
    #[test]
    // 中文测试名是本仓约定（见 `docs/20` 的测试命名一节），而 `T1` 里的
    // 大写字母会触发 `non_snake_case`。改名成 `_t1` 会让这条测试的名字
    // 不再与它测的东西（T1 阶位）字面一致，所以按约定放行。
    #[allow(non_snake_case)]
    fn 铸造产出是未放大的_T1() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let mut p = GearPool::from_config(&d.config);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        assert!(p.grant(w, 1, &d.config.equipment.tiers));
        assert!(p.entries()[w].owned());
        assert_eq!(p.entries()[w].copies, 1);
        assert_eq!(p.entries()[w].tier, 1);
        let base = p.entries()[w].cfg.base_pool().expect("白值恒可定价");
        let got = &p.entries()[w].white;
        assert_eq!(got.len(), base.len());
        for (a, b) in got.iter().zip(base.iter()) {
            assert!(
                (a.pct - b.pct).abs() < 1e-6,
                "T1 不该放大白值：{:?} vs {:?}",
                a,
                b
            );
        }
    }

    /// 升阶后白值与触发器**同时**变强。
    ///
    /// # 为什么两样都要断言
    ///
    /// `derive` 里白值走 `stat_mult`、触发器走 `effect_mult`，
    /// 只乘其中一个是最容易发生的半成品：白值涨了而条件不动，
    /// 玩家会看到"攻击变高了，但那一下好像没变多"——
    /// 而 `equipment.ron` 的 `effect_mult` 那一列就变成了装饰。
    #[test]
    fn 升阶同时放大白值与触发器() {
        let d = crate::data::GameData::load().expect("配置可加载");
        let mut p = GearPool::from_config(&d.config);
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let w = gear_for(&p, ProtoKeyCfg::Warrior);
        p.grant(w, 1, &d.config.equipment.tiers);
        p.equip(w, r.gods[0].id, &r, &s).expect("穿得上");

        let t1_hp: f32 = p
            .white_for_god(r.gods[0].id)
            .iter()
            .filter(|m| m.stat == tog_core::gear::GearStat::Hp)
            .map(|m| m.pct)
            .sum();
        let t1_hit = p.entries()[w].triggers.first().map(|t| t.burst);

        let max = d.config.equipment.max_tier();
        assert_eq!(
            p.raise_tier(w, max, &d.config.equipment.tiers),
            Some(2),
            "T1 应能升到 T2"
        );

        let t2_hp: f32 = p
            .white_for_god(r.gods[0].id)
            .iter()
            .filter(|m| m.stat == tog_core::gear::GearStat::Hp)
            .map(|m| m.pct)
            .sum();
        assert!(
            t2_hp > t1_hp * 1.2,
            "T2 的白值该按 stat_mult 1.30 涨：{t1_hp:.3} → {t2_hp:.3}"
        );
        assert_ne!(
            p.entries()[w].triggers.first().map(|t| t.burst),
            t1_hit,
            "条件效果该按 effect_mult 1.10 涨，实际没变"
        );

        // 满阶之后升不上去，且返回 None 而不是"成功但没变"。
        assert_eq!(p.raise_tier(w, 2, &d.config.equipment.tiers), None);
    }

    /// 英雄出售/觉醒回手后，穿在他身上的所有份数都要回到库存。
    /// 只脱一份的话，同名可叠三份的装备会永久少一份可用份数。
    #[test]
    fn 离场英雄脱下全部装备() {
        let mut p = pool();
        let r = roster(&[ProtoKeyCfg::Warrior]);
        let s = slots(3);
        let id = r.gods[0].id;
        let free_before: u32 = p.entries().iter().map(|e| u32::from(e.free_copies())).sum();

        // 找两件不同装备，各穿一份，验证按 id 全脱。
        let indices: Vec<usize> = p
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, e)| e.free_copies() > 0)
            .map(|(i, _)| i)
            .take(2)
            .collect();
        assert_eq!(indices.len(), 2, "夹具至少要有两件可穿的装备");
        for &i in &indices {
            p.equip(i, id, &r, &s).expect("穿得上");
        }
        assert_eq!(p.worn_on(id).len(), 2);

        assert_eq!(p.unequip_departed(id), 2);
        assert!(p.worn_on(id).is_empty());
        let free_after: u32 = p.entries().iter().map(|e| u32::from(e.free_copies())).sum();
        assert_eq!(free_after, free_before, "脱下的份数必须回到库存");
    }

    /// 六种材质各有外形；未登记的材质不能变成"隐形装备"。
    #[test]
    fn 六种材质各有外形且未知材质有兜底() {
        for (material, want) in [
            ("meteor", GearShape::Blade),
            ("starsand", GearShape::Tome),
            ("divinewood", GearShape::Armor),
            ("frostiron", GearShape::Shield),
            ("thunder", GearShape::Ring),
            ("moonlight", GearShape::Orb),
        ] {
            assert_eq!(shape_of(material), want, "{material} 的外形不对");
        }
        assert_eq!(
            shape_of("新材质"),
            GearShape::Armor,
            "未登记材质应回落到护甲，而不是什么都不画"
        );
    }

    /// 同名叠三件时，三份实体不能完全重合——重合等于只画了一件。
    #[test]
    fn 同名叠三件的实体位置不重合() {
        for shape in GearShape::ALL {
            let a = gear_transform(shape, 0).translation;
            let b = gear_transform(shape, 2).translation;
            assert!(
                (a - b).length() > 0.1,
                "{shape:?} 的第一份与第三份几乎重合，叠三件看起来仍是一件"
            );
        }
    }
}
