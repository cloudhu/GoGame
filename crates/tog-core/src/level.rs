//! 等级系统：倍率分段、质变节点、XP 曲线。
//!
//! # 铁律（docs/00 裁决 C）
//! 质变节点**不提供任何属性乘区**。属性成长全部由 [`SLOPE_SEGMENTS`] 分段斜率承载，
//! 节点只解锁机制（词条槽、光环、终极技、免死、碾压）。
//! 违反这条会让 999 级从 27 倍变成 49 倍，全套配平表作废。
//!
//! # 为什么用查表而不是逐级累加
//! `level_mult` 在战斗结算里是热点（每次伤害计算都要取）。逐级循环 999 次
//! 会让单波 24 单位的战斗产生约 2.4 万次无效浮点累加。
//! 编译期把 1000 项表展开成 `static`，运行时退化为一次数组索引。

/// 等级下限。
pub const MIN_LEVEL: u16 = 1;
/// 等级上限。
pub const MAX_LEVEL: u16 = 999;

/// 倍率分段：`(起始级, 结束级, 每级增幅)`。
///
/// 与 `config/grades.ron` 的 `slope_segments` 一一对应。
/// 注意末段写 `999` 而不是配置里的 `998`——配置存在 off-by-one，见
/// `docs/13-原型实现说明.md` 的"配置勘误"。
pub const SLOPE_SEGMENTS: [(u16, u16, f32); 4] = [
    (1, 99, 0.0060),
    (100, 299, 0.0140),
    (300, 499, 0.0250),
    (500, 999, 0.0360),
];

/// 质变节点。到达该等级时解锁新机制。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grade {
    /// 1–99 级：凡神。裸装基础属性。
    Mortal,
    /// 100 级：神格初显。词条槽 1 → 2。
    DivineSpark,
    /// 200 级：权柄觉醒。解锁被动光环、技能范围 +1。
    Authority,
    /// 300 级：法则加身。解锁终极技、冷却 −25%。
    Law,
    /// 500 级：半神之躯。免疫一次致死、悬浮姿态。
    Demigod,
    /// 999 级：神威碾压。对等级低于自身 50% 的目标伤害 ×3。
    Crushing,
}

impl Grade {
    /// 该等级所处的质变阶段。
    pub const fn of(level: u16) -> Grade {
        if level >= 999 {
            Grade::Crushing
        } else if level >= 500 {
            Grade::Demigod
        } else if level >= 300 {
            Grade::Law
        } else if level >= 200 {
            Grade::Authority
        } else if level >= 100 {
            Grade::DivineSpark
        } else {
            Grade::Mortal
        }
    }

    /// 中文名，用于战报与 UI。
    pub const fn name(self) -> &'static str {
        match self {
            Grade::Mortal => "凡神",
            Grade::DivineSpark => "神格初显",
            Grade::Authority => "权柄觉醒",
            Grade::Law => "法则加身",
            Grade::Demigod => "半神之躯",
            Grade::Crushing => "神威碾压",
        }
    }

    /// 词条槽数量。100 级起从 1 变 2（docs/03 §7）。
    pub const fn tag_slots(self) -> u8 {
        match self {
            Grade::Mortal => 1,
            _ => 2,
        }
    }

    /// 是否已解锁「神威碾压」的等级差增伤。
    pub const fn has_crushing(self) -> bool {
        matches!(self, Grade::Crushing)
    }
}

/// 编译期构造的倍率表，索引即等级，`LEVEL_MULT[0]` 恒为 0（占位）。
static LEVEL_MULT: [f32; (MAX_LEVEL as usize) + 1] = build_mult_table();

/// 某一级所属分段的斜率。
const fn slope_at(level: u16) -> f32 {
    // const fn 中不能用迭代器，只能手写线性扫描——只有 4 段，代价可忽略。
    let mut i = 0;
    while i < SLOPE_SEGMENTS.len() {
        let (from, to, slope) = SLOPE_SEGMENTS[i];
        if level >= from && level <= to {
            return slope;
        }
        i += 1;
    }
    0.0
}

