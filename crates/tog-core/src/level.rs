//! 等级系统：倍率分段、质变节点、XP 曲线。
//!
//! # 本模块不含任何数值
//! 所有数字来自 `config/grades.ron`，由 `crates/tog-config` 解析后构造
//! [`LevelCurve`] / [`Grades`] / [`XpCurve`] 注入。这是 `docs/07 §7` 的红线：
//! 「代码里不写死任何数值常数」——早先这里有一张 `const` 展开的 1000 项表，
//! 改一段斜率要同时改配置和代码，两份真理源必然漂移。
//!
//! # 铁律（docs/00 裁决 C）
//! 质变节点**不提供任何属性乘区**。属性成长全部由 [`LevelCurve`] 的分段斜率承载，
//! 节点只解锁机制（词条槽、光环、终极技、免死、碾压）。
//! 违反这条会让 999 级从 27 倍变成 49 倍，全套配平表作废。
//!
//! # 为什么仍然用查表
//! `mult` 在伤害结算里是热点（每次出手都要取）。逐级循环 999 次会让
//! 单波 24 单位的战斗产生约 2.4 万次无效浮点累加。
//! [`LevelCurve`] 在构造时把表算好（1000 项、约 4 KB），运行时退化为一次数组索引——
//! 与静态表同速，却能由配置驱动。

/// 等级区间。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelRange {
    /// 下限（含）。
    pub min: u16,
    /// 上限（含）。
    pub max: u16,
}

impl LevelRange {
    /// 构造区间。
    pub const fn new(min: u16, max: u16) -> Self {
        Self { min, max }
    }

    /// 把等级钳进区间。
    #[must_use]
    pub fn clamp(&self, level: u16) -> u16 {
        level.clamp(self.min, self.max)
    }
}

/// 倍率分段：`[from, to]` 内每级增幅 `per_level`。
///
/// 语义是**连续累积**：`mult(level) = mult(level-1) + slope_at(level)`，
/// `mult(min) = 1.0`。这条规则没有跨段空洞，可逆推，也便于校验锚点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelSegment {
    /// 起始级（含）。
    pub from: u16,
    /// 结束级（含）。
    pub to: u16,
    /// 该段内每级增幅。
    pub per_level: f32,
}

/// 曲线构造错误。配置写错时必须在这里炸，而不是在战斗里算出 NaN。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CurveError {
    /// `max <= min`，或 `min == 0`。
    InvalidRange,
    /// 分段自身非法：`from > to`、越界、或斜率为负。
    InvalidSegment {
        /// 分段下标。
        index: usize,
    },
    /// 某一级被多个分段覆盖。
    Overlap {
        /// 冲突等级。
        level: u16,
    },
    /// 某一级没有任何分段覆盖——会在倍率表里留下零增幅空洞。
    Gap {
        /// 缺失等级。
        level: u16,
    },
}

impl core::fmt::Display for CurveError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidRange => write!(f, "等级区间非法：要求 1 <= min < max"),
            Self::InvalidSegment { index } => {
                write!(f, "第 {index} 段倍率分段非法：越界、from > to 或斜率为负")
            }
            Self::Overlap { level } => write!(f, "{level} 级被多个分段重复覆盖"),
            Self::Gap { level } => write!(f, "{level} 级没有任何分段覆盖，倍率表会出现空洞"),
        }
    }
}

impl std::error::Error for CurveError {}

/// 等级 → 倍率的查表曲线。
#[derive(Debug, Clone, PartialEq)]
pub struct LevelCurve {
    range: LevelRange,
    table: Vec<f32>,
}

