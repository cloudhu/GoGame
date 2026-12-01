//! 商店抽取：阶位 → 类别 → 内容。
//!
//! # 这里为什么没有随机源
//!
//! 与 [`crate::pilot`] 同一条理由：随机性由调用方注入（`roll: &mut dyn FnMut(u32) -> u32`），
//! 本模块只做**概率算术与约束求解**。这样：
//!
//! - 同种子必然同结果，截图、录像、bug 复现都成立
//! - 单测不需要 `rand`，也不需要在断言里"大致等于"
//! - `tog-sim` 可以用一个计数器替换随机源，把概率表**精确**算出来而不是采样估计
//!
//! # 与战斗的确定性不是一回事
//!
//! `combat.rs` 零随机，是因为玩家要能学习：同样的局面必须给同样的结果。
//! 商店**可以**随机，因为玩家要对不确定性做决策（赌不赌这一手）。
//! 把两者混为一谈会得出"商店也要确定"的错误结论——那会让商店变成明牌，
//! 所有取舍消失。**确定性指的是可复现，不是无随机。**

use crate::pilot::MAX_LEVEL;

/// 最高阶位。
pub const MAX_RANK: usize = 6;

/// 最高棋手等级。
const MAX_LV: usize = MAX_LEVEL as usize;

/// 牌的类别。顺序与类别权重表的四列一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CardKind {
    /// 英雄牌。
    Hero,
    /// 装备牌。
    Gear,
    /// 效果牌。
    Effect,
    /// 天赋牌。概率恒为 0，只是把空位写出来。
    Talent,
}

impl CardKind {
    /// 全部分类，顺序固定。
    pub const ALL: [Self; 4] = [Self::Hero, Self::Gear, Self::Effect, Self::Talent];

    /// 表里的列下标。
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Hero => 0,
            Self::Gear => 1,
            Self::Effect => 2,
            Self::Talent => 3,
        }
    }
}

/// 概率表。由数据层喂进来，本层不读配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShopTable {
    /// `[等级-1][阶位-1]`，单位万分之一（0..=10000）。
    ///
    /// 用万分比而不是百分数：两张表要相乘，百分数相乘要除 100 再除 100，
    /// 一路整数除法会把 1% × 1% 算成 0。万分比让乘积保持在整数域内，
    /// 且与百分数只有一个小数点之差。
    rank: [[u32; MAX_RANK]; MAX_LV],
    /// `[等级-1][类别]`，单位万分之一。
    category: [[u32; 4]; MAX_LV],
}

/// 概率表非法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableError {
    /// 等级不在 1..=6。
    LevelOutOfRange(u8),
    /// 某行的和不是 10000。
    RowSum {
        /// 出问题的行（等级）。
        level: u8,
        /// 实际和。
        got: u32,
    },
}

impl core::fmt::Display for TableError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::LevelOutOfRange(lv) => {
                write!(f, "等级 {lv} 不在 1..={MAX_LEVEL} 之内")
            }
            Self::RowSum { level, got } => {
                write!(f, "Lv{level} 的概率和是 {got}/10000，应为 10000")
            }
        }
    }
}

impl ShopTable {
    /// 从百分数建表。
    ///
    /// # Errors
    /// 行和不是 100、或等级不在 1..=6 时返回 [`TableError`]。
    pub fn new(
        rank_pct: &[[u32; MAX_RANK]],
        category_pct: &[[u32; 4]],
    ) -> Result<Self, TableError> {
        if rank_pct.len() != MAX_LV || category_pct.len() != MAX_LV {
            let bad = u8::try_from(rank_pct.len().max(category_pct.len())).unwrap_or(0);
            return Err(TableError::LevelOutOfRange(bad));
        }
        let mut rank = [[0u32; MAX_RANK]; MAX_LV];
        let mut category = [[0u32; 4]; MAX_LV];
        for (i, row) in rank_pct.iter().enumerate() {
            let sum: u32 = row.iter().sum();
            if sum != 100 {
                return Err(TableError::RowSum {
                    level: u8::try_from(i + 1).unwrap_or(0),
                    got: sum * 100,
                });
            }
            for (j, pct) in row.iter().enumerate() {
                rank[i][j] = pct * 100;
            }
        }
        for (i, row) in category_pct.iter().enumerate() {
            let sum: u32 = row.iter().sum();
            if sum != 100 {
                return Err(TableError::RowSum {
                    level: u8::try_from(i + 1).unwrap_or(0),
                    got: sum * 100,
                });
            }
            for (j, pct) in row.iter().enumerate() {
                category[i][j] = pct * 100;
            }
        }
        Ok(Self { rank, category })
    }

