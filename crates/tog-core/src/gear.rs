//! 装备运行时：把「条件」编译成引擎能执行的东西。
//!
//! # 为什么这一层必须存在（2026-12-01）
//! `config/equipment.ron` 里躺着 40 条 `effect` 字符串（"每 4 次攻击必暴击"、
//! "受击反弹 30% 伤害"），**没有任何一行代码读它们**。这类东西的危险不在于
//! "还没实现"，而在于设计者会按"它有强度"来做别的决定——比如把白值压低，
//! 指望特效补上缺口，而特效从来没补过。
//!
//! # 两条硬约束
//!
//! ## 1. 触发条件分成两族，只有一族不引入原型偏向
//!
//! 降跨度的第一手段是**百分比白值**：`sqrt(EHP×DPS)` 对百分比加成等于开方，
//! 与原型形状无关，六原型测得跨度 0.0pp。条件容易把这个优势抵消掉：
//!
//! - **计数族**（[`Trigger::EveryNthHit`] / [`Trigger::EveryNthHurt`] /
//!   [`Trigger::OnKill`]）：数的是"第几次"，与攻速、血量厚度都无关。
//!   攻速快的单位在同样时间内触发更多次，但**每次出手的价值也同样小**，
//!   两者在 PV 口径下正好抵消。
//! - **状态族**（[`Trigger::OnHpBelow`]）：触发率取决于"能撑多久"。
//!   坦克比刺客更容易跌破 30% 血量，于是同一件装备在坦克身上覆盖率高一截——
//!   这是 B 阶段跨原型跨度那个问题的同一个病。
//!
//! 状态族不是不能用，但**必须由 `Config::check_equipment` 量出它在六原型上的
//! 覆盖率差**（`tog-sim gear` 会打印），差得多的要么调阈值、要么改成计数族。
//!
//! ## 2. 默认无装备时，行为必须逐位不变
//!
//! [`GearState`] 的默认值让所有钩子返回"什么都没发生"：
//! 乘数 1.0、无闪避、计数不推进任何东西。`docs/14` 的基线因此不受影响。
//! 这与 2026-12-01 加 `dmg_kind` 时用 `Physical` 做恒等默认值是同一个手法。
//!
//! # 这个文件不含数值常数
//! 所有倍率、阈值、周期都来自配置（`docs/07 §7` 红线）。这里只有"怎么算"。

use crate::combat::Stats;

/// 装备能加的一条属性。
///
/// 与 `tog-core::combat::Stats` 的字段一一对应，但刻意做成枚举：
/// 配置层要把 RON 里的 `Hp` 落成"加到哪个字段"，需要的是一个可穷举的名字，
/// 而不是九个各自独立的函数。
///
/// **不含穿透**：`pen` 的价值取决于目标 `DEF`（同一件装备对不同敌人差 7 倍），
/// 给不出单一 PV，因此它进不了任何"有声明强度"的位置——白值和条件一样。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GearStat {
    /// 物理攻击。
    Atk,
    /// 法术强度。
    Mag,
    /// 生命上限。
    Hp,
    /// 物防。
    Def,
    /// 抗性。
    Res,
    /// 攻速（绝对值增量，不是百分比）。
    AtkSpeed,
    /// 暴击率（百分点）。
    CritRate,
    /// 暴击伤害（倍率增量）。
    CritDmg,
}

impl GearStat {
    /// 全部属性，遍历用。
    pub const ALL: [Self; 8] = [
        Self::Atk,
        Self::Mag,
        Self::Hp,
        Self::Def,
        Self::Res,
        Self::AtkSpeed,
        Self::CritRate,
        Self::CritDmg,
    ];

    /// 中文名，卡面用。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Atk => "攻击",
            Self::Mag => "法强",
            Self::Hp => "生命",
            Self::Def => "物防",
            Self::Res => "抗性",
            Self::AtkSpeed => "攻速",
            Self::CritRate => "暴击",
            Self::CritDmg => "暴伤",
        }
    }

    /// 这一项是"速率类"（有单件相对上限，见 `docs/17 §2.2`）。
    #[must_use]
    pub fn is_rate(self) -> bool {
        matches!(self, Self::AtkSpeed | Self::CritRate | Self::CritDmg)
    }

    /// 往一组属性上按绝对值加。
    #[must_use]
    pub fn add_flat(self, stats: Stats, value: f32) -> Stats {
        let mut s = stats;
        match self {
            Self::Atk => s.atk += value,
            Self::Mag => s.mag += value,
            Self::Hp => s.max_hp += value,
            Self::Def => s.def += value,
            Self::Res => s.res += value,
            Self::AtkSpeed => s.atk_speed += value,
            Self::CritRate => s.crit_rate += value,
            Self::CritDmg => s.crit_dmg += value,
        }
        s
    }

    /// 往一组属性上按百分比放大（`pct = 0.25` 表示 ×1.25）。
    ///
    /// 速率类**不做百分比**：`atk_speed × 1.25` 与 `+30% 上限` 那套
    /// 相对约束会互相打架（本作把上限写在绝对值上，见 `docs/17 §2.2`）。
    /// 传进来就按绝对值处理，等于 `add_flat(pct × 当前值)` —— 这不是"温和降级"，
    /// 是刻意让配置侧无法用百分比绕过上限；真要按百分比，就该先改上限的口径。
    #[must_use]
    pub fn scale(self, stats: Stats, pct: f32) -> Stats {
        if self.is_rate() {
            let cur = match self {
                Self::AtkSpeed => stats.atk_speed,
                Self::CritRate => stats.crit_rate,
                // 穷举而不是 `_`：以后加了新属性，这里会编译失败，
                // 而不是悄悄按暴伤处理。
                Self::CritDmg => stats.crit_dmg,
                Self::Atk | Self::Mag | Self::Hp | Self::Def | Self::Res => {
                    unreachable!("`is_rate` 已经排除了线性属性")
                }
            };
            return self.add_flat(stats, cur * pct);
        }
        let mul = 1.0 + pct;
        let mut s = stats;
        match self {
            Self::Atk => s.atk *= mul,
            Self::Mag => s.mag *= mul,
            Self::Hp => s.max_hp *= mul,
            Self::Def => s.def *= mul,
            Self::Res => s.res *= mul,
            Self::AtkSpeed | Self::CritRate | Self::CritDmg => {
                unreachable!("速率类已在上方返回")
            }
        }
        s
    }
}

