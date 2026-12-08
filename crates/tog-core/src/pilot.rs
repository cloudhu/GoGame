//! 棋手进度的纯规则：经验、升级、天赋抽取。
//!
//! # 为什么这条规则要在 core 里
//!
//! "买经验还是买牌"是这一作唯一的公共投资决策。它的形状（几级、每级多少、
//! 每次给几个候选）如果只写在 `tog-config` 里，模拟器与实机就会各写一遍
//! `while xp >= need` 的循环，然后慢慢分叉——分叉的症状是"模拟器里 Lv6 到得了、
//! 实机到不了"，而那正是 docs/14 那类报告最怕的偏差来源。
//!
//! 所以规则放这里，数值仍由 `config/pilot.ron` 注入：
//! 本 crate 一个等级需求量都不许写死（`docs/07 §7` 的红线）。
//!
//! # 关于随机
//!
//! [`Draft::offer`] 不持有随机数发生器，而是接受一个 `roll(upper) -> usize` 回调。
//! 理由与 `combat.rs` 的零随机同源：**同种子必须逐位可复现**。
//! 把 RNG 做成参数，调用方（模拟器 / 实机）自己决定用哪一套序列，
//! 而规则本身保持纯粹、可单测。

use core::fmt;

/// 棋手等级上限。与 `config/pilot.ron` 的六级表一致，改这里必须同时改表。
pub const MAX_LEVEL: u8 = 6;

/// 一次升级事件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelUp {
    /// 升到了几级。
    pub level: u8,
    /// 溢出到下一级的经验（连升时逐级结算）。
    pub overflow: u32,
}

/// 棋手进度。
///
/// 只记两件事：现在几级、当前级里攒了多少经验。
/// **不记累计经验**——累计值是"每次加经验时顺手加一下"的冗余，
/// 一旦它和等级表对不上，你无法判断该信哪个。需要累计时用
/// [`PilotProgress::xp_total`] 按表算出来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PilotProgress {
    level: u8,
    xp: u32,
}

impl Default for PilotProgress {
    fn default() -> Self {
        Self { level: 1, xp: 0 }
    }
}

impl PilotProgress {
    /// 从 Lv1、0 经验开始。新开一局即此状态。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 直接把进度放到某一级（该级内 0 经验）。
    ///
    /// 只给两条路径用：调试开关（`TOG_DEMO_PILOT_LV`）与"从中途开始"的测试夹具。
    /// 正常玩法必须走 [`PilotProgress::add_xp`]——直接设等级会绕过门槛，
    /// 若哪天它被用来实现"付费跳级"，`docs/16 §1.2` 的整张到达波次表就废了。
    ///
    /// # Panics
    /// `level` 不在 `1..=MAX_LEVEL` 时 panic。
    #[must_use]
    pub fn at_level(level: u8) -> Self {
        assert!(
            (1..=MAX_LEVEL).contains(&level),
            "棋手等级 {level} 越界（1–{MAX_LEVEL}）"
        );
        Self { level, xp: 0 }
    }

    /// 当前等级。
    #[must_use]
    pub fn level(&self) -> u8 {
        self.level
    }

    /// 当前级内已攒的经验。
    #[must_use]
    pub fn xp(&self) -> u32 {
        self.xp
    }

    /// 是否已满级。
    #[must_use]
    pub fn is_max(&self) -> bool {
        self.level >= MAX_LEVEL
    }

    /// 升到下一级还差多少经验。满级返回 `None`。
    ///
    /// # Panics
    /// `curve` 长度不足 [`MAX_LEVEL`] 时 panic。曲线来自配置，
    /// 缺项属于加载期该拦住的事（`check_pilot` 会报），不该在运行期静默返回 0。
    #[must_use]
    pub fn remaining(&self, curve: &[u32]) -> Option<u32> {
        if self.is_max() {
            return None;
        }
        let need = curve
            .get(usize::from(self.level - 1))
            .copied()
            .unwrap_or_else(|| panic!("等级曲线缺少 Lv{} 的需求（config 应拦住）", self.level));
        Some(need.saturating_sub(self.xp))
    }

    /// 按曲线从 Lv1 一路加到当前等级，一共需要多少经验。
    #[must_use]
    pub fn xp_total(&self, curve: &[u32]) -> u32 {
        curve.iter().take(usize::from(self.level - 1)).sum::<u32>() + self.xp
    }

