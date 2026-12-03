//! 确定性战斗引擎。
//!
//! # 零随机（docs/02 §1）
//! 这个文件里**不允许出现任何随机数**。暴击改写为计数制：每 N 次攻击必暴击第 N 次。
//! 理由不是洁癖——有随机数，玩家就无法从失败中学习，会把失败归因于运气然后重复同样错误。
//!
//! # 数值从哪来
//! 本文件**不含任何数值常数**（`docs/07 §7` 红线）。减免系数、帧率、超时、碾压参数
//! 全部来自 [`BattleRules`]，由 `crates/tog-config` 从 `config/combat.ron` 与
//! `config/grades.ron` 构造后注入。规则层只负责"怎么算"，不负责"算多少"。
//!
//! # 为什么要有血量维度（docs/12 §6 的结论）
//! 上一版模拟器用 `PV >= need` 的布尔判定，导致胜率对战力是**阶跃函数**：
//! 战力 +2% 能让胜率从 18.6% 跳到 47.5%。这种模型下配平无法插值。
//! 本引擎改为真实推进血量，胜负由"谁先被打空"决定，并保留超时按剩余血量比例判定。

/// 阵营。目前只需区分敌我。
///
/// `serde` 派生只在开 `serde` feature 时出现，服务于对账导出（见 `Cargo.toml`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Side {
    /// 玩家方。
    Player,
    /// 敌方。
    Enemy,
}

impl Side {
    /// 另一方。
    #[must_use]
    pub fn opposite(self) -> Side {
        match self {
            Side::Player => Side::Enemy,
            Side::Enemy => Side::Player,
        }
    }
}

/// 九宫阵位。`row` 0 为前排（承伤最重），`col` 0 为最左。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BoardPos {
    /// 行，0 为最前排。
    pub row: u8,
    /// 列，0 为最左。
    pub col: u8,
}

impl BoardPos {
    /// 构造阵位。
    pub const fn new(row: u8, col: u8) -> Self {
        Self { row, col }
    }
}

/// 伤害类型。决定一次攻击走哪条「攻—防」腿。
///
/// # 为什么它必须存在（2026-12-01）
/// 在此之前 `damage()` 的调用点恒传 `stats.atk` 与 `stats.def`。
/// `mag` 与 `res` 在 `Stats` 里、被 `PowerModel` 等比缩放、被单测断言，
/// 却**没有一行代码在战斗中读它们**——属性表 11 项里有 2 项是装饰。
/// 这比"没写"更危险：配平表会多出两个"以为在起作用"的维度。
///
/// # 为什么不给 `damage()` 加参数
/// `damage()` 现在是纯数值函数（不依赖 `Unit`，可单测、零依赖）。
/// 加一个 `kind` 参数会把它和"谁在打谁"绑起来。分流放在调用点：
/// 由 [`DamageKind::offense`] / [`DamageKind::resistance`] 取出这一对数字，
/// 再交给原来那个函数。**`damage()` 的签名一行不动。**
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DamageKind {
    /// 物理：`atk` 打 `def`。
    #[default]
    Physical,
    /// 法术：`mag` 打 `res`。
    Magical,
}

impl DamageKind {
    /// 攻击方用哪一项当输出基数。
    #[must_use]
    pub fn offense(self, stats: &Stats) -> f32 {
        match self {
            Self::Physical => stats.atk,
            Self::Magical => stats.mag,
        }
    }

    /// 防御方用哪一项当减免基数。
    #[must_use]
    pub fn resistance(self, stats: &Stats) -> f32 {
        match self {
            Self::Physical => stats.def,
            Self::Magical => stats.res,
        }
    }
}

/// 五行。相克关系（金克木 / 木克土 / 土克水 / 水克火 / 火克金）写在这里，
/// 不写进配置：它是五行定义的一部分，不是可调参数。
///
/// 为什么要一个独立枚举而不是复用阵营 id 字符串：相克要参与**每一次伤害结算**，
/// 每帧比较 `&str` 是纯浪费，而且拼错一个字就是静默的"永不克制"。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Element {
    /// 金。
    Metal,
    /// 木。
    Wood,
    /// 水。
    Water,
    /// 火。
    Fire,
    /// 土。
    Earth,
}

impl Element {
    /// 全部五行，顺序固定（相生链顺序）。
    pub const ALL: [Self; 5] = [
        Self::Metal,
        Self::Wood,
        Self::Water,
        Self::Fire,
        Self::Earth,
    ];

    /// 中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Metal => "金",
            Self::Wood => "木",
            Self::Water => "水",
            Self::Fire => "火",
            Self::Earth => "土",
        }
    }

    /// 克谁。金克木、木克土、土克水、水克火、火克金。
    #[must_use]
    pub fn beats(self) -> Self {
        match self {
            Self::Metal => Self::Wood,
            Self::Wood => Self::Earth,
            Self::Earth => Self::Water,
            Self::Water => Self::Fire,
            Self::Fire => Self::Metal,
        }
    }

    /// 被谁克。是 [`Element::beats`] 的反函数——
    /// 单测钉住这条互逆性，否则改一行的克关系会悄悄变成两行。
    #[must_use]
    pub fn beaten_by(self) -> Self {
        match self {
            Self::Metal => Self::Fire,
            Self::Wood => Self::Metal,
            Self::Water => Self::Earth,
            Self::Fire => Self::Water,
            Self::Earth => Self::Wood,
        }
    }
}

/// 相克参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Elements {
    /// 克制方打被克方：`1.15` = +15%。
    pub advantage: f32,
    /// 被克方打克制方：`0.90` = −10%。
    pub disadvantage: f32,
}

/// 五行相克的伤害倍率。
///
/// 任一方没有五行（`None`，例如不带属性的敌人或旧夹具）→ 恒为 1.0。
/// 这条默认值是刻意的：它让"没接五行的局"与迁移前**逐位相同**，
/// 否则每一份历史基线与单测都会因为一个新乘区而漂移，
/// 而漂移的原因会看起来像"数值改了"。
#[must_use]
pub fn element_mult(attacker: Option<Element>, target: Option<Element>, rules: &Elements) -> f32 {
    let (Some(a), Some(t)) = (attacker, target) else {
        return 1.0;
    };
    if a.beats() == t {
        rules.advantage
    } else if t.beats() == a {
        rules.disadvantage
    } else {
        1.0
    }
}

