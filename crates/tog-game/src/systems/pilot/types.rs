//! 值对象：经验结算的结果、一次三选一、一条人口修正。
//!
//! 这里没有行为，只有"一次结算要报出哪些数"。它们被独立出来是因为
//! 这些形状会被日志、界面、以及测试同时读——写在使用处会让每一处
//! 各自长出一个"差不多"的结构体，然后慢慢漂开。

use tog_config::pilot::TalentTier;
use tog_core::pilot::LevelUp;

/// 每升一级额外返还的经验，按来源拆开。
///
/// # 为什么不合成一个数
///
/// 日志要能说清"这 2 点是朱武给的，还是勤学天赋给的"。合成之后
/// 排查时只能回去数配置，而配置会变。拆开的成本是两个 `u32`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct XpBonus {
    /// 在场英雄被动（朱武的「神机」）。
    pub hero: u32,
    /// 已拿天赋（银档「勤学」）。
    pub talent: u32,
}

impl XpBonus {
    /// 合计返还量。
    #[must_use]
    pub fn total(self) -> u32 {
        self.hero.saturating_add(self.talent)
    }
}

/// 一次加经验的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XpGain {
    /// 升级事件，按发生顺序（含连锁返还引起的那些）。
    pub ups: Vec<LevelUp>,
    /// 因升级而额外返还的经验总量。
    ///
    /// 它已经加进进度里了，这个数只是给日志与界面用的账：
    /// "这一手买经验，升级本身又还了我 4 点"。
    pub refunded: u32,
}

impl XpGain {
    /// 最终停在哪一级（没有升级时为 `None`）。
    #[must_use]
    pub fn last_level(&self) -> Option<u8> {
        self.ups.last().map(|u| u.level)
    }
}

/// 一次天赋三选一。
#[derive(Debug, Clone)]
pub struct TalentOffer {
    /// 哪一档。
    pub tier: TalentTier,
    /// 触发它的等级（界面写"Lv4 金档"用）。
    pub level: u8,
    /// 候选天赋 id，长度 = 该档的 `picks`（池子不足时更短）。
    pub ids: Vec<String>,
}

/// 一条人口修正。
#[derive(Debug, Clone)]
pub struct CapacityMod {
    /// 来源（界面与日志用）。
    pub source: String,
    /// 增量，可正可负。
    pub delta: i8,
}