/// 构造 `LEVEL_MULT`：`mult(1) = 1.0`，之后每级累加该级斜率。
///
/// 这条规则让分段完全连续：不存在"跨段那一级没有增幅"的空洞。
const fn build_mult_table() -> [f32; (MAX_LEVEL as usize) + 1] {
    let mut table = [0.0f32; (MAX_LEVEL as usize) + 1];
    table[MIN_LEVEL as usize] = 1.0;
    let mut level: u16 = MIN_LEVEL + 1;
    while level <= MAX_LEVEL {
        table[level as usize] = table[(level - 1) as usize] + slope_at(level);
        level += 1;
    }
    table
}

/// 等级战力倍率。传入越界值会被钳到 `[1, 999]`。
///
/// 1 级 = 1.0，999 级 ≈ 27.39。
#[inline]
pub fn level_mult(level: u16) -> f32 {
    LEVEL_MULT[level.clamp(MIN_LEVEL, MAX_LEVEL) as usize]
}

/// 升到 `level` 所需的**累计** XP。
///
/// 公式：`3 × (L−1) × (25 + L) / 5`，等价于文档的 `15(L−1) + 0.6L(L−1)`，
/// 但用整数运算，避免浮点在 30 万量级上丢精度。
pub fn cumulative_xp(level: u16) -> u64 {
    let l = level.clamp(MIN_LEVEL, MAX_LEVEL) as u64;
    3 * (l - 1) * (25 + l) / 5
}

/// 单级升级需求：`15 + 1.2L`。
pub fn xp_to_next(level: u16) -> u64 {
    let l = level.clamp(MIN_LEVEL, MAX_LEVEL) as u64;
    15 + 6 * l / 5
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 锚点来自 `config/grades.ron`，容差 0.5%——锚点表是手算近似值，
    /// 各点偏差在 ±0.04 以内，不应要求逐位相等。
    #[test]
    fn 倍率锚点在容差内() {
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
            let actual = level_mult(level);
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
        let mut prev = level_mult(MIN_LEVEL);
        for level in (MIN_LEVEL + 1)..=MAX_LEVEL {
            let cur = level_mult(level);
            assert!(
                cur > prev,
                "{level} 级 ({cur:.4}) 未高于 {} 级 ({prev:.4})——分段存在空洞",
                level - 1
            );
            prev = cur;
        }
    }

    #[test]
    fn 越界被钳位不panic() {
        assert_eq!(level_mult(0), level_mult(1));
        assert_eq!(level_mult(u16::MAX), level_mult(999));
    }

    #[test]
    fn 质变节点边界() {
        assert_eq!(Grade::of(1), Grade::Mortal);
        assert_eq!(Grade::of(99), Grade::Mortal);
        assert_eq!(Grade::of(100), Grade::DivineSpark);
        assert_eq!(Grade::of(199), Grade::DivineSpark);
        assert_eq!(Grade::of(200), Grade::Authority);
        assert_eq!(Grade::of(300), Grade::Law);
        assert_eq!(Grade::of(499), Grade::Law);
        assert_eq!(Grade::of(500), Grade::Demigod);
        assert_eq!(Grade::of(998), Grade::Demigod);
        assert_eq!(Grade::of(999), Grade::Crushing);
    }

    #[test]
    fn 词条槽在100级从1变2() {
        assert_eq!(Grade::of(99).tag_slots(), 1);
        assert_eq!(Grade::of(100).tag_slots(), 2);
    }

    #[test]
    fn 累计xp锚点() {
        // 这三个数字直接来自 grades.ron 的 xp_anchors
        assert_eq!(cumulative_xp(100), 7_425);
        assert_eq!(cumulative_xp(300), 58_305);
        assert_eq!(cumulative_xp(999), 613_171);
    }

    #[test]
    fn 单局香火只够一人到300级() {
        // docs/06 的核心不等式：单局香火 58,500 ≈ 300 级累计 58,305
        let budget = 58_500u64;
        assert!(cumulative_xp(300) <= budget, "300 级应买得起");
        assert!(
            cumulative_xp(400) > budget,
            "400 级必须买不起，否则\"钱的上限\"这个设计失效"
        );
    }

    #[test]
    fn xp需求单调() {
        for level in 1..MAX_LEVEL {
            assert!(xp_to_next(level + 1) >= xp_to_next(level));
        }
    }
}
