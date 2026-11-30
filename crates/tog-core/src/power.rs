//! 战力（PV）→ 战斗属性的换算。
//!
//! # 锚点
//! `docs/02 §3` 定死了两件事：`atk` 基准 100，且「PV 基准 100 就是 atk 的基准」。
//! 所以换算是纯线性：`k = PV / base.atk`，所有属性同比例放大。
//! 这样"PV 高 15%"在战斗里就是"每一下多打 15%、多扛 15%"，
//! 而不是另有一套只有模拟器认得的强度口径。
//!
//! # 为什么不在这里做"队伍总战力"
//! 队伍由谁组成、怎么分摊，是模拟器与关卡设计的决定，不是引擎的决定。
//! 引擎只回答"给我一个 PV，我还你一组属性"。

use crate::combat::Stats;

/// PV 与属性的线性换算器。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerModel {
    base: Stats,
}

impl PowerModel {
    /// 用 1 级裸装基准属性构造。`base.atk` 同时是 PV 的基准（100）。
    #[must_use]
    pub fn new(base: Stats) -> Self {
        Self { base }
    }

    /// 基准属性。
    #[must_use]
    pub fn base(&self) -> Stats {
        self.base
    }

    /// `pv` 对应的属性。负值按 0 处理。
    #[must_use]
    pub fn stats(&self, pv: f32) -> Stats {
        let k = (pv / self.base.atk.max(f32::EPSILON)).max(0.0);
        Stats {
            atk: self.base.atk * k,
            mag: self.base.mag * k,
            max_hp: self.base.max_hp * k,
            def: self.base.def * k,
            res: self.base.res * k,
            ..self.base
        }
    }

    /// 反查：这组属性相当于多少 PV。
    #[must_use]
    pub fn pv_of(&self, stats: &Stats) -> f32 {
        stats.atk / self.base.atk.max(f32::EPSILON)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Stats {
        Stats {
            atk: 100.0,
            mag: 100.0,
            max_hp: 1000.0,
            def: 50.0,
            res: 50.0,
            atk_speed: 0.80,
            crit_rate: 0.0,
            crit_dmg: 1.5,
            pen: 0.0,
        }
    }

    #[test]
    fn pv100等于裸装基准() {
        let m = PowerModel::new(base());
        let s = m.stats(100.0);
        assert_eq!(s, base());
    }

    #[test]
    fn 属性等比缩放() {
        let m = PowerModel::new(base());
        let s = m.stats(250.0);
        assert!((s.atk - 250.0).abs() < 1e-4);
        assert!((s.max_hp - 2500.0).abs() < 1e-3);
        assert!((s.def - 125.0).abs() < 1e-4);
        // 速率类属性不随 PV 缩放
        assert!((s.atk_speed - 0.80).abs() < f32::EPSILON);
    }

    #[test]
    fn 零与负pv不会产生负属性() {
        let m = PowerModel::new(base());
        assert_eq!(m.stats(0.0).atk, 0.0);
        assert_eq!(m.stats(-10.0).atk, 0.0);
    }
}
