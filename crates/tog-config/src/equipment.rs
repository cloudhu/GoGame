//! `config/equipment.ron`：基础件、成装、淬炼阶梯、战力当量。
//!
//! # schema 3（2026-12-01）：白值百分比化 + 条件结构化
//!
//! schema 2 把 `pv_t1` 从"一句没人验的话"变成"加载期会炸的断言"，
//! 但只解决了**声明与事实对不对得上**，没解决**20 件之间有没有区别**。
//! 20 件都是"加两个属性的绝对值"，玩家当然只挑数值最高的那 2–3 件。
//!
//! schema 3 把强度拆成两半：
//!
//! | 半 | 形态 | 承担什么 |
//! |---|---|---|
//! | 白值 [`GearCfg::standing`] | **百分比** | 基数。同腿跨度从 34% 降到 0–2% |
//! | 条件 [`GearCfg::cond`] | 计数触发 | 性格。同样是 +50 PV，节奏完全不同 |
//! | 代价 [`GearCfg::drawback`] | 负百分比 | 取舍。"这件给谁"才有答案 |
//!
//! ## 为什么白值必须是百分比
//! 绝对值加成天然"缺什么补什么"：同一件 `+74 攻击`，给攻击 105 的战士值 50 PV、
//! 给攻击 68 的坦克值 65 PV。百分比没有这个性质——`sqrt(EHP×DPS)` 对百分比
//! 等于开方，与原型形状无关。实测 20 件的同腿跨度中位 **0%**、最大 2%。
//!
//! ## 为什么白值不许写速率类
//! 攻速/暴击/暴伤的上限是**绝对量**（`docs/17 §2.2`：单件 +30% / +25pp / +0.6），
//! 而白值现在按百分比给。`暴击 ×1.25` 在暴击 15 的刺客身上是 +3.75pp、
//! 在暴击 0 的战士身上是 0——同一句话两个意思。这类属性只能进条件
//! （[`BurstCfg::Gain`] 用绝对值），不进白值。
//!
//! ## 为什么条件只有四种
//! 引擎能观测的时机只有"自己出手、自己受击、击杀、血量跌破"四种。
//! 万象棋的"周围 1 格有敌军时"在本作没有观测点——`combat.rs` 无位置战斗。
//! 写进来就是第 41 条没人读的字符串。

use crate::combat::ProtoKeyCfg;
use serde::Deserialize;

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct EquipmentFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 六种基础件。
    pub materials: Vec<MaterialCfg>,
    /// 二十件成装。
    pub gear: Vec<GearCfg>,
    /// 淬炼阶梯。
    pub tiers: Vec<TierCfg>,
    /// 各阶战力当量。
    pub pv_by_tier: PvByTierCfg,
    /// 三槽规则。
    pub slots: GearSlotsCfg,
    /// 同系共鸣（三件同神系）。key 是 `factions.ron` 的阵营 id。
    ///
    /// 原来这项**没有进结构体**，RON 里写得挺整齐却从来没被读过——
    /// 于是 `"Norse"`（不是八阵营之一）在里面躺了不知多久。
    /// 建模进来的唯一理由是：只有建模了才可能被校验。
    pub resonance: std::collections::HashMap<String, String>,
    /// 神系适配加成。
    pub native_gear_bonus: f32,
}

/// 一种基础件。
#[derive(Debug, Clone, Deserialize)]
pub struct MaterialCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 主属性。
    pub stat: GearStatCfg,
    /// 基础值。
    pub base: u32,
    /// 可铸造方向数。
    pub forge_dirs: u8,
}

/// 一条百分比加成。
///
/// `pct = 0.25` 表示 ×1.25，`-0.10` 表示 ×0.90。
///
/// 同属性的多条**相加**（加法池），跨属性**相乘**——理由见
/// `tog_core::gear::apply_standing` 的文档：它决定三件装备叠起来是 ×2.5 还是 ×3.375，
/// 而前者才与"三件 = 150 PV"的加法口径一致。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct StandingCfg {
    /// 属性。
    pub stat: GearStatCfg,
    /// 放大比例。
    pub pct: f32,
}

/// 一条条件。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct CondCfg {
    /// 何时。
    pub when: TriggerCfg,
    /// 做什么。
    pub burst: BurstCfg,
}

/// 触发时机（配置侧）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TriggerCfg {
    /// 每第 N 次出手。
    EveryNthHit(u32),
    /// 每第 N 次受击。
    EveryNthHurt(u32),
    /// 击杀时。
    OnKill,
    /// 血量首次跌破该百分点。
    OnHpBelow(u32),
}

impl TriggerCfg {
    /// 转成引擎枚举。
    #[must_use]
    pub fn to_core(self) -> tog_core::gear::Trigger {
        use tog_core::gear::Trigger;
        match self {
            Self::EveryNthHit(n) => Trigger::EveryNthHit(n),
            Self::EveryNthHurt(n) => Trigger::EveryNthHurt(n),
            Self::OnKill => Trigger::OnKill,
            Self::OnHpBelow(p) => Trigger::OnHpBelow(p),
        }
    }