impl LevelCurve {
    /// 由分段构造。校验覆盖完整、无重叠、无空洞。
    ///
    /// # Errors
    /// 区间非法、分段越界、重叠、或留下未覆盖的等级时返回 [`CurveError`]。
    pub fn new(range: LevelRange, segments: &[LevelSegment]) -> Result<Self, CurveError> {
        if range.min == 0 || range.max <= range.min {
            return Err(CurveError::InvalidRange);
        }

        // 每级一格：`None` 表示还没被任何分段认领。
        // 用「先认领、后累加」两步，重叠与空洞都能在每个具体等级上抓到，
        // 而不是给出一个模糊的「分段数组不对」。
        let span = usize::from(range.max - range.min) + 1;
        let mut slopes: Vec<Option<f32>> = vec![None; span];

        for (index, seg) in segments.iter().enumerate() {
            if seg.from > seg.to
                || seg.from < range.min
                || seg.to > range.max
                || !seg.per_level.is_finite()
                || seg.per_level < 0.0
            {
                return Err(CurveError::InvalidSegment { index });
            }
            for level in seg.from..=seg.to {
                let slot = &mut slopes[usize::from(level - range.min)];
                if slot.is_some() {
                    return Err(CurveError::Overlap { level });
                }
                *slot = Some(seg.per_level);
            }
        }

        // 起始级自身不需要斜率（mult = 1.0）
        let mut table = vec![0.0f32; span];
        table[0] = 1.0;
        for step in 1..span {
            let level = range.min + step as u16;
            let slope = slopes[step].ok_or(CurveError::Gap { level })?;
            table[step] = table[step - 1] + slope;
        }

        Ok(Self { range, table })
    }

    /// 可查询的等级区间。
    #[must_use]
    pub fn range(&self) -> LevelRange {
        self.range
    }

    /// 等级倍率。越界自动钳到区间内。
    #[must_use]
    pub fn mult(&self, level: u16) -> f32 {
        let idx = usize::from(self.range.clamp(level)) - usize::from(self.range.min);
        self.table[idx]
    }

    /// 反查：倍率达到 `mult` 所需的等级（表上线性扫描，越界钳位）。
    ///
    /// 用途：把战力（PV）换算成敌人等级，让「神威碾压」在模拟里也能按等级判定，
    /// 而不是另外发明一套"敌人强度"字段。
    #[must_use]
    pub fn level_for_mult(&self, mult: f32) -> u16 {
        // 表单调递增，二分即可；1000 项线性扫描也够快，但二分更稳。
        let mut lo = 0usize;
        let mut hi = self.table.len() - 1;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.table[mid] < mult {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        self.range.min + lo as u16
    }

    /// 曲线在 `level` 处的单级增幅（用于校验与报表）。
    #[must_use]
    pub fn step(&self, level: u16) -> f32 {
        let clamped = self.range.clamp(level);
        if clamped <= self.range.min {
            return 0.0;
        }
        self.mult(clamped) - self.mult(clamped - 1)
    }
}

/// 质变节点授予的机制。
///
/// **不允许出现属性加成变体**：加一个 `StatMult` 就等于把裁决 C 推翻。
#[derive(Debug, Clone, PartialEq)]
pub enum GradeGrant {
    /// 词条槽提升到 N（配置写作 `UnlockTagSlot(2)`）。
    UnlockTagSlot(u8),
    /// 解锁被动光环。
    PassiveAura,
    /// 技能范围 +N。
    SkillRange(u8),
    /// 解锁终极技。
    UltimateSkill,
    /// 冷却缩减比例（0.25 = −25%）。
    CooldownReduction(f32),
    /// 免死次数。
    DeathImmune(u8),
    /// 悬浮姿态（纯表现）。
    HoverPose,
    /// 解锁神威碾压。数值以 `grades.ron` 的 `crushing` 块为准。
    Crushing,
    /// 击杀溢出伤害比例。
    KillOverflow(f32),
}

/// 一个质变节点。
#[derive(Debug, Clone, PartialEq)]
pub struct GradeTier {
    /// 达成等级。
    pub level: u16,
    /// 中文名，用于战报与 UI。
    pub name: String,
    /// 解锁的机制。
    pub grants: Vec<GradeGrant>,
}

/// 质变节点表。
#[derive(Debug, Clone, PartialEq)]
pub struct Grades {
    base_name: String,
    base_tag_slots: u8,
    tiers: Vec<GradeTier>,
}

impl Grades {
    /// 构造。`tiers` 会被按等级排序；重复等级只保留先出现的一个。
    #[must_use]
    pub fn new(base_name: impl Into<String>, base_tag_slots: u8, tiers: Vec<GradeTier>) -> Self {
        let mut tiers = tiers;
        tiers.sort_by_key(|t| t.level);
        tiers.dedup_by_key(|t| t.level);
        Self {
            base_name: base_name.into(),
            base_tag_slots,
            tiers,
        }
    }