    /// 加经验，返回本次发生的升级（按发生顺序）。
    ///
    /// 一次加的经验可能连升数级（"祷告"给的经验、或一整波香火一次结算），
    /// 所以返回的是 `Vec` 而不是单个等级。满级后多余经验丢弃，返回空。
    ///
    /// 返回值的顺序有意义：界面要按顺序播两次升级动画，而天赋三选一
    /// 是"每级一次"，跳级时不能只弹一次。
    pub fn add_xp(&mut self, amount: u32, curve: &[u32]) -> Vec<LevelUp> {
        let mut ups = Vec::new();
        if self.is_max() || amount == 0 {
            return ups;
        }
        self.xp = self.xp.saturating_add(amount);
        while !self.is_max() {
            let need = curve
                .get(usize::from(self.level - 1))
                .copied()
                .unwrap_or_else(|| panic!("等级曲线缺少 Lv{} 的需求（config 应拦住）", self.level));
            if need == 0 {
                // 需求为 0 会让这个循环变成死循环。配置校验拦了它，
                // 这里再挡一次：宁可停在原地，也不要挂死。
                debug_assert!(false, "Lv{} 的升级需求为 0", self.level);
                break;
            }
            if self.xp < need {
                break;
            }
            self.xp -= need;
            self.level += 1;
            ups.push(LevelUp {
                level: self.level,
                overflow: self.xp,
            });
        }
        if self.is_max() {
            self.xp = 0;
        }
        ups
    }
}

/// 一档天赋的抽取记录。
///
/// 规则只有两条（`docs/16 §2.2`）：
/// - **同档不重复**：抽过的不再出现在候选里
/// - **跨档可重复**：银档拿过的条目，金档不会因为它而消失
///
/// 所以每档持有一份自己的 `taken`。把三档合并成一个集合，等于凭空加了一条
/// "跨档也不重复"的规则，而设计里没有这条。
///
/// # 为什么是 `Clone` 而不是 `Copy`
///
/// 天赋的池子是 `Vec<String>`（id 在配置里是字符串）。为了它把整条规则
/// 改成"只能抽整数下标"，会让调用方去维护一张下标表——而那张表的失效方式
/// 是静默的：配置里插入一条，所有下标右移一位，抽到的全是隔壁的牌。
#[derive(Debug, Clone, Default)]
pub struct Draft<T> {
    taken: Vec<T>,
}

impl<T: Clone + PartialEq> Draft<T> {
    /// 空记录。
    #[must_use]
    pub fn new() -> Self {
        Self { taken: Vec::new() }
    }

    /// 已经拿走的条目。
    #[must_use]
    pub fn taken(&self) -> &[T] {
        &self.taken
    }

    /// 还剩下的候选数。
    #[must_use]
    pub fn remaining(&self, pool: &[T]) -> usize {
        pool.iter().filter(|t| !self.taken.contains(t)).count()
    }

    /// 抽 `n` 个不重复候选。
    ///
    /// `roll(upper)` 必须返回 `[0, upper)`。传入它是为了让本函数保持纯净：
    /// 同一条随机序列必须给出同一组候选，否则"这局刷得烂"就无法复现。
    ///
    /// 剩余不足 `n` 时返回全部剩余——**不重复凑数**。
    /// 抽不满说明池子配小了，那是 `config` 的问题，不该由规则层用重复项掩盖。
    pub fn offer(&self, pool: &[T], n: usize, roll: &mut dyn FnMut(usize) -> usize) -> Vec<T> {
        let mut rest: Vec<T> = pool
            .iter()
            .filter(|t| !self.taken.contains(t))
            .cloned()
            .collect();
        let want = n.min(rest.len());
        // 部分洗牌：只洗前 want 个位置，剩下的顺序无关紧要。
        for i in 0..want {
            let span = rest.len() - i;
            let offset = if span == 0 {
                0
            } else {
                roll(span).min(span - 1)
            };
            rest.swap(i, i + offset);
        }
        rest.truncate(want);
        rest
    }

    /// 记下拿走的条目。
    ///
    /// 重复记同一条会被忽略：玩家不可能在同档里拿两次，
    /// 若真发生了（界面 bug）也不该让记录里出现两个相同项。
    pub fn take(&mut self, pick: T) {
        if !self.taken.contains(&pick) {
            self.taken.push(pick);
        }
    }
}

