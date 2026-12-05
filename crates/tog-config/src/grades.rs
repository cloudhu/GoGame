//! `config/grades.ron`：等级曲线、倍率分段、质变节点。

use serde::Deserialize;
use tog_core::level::{GradeGrant, GradeTier, Grades};

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct GradesFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 等级区间与 XP 参数。
    pub level: LevelCfg,
    /// 基础档（未达首个质变节点）。
    pub base: BaseGradeCfg,
    /// 倍率分段。
    pub slope_segments: Vec<SlopeSegmentCfg>,
    /// 倍率锚点（校验用）。
    pub anchors: Vec<LevelAnchorCfg>,
    /// 累计 XP 锚点（校验用）。
    pub xp_anchors: Vec<XpAnchorCfg>,
    /// 质变节点。
    pub grades: Vec<GradeCfg>,
    /// 碾压参数。
    pub crushing: CrushingCfg,
    /// 香火分配档位。
    pub faith_split: FaithSplitCfg,
    /// 献祭房参数。
    pub altar: AltarCfg,
}

/// 等级区间与 XP 曲线。
#[derive(Debug, Clone, Deserialize)]
pub struct LevelCfg {
    /// 下限。
    pub min: u16,
    /// 上限。
    pub max: u16,
    /// 每级固定 XP。
    pub xp_base: f64,
    /// 每级线性增量。
    pub xp_per_level: f64,
    /// 香火→等级加成的折算尺度。见 `XpCurve::bonus_divisor`。
    #[serde(default = "default_bonus_divisor")]
    pub faith_bonus_divisor: u64,
}

fn default_bonus_divisor() -> u64 {
    12
}

/// 基础档。
#[derive(Debug, Clone, Deserialize)]
pub struct BaseGradeCfg {
    /// 档位名。
    pub name: String,
    /// 初始词条槽。
    pub tag_slots: u8,
}

/// 一个倍率分段。
#[derive(Debug, Clone, Deserialize)]
pub struct SlopeSegmentCfg {
    /// 起始级（含）。
    pub from: u16,
    /// 结束级（含）。
    pub to: u16,
    /// 每级增幅。
    pub per_level: f32,
    /// 段内总增幅（冗余字段，供策划阅读）。
    pub segment_gain: f32,
}

/// 倍率锚点。
#[derive(Debug, Clone, Deserialize)]
pub struct LevelAnchorCfg {
    /// 等级。
    pub level: u16,
    /// 期望倍率。
    pub mult: f32,
}

/// 累计 XP 锚点。
#[derive(Debug, Clone, Deserialize)]
pub struct XpAnchorCfg {
    /// 等级。
    pub level: u16,
    /// 期望累计 XP。
    pub cumulative: u32,
}

/// 一个质变节点。
#[derive(Debug, Clone, Deserialize)]
pub struct GradeCfg {
    /// 达成等级。
    pub level: u16,
    /// 中文名。
    pub name: String,
    /// 解锁的机制。
    pub grants: Vec<GradeGrantCfg>,
}

/// 质变节点授予项。与 `tog_core::level::GradeGrant` 一一对应。
#[derive(Debug, Clone, Deserialize)]
pub enum GradeGrantCfg {
    /// 词条槽提升。
    UnlockTagSlot(u8),
    /// 被动光环。
    PassiveAura,
    /// 技能范围 +N。
    SkillRange(u8),
    /// 终极技。
    UltimateSkill,
    /// 冷却缩减。
    CooldownReduction(f32),
    /// 免死次数。
    DeathImmune(u8),
    /// 悬浮姿态。
    HoverPose,
    /// 神威碾压（数值以 `crushing` 块为准，此处仅作标记）。
    Crushing(f32, f32),
    /// 击杀溢出。
    KillOverflow(f32),
}

/// 碾压参数。
#[derive(Debug, Clone, Deserialize)]
pub struct CrushingCfg {
    /// 目标等级低于自身的比例阈值。
    pub level_threshold: f32,
    /// 伤害倍率。
    pub damage_mult: f32,
    /// 击杀溢出比例。
    pub overflow_ratio: f32,
    /// Boss 是否免疫。
    pub boss_immune: bool,
}

/// 香火分配档位。
#[derive(Debug, Clone, Deserialize)]
pub struct FaithSplitCfg {
    /// 主 C 占比。
    pub main: u8,
    /// 副 C 占比。
    pub sub: u8,
    /// 其余均分占比。
    pub rest_even: u8,
    /// 留存占比。
    pub reserve: u8,
    /// 溢出转淬炼石的汇率。
    pub overflow_to_forge: u32,
}

/// 献祭房参数。
#[derive(Debug, Clone, Deserialize)]
pub struct AltarCfg {
    /// 全队等级赠送。
    pub team_level_grant: u16,
    /// 神格倍率。
    pub essence_mult: f32,
    /// 单局上限。
    pub max_per_run: u8,
}

/// 转换为规则层的质变节点表。
#[must_use]
pub fn to_grades(file: &GradesFile) -> Grades {
    let tiers = file
        .grades
        .iter()
        .map(|g| GradeTier {
            level: g.level,
            name: g.name.clone(),
            grants: g.grants.iter().map(to_grant).collect(),
        })
        .collect();
    Grades::new(file.base.name.clone(), file.base.tag_slots, tiers)
}

fn to_grant(cfg: &GradeGrantCfg) -> GradeGrant {
    match cfg {
        GradeGrantCfg::UnlockTagSlot(n) => GradeGrant::UnlockTagSlot(*n),
        GradeGrantCfg::PassiveAura => GradeGrant::PassiveAura,
        GradeGrantCfg::SkillRange(n) => GradeGrant::SkillRange(*n),
        GradeGrantCfg::UltimateSkill => GradeGrant::UltimateSkill,
        GradeGrantCfg::CooldownReduction(x) => GradeGrant::CooldownReduction(*x),
        GradeGrantCfg::DeathImmune(n) => GradeGrant::DeathImmune(*n),
        GradeGrantCfg::HoverPose => GradeGrant::HoverPose,
        // 数值由 `crushing` 块提供；节点里的那份只用于提示策划"这里解锁了碾压"
        GradeGrantCfg::Crushing(_, _) => GradeGrant::Crushing,
        GradeGrantCfg::KillOverflow(x) => GradeGrant::KillOverflow(*x),
    }
}