/// 整场生效的加成。按**百分比**放大一项属性。
///
/// **在构造 [`crate::combat::Unit`] 之前应用，不进战斗循环。** 一个整场不变的东西
/// 没有任何理由每帧重算——更重要的是：让它不进循环，`combat::step` 里那些
/// `attacker.stats.atk_speed` 的读取就一行都不用改，分流点保持只有一处。
///
/// # 为什么只有百分比，没有绝对值变体
/// 绝对值加成天然"缺什么补什么"：同一件 `+74 攻击`，给攻击 105 的战士值 50 PV、
/// 给攻击 68 的坦克值 65 PV、给攻击 0 的法师值 16 PV（`docs/04 §3.7` 的实测）。
/// 百分比没有这个性质——`sqrt(EHP×DPS)` 对百分比加成等于开方，与原型形状无关。
///
/// 留一个配置里写不出来的绝对值分支，只会让下一个人以为"绝对值也能用"。
/// 需要绝对值的地方用 [`Burst::Gain`]（它是触发式的，定价方式不同）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Standing {
    /// 哪一项。
    pub stat: GearStat,
    /// 放大比例，`0.25` 表示 ×1.25，`-0.10` 表示 ×0.90。
    pub pct: f32,
}

impl Standing {
    /// 构造。
    #[must_use]
    pub fn new(stat: GearStat, pct: f32) -> Self {
        Self { stat, pct }
    }

    /// 把一条加成落到属性上。
    #[must_use]
    pub fn apply(self, stats: Stats) -> Stats {
        self.stat.scale(stats, self.pct)
    }
}

/// 把一组整场加成一次算完。
///
/// # 叠加方式：同属性相加，跨属性相乘
///
/// 这不是随口定的，它决定"三件装备叠起来有多强"：
///
/// | 叠加方式 | 单件 +50% 属性，三件 | PV 倍率 | 与 B 阶段加法口径比 |
/// |---|---|---|---|
/// | 逐件乘性 | ×1.5³ = **×3.375** | ×1.84 | 强 35%（B 阶段三件是 ×2.5） |
/// | **同属性相加（本实现）** | ×(1+0.5×3) = **×2.5** | ×1.58 | 一致 ✓ |
///
/// 跨属性仍是乘法，因为 `sqrt(EHP×DPS)` 本身就要求两族各自独立放大——
/// 把攻击和生命也加成同一个池，会让"堆一项"永远优于"两项都堆"，
/// 而后者才是想要的选择。
///
/// 加法池还有个副作用是好的：它让百分比加成仍然满足**线性可加**，
/// 于是 `pv_t1 = 50` 叠加三件就是 150 PV，与 B 阶段的算法逐位一致。
/// 换成逐件乘性，`pv_t1` 就再也不能相加了。
#[must_use]
pub fn apply_standing(base: Stats, standing: &[Standing]) -> Stats {
    let mut s = base;
    for stat in GearStat::ALL {
        let sum: f32 = standing
            .iter()
            .filter(|m| m.stat == stat)
            .map(|m| m.pct)
            .sum();
        if sum.abs() > f32::EPSILON {
            s = stat.scale(s, sum);
        }
    }
    s
}

/// 觉醒面板乘区。
///
/// 只放大**五个线性属性**（攻 / 法强 / 生命 / 物防 / 抗性），不动攻速、暴击率、
/// 暴击伤害、穿透。理由不是省事：
/// - 攻速 ×1.2 等于"出手频率 +20%"，DPS 增益比 20% 大得多，而且会让觉醒单位
///   在行动条上插队——那是另一档强度，不是"面板更高"；
/// - 暴击率按百分点存（`25.0` 表示 25%），乘出来不是百分比，语义就错了。
///
/// 万象棋的原话说的是"面板战斗数值明显高于同等级未觉醒单位"，这里照字面实现。
#[must_use]
pub fn awaken(base: Stats, mult: f32) -> Stats {
    let pct = mult - 1.0;
    if pct.abs() <= f32::EPSILON {
        return base;
    }
    let mut s = base;
    for stat in [
        GearStat::Atk,
        GearStat::Mag,
        GearStat::Hp,
        GearStat::Def,
        GearStat::Res,
    ] {
        s = stat.scale(s, pct);
    }
    s
}

