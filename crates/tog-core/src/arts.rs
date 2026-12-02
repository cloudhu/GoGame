//! 战技：每一尊神"什么时候来一下"。
//!
//! # 为什么需要它
//!
//! 在这之前，一尊神进战斗时**只带两样东西进**：`proto`（六种原型之一）和
//! 等级折算的属性。`role` / `rank` / `note` / 阵营一个都不进战斗结算。
//! 于是 32 尊神在战斗里只有 6 种行为——两个同阶同原型的神
//! （例如老子与尼约德：同 5 阶、同法师、逐位相同的属性）是**逐位可互换**的。
//! 卡面写着不同的名字和不同的机制说明，打起来一模一样。
//!
//! 战技把第三样东西送进战斗：**同一份属性，不同的节奏**。
//!
//! # 为什么是"切出来"，不是"加进去"
//!
//! 如果战技是白送的，32 张牌全体变强，账面 PV 与实测血线会同时上漂——
//! 那不是"卡牌有差异"，那是"发了一轮福利"。所以战技的收益
//! **从该原型的基础属性里切出来**：先扣掉等价的属性，再由触发器按节奏还回去。
//! 净收益为零，形状不同。
//!
//! 换算用的是装备层已有的 [`crate::gear::price`]——同一套"条件 → 等效属性"的
//! 定价表，不另造一套。但**切的方向要反着算**，见 [`Art::carve`]。
//!
//! # 五门战技
//!
//! | 战技 | 触发 | 效果 | 等价 | 切出 |
//! |---|---|---|---|---|
//! | 疾风 | 每 2 击 | ×1.4 | 输出 +20% | 输出 −16.7% |
//! | 破军 | 每 3 击 | ×1.6 | 输出 +20% | 输出 −16.7% |
//! | 蓄势 | 每 4 击 | ×1.8 | 输出 +20% | 输出 −16.7% |
//! | 铁壁 | 每 4 次受击 | 免伤 1 次 | 生命 +33% | 生命 −25% |
//! | 背水 | 血量跌破 40% | 回 45% | 生命 +45% | 生命 −31% |
//!
//! 前三门是**同一个期望、三种节拍**：手快的（刺客/游侠）每一次都小爆一下，
//! 手慢的（坦克/法师）攒够四下才炸一次。第四、五门给的是"活下去"而不是"打得快"。
//!
//! 三门前三行等价相同是**刻意的**：同阶同原型的神可以落到不同战技上，
//! 而不会因为"哪个战技强"出现隐形的优劣排序。上表右列由
//! [`Art::carve`] 现场算出，不写死在代码里——写死的话，改一处触发参数
//! 就要记得改另一处切出量，而漏改的症状是"这张牌悄悄变强了一点"。

use crate::combat::DamageKind;
use crate::gear::{Burst, GearStat, GearTrigger, Standing, Trigger, price};

/// 一门战技。
///
/// 用固定枚举而不是 `(Trigger, Burst)` 任意组合：能进这里的每一门都必须
/// **可定价**（[`price`] 返回 `Some`），否则切不出等价的属性，战技就变成了白送。
/// 枚举把"可定价"这件事挡在编译期——`price` 不认识的组合根本写不出来。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Art {
    /// 疾风：每 2 击 ×1.4。给手快的原型（刺客 / 游侠）。
    Swift,
    /// 破军：每 3 击 ×1.6。中间档，也是默认给"没有明显节拍偏好"的神。
    Cleave,
    /// 蓄势：每 4 击 ×1.8。给手慢的原型（坦克 / 法师 / 辅助）。
    Charge,
    /// 铁壁：每 4 次受击免伤 1 次。给站前排的。
    Bulwark,
    /// 背水：血量首次跌破 40% 时回 45% 血。给"必须站住才有用"的。
    LastStand,
}

impl Art {
    /// 全部五门，顺序固定（配置校验与卡面文案都靠它）。
    pub const ALL: [Self; 5] = [
        Self::Swift,
        Self::Cleave,
        Self::Charge,
        Self::Bulwark,
        Self::LastStand,
    ];