    /// 中文描述，卡面用。
    #[must_use]
    pub fn describe(self) -> String {
        match self {
            Self::EveryNthHit(n) => format!("每 {n} 次攻击"),
            Self::EveryNthHurt(n) => format!("每 {n} 次受击"),
            Self::OnKill => "击杀时".to_string(),
            Self::OnHpBelow(p) => format!("生命首次低于 {p}%"),
        }
    }
}

/// 触发后发生什么（配置侧）。
#[derive(Debug, Clone, Copy, Deserialize)]
pub enum BurstCfg {
    /// 本次出手伤害乘数。
    HitMult(f32),
    /// 挡掉下一次受到的伤害。
    Dodge,
    /// 按生命上限比例回血。
    HealSelf(f32),
    /// 永久提升一项属性（绝对值）。
    Gain {
        /// 属性。
        stat: GearStatCfg,
        /// 加多少。
        value: f32,
    },
}

impl BurstCfg {
    /// 转成引擎枚举。返回 `None` 表示这一项属性引擎不认识。
    #[must_use]
    pub fn to_core(self) -> Option<tog_core::gear::Burst> {
        use tog_core::gear::Burst;
        Some(match self {
            Self::HitMult(m) => Burst::HitMult(m),
            Self::Dodge => Burst::Dodge,
            Self::HealSelf(p) => Burst::HealSelf(p),
            Self::Gain { stat, value } => Burst::Gain {
                stat: stat.to_core()?,
                value,
            },
        })
    }

    /// 中文描述，卡面用。
    #[must_use]
    pub fn describe(self) -> String {
        match self {
            Self::HitMult(m) => format!("伤害 ×{m:.2}"),
            Self::Dodge => "免疫该次伤害".to_string(),
            Self::HealSelf(p) => format!("回复 {:.0}% 最大生命", p * 100.0),
            Self::Gain { stat, value } => format!("{} +{value:.0}", stat.name()),
        }
    }
}

/// 一件成装。
#[derive(Debug, Clone, Deserialize)]
pub struct GearCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 材质 id。
    pub material: String,
    /// 这件装备设计给哪个原型。
    ///
    /// **它是 `pv_t1` 的坐标系。** 同一套白值，在战士身上值 50 PV、
    /// 在法师身上值 16 PV（法师不读 `atk`）——"50 PV"这句声明必须说清
    /// 是在谁身上量的，否则它不可验。
    pub target_proto: ProtoKeyCfg,
    /// 白值（百分比）。只允许线性属性。
    pub standing: Vec<StandingCfg>,
    /// 代价（负百分比）。可以留空，但一旦有，必须全为负。
    #[serde(default)]
    pub drawback: Vec<StandingCfg>,
    /// 条件效果。可以留空，但一旦有，必须能被 `tog_core::gear::price` 定价。
    #[serde(default)]
    pub cond: Vec<CondCfg>,
    /// 适配神系 id（与 `factions.ron` 的 pantheon id 对齐）。
    pub pantheon: String,
    /// T1 战力当量。**声明值**，由 `Config::check_equipment` 逐件对账实算。
    pub pv_t1: u32,
}

impl GearCfg {
    /// 全部等效加成（白值 + 代价 + 条件的折算）。
    ///
    /// 返回 `None` 表示有条件**不可定价**——调用方必须拒绝，不能当作 0。
    /// 当作 0 会让"不可定价"悄悄变成"没有强度"，于是配置里写什么都行，
    /// 而卡面上写着 50 PV。
    #[must_use]
    pub fn standing_pool(
        &self,
        kind: tog_core::combat::DamageKind,
    ) -> Option<Vec<tog_core::gear::Standing>> {
        let mut out: Vec<tog_core::gear::Standing> = Vec::new();
        for s in self.standing.iter().chain(self.drawback.iter()) {
            out.push(tog_core::gear::Standing::new(s.stat.to_core()?, s.pct));
        }
        for c in &self.cond {
            out.extend(tog_core::gear::price(
                c.when.to_core(),
                c.burst.to_core()?,
                kind,
            )?);
        }
        Some(out)
    }

    /// 引擎侧的触发器列表。
    #[must_use]
    pub fn triggers(&self) -> Vec<tog_core::gear::GearTrigger> {
        self.cond
            .iter()
            .filter_map(|c| {
                Some(tog_core::gear::GearTrigger::new(
                    c.when.to_core(),
                    c.burst.to_core()?,
                ))
            })
            .collect()
    }
}

