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

use crate::synergy::{TagStat, TagWhen};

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

    /// 朝对面推进一格的方向（`front` 轴的增量）。
    ///
    /// 放这里而不是 `Unit` 上：方向是阵营的性质，不是单位的性质——
    /// 一个"往哪边走"的方法挂在单位上，读起来像每尊神可能有自己的方向。
    #[must_use]
    pub fn forward(self) -> i16 {
        match self {
            Self::Player => 1,
            Self::Enemy => -1,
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
    /// 真实：不吃任何减免，代价是**基数打折**。
    ///
    /// # 为什么需要第三种（2026-12-07）
    ///
    /// 定位三轴里"伤害定位"只有物理/法术两条腿时，"真实伤害"这个
    /// 卡牌语言里的固定角色无处安放。玩家的直觉是"真伤能穿盾"，
    /// 而两条腿的引擎里没有"穿盾"这个概念——只能把真伤做成"再来一次物理"，
    /// 那它就只是数值更高，不是另一种伤害。
    ///
    /// 实现上真伤取 `max(atk, mag)` 当基数、按 [`BattleRules::true_mult`] 打折，
    /// **防御取 0**（减免归零）。对高防目标收益显著、对纸甲目标反而略亏，
    /// 于是"真伤克坦克"是一条真实的对策，而不是一句卡面文案。
    True,
}

impl DamageKind {
    /// 攻击方用哪一项当输出基数。
    ///
    /// 真实伤害取两条腿里**高的那条**：真伤是"这个单位本身的杀伤力"，
    /// 不该因为它的属性恰好摊在另一条腿上就变成废物。
    #[must_use]
    pub fn offense(self, stats: &Stats) -> f32 {
        match self {
            Self::Physical => stats.atk,
            Self::Magical => stats.mag,
            Self::True => stats.atk.max(stats.mag),
        }
    }

    /// 防御方用哪一项当减免基数。真实伤害恒为 0。
    #[must_use]
    pub fn resistance(self, stats: &Stats) -> f32 {
        match self {
            Self::Physical => stats.def,
            Self::Magical => stats.res,
            Self::True => 0.0,
        }
    }

    /// 中文名。卡面与战报都用它，界面上不该出现英文。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Physical => "物理",
            Self::Magical => "法术",
            Self::True => "真实",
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

    /// 生谁。金生水、水生木、木生火、火生土、土生金。
    ///
    /// # 与 [`Element::beats`] 是什么关系
    ///
    /// 五条相生、五条相克，合起来正好覆盖全部 `C(5,2) = 10` 个元素对。
    /// 这不是巧合：五行图里任意两个元素之间**必然**有一条边，
    /// 所以"两个不同元素撞在一起却什么都不发生"是一个不可达状态——
    /// [`reaction`] 因此不需要为它编一个兜底分支。
    #[must_use]
    pub fn feeds(self) -> Self {
        match self {
            Self::Metal => Self::Water,
            Self::Water => Self::Wood,
            Self::Wood => Self::Fire,
            Self::Fire => Self::Earth,
            Self::Earth => Self::Metal,
        }
    }

    /// 被谁生。是 [`Element::feeds`] 的反函数。
    #[must_use]
    pub fn fed_by(self) -> Self {
        match self {
            Self::Metal => Self::Earth,
            Self::Water => Self::Metal,
            Self::Wood => Self::Water,
            Self::Fire => Self::Wood,
            Self::Earth => Self::Fire,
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

/// 五行相克或相生撞上附着时会发生什么。
///
/// # 为什么是"三种反应 + 附着"，而不是照抄七种元素反应
///
/// 元素反应之所以在原神里有七种，是因为那边有风（扩散）、岩（结晶）、
/// 雷（感电/超导）三套**额外**的机制语言。这里只有五行，能表达的
/// 关系也只有两种：**克**与**生**。所以反应不该是七种情绪的清单，
/// 而该是五行图的两条边各自的后果：
///
/// | 关系 | 反应 | 后果 |
/// |---|---|---|
/// | 新元素克附着元素 | [`Burst`](Self::Burst) 爆发 | 立刻再补一段伤害 |
/// | 附着元素克新元素 | [`Vaporize`](Self::Vaporize) 蒸发 | 本次主伤害被放大 |
/// | 两者相生 | [`Nurture`](Self::Nurture) 滋生 | 攻击者回血 |
///
/// 三种都只改"这一下"，不新增护盾、不新增控制、不新增持续伤害——
/// 那些每一样都要一套新状态机与一个新的战报字段，而它们回答的问题是
/// "这局怎么赢"，不是"这一下有多好看"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactionKind {
    /// 只是附着（目标原本没有附着，或本来就是同一种元素——后者是刷新）。
    Attach,
    /// 爆发：新元素克附着元素。
    Burst,
    /// 蒸发：附着元素克新元素。
    Vaporize,
    /// 滋生：两元素相生。
    Nurture,
}

impl ReactionKind {
    /// 中文名。战报、飘字、日志共用一份。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Attach => "附着",
            Self::Burst => "爆发",
            Self::Vaporize => "蒸发",
            Self::Nurture => "滋生",
        }
    }

    /// 是否是一次真的反应（而非单纯附着）。
    #[must_use]
    pub fn is_reaction(self) -> bool {
        !matches!(self, Self::Attach)
    }
}

/// 一次命中会触发哪种元素反应。`None` = 攻击者不带五行，什么都不发生。
///
/// # 为什么反应消耗附着，而附着要重新建立
///
/// 若反应后直接把新元素写上去，同一个人连打两下就能一直反应——
/// 一发火打水附着是蒸发、第二发火又把水改写掉再蒸发，五行关系退化成
/// "谁先出手谁一直赢"。所以反应会把附着**吃掉**，下一次命中才重新挂。
/// 于是节奏是"附着 → 反应 → 附着 → 反应"，每两次命中一次反应。
///
/// # 为什么没有兜底分支
///
/// 五个元素两两组合共 10 对，而相生 5 对 + 相克 5 对正好覆盖全部 10 对。
/// "撞上了却既不生也不克"在五行图里不存在，所以这里不需要编一个
/// 兜底语义——单测 `任意两元素都有反应` 钉住这条。
#[must_use]
pub fn reaction(attacker: Option<Element>, aura: Option<Element>) -> Option<ReactionKind> {
    let a = attacker?;
    let Some(held) = aura else {
        return Some(ReactionKind::Attach);
    };
    if a == held {
        // 同元素：刷新持续时间，不反应。
        return Some(ReactionKind::Attach);
    }
    if a.beats() == held {
        Some(ReactionKind::Burst)
    } else if held.beats() == a {
        Some(ReactionKind::Vaporize)
    } else {
        // 既不相克，在五行图里就只能是相生。
        Some(ReactionKind::Nurture)
    }
}

/// 元素附着与连锁反应的参数。
///
/// # 为什么整段可以关掉
///
/// 这是一条**新乘区**（蒸发放大主伤害）加一段**新结算**（爆发补伤害）。
/// 关掉它必须让战斗逐位回到接线之前，否则历史基线与模拟报告全部失准，
/// 而失准的原因会看起来像"数值被调了"。`enabled: false` 时
/// [`Unit::aura`] 恒为空、[`reaction`] 的结果不被消费，一切照旧。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reactions {
    /// 总开关。
    pub enabled: bool,
    /// 附着的持续时间（秒）。到期自动消失。
    pub aura_secs: f32,
    /// 爆发额外伤害 = 主伤害 × 这个系数。
    pub burst_mult: f32,
    /// 蒸发对主伤害的倍率（`> 1` 才是增益）。
    pub vapor_mult: f32,
    /// 滋生给攻击者回复的最大生命比例。
    pub nurture_pct: f32,
}

impl Default for Reactions {
    /// 默认**关闭**：与接线之前逐位相同。夹具不写这一段时不会被悄悄改变。
    fn default() -> Self {
        Self {
            enabled: false,
            aura_secs: 6.0,
            burst_mult: 0.45,
            vapor_mult: 1.30,
            nurture_pct: 0.04,
        }
    }
}