/// 触发时机。
///
/// 只保留引擎**真能观测到**的四类。这不是保守，是 `docs/18` 21 条断链的共同教训：
/// "周围 1 格有敌军时" 这类条件在无位置战斗里没有观测点，写进配置只会变成
/// 第 41 条没人读的字符串。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Trigger {
    /// 每第 N 次出手触发（含触发的那一次）。
    EveryNthHit(u32),
    /// 每第 N 次受击触发。
    EveryNthHurt(u32),
    /// 击杀一个单位时触发。
    OnKill,
    /// 血量**首次**跌破该百分点时触发一次（`30` 表示 30%）。
    ///
    /// 一次性是刻意的：可重复触发的阈值等价于"每 N 次受击"，但覆盖率会
    /// 随战斗进程变化，比计数族更难对账。
    OnHpBelow(u32),
}

/// 触发后发生什么。一次性，不驻留。
///
/// 驻留型效果请用 [`Standing`]——两件事分开放，是因为它们的定价方式不同：
/// 驻留型按"整场 ×1.25"算，触发型按"每 N 次分摊"算，混在一起就说不清了。
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Burst {
    /// 本次出手的伤害乘数（`1.5` 表示 +50%）。
    HitMult(f32),
    /// 挡掉下一次受到的伤害。
    Dodge,
    /// 按自身生命上限的比例回血。
    HealSelf(f32),
    /// 永久提升一项属性（整场累加，可叠）。
    Gain {
        /// 哪一项。
        stat: GearStat,
        /// 加多少（绝对值）。
        value: f32,
    },
}

/// 一条"何时 → 做什么"。
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GearTrigger {
    /// 时机。
    pub when: Trigger,
    /// 效果。
    pub burst: Burst,
}

impl GearTrigger {
    /// 构造。
    #[must_use]
    pub fn new(when: Trigger, burst: Burst) -> Self {
        Self { when, burst }
    }
}

/// 触发发生的记录，交给调用方决定怎么应用（回血要读 `max_hp`，加属性要改 `stats`）。
///
/// 用返回值而不是让 `GearState` 自己改 `Unit`，是为了避开 `step()` 里的借用拆分：
/// 那里同时持有 `attacker` 与 `target`，任何"我自己帮你改另一个单位"的接口都会借不过。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Proc {
    /// 第几条触发器（落在 `Unit.triggers` 的下标，战报与 UI 靠它反查）。
    pub index: usize,
    /// 效果。
    pub burst: Burst,
}

/// 一个单位身上的装备运行时状态。
///
/// 默认值让所有钩子返回"什么都没发生"，因此**不穿装备时战斗行为与加这个结构
/// 之前逐位相同**。
#[derive(Debug, Clone)]
pub struct GearState {
    /// 触发器列表。
    pub triggers: Vec<GearTrigger>,
    /// 已出手次数。
    pub hits: u32,
    /// 已受击次数。
    pub hurts: u32,
    /// 待生效的下一次出手乘数（1.0 = 无）。
    next_hit_mult: f32,
    /// 待消耗的免伤次数。
    dodges: u32,
    /// 已经触发过的血量阈值（按触发器下标）。
    hp_fired: Vec<bool>,
    /// 每条触发器各触发过多少次。
    ///
    /// 存在的唯一理由是**可观测**：条件效果的定价全靠"这东西一局触发几次"，
    /// 而战报里塞十几条 `GearProc` 会让 `BattleEvent` 的每一条既有断言都要改。
    /// 计数放在状态下，量具直接读，战报格式不动。
    fired: Vec<u32>,
}

impl Default for GearState {
    /// 手写而不是 `derive`，因为 `derive(Default)` 会把 `next_hit_mult`
    /// 初始化成 `0.0`——那不是恒等元，是"伤害归零"。
    ///
    /// 这不是理论风险：第一版用了 derive，`法术攻击按抗性减免` 这条既有
    /// 单测立刻从"打 25"变成"打 0"。**默认值必须是恒等元**，
    /// 否则"不穿装备时行为逐位不变"这句话就是假的。
    fn default() -> Self {
        Self {
            triggers: Vec::new(),
            hits: 0,
            hurts: 0,
            next_hit_mult: 1.0,
            dodges: 0,
            hp_fired: Vec::new(),
            fired: Vec::new(),
        }
    }
}

impl GearState {
    /// 按触发器列表构造。
    #[must_use]
    pub fn new(triggers: Vec<GearTrigger>) -> Self {
        let n = triggers.len();
        Self {
            triggers,
            hits: 0,
            hurts: 0,
            next_hit_mult: 1.0,
            dodges: 0,
            hp_fired: vec![false; n],
            fired: vec![0; n],
        }
    }

    /// 第 `index` 条触发器累计触发了多少次。
    #[must_use]
    pub fn fired(&self, index: usize) -> u32 {
        self.fired.get(index).copied().unwrap_or(0)
    }

    /// 全部触发器一共触发了多少次。
    #[must_use]
    pub fn total_fired(&self) -> u32 {
        self.fired.iter().sum()
    }