/// 战斗属性。绝对值（已含等级与装备加成），不是基准值。
///
/// 基准值（1 级裸装）在 `config/combat.ron` 的 `base_stats` 里，由数据层读出。
///
/// `atk`/`def` 与 `mag`/`res` 是**两条独立的腿**，各自只在对应
/// [`DamageKind`] 下被读到；一个原型可以合法地只有一条腿（见 `combat.ron` 的
/// `prototypes`：法师的 `atk` 是 0，战士的 `mag` 是 0）。
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Stats {
    /// 物理攻击基数。
    pub atk: f32,
    /// 法术强度基数。
    pub mag: f32,
    /// 生命上限。
    pub max_hp: f32,
    /// 物防。
    pub def: f32,
    /// 抗性。
    pub res: f32,
    /// 行动条填充速率（0.80 = 每 2.08 秒出手一次）。
    pub atk_speed: f32,
    /// 暴击率的百分比值（25.0 表示 25%），只用于换算计数周期。
    pub crit_rate: f32,
    /// 暴击伤害倍率。
    pub crit_dmg: f32,
    /// 穿透比例 0..1。
    pub pen: f32,
}

/// 减免公式参数：`MIT = EDEF/(EDEF+k)`，上限 `cap`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mitigation {
    /// 软上限常数。EDEF 等于它时减免 50%。
    pub k: f32,
    /// 减免率硬上限。没有它，堆防会变成无敌。
    pub cap: f32,
}

/// 神威碾压参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crushing {
    /// 解锁碾压的最低等级（来自 grades.ron 的 Crushing 节点）。
    pub min_level: u16,
    /// 目标等级低于自身该比例时触发（0.5 = 一半）。
    pub level_ratio: f32,
    /// 触发后的伤害倍率。
    pub damage_mult: f32,
}

/// 一场战斗的全部数值参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BattleRules {
    /// 逻辑帧率。
    pub tick_hz: f32,
    /// 超时秒数，超时按剩余血量比例判胜负。
    pub timeout_secs: f32,
    /// 减免公式参数。
    pub mitigation: Mitigation,
    /// 防御/抗性随 PV 的缩放指数（`1.0` = 与生命/攻击同比例，`0.0` = 绝对值）。
    ///
    /// 它不属于 [`Mitigation`]：减免公式本身没变，变的是"防御怎么随战力涨"。
    /// 放在这里是因为它必须与 `mitigation.k` 一起被看见——只调一个会得到
    /// "减伤率看起来变了、其实是因为分母换了"这种查不动的现象。
    /// 取值理由见 [`crate::PowerModel::stats`]。
    pub def_growth: f32,
    /// 五行相克倍率。
    pub elements: Elements,
    /// 碾压参数。
    pub crushing: Crushing,
    /// 是否记录战报。
    ///
    /// 实机开着（玩家要看"为什么输了"）；模拟器关掉——几十万场战斗，
    /// 每次分配一个 `Vec<BattleEvent>` 是纯浪费，且没人读。
    pub capture_log: bool,
}

/// 参数校验错误。配置写错要在加载期炸，不能等到战斗中算出 NaN。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesError {
    /// `tick_hz` 必须为正且有限。
    InvalidTickRate,
    /// `timeout_secs` 必须为正且有限。
    InvalidTimeout,
    /// `k` 必须为正，`cap` 必须在 (0, 1) 内。
    InvalidMitigation,
    /// 碾压倍率必须 > 1，比例必须在 (0, 1) 内。
    InvalidCrushing,
    /// 防御缩放指数必须在 `[0, 1]` 内。
    InvalidDefGrowth,
    /// 相克倍率必须为正；克制方 > 1、被克方 < 1。
    InvalidElements,
}

impl core::fmt::Display for RulesError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidTickRate => write!(f, "tick_hz 必须为正有限值"),
            Self::InvalidTimeout => write!(f, "timeout_secs 必须为正有限值"),
            Self::InvalidMitigation => write!(f, "减免参数非法：要求 k > 0 且 0 < cap < 1"),
            Self::InvalidDefGrowth => write!(
                f,
                "防御缩放指数非法：要求 0 ≤ def_growth ≤ 1（> 1 会让堆防御变成平方增长）"
            ),
            Self::InvalidCrushing => write!(
                f,
                "碾压参数非法：要求 damage_mult > 1 且 0 < level_ratio < 1"
            ),
            Self::InvalidElements => write!(
                f,
                "相克参数非法：要求 advantage > 1 且 0 < disadvantage < 1\
                 （写反了会得到「克制对方反而伤害更低」）"
            ),
        }
    }
}

impl std::error::Error for RulesError {}

impl BattleRules {
    /// 校验参数合法性。
    ///
    /// # Errors
    /// 任一参数越界时返回 [`RulesError`]。
    pub fn validate(&self) -> Result<(), RulesError> {
        if !self.tick_hz.is_finite() || self.tick_hz <= 0.0 {
            return Err(RulesError::InvalidTickRate);
        }
        if !self.timeout_secs.is_finite() || self.timeout_secs <= 0.0 {
            return Err(RulesError::InvalidTimeout);
        }
        let m = self.mitigation;
        if !m.k.is_finite() || m.k <= 0.0 || !(m.cap > 0.0 && m.cap < 1.0) {
            return Err(RulesError::InvalidMitigation);
        }
        // 指数越界不会当场算出 NaN，只会让"总战力守恒"这条性质悄悄不成立——
        // 而守恒被破坏时没有任何一个数字看起来是错的，所以必须加载期挡住。
        if !self.def_growth.is_finite() || !(0.0..=1.0).contains(&self.def_growth) {
            return Err(RulesError::InvalidDefGrowth);
        }
        let c = self.crushing;
        if !c.damage_mult.is_finite()
            || c.damage_mult <= 1.0
            || !(c.level_ratio > 0.0 && c.level_ratio < 1.0)
        {
            return Err(RulesError::InvalidCrushing);
        }
        let e = self.elements;
        if !e.advantage.is_finite()
            || !e.disadvantage.is_finite()
            || e.advantage <= 1.0
            || !(e.disadvantage > 0.0 && e.disadvantage < 1.0)
        {
            return Err(RulesError::InvalidElements);
        }
        Ok(())
    }
}

