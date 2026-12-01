//! 战力（PV）→ 战斗属性的换算。
//!
//! # 锚点
//! `docs/02 §3` 定死了两件事：`atk` 基准 100，且「PV 基准 100 就是 atk 的基准」。
//! 所以换算是纯线性：`k = PV / anchor`，所有属性同比例放大。
//! 这样"PV 高 15%"在战斗里就是"每一下多打 15%、多扛 15%"，
//! 而不是另有一套只有模拟器认得的强度口径。
//!
//! # 为什么锚点是一个独立字段（2026-12-01）
//! 原来 `k = pv / base.atk`，"基准向量"与"PV 锚点"是同一个数。这在只有一套
//! 基准属性时看不出问题，但**原型向量一进来就会静默出错**：
//! 法师原型的 `atk` 是 0（它的伤害走 `mag`），若仍按 `pv / base.atk` 取 k，
//! 任何 `pv > 0` 都会被放大成无穷大；即使 `atk` 写成 45，PV 100 也会被归一化成
//! `atk = 100`，法师凭空变强 2.2 倍。
//!
//! 所以锚点显式化：`new(base)` 仍取 `anchor = base.atk`（与旧行为逐位相同），
//! 原型走 [`PowerModel::anchored`]，由数据层把 `combat.ron` 的
//! `base_stats.atk`（= PV 100）传进来。**core 里因此不需要多一个常数。**
//!
//! # 为什么也不在这里做"队伍总战力"
//! 队伍由谁组成、怎么分摊，是模拟器与关卡设计的决定，不是引擎的决定。
//! 引擎只回答"给我一个 PV，我还你一组属性"。

use crate::combat::{BattleRules, DamageKind, Stats, mitigation};

/// PV 与属性的线性换算器。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerModel {
    base: Stats,
    anchor: f32,
    kind: DamageKind,
}

impl PowerModel {
    /// 用 1 级裸装基准属性构造。`base.atk` 同时是 PV 的锚点（100）。
    #[must_use]
    pub fn new(base: Stats) -> Self {
        Self {
            base,
            anchor: base.atk,
            kind: DamageKind::Physical,
        }
    }

    /// 指定 PV 锚点。原型向量用它——原型的 `atk` 可能为 0，不能当分母。
    ///
    /// `anchor` 非正时退化为 [`f32::EPSILON`]，避免除零产生 `inf` 属性；
    /// 真正的校验在数据层（`combat.ron` 的 `base_stats.atk` 必须 > 0）。
    #[must_use]
    pub fn anchored(base: Stats, anchor: f32) -> Self {
        Self {
            base,
            anchor,
            kind: DamageKind::Physical,
        }
    }

    /// 声明这套属性走哪条伤害腿。只影响 [`PowerModel::pv_of`] 的反查口径。
    #[must_use]
    pub fn with_kind(mut self, kind: DamageKind) -> Self {
        self.kind = kind;
        self
    }

    /// 基准属性。
    #[must_use]
    pub fn base(&self) -> Stats {
        self.base
    }

    /// PV 锚点。
    #[must_use]
    pub fn anchor(&self) -> f32 {
        self.anchor
    }

    /// 伤害类型。
    #[must_use]
    pub fn kind(&self) -> DamageKind {
        self.kind
    }

