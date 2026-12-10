//! 人口这一本账：基础值 + 一串带来源的修正 → 有效上限。
//!
//! # 为什么修正是列表而不是合计
//!
//! 玩家看到"人口 6"时无法判断是自己等级不够，还是被棋手扣了一格。
//! 把来源留着，界面才能说清"棋手·祭司 −1"——这也是允许容量下降的前提：
//! **可见的代价才是代价**。

use tog_config::Config;

use super::state::Pilot;
use super::types::CapacityMod;

impl Pilot {
    /// 这一级**有效**上阵人数：`clamp(基础 + Σ修正, 1, 几何上限)`。
    ///
    /// 三个分量的分工见 `docs/19 §12.5`。这里只强调一件事：
    /// **几何上限是 32，不是 6，也不是 8**。棋盘回答"放不放得下"，
    /// "设计允不允许"由修正项的配平负责。
    #[must_use]
    pub fn deploy_cap(&self, config: &Config) -> u8 {
        tog_config::pilot::effective_capacity(
            self.base_deploy_cap(config),
            self.capacity_mods.iter().map(|m| m.delta),
            config.rooms.board.geometric_capacity(),
        )
    }

    /// 记一条人口修正。同来源覆盖，不叠加——
    /// 否则同一枚铭文被重复应用时会静默涨人口，而没有任何东西会报错。
    pub fn set_capacity_mod(&mut self, source: impl Into<String>, delta: i8) {
        let source = source.into();
        if let Some(slot) = self.capacity_mods.iter_mut().find(|m| m.source == source) {
            slot.delta = delta;
        } else {
            self.capacity_mods.push(CapacityMod { source, delta });
        }
    }

    /// 当前生效的人口修正（界面显示"基础 6 · 修正 +3 = 9"用）。
    #[must_use]
    pub fn capacity_breakdown(&self, config: &Config) -> (u8, i16, u8) {
        let base = self.base_deploy_cap(config);
        let sum: i16 = self.capacity_mods.iter().map(|m| i16::from(m.delta)).sum();
        (base, sum, self.deploy_cap(config))
    }
}