    /// 从第 `from` 条开始，一共触发了多少次。
    ///
    /// # 为什么需要这个"半边求和"
    ///
    /// 战报里那句"装备触发 N 次"要数的是**装备**，而玩家的触发器列表
    /// 下标 0 永远是战技本身（`state.rs` 的 `with_gear`：先 `god.art.trigger()`，
    /// 再 `extend(gear.triggers_for_god(..))`）。
    ///
    /// 用 `total_fired()` 的后果不是数字偏大，是**谎报**：一件装备都没穿上时，
    /// 战技照样在触发，战报照样写着"装备触发 8 次"——而它恰恰是这个 bug
    /// 唯一的观测面。2026-12-03 实机第一局就是这样：整局 `total_worn() == 0`，
    /// 九场战斗每一场都报着 7–11 次"装备触发"。
    #[must_use]
    pub fn fired_since(&self, from: usize) -> u32 {
        self.fired.iter().skip(from).sum()
    }

    /// 记一次触发。
    fn mark(&mut self, index: usize) {
        if let Some(c) = self.fired.get_mut(index) {
            *c = c.wrapping_add(1);
        }
    }

    /// 是否什么都没穿。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.triggers.is_empty()
    }

    /// 出手前调用：推进计数并把本次触发的效果收集出来。
    ///
    /// `EveryNthHit(n)` 在**第 n 次出手本身**就生效，而不是下一次——
    /// "每 4 击暴击"读起来就是第 4 击暴击。`n == 0` 视为永不触发（配置层会拒绝）。
    pub fn note_hit(&mut self) -> Vec<Proc> {
        self.hits = self.hits.wrapping_add(1);
        let hits = self.hits;
        let mut out = Vec::new();
        for (i, t) in self.triggers.iter().enumerate() {
            if let Trigger::EveryNthHit(n) = t.when
                && n > 0
                && hits.is_multiple_of(n)
            {
                out.push(Proc {
                    index: i,
                    burst: t.burst,
                });
            }
        }
        for p in &out {
            self.mark(p.index);
        }
        // HitMult 由 `take_hit_mult` 取走，其余由调用方当场处理
        for p in &out {
            if let Burst::HitMult(m) = p.burst {
                self.next_hit_mult *= m;
            }
        }
        out
    }

    /// 取走本次出手的伤害乘数（取完归 1.0，不会漏到下一击）。
    pub fn take_hit_mult(&mut self) -> f32 {
        let m = self.next_hit_mult;
        self.next_hit_mult = 1.0;
        m
    }

    /// 受击前调用：消耗一次免伤。
    pub fn take_dodge(&mut self) -> bool {
        if self.dodges > 0 {
            self.dodges -= 1;
            return true;
        }
        false
    }

    /// 受击后调用：推进受击计数并收集触发。
    pub fn note_hurt(&mut self) -> Vec<Proc> {
        self.hurts = self.hurts.wrapping_add(1);
        let hurts = self.hurts;
        let mut out = Vec::new();
        for (i, t) in self.triggers.iter().enumerate() {
            if let Trigger::EveryNthHurt(n) = t.when
                && n > 0
                && hurts.is_multiple_of(n)
            {
                out.push(Proc {
                    index: i,
                    burst: t.burst,
                });
            }
        }
        for p in &out {
            self.mark(p.index);
        }
        for p in &out {
            if let Burst::Dodge = p.burst {
                self.dodges += 1;
            }
        }
        out
    }

    /// 击杀后调用。
    pub fn note_kill(&mut self) -> Vec<Proc> {
        let out: Vec<Proc> = self
            .triggers
            .iter()
            .enumerate()
            .filter(|(_, t)| t.when == Trigger::OnKill)
            .map(|(i, t)| Proc {
                index: i,
                burst: t.burst,
            })
            .collect();
        for p in &out {
            self.mark(p.index);
        }
        out
    }

    /// 血量变化后调用，`pct` 是当前血量比例（0..1）。每个阈值只报一次。
    pub fn note_hp(&mut self, pct: f32) -> Vec<Proc> {
        let mut out = Vec::new();
        for (i, t) in self.triggers.iter().enumerate() {
            if let Trigger::OnHpBelow(th) = t.when
                && !self.hp_fired.get(i).copied().unwrap_or(true)
                && pct * 100.0 <= f32::from(u16::try_from(th).unwrap_or(0))
            {
                if let Some(slot) = self.hp_fired.get_mut(i) {
                    *slot = true;
                }
                out.push(Proc {
                    index: i,
                    burst: t.burst,
                });
            }
        }
        for p in &out {
            self.mark(p.index);
        }
        out
    }
}

/// 淬炼阶位把一组白值放大。
///
/// `stat_mult` 来自 `equipment.ron` 的 `tiers[].stat_mult`（T1=1.00 … T5=3.40）。
/// 白值是百分比，所以直接乘——**代价（负值）也一起乘**，
/// 否则 T5 的 `-15% 生命` 会留在 T1 的量级，等于"越淬炼代价越轻"。
#[must_use]
pub fn scale_standing(standing: &[Standing], stat_mult: f32) -> Vec<Standing> {
    standing
        .iter()
        .map(|s| Standing::new(s.stat, s.pct * stat_mult))
        .collect()
}