    /// `pv` 对应的属性。负值按 0 处理。
    #[must_use]
    pub fn stats(&self, pv: f32) -> Stats {
        let k = (pv / self.anchor.max(f32::EPSILON)).max(0.0);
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
    ///
    /// 用**这条腿的输出属性**反查，而不是恒用 `atk`——法师原型的 `atk` 是 0，
    /// 恒用 `atk` 会让它反查出 0 PV。
    ///
    /// **这是线性口径，不是配平口径。** 它只吃一条腿的单一属性，回答
    /// "这组属性对应多少 PV"；回答"这个单位整体多强"要用 [`combat_power`]。
    /// 两者在等比缩放时一致，在"只改一项属性"时分叉——装备校验必须用后者，
    /// 否则 `DEF +50` 会被线性单价算成 7 PV，而它实际的生存价值按
    /// `DEF/(DEF+k)` 的凹函数算是另一个数。
    #[must_use]
    pub fn pv_of(&self, stats: &Stats) -> f32 {
        let denom = self.kind.offense(&self.base).max(f32::EPSILON);
        self.anchor * self.kind.offense(stats) / denom
    }
}

/// 配平口径的综合有效战力：`sqrt(EHP × DPS)`。
///
/// # 口径
/// - `EHP = HP / sqrt((1−MIT(def)) × (1−MIT(res)))`：双防取**几何平均**，
///   因为一个单位在一局里既会被物理打也会被法术打，只按自己那条腿算等于假装
///   另一半敌人不存在。`docs/17 §3` 的六原型配平用的就是这个口径。
/// - `DPS = 攻速 × kind.offense(stats) × 暴击期望`：输出只用**它自己那条腿**。
///
/// # 为什么 DPS 不用 `max(atk, mag)`
/// 引擎里 `Unit::dmg_kind` 一旦定下就只读那一条腿（`combat.rs` 的调用点）。
/// 若这里取 `max`，一件给法师加了 200 点 `atk` 的装备会在度量上"加分"，
/// 而实战里法师仍然只读 `mag`、一点伤害都不多——**度量与引擎分叉，
/// 校验就会替一件废装备背书**。用 `kind` 取腿，两处永远同向。
///
/// # 为什么放在 `tog-core` 而不是 `tog-config`
/// 它是度量，不是平衡数值：公式里的 `k`/`cap` 来自 [`BattleRules`]，
/// 一个常数都没多。`tog-config` 的六原型校验与装备对账都必须用它，
/// 各写一份就等于允许两份实现悄悄漂移——而它们迟早会漂移。
#[must_use]
pub fn combat_power(stats: &Stats, kind: DamageKind, rules: &BattleRules) -> f32 {
    let mit = |d: f32| mitigation(d, 0.0, rules);
    let survivability = (1.0 - mit(stats.def)).max(1e-4) * (1.0 - mit(stats.res)).max(1e-4);
    let ehp = stats.max_hp / survivability.sqrt();
    let crit = 1.0 + stats.crit_rate / 100.0 * (stats.crit_dmg - 1.0);
    let dps = stats.atk_speed * kind.offense(stats) * crit;
    (ehp * dps).sqrt()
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

    /// 法师原型：`atk` 为 0、伤害走 `mag`，锚点仍是 100。
    ///
    /// 这条是"锚点必须独立"的探针：若还用 `pv / base.atk`，
    /// `atk = 0` 会除出无穷大，`atk = 45` 会把 PV 100 归一化成 `atk = 100`。
    #[test]
    fn 法术原型的锚点不被atk污染() {
        let mage = Stats {
            atk: 0.0,
            mag: 129.0,
            max_hp: 787.0,
            def: 42.0,
            res: 78.0,
            atk_speed: 0.78,
            ..base()
        };
        let m = PowerModel::anchored(mage, 100.0).with_kind(DamageKind::Magical);

        // PV 100 必须原样返回原型向量——不归一化
        assert_eq!(m.stats(100.0), mage);
        let twice = m.stats(200.0);
        assert!((twice.mag - 258.0).abs() < 1e-3, "mag 应线性放大");
        assert!(
            (twice.atk - 0.0).abs() < f32::EPSILON,
            "atk 为 0 就一直是 0"
        );

        // 反查走 mag，不走 atk（否则法师永远是 0 PV）
        assert!((m.pv_of(&twice) - 200.0).abs() < 1e-3);
        assert!((PowerModel::anchored(mage, 100.0).pv_of(&mage) - 0.0).abs() < 1e-6);
    }

    /// 配平口径用的规则包：与 `combat.ron` 当前的 `k=300 / cap=0.75` 一致。
    fn test_rules() -> BattleRules {
        BattleRules {
            tick_hz: 60.0,
            timeout_secs: 45.0,
            mitigation: crate::combat::Mitigation {
                k: 300.0,
                cap: 0.75,
            },
            crushing: crate::combat::Crushing {
                min_level: 999,
                level_ratio: 0.5,
                damage_mult: 3.0,
            },
            capture_log: false,
        }
    }

    /// 配平口径在裸装基准上的绝对值。
    ///
    /// 手算：`MIT(50)=50/350=0.1429`，`EHP=1000/sqrt(0.8571²)=1166.7`，
    /// `DPS=0.80×100=80`，`sqrt(1166.7×80)=305.5`。
    ///
    /// **注意它不是线性的**：`PowerModel::stats(200)` 的 PV ≈ 213 而不是 200，
    /// 因为 `def`/`res` 随 PV 一起放大，而 `DEF/(DEF+k)` 是凹函数——
    /// 这正是 `docs/17 §2.1` 说的"第二个天花板"。所以不要用这条断言
    /// 去反推"PV 翻倍属性翻倍"，那条不成立。
    #[test]
    fn 配平口径在裸装基准上是305点5() {
        let rules = test_rules();
        let got = combat_power(&base(), DamageKind::Physical, &rules);
        assert!((got - 305.5).abs() < 0.5, "裸装基准配平战力 {got}");
    }

    /// 反向腿装备加不出分：法师拿 `atk` 件，战力一分不涨。
    ///
    /// 这是"度量必须与引擎同向"的探针：引擎里法师的 `dmg_kind` 是 `Magical`，
    /// 它的 `atk` 再大也打不出物理伤害。
    #[test]
    fn 反向腿装备对配平口径无效() {
        let rules = test_rules();
        let mage = Stats {
            atk: 0.0,
            mag: 129.0,
            max_hp: 787.0,
            def: 42.0,
            res: 78.0,
            atk_speed: 0.78,
            ..base()
        };
        let with_atk = Stats { atk: 400.0, ..mage };
        let p0 = combat_power(&mage, DamageKind::Magical, &rules);
        let p1 = combat_power(&with_atk, DamageKind::Magical, &rules);
        assert!((p1 - p0).abs() < 1e-4, "反向腿不该加分，{p0} → {p1}");
    }
}