/// 装备属性维度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum GearStatCfg {
    /// 攻击。
    Atk,
    /// 法强。
    Mag,
    /// 生命。
    Hp,
    /// 物防。
    Def,
    /// 抗性。
    Res,
    /// 暴击率（百分点）。
    CritRate,
    /// 暴击伤害（倍率增量）。
    CritDmg,
    /// 攻速。
    AtkSpeed,
    /// 穿透。
    Pen,
    /// 冷却缩减。
    Cdr,
}

impl GearStatCfg {
    /// 中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Atk => "攻击",
            Self::Mag => "法强",
            Self::Hp => "生命",
            Self::Def => "物防",
            Self::Res => "抗性",
            Self::CritRate => "暴击",
            Self::CritDmg => "暴伤",
            Self::AtkSpeed => "攻速",
            Self::Pen => "穿透",
            Self::Cdr => "冷却",
        }
    }

    /// 转成引擎枚举。`Pen` / `Cdr` 在引擎里没有对应项，返回 `None`。
    #[must_use]
    pub fn to_core(self) -> Option<tog_core::gear::GearStat> {
        use tog_core::gear::GearStat;
        Some(match self {
            Self::Atk => GearStat::Atk,
            Self::Mag => GearStat::Mag,
            Self::Hp => GearStat::Hp,
            Self::Def => GearStat::Def,
            Self::Res => GearStat::Res,
            Self::CritRate => GearStat::CritRate,
            Self::CritDmg => GearStat::CritDmg,
            Self::AtkSpeed => GearStat::AtkSpeed,
            Self::Pen | Self::Cdr => return None,
        })
    }

    /// 这一项可以出现在**白值**里。
    ///
    /// 只有五个线性属性。排除的两类各有理由：
    ///
    /// - **速率类**（攻速/暴击/暴伤）：上限是绝对量，白值按百分比给会让
    ///   "暴击 ×1.25"在暴击 15 的刺客身上是 +3.75pp、在暴击 0 的战士身上是 0。
    ///   同一句话两个意思，就不可能有一个 PV。
    /// - **穿透/冷却**：`Pen` 的价值取决于目标 `DEF`（同一件对不同敌人差 7 倍），
    ///   `Cdr` 没有消费者。它们是条件效果的材料，不是白值。
    #[must_use]
    pub fn is_white_stat(self) -> bool {
        matches!(
            self,
            Self::Atk | Self::Mag | Self::Hp | Self::Def | Self::Res
        )
    }
}

/// 一阶淬炼。
#[derive(Debug, Clone, Deserialize)]
pub struct TierCfg {
    /// 阶数 1..=5。
    pub tier: u8,
    /// 属性倍率。
    pub stat_mult: f32,
    /// 特效倍率。
    pub effect_mult: f32,
    /// 升到该阶的消耗。
    pub cost: u32,
    /// 累计消耗。
    pub cumulative: u32,
}

/// 各阶战力当量。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PvByTierCfg {
    /// T1。
    pub t1: u32,
    /// T2。
    pub t2: u32,
    /// T3。
    pub t3: u32,
    /// T4。
    pub t4: u32,
    /// T5。
    pub t5: u32,
}

impl PvByTierCfg {
    /// 按阶取战力当量（越界返回 0）。
    #[must_use]
    pub fn get(&self, tier: u8) -> u32 {
        match tier {
            1 => self.t1,
            2 => self.t2,
            3 => self.t3,
            4 => self.t4,
            5 => self.t5,
            _ => 0,
        }
    }
}

/// 三槽规则。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct GearSlotsCfg {
    /// 每个神祇的槽数。
    pub per_god: u8,
    /// 全队合计槽数。
    ///
    /// # 为什么必须单独写，而不是 `per_god × 上阵数`
    /// 因为装备是**一局三件**，不是"六尊神各三件"。
    /// 依据是 `docs/04 §4.3` 的单局预算——1,500–1,800 淬炼石刚好养满一件 T5
    /// 或铺三件 T3，那条预算表整张都建立在"一局只有三件"上。
    ///
    /// 写成乘积的话（6 神 × 3 槽 = 18 件）会有两个后果：
    /// 一是 20 件库存配 18 个位置，"选哪件"变成"哪件没被落下"，
    /// 取舍消失；二是 `docs/04 §3.12` 的验收口径"20 选 3 = 1140 种"直接失效——
    /// 18 个位置的组合数是天文数字，没有量具跑得动。
    ///
    /// 这条是 2026-12-01 接线时发现的：schema 3 之前只有 `per_god`，
    /// 而文档、预算表、验收线全都按"全队三件"写。**结构里没写的那个数，
    /// 谁也没发现它缺。**
    pub per_team: u8,
    /// 是否允许混搭。
    pub mixed_allowed: bool,
    /// 同名是否叠加。
    pub same_name_stacking: bool,
    /// 是否可拆卸。
    pub removable: bool,
    /// 铸造是否可回退。
    pub forge_irreversible: bool,
}