    /// 某等级、某阶位的权（万分之一）。
    #[must_use]
    pub fn rank_weight(&self, level: u8, rank: u8) -> u32 {
        let (Some(lv), Some(rk)) = (
            usize::from(level).checked_sub(1),
            usize::from(rank).checked_sub(1),
        ) else {
            return 0;
        };
        self.rank
            .get(lv)
            .and_then(|row| row.get(rk))
            .copied()
            .unwrap_or(0)
    }

    /// 某等级、某类别的权（万分之一）。
    #[must_use]
    pub fn category_weight(&self, level: u8, kind: CardKind) -> u32 {
        let Some(lv) = usize::from(level).checked_sub(1) else {
            return 0;
        };
        self.category
            .get(lv)
            .and_then(|row| row.get(kind.index()))
            .copied()
            .unwrap_or(0)
    }
}

/// 内容源。规则层不认识"卡"，只认识"某一格里有几个可选项"。
///
/// 这样 `tog-core` 依然零依赖，而游戏层可以自由决定英雄/装备/效果各自怎么存。
pub trait Source {
    /// `(类别, 阶位)` 这一格里有几个候选。返回 0 表示这一格本期没有内容。
    fn size(&self, kind: CardKind, rank: u8) -> usize;
    /// 这一格的第 `idx` 个候选现在是否可出（持有上限、库存、已售罄等）。
    fn available(&self, kind: CardKind, rank: u8, idx: usize) -> bool;
    /// 候选的唯一键，用于同一次刷新内去重。
    ///
    /// 返回 `None` 表示"这一类不去重"（例如装备牌真库存，同名不同件是允许的）。
    fn key(&self, kind: CardKind, rank: u8, idx: usize) -> Option<u64>;
}

/// 一张抽出来的牌。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picked {
    /// 类别。
    pub kind: CardKind,
    /// 阶位 1..=6。
    pub rank: u8,
    /// 该类该阶内的下标。
    pub idx: usize,
}

/// 一次刷新的请求。
pub struct Request<'a> {
    /// 棋手等级 1..=6。
    pub level: u8,
    /// 要抽几张。
    pub count: usize,
    /// 保底：至少一张要满足这个条件。
    ///
    /// `None` 表示本次不保底。条件由调用方给——规则层不该知道"本命阵营"是什么，
    /// 那是 `factions.ron` 的概念。
    pub prefer: Option<&'a dyn Fn(CardKind, u8, usize) -> bool>,
}