/// 计数制暴击。`need == 0` 表示永不暴击。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CritCounter {
    /// 每 `need` 次攻击暴击一次。
    pub need: u32,
    /// 已累计的攻击次数。
    pub count: u32,
}

impl CritCounter {
    /// 由暴击率百分比换算周期。`25%` → 每 4 次第 4 次暴击。
    #[must_use]
    pub fn from_rate(rate_pct: f32) -> Self {
        if rate_pct <= 0.0 {
            return Self { need: 0, count: 0 };
        }
        let need = (100.0 / rate_pct).ceil().max(1.0) as u32;
        Self { need, count: 0 }
    }

    /// 记录一次攻击，返回本次是否暴击。
    pub fn register_hit(&mut self) -> bool {
        if self.need == 0 {
            return false;
        }
        self.count += 1;
        if self.count >= self.need {
            self.count = 0;
            true
        } else {
            false
        }
    }

    /// 每波开始重置计数（docs/02 §1）。
    pub fn reset(&mut self) {
        self.count = 0;
    }
}

/// 战斗单位。
#[derive(Debug, Clone)]
pub struct Unit {
    /// 全局唯一 id，战报与 UI 都靠它反查。
    pub id: u32,
    /// 敌我。
    pub side: Side,
    /// 等级，只影响碾压判定与显示；属性已是绝对值。
    pub level: u16,
    /// 属性。
    pub stats: Stats,
    /// 阵位。
    pub pos: BoardPos,
    /// 当前血量。
    pub hp: f32,
    /// 行动条 0..100。
    pub atb: f32,
    /// 暴击计数。
    pub crit: CritCounter,
    /// 这一单位打出的伤害属于哪条腿。
    ///
    /// 由 `config/combat.ron` 的原型给出，不是每场战斗现算的：
    /// 法师的法术弹与战士的劈砍是**单位属性**，不是"这一下想怎么打"。
    /// 默认物理，所以老代码（未设置它）的行为与分流前逐位相同。
    pub dmg_kind: DamageKind,
    /// 五行。`None` = 不带属性（旧夹具、基础向量敌人）。
    ///
    /// 默认 `None` 而不是某一行的原因：相克是一个新乘区，默认必须让它恒为 1.0，
    /// 否则迁移前的每一份基线与单测都会因为"多了一个 ×1.15"而漂移。
    pub element: Option<Element>,
    /// 是否存活。
    pub alive: bool,
    /// 装备运行时状态。默认空，此时所有钩子都是空操作。
    ///
    /// 为什么装备状态挂在 `Unit` 上而不是 `Battle` 上：触发判定读的是
    /// "这个单位第几次出手"，天生属于单位。放在 `Battle` 里就得维护一张
    /// `id → 计数` 的旁表，那张表迟早会和 `units` 的删除/排序不同步。
    pub gear: crate::gear::GearState,
}

impl Unit {
    /// 按等级与属性构造单位。`hp` 初始化为满。
    ///
    /// 伤害类型默认 [`DamageKind::Physical`]——这是"恒等"默认值，
    /// 与 2026-12-01 分流之前的行为完全一致。
    #[must_use]
    pub fn new(id: u32, side: Side, level: u16, stats: Stats, pos: BoardPos) -> Self {
        let hp = stats.max_hp;
        Self {
            id,
            side,
            level,
            stats,
            pos,
            hp,
            atb: 0.0,
            crit: CritCounter::from_rate(stats.crit_rate),
            dmg_kind: DamageKind::Physical,
            element: None,
            alive: true,
            gear: crate::gear::GearState::default(),
        }
    }

    /// 挂上装备触发器。链式调用，理由与 [`Unit::with_damage_kind`] 相同。
    #[must_use]
    pub fn with_gear(mut self, triggers: Vec<crate::gear::GearTrigger>) -> Self {
        self.gear = crate::gear::GearState::new(triggers);
        self
    }

    /// 应用一组触发结果：回血、永久加属性。
    ///
    /// 乘数与免伤**不在这里处理**——它们由 `step()` 在正确的时机取走
    /// （见 [`crate::gear::GearState::take_hit_mult`] / `take_dodge`）。
    fn apply_procs(&mut self, procs: &[crate::gear::Proc]) {
        use crate::gear::Burst;
        if !self.alive {
            // 死者不因装备回血复活：装备是"活着才生效"的东西，
            // 否则「免死一次」和「死了回满」会变成同一件事。
            return;
        }
        for p in procs {
            match p.burst {
                Burst::HitMult(_) | Burst::Dodge => {}
                Burst::HealSelf(pct) => {
                    self.hp = (self.hp + self.stats.max_hp * pct).min(self.stats.max_hp);
                }
                Burst::Gain { stat, value } => {
                    self.stats = stat.add_flat(self.stats, value);
                    // 加生命上限同时加等量当前血：否则"上限涨了但血没涨"
                    // 会让「击杀后 +200 生命」在残血时毫无手感。
                    if stat == crate::gear::GearStat::Hp {
                        self.hp += value;
                    }
                }
            }
        }
    }

    /// 指定伤害类型。链式调用，不改 `new` 的参数个数——
    /// `new` 一旦多一个参数，所有夹具与调用点都要跟着改一遍。
    #[must_use]
    pub fn with_damage_kind(mut self, kind: DamageKind) -> Self {
        self.dmg_kind = kind;
        self
    }

    /// 指定五行。链式调用，理由与 [`Unit::with_damage_kind`] 相同。
    ///
    /// 参数是 `Option<Element>` 而非 `Element`：**"没有五行"是一个合法值**，
    /// 不是缺失。若签名要求 `Element`，调用方就得在拿不到时编一个
    /// （通常是"回落到第一行"），而那会让相克在数据没配好的地方
    /// 悄悄生效——错的方向还是随机的。
    #[must_use]
    pub fn with_element(mut self, element: Option<Element>) -> Self {
        self.element = element;
        self
    }