    /// 中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Swift => "疾风",
            Self::Cleave => "破军",
            Self::Charge => "蓄势",
            Self::Bulwark => "铁壁",
            Self::LastStand => "背水",
        }
    }

    /// 触发时机。
    #[must_use]
    pub fn when(self) -> Trigger {
        match self {
            Self::Swift => Trigger::EveryNthHit(2),
            Self::Cleave => Trigger::EveryNthHit(3),
            Self::Charge => Trigger::EveryNthHit(4),
            Self::Bulwark => Trigger::EveryNthHurt(4),
            Self::LastStand => Trigger::OnHpBelow(40),
        }
    }

    /// 触发后发生什么。
    #[must_use]
    pub fn burst(self) -> Burst {
        match self {
            Self::Swift => Burst::HitMult(1.4),
            Self::Cleave => Burst::HitMult(1.6),
            Self::Charge => Burst::HitMult(1.8),
            Self::Bulwark => Burst::Dodge,
            Self::LastStand => Burst::HealSelf(0.45),
        }
    }

    /// 交给 [`crate::combat::Unit`] 的触发器。
    ///
    /// 与装备触发器是同一个类型、同一个 [`crate::gear::GearState`]：
    /// 战斗中"第几次出手"只有一个计数器，两种来源各推一份就会有两个真相。
    #[must_use]
    pub fn trigger(self) -> GearTrigger {
        GearTrigger::new(self.when(), self.burst())
    }

    /// 卡面上一行字。**由触发器现场生成**，不在配置里另写一份——
    /// 另写一份的后果是"卡面写每 3 击、打起来是每 4 击"，而没有人会发现。
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Swift | Self::Cleave | Self::Charge => {
                let (n, m) = match (self.when(), self.burst()) {
                    (Trigger::EveryNthHit(n), Burst::HitMult(m)) => (n, m),
                    _ => unreachable!("三门出手类战技的触发与效果是固定的"),
                };
                format!("每 {n} 击 ×{m:.1}")
            }
            Self::Bulwark => {
                let n = match self.when() {
                    Trigger::EveryNthHurt(n) => n,
                    _ => unreachable!("铁壁按受击计数"),
                };
                // 卡面只有约 10 个汉字宽（手牌 112px / 字号 9.2），
                // 写成"每 4 次受击免伤 1 次"会折行、把下面那行顶掉。
                // 折行的那一版截图见 `docs/18 §6.12`：两条战技文案都占了两行。
                format!("每 {n} 受击免 1 次")
            }
            Self::LastStand => {
                let (th, p) = match (self.when(), self.burst()) {
                    (Trigger::OnHpBelow(th), Burst::HealSelf(p)) => (th, p),
                    _ => unreachable!("背水按血量阈值"),
                };
                // 不带"（一次）"：触发式效果本来就都是一次性的
                // （`gear.rs` 的 `Burst` 全部不驻留），写出来只是占格子。
                // 真要强调，写在文档里，不写在卡片上。
                format!("跌破 {th}% 回 {:.0}%", p * 100.0)
            }
        }
    }

    /// 从原型属性里切出的那一份（**负数**）。`ratio` 是兑现率补偿，见下。
    ///
    /// # 为什么不是直接把 [`price`] 的结果取负
    ///
    /// `price` 回答的是"这个条件等价于**多少**属性"，返回的百分比是
    /// **乘区**口径：`+0.2` 表示 ×1.2。要把 ×1.2 抵掉，得切掉 `0.2/1.2 = 16.7%`，
    /// 而不是 20%——切 20% 再还 20%，净结果是 ×0.96，每张牌都悄悄弱了 4%。
    ///
    /// 所以统一用 `c = x / (1 + x)`：`(1 − c) × (1 + x) = 1`。
    ///
    /// # `ratio` 是什么，为什么它小于 1
    ///
    /// 上面那条恒等式假设**出手次数趋于无穷**。而一场波次战斗只打 5–10 下：
    /// "每 4 击 ×1.8"在这场里只兑现一次，切出却按无限场算的 16.7%——
    /// 于是每个带战技的单位都白白弱一截。
    ///
    /// 实测（`tog-sim run` 的【P0 三件套】一节）：`ratio = 1.0` 时最低血线
    /// 从 46% 掉到 36%，**掉出 5pp 的预算**。这不是"战技太弱"，是"账算错了"——
    /// 兑现率必须进公式，而不是留给玩家当隐形税。
    ///
    /// `ratio` 的取值由实测反解（见 `factions.ron` 的 `arts.carve_ratio`），
    /// 不是拍的。改任何一门战技的触发参数（`n` / `m` / 阈值），兑现率都会变，
    /// 那时必须重跑量具重解这个数——所以它有单测盯着量级，配置层盯着区间。
    ///
    /// # 为什么可能返回 `None`
    ///
    /// [`price`] 对不可定价的条件返回 `None`。枚举里的五门都可定价，
    /// 但这里不 `unwrap`：返回 `None` 让调用方（配置校验）能当场报错，
    /// 而不是在某个凌晨因为一次配置改动 panic 在开战帧。
    #[must_use]
    pub fn carve(self, kind: DamageKind, ratio: f32) -> Option<Standing> {
        let priced = price(self.when(), self.burst(), kind)?;
        let p = priced.first()?;
        let cut = p.pct / (1.0 + p.pct);
        Some(Standing::new(p.stat, -cut * ratio.clamp(0.0, 1.0)))
    }

    /// 切出量落在哪条腿上（卡面/校验用）。
    #[must_use]
    pub fn carve_stat(self, kind: DamageKind) -> Option<GearStat> {
        self.carve(kind, 1.0).map(|s| s.stat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 五门战技都必须可定价——不可定价就切不出等价属性，战技会变成白送。
    #[test]
    fn 五门战技都能切出等价的属性() {
        for art in Art::ALL {
            for kind in [DamageKind::Physical, DamageKind::Magical] {
                let cut = art.carve(kind, 1.0).unwrap_or_else(|| {
                    panic!("{} 在 {kind:?} 上不可定价", art.name());
                });
                assert!(cut.pct < 0.0, "{} 的切出量必须是负数", art.name());
            }
        }
    }

    /// 切出量与还量互为倒数：`(1 − c) × (1 + x) = 1`。
    ///
    /// 这条是"总 PV 不变"的全部内容。它一旦不成立，32 张牌会一起变强或一起变弱，
    /// 而这在单局实测里看起来只是"血线漂了几个点"——最容易被当成噪声放过去。
    #[test]
    fn 切出量与还量互为倒数() {
        for art in Art::ALL {
            for kind in [DamageKind::Physical, DamageKind::Magical] {
                let cut = art.carve(kind, 1.0).expect("可定价");
                let pay = price(art.when(), art.burst(), kind).expect("可定价");
                let net = (1.0 + cut.pct) * (1.0 + pay[0].pct);
                assert!(
                    (net - 1.0).abs() < 1e-6,
                    "{} 切掉 {:.4} 却还回 {:.4}，净值 {net:.6}（应为 1）",
                    art.name(),
                    -cut.pct,
                    pay[0].pct
                );
            }
        }
    }

    /// 三门出手类战技的切出量必须**完全一致**。
    ///
    /// 它们在期望上等价（都是输出 +20%），所以同阶同原型的两尊神可以分别落到
    /// 疾风与蓄势上，而不产生优劣。若哪天把 ×1.4 改成 ×1.5，
    /// 这条会立刻红——那正是"同阶同原型可以随便选"这句话失效的时刻。
    #[test]
    fn 三门出手类战技等价() {
        let a = Art::Swift.carve(DamageKind::Physical, 1.0).expect("可定价");
        let b = Art::Cleave
            .carve(DamageKind::Physical, 1.0)
            .expect("可定价");
        let c = Art::Charge
            .carve(DamageKind::Physical, 1.0)
            .expect("可定价");
        assert!((a.pct - b.pct).abs() < 1e-6);
        assert!((b.pct - c.pct).abs() < 1e-6);
        assert_eq!(a.stat, GearStat::Atk, "物理原型的输出腿是攻击");
        // 法师切的是法强：切到攻击上等于什么都没切（法师 atk = 0）。
        assert_eq!(
            Art::Cleave.carve(DamageKind::Magical, 1.0).map(|s| s.stat),
            Some(GearStat::Mag)
        );
    }

    /// 兑现率补偿必须**只会减轻切出**，不会加码。
    ///
    /// `ratio > 1` 等于"既拿战技又比原型更强"——那条路通向的是
    /// "所有卡都得挑带战技的"，而每张卡都带战技，于是等于全局加战力。
    #[test]
    fn 兑现率补偿只肯减轻不肯加码() {
        let full = Art::Cleave
            .carve(DamageKind::Physical, 1.0)
            .expect("可定价");
        let half = Art::Cleave
            .carve(DamageKind::Physical, 0.5)
            .expect("可定价");
        assert!((half.pct - full.pct * 0.5).abs() < 1e-6);
        // 越界的入参被夹住：2.0 当 1.0，-1.0 当 0.0（不切）。
        let over = Art::Cleave
            .carve(DamageKind::Physical, 2.0)
            .expect("可定价");
        assert!((over.pct - full.pct).abs() < 1e-6);
        let zero = Art::Cleave
            .carve(DamageKind::Physical, -1.0)
            .expect("可定价");
        assert!(zero.pct.abs() < 1e-6);
    }

    /// 卡面文案必须由触发器生成，且能读。
    #[test]
    fn 卡面文案与触发器同源() {
        assert_eq!(Art::Swift.label(), "每 2 击 ×1.4");
        assert_eq!(Art::Cleave.label(), "每 3 击 ×1.6");
        assert_eq!(Art::Charge.label(), "每 4 击 ×1.8");
        assert_eq!(Art::Bulwark.label(), "每 4 受击免 1 次");
        assert_eq!(Art::LastStand.label(), "跌破 40% 回 45%");
        // 卡面一行的宽度上限：**按显示列算，不按字符数**。
        //
        // 手牌宽 112px、字号 9.2px（`CardMetrics` 的 body），正文区扣掉左右内边距
        // 约 100px；一个汉字占 2 列 ≈ 9.2px，所以一行的容量约 20 列。
        // 取 16 列留一成余量：字距与 `×` 这类全角符号的实际宽度比估算略大，
        // 而**折行的代价是把下面那行顶掉**（第一版"每 4 次受击免伤 1 次"就是这么折的，
        // 见 `docs/18 §6.12` 的截图）。
        //
        // 数 `chars()` 是不够的：`跌破 40% 回 45%` 12 个字符，但只有 8 个是汉字，
        // 实际只占 15 列。按字符数会把它误判成"太长"。
        for art in Art::ALL {
            let cols: usize = art
                .label()
                .chars()
                .map(|c| if c.is_ascii() { 1 } else { 2 })
                .sum();
            assert!(
                cols <= 16,
                "{} 的卡面文案「{}」占 {cols} 列，会折行（上限 16 列）",
                art.name(),
                art.label()
            );
        }
    }

    /// 触发器真的会触发（不是把参数接错了）。
    ///
    /// 这里数的是"第几次出手拿到乘数"，与 `gear.rs` 的计数语义同源。
    #[test]
    fn 出手类战技在指定节拍上生效() {
        let mut g = crate::gear::GearState::new(vec![Art::Cleave.trigger()]);
        for i in 1..=6 {
            g.note_hit();
            let m = g.take_hit_mult();
            if i % 3 == 0 {
                assert!((m - 1.6).abs() < 1e-6, "第 {i} 击应 ×1.6，实际 {m}");
            } else {
                assert!((m - 1.0).abs() < 1e-6, "第 {i} 击不该触发");
            }
        }
    }
}
