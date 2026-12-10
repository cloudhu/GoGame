//! 等级表怎么读：基础人口、商店阶位、还差多少经验、补一管要多少体力。
//!
//! 这四件事共同的形状是"当前等级 → 配置里的某个数"。它们不写任何状态，
//! 所以放在一起也不会出现"谁先写"的问题。

use tog_config::Config;

use super::state::Pilot;

impl Pilot {
    /// 这一级**基础**允许的上阵人数（等级表原值，不含修正）。
    #[must_use]
    pub fn base_deploy_cap(&self, config: &Config) -> u8 {
        config.pilot.level(self.level()).deploy_cap
    }

    /// 这一级能刷到的最高商店阶位。
    ///
    /// 商店层还没建，这个值现在只出现在界面上——但它必须是**从配置读的**，
    /// 而不是界面上写死的"6 阶"，否则商店建起来那天会发现两处不一致。
    #[must_use]
    pub fn rank_cap(&self, config: &Config) -> u8 {
        config.pilot.level(self.level()).rank_cap
    }

    /// 升到下一级还差多少经验。满级返回 `None`。
    #[must_use]
    pub fn to_next(&self, config: &Config) -> Option<u32> {
        let curve = xp_curve(config);
        self.progress.remaining(&curve)
    }

    /// **补齐制**下升到下一级要花多少体力。满级返回 `None`。
    ///
    /// # 为什么 UI 不许自己算
    ///
    /// "缺口 × 汇率"看起来是一行算术，但它有四个输入（当前经验、等级曲线、
    /// 汇率、以及将来的折扣天赋）。任何一处被写进界面，就会出现
    /// "按钮上写 12、扣的是 17"——这类缺陷不会崩，只会让玩家失去信任。
    /// 所以价格只有这一个出口，按钮、toast、日志、量具都读它。
    ///
    /// 缺口为 0 时返回 `Some(0)`：那一帧刚好够升级、只是还没结算。
    /// 调用方按 `>= 1` 判断"这一笔值不值得点"，不要在这里替它编一个最小值。
    #[must_use]
    pub fn energy_to_next(&self, config: &Config) -> Option<u32> {
        let gap = self.to_next(config)?;
        let rate = config.economy.stamina.xp_per_energy.max(1);
        Some(gap.saturating_mul(rate))
    }
}

/// 从配置取出六级需求曲线。
#[must_use]
pub fn xp_curve(config: &Config) -> Vec<u32> {
    config.pilot.levels.iter().map(|l| l.xp_to_next).collect()
}