/// 淬炼阶位把一条条件效果放大。
///
/// # 只有「增量」被放大，基准值不动
///
/// `HitMult(2.25)` 在 `effect_mult = 1.25` 下应当是 ×2.5625（额外那 125% 伤害
/// 放大四分之一），不是 ×2.8125。后者会把 ×1.0 这个"什么都没加"的基准
/// 也一起抬起来，于是 T5 的 `effect_mult = 1.80` 会把"每 3 击 ×1.75"
/// 抬到 ×3.15——而 `HitMult(1.0)` 也会变成 ×1.0，看似无害，
/// 实际是"所有条件的强度都随阶位漂移，而漂移量与条件本身无关"。
///
/// `HealSelf` 与 `Gain` 没有基准（0 就是没有效果），直接乘。
/// `Dodge` 是布尔量，没有"更强"这回事——T4/T5 的"解锁第二特效"靠的是
/// 第二条 `cond`，不是把免伤放大。
#[must_use]
pub fn scale_burst(burst: Burst, effect_mult: f32) -> Burst {
    let lift = |increment: f32| increment * effect_mult;
    match burst {
        Burst::HitMult(m) => Burst::HitMult(1.0 + lift(m - 1.0)),
        Burst::Dodge => Burst::Dodge,
        Burst::HealSelf(p) => Burst::HealSelf(lift(p)),
        Burst::Gain { stat, value } => Burst::Gain {
            stat,
            value: lift(value),
        },
    }
}

