//! `config/combat.ron`：减免常数、逻辑帧率、1 级裸装基准属性。

use serde::Deserialize;
use tog_core::combat::{Mitigation, Stats};

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct CombatFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 逻辑帧率。
    pub tick_hz: f32,
    /// 减免参数。
    pub mitigation: MitigationCfg,
    /// 1 级裸装基准属性。
    pub base_stats: BaseStatsCfg,
    /// 是否记录战报。
    pub capture_log: bool,
    /// 暴击策略。
    pub crit: CritCfg,
}

/// 减免参数。
#[derive(Debug, Clone, Deserialize)]
pub struct MitigationCfg {
    /// 软上限常数。
    pub k: f32,
    /// 减免率硬上限。
    pub cap: f32,
}

/// 基准属性。
#[derive(Debug, Clone, Deserialize)]
pub struct BaseStatsCfg {
    /// 攻击。
    pub atk: f32,
    /// 法强。
    pub mag: f32,
    /// 生命。
    pub max_hp: f32,
    /// 物防。
    pub def: f32,
    /// 抗性。
    pub res: f32,
    /// 攻速。
    pub atk_speed: f32,
    /// 暴击率百分比。
    pub crit_rate: f32,
    /// 暴伤倍率。
    pub crit_dmg: f32,
    /// 穿透。
    pub pen: f32,
}

/// 暴击策略。
#[derive(Debug, Clone, Deserialize)]
pub struct CritCfg {
    /// 计算模式（目前只有 `Counter`）。
    pub mode: CritModeCfg,
    /// 换算参考值（25 → 每 4 次暴击一次）。
    pub reference_rate: f32,
}

/// 暴击模式。概率模式在 `docs/02 §1` 已被禁止，这里只保留计数制。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum CritModeCfg {
    /// 计数制。
    Counter,
}

impl MitigationCfg {
    /// 转成规则层类型。
    #[must_use]
    pub fn to_mitigation(&self) -> Mitigation {
        Mitigation {
            k: self.k,
            cap: self.cap,
        }
    }
}

impl BaseStatsCfg {
    /// 转成规则层属性。
    #[must_use]
    pub fn to_stats(&self) -> Stats {
        Stats {
            atk: self.atk,
            mag: self.mag,
            max_hp: self.max_hp,
            def: self.def,
            res: self.res,
            atk_speed: self.atk_speed,
            crit_rate: self.crit_rate,
            crit_dmg: self.crit_dmg,
            pen: self.pen,
        }
    }
}
