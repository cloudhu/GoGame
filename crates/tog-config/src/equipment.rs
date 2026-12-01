//! `config/equipment.ron`：基础件、成装、淬炼阶梯、战力当量。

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

/// 一条属性加成。
///
/// `value` 是**绝对值**（`CritRate` 单位是百分点，`AtkSpeed` 是速率本身）。
/// 为什么不给百分比：`docs/17 §2.2` 说攻速/暴击必须按百分比给且设上限，
/// 但那是**相对上限**的约束；配置里存绝对值，才能在加载期用同一套公式
/// 逐件验"这件到底值多少 PV"，而不是先除一个分母再乘回去。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct StatModCfg {
    /// 属性。
    pub stat: GearStatCfg,
    /// 加多少。
    pub value: f32,
}

impl GearCfg {
    /// 把这件装备的属性加成加到一组属性上。
    ///
    /// 只做加法，不碰 `atk_speed` 的乘性语义——`AtkSpeed` 的 `value`
    /// 本来就是绝对速率（0.21 就是每秒多填 0.21），不是百分比。
    /// 配平的 `docs/17 §2.2` 那条"+30% 上限"在 `check_equipment` 里
    /// 换算成 `proto.atk_speed × 0.30` 来验，不在这里做。
    #[must_use]
    pub fn apply(&self, base: tog_core::combat::Stats) -> tog_core::combat::Stats {
        let mut s = base;
        for m in &self.mods {
            match m.stat {
                GearStatCfg::Atk => s.atk += m.value,
                GearStatCfg::Mag => s.mag += m.value,
                GearStatCfg::Hp => s.max_hp += m.value,
                GearStatCfg::Def => s.def += m.value,
                GearStatCfg::Res => s.res += m.value,
                GearStatCfg::CritRate => s.crit_rate += m.value,
                GearStatCfg::CritDmg => s.crit_dmg += m.value,
                GearStatCfg::AtkSpeed => s.atk_speed += m.value,
                GearStatCfg::Pen => s.pen += m.value / 100.0,
                GearStatCfg::Cdr => {}
            }
        }
        s
    }

    /// 这件装备在某条属性上的加成总量（没有则为 0）。
    #[must_use]
    pub fn mod_of(&self, stat: GearStatCfg) -> f32 {
        self.mods
            .iter()
            .filter(|m| m.stat == stat)
            .map(|m| m.value)
            .sum()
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
    /// **它是 `pv_t1` 的坐标系。** 同一件 `+74 攻击 / +316 生命`，
    /// 在战士身上值 50 PV，在法师身上只值 16 PV（法师不读 `atk`）——
    /// "50 PV" 这句声明必须说清是在谁身上量的，否则它不可验。
    pub target_proto: ProtoKeyCfg,
    /// 属性加成。
    pub mods: Vec<StatModCfg>,
    /// 适配神系 id（与 `factions.ron` 的 pantheon id 对齐）。
    pub pantheon: String,
    /// T1 战力当量。**声明值**，由 `Config::check_equipment` 逐件对账实算。
    pub pv_t1: u32,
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

    /// 这一项是"速率类"（相对上限，不是线性属性）。
    #[must_use]
    pub fn is_rate(self) -> bool {
        matches!(self, Self::AtkSpeed | Self::CritRate | Self::CritDmg)
    }

    /// 这一项当前**没有可算的消费者**，因此不许出现在装备白值里。
    ///
    /// - `Pen`：价值取决于目标 DEF（`docs/17 §2.3`），同一件装备对不同敌人
    ///   强度差 7 倍，给不出单一 PV。它是**条件效果**的材料，不是白值。
    /// - `Cdr`：技能系统还没实装，写了也没有任何一行代码读它。
    ///
    /// 这条不是洁癖：`docs/17 §1` 花了一整节承认"`mag`/`res` 写了没人读"
    /// 的代价。刚还完的债不该在这里重新借一遍。
    #[must_use]
    pub fn is_unpriceable(self) -> bool {
        matches!(self, Self::Pen | Self::Cdr)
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
    /// 是否允许混搭。
    pub mixed_allowed: bool,
    /// 同名是否叠加。
    pub same_name_stacking: bool,
    /// 是否可拆卸。
    pub removable: bool,
    /// 铸造是否可回退。
    pub forge_irreversible: bool,
}