/// 抽一次。
///
/// # 语义
///
/// 每一步在**所有还有内容的格子**上按 `阶位权 × 类别权` 加权抽样，
/// 再在该格里均匀取一个未用过的候选。
///
/// 为什么不是"先掷阶位、再掷类别"两步：那在格子为空时需要回退规则，
/// 而回退规则一旦存在，就会出现"为什么这次刷新出了低阶"这种无法解释的现象。
/// 直接在非空格子上归一化，等价于两步抽样（空集为空时不改变比例），
/// 但**不需要回退**。
///
/// # 返回
///
/// 抽不满 `count` 时返回实际抽到的（可能少于 `count`）。
/// 抽不满意味着所有格子都抽干了，那是配置问题（`check_shop` 会先拦），
/// 这里不 panic——UI 少显示一格，比整局崩掉好。
#[must_use]
pub fn draw(
    table: &ShopTable,
    req: &Request<'_>,
    src: &dyn Source,
    roll: &mut dyn FnMut(u32) -> u32,
) -> Vec<Picked> {
    let mut out: Vec<Picked> = Vec::with_capacity(req.count);
    let mut used: Vec<u64> = Vec::with_capacity(req.count);

    // ① 保底先落一张。它占一个位置，但不改变其余位置的比例。
    if let Some(pred) = req.prefer {
        let cells = weighted_cells(table, req.level, src, &used, Some(pred));
        if let Some(picked) = pick_from_cells(&cells, src, &used, roll) {
            if let Some(k) = src.key(picked.kind, picked.rank, picked.idx) {
                used.push(k);
            }
            out.push(picked);
        }
    }

    // ② 其余按权重抽。
    while out.len() < req.count {
        let cells = weighted_cells(table, req.level, src, &used, None);
        let Some(picked) = pick_from_cells(&cells, src, &used, roll) else {
            break;
        };
        if let Some(k) = src.key(picked.kind, picked.rank, picked.idx) {
            used.push(k);
        }
        out.push(picked);
    }
    out
}

/// 一个可抽的格子及其权重。
struct Cell {
    kind: CardKind,
    rank: u8,
    weight: u32,
}

/// 收集所有"还有没抽过的候选"的格子，按权重排序（顺序固定，保证可复现）。
fn weighted_cells(
    table: &ShopTable,
    level: u8,
    src: &dyn Source,
    used: &[u64],
    pred: Option<&dyn Fn(CardKind, u8, usize) -> bool>,
) -> Vec<Cell> {
    let mut cells = Vec::with_capacity(MAX_RANK * 4);
    for kind in CardKind::ALL {
        let kw = table.category_weight(level, kind);
        if kw == 0 {
            continue;
        }
        for rank in 1..=u8::try_from(MAX_RANK).unwrap_or(6) {
            let rw = table.rank_weight(level, rank);
            if rw == 0 {
                continue;
            }
            if !has_free(src, kind, rank, used, pred) {
                continue;
            }
            // 乘积最大 10000 × 10000 = 1e8，u32 装得下。
            cells.push(Cell {
                kind,
                rank,
                weight: kw * rw,
            });
        }
    }
    cells
}

/// 这一格里还有没有"未用过且可出"的候选。
fn has_free(
    src: &dyn Source,
    kind: CardKind,
    rank: u8,
    used: &[u64],
    pred: Option<&dyn Fn(CardKind, u8, usize) -> bool>,
) -> bool {
    (0..src.size(kind, rank))
        .any(|idx| is_free(src, kind, rank, idx, used) && pred.is_none_or(|p| p(kind, rank, idx)))
}

/// 某候选是否可出（库存 + 去重）。
fn is_free(src: &dyn Source, kind: CardKind, rank: u8, idx: usize, used: &[u64]) -> bool {
    if !src.available(kind, rank, idx) {
        return false;
    }
    match src.key(kind, rank, idx) {
        Some(k) => !used.contains(&k),
        None => true,
    }
}

/// 按权重选一个格子，再在格子里均匀选一个候选。
fn pick_from_cells(
    cells: &[Cell],
    src: &dyn Source,
    used: &[u64],
    roll: &mut dyn FnMut(u32) -> u32,
) -> Option<Picked> {
    if cells.is_empty() {
        return None;
    }
    let total: u32 = cells.iter().map(|c| c.weight).sum();
    if total == 0 {
        return None;
    }
    let mut r = roll(total) % total;
    let mut chosen = &cells[cells.len() - 1];
    for c in cells {
        if r < c.weight {
            chosen = c;
            break;
        }
        r -= c.weight;
    }
    // 格子内均匀取。候选数上限很小（单格最多 32 尊神），逐个试即可。
    let free: Vec<usize> = (0..src.size(chosen.kind, chosen.rank))
        .filter(|&idx| is_free(src, chosen.kind, chosen.rank, idx, used))
        .collect();
    if free.is_empty() {
        return None;
    }
    let n = u32::try_from(free.len()).unwrap_or(1);
    let pick = usize::try_from(roll(n) % n).unwrap_or(0);
    Some(Picked {
        kind: chosen.kind,
        rank: chosen.rank,
        idx: free[pick.min(free.len() - 1)],
    })
}