    /// 未达首个节点时的档位名（配置里的「凡神」）。
    #[must_use]
    pub fn base_name(&self) -> &str {
        &self.base_name
    }

    /// 节点列表（不含基础档）。
    #[must_use]
    pub fn tiers(&self) -> &[GradeTier] {
        &self.tiers
    }

    /// 档位总数，含基础档。视觉分级直接用它做数组长度。
    #[must_use]
    pub fn tier_count(&self) -> usize {
        self.tiers.len() + 1
    }

    /// 等级所处的档位下标：`0` = 基础档，`n` = 第 n 个节点（1 起）。
    #[must_use]
    pub fn tier_index(&self, level: u16) -> usize {
        self.tiers.iter().filter(|t| t.level <= level).count()
    }

    /// 档位名。基础档返回 [`Self::base_name`]。
    #[must_use]
    pub fn name(&self, level: u16) -> &str {
        match self.tier_index(level) {
            0 => &self.base_name,
            n => &self.tiers[n - 1].name,
        }
    }

    /// 该档位的起始等级。基础档没有起点，返回 1。
    #[must_use]
    pub fn tier_start_level(&self, level: u16) -> u16 {
        match self.tier_index(level) {
            0 => 1,
            n => self.tiers[n - 1].level,
        }
    }

    /// 该等级生效的词条槽数量：取已达节点里最大的 `UnlockTagSlot`，默认基础值。
    #[must_use]
    pub fn tag_slots(&self, level: u16) -> u8 {
        let mut slots = self.base_tag_slots;
        for tier in self.tiers.iter().filter(|t| t.level <= level) {
            for grant in &tier.grants {
                if let GradeGrant::UnlockTagSlot(n) = grant {
                    slots = slots.max(*n);
                }
            }
        }
        slots
    }

    /// 该等级是否已解锁神威碾压（存在 `Crushing` 授予且已达其等级）。
    #[must_use]
    pub fn has_crushing(&self, level: u16) -> bool {
        self.crushing_tier_level().is_some_and(|min| level >= min)
    }

    /// 解锁碾压的等级。
    #[must_use]
    pub fn crushing_tier_level(&self) -> Option<u16> {
        self.tiers
            .iter()
            .find(|t| t.grants.contains(&GradeGrant::Crushing))
            .map(|t| t.level)
    }
}

/// 一个英雄的**个人等级**：阶位底子 + 同名卡合成，不含香火加成。
///
/// # 为什么单独算而不是直接写进 `GodEntry`
///
/// 个人等级是"这个英雄自己挣来的部分"：阶位是买牌时自带的，合成是玩家
/// 一张张喂出来的。香火加成是全队普涨，谁上阵都有——把两者分开，玩家
/// 才能看出"我合成的那尊比刚买的高 24 级"，而不会被"反正都涨到 19"抹平。
///
/// 数值全部由参数注入（`shop.ron`），这里不含任何常数。
#[must_use]
pub fn personal_level(rank: u8, merges: u8, rank_levels: u16, merge_levels: u16) -> u16 {
    u16::from(rank)
        .saturating_mul(rank_levels)
        .saturating_add(u16::from(merges).saturating_mul(merge_levels))
}

/// XP 曲线：`to_next(L) = base + per_level × L`。
///
/// 用 `f64` 而不是整数，是因为斜率本身是小数（1.2）；
/// 30 万量级上 `f64` 的精度远超需求，取整放在最后一步。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct XpCurve {
    /// 每级固定需求。
    pub base: f64,
    /// 每级线性增量。
    pub per_level: f64,
    /// 香火→等级加成的折算尺度：`bonus = tier(faith / divisor) - min_level`。
    ///
    /// # 为什么原始折算不能直接用
    ///
    /// 原公式下第 1 波 500 香火就是 Lv19，而它是**每个新买的英雄白拿**的：
    /// 买三个不同英雄 = 3×19 = 57 总等级，合成三次一个英雄 = 19+24 = 43。
    /// 散买永远压过主动合成，玩家没有任何理由去合卡。
    ///
    /// 除以这个尺度之后，第 1 波只给 +2 级，合成的 24 级才真正成为主角。
    /// 原始折算仍由 `Run::faith_tier()` 保留——敌人 PV 的配平锚在它上面，
    /// 改这个值不等于改敌人强度。
    pub bonus_divisor: u64,
}