    /// 是否触发「神威碾压」：自身已达解锁等级，且目标等级低于自身规定比例。
    #[must_use]
    pub fn crushes(&self, target: &Unit, crushing: &Crushing) -> bool {
        self.level >= crushing.min_level
            && f32::from(target.level) < f32::from(self.level) * crushing.level_ratio
    }
}

/// 有效减免率。先算穿透，再套 `DEF/(DEF+k)`，最后封顶。
#[must_use]
pub fn mitigation(def: f32, pen: f32, rules: &BattleRules) -> f32 {
    let effective_def = (def * (1.0 - pen.clamp(0.0, 1.0))).max(0.0);
    (effective_def / (effective_def + rules.mitigation.k)).min(rules.mitigation.cap)
}

/// 单次伤害（docs/02 §4.1）。纯函数，无状态。
///
/// `supp` 是神威碾压等外部增伤系数，平时传 1.0。
#[must_use]
pub fn damage(
    atk: f32,
    target_def: f32,
    pen: f32,
    crit_mult: f32,
    skill_mult: f32,
    supp: f32,
    rules: &BattleRules,
) -> f32 {
    let mit = mitigation(target_def, pen, rules);
    (atk * (1.0 - mit) * crit_mult * skill_mult * supp).max(0.0)
}

/// 一条战报记录。战报的存在意义是「让失败可归因」（docs/08 P2 验收线）。
#[derive(Debug, Clone, PartialEq)]
pub enum BattleEvent {
    /// 一次攻击。
    Attack {
        /// 逻辑帧号。
        tick: u32,
        /// 攻击者 id。
        attacker: u32,
        /// 目标 id。
        target: u32,
        /// 伤害值。
        damage: f32,
        /// 是否暴击。
        crit: bool,
        /// 是否触发碾压。
        crushed: bool,
        /// 目标剩余血量。
        target_hp_left: f32,
    },
    /// 一次死亡。
    Death {
        /// 逻辑帧号。
        tick: u32,
        /// 死亡单位 id。
        unit: u32,
        /// 所属阵营。
        side: Side,
    },
    /// 超时结算。
    Timeout {
        /// 胜方，`None` 为平局。
        winner: Option<Side>,
        /// 玩家剩余血量比例。
        player_hp_ratio: f32,
        /// 敌方剩余血量比例。
        enemy_hp_ratio: f32,
    },
}

/// 战斗结束原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BattleResult {
    /// 一方全灭。
    Annihilation(Side),
    /// 超时，按剩余血量比例判定；比例相同为平局。
    Timeout(Option<Side>),
}

/// 确定性战斗状态机。
pub struct Battle {
    /// 全部单位，已按阵位排序。
    pub units: Vec<Unit>,
    /// 已推进的逻辑帧数。
    pub tick: u32,
    /// 已推进的累计秒数。
    ///
    /// 不能再用 `tick / tick_hz` 反推：模拟器会用更粗的 dt 跑（2Hz），
    /// 那时"帧数"与"秒数"就不再是同一个东西，反过来会让 45 秒超时永远不触发。
    pub elapsed: f32,
    /// 战报。
    pub log: Vec<BattleEvent>,
    /// 结果，`None` 表示未结束。
    pub result: Option<BattleResult>,
    rules: BattleRules,
}

impl Battle {
    /// 构造战斗。单位会按 (行, 列, 阵营, id) 排序，保证 ATB 同值时出手顺序确定。
    ///
    /// # Panics
    /// 调试构建下若 `rules` 非法会 panic；正式构建由数据层在加载期校验。
    #[must_use]
    pub fn new(mut units: Vec<Unit>, rules: BattleRules) -> Self {
        debug_assert!(
            rules.validate().is_ok(),
            "BattleRules 非法：{:?}",
            rules.validate()
        );
        units.sort_by_key(|u| (u.pos.row, u.pos.col, u.side == Side::Enemy, u.id));
        Self {
            units,
            tick: 0,
            elapsed: 0.0,
            log: Vec::new(),
            result: None,
            rules,
        }
    }

    /// 本场战斗使用的参数。
    #[must_use]
    pub fn rules(&self) -> &BattleRules {
        &self.rules
    }

    /// 某方存活单位的当前血量总和。
    #[must_use]
    pub fn hp_sum(&self, side: Side) -> f32 {
        self.units
            .iter()
            .filter(|u| u.side == side && u.alive)
            .map(|u| u.hp.max(0.0))
            .sum()
    }

    /// 某方初始血量总和。
    #[must_use]
    pub fn max_hp_sum(&self, side: Side) -> f32 {
        self.units
            .iter()
            .filter(|u| u.side == side)
            .map(|u| u.stats.max_hp)
            .sum()
    }

    /// 某方存活单位数。
    #[must_use]
    pub fn alive_count(&self, side: Side) -> usize {
        self.units
            .iter()
            .filter(|u| u.side == side && u.alive)
            .count()
    }

    /// 按 id 查单位。战报里记的是 id，UI 与测试都通过它反查。
    #[must_use]
    pub fn index_of(&self, id: u32) -> Option<usize> {
        self.units.iter().position(|u| u.id == id)
    }