/// 保底计数：连续多少次刷新没满足条件。
///
/// 这是**跨刷新**的状态，所以单独一个类型，不塞进 [`draw`] 的参数里。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PityStreak {
    /// 连续未出本命阵营的次数。
    pub pantheon_misses: u8,
    /// 连续未出最高可用阶的波数。
    pub rank_drought_waves: u8,
}

impl PityStreak {
    /// 记一次刷新，返回**下一次**是否该强制一张本命阵营牌。
    ///
    /// 阈值 0 表示关闭（永不强制）。触发后计数归零——否则保底会永久生效，
    /// "连续 4 次"会退化成"从此每次"。
    pub fn note_pantheon(&mut self, hit: bool, threshold: u8) -> bool {
        if hits(hit, &mut self.pantheon_misses, threshold) {
            self.pantheon_misses = 0;
            return true;
        }
        false
    }

    /// 记一次刷新，返回**下一次**是否该强制一张当前最高可用阶。
    ///
    /// 与上面的区别只有量纲：这条按"波"算，那条按"刷新次数"算。
    /// 合成一个 `record(...)` 就要同时传两个 bool 与两个阈值，
    /// 调用方得构造一堆它不关心的值——而它关心什么，只有它自己知道。
    pub fn note_rank(&mut self, hit: bool, threshold: u8) -> bool {
        if hits(hit, &mut self.rank_drought_waves, threshold) {
            self.rank_drought_waves = 0;
            return true;
        }
        false
    }
}

/// 计数 + 判定，两条保底共用。
///
/// 语义：**连续 `threshold` 次未命中**之后触发，所以计数达到阈值即触发。
/// 命中一次就从零开始——不是"累计 N 次"，那会让保底在长局里变成必然。
fn hits(hit: bool, counter: &mut u8, threshold: u8) -> bool {
    if hit || threshold == 0 {
        *counter = 0;
        return false;
    }
    *counter = counter.saturating_add(1);
    *counter >= threshold
}

/// 保底配置（由数据层填，规则层不读文件）。
#[derive(Debug, Clone, Copy)]
pub struct PityCfg {
    /// 连续几次未出本命后强制。
    pub pantheon_misses: u8,
    /// 连续几波未出最高可用阶后强制。
    pub rank_drought_waves: u8,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一张均匀的内容源：每格 `size` 个候选，全部可出，按 `(kind, rank, idx)` 定键。
    struct Flat {
        sizes: [usize; MAX_RANK],
    }

    impl Source for Flat {
        fn size(&self, _kind: CardKind, rank: u8) -> usize {
            self.sizes[usize::from(rank).saturating_sub(1)]
        }
        fn available(&self, _kind: CardKind, _rank: u8, _idx: usize) -> bool {
            true
        }
        fn key(&self, kind: CardKind, rank: u8, idx: usize) -> Option<u64> {
            Some((u64::from(kind.index() as u8) << 32) | (u64::from(rank) << 16) | idx as u64)
        }
    }

    fn table() -> ShopTable {
        let rank = [
            [70, 30, 0, 0, 0, 0],
            [50, 35, 15, 0, 0, 0],
            [35, 35, 25, 5, 0, 0],
            [20, 30, 30, 18, 2, 0],
            [10, 20, 30, 25, 13, 2],
            [5, 12, 25, 30, 20, 8],
        ];
        let cat = [
            [100, 0, 0, 0],
            [85, 0, 15, 0],
            [72, 16, 12, 0],
            [65, 23, 12, 0],
            [60, 27, 13, 0],
            [55, 30, 15, 0],
        ];
        ShopTable::new(&rank, &cat).expect("夹具表应合法")
    }