impl XpCurve {
    /// 升到下一级所需 XP。
    #[must_use]
    pub fn to_next(&self, level: u16) -> u64 {
        let l = f64::from(level);
        (self.base + self.per_level * l).floor().max(0.0) as u64
    }

    /// 从 1 级升到 `level` 的**累计** XP（闭式，等价于逐级求和）。
    #[must_use]
    pub fn cumulative(&self, level: u16) -> u64 {
        let l = f64::from(level);
        let total = self.base * (l - 1.0) + self.per_level * (l - 1.0) * l / 2.0;
        total.floor().max(0.0) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试夹具：与 `config/grades.ron` 当前数值一致。
    /// 运行时的唯一真理源是配置文件；这里只是让规则层单测不依赖磁盘。
    fn segments() -> Vec<LevelSegment> {
        vec![
            LevelSegment {
                from: 1,
                to: 99,
                per_level: 0.0060,
            },
            LevelSegment {
                from: 100,
                to: 299,
                per_level: 0.0140,
            },
            LevelSegment {
                from: 300,
                to: 499,
                per_level: 0.0250,
            },
            LevelSegment {
                from: 500,
                to: 999,
                per_level: 0.0360,
            },
        ]
    }

    fn curve() -> LevelCurve {
        LevelCurve::new(LevelRange::new(1, 999), &segments()).expect("夹具分段必须合法")
    }

    fn grades() -> Grades {
        Grades::new(
            "凡神",
            1,
            vec![
                GradeTier {
                    level: 100,
                    name: "神格初显".into(),
                    grants: vec![GradeGrant::UnlockTagSlot(2)],
                },
                GradeTier {
                    level: 200,
                    name: "权柄觉醒".into(),
                    grants: vec![GradeGrant::PassiveAura, GradeGrant::SkillRange(1)],
                },
                GradeTier {
                    level: 300,
                    name: "法则加身".into(),
                    grants: vec![
                        GradeGrant::UltimateSkill,
                        GradeGrant::CooldownReduction(0.25),
                    ],
                },
                GradeTier {
                    level: 500,
                    name: "半神之躯".into(),
                    grants: vec![GradeGrant::DeathImmune(1), GradeGrant::HoverPose],
                },
                GradeTier {
                    level: 999,
                    name: "神威碾压".into(),
                    grants: vec![GradeGrant::Crushing, GradeGrant::KillOverflow(0.5)],
                },
            ],
        )
    }

    #[test]
    fn 倍率锚点在容差内() {
        let c = curve();
        let anchors = [
            (1u16, 1.00f32),
            (50, 1.29),
            (100, 1.61),
            (200, 2.99),
            (300, 4.42),
            (500, 9.43),
            (700, 16.59),
            (999, 27.39),
        ];
        for (level, expect) in anchors {
            let actual = c.mult(level);
            let err = (actual - expect).abs() / expect;
            assert!(
                err < 0.005,
                "{level} 级倍率 {actual:.4} 偏离锚点 {expect:.2}（{:.2}%）",
                err * 100.0
            );
        }
    }

    #[test]
    fn 倍率严格单调递增() {
        let c = curve();
        let mut prev = c.mult(1);
        for level in 2..=999 {
            let cur = c.mult(level);
            assert!(cur > prev, "{level} 级 ({cur:.4}) 未高于 {} 级", level - 1);
            prev = cur;
        }
    }

    #[test]
    fn 末段覆盖到999级不少一级() {
        let c = curve();
        assert!((c.mult(999) - 27.388).abs() < 1e-2, "999 级应为 27.39 倍");
        // 一级之差就是 0.036，必须能被区分
        assert!((c.mult(999) - c.mult(998) - 0.036).abs() < 1e-4);
    }

    #[test]
    fn 越界被钳位不panic() {
        let c = curve();
        assert_eq!(c.mult(0), c.mult(1));
        assert_eq!(c.mult(u16::MAX), c.mult(999));
    }

    #[test]
    fn 分段有空洞时构造失败() {
        let broken = vec![
            LevelSegment {
                from: 1,
                to: 99,
                per_level: 0.006,
            },
            // 100 缺失
            LevelSegment {
                from: 101,
                to: 999,
                per_level: 0.014,
            },
        ];
        assert_eq!(
            LevelCurve::new(LevelRange::new(1, 999), &broken),
            Err(CurveError::Gap { level: 100 })
        );
    }

    #[test]
    fn 分段重叠时构造失败() {
        let broken = vec![
            LevelSegment {
                from: 1,
                to: 100,
                per_level: 0.006,
            },
            LevelSegment {
                from: 100,
                to: 999,
                per_level: 0.014,
            },
        ];
        assert_eq!(
            LevelCurve::new(LevelRange::new(1, 999), &broken),
            Err(CurveError::Overlap { level: 100 })
        );
    }

    #[test]
    fn 质变节点边界() {
        let g = grades();
        assert_eq!(g.tier_index(1), 0);
        assert_eq!(g.tier_index(99), 0);
        assert_eq!(g.tier_index(100), 1);
        assert_eq!(g.tier_index(199), 1);
        assert_eq!(g.tier_index(200), 2);
        assert_eq!(g.tier_index(300), 3);
        assert_eq!(g.tier_index(499), 3);
        assert_eq!(g.tier_index(500), 4);
        assert_eq!(g.tier_index(998), 4);
        assert_eq!(g.tier_index(999), 5);
        assert_eq!(g.tier_count(), 6);
    }

    #[test]
    fn 档位名与起始等级() {
        let g = grades();
        assert_eq!(g.name(1), "凡神");
        assert_eq!(g.name(100), "神格初显");
        assert_eq!(g.name(999), "神威碾压");
        assert_eq!(g.tier_start_level(0), 1);
        assert_eq!(g.tier_start_level(450), 300);
    }

    #[test]
    fn 词条槽由授予驱动而不是写死() {
        let g = grades();
        assert_eq!(g.tag_slots(99), 1);
        assert_eq!(g.tag_slots(100), 2);
        assert_eq!(g.tag_slots(999), 2);
    }

    #[test]
    fn 碾压只在解锁档位及以上生效() {
        let g = grades();
        assert!(!g.has_crushing(998));
        assert!(g.has_crushing(999));
        assert_eq!(g.crushing_tier_level(), Some(999));
    }

    #[test]
    fn 个人等级只由阶位与合成决定() {
        // 香火加成不在公式里：它是全队普涨，不属于"这尊神自己挣的"。
        assert_eq!(personal_level(1, 0, 2, 8), 2);
        assert_eq!(personal_level(5, 0, 2, 8), 10);
        assert_eq!(personal_level(1, 3, 2, 8), 26);
        // 三个散人各 2 级 = 6，仍小于合成三次的一尊 26。
        assert!(personal_level(1, 3, 2, 8) > 3 * personal_level(1, 0, 2, 8));
    }

    #[test]
    fn 累计xp锚点() {
        let xp = XpCurve {
            base: 15.0,
            per_level: 1.2,
            bonus_divisor: 12,
        };
        assert_eq!(xp.cumulative(100), 7_425);
        assert_eq!(xp.cumulative(300), 58_305);
        assert_eq!(xp.cumulative(999), 613_171);
    }

    #[test]
    fn 单局香火只够一人到300级() {
        let xp = XpCurve {
            base: 15.0,
            per_level: 1.2,
            bonus_divisor: 12,
        };
        let budget = 58_500u64;
        assert!(xp.cumulative(300) <= budget, "300 级应买得起");
        assert!(
            xp.cumulative(400) > budget,
            "400 级必须买不起，否则「钱的上限」这个设计失效"
        );
    }

    #[test]
    fn xp需求单调() {
        let xp = XpCurve {
            base: 15.0,
            per_level: 1.2,
            bonus_divisor: 12,
        };
        for level in 1..999 {
            assert!(xp.to_next(level + 1) >= xp.to_next(level));
        }
    }
}
