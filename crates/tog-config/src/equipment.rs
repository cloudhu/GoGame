//! `config/equipment.ron`：基础件、成装、淬炼阶梯、战力当量。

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

/// 一件成装。
#[derive(Debug, Clone, Deserialize)]
pub struct GearCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 材质 id。
    pub material: String,
    /// 主属性。
    pub stat: GearStatCfg,
    /// T1 属性值。
    pub t1: u32,
    /// 适配神系 id（与 `factions.ron` 的 pantheon id 对齐）。
    pub pantheon: String,
    /// T1 战力当量。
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
    /// 暴击率。
    CritRate,
    /// 攻速。
    AtkSpeed,
    /// 穿透。
    Pen,
    /// 冷却缩减。
    Cdr,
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