    fn flat() -> Flat {
        Flat {
            sizes: [4, 4, 8, 6, 5, 5],
        }
    }

    /// 计数器随机源：把 `roll(upper)` 变成确定序列，便于精确断言。
    fn counter(step: u32) -> impl FnMut(u32) -> u32 {
        let mut n = 0u32;
        move |upper| {
            n = n.wrapping_add(step);
            if upper == 0 { 0 } else { n % upper }
        }
    }

    #[test]
    fn 行和不是一百时建表失败() {
        let rank = [[50u32; 6]; 6];
        let cat = [[25u32; 4]; 6];
        assert_eq!(
            ShopTable::new(&rank, &cat),
            Err(TableError::RowSum {
                level: 1,
                got: 30000
            })
        );
    }

    #[test]
    fn 阶位分布与表一致() {
        let t = table();
        let src = flat();
        let mut roll = counter(7919);
        let mut hist = [0u32; MAX_RANK];
        let rounds = 60_000;
        for _ in 0..rounds {
            let picked = draw(
                &t,
                &Request {
                    level: 6,
                    count: 1,
                    prefer: None,
                },
                &src,
                &mut roll,
            );
            assert_eq!(picked.len(), 1);
            hist[usize::from(picked[0].rank) - 1] += 1;
        }
        // 这里的"随机源"是确定序列，分布不会完美。放宽到 ±3pp 只看量级对不对。
        for (i, want) in [5u32, 12, 25, 30, 20, 8].into_iter().enumerate() {
            let got = hist[i] * 100 / rounds;
            assert!(
                got.abs_diff(want) <= 3,
                "{} 阶占比 {got}%，表里是 {want}%",
                i + 1
            );
        }
    }

    #[test]
    fn 类别按权重分配() {
        let t = table();
        let src = flat();
        let mut roll = counter(104_729);
        let mut by_kind = [0u32; 4];
        let rounds = 60_000;
        for _ in 0..rounds {
            for picked in draw(
                &t,
                &Request {
                    level: 6,
                    count: 1,
                    prefer: None,
                },
                &src,
                &mut roll,
            ) {
                by_kind[picked.kind.index()] += 1;
            }
        }
        let hero = by_kind[CardKind::Hero.index()] * 100 / rounds;
        let gear = by_kind[CardKind::Gear.index()] * 100 / rounds;
        let effect = by_kind[CardKind::Effect.index()] * 100 / rounds;
        assert!(hero.abs_diff(55) <= 3, "英雄占比 {hero}%，应约 55%");
        assert!(gear.abs_diff(30) <= 3, "装备占比 {gear}%，应约 30%");
        assert!(effect.abs_diff(15) <= 3, "效果占比 {effect}%，应约 15%");
        assert_eq!(by_kind[CardKind::Talent.index()], 0, "天赋不该出现在商店");
    }

