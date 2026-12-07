//! 规则参数包。
//!
//! 一局游戏需要的全部"数值"都在这里，一次性由数据层构造注入。
//!
//! # 为什么要打成一个包
//! 早先每个模块各自持有常量，调用方无从知道"这场比赛用的是哪套数值"。
//! 打成一个 `Rules` 之后，游戏层与模拟器拿的是同一份构造结果，
//! 测试也可以只构造一次夹具、传给所有需要它的地方——参数从隐式变成显式。

use crate::combat::{BattleRules, Stats};
use crate::level::{Grades, LevelCurve, XpCurve};
use crate::synergy::SynergyRules;

/// 全部规则参数。
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    /// 等级 → 倍率查表。
    pub level: LevelCurve,
    /// 质变节点表。
    pub grades: Grades,
    /// XP 曲线。
    pub xp: XpCurve,
    /// 战斗参数。
    pub battle: BattleRules,
    /// 1 级裸装基准属性。
    pub base_stats: Stats,
    /// 词条连携参数。
    pub synergy: SynergyRules,
}

impl Rules {
    /// 校验内部一致性：战斗参数合法，且碾压的解锁等级与质变节点表一致。
    ///
    /// # Errors
    /// 参数越界或两处配置互相矛盾时返回 [`RulesError`]。
    pub fn validate(&self) -> Result<(), RulesError> {
        self.battle.validate()?;
        self.synergy.validate()?;
        if let Some(min) = self.grades.crushing_tier_level()
            && self.battle.crushing.min_level != min
        {
            return Err(RulesError::CrushingTierMismatch {
                table: min,
                battle: self.battle.crushing.min_level,
            });
        }
        Ok(())
    }
}

/// 规则包一致性错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesError {
    /// 战斗参数非法。
    Battle(crate::combat::RulesError),
    /// 词条连携参数非法。
    Synergy(crate::synergy::SynergyError),
    /// 碾压解锁等级在 `grades.ron` 与 `combat` 注入值之间不一致。
    CrushingTierMismatch {
        /// 质变节点表里声明解锁碾压的等级。
        table: u16,
        /// 注入到战斗参数里的解锁等级。
        battle: u16,
    },
}

impl core::fmt::Display for RulesError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Battle(e) => write!(f, "{e}"),
            Self::Synergy(e) => write!(f, "{e}"),
            Self::CrushingTierMismatch { table, battle } => write!(
                f,
                "碾压解锁等级不一致：质变节点表为 {table}，战斗参数为 {battle}"
            ),
        }
    }
}

impl std::error::Error for RulesError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Battle(e) => Some(e),
            Self::Synergy(e) => Some(e),
            Self::CrushingTierMismatch { .. } => None,
        }
    }
}

impl From<crate::synergy::SynergyError> for RulesError {
    fn from(value: crate::synergy::SynergyError) -> Self {
        Self::Synergy(value)
    }
}

impl From<crate::combat::RulesError> for RulesError {
    fn from(value: crate::combat::RulesError) -> Self {
        Self::Battle(value)
    }
}
