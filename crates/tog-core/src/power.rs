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
    def_growth: f32,
}

impl PowerModel {
    /// 用 1 级裸装基准属性构造。`base.atk` 同时是 PV 的锚点（100）。
    ///
    /// 防御缩放指数默认 `1.0`（与生命/攻击同比例），即 2026-12-02 之前的旧口径。
    /// 正式战斗请走 [`PowerModel::from_rules`]，它读 `combat.ron` 的 `def_growth`。
    #[must_use]
    pub fn new(base: Stats) -> Self {
        Self {
            base,
            anchor: base.atk,
            kind: DamageKind::Physical,
            def_growth: 1.0,
        }
    }

    /// 按一场战斗的规则包构造。基准向量 + 防御缩放指数都从这里取。
    ///
    /// # 为什么要单独一个构造函数
    ///
    /// `PowerModel::new(rules.base_stats)` 分散在四处（实机敌人、量具敌人、量具玩家、
    /// 流派流水线）。防御指数若只接到其中三处，剩下那一处会静默沿用旧口径，
    /// 而症状是"量具里能过、游戏里过不了"——和 `docs/18 §6.3` 那次偏差同型。
    /// 所以让"基准向量"与"防御口径"只能一起取。
    #[must_use]
    pub fn from_rules(rules: &crate::Rules) -> Self {
        Self {
            base: rules.base_stats,
            anchor: rules.base_stats.atk,
            kind: DamageKind::Physical,
            def_growth: rules.battle.def_growth,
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
            def_growth: 1.0,
        }
    }

    /// 防御腿的 PV 缩放指数。`1.0` = 与生命/攻击同比例；`0.0` = 绝对值。
    ///
    /// 见 [`PowerModel::stats`] 的注释：这一项是"总战力是否随人数守恒"的开关。
    #[must_use]
    pub fn with_def_growth(mut self, exp: f32) -> Self {
        self.def_growth = exp.clamp(0.0, 1.0);
        self
    }