    #[test]
    fn 同一次刷新不出重复() {
        let t = table();
        let src = flat();
        let mut roll = counter(31);
        for _ in 0..2000 {
            let picked = draw(
                &t,
                &Request {
                    level: 6,
                    count: 3,
                    prefer: None,
                },
                &src,
                &mut roll,
            );
            assert_eq!(picked.len(), 3);
            let mut keys: Vec<u64> = picked
                .iter()
                .map(|p| src.key(p.kind, p.rank, p.idx).unwrap_or(0))
                .collect();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), 3, "同一次刷新出现了重复：{picked:?}");
        }
    }

    #[test]
    fn unavailable的候选永不出现() {
        struct OnlyFirst;
        impl Source for OnlyFirst {
            fn size(&self, _kind: CardKind, _rank: u8) -> usize {
                4
            }
            fn available(&self, _kind: CardKind, _rank: u8, idx: usize) -> bool {
                idx == 0
            }
            fn key(&self, kind: CardKind, rank: u8, idx: usize) -> Option<u64> {
                Some((u64::from(kind.index() as u8) << 32) | (u64::from(rank) << 16) | idx as u64)
            }
        }
        let t = table();
        let mut roll = counter(17);
        let mut seen = 0;
        for _ in 0..500 {
            for p in draw(
                &t,
                &Request {
                    level: 6,
                    count: 3,
                    prefer: None,
                },
                &OnlyFirst,
                &mut roll,
            ) {
                assert_eq!(p.idx, 0, "不可用的候选出现了：{p:?}");
                seen += 1;
            }
        }
        // 每格只剩 1 个可出，6 阶 × 4 类 = 24 格，3 张/次远不会抽干。
        assert_eq!(seen, 1500);
    }

    #[test]
    fn 保底不能造出阶位表里没有的阶位() {
        struct OnlyRank6;
        impl Source for OnlyRank6 {
            fn size(&self, _kind: CardKind, rank: u8) -> usize {
                usize::from(rank == 6)
            }
            fn available(&self, _kind: CardKind, _rank: u8, _idx: usize) -> bool {
                true
            }
            fn key(&self, _kind: CardKind, _rank: u8, idx: usize) -> Option<u64> {
                Some(idx as u64)
            }
        }
        let t = table();
        let src = OnlyRank6;
        let mut roll = counter(3);
        let pred = |_k: CardKind, rank: u8, _i: usize| rank == 6;
        // Lv1 的阶位表只有 1–2 阶。保底是"在可达的格子里优先挑一个满足条件的"，
        // 不是"无视概率表凭空变出 6 阶"——后者会让等级门控形同虚设。
        let got = draw(
            &t,
            &Request {
                level: 1,
                count: 3,
                prefer: Some(&pred),
            },
            &src,
            &mut roll,
        );
        assert!(got.is_empty(), "Lv1 不该出 6 阶：{got:?}");
    }

    #[test]
    fn 保底会强制一张满足条件的牌() {
        let t = table();
        let src = flat();
        let mut roll = counter(1237);
        let pred = |_k: CardKind, rank: u8, _i: usize| rank == 6;
        let mut trials = 0;
        for _ in 0..500 {
            let got = draw(
                &t,
                &Request {
                    level: 6,
                    count: 3,
                    prefer: Some(&pred),
                },
                &src,
                &mut roll,
            );
            assert_eq!(got.len(), 3, "保底只占位，不该减少张数");
            assert!(got.iter().any(|p| p.rank == 6), "保底张没落地：{got:?}");
            trials += 1;
        }
        assert_eq!(trials, 500);
    }

    #[test]
    fn 保底计数会累积并在触发后归零() {
        let mut s = PityStreak::default();
        for _ in 0..3 {
            assert!(!s.note_pantheon(false, 4));
        }
        assert!(s.note_pantheon(false, 4), "第 4 次未中应触发");
        assert_eq!(s.pantheon_misses, 0, "触发后必须归零，否则永久生效");
        for _ in 0..3 {
            assert!(!s.note_pantheon(false, 4));
        }
        assert!(s.note_pantheon(false, 4));
    }

    #[test]
    fn 命中会清零保底计数() {
        let mut s = PityStreak::default();
        assert!(!s.note_pantheon(false, 4));
        assert!(!s.note_pantheon(false, 4));
        assert_eq!(s.pantheon_misses, 2);
        assert!(!s.note_pantheon(true, 4));
        assert_eq!(s.pantheon_misses, 0, "命中一次就从零开始");
    }

    #[test]
    fn 阈值为零等于关闭保底() {
        let mut s = PityStreak::default();
        for _ in 0..50 {
            assert!(!s.note_rank(false, 0), "阈值 0 不该触发");
        }
        assert_eq!(s.rank_drought_waves, 0, "关闭时连计数都不该攒");
    }
}