/// 曲线长度不足时的错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PilotError {
    /// 等级曲线少于 [`MAX_LEVEL`] 项。
    ShortCurve(usize),
    /// 某级需求为 0 或非递增。
    BadCurve {
        /// 出问题的是几级。
        level: u8,
    },
}

impl fmt::Display for PilotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ShortCurve(n) => write!(f, "等级曲线只有 {n} 项，应为 {MAX_LEVEL}"),
            Self::BadCurve { level } => write!(f, "Lv{level} 的升级需求为 0 或未递增"),
        }
    }
}

/// 校验一条等级曲线（`config` 注入前的最后一道）。
///
/// `curve[i]` 是"从 Lv(i+1) 升到 Lv(i+2)"的需求，最后一项（Lv6）必须为 0。
///
/// # Errors
/// 长度不足、末项非 0、中间项非严格递增时返回 [`PilotError`]。
pub fn check_curve(curve: &[u32]) -> Result<(), PilotError> {
    if curve.len() < usize::from(MAX_LEVEL) {
        return Err(PilotError::ShortCurve(curve.len()));
    }
    for (i, &need) in curve.iter().take(usize::from(MAX_LEVEL) - 1).enumerate() {
        let level = u8::try_from(i + 1).unwrap_or(1);
        if need == 0 {
            return Err(PilotError::BadCurve { level });
        }
        if i > 0 && need <= curve[i - 1] {
            return Err(PilotError::BadCurve { level });
        }
    }
    if curve[usize::from(MAX_LEVEL) - 1] != 0 {
        return Err(PilotError::BadCurve { level: MAX_LEVEL });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 策划案 §3.1 的需求表（`docs/29 §1`）。单测用它，不读配置——
    /// 读配置的单测会在配置改坏时"一起坏"，失去独立对照的意义。
    const CURVE: [u32; 6] = [7, 13, 17, 23, 27, 0];

    /// 每回合 1 点自然经验的纯推进（忽略拍卖回合的 +3）。
    fn progress_after_waves(waves: u32) -> PilotProgress {
        let mut p = PilotProgress::new();
        for _ in 0..waves {
            p.add_xp(1, &CURVE);
        }
        p
    }

    #[test]
    fn 曲线自检接受设计表并拒绝三处坏值() {
        assert_eq!(check_curve(&CURVE), Ok(()));
        assert_eq!(check_curve(&[7, 13, 17]), Err(PilotError::ShortCurve(3)));
        assert_eq!(
            check_curve(&[7, 0, 17, 23, 27, 0]),
            Err(PilotError::BadCurve { level: 2 })
        );
        // 需求下坡：后期比前期便宜，等于"越升越快"
        assert_eq!(
            check_curve(&[7, 13, 11, 23, 27, 0]),
            Err(PilotError::BadCurve { level: 3 })
        );
        // 满级还留着需求：会出现"Lv6 之后还能升"的鬼故事
        assert_eq!(
            check_curve(&[7, 13, 17, 23, 27, 5]),
            Err(PilotError::BadCurve { level: 6 })
        );
    }

    #[test]
    fn 纯自然经验到满级要八十七回合() {
        // 累计需求 87，每回合 +1 → 87 回合。这是"自然经验只是保底"的全部依据：
        // 一局只有 22 波，纯自然连 Lv4（37）都够不到，剩下的必须靠体力买。
        assert_eq!(progress_after_waves(86).level(), 5);
        assert_eq!(progress_after_waves(87).level(), 6);
        assert_eq!(progress_after_waves(86).xp_total(&CURVE), 86);
    }

    #[test]
    fn 各阶段到达波次与设计表一致() {
        // 累计 7 / 20 / 37 / 60 / 87，每回合 +1 → 7 / 20 / 37 / 60 / 87 回合。
        for (waves, want) in [
            (6, 1),
            (7, 2),
            (19, 2),
            (20, 3),
            (36, 3),
            (37, 4),
            (59, 4),
            (60, 5),
            (86, 5),
            (87, 6),
        ] {
            assert_eq!(
                progress_after_waves(waves).level(),
                want,
                "{waves} 回合时应到 Lv{want}"
            );
        }
    }

    #[test]
    fn 一次加满经验会连升并逐级报事件() {
        let mut p = PilotProgress::new();
        // 7 + 13 = 20，恰好两级
        let ups = p.add_xp(20, &CURVE);
        assert_eq!(
            ups,
            vec![
                LevelUp {
                    level: 2,
                    overflow: 13
                },
                LevelUp {
                    level: 3,
                    overflow: 0
                },
            ]
        );
        assert_eq!(p.level(), 3);
        assert_eq!(p.remaining(&CURVE), Some(17));
    }

    /// 升级后**保留**溢出，不把它扔掉。
    ///
    /// # 这条与策划案的 §5.2 有一处刻意的差异
    ///
    /// 策划案 §5.2 的伪代码里写了 `XPcarry = 0`（升级后清零），
    /// 但同一份文档的 E8 又要求"一次大额经验按 `while` 连锁升两级"——
    /// 清零之后连升就不可能发生，两条自相矛盾。
    ///
    /// 这里选"保留"，因为它是补齐制能成立的前提：自然经验白送的那几点
    /// 会攒进当前等级，于是"还差 1 点"时升级只要 1 点体力。
    /// 若升级时把溢出丢掉，玩家会看到"多出来的经验凭空消失"，
    /// 而 §7.2 那条"拍卖白送的 3 点产生真实的省能量价值"也就没了。
    /// 溢出作废只适用于**购买**（补齐制不会多付），不适用于自然结算。
    #[test]
    fn 升级后溢出结转到下一级而不是被丢掉() {
        let mut p = PilotProgress::new();
        // 10 点：7 点升到 Lv2，剩 3 点进下一级的进度条
        let ups = p.add_xp(10, &CURVE);
        assert_eq!(ups.len(), 1);
        assert_eq!(p.level(), 2);
        assert_eq!(p.xp(), 3, "溢出应结转，而不是清零");
        assert_eq!(p.remaining(&CURVE), Some(10), "Lv2→3 还差 13-3=10");
    }

    #[test]
    fn 满级后经验被丢弃且不再升级() {
        let mut p = progress_after_waves(87);
        assert!(p.is_max());
        assert_eq!(p.remaining(&CURVE), None);
        let ups = p.add_xp(999, &CURVE);
        assert!(ups.is_empty());
        assert_eq!(p.level(), 6);
        assert_eq!(p.xp(), 0);
    }

    #[test]
    fn 抽取不重复且尊重候选数() {
        let pool: Vec<u8> = (0..10).collect();
        let mut draft: Draft<u8> = Draft::new();
        // 确定性伪随机：线性同余，只为让顺序看起来不像原序
        let mut seed = 12345u64;
        let mut roll = |upper: usize| {
            if upper == 0 {
                return 0;
            }
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let bits = seed >> 33;
            usize::try_from(bits % u64::try_from(upper).unwrap_or(1)).unwrap_or(0)
        };

        let first = draft.offer(&pool, 3, &mut roll);
        assert_eq!(first.len(), 3);
        let mut sorted = first.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 3, "同一次候选里出现了重复项");

        for &p in &first {
            draft.take(p);
        }
        let second = draft.offer(&pool, 3, &mut roll);
        assert_eq!(second.len(), 3);
        for p in &second {
            assert!(!first.contains(p), "抽过的 {p} 又出现了");
        }
        // 候选不占额度，只有 take 才算拿走：10 条里拿走 3 条，剩 7 条。
        assert_eq!(draft.remaining(&pool), 7);
    }

    #[test]
    fn 池子不够时返回全部剩余而不是重复凑数() {
        let pool = vec!['a', 'b'];
        let draft: Draft<char> = Draft::new();
        let mut roll = |_upper: usize| 0;
        let got = draft.offer(&pool, 3, &mut roll);
        assert_eq!(got.len(), 2, "池子只有 2 条时不该凑出 3 条");
    }

    #[test]
    fn 跨档互不影响() {
        // 同一份池子在两档里各抽各的：银档拿过不影响金档。
        let pool: Vec<u8> = (0..5).collect();
        let mut silver: Draft<u8> = Draft::new();
        let gold: Draft<u8> = Draft::new();
        let mut roll = |_upper: usize| 0;
        let a = silver.offer(&pool, 2, &mut roll);
        silver.take(a[0]);
        assert_eq!(gold.remaining(&pool), 5, "金档不该受银档影响");
        assert_eq!(silver.remaining(&pool), 4);
    }
}