/// 一层元素附着。
///
/// # 为什么带秒数而不是"层数"
///
/// 层数模型（原神那种）需要回答"两层水加一层火算几次蒸发"，而那个问题
/// 一旦答错，错误**不会**表现得像错误——它只表现为"伤害好像偏了一点"。
/// 秒数模型只有"有/没有"，第二次命中就是反应，归因永远清楚。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aura {
    /// 附着的元素。
    pub element: Element,
    /// 还剩多少秒。
    pub secs: f32,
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
    /// 五行附着与连锁反应。
    ///
    /// 与 [`Self::elements`] 分开两段：相克是"一次伤害的乘区"，
    /// 反应是"两次命中之间的状态"。挤进同一段会让"关掉反应"顺手
    /// 把相克也关掉——而相克从 S1 起就在基线里。
    pub reactions: Reactions,
    /// 碾压参数。
    pub crushing: Crushing,
    /// 是否记录战报。
    ///
    /// 实机开着（玩家要看"为什么输了"）；模拟器关掉——几十万场战斗，
    /// 每次分配一个 `Vec<BattleEvent>` 是纯浪费，且没人读。
    pub capture_log: bool,
    /// 朝目标推进一步的行动条代价（0..=100）。
    ///
    /// # 为什么不是 100
    ///
    /// 100 等于"移动一次就是一整轮"，近战从后排走到贴脸要两轮，
    /// 一局里等于白送对方两轮输出——那会让"近战"整体不可用，而不是"近战更强"。
    /// 50 表示"前进比出手便宜一半"：惩罚存在（DPS 确实降了），
    /// 但不至于让前排英雄变成负担。
    pub advance_cost: f32,
    /// 真实伤害的基数折扣（`(0, 1)`）。
    ///
    /// # 为什么必须有折扣
    ///
    /// 真实伤害无视减免。对减免 50% 的目标，1:1 的真伤等于两倍物理；
    /// 若不打折，"谁带真伤"就变成唯一正确的答案。折扣把它的强度拉回到
    /// "对高防更强、对低防更弱"的区间——这正是"真伤克坦克"该有的样子。
    pub true_mult: f32,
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
    /// 前进代价必须在 `(0, 100]` 内。
    InvalidAdvanceCost,
    /// 真实伤害折扣必须在 `(0, 1)` 内。
    InvalidTrueMult,
    /// 元素反应参数非法。
    InvalidReactions,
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
            Self::InvalidAdvanceCost => write!(
                f,
                "前进代价非法：要求 0 < cost ≤ 100（> 100 会让一次前进扣成负数\
                 行动条，等于把「走一步」变成「少打两轮」）"
            ),
            Self::InvalidTrueMult => write!(
                f,
                "真实伤害折扣非法：要求 0 < mult < 1（≥ 1 等于「真伤全面优于物理」，\
                 所有卡都会想带真伤）"
            ),
            Self::InvalidReactions => write!(
                f,
                "元素反应参数非法：要求 aura_secs > 0、burst_mult ≥ 0、\
                 vapor_mult > 1、0 ≤ nurture_pct < 1"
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
        if !self.advance_cost.is_finite() || self.advance_cost <= 0.0 || self.advance_cost > 100.0 {
            return Err(RulesError::InvalidAdvanceCost);
        }
        if !self.true_mult.is_finite() || !(self.true_mult > 0.0 && self.true_mult < 1.0) {
            return Err(RulesError::InvalidTrueMult);
        }
        let r = self.reactions;
        if r.enabled
            && (!r.aura_secs.is_finite()
                || r.aura_secs <= 0.0
                || !r.burst_mult.is_finite()
                || r.burst_mult < 0.0
                || !r.vapor_mult.is_finite()
                || r.vapor_mult <= 1.0
                || !r.nurture_pct.is_finite()
                || !(0.0..1.0).contains(&r.nurture_pct))
        {
            return Err(RulesError::InvalidReactions);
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
    /// 战场纵深：**攻击距离用的那根轴**。
    ///
    /// # 为什么不是 `pos.row`
    ///
    /// `row` 是"离自己河岸第几排"，两方各有一套，同一个 `row` 在两侧
    /// 表示两片不同的地。拿它直接相减会得到"双方前排距离 0"这种反物理结果，
    /// 于是近战永远"已经贴脸"。`front` 把两侧拼成一根连续的轴：
    ///
    /// ```text
    ///   敌方后排 3 | 敌方中排 2 | 敌方前排 1 | 河 0 | 我方前排 0 …（负数往后退）
    /// ```
    ///
    /// 由 `row` 与阵营推出（见 [`Self::front_of`]），开局与座位一致；
    /// 之后只由 [`Battle::step`] 在"够不着"时朝对方推一格。**这是唯一写路径**，
    /// 表现层读它、不自己模拟位移（否则会有第二套真相）。
    pub front: i16,
    /// 攻击距离，以 `front` 的格为单位。**`0` = 不设限**。
    ///
    /// 哨兵语义与本项目其他新机制一致：没调 [`Unit::with_range`] 的单位
    /// 行为与射程上线之前逐字相同（永远"够得着"，一步不动），
    /// 所以旧夹具、旧量具基线不需要重新算。
    pub range: u8,
    /// 功能定位（[`crate::role::Func`]）。**`None` = 不参与定位机制**。
    ///
    /// 哨兵语义与 `range` 一致：没调 [`Unit::with_func`] 的单位选靶行为
    /// 与定位上线之前逐位相同，所以旧夹具与历史基线不需要重算。
    ///
    /// 有功能定位时，它只改**选靶偏好**（见 [`Battle::pick_target_in_reach`]），
    /// 不改任何数值——"主将优先收割、法师优先打最密的一列"是战术语言，
    /// 不该偷偷带一条伤害乘区。
    pub func: Option<crate::role::Func>,
    /// 词条列表。空表示没有词条（旧夹具、普通杂兵）。
    ///
    /// 词条的**战斗面**（开战增益、命中减速、阵亡传递等）在
    /// [`crate::synergy`] 里结算；这里只负责携带。
    pub tags: Vec<crate::synergy::TagSlot>,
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
    /// 身上挂着的元素附着（[`Element`] + 剩余秒数）。`None` = 干净。
    ///
    /// # 为什么挂在单位上，而不是 `Battle` 的旁表
    ///
    /// 与 `gear` 同一条理由：附着天生属于"这一尊"，而旁表要维护
    /// `id → 附着` 的映射并在单位阵亡、排序、重建时同步——漏同步的症状
    /// 是"打一个死了的人还能反应"，而它不会报错。
    pub aura: Option<Aura>,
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
            front: Self::front_of(side, pos.row),
            range: 0,
            func: None,
            tags: Vec::new(),
            hp,
            atb: 0.0,
            crit: CritCounter::from_rate(stats.crit_rate),
            dmg_kind: DamageKind::Physical,
            element: None,
            aura: None,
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

    /// 相对行号 → 战场纵深。两侧拼成一根连续的轴，河线夹在中间。
    ///
    /// 我方 `row 0` 是 0（贴着河），敌人 `row 0` 是 1——**相邻，但不重叠**。
    /// 这半格的错位就是"双方前排能互相打到"的物理依据；若两侧都映射到 0，
    /// 前排之间距离为 0，射程 1 的近战会顺手打到敌方这个格子里，
    /// 于是"贴脸"和"穿过对方"变成同一件事。
    #[must_use]
    pub fn front_of(side: Side, row: u8) -> i16 {
        match side {
            Side::Player => -i16::from(row),
            Side::Enemy => i16::from(row) + 1,
        }
    }

    /// 指定攻击距离。链式调用，理由与 [`Unit::with_damage_kind`] 相同。
    ///
    /// `0` 表示不设限（旧口径）。传 0 与不调用它是等价的，写出来只是
    /// 为了让"这一尊不参与射程机制"在调用点可见。
    #[must_use]
    pub fn with_range(mut self, range: u8) -> Self {
        self.range = range;
        self
    }

    /// 指定功能定位。链式调用，理由与 [`Unit::with_damage_kind`] 相同。
    #[must_use]
    pub fn with_func(mut self, func: Option<crate::role::Func>) -> Self {
        self.func = func;
        self
    }

    /// 挂上词条。链式调用，理由与 [`Unit::with_damage_kind`] 相同。
    #[must_use]
    pub fn with_tags(mut self, tags: Vec<crate::synergy::TagSlot>) -> Self {
        self.tags = tags;
        self
    }

    /// 三条轴的组合视图（卡面、属性面板用）。
    ///
    /// 没有功能定位时回落到 [`crate::role::Func::Carry`] 仅仅是**展示**需要：
    /// 战斗里 `func == None` 仍走旧选靶，不因为这一行而改变行为。
    #[must_use]
    pub fn battle_role(&self) -> crate::role::BattleRole {
        crate::role::BattleRole::of(
            self.range,
            self.dmg_kind,
            self.func.unwrap_or(crate::role::Func::Carry),
        )
    }

    /// 与另一单位的纵深距离。**只算纵深，不算列**。
    ///
    /// 列是左右，行军是直线前压；把列距也算进"够不着"会让侧翼单位
    /// 永远差那零点几格，然后朝一个打不到的方向一直走。
    #[must_use]
    pub fn distance_to(&self, other: &Unit) -> i16 {
        (self.front - other.front).abs()
    }

    /// 目标是否在攻击距离之内。`range == 0` 恒为真（旧口径）。
    #[must_use]
    pub fn in_range(&self, other: &Unit) -> bool {
        self.range == 0 || self.distance_to(other) <= i16::from(self.range)
    }

    /// 朝目标推进一格。返回推进后的纵深。
    ///
    /// 参数是目标的纵深而不是 `&Unit`：调用点同时要可变借自己、不可变借目标，
    /// 传引用就得先 `split_at_mut`，而那会让"谁在动"淹没在借用体操里。
    ///
    /// 最多推进到与目标**相邻**为止：再往前就是穿过对方，而"站在同一个格子里"
    /// 在这个模型里没有定义，硬写会得到 dist = 0 这种既不算贴脸也不算离开的状态。
    fn advance_toward(&mut self, target_front: i16) -> i16 {
        let dir = self.side.forward();
        // 已经贴脸，或已经站在目标身后：不动。
        //
        // 后半句不该在产线里出现（走位上限就是"相邻"），但它挡住的是
        // 一类**瞬移**：若某天夹具把目标放在自己身后，`min/max` 会把
        // front 一把拉到目标的另一侧，看起来像"一闪身穿过去了"，
        // 而没有任何断言会红。
        let delta = self.front - target_front;
        if delta.abs() <= 1 || delta * dir > 0 {
            return self.front;
        }
        let want = self.front + dir;
        // 推到相邻就停：`|want − target|` 至少留 1。
        let limit = target_front - dir;
        self.front = if dir > 0 {
            want.min(limit)
        } else {
            want.max(limit)
        };
        self.front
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
    /// 一次前进（够不着目标时朝它推一格）。
    ///
    /// # 为什么要进战报
    ///
    /// 位置推进是规则层的事（`docs/02 §7`），表现层不许自己模拟——否则
    /// "画面上往前挪了"和"规则上还在后排"会各说各话。让它进战报，
    /// 表现层就只有一个来源：规则层说谁走到哪了，画面照着播。
    Advance {
        /// 逻辑帧号。
        tick: u32,
        /// 前进的单位 id。
        unit: u32,
        /// 所属阵营。
        side: Side,
        /// 前进前的纵深。
        from: i16,
        /// 前进后的纵深。
        to: i16,
    },
    /// 一次词条连携（开战链或被战斗钩子点亮）。
    ///
    /// # 为什么进战报
    ///
    /// 连携是"这一波为什么赢"里最容易说不清的一环：属性面板上看不到加成，
    /// 玩家只看到伤害忽然高了一截。把它写进战报，失败/胜利才有归因入口
    /// （`docs/08 P2`）。
    Synergy {
        /// 逻辑帧号。开战链为 0。
        tick: u32,
        /// 谁的词条被点着。
        unit: u32,
        /// 加成落在谁身上。
        target: u32,
        /// 所属阵营。
        side: Side,
        /// 哪条词条。
        tag: crate::synergy::Tag,
        /// 链深（0 = 开战那一刻亮的）。
        depth: u8,
        /// 加成的百分比。
        pct: f32,
    },
    /// 一次元素反应（或单纯附着）。
    ///
    /// # 为什么附着也进战报
    ///
    /// 因为表现层需要它：五行粒子要按"这一下是什么元素"播，而"谁是火、
    /// 谁是水"在战斗期只有规则层知道（`Unit.element`）。不写进战报，
    /// 表现层就得自己再查一遍单位——那正是"看的和打的是两份数据"的开端。
    ///
    /// 附着（[`ReactionKind::Attach`]）`damage` 为 0，它只说明"这一下带属性"。
    Reaction {
        /// 逻辑帧号。
        tick: u32,
        /// 出手的一方。
        attacker: u32,
        /// 被打的一方。
        target: u32,
        /// 攻击者所属阵营。
        side: Side,
        /// 反应类型。
        kind: ReactionKind,
        /// 攻击者的元素（一定是 `Some`——没有五行就不会有这条事件）。
        element: Element,
        /// 反应额外造成的伤害（爆发）或回复的生命（滋生）；附着为 0。
        ///
        /// 回复用**这个字段**而不是另开一个：两者都是"这一下在伤害之外
        /// 还动了多少血"，分成两个字段后，战报的"最重一击"统计必须
        /// 记得排除回血那一条，而漏排不会报错。
        amount: f32,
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

    /// 功能定位给出的选靶偏好。只返回**够得着**的目标；够不着返回 `None`，
    /// 由上层回落到"旧偏好 / 最近"两档。
    ///
    /// 唯一的哨兵是 `func == None`（没设功能定位 → 完全走旧口径）。
    /// 射程 `0` 表示"不设限"，此时"射程内"等于"全部敌人"，无需单独分支——
    /// 见函数体里那段注释（曾经的 `range == 0 → 跳过` 让整条轴静默失效）。
    ///
    /// # 三条规则，与卡面文案一一对应
    ///
    /// - 主将（[`Func::Carry`]）：**残血优先**。收割是这个位置的职责，
    ///   也解释了"为什么主将站后排也要把射程做到 3"——它要能补到最残的那个。
    /// - 法师（[`Func::Mage`]）：**最密的一列**。没有真正的范围伤害时，
    ///   "挑人最多的那列打"是法师唯一能读出来的战术差异。
    /// - 坦克/辅助/召唤：不设偏好，沿用"同列最前"的旧口径。
    ///   坦克的职责是站住，不是挑人；辅助的输出本来就不是重点；
    ///   召唤的差异在词条链上（见 `tog_core::synergy`），不在选靶上。
    ///
    /// 并列时按 (距离, 行, id) 排序，与旧口径同一套，保证确定性。
    fn func_preferred(&self, attacker: &Unit) -> Option<usize> {
        let func = attacker.func?;
        // 这里**不能**再加"射程 0 就跳过"的哨兵。
        //
        // 2026-12-07 踩过一次：原先写的是 `if attacker.range == 0 { return None }`，
        // 本意是保护旧夹具逐位不变。结果是**功能定位被射程静默关掉**——
        // 量具的玩家单位不设射程（`range == 0` 语义是"不设限"），
        // 于是「主将优先收割残血」在量具里从未生效，量出来的是一个
        // 没有功能定位的游戏。一给量具补上射程，同一份配置从 Lv28 跳到 Lv70。
        //
        // 真正需要保护的哨兵是 `func`：没设功能定位（`None`）才退回旧口径。
        // 射程 0 的含义是"够得着任何人"，那么"射程内最残血"就等于"最残血"，
        // 语义自洽，不需要另一条分支。
        let enemy = attacker.side.opposite();
        let in_reach = |u: &Unit| u.side == enemy && u.alive && attacker.in_range(u);
        match func {
            crate::role::Func::Carry => self
                .units
                .iter()
                .enumerate()
                .filter(|(_, u)| in_reach(u))
                .min_by(|(_, a), (_, b)| {
                    let ra = a.hp / a.stats.max_hp.max(1.0);
                    let rb = b.hp / b.stats.max_hp.max(1.0);
                    ra.total_cmp(&rb)
                        .then(attacker.distance_to(a).cmp(&attacker.distance_to(b)))
                        .then(a.pos.row.cmp(&b.pos.row))
                        .then(a.id.cmp(&b.id))
                })
                .map(|(i, _)| i),
            crate::role::Func::Mage => {
                // 每列在射程内的敌人数；列距近者优先，再取该列最前排。
                // 只遍历真正有人的列（列号来自阵位，不是棋盘常量）。
                let mut best: Option<(usize, u8, u8)> = None;
                let cols: Vec<u8> = self
                    .units
                    .iter()
                    .filter(|u| in_reach(u))
                    .map(|u| u.pos.col)
                    .collect();
                for col in cols {
                    let count = self
                        .units
                        .iter()
                        .filter(|u| in_reach(u) && u.pos.col == col)
                        .count();
                    let gap = col.abs_diff(attacker.pos.col);
                    let better = match best {
                        None => true,
                        Some((bc, bg, _)) => count > bc || (count == bc && gap < bg),
                    };
                    if better {
                        best = Some((count, gap, col));
                    }
                }
                let (_, _, col) = best?;
                self.units
                    .iter()
                    .enumerate()
                    .filter(|(_, u)| in_reach(u) && u.pos.col == col)
                    .min_by_key(|(_, u)| (u.pos.row, u.id))
                    .map(|(i, _)| i)
            }
            crate::role::Func::Guard | crate::role::Func::Support | crate::role::Func::Summoner => {
                None
            }
        }
    }

    /// 在射程内挑目标。射程 0（不设限）直接走旧偏好，逐位不变。
    ///
    /// 三档，按优先级：
    /// 1. **功能定位的偏好**（够得着才算）——主将打最残、法师打最密。
    ///    没有功能定位（旧夹具）时跳过这一档，行为逐位不变。
    /// 2. **旧偏好**（同列最前排）若够得着 → 用它。玩家的阵型意图（前排挡、后排射）
    ///    不该被"最近"打乱。
    /// 3. 够不着 → 在够得着的敌人里挑纵深最近的一个。不然会出现
    ///    "旁边站着一个能打的不打，非要去够远处那个"。
    /// 4. 全都够不着 → 挑**全局最近**的当追击目标。这一档决定"往哪个方向走"，
    ///    选错方向会让近战朝一个永远到不了的目标空走一整局。
    ///
    /// 完全确定：并列时按 (纵深, 行, id)，与 `pick_target` 同一套排序口径。
    fn pick_target_in_reach(&self, attacker: &Unit) -> Option<usize> {
        if let Some(preferred) = self.func_preferred(attacker) {
            return Some(preferred);
        }
        let preferred = self.pick_target(attacker)?;
        if attacker.range == 0 || attacker.in_range(&self.units[preferred]) {
            return Some(preferred);
        }
        let mut reach: Option<(i16, u8, u32, usize)> = None;
        let mut near: Option<(i16, u8, u32, usize)> = None;
        let enemy = attacker.side.opposite();
        for (i, u) in self.units.iter().enumerate() {
            if u.side != enemy || !u.alive {
                continue;
            }
            let key = (attacker.distance_to(u), u.pos.row, u.id, i);
            if near.is_none_or(|best| key < best) {
                near = Some(key);
            }
            if attacker.in_range(u) && reach.is_none_or(|best| key < best) {
                reach = Some(key);
            }
        }
        reach.or(near).map(|(_, _, _, i)| i)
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
            // 附着随时间到期。放在同一趟循环里而不是单开一趟：
            // 它同样"按单位、按 dt"推进，而单开一趟就多一次对 `units`
            // 的全量遍历——那种重复在 45 秒上限里不会被注意到，
            // 却会让"附着到底什么时候掉"多出一个更新点。
            if let Some(aura) = &mut u.aura {
                aura.secs -= dt.max(0.0);
                if aura.secs <= 0.0 {
                    u.aura = None;
                }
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

            let Some(target_idx) = self.pick_target_in_reach(&self.units[idx]) else {
                continue;
            };

            // ── 够不着：这次出手改成走位 ──
            //
            // 走位比出手便宜（`rules.advance_cost` < 100），所以这一段**不能**
            // 先扣 100 再把差额补回去：那样在 `atb` 恰好 100 的帧上会先归零，
            // 然后靠"补回 50"形成一个只在边界帧出现的半拍错位。
            // 顺序反过来写——先判、再扣——就没有这个边界。
            if !self.units[idx].in_range(&self.units[target_idx]) {
                let from = self.units[idx].front;
                let aim = self.units[target_idx].front;
                let to = self.units[idx].advance_toward(aim);
                self.units[idx].atb -= self.rules.advance_cost;
                if self.rules.capture_log && to != from {
                    self.log.push(BattleEvent::Advance {
                        tick: self.tick,
                        unit: self.units[idx].id,
                        side: self.units[idx].side,
                        from,
                        to,
                    });
                }
                continue;
            }

            self.units[idx].atb -= 100.0;

            // 行动词条（丹成 / 丰饶）：每次出手自己涨一点。
            // 放在伤害计算之前：这一下手就该吃到这次加成，而不是"下一次才算"。
            if let Some(rule) = crate::synergy::take_hook(&mut self.units[idx], TagWhen::OnAction) {
                crate::synergy::apply_stat(&mut self.units[idx], rule.stat, rule.pct);
                if self.rules.capture_log && rule.stat != TagStat::Heal {
                    self.log.push(BattleEvent::Synergy {
                        tick: self.tick,
                        unit: self.units[idx].id,
                        target: self.units[idx].id,
                        side: self.units[idx].side,
                        tag: rule.tag,
                        depth: 0,
                        pct: rule.pct,
                    });
                }
            }

            // 装备触发（出手前）。放在 pick_target 之后：没有任何可打的目标，
            // 就不该算"出过手"——否则「每 4 击」会在空场里被白白推进。
            let procs = self.units[idx].gear.note_hit();
            self.units[idx].apply_procs(&procs);
            let gear_mult = self.units[idx].gear.take_hit_mult();

            // 借用拆分，三步走，避免同时持有两个可变借用：
            // ① 推进暴击计数（只碰 attacker）——必须真正推进一次，不能只判定
            let crit = self.units[idx].crit.register_hit();

            // ② 计算伤害（只读双方）
            let (dmg, crushed, react) = {
                let attacker = &self.units[idx];
                let target = &self.units[target_idx];
                let crushed = attacker.crushes(target, &self.rules.crushing);
                let crit_mult = if crit { attacker.stats.crit_dmg } else { 1.0 };
                // 相克与碾压同属"外部增伤"，共用 `supp` 这一个乘区。
                // 不为它单开一个参数：`damage()` 的入参一旦多一个，
                // 所有夹具与调用点都要跟着改，而其中大多数根本不关心五行。
                let counter = element_mult(attacker.element, target.element, &self.rules.elements);
                // 元素反应在**伤害计算之前**判定：蒸发是"这一下更疼"，
                // 它必须进 `supp` 才能被减免、被暴击、被穿透正确地处理。
                // 放到结算之后再加一段伤害，就变成了一段不吃减免的真实伤害——
                // 那会让"蒸发"顺带把"真实伤害克坦克"这条对策也偷走。
                let react = if self.rules.reactions.enabled {
                    reaction(attacker.element, target.aura.map(|a| a.element))
                } else {
                    None
                };
                let vapor = if react == Some(ReactionKind::Vaporize) {
                    self.rules.reactions.vapor_mult
                } else {
                    1.0
                };
                let supp = if crushed {
                    self.rules.crushing.damage_mult
                } else {
                    1.0
                } * gear_mult
                    * counter
                    * vapor;
                // 分流点：攻击方走哪条腿，防御方就取对应那一项。
                // 物理 → atk/def，法术 → mag/res，真实 → 高攻 / 0 防再打 `true_mult` 折扣。
                // 三者都只是"取哪两个数 + 要不要打折"，公式本身不变，
                // 所以 cap 与穿透对物理/法术两条腿一视同仁（真伤不吃穿透，因为不吃减免）。
                let kind = attacker.dmg_kind;
                let true_cut = if kind == DamageKind::True {
                    self.rules.true_mult
                } else {
                    1.0
                };
                let dmg = damage(
                    kind.offense(&attacker.stats) * true_cut,
                    kind.resistance(&target.stats),
                    attacker.stats.pen,
                    crit_mult,
                    1.0,
                    supp,
                    &self.rules,
                );
                (dmg, crushed, react)
            };

            // ③ 落伤害（先问免伤，只碰 target）
            let dodged = self.units[target_idx].gear.take_dodge();
            let dmg = if dodged { 0.0 } else { dmg };
            let atk_element = self.units[idx].element;
            // 先取出来：后面持有 `target` 的可变借用，不能再读 `self.rules`。
            let (burst_mult, nurture_pct, aura_secs) = (
                self.rules.reactions.burst_mult,
                self.rules.reactions.nurture_pct,
                self.rules.reactions.aura_secs,
            );

            let target = &mut self.units[target_idx];
            target.hp -= dmg;
            // 爆发：额外补一段伤害，基数是**已经算好的主伤害**。
            // 单独结算而不是折进主伤害，是因为它不该被蒸发同时放大
            // （两者互斥），也不该再吃一次暴击——它就是"再挨一下"。
            let burst = match react {
                Some(ReactionKind::Burst) if !dodged && target.alive => {
                    let extra = dmg * burst_mult;
                    target.hp -= extra;
                    extra
                }
                _ => 0.0,
            };
            let killed = target.hp <= 0.0;
            if killed {
                target.hp = 0.0;
                target.alive = false;
            }
            let hp_left = target.hp;

            // 命中词条（霜蚀）：把减益落到被打的那个身上。
            // 死者不再吃减益——给一具尸体挂减速只会让战报多一行没人看得懂的字。
            if !killed
                && let Some(rule) = crate::synergy::take_hook(&mut self.units[idx], TagWhen::OnHit)
            {
                crate::synergy::apply_stat(&mut self.units[target_idx], rule.stat, rule.pct);
                if self.rules.capture_log {
                    self.log.push(BattleEvent::Synergy {
                        tick: self.tick,
                        unit: self.units[idx].id,
                        target: self.units[target_idx].id,
                        side: self.units[idx].side,
                        tag: rule.tag,
                        depth: 0,
                        pct: rule.pct,
                    });
                }
            }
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

            // ④ 元素反应落地：附着写/清、滋生回血、战报。
            //
            // 顺序是"先攻击、再反应"：战报读起来是"这一下打成什么样 →
            // 附带的元素反应是什么"。反过来读像"元素先反应、伤害后到"，
            // 而实际不是这样。
            //
            // 闪避不附着：一根没打中的箭不该在身上留下水渍。
            // 这条也让"闪避"这条装备触发顺带对反应免疫，不需要单独处理。
            if !dodged && let (Some(kind), Some(element)) = (react, atk_element) {
                // 反应**吃掉**附着，只有单纯附着才把元素挂上去。
                // 详见 `reaction()` 上关于"为什么反应消耗附着"的说明。
                self.units[target_idx].aura = if killed {
                    None
                } else {
                    match kind {
                        ReactionKind::Attach => Some(Aura {
                            element,
                            secs: aura_secs,
                        }),
                        _ => None,
                    }
                };

                // 滋生：攻击者按**自身最大生命**的比例回血，不按伤害比例。
                // 按伤害算会变成"打得越狠回得越多"，一个爆发队能靠相生反应
                // 永续续航——那是另一条规则，不是"相生"。
                let heal = if kind == ReactionKind::Nurture {
                    let u = &mut self.units[idx];
                    let before = u.hp;
                    u.hp = (u.hp + u.stats.max_hp * nurture_pct).min(u.stats.max_hp);
                    u.hp - before
                } else {
                    0.0
                };
                let amount = if kind == ReactionKind::Nurture {
                    heal
                } else {
                    burst
                };

                if self.rules.capture_log {
                    self.log.push(BattleEvent::Reaction {
                        tick: self.tick,
                        attacker: self.units[idx].id,
                        target: self.units[target_idx].id,
                        side: self.units[idx].side,
                        kind,
                        element,
                        amount,
                    });
                }
            }

            if killed {
                // 击杀触发：先结算攻击者，再记战报（战报不该依赖触发结果）
                let kill_procs = self.units[idx].gear.note_kill();
                self.units[idx].apply_procs(&kill_procs);

                // 击杀词条（布道）：回血/增益落到击杀者自己身上。
                if let Some(rule) = crate::synergy::take_hook(&mut self.units[idx], TagWhen::OnKill)
                {
                    crate::synergy::apply_stat(&mut self.units[idx], rule.stat, rule.pct);
                    if self.rules.capture_log {
                        self.log.push(BattleEvent::Synergy {
                            tick: self.tick,
                            unit: self.units[idx].id,
                            target: self.units[idx].id,
                            side: self.units[idx].side,
                            tag: rule.tag,
                            depth: 0,
                            pct: rule.pct,
                        });
                    }
                }

                // 阵亡词条（献祭）：死者把最后一笔加成留给友军。
                // 顺序放在死亡战报之前，因为战报的语义是"这一帧发生了什么"，
                // 而"献祭加成"与"死亡"发生在同一帧。
                if let Some(rule) =
                    crate::synergy::take_hook(&mut self.units[target_idx], TagWhen::Death)
                {
                    let side = self.units[target_idx].side;
                    let mut events = Vec::new();
                    for i in 0..self.units.len() {
                        if self.units[i].side == side && self.units[i].alive {
                            crate::synergy::apply_stat(&mut self.units[i], rule.stat, rule.pct);
                            events.push(BattleEvent::Synergy {
                                tick: self.tick,
                                unit: self.units[target_idx].id,
                                target: self.units[i].id,
                                side,
                                tag: rule.tag,
                                depth: 0,
                                pct: rule.pct,
                            });
                        }
                    }
                    if self.rules.capture_log {
                        self.log.extend(events);
                    }
                }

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
            advance_cost: 50.0,
            true_mult: 0.62,
            // 夹具**关掉**反应：它是一堆"伤害该等于多少"的定点断言，
            // 而反应会让第二下打出不同的数。反应本身由 `反应` 那几条测。
            reactions: Reactions {
                enabled: false,
                aura_secs: 6.0,
                burst_mult: 0.45,
                vapor_mult: 1.30,
                nurture_pct: 0.04,
            },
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

    // ── 射程与走位（2026-12-07）──────────────────────────

    /// 纵深轴的三条锚点。射程的一切判断都建在这三个数上，
    /// 它们错一位，整场战斗的"贴脸"就变成"穿过对方"。
    #[test]
    fn 双方前排相邻但不重叠() {
        assert_eq!(Unit::front_of(Side::Player, 0), 0);
        assert_eq!(Unit::front_of(Side::Player, 2), -2);
        assert_eq!(Unit::front_of(Side::Enemy, 0), 1);
        assert_eq!(Unit::front_of(Side::Enemy, 2), 3);
        let mine = unit(1, Side::Player, 1, BoardPos::new(0, 0));
        let foe = unit(2, Side::Enemy, 1, BoardPos::new(0, 0));
        assert_eq!(mine.distance_to(&foe), 1, "双方前排相距一格");
    }

    /// 射程外：这一次出手改成走位，不产生攻击。
    #[test]
    fn 够不着就先走过去再打() {
        let melee = unit(1, Side::Player, 100, BoardPos::new(2, 0)).with_range(1);
        let foe = unit(100, Side::Enemy, 100, BoardPos::new(0, 0));
        let mut b = Battle::new(vec![melee, foe], rules());
        let me = b.index_of(1).expect("玩家在场");
        assert_eq!(b.units[me].front, -2, "后排起手");

        let dt = 1.0 / rules().tick_hz;
        // ① 第一帧：够不着 → 前进一步，扣走位代价，不出手
        b.units[me].atb = 100.0;
        b.step(dt);
        assert_eq!(b.units[me].front, -1, "朝敌人推了一格");
        // 这一帧先充了 0.8（ATK_SPEED × 1 帧），再扣 50——所以是 50.8 而不是 50。
        // 断在一个窄区间里而不是等值：等值会把"充能的那一点点"也算成实现细节，
        // 改攻速或帧率时这条测试会红，而它想钉的是"走位扣半轮"这件事。
        assert!(
            (b.units[me].atb - 50.0).abs() < 1.5,
            "走位扣半轮，实际 {}",
            b.units[me].atb
        );
        assert!(
            !b.log
                .iter()
                .any(|e| matches!(e, BattleEvent::Attack { .. })),
            "射程外不该打出伤害"
        );
        assert!(
            b.log
                .iter()
                .any(|e| matches!(e, BattleEvent::Advance { unit: 1, .. })),
            "走位要进战报，表现层只有这一个位置来源"
        );

        // ② 再走一格：与前排敌人相邻，够得着了
        b.units[me].atb = 100.0;
        b.step(dt);
        assert_eq!(b.units[me].front, 0);

        // ③ 贴脸之后才开打
        b.units[me].atb = 100.0;
        b.step(dt);
        assert!(
            b.log
                .iter()
                .any(|e| matches!(e, BattleEvent::Attack { attacker: 1, .. })),
            "进入射程后必须真的出手"
        );
    }

    /// 射程内：一步都不走，与射程上线之前逐字相同。
    #[test]
    fn 射程内立刻开打() {
        let ranger = unit(1, Side::Player, 100, BoardPos::new(2, 0)).with_range(3);
        let foe = unit(100, Side::Enemy, 100, BoardPos::new(0, 0));
        let mut b = Battle::new(vec![ranger, foe], rules());
        let me = b.index_of(1).expect("玩家在场");
        b.units[me].atb = 100.0;
        b.step(1.0 / rules().tick_hz);
        assert_eq!(b.units[me].front, -2, "远程不挪窝");
        assert!(
            b.log
                .iter()
                .any(|e| matches!(e, BattleEvent::Attack { attacker: 1, .. })),
            "够得着就该直接打"
        );
    }

    /// 哨兵：`range == 0` 的旧夹具永远"够得着"，一步都不走。
    ///
    /// 这条是量具与历史基线的护栏：射程是新增机制，没接入它的单位
    /// 必须与本轮之前逐位相同，否则"读数变了"就无法归因。
    #[test]
    fn 没设射程的单位一步不动() {
        let plain = unit(1, Side::Player, 100, BoardPos::new(2, 0));
        assert_eq!(plain.range, 0);
        let foe = unit(100, Side::Enemy, 100, BoardPos::new(0, 0));
        let mut b = Battle::new(vec![plain, foe], rules());
        let me = b.index_of(1).expect("玩家在场");
        b.units[me].atb = 100.0;
        b.step(1.0 / rules().tick_hz);
        assert_eq!(b.units[me].front, -2, "没设射程就不该有走位");
        assert!(
            b.log
                .iter()
                .any(|e| matches!(e, BattleEvent::Attack { attacker: 1, .. })),
            "range 0 的语义是「不设限」，不是「够不着」"
        );
    }

    /// 同列偏好打不到时，改打够得着的那个；而不是傻等着走位。
    #[test]
    fn 够得着的优先于同列偏好() {
        let me = unit(1, Side::Player, 100, BoardPos::new(0, 1)).with_range(2);
        // 同列（col 1）在后排、远；侧翼（col 0）在前排、近
        let far = unit(2, Side::Enemy, 100, BoardPos::new(2, 1));
        let near = unit(3, Side::Enemy, 100, BoardPos::new(0, 0));
        let b = Battle::new(vec![me, far, near], rules());
        let ai = b.index_of(1).expect("玩家在场");
        let ti = b.pick_target_in_reach(&b.units[ai]).expect("应有目标");
        assert_eq!(
            b.units[ti].id, 3,
            "同列那个隔着两排够不着，该先打侧翼能打到的"
        );
    }

    /// 全都够不着时，朝**最近**的敌人走，不是朝同列那个走。
    #[test]
    fn 全都够不着就追最近的() {
        let me = unit(1, Side::Player, 100, BoardPos::new(2, 1)).with_range(1);
        let far = unit(2, Side::Enemy, 100, BoardPos::new(2, 1)); // 同列，纵深更远
        let near = unit(3, Side::Enemy, 100, BoardPos::new(0, 0)); // 不同列，更近
        let b = Battle::new(vec![me, far, near], rules());
        let ai = b.index_of(1).expect("玩家在场");
        let ti = b.pick_target_in_reach(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 3, "追最近的，别追同列最远的");
    }

    /// 走位最多到贴脸，不会穿到对方背后。
    #[test]
    fn 前进最多走到贴脸() {
        let mut me = unit(1, Side::Player, 100, BoardPos::new(0, 0)).with_range(1);
        let foe = unit(2, Side::Enemy, 100, BoardPos::new(0, 0));
        me.front = -1;
        // 已经越过目标（front 在目标另一侧）：不许再动
        me.front = 5;
        assert_eq!(me.advance_toward(foe.front), 5, "越过之后不该瞬移到对面");
        // 相邻：不动
        me.front = 0;
        assert_eq!(me.advance_toward(foe.front), 0, "贴脸就停");
        // 距离 2：走一格
        me.front = -1;
        assert_eq!(me.advance_toward(foe.front), 0);
    }

    /// 前进代价越界要被加载期挡住。
    #[test]
    fn 走位代价必须落在半轮以内() {
        for bad in [0.0, -1.0, 100.5, f32::NAN] {
            let mut r = rules();
            r.advance_cost = bad;
            assert_eq!(
                r.validate(),
                Err(RulesError::InvalidAdvanceCost),
                "cost = {bad} 应被拒"
            );
        }
        let mut ok = rules();
        ok.advance_cost = 100.0;
        assert!(ok.validate().is_ok(), "100 是合法上限（走一步 = 少一轮）");
    }

    // ── 战斗定位（距离 / 伤害 / 功能，2026-12-07）────────────────

    /// 主将优先收割残血，哪怕那个目标不在自己同一列。
    ///
    /// 这一条是"主将"这个功能定位在战斗里的全部含义。若它退回旧口径，
    /// 卡面写着"主将"而打起来和坦克一样挑人，定位就成了纯装饰。
    #[test]
    fn 主将优先收割残血() {
        let me = unit(1, Side::Player, 100, BoardPos::new(0, 1))
            .with_range(3)
            .with_func(Some(crate::role::Func::Carry));
        let full = unit(2, Side::Enemy, 100, BoardPos::new(0, 1));
        let mut hurt = unit(3, Side::Enemy, 100, BoardPos::new(1, 0));
        hurt.hp = hurt.stats.max_hp * 0.2;
        let b = Battle::new(vec![me, full, hurt], rules());
        let ai = b.index_of(1).expect("玩家在场");
        let ti = b.pick_target_in_reach(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 3, "同列满血 vs 侧翼残血：主将打残血");
    }

    /// 法师优先打**最密的一列**。
    #[test]
    fn 法师优先打最密的一列() {
        let me = unit(1, Side::Player, 100, BoardPos::new(0, 1))
            .with_range(3)
            .with_func(Some(crate::role::Func::Mage));
        // 左列三人（col 0，行 0/1/2），右列一人（col 1，行 0）
        let a = unit(2, Side::Enemy, 100, BoardPos::new(0, 0));
        let b2 = unit(3, Side::Enemy, 100, BoardPos::new(1, 0));
        let c = unit(4, Side::Enemy, 100, BoardPos::new(2, 0));
        let lone = unit(5, Side::Enemy, 100, BoardPos::new(0, 1));
        let b = Battle::new(vec![me, a, b2, c, lone], rules());
        let ai = b.index_of(1).expect("玩家在场");
        let ti = b.pick_target_in_reach(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 2, "三人的那一列，取最前排");
    }

    /// 没有功能定位时，选靶**逐位不变**（旧夹具、历史基线的护栏）。
    #[test]
    fn 没有定位就走旧选靶() {
        let me = unit(1, Side::Player, 100, BoardPos::new(0, 1)).with_range(3);
        let full = unit(2, Side::Enemy, 100, BoardPos::new(0, 1));
        let mut hurt = unit(3, Side::Enemy, 100, BoardPos::new(1, 0));
        hurt.hp = hurt.stats.max_hp * 0.2;
        let b = Battle::new(vec![me, full, hurt], rules());
        let ai = b.index_of(1).expect("玩家在场");
        let ti = b.pick_target_in_reach(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 2, "旧口径：同列最前排，不看血量");
    }

    /// 功能定位**不依赖射程是否被配置**。
    ///
    /// 2026-12-07 的 bug：`func_preferred` 里写了"射程 0 就跳过"，
    /// 于是任何只设定位、不设射程的调用点（量具就是）都会静默丢掉整条轴。
    /// 症状很隐蔽：卡面写着"主将"，打起来挑人与坦克无异，而没有任何断言会红。
    /// `range == 0` 的语义是"够得着任何人"，所以它必须与"设了 3"走同一条选靶。
    #[test]
    fn 功能定位不依赖射程() {
        let me = unit(1, Side::Player, 100, BoardPos::new(0, 1))
            .with_func(Some(crate::role::Func::Carry));
        assert_eq!(me.range, 0, "本夹具刻意不设射程");
        let full = unit(2, Side::Enemy, 100, BoardPos::new(0, 1));
        let mut hurt = unit(3, Side::Enemy, 100, BoardPos::new(1, 0));
        hurt.hp = hurt.stats.max_hp * 0.2;
        let b = Battle::new(vec![me, full, hurt], rules());
        let ai = b.index_of(1).expect("玩家在场");
        let ti = b.pick_target_in_reach(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 3, "射程不设限时，主将照样打残血");
    }

    /// 真实伤害无视减免，按 `true_mult` 打折。
    ///
    /// 对手双防 900（减免已封顶 75%）：物理只打 25，真伤打 62。
    /// "真伤克坦克"就是这两个数之间的关系，不是一句卡面文案。
    #[test]
    fn 真实伤害无视减免但打折() {
        let heavy = |kind| {
            let me = unit(1, Side::Player, 100, BoardPos::new(0, 0)).with_damage_kind(kind);
            let mut foe = unit(2, Side::Enemy, 100, BoardPos::new(0, 1));
            foe.stats.def = 900.0;
            foe.stats.res = 900.0;
            foe.stats.max_hp = 100_000.0;
            foe.hp = foe.stats.max_hp;
            let mut b = Battle::new(vec![me, foe], rules());
            for _ in 0..2000 {
                if b.step(0.05) {
                    break;
                }
            }
            b.log
                .iter()
                .find_map(|e| match e {
                    BattleEvent::Attack { damage, .. } => Some(*damage),
                    _ => None,
                })
                .expect("至少打了一下")
        };
        let physical = heavy(DamageKind::Physical);
        let real = heavy(DamageKind::True);
        assert!(
            (physical - 25.0).abs() < 1e-3,
            "物理应被减免到 25，实际 {physical}"
        );
        assert!((real - 62.0).abs() < 1e-3, "真伤应为 100×0.62，实际 {real}");
        assert!(real > physical);
    }

    // ── 五行相生与连锁反应 ──────────────────────────────────

    /// 相生与相克互为补集：五个元素两两组合共 10 对，每一对**必然**
    /// 落在"克"或"生"上，不存在"既不克也不生"的第三种关系。
    ///
    /// 这条钉的是 `reaction()` 里没有兜底分支这件事。若哪天补一个元素，
    /// 这条测试会立刻炸——而补元素时**没人会记得**去看反应函数。
    #[test]
    fn 任意两元素都有反应() {
        let all = Element::ALL;
        for (i, &a) in all.iter().enumerate() {
            for &b in &all[i + 1..] {
                let related = a.beats() == b || b.beats() == a;
                let feeding = a.feeds() == b || b.feeds() == a;
                assert!(
                    related ^ feeding,
                    "{a:?} 与 {b:?} 的关系不唯一（克 {related} / 生 {feeding}）——\
                     五行里一对元素只能有一条边"
                );
                assert!(
                    reaction(Some(a), Some(b)).is_some_and(ReactionKind::is_reaction),
                    "{a:?} 撞上 {b:?} 的附着应当有反应"
                );
            }
        }
    }

    /// 相生与相克都是互逆函数——改一行的生关系会悄悄变成两行。
    #[test]
    fn 相生与相克各自互逆() {
        for e in Element::ALL {
            assert_eq!(e.feeds().fed_by(), e, "生/被生不是互逆：{e:?}");
            assert_ne!(e.feeds(), e, "元素不能生自己");
            assert_ne!(e.beats(), e, "元素不能克自己");
            assert_ne!(e.feeds(), e.beats(), "{e:?} 生与克不能是同一个");
        }
    }

    /// 三种反应各自对应哪种关系。
    #[test]
    fn 反应类型按关系分派() {
        // 金克木：金打木附着 = 爆发，木打金附着 = 蒸发。
        assert_eq!(
            reaction(Some(Element::Metal), Some(Element::Wood)),
            Some(ReactionKind::Burst)
        );
        assert_eq!(
            reaction(Some(Element::Wood), Some(Element::Metal)),
            Some(ReactionKind::Vaporize)
        );
        // 金生水：相生 = 滋生，方向无关。
        assert_eq!(
            reaction(Some(Element::Metal), Some(Element::Water)),
            Some(ReactionKind::Nurture)
        );
        assert_eq!(
            reaction(Some(Element::Water), Some(Element::Metal)),
            Some(ReactionKind::Nurture)
        );
        // 同元素 = 刷新附着，不是反应。
        assert_eq!(
            reaction(Some(Element::Fire), Some(Element::Fire)),
            Some(ReactionKind::Attach)
        );
        // 目标干净 = 附着。
        assert_eq!(
            reaction(Some(Element::Fire), None),
            Some(ReactionKind::Attach)
        );
        // 攻击者没有五行 = 什么都不发生（旧单位不会被这条机制影响）。
        assert_eq!(reaction(None, Some(Element::Fire)), None);
    }

    /// 第一击给目标挂上**攻击者**的元素。
    ///
    /// 这是整套反应的起点：附着记的是"谁打上去的"，不是"被打的人本来是什么"。
    /// 若记成后者，金系打木系敌人会立刻爆发——那等于把已有的相克乘区
    /// 再叠一次，相克就从 +15% 变成 +60%，而这件事在面板上看不出来。
    #[test]
    fn 第一击挂上攻击者的元素() {
        let mut r = rules();
        r.reactions.enabled = true;
        let a = Unit::new(1, Side::Player, 100, base(), BoardPos::new(0, 0))
            .with_element(Some(Element::Metal));
        let b = Unit::new(100, Side::Enemy, 100, base(), BoardPos::new(0, 0))
            .with_element(Some(Element::Wood));
        let mut battle = Battle::new(vec![a, b], r);
        let ai = battle.index_of(1).expect("玩家在阵中");
        let ti = battle.index_of(100).expect("敌人在阵中");
        battle.units[ai].atb = 100.0;
        battle.step(1.0 / 60.0);

        let kinds: Vec<_> = battle
            .log
            .iter()
            .filter_map(|e| match e {
                BattleEvent::Reaction { kind, element, .. } => Some((*kind, *element)),
                _ => None,
            })
            .collect();
        assert_eq!(kinds, vec![(ReactionKind::Attach, Element::Metal)]);
        assert_eq!(
            battle.units[ti].aura.map(|a| a.element),
            Some(Element::Metal),
            "挂上去的必须是攻击者的五行"
        );
    }

    /// 第二名队友接上不同元素 → 爆发，且附着被吃掉。
    ///
    /// # 为什么要三个人
    ///
    /// 附着记的是攻击者的元素，所以同一个人重复打同一个目标永远是同元素
    /// （`Attach` 刷新）。反应只在**不同元素的队友交替打同一个目标**时发生——
    /// 这正是这条机制要奖励的东西：队伍凑五行，不是单人堆数值。
    #[test]
    fn 不同元素接上会爆发并吃掉附着() {
        let mut r = rules();
        r.reactions.enabled = true;
        let wood = Unit::new(1, Side::Player, 100, base(), BoardPos::new(0, 0))
            .with_element(Some(Element::Wood));
        let metal = Unit::new(2, Side::Player, 100, base(), BoardPos::new(0, 1))
            .with_element(Some(Element::Metal));
        let foe = Unit::new(100, Side::Enemy, 100, base(), BoardPos::new(0, 0));
        let mut battle = Battle::new(vec![wood, metal, foe], r);
        let mi = battle.index_of(2).expect("金系队友在阵中");
        let ti = battle.index_of(100).expect("敌人在阵中");

        // 木系队友已经给敌人挂上了木。
        battle.units[ti].aura = Some(Aura {
            element: Element::Wood,
            secs: 6.0,
        });
        let hp_before = battle.units[ti].hp;

        battle.units[mi].atb = 100.0;
        battle.step(1.0 / 60.0);

        let burst = battle
            .log
            .iter()
            .find_map(|e| match e {
                BattleEvent::Reaction {
                    kind,
                    amount,
                    element,
                    ..
                } if *kind == ReactionKind::Burst => Some((*element, *amount)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("金打木附着应当爆发"));
        assert_eq!(burst.0, Element::Metal);
        assert!(burst.1 > 0.0, "爆发必须真的补了伤害");
        // 主伤害 + 爆发，两者一起掉血。
        assert!(hp_before - battle.units[ti].hp > 0.0, "目标应当掉血");
        // 反应吃掉附着：否则木系队友再补一下又能爆发，节奏变成"只要换人就能一直爆"。
        assert!(
            battle.units[ti].aura.is_none(),
            "反应会吃掉附着——否则同一个人可以一直反应"
        );
    }

    /// 蒸发让**主伤害**变大（而不是额外补一段）。
    ///
    /// 用同一套夹具打两场：一场目标带金附着、一场干净，比较主伤害。
    /// 写死倍率会让每次调平衡都要改测试，而那不是这条测试要守的东西。
    #[test]
    fn 蒸发让主伤害变大() {
        let mut r = rules();
        r.reactions.enabled = true;
        let run = |aura: Option<Element>| {
            let wood = Unit::new(1, Side::Player, 100, base(), BoardPos::new(0, 0))
                .with_element(Some(Element::Wood));
            let foe = Unit::new(100, Side::Enemy, 100, base(), BoardPos::new(0, 0));
            let mut battle = Battle::new(vec![wood, foe], r);
            let ai = battle.index_of(1).expect("玩家在阵中");
            let ti = battle.index_of(100).expect("敌人在阵中");
            battle.units[ti].aura = aura.map(|element| Aura { element, secs: 6.0 });
            battle.units[ai].atb = 100.0;
            battle.step(1.0 / 60.0);
            let kinds: Vec<_> = battle
                .log
                .iter()
                .filter_map(|e| match e {
                    BattleEvent::Reaction { kind, .. } => Some(*kind),
                    _ => None,
                })
                .collect();
            (attack_damage(&battle), kinds)
        };

        let (plain, plain_kinds) = run(None);
        // 木打金附着：附着元素（金）克新元素（木）→ 蒸发。
        let (vapor, kinds) = run(Some(Element::Metal));
        assert_eq!(plain_kinds, vec![ReactionKind::Attach]);
        assert_eq!(kinds, vec![ReactionKind::Vaporize], "木打金附着应当是蒸发");
        assert!(
            vapor > plain * 1.1,
            "蒸发之后伤害该明显更高：干净 {plain:.1}，蒸发 {vapor:.1}"
        );
    }

    /// 关掉 Reaction 时，附着不建立、行为与接线之前逐位相同。
    #[test]
    fn 关闭反应时什么都不发生() {
        let r = rules(); // enabled: false
        let a = Unit::new(1, Side::Player, 100, base(), BoardPos::new(0, 0))
            .with_element(Some(Element::Metal));
        let b = Unit::new(100, Side::Enemy, 100, base(), BoardPos::new(0, 0))
            .with_element(Some(Element::Wood));
        let mut battle = Battle::new(vec![a, b], r);
        let ai = battle.index_of(1).expect("玩家在阵中");
        let ti = battle.index_of(100).expect("敌人在阵中");
        battle.units[ai].atb = 100.0;
        battle.step(1.0 / 60.0);
        assert!(battle.units[ti].aura.is_none(), "关闭时不该留下附着");
        assert!(
            !battle
                .log
                .iter()
                .any(|e| matches!(e, BattleEvent::Reaction { .. })),
            "关闭时不该有任何反应事件"
        );
    }

    /// 附着会随时间过期——否则一个单位离场后，目标身上的印记永远在。
    #[test]
    fn 附着到期自动消失() {
        let mut r = rules();
        r.reactions.enabled = true;
        r.reactions.aura_secs = 1.0;
        let a = Unit::new(1, Side::Player, 100, base(), BoardPos::new(0, 0))
            .with_element(Some(Element::Metal));
        let b = Unit::new(100, Side::Enemy, 100, base(), BoardPos::new(0, 0));
        let mut battle = Battle::new(vec![a, b], r);
        let ai = battle.index_of(1).expect("玩家在阵中");
        let ti = battle.index_of(100).expect("敌人在阵中");
        battle.units[ai].atb = 100.0;
        battle.step(1.0 / 60.0);
        assert!(battle.units[ti].aura.is_some());
        // 推 1.2 秒（分两步，避免一步跨过超时）。
        battle.step(0.6);
        battle.step(0.6);
        assert!(
            battle.units[ti].aura.is_none(),
            "附着应当在 aura_secs 之后消失"
        );
    }

    /// 反应参数越界必须在加载期被挡住。
    ///
    /// 只有 `enabled` 时才校验：关掉的那一段不参与计算，
    /// 于是历史配置里写歪的旧值不该被新规则拦住。
    #[test]
    fn 反应参数越界被拒() {
        let mut r = rules();
        r.reactions.enabled = true;
        r.reactions.vapor_mult = 1.0;
        assert_eq!(r.validate(), Err(RulesError::InvalidReactions));
        r.reactions.vapor_mult = 1.3;
        r.reactions.aura_secs = 0.0;
        assert_eq!(r.validate(), Err(RulesError::InvalidReactions));
        r.reactions.aura_secs = 6.0;
        r.reactions.nurture_pct = 1.0;
        assert_eq!(r.validate(), Err(RulesError::InvalidReactions));
        // 关掉之后同样的歪值不该报错。
        r.reactions.enabled = false;
        r.reactions.nurture_pct = 1.0;
        assert_eq!(r.validate(), Ok(()));
    }

    /// 玩家（id 1）最后一次出手的伤害——用来比较自己前后两次。
    fn attack_damage(battle: &Battle) -> f32 {
        battle
            .log
            .iter()
            .rev()
            .find_map(|e| match e {
                BattleEvent::Attack {
                    attacker, damage, ..
                } if *attacker == 1 => Some(*damage),
                _ => None,
            })
            .expect("战报里应有玩家出手的 Attack")
    }

    /// 真伤折扣越界（≥1 或 ≤0）必须在加载期被挡住。
    #[test]
    fn 真伤折扣必须小于一() {
        for bad in [0.0, -0.5, 1.0, 1.5, f32::NAN] {
            let mut r = rules();
            r.true_mult = bad;
            assert_eq!(
                r.validate(),
                Err(RulesError::InvalidTrueMult),
                "true_mult = {bad} 应被拒"
            );
        }
    }
}