    /// 目标选择（docs/02 §6）。完全确定，无随机。
    ///
    /// 规则：优先同列最前排；同列无人则取列距最近的列，再取该列最前排。
    #[must_use]
    pub fn pick_target(&self, attacker: &Unit) -> Option<usize> {
        let enemy = attacker.side.opposite();

        let candidate = |idx: usize, col: u8| {
            let u = &self.units[idx];
            u.side == enemy && u.alive && u.pos.col == col
        };

        // 先看同列：取 row 最小（最前）者
        let same_col: Option<usize> = (0..self.units.len())
            .filter(|&i| candidate(i, attacker.pos.col))
            .min_by_key(|&i| (self.units[i].pos.row, self.units[i].id));

        if same_col.is_some() {
            return same_col;
        }

        // 同列无人：按列距升序找最近列
        let mut best: Option<(u8, usize)> = None;
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.side != enemy || !u.alive {
                continue;
            }
            let dist = u.pos.col.abs_diff(attacker.pos.col);
            let key = (dist, u.pos.row, u.id);
            match best {
                None => best = Some((dist, i)),
                Some((bd, bi)) => {
                    let bkey = (bd, self.units[bi].pos.row, self.units[bi].id);
                    if key < bkey {
                        best = Some((dist, i));
                    }
                }
            }
        }
        best.map(|(_, i)| i)
    }

    /// 推进一个逻辑帧。返回是否已分出胜负。
    pub fn step(&mut self, dt: f32) -> bool {
        if self.result.is_some() {
            return true;
        }

        self.tick += 1;
        self.elapsed += dt.max(0.0);

        // ① ATB 填充
        let tick_hz = self.rules.tick_hz;
        for u in self.units.iter_mut() {
            if u.alive {
                u.atb += u.stats.atk_speed * tick_hz * dt;
            }
        }

        // ② 收集本帧可行动者，按 (row, col, side, id) 排序保证确定性
        let mut ready: Vec<usize> = self
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.alive && u.atb >= 100.0)
            .map(|(i, _)| i)
            .collect();
        ready.sort_by_key(|&i| {
            let u = &self.units[i];
            (u.pos.row, u.pos.col, u.side == Side::Enemy, u.id)
        });

        // ③ 逐个行动
        for idx in ready {
            // 行动前可能已被同帧其他单位击杀
            if !self.units[idx].alive {
                continue;
            }
            self.units[idx].atb -= 100.0;

            let Some(target_idx) = self.pick_target(&self.units[idx]) else {
                continue;
            };

            // 装备触发（出手前）。放在 pick_target 之后：没有任何可打的目标，
            // 就不该算"出过手"——否则「每 4 击」会在空场里被白白推进。
            let procs = self.units[idx].gear.note_hit();
            self.units[idx].apply_procs(&procs);
            let gear_mult = self.units[idx].gear.take_hit_mult();

            // 借用拆分，三步走，避免同时持有两个可变借用：
            // ① 推进暴击计数（只碰 attacker）——必须真正推进一次，不能只判定
            let crit = self.units[idx].crit.register_hit();

            // ② 计算伤害（只读双方）
            let (dmg, crushed) = {
                let attacker = &self.units[idx];
                let target = &self.units[target_idx];
                let crushed = attacker.crushes(target, &self.rules.crushing);
                let crit_mult = if crit { attacker.stats.crit_dmg } else { 1.0 };
                // 相克与碾压同属"外部增伤"，共用 `supp` 这一个乘区。
                // 不为它单开一个参数：`damage()` 的入参一旦多一个，
                // 所有夹具与调用点都要跟着改，而其中大多数根本不关心五行。
                let counter = element_mult(attacker.element, target.element, &self.rules.elements);
                let supp = if crushed {
                    self.rules.crushing.damage_mult
                } else {
                    1.0
                } * gear_mult
                    * counter;
                // 分流点：攻击方走哪条腿，防御方就取对应那一项。
                // 物理 → atk/def，法术 → mag/res；两者都只是"取哪两个数"，
                // 公式本身不变，所以 cap 与穿透对两条腿一视同仁。
                let kind = attacker.dmg_kind;
                let dmg = damage(
                    kind.offense(&attacker.stats),
                    kind.resistance(&target.stats),
                    attacker.stats.pen,
                    crit_mult,
                    1.0,
                    supp,
                    &self.rules,
                );
                (dmg, crushed)
            };

            // ③ 落伤害（先问免伤，只碰 target）
            let dodged = self.units[target_idx].gear.take_dodge();
            let dmg = if dodged { 0.0 } else { dmg };

            let target = &mut self.units[target_idx];
            target.hp -= dmg;
            let killed = target.hp <= 0.0;
            if killed {
                target.hp = 0.0;
                target.alive = false;
            }
            let hp_left = target.hp;

            // ④ 装备触发（受击后 / 血量阈值）。
            // 死者不再响应：`apply_procs` 自己会挡住回血，但阈值判定没必要跑。
            let hurt_procs = self.units[target_idx].gear.note_hurt();
            self.units[target_idx].apply_procs(&hurt_procs);
            if !killed {
                let u = &self.units[target_idx];
                let ratio = u.hp / u.stats.max_hp.max(1.0);
                let hp_procs = self.units[target_idx].gear.note_hp(ratio);
                self.units[target_idx].apply_procs(&hp_procs);
            }

            if self.rules.capture_log {
                self.log.push(BattleEvent::Attack {
                    tick: self.tick,
                    attacker: self.units[idx].id,
                    target: self.units[target_idx].id,
                    damage: dmg,
                    crit,
                    crushed,
                    target_hp_left: hp_left,
                });
            }

            if killed {
                // 击杀触发：先结算攻击者，再记战报（战报不该依赖触发结果）
                let kill_procs = self.units[idx].gear.note_kill();
                self.units[idx].apply_procs(&kill_procs);

                let side = self.units[target_idx].side;
                let id = self.units[target_idx].id;
                if self.rules.capture_log {
                    self.log.push(BattleEvent::Death {
                        tick: self.tick,
                        unit: id,
                        side,
                    });
                }
            }
        }

        // ④ 判胜负
        if self.alive_count(Side::Enemy) == 0 {
            self.result = Some(BattleResult::Annihilation(Side::Player));
            return true;
        }
        if self.alive_count(Side::Player) == 0 {
            self.result = Some(BattleResult::Annihilation(Side::Enemy));
            return true;
        }

        // ⑤ 超时按血量比例判（这是"加维度"的核心）
        if self.elapsed >= self.rules.timeout_secs {
            let p = self.hp_sum(Side::Player) / self.max_hp_sum(Side::Player).max(1.0);
            let e = self.hp_sum(Side::Enemy) / self.max_hp_sum(Side::Enemy).max(1.0);
            // 只有真正数值相等才算平局。早先用 |p-e| < 0.02 判平局，
            // 会把"双方都几乎满血"判成平局——超时本意是"进攻方没在时限内解决战斗"，
            // 那种情况必须给出明确胜方，否则玩家无法判断自己该改进什么。
            const EPS: f32 = 1e-6;
            let winner = if p > e + EPS {
                Some(Side::Player)
            } else if e > p + EPS {
                Some(Side::Enemy)
            } else {
                None
            };
            if self.rules.capture_log {
                self.log.push(BattleEvent::Timeout {
                    winner,
                    player_hp_ratio: p,
                    enemy_hp_ratio: e,
                });
            }
            self.result = Some(BattleResult::Timeout(winner));
            return true;
        }

        false
    }

    /// 跑到分出胜负（或超时）。返回结果。
    pub fn run_to_end(&mut self) -> BattleResult {
        let dt = 1.0 / self.rules.tick_hz;
        // 上限 = 超时帧数 + 余量，防止逻辑错误导致死循环
        let max_ticks = (self.rules.timeout_secs * self.rules.tick_hz) as u32 + 10;
        while self.result.is_none() && self.tick < max_ticks {
            self.step(dt);
        }
        self.result.unwrap_or(BattleResult::Timeout(None))
    }

    /// 玩家是否获胜。
    #[must_use]
    pub fn player_won(&self) -> bool {
        matches!(
            self.result,
            Some(BattleResult::Annihilation(Side::Player))
                | Some(BattleResult::Timeout(Some(Side::Player)))
        )
    }

    /// 玩家剩余血量比例，用于"惨胜/碾压"的分档统计。
    #[must_use]
    pub fn hp_ratio(&self, side: Side) -> f32 {
        self.hp_sum(side) / self.max_hp_sum(side).max(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试夹具：与 `config/combat.ron` 当前数值一致。
    /// 运行时的唯一真理源是配置文件；这里只让单测不依赖磁盘。
    fn rules() -> BattleRules {
        BattleRules {
            tick_hz: 60.0,
            timeout_secs: 45.0,
            mitigation: Mitigation {
                k: 300.0,
                cap: 0.75,
            },
            def_growth: 0.0,
            crushing: Crushing {
                min_level: 999,
                level_ratio: 0.5,
                damage_mult: 3.0,
            },
            // 与 `combat.ron` 同值。夹具里写实数而不是 `Default`：
            // 这个夹具的契约是"与配置文件一致"，用 `Default` 就等于
            // 允许两者悄悄分叉——分叉之后单测绿而实机红，最难查的一类。
            elements: Elements {
                advantage: 1.15,
                disadvantage: 0.90,
            },
            capture_log: true,
        }
    }

    /// 测试夹具：1 级裸装基准属性。
    fn base() -> Stats {
        Stats {
            atk: 100.0,
            mag: 100.0,
            max_hp: 1000.0,
            def: 50.0,
            res: 50.0,
            atk_speed: 0.80,
            crit_rate: 0.0,
            crit_dmg: 1.5,
            pen: 0.0,
        }
    }

    fn unit(id: u32, side: Side, level: u16, pos: BoardPos) -> Unit {
        Unit::new(id, side, level, base(), pos)
    }

    #[test]
    fn 减免公式锚点() {
        let r = rules();
        // 文档 §4.1 给的三个锚点
        assert!((mitigation(50.0, 0.0, &r) - 0.142857).abs() < 1e-4);
        assert!((mitigation(300.0, 0.0, &r) - 0.5).abs() < 1e-6);
        assert!((mitigation(900.0, 0.0, &r) - 0.75).abs() < 1e-6);
        // 超过 900 必须封顶，否则堆防无敌
        assert!((mitigation(9000.0, 0.0, &r) - 0.75).abs() < 1e-6);
    }

    #[test]
    fn 穿透降低有效防御() {
        let r = rules();
        let plain = mitigation(300.0, 0.0, &r);
        let pierced = mitigation(300.0, 0.5, &r);
        assert!(pierced < plain);
        assert!((pierced - 0.333333).abs() < 1e-4);
    }

    #[test]
    fn 计数制暴击每四次触发一次() {
        let mut c = CritCounter::from_rate(25.0);
        assert_eq!(c.need, 4);
        let hits: Vec<bool> = (0..8).map(|_| c.register_hit()).collect();
        assert_eq!(
            hits,
            vec![false, false, false, true, false, false, false, true],
            "25% 应等价于每 4 次第 4 次暴击"
        );
    }

    #[test]
    fn 零暴击率永不暴击() {
        let mut c = CritCounter::from_rate(0.0);
        assert_eq!(c.need, 0);
        for _ in 0..100 {
            assert!(!c.register_hit());
        }
    }

    #[test]
    fn 每波重置后重新计数() {
        let mut c = CritCounter::from_rate(50.0); // need = 2
        assert!(!c.register_hit());
        assert!(c.register_hit());
        c.reset();
        assert!(!c.register_hit(), "重置后应重新从第 1 次算起");
    }

    #[test]
    fn atb出手间隔符合文档() {
        // AS=0.80 → 2.08 秒出手；用帧数验证
        let mut u = unit(1, Side::Player, 1, BoardPos::new(0, 0));
        let dt = 1.0 / rules().tick_hz;
        let mut ticks = 0;
        while u.atb < 100.0 && ticks < 1000 {
            u.atb += u.stats.atk_speed * rules().tick_hz * dt;
            ticks += 1;
        }
        let secs = f32::from(ticks as u16) / rules().tick_hz;
        assert!((secs - 2.08).abs() < 0.05, "实际 {secs:.3}s，应约 2.08s");
    }

    #[test]
    fn 同列优先选最前排() {
        let attacker = unit(1, Side::Player, 100, BoardPos::new(1, 1));
        let back = unit(2, Side::Enemy, 100, BoardPos::new(2, 1));
        let front = unit(3, Side::Enemy, 100, BoardPos::new(0, 1));
        let b = Battle::new(vec![attacker, back, front], rules());
        // Battle::new 会按阵位重排，必须按 id 反查而不是假设索引
        let ai = b.index_of(1).expect("attacker 存在");
        let ti = b.pick_target(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 3, "应打同列最前排 (row 0)");
    }

    #[test]
    fn 同列无人时取最近列() {
        let attacker = unit(1, Side::Player, 100, BoardPos::new(1, 0));
        let far = unit(2, Side::Enemy, 100, BoardPos::new(0, 2));
        let near = unit(3, Side::Enemy, 100, BoardPos::new(0, 1));
        let b = Battle::new(vec![attacker, far, near], rules());
        let ai = b.index_of(1).expect("attacker 存在");
        let ti = b.pick_target(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 3, "应打列距更近的 col 1");
    }

    #[test]
    fn 阵位排序保证出手确定性() {
        // new() 的排序键：(row, col, side==Enemy, id)
        let b = Battle::new(
            vec![
                unit(9, Side::Enemy, 1, BoardPos::new(0, 0)),
                unit(5, Side::Player, 1, BoardPos::new(0, 0)),
                unit(1, Side::Player, 1, BoardPos::new(0, 1)),
            ],
            rules(),
        );
        let order: Vec<u32> = b.units.iter().map(|u| u.id).collect();
        // 同为 (row0,col0) 时玩家先于敌人；col1 排在 col0 之后
        assert_eq!(order, vec![5, 9, 1]);
    }

    #[test]
    fn 完全确定性_同输入同结果() {
        let build = || {
            let mut units = Vec::new();
            for i in 0..3u32 {
                units.push(unit(i + 1, Side::Player, 200, BoardPos::new(0, i as u8)));
                units.push(unit(i + 10, Side::Enemy, 200, BoardPos::new(0, i as u8)));
            }
            Battle::new(units, rules())
        };
        let mut a = build();
        let mut b = build();
        let ra = a.run_to_end();
        let rb = b.run_to_end();
        assert_eq!(ra, rb);
        assert_eq!(a.tick, b.tick, "帧数必须一致");
        assert_eq!(a.log.len(), b.log.len(), "战报长度必须一致");
    }

    #[test]
    fn 战力悬殊时强者获胜() {
        let strong = Stats {
            atk: 100.0 * 27.0,
            max_hp: 1000.0 * 27.0,
            ..base()
        };
        let mut b = Battle::new(
            vec![
                Unit::new(1, Side::Player, 999, strong, BoardPos::new(0, 0)),
                unit(2, Side::Enemy, 1, BoardPos::new(0, 0)),
            ],
            rules(),
        );
        b.run_to_end();
        assert!(b.player_won());
    }

    #[test]
    fn 神威碾压只对等级低于自身一半的目标生效() {
        let r = rules();
        let boss = unit(1, Side::Player, 999, BoardPos::new(0, 0));
        let weak = unit(2, Side::Enemy, 400, BoardPos::new(0, 0));
        let strong = unit(3, Side::Enemy, 600, BoardPos::new(0, 0));
        assert!(
            boss.crushes(&weak, &r.crushing),
            "400 < 999×0.5，应触发碾压"
        );
        assert!(
            !boss.crushes(&strong, &r.crushing),
            "600 > 999×0.5，不应触发"
        );
    }

    #[test]
    fn 未到解锁等级不触发碾压() {
        let r = rules();
        let lv500 = unit(1, Side::Player, 500, BoardPos::new(0, 0));
        let weak = unit(2, Side::Enemy, 1, BoardPos::new(0, 0));
        assert!(!lv500.crushes(&weak, &r.crushing), "碾压是 999 级专属机制");
    }

    #[test]
    fn 超时按血量比例判定而不是直接判负() {
        // 双方都极硬，45 秒打不死，看血量比例
        let hard = Stats {
            atk: 1.0,
            max_hp: 1_000_000.0,
            def: 800.0,
            ..base()
        };

        let mut units = Vec::new();
        units.push(Unit::new(1, Side::Player, 100, hard, BoardPos::new(0, 0)));
        let mut enemy_stats = hard;
        enemy_stats.max_hp = 1_000.0; // 敌人血更少，所以比例掉得更快
        units.push(Unit::new(
            2,
            Side::Enemy,
            100,
            enemy_stats,
            BoardPos::new(0, 0),
        ));

        let mut b = Battle::new(units, rules());
        let r = b.run_to_end();
        assert!(
            matches!(r, BattleResult::Timeout(_)),
            "硬到打不死时应走超时分支，实际 {r:?}"
        );
        assert!(b.player_won(), "玩家血量比例更高，超时应判玩家胜");
    }

    #[test]
    fn 全灭判定优先于超时() {
        let units = vec![
            unit(1, Side::Player, 300, BoardPos::new(0, 0)),
            unit(2, Side::Enemy, 1, BoardPos::new(0, 0)),
        ];
        let mut b = Battle::new(units, rules());
        let r = b.run_to_end();
        assert_eq!(r, BattleResult::Annihilation(Side::Player));
        assert!(b.tick < (rules().timeout_secs * rules().tick_hz) as u32);
    }

    #[test]
    fn 非法参数被拒() {
        let mut r = rules();
        r.tick_hz = 0.0;
        assert_eq!(r.validate(), Err(RulesError::InvalidTickRate));
        let mut r = rules();
        r.mitigation.cap = 1.5;
        assert_eq!(r.validate(), Err(RulesError::InvalidMitigation));
        assert_eq!(rules().validate(), Ok(()));
    }

    /// 两条腿取的是**不同**的两个数。这条断言存在的理由很具体：
    /// 分流之前 `mag`/`res` 从未被读过，改成"读了但取错"是最可能的回归。
    #[test]
    fn 物理取攻防_法术取法强与抗性() {
        let s = Stats {
            atk: 100.0,
            mag: 40.0,
            def: 50.0,
            res: 200.0,
            ..base()
        };
        assert_eq!(DamageKind::Physical.offense(&s), 100.0);
        assert_eq!(DamageKind::Physical.resistance(&s), 50.0);
        assert_eq!(DamageKind::Magical.offense(&s), 40.0);
        assert_eq!(DamageKind::Magical.resistance(&s), 200.0);

        // 只有一条腿的原型：法术打在纯法术原型身上，物理基数若为 0，
        // 走错腿就是"伤害为 0"而不是"伤害偏低"——这是必须被测试的形状。
        let mage = Stats {
            atk: 0.0,
            mag: 40.0,
            ..s
        };
        assert_eq!(DamageKind::Physical.offense(&mage), 0.0);
        assert_eq!(DamageKind::Magical.offense(&mage), 40.0);
    }

    /// 走完一次 `step` 才能证明**战斗管线**真的分流了，
    /// 而不只是 `DamageKind` 自己算得对。
    /// 目标 DEF 900 / RES 0：物理吃满 75% 减免，法术一点不吃。
    #[test]
    fn 法术攻击按抗性减免而不是物防() {
        let hit = |kind: DamageKind| {
            let armor = Stats {
                atk: 0.0,
                def: 900.0,
                res: 0.0,
                ..base()
            };
            let mut attacker =
                unit(1, Side::Player, 100, BoardPos::new(0, 0)).with_damage_kind(kind);
            // 行动条填满：本帧必定出手一次；目标行动条为 0，不会反击。
            attacker.atb = 100.0;
            let target = Unit::new(2, Side::Enemy, 100, armor, BoardPos::new(0, 0));
            let mut b = Battle::new(vec![attacker, target], rules());
            b.step(1.0 / rules().tick_hz);
            let ti = b.index_of(2).expect("目标存在");
            1000.0 - b.units[ti].hp
        };

        let physical = hit(DamageKind::Physical);
        let magical = hit(DamageKind::Magical);
        assert!(
            (physical - 25.0).abs() < 1e-3,
            "物理应吃 75% 减免，实打 {physical}"
        );
        assert!(
            (magical - 100.0).abs() < 1e-3,
            "法术应无视物防，实打 {magical}"
        );
        assert!(magical > physical * 3.0, "分流没生效时两者会相等");
    }

    /// 默认物理 = 分流前逐位相同。这条断言是"历史数字不动"的保险：
    /// 全部单测与模拟器都依赖未设置 kind 时走 `atk`/`def`。
    #[test]
    fn 默认伤害类型是物理且与分流前等价() {
        let u = unit(1, Side::Player, 100, BoardPos::new(0, 0));
        assert_eq!(u.dmg_kind, DamageKind::Physical);

        let r = rules();
        let (a, t) = (u.stats, base());
        let via_kind = damage(
            u.dmg_kind.offense(&a),
            u.dmg_kind.resistance(&t),
            a.pen,
            1.0,
            1.0,
            1.0,
            &r,
        );
        let legacy = damage(a.atk, t.def, a.pen, 1.0, 1.0, 1.0, &r);
        assert_eq!(via_kind, legacy);
    }

    /// **目标选择是"按列各自为战"，只有站同一列才会集火。**
    ///
    /// # 这条测试守的是什么
    /// `docs/18 §6.14` 量出来的一件事：同一份总 PV 摊给 3 尊，总血/总有效血/总 DPS
    /// **一分不差**，但结局随人数单调变差；把同样的三尊从"三列"改成"同列"，
    /// 首次击杀就从 42.9 秒提前到 14.3 秒（实测正好 3 倍），三系 Core 从 0 杀
    /// 变成 3 杀。原因是 [`Battle::pick_target`] 按**自己那一列**选目标，
    /// 于是"人多"默认等于"伤害被摊到不同目标上"，敌方总 DPS 迟迟不下降。
    ///
    /// # 为什么用断言把它钉住
    /// 这不是"正确"的行为，是**当前**的行为。将来若把目标选择改成全队共享集火
    /// （那会一次性移动 `docs/14` 的全部基线），这条测试必须**报红**，
    /// 逼着改的人显式重跑配平——而不是让新的战斗结果悄悄盖掉旧结论。
    #[test]
    fn 三列各自为战而同列才集火() {
        let r = rules();
        // 打不死的我方：血量给足，避免"打着打着自己先死"干扰首杀时刻。
        // 攻击给到 150 是为了让**两种摆法都在 45 秒内打出击杀**——90 那档
        // 三列要 46 秒才够 2000 血，会先撞超时，测出来的就不是集火而是时限。
        let durable = Stats {
            atk: 150.0,
            max_hp: 100_000.0,
            def: 0.0,
            ..base()
        };
        // 敌人：2000 血、1 点攻击。单看输出，与"打不打得到"无关。
        let dummy = Stats {
            atk: 1.0,
            max_hp: 2000.0,
            def: 0.0,
            ..base()
        };
        // 首个敌方阵亡的帧号。`seats` 是玩家三个单位的阵位。
        let first_kill = |seats: [(u8, u8); 3]| {
            let mut units = Vec::new();
            for (i, (row, col)) in seats.iter().enumerate() {
                units.push(Unit::new(
                    u32::try_from(i).unwrap_or(0) + 1,
                    Side::Player,
                    100,
                    durable,
                    BoardPos::new(*row, *col),
                ));
            }
            for j in 0..3u8 {
                units.push(Unit::new(
                    100 + u32::from(j),
                    Side::Enemy,
                    100,
                    dummy,
                    BoardPos::new(0, j),
                ));
            }
            let mut b = Battle::new(units, r);
            b.run_to_end();
            b.log
                .iter()
                .find_map(|e| match e {
                    BattleEvent::Death {
                        tick,
                        side: Side::Enemy,
                        ..
                    } => Some(*tick),
                    _ => None,
                })
                .expect("三列/同列两种摆法都该有首个击杀")
        };

        // 三列：三人分别在 col 0/1/2，各自对上同列的那个敌人。
        let spread = first_kill([(0, 0), (0, 1), (0, 2)]);
        // 同列：三人都站 col 0，都由 `pick_target` 指向 col 0 的最前排。
        let stack = first_kill([(0, 0), (1, 0), (2, 0)]);

        assert!(
            stack * 2 < spread,
            "同列首杀 {stack} 帧、三列首杀 {spread} 帧：集火没有把首杀提前近 3 倍，\
             `pick_target` 的按列语义可能已被改动——请重跑 docs/14 的全部基线"
        );
    }
}