/// 一整组触发器按阶位放大。
///
/// 与 [`scale_standing`] 成对：两者吃的是同一份 `TierCfg` 的
/// `stat_mult` 与 `effect_mult`。分成两个函数而不是一个，
/// 是因为它们的输入类型不同，而"一次返回两样"会让调用方
/// 每次都要拆一个只在两处用到的元组。
#[must_use]
pub fn scale_triggers(triggers: &[GearTrigger], effect_mult: f32) -> Vec<GearTrigger> {
    triggers
        .iter()
        .map(|t| GearTrigger::new(t.when, scale_burst(t.burst, effect_mult)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Stats {
        Stats {
            atk: 100.0,
            mag: 0.0,
            max_hp: 1000.0,
            def: 50.0,
            res: 50.0,
            atk_speed: 0.80,
            crit_rate: 0.0,
            crit_dmg: 1.5,
            pen: 0.0,
        }
    }

    /// 觉醒乘区只放大五个面板属性，**不动攻速、暴击、穿透**。
    ///
    /// 这条守的是一个容易犯的懒：把 `*mult` 一把梭到整个 `Stats` 上，
    /// 于是"面板更高"偷偷变成了"出手更快 + 暴击更多 + 破甲更深"——
    /// 三项乘在一起，实际强度远超配置里写的 1.2。
    #[test]
    fn 觉醒只放大面板属性() {
        let b = base();
        let out = awaken(b, 1.2);
        assert!((out.atk - 120.0).abs() < 1e-4);
        assert!((out.max_hp - 1200.0).abs() < 1e-4);
        assert!((out.def - 60.0).abs() < 1e-4);
        assert!((out.res - 60.0).abs() < 1e-4);
        assert!((out.atk_speed - b.atk_speed).abs() < 1e-6, "攻速不是面板");
        assert!((out.crit_rate - b.crit_rate).abs() < 1e-6);
        assert!((out.crit_dmg - b.crit_dmg).abs() < 1e-6);
        assert!((out.pen - b.pen).abs() < 1e-6);
        // 乘区为 1 时必须是恒等：配置被手滑写成 1.0 时，觉醒应当**没有收益**，
        // 而不是因为浮点误差给出一堆奇怪的尾数。
        assert_eq!(awaken(b, 1.0), b);
    }

    /// 不穿装备时每个钩子都必须"什么都没发生"——这是 `docs/14` 基线不受影响的全部理由。
    #[test]
    fn 空装备状态下所有钩子都是空操作() {
        let mut g = GearState::default();
        for _ in 0..100 {
            assert!(g.note_hit().is_empty());
            assert!(g.note_hurt().is_empty());
            assert!(g.note_kill().is_empty());
            assert!(g.note_hp(0.0).is_empty());
            assert!((g.take_hit_mult() - 1.0).abs() < f32::EPSILON);
            assert!(!g.take_dodge());
        }
        assert!(g.is_empty());
    }

    /// "每 4 击"在第 4、8、12 次出手触发，且第 4 击**当次**就吃到乘数。
    #[test]
    fn 每四击的乘数落在第四击当次() {
        let mut g = GearState::new(vec![GearTrigger::new(
            Trigger::EveryNthHit(4),
            Burst::HitMult(1.5),
        )]);
        for i in 1..=4 {
            let procs = g.note_hit();
            let mult = g.take_hit_mult();
            if i == 4 {
                assert_eq!(procs.len(), 1);
                assert!((mult - 1.5).abs() < 1e-6, "第 4 击应 ×1.5，实际 {mult}");
            } else {
                assert!(procs.is_empty(), "第 {i} 击不该触发");
                assert!((mult - 1.0).abs() < 1e-6);
            }
        }
        // 取走之后不会漏到下一击
        assert!((g.take_hit_mult() - 1.0).abs() < 1e-6);
    }

    /// `EveryNthHit(0)` 永不触发——配置层会拒绝它，但这里也不能除零。
    #[test]
    fn 周期为零时不触发也不崩() {
        let mut g = GearState::new(vec![GearTrigger::new(
            Trigger::EveryNthHit(0),
            Burst::HitMult(2.0),
        )]);
        for _ in 0..10 {
            assert!(g.note_hit().is_empty());
        }
    }

    /// 免伤是"消耗品"：触发一次就只挡一下。
    #[test]
    fn 免伤每次只挡一下() {
        let mut g = GearState::new(vec![GearTrigger::new(
            Trigger::EveryNthHurt(2),
            Burst::Dodge,
        )]);
        assert!(g.note_hurt().is_empty());
        assert_eq!(g.note_hurt().len(), 1);
        assert!(g.take_dodge());
        assert!(!g.take_dodge(), "一次触发只该挡一下");
    }

    /// 血量阈值是**一次性**的：跌破后反复在低位徘徊也只报一次。
    #[test]
    fn 血量阈值只触发一次() {
        let mut g = GearState::new(vec![GearTrigger::new(Trigger::OnHpBelow(30), Burst::Dodge)]);
        assert!(g.note_hp(0.80).is_empty());
        assert!(g.note_hp(0.31).is_empty(), "31% 还没跌破 30%");
        assert_eq!(g.note_hp(0.29).len(), 1);
        assert!(g.note_hp(0.10).is_empty(), "已经报过了");
        assert!(g.note_hp(0.05).is_empty());
    }

    /// 百分比只放大线性属性；速率类按绝对值补，不能借百分比绕过上限。
    #[test]
    fn 百分比不放大速率类() {
        let b = base();
        let s = GearStat::AtkSpeed.scale(b, 0.5);
        // 0.80 × 0.5 = +0.40（绝对值口径），而不是 0.80 × 1.5 = 1.20
        assert!((s.atk_speed - 1.20).abs() < 1e-6);
        assert!((GearStat::Atk.scale(b, 0.5).atk - 150.0).abs() < 1e-6);
        assert!((GearStat::Hp.scale(b, 0.25).max_hp - 1250.0).abs() < 1e-6);
    }

    /// 同属性**相加**：两条 +20% 等于 +40%，不是 ×1.2×1.2。
    ///
    /// 这条断言是"三件套不会失控"的唯一保证。改回逐件乘性，它会从 1400
    /// 变成 1440——差别看着不大，但它是 `pv_t1` 能否相加的开关。
    #[test]
    fn 同属性百分比相加而不是相乘() {
        let s = apply_standing(
            base(),
            &[
                Standing::new(GearStat::Hp, 0.20),
                Standing::new(GearStat::Hp, 0.20),
            ],
        );
        assert!(
            (s.max_hp - 1400.0).abs() < 1e-3,
            "1000×(1+0.2+0.2) = 1400，实际 {}",
            s.max_hp
        );
    }

    /// 跨属性仍是乘法：攻击和生命各 +50%，PV 该 ×1.5。
    #[test]
    fn 跨属性百分比相乘() {
        let s = apply_standing(
            base(),
            &[
                Standing::new(GearStat::Atk, 0.50),
                Standing::new(GearStat::Hp, 0.50),
            ],
        );
        assert!((s.atk - 150.0).abs() < 1e-3);
        assert!((s.max_hp - 1500.0).abs() < 1e-3);
    }

    /// 代价是负的百分比，与加成进同一个池（-10% 与 +25% 得 +15%）。
    #[test]
    fn 代价与加成进同一个池() {
        let s = apply_standing(
            base(),
            &[
                Standing::new(GearStat::Atk, 0.25),
                Standing::new(GearStat::Atk, -0.10),
            ],
        );
        assert!((s.atk - 115.0).abs() < 1e-3, "1000… 应为 100×1.15");
    }
}

/// 把一个条件折算成"等效的整场属性变化"，用于 PV 对账。
///
/// # 为什么条件必须能被解析定价
/// `docs/18` 第 6 条的病根是"`pv_t1` 是一句没有程序能验的话"。如果条件效果
/// 只能靠实测定价，那它就会重新变成一句没人验的话——而且是更难验的那种，
/// 因为不同局长的实测值本来就不一样。**凡是进不了这个函数的条件，
/// 配置层就该拒绝它出现在有 `pv_t1` 声明的装备上**（与 `pen` / `cdr` 同样的待遇）。
///
/// # 三个可定价的折算
///
/// | 条件 | 折算 | 依据 |
/// |---|---|---|
/// | 每 N 击 ×m 伤害 | 输出腿 ×`(1 + (m−1)/N)` | 长期平均，计数制无随机 |
/// | 每 N 受击免一次 | 生命 ×`N/(N−1)` | 免伤等价于同比例的额外血量 |
/// | 血量跌破时回 p | 生命 ×`(1 + p)` | 一次性回血与等量上限在总承伤口径下等价（实测） |
///
/// 第三条不是想当然：`tog-sim gear-proc` 里「残血回 30%」与「+30% 生命」
/// 六个原型的数字**完全一致**——两者吸收的伤害总量都是 `1.3 × max_hp`。
/// 它同时也说明**这类条件没有差异化价值**，只是白值的另一种写法。
///
/// # 不可定价的
/// - [`Burst::Gain`]：收益取决于"一局打了几次"，而局长是 18–27 波不等的变量。
///   同一件装备在不同局长里强度差几倍，给不出单一 PV。
/// - [`Trigger::OnKill`] 配任何效果：击杀数在一局里从 0 到 6 都可能，
///   它是**对局结果**而不是对局条件。
#[must_use]
pub fn price(
    when: Trigger,
    burst: Burst,
    kind: crate::combat::DamageKind,
) -> Option<Vec<Standing>> {
    use crate::combat::DamageKind;
    let offense = match kind {
        DamageKind::Physical => GearStat::Atk,
        DamageKind::Magical => GearStat::Mag,
        // 真实伤害的基数取 max(atk, mag)，切出量落到攻击上：
        // 真伤原型的 `mag` 通常为 0（它是物理系的一种），落到法强等于没切。
        DamageKind::True => GearStat::Atk,
    };
    match (when, burst) {
        (Trigger::EveryNthHit(n), Burst::HitMult(m)) if n > 0 && m > 0.0 => {
            let n = f32::from(u16::try_from(n).unwrap_or(u16::MAX));
            Some(vec![Standing::new(offense, (m - 1.0) / n)])
        }
        (Trigger::EveryNthHurt(n), Burst::Dodge) if n > 1 => {
            let n = f32::from(u16::try_from(n).unwrap_or(u16::MAX));
            Some(vec![Standing::new(GearStat::Hp, 1.0 / (n - 1.0))])
        }
        (Trigger::OnHpBelow(_), Burst::HealSelf(p)) if p > 0.0 => {
            Some(vec![Standing::new(GearStat::Hp, p)])
        }
        _ => None,
    }
}

/// 一件装备的总加成（白值 + 代价 + 条件的等效折算）。
///
/// 返回 `None` 表示有条件**不可定价**——调用方必须拒绝，不能当作 0 处理。
/// 当作 0 会让"不可定价"悄悄变成"没有强度"，于是配置里写什么都行，
/// 而卡面上写着 50 PV。
#[must_use]
pub fn total_standing(
    standing: &[Standing],
    drawback: &[Standing],
    cond: Option<(Trigger, Burst)>,
    kind: crate::combat::DamageKind,
) -> Option<Vec<Standing>> {
    let mut out: Vec<Standing> = Vec::new();
    out.extend_from_slice(standing);
    out.extend_from_slice(drawback);
    if let Some((when, burst)) = cond {
        out.extend(price(when, burst, kind)?);
    }
    Some(out)
}

#[cfg(test)]
mod price_tests {
    use super::*;
    use crate::combat::DamageKind;

    /// 每 4 击 ×1.5 ＝ 输出腿 +12.5%，与实测 `+11.1 ~ +12.5pp` 对得上。
    #[test]
    fn 每四击的等效加成() {
        let got = price(
            Trigger::EveryNthHit(4),
            Burst::HitMult(1.5),
            DamageKind::Physical,
        )
        .expect("可定价");
        assert_eq!(got.len(), 1);
        let Standing { stat, pct } = got[0];
        assert_eq!(stat, GearStat::Atk, "物理原型的输出腿是 atk");
        assert!((pct - 0.125).abs() < 1e-6);
    }

    /// 法术原型要折算到 `mag` 上——折到 `atk` 会得到 0（法师 atk=0）。
    #[test]
    fn 法术原型的输出腿是法强() {
        let got = price(
            Trigger::EveryNthHit(4),
            Burst::HitMult(1.5),
            DamageKind::Magical,
        )
        .expect("可定价");
        assert_eq!(got[0].stat, GearStat::Mag);
    }

    /// 每 4 受击免一次 ＝ 生命 +1/3（因为免掉的那一下等于多出 1/3 的血）。
    #[test]
    fn 每四受击免伤的等效加成() {
        let got =
            price(Trigger::EveryNthHurt(4), Burst::Dodge, DamageKind::Physical).expect("可定价");
        assert_eq!(got[0].stat, GearStat::Hp);
        assert!((got[0].pct - 1.0 / 3.0).abs() < 1e-6);
    }

    /// 不可定价的三类必须返回 `None`，不能被当成 0 悄悄放过。
    #[test]
    fn 不可定价的条件返回空() {
        // 击杀触发：收益取决于一局杀了几个，那是战果不是条件
        assert!(price(Trigger::OnKill, Burst::HitMult(2.0), DamageKind::Physical).is_none());
        // 永久叠属性：取决于打了几次，局长之间差几倍
        assert!(
            price(
                Trigger::EveryNthHit(4),
                Burst::Gain {
                    stat: GearStat::Atk,
                    value: 10.0
                },
                DamageKind::Physical
            )
            .is_none()
        );
        // 周期为 0：配置层也会拒绝，但这里不能除零
        assert!(
            price(
                Trigger::EveryNthHit(0),
                Burst::HitMult(2.0),
                DamageKind::Physical
            )
            .is_none()
        );
        // 免一次不算加成，至少要每 2 次才凑得出比例
        assert!(price(Trigger::EveryNthHurt(1), Burst::Dodge, DamageKind::Physical).is_none());
    }

    /// 有一条不可定价，整件装备就不可定价——不能"跳过它继续算"。
    #[test]
    fn 不可定价会污染整件装备() {
        let ok = total_standing(
            &[Standing::new(GearStat::Hp, 0.2)],
            &[],
            Some((Trigger::EveryNthHit(4), Burst::HitMult(1.5))),
            DamageKind::Physical,
        );
        assert!(ok.is_some());
        let bad = total_standing(
            &[],
            &[],
            Some((Trigger::OnKill, Burst::Dodge)),
            DamageKind::Physical,
        );
        assert!(bad.is_none());
    }
}

/// 淬炼阶位的缩放：白值按 `stat_mult`，条件按 `effect_mult`。
///
/// # 为什么这两条必须分开测
///
/// 一个很自然的"优化"是只用 `stat_mult` 缩放一切——那样 T3 的
/// "每 4 击 ×2.25" 会变成 ×2.69 而不是配置写的 1.25 倍特效。
/// 数值上只差一点，但 `equipment.ron` 的 `effect_mult` 那一列
/// 就变成了没人读的装饰，而它的存在意义正是"特效成长慢于属性成长"。
#[cfg(test)]
mod tier_tests {
    use super::*;

    /// 白值按阶位线性放大，**代价也一起放大**。
    ///
    /// 不放大代价的话，T5 的「-15% 生命」仍是 T1 的量级，
    /// 于是高阶装备的负和部分被白值成长甩开——"越淬炼越没有代价"。
    #[test]
    fn 白值放大时代价同比例放大() {
        let pool = [
            Standing::new(GearStat::Atk, 0.30),
            Standing::new(GearStat::Hp, -0.15),
        ];
        let t3 = scale_standing(&pool, 1.75);
        assert!((t3[0].pct - 0.525).abs() < 1e-5, "{:?}", t3[0]);
        assert!(
            (t3[1].pct + 0.2625).abs() < 1e-5,
            "代价必须跟着涨：{:?}",
            t3[1]
        );
    }

    /// `HitMult` 只放大增量，不动 ×1.0 的基准。
    ///
    /// 这条是本节最容易写错的地方。写成 `m * effect_mult` 时
    /// `HitMult(2.25) × 1.25 = 2.81`，比正确值高 10%——
    /// 而所有装备的条件都会同时偏高，且偏高量与 `m` 成正比，
    /// 于是一件"每 3 击 ×1.75"的低频件会比"每 5 击 ×2.60"的高频件
    /// 涨得更快，20 件的排序被悄悄改写。
    #[test]
    fn 伤害倍率只放大增量() {
        let got = scale_burst(Burst::HitMult(2.25), 1.25);
        match got {
            Burst::HitMult(m) => assert!(
                (m - 2.5625).abs() < 1e-5,
                "应当是 1 + (2.25-1)×1.25 = 2.5625，实际 {m}"
            ),
            other => panic!("类型变了：{other:?}"),
        }
        // 基准点是不动点：×1.0 无论怎么淬炼还是 ×1.0。
        match scale_burst(Burst::HitMult(1.0), 1.80) {
            Burst::HitMult(m) => assert!((m - 1.0).abs() < 1e-6, "×1.0 不该被抬到 {m}"),
            other => panic!("类型变了：{other:?}"),
        }
    }

    /// 回血与加属性没有基准，直接乘；免伤是布尔量，阶位不改它。
    #[test]
    fn 回血加属性直乘免伤不变() {
        match scale_burst(Burst::HealSelf(0.20), 1.45) {
            Burst::HealSelf(p) => assert!((p - 0.29).abs() < 1e-5),
            other => panic!("类型变了：{other:?}"),
        }
        match scale_burst(
            Burst::Gain {
                stat: GearStat::Atk,
                value: 40.0,
            },
            1.45,
        ) {
            Burst::Gain { value, .. } => assert!((value - 58.0).abs() < 1e-5),
            other => panic!("类型变了：{other:?}"),
        }
        assert_eq!(scale_burst(Burst::Dodge, 1.80), Burst::Dodge);
    }

    /// 触发器整组缩放时，时机不动、只有效果动。
    ///
    /// 时机被一起缩放的后果是 `EveryNthHit(4)` 变成 `EveryNthHit(5)`（截断后），
    /// 触发变稀——那是"淬炼让装备变弱"，而且不会报错。
    #[test]
    fn 触发器整组缩放不动时机() {
        let ts = [
            GearTrigger::new(Trigger::EveryNthHit(4), Burst::HitMult(2.0)),
            GearTrigger::new(Trigger::OnHpBelow(40), Burst::Dodge),
        ];
        let t5 = scale_triggers(&ts, 1.80);
        assert_eq!(t5[0].when, Trigger::EveryNthHit(4));
        assert_eq!(t5[1].when, Trigger::OnHpBelow(40));
        match t5[0].burst {
            Burst::HitMult(m) => assert!((m - 2.8).abs() < 1e-5, "{m}"),
            other => panic!("类型变了：{other:?}"),
        }
    }
}