    /// 防御腿当前的缩放指数。
    #[must_use]
    pub fn def_growth(&self) -> f32 {
        self.def_growth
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
    ///
    /// # 两条腿的缩放率不同（2026-12-02）
    ///
    /// 生命/攻击/法强是**线性腿**，乘 `k = pv / anchor`；
    /// 防御/抗性是**凹腿**，乘 `k^def_growth`，默认指数 `0.0`（绝对值）。
    ///
    /// ## 为什么不能一起乘 k
    ///
    /// `MIT = DEF / (DEF + k_mit)` 是凹函数，所以"属性减半"不等于"减伤减半"，
    /// 而是**减伤掉得更多**。当队伍把同一个 PV 摊到更多人身上时：
    ///
    /// ```text
    /// 一个人拿 197 PV：DEF = 48×1.97 = 94.6 → 减伤 24.0% → EHP 系数 1.32
    /// 三个人各拿 65.7 PV：DEF = 48×0.657 = 31.5 → 减伤  9.5% → EHP 系数 1.11
    /// ```
    ///
    /// 总生命守住了（1×934 = 3×613），**总有效生命没守住**（2552 vs 2076）。
    /// 于是"团队战力不随人数增长"这句设计意图只在 DPS 腿成立，EHP 腿是漏的——
    /// 实测后果很硬：`SIM_UNITS=1` 首遍通关 BOSS 301，`SIM_UNITS=3` 要烧一点神火。
    ///
    /// **上阵是负收益**，而整个商店/布阵循环都在鼓励上阵。
    ///
    /// ## 指数取 0 的理由
    ///
    /// EHP ∝ `HP × 1/(1−MIT(DEF))`。要让 EHP 与 `k` 成正比，需要 `MIT` 与 `k` 无关，
    /// 即 `DEF` 不随 `k` 变——也就是指数 0。这不是权宜，是**唯一精确解**。
    ///
    /// 它也正好是参考表（`docs/王者万象棋英雄属性数值表.xlsx`）的做法：
    /// 防御/抗性只有 10/40/100/150/200 五个节点跳变、200 级封顶，
    /// 1 级到 999 级只从 20 涨到 32，而生命涨了 100 倍。
    /// 换句话说，**防御在他们那儿本来就是绝对值，不是成长属性**。
    ///
    /// ## 顺带修掉的两处
    ///
    /// ① **后期触顶**：旧口径下 `DEF = 92 × 27.39 = 2520`（999 级坦克），
    ///    减伤被 `cap = 0.75` 削平——六个原型的防御差异在高等级全部消失。
    /// ② **敌我漂移**：敌人单兵 PV 随幕递增（25 → 75），它的减伤从 4% 涨到 20%；
    ///    玩家单兵 PV 摊薄后几乎不动（5.7% → 9.5%）。最后一波除了 PV 差，
    ///    还白送敌人约 9pp 的 EHP——这是"幕一只有 BOSS 咬人"的一个隐藏来源。
    ///
    /// 指数留在参数里而不是写死 0：将来若要让防御重新随等级成长，
    /// 改配置即可，且量具 `tog-sim curve` 会立刻显示 EHP 不再守恒。
    #[must_use]
    pub fn stats(&self, pv: f32) -> Stats {
        let k = (pv / self.anchor.max(f32::EPSILON)).max(0.0);
        // `0.0f32.powf(0.0)` 在 Rust 里是 1，看起来正好，但 `k = 0` 表示
        // "这个单位没有战力"，它不该穿着一身防御上场——所以零先单独处理。
        let d = if k <= f32::EPSILON {
            0.0
        } else {
            k.powf(self.def_growth)
        };
        Stats {
            atk: self.base.atk * k,
            mag: self.base.mag * k,
            max_hp: self.base.max_hp * k,
            def: self.base.def * d,
            res: self.base.res * d,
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

    /// **人数守恒**：防御走绝对值时，同一份总 PV 摊给几个人，总有效血量不变。
    ///
    /// # 这条测试守的是什么
    ///
    /// `run::god_pv` 把全队 PV 除以人数——"人多每人更薄，总量不变"。
    /// 在 DPS 腿上这句话恒成立（线性），在 EHP 腿上**只有在 `MIT` 与 PV 无关时才成立**。
    /// 而 `MIT = DEF/(DEF+k)` 是凹的：DEF 跟着 k 缩，MIT 掉得比 k 更快，总 EHP 就掉。
    ///
    /// 实测（γ=1，6 尊，Lv108）：总 EHP 比 1 尊低 **27.8%**，总 DPS 一分不差。
    /// 也就是说"上阵更多英雄"是纯亏的——而整个商店/布阵循环都在鼓励上阵。
    #[test]
    fn 防御绝对值时总有效血量不随人数掉() {
        let total_pv = 300.0f32;
        let rules = test_rules();
        let ehp_at = |n: f32, growth: f32| {
            let m = PowerModel::new(base()).with_def_growth(growth);
            let s = m.stats(total_pv / n);
            let md = mitigation(s.def, 0.0, &rules);
            let mr = mitigation(s.res, 0.0, &rules);
            n * s.max_hp / ((1.0 - md) * (1.0 - mr)).sqrt()
        };
        let one = ehp_at(1.0, 0.0);
        for n in [2.0, 3.0, 4.0, 6.0] {
            let got = ehp_at(n, 0.0);
            assert!(
                (got / one - 1.0).abs() < 1e-4,
                "{n} 尊的总有效血量 {got:.1} 与 1 尊的 {one:.1} 不等：摊薄没有守恒"
            );
        }
    }

    /// **证红**：同一个式子，指数取 1.0（旧口径）就必须**不守恒**。
    ///
    /// 没有这一条，上面那条测试等于自证：谁也不知道那个 `abs() < 1e-4`
    /// 是因为口径正确，还是因为断言写宽了。守卫要先在已知坏样本上报警。
    #[test]
    fn 防御随战力涨时总有效血量会掉() {
        let total_pv = 300.0f32;
        let rules = test_rules();
        let ehp_at = |n: f32| {
            let m = PowerModel::new(base()).with_def_growth(1.0);
            let s = m.stats(total_pv / n);
            let md = mitigation(s.def, 0.0, &rules);
            let mr = mitigation(s.res, 0.0, &rules);
            n * s.max_hp / ((1.0 - md) * (1.0 - mr)).sqrt()
        };
        let one = ehp_at(1.0);
        let six = ehp_at(6.0);
        assert!(
            six < one * 0.85,
            "旧口径下 6 尊总 EHP {six:.1} 应显著低于 1 尊 {one:.1}（实测 −28%）"
        );
    }

    /// 指数不影响 `k = 1`：PV=100 时属性逐位等于原型向量。
    ///
    /// 这条是"改防御口径不动配平"的保证。`check_prototypes` 的 92–108
    /// 与 20 件装备的 `pv_t1` 全部在 PV≈100 上取值，若指数连 k=1 都要动，
    /// 那一整批反算会在不知不觉中全部偏掉。
    #[test]
    fn 防御指数不影响基准点() {
        for growth in [0.0, 0.5, 1.0] {
            let s = PowerModel::new(base()).with_def_growth(growth).stats(100.0);
            assert_eq!(s, base(), "指数 {growth} 在 PV=100 上改了属性");
        }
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
            // 与 `combat.ron` 同值。这条夹具只喂给 `combat_power`（配平口径），
            // 而配平在 PV≈100 上取值——`k = 1` 时指数怎么取都不影响结果，
            // 下面那条"PV 213 而非 200"验的是 `PowerModel::new` 的**旧口径**，
            // 与本字段无关（`new` 恒为 1.0）。
            def_growth: 0.0,
            crushing: crate::combat::Crushing {
                min_level: 999,
                level_ratio: 0.5,
                damage_mult: 3.0,
            },
            elements: crate::combat::Elements {
                advantage: 1.15,
                disadvantage: 0.90,
            },
            capture_log: false,
            advance_cost: 50.0,
            true_mult: 0.62,
            // 配平夹具只算 PV，不跑战斗；反应关掉与 combat.ron 关闭时同口径。
            reactions: crate::combat::Reactions::default(),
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
