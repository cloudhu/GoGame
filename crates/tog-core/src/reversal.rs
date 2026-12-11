//! 倒转：整备阶段沿阵容滚等级。
//!
//! # 这是什么的移植
//!
//! 对标《王者万象棋》的「三分倒转」：曹操在整备阶段触发同阵营英雄的登场效果，
//! 周瑜的登场让全队升级，小乔把"每一次登场"再折成一级，露娜二次引爆，
//! 五张牌环环相扣，形成不依赖经济的等级永动机。
//!
//! 移植的是**骨架**，不是那五张牌。骨架只有四条：
//!
//! | 角色 | 做什么 | 原作对应 |
//! |---|---|---|
//! | [`ChainRole::Engine`] | 整备阶段触发若干友军的登场 | 曹操 |
//! | [`ChainRole::Epiphany`] | 被触发时全队涨级 | 周瑜 |
//! | [`ChainRole::Amplifier`] | 任何登场发生时再涨一级 | 小乔 |
//! | [`ChainRole::Detonator`] | 登场时额外再引爆若干登场 | 露娜 |
//!
//! **原作第五个角色（甄姬·回收）没有移植**，理由见 §「为什么不搬回收」。
//!
//! # 为什么落在整备阶段，而不是战斗里
//!
//! 本仓库已经有一个战斗内的链式引擎（[`crate::synergy`]），它回答的是
//! "这一波打起来谁先亮、加成落到谁头上"。倒转回答的是另一个问题：
//! "**这一回合我比上一回合强了多少**"。
//!
//! 这两个问题的答案不能混：前者是开战那一瞬间的乘法，后者是跨回合的加法。
//! 把倒转塞进 `synergy` 会让"这一波打输了但等级涨了"变成一句无法归因的战报。
//!
//! # 为什么绑词条，不绑具体将
//!
//! 108 将里没有曹操。硬点名五尊（"关胜=引擎"）会得到一份 25 行的名册，
//! 而每改一次名册就要同步一次——两份真理源迟早漂移。
//!
//! 绑词条的好处是**它已经是阵容语言**：一尊将带什么词条由所属行决定
//! （`run::god_tags`：本命 + Lv100 相生），于是"凑齐倒转"退化成
//! "凑齐三行"，而"凑同阵营"本来就是这个游戏的第一个决策。
//!
//! 代价写在 `docs/45 §5`：卡面读不出"谁是曹操"，玩家得自己把
//! 「礼序 + 显圣 + 丰饶」翻译成一条链。
//!
//! # 为什么不搬回收
//!
//! 甄姬的作用是"把露娜拿回手牌，好让她再引爆一次"。它成立的前提是
//! **登场是一次性的**：牌打出去就进墓地，不回收就没了。
//!
//! 本作的登场是链上的一次触发，不是打出一张牌——没有墓地，也就不需要回收。
//! 每回合整备时引擎都会重新触发，链自己会重新长出来。照搬回收只会得到一个
//! 永远为空的槽位。
//!
//! # 三道闸
//!
//! 原作靠"牌只有五张"自然有界；本作的链是按词条走的，同一行有 21 尊，
//! 不设闸就是一个死循环。三道闸各挡一件事：
//!
//! | 闸 | 挡什么 | 漏了会怎样 |
//! |---|---|---|
//! | `max_depth` | 引爆套引爆 | 递归不终止 |
//! | `max_events` | 一次结算的总触发数 | 阵容一大就卡住 |
//! | `max_levels` | **这一回合最多涨几级** | 等级表被一回合打穿 |
//!
//! 第三道是原作没有的，而它是最重要的一道：前两道保证"能算完"，
//! 只有它保证"算完了还是这个游戏"。

use crate::synergy::mix;

/// 链上的一个角色。
///
/// 用枚举而不是位掩码：一尊将最多带两条词条（本命 + 相生），
/// 而 `Vec<ChainRole>` 的遍历成本与一个 `u8` 的位运算在同一量级，
/// 但读代码的人不需要背位序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChainRole {
    /// 引擎：整备阶段触发若干友军的登场。
    Engine,
    /// 登场：被触发时全队涨级。
    Epiphany,
    /// 观察者：任何登场发生时再涨一级。
    Amplifier,
    /// 引爆：登场时额外再引爆若干登场。
    Detonator,
}

impl ChainRole {
    /// 中文名（战报用）。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Engine => "引擎",
            Self::Epiphany => "登场",
            Self::Amplifier => "观察者",
            Self::Detonator => "引爆",
        }
    }
}

/// 链的参数。**全部来自配置**，本模块不含任何数值常数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReversalRules {
    /// 引擎一次触发几个登场。
    pub engine_count: u8,
    /// 一次登场让全队涨几级。
    pub epiphany_levels: u16,
    /// 每次登场让观察者再涨几级。
    pub amplifier_levels: u16,
    /// 引爆一次额外触发几个登场（0 = 关闭引爆）。
    pub detonator_count: u8,
    /// 链深上限（含起始那一跳）。
    pub max_depth: u8,
    /// 一次结算最多触发几个事件。
    pub max_events: u32,
    /// **一次结算最多涨几级**。这是唯一直接作用在结果上的闸。
    pub max_levels: u16,
}

/// 参数非法。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReversalError {
    /// 引擎触发数必须 ≥ 1。
    InvalidEngineCount,
    /// 登场涨级必须 ≥ 1。
    InvalidEpiphanyLevels,
    /// 链深上限必须 ≥ 1。
    InvalidDepth,
    /// 事件上限必须 ≥ 1。
    InvalidBudget,
    /// 等级上限必须 ≥ 1。
    InvalidLevels,
    /// 等级上限小于"单次登场的收益"，配置必然被截断。
    LevelsBelowOneHop,
}

impl core::fmt::Display for ReversalError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidEngineCount => write!(f, "倒转·引擎触发数必须 ≥ 1"),
            Self::InvalidEpiphanyLevels => write!(f, "倒转·登场涨级必须 ≥ 1"),
            Self::InvalidDepth => write!(f, "倒转·链深上限必须 ≥ 1"),
            Self::InvalidBudget => write!(f, "倒转·事件上限必须 ≥ 1"),
            Self::InvalidLevels => write!(f, "倒转·等级上限必须 ≥ 1"),
            Self::LevelsBelowOneHop => write!(f, "倒转·等级上限小于一次登场的收益，配置必然被截断"),
        }
    }
}

impl std::error::Error for ReversalError {}

impl ReversalRules {
    /// 校验。
    ///
    /// # Errors
    /// 任一参数越界时返回 [`ReversalError`]。
    pub fn validate(&self) -> Result<(), ReversalError> {
        if self.engine_count == 0 {
            return Err(ReversalError::InvalidEngineCount);
        }
        if self.epiphany_levels == 0 {
            return Err(ReversalError::InvalidEpiphanyLevels);
        }
        if self.max_depth == 0 {
            return Err(ReversalError::InvalidDepth);
        }
        if self.max_events == 0 {
            return Err(ReversalError::InvalidBudget);
        }
        if self.max_levels == 0 {
            return Err(ReversalError::InvalidLevels);
        }
        // 一次登场的收益就已经超过上限，说明上限写小了——不是"配置太严"，
        // 是"这条配置永远不会按写的那样生效"。静默截断比报错更难查。
        if self.max_levels < self.epiphany_levels {
            return Err(ReversalError::LevelsBelowOneHop);
        }
        Ok(())
    }
}

/// 阵容里的一尊将，折成规则层认识的形状。
///
/// 规则层不认识 `GodEntry`、不认识 `Config`：那是表现层与配置层的事。
/// 这里只要"它有哪几个角色"——这一份由调用方从词条折出来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainUnit {
    /// 稳定标识（与 `GodEntry::id` 同源，用于确定性排序）。
    pub id: u32,
    /// 它带的角色（最多两条：本命 + 相生）。
    pub roles: ChainRoles,
}

/// 一尊将带哪几个角色。用两个 `bool` 而不是 `Vec`：
/// 词条槽上限是 2（`Grades::tag_slots`），而 `Vec` 会让 `ChainUnit`
/// 不再是 `Copy`，结算时到处 `.clone()`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChainRoles {
    /// 是不是引擎。
    pub engine: bool,
    /// 是不是登场。
    pub epiphany: bool,
    /// 是不是观察者。
    pub amplifier: bool,
    /// 是不是引爆。
    pub detonator: bool,
}

impl ChainRoles {
    /// 什么都没带。
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// 有没有任何一个角色。
    #[must_use]
    pub fn is_empty(self) -> bool {
        !self.engine && !self.epiphany && !self.amplifier && !self.detonator
    }

    /// 按角色设置。
    pub fn with(mut self, role: ChainRole) -> Self {
        match role {
            ChainRole::Engine => self.engine = true,
            ChainRole::Epiphany => self.epiphany = true,
            ChainRole::Amplifier => self.amplifier = true,
            ChainRole::Detonator => self.detonator = true,
        }
        self
    }
}

/// 一次结算里发生了什么。进战报，也供表现层做"哪儿亮了"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReversalEvent {
    /// 谁触发的（`ChainUnit::id`）。
    pub unit: u32,
    /// 哪个角色生效。
    pub role: ChainRole,
    /// 链深（0 = 引擎自己那一跳）。
    pub depth: u8,
    /// 这一步让全队涨了几级。
    pub levels: u16,
}

/// 一次结算的结果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReversalOutcome {
    /// 全队涨了几级（已过 `max_levels` 闸）。
    pub levels: u16,
    /// 逐步发生了什么（已过 `max_events` 闸）。
    pub events: Vec<ReversalEvent>,
}

impl ReversalOutcome {
    /// 这一回合有没有滚起来。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.levels == 0
    }

    /// 战报一行字：`倒转 礼序→显圣 ×2 · 全队 +6 级`。
    ///
    /// 空串表示没触发——**不写"未触发"**：整备面板上常驻一行"未触发"，
    /// 玩家会以为那是一个坏掉的开关。
    #[must_use]
    pub fn label(&self) -> String {
        if self.levels == 0 {
            return String::new();
        }
        let hits = self.events.iter().filter(|e| e.levels > 0).count();
        format!("倒转 ×{hits} · 全队 +{} 级", self.levels)
    }
}

/// 链式结算的游标。把预算、深度与已涨级数收在一起，避免递归时漏参数。
struct Chain<'a> {
    rules: &'a ReversalRules,
    events: Vec<ReversalEvent>,
    levels: u16,
    cursor: u32,
}

impl Chain<'_> {
    /// 本场还能不能继续烧。
    fn budget_left(&self) -> bool {
        (self.events.len() as u32) < self.rules.max_events && self.levels < self.rules.max_levels
    }

    /// 全队涨 `n` 级，返回**实际**涨了多少（可能被上限截断）。
    fn gain(&mut self, n: u16) -> u16 {
        let room = self.rules.max_levels.saturating_sub(self.levels);
        let got = n.min(room);
        self.levels = self.levels.saturating_add(got);
        got
    }

    /// 在候选里按确定性伪随机挑一个。
    ///
    /// 与 [`crate::synergy`] 用同一个 `mix`：同一套阵容重打一百次，
    /// 点着的是同一批人。玩家可以复盘，也可以据此布阵——
    /// "随机"在这里只是"不由玩家指定"，不是"每次都不一样"。
    fn pick(cands: &[usize], cursor: u32, depth: u8) -> Option<usize> {
        if cands.is_empty() {
            return None;
        }
        let pick = mix(cursor
            .wrapping_mul(31)
            .wrapping_add(u32::from(depth).wrapping_mul(131))) as usize
            % cands.len();
        Some(cands[pick])
    }

    /// 触发一次登场。
    ///
    /// 顺序是刻意的：先结算这一跳的涨级，再让观察者加成，最后才决定要不要引爆。
    /// 反过来（先引爆）会让观察者的收益落在"引爆出来的那批人"之后，
    /// 于是"有没有观察者"在战报里看不出差别——而它正是这套阵容的放大器。
    fn epiphany(&mut self, units: &[ChainUnit], idx: usize, depth: u8) {
        if depth >= self.rules.max_depth || !self.budget_left() {
            return;
        }
        let unit = units[idx];
        self.cursor = self.cursor.wrapping_add(1);

        // ① 这一跳本身的收益。
        let got = self.gain(self.rules.epiphany_levels);
        self.events.push(ReversalEvent {
            unit: unit.id,
            role: ChainRole::Epiphany,
            depth,
            levels: got,
        });

        // ② 观察者：每一次登场都算，不管是谁触发的。
        //    这里**不去重**：两个观察者就是两次加成，这正是"叠"的意思。
        let amps: Vec<usize> = units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.roles.amplifier)
            .map(|(i, _)| i)
            .collect();
        for &ai in &amps {
            if !self.budget_left() {
                break;
            }
            let got = self.gain(self.rules.amplifier_levels);
            self.events.push(ReversalEvent {
                unit: units[ai].id,
                role: ChainRole::Amplifier,
                depth,
                levels: got,
            });
        }

        // ③ 引爆：这一尊同时是引爆位时，再触发一批登场。
        //    深度 +1，于是"引爆套引爆"会被 `max_depth` 截断。
        if unit.roles.detonator && self.rules.detonator_count > 0 {
            let mut pool: Vec<usize> = units
                .iter()
                .enumerate()
                .filter(|(i, u)| *i != idx && u.roles.epiphany)
                .map(|(i, _)| i)
                .collect();
            pool.sort_by_key(|&i| units[i].id);
            for hop in 0..self.rules.detonator_count {
                if depth + 1 >= self.rules.max_depth || !self.budget_left() {
                    break;
                }
                let Some(next) = Self::pick(&pool, self.cursor.wrapping_add(u32::from(hop)), depth)
                else {
                    break;
                };
                self.epiphany(units, next, depth + 1);
            }
        }
    }
}

/// 结算一次倒转：引擎触发登场，登场涨级，观察者加成，引爆再接一轮。
///
/// # 确定性
///
/// 引擎与登场都按 `id` 排序后遍历，随机挑人由 `(cursor, depth)` 混合出的
/// 下标决定。同一套阵容、同一个 `seed`，重算一百次结果逐位相同。
///
/// # 返回
///
/// 涨了几级、以及每一步的明细。**没有引擎就是 0 级、空明细**——
/// 这条保证了"旧阵容一点没变"，是本仓库所有新机制的准入条件。
#[must_use]
pub fn resolve(units: &[ChainUnit], rules: &ReversalRules, seed: u32) -> ReversalOutcome {
    let mut order: Vec<usize> = units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.roles.engine)
        .map(|(i, _)| i)
        .collect();
    // 按 id 排序而不是按数组下标：`Roster` 的顺序会随上阵/下阵变化，
    // 而"这一回合涨了几级"不该因为换了个位置就变。
    order.sort_by_key(|&i| units[i].id);

    let mut chain = Chain {
        rules,
        events: Vec::new(),
        levels: 0,
        cursor: seed,
    };

    // 登场候选：所有带登场位的将。引擎自己若也是登场位，可以点自己——
    // 这正是"曹操触发周瑜、周瑜也在场"的那种情况。
    let pool: Vec<usize> = units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.roles.epiphany)
        .map(|(i, _)| i)
        .collect();
    // 候选池同样按 id 排序：`Roster` 的顺序随上阵/下阵变化，而 `pick`
    // 是按**下标**取模的——池子顺序一变，挑中的人就变了。
    // 这条不排序的后果是"换个位置等级就不一样"，而它不会报错。
    let mut pool = pool;
    pool.sort_by_key(|&i| units[i].id);

    for &ei in &order {
        if !chain.budget_left() {
            break;
        }
        // 引擎这一跳本身不涨级，它只是"点火"。记一条 depth=0 的事件，
        // 好让战报能回答"这一回合到底有没有引擎"。
        chain.events.push(ReversalEvent {
            unit: units[ei].id,
            role: ChainRole::Engine,
            depth: 0,
            levels: 0,
        });
        chain.cursor = chain.cursor.wrapping_add(1);
        for hop in 0..rules.engine_count {
            if !chain.budget_left() {
                break;
            }
            let Some(next) = Chain::pick(&pool, chain.cursor.wrapping_add(u32::from(hop)), 1)
            else {
                break;
            };
            chain.epiphany(units, next, 1);
        }
    }

    ReversalOutcome {
        levels: chain.levels,
        events: chain.events,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> ReversalRules {
        ReversalRules {
            engine_count: 2,
            epiphany_levels: 2,
            amplifier_levels: 1,
            detonator_count: 0,
            max_depth: 4,
            max_events: 48,
            max_levels: 12,
        }
    }

    fn unit(id: u32, roles: ChainRoles) -> ChainUnit {
        ChainUnit { id, roles }
    }

    fn engine() -> ChainRoles {
        ChainRoles::none().with(ChainRole::Engine)
    }

    fn epi() -> ChainRoles {
        ChainRoles::none().with(ChainRole::Epiphany)
    }

    fn amp() -> ChainRoles {
        ChainRoles::none().with(ChainRole::Amplifier)
    }

    /// 没有引擎就是 0 级——这是"不动旧阵容"的准入条件。
    #[test]
    fn 没引擎就不涨级() {
        let units = vec![unit(1, epi()), unit(2, epi()), unit(3, amp())];
        let out = resolve(&units, &rules(), 0);
        assert_eq!(out.levels, 0, "没有引擎不该有任何收益");
        assert!(out.events.is_empty(), "连事件都不该有");
    }

    /// 引擎 + 登场：引擎触发几个就涨几份。
    #[test]
    fn 引擎触发登场就涨级() {
        let units = vec![unit(1, engine()), unit(2, epi()), unit(3, epi())];
        let out = resolve(&units, &rules(), 0);
        // engine_count = 2，每跳 2 级 → 4 级
        assert_eq!(out.levels, 4, "两个登场 × 2 级");
        let hops = out
            .events
            .iter()
            .filter(|e| e.role == ChainRole::Epiphany)
            .count();
        assert_eq!(hops, 2);
    }

    /// 观察者让每一次登场再多涨一份——这就是"小乔"。
    #[test]
    fn 观察者放大每一次登场() {
        let units = vec![unit(1, engine()), unit(2, epi()), unit(3, amp())];
        let out = resolve(&units, &rules(), 0);
        // 2 跳 × (2 + 1) = 6
        assert_eq!(out.levels, 6, "两跳登场各带一次观察者加成");
        let amps = out
            .events
            .iter()
            .filter(|e| e.role == ChainRole::Amplifier)
            .count();
        assert_eq!(amps, 2, "每次登场都该触发观察者");
    }

    /// 两个观察者就是两次加成：不去重是刻意的。
    #[test]
    fn 两个观察者叠两次() {
        let units = vec![
            unit(1, engine()),
            unit(2, epi()),
            unit(3, amp()),
            unit(4, amp()),
        ];
        let out = resolve(&units, &rules(), 0);
        // 2 跳 × (2 + 1 + 1) = 8
        assert_eq!(out.levels, 8);
    }

    /// 等级上限必须截断：阵容再大也不能一回合打穿等级表。
    #[test]
    fn 等级上限截断() {
        let mut r = rules();
        r.max_levels = 5;
        let units = vec![unit(1, engine()), unit(2, epi()), unit(3, amp())];
        let out = resolve(&units, &r, 0);
        assert_eq!(out.levels, 5, "超过上限就停在 5");
        // 事件里每一跳的 levels 之和必须等于总级数
        let sum: u16 = out.events.iter().map(|e| e.levels).sum();
        assert_eq!(sum, out.levels, "明细之和必须等于总数");
    }

    /// 引爆会多接一轮，但链深把它截住。
    #[test]
    fn 引爆受链深截断() {
        let mut r = rules();
        r.detonator_count = 3;
        r.max_depth = 2;
        let units = vec![
            unit(1, engine()),
            unit(
                2,
                ChainRoles::none()
                    .with(ChainRole::Epiphany)
                    .with(ChainRole::Detonator),
            ),
            unit(3, epi()),
        ];
        let out = resolve(&units, &r, 0);
        assert!(
            out.events.iter().all(|e| e.depth < r.max_depth),
            "任何一跳都不该超过链深"
        );
    }

    /// 引爆关掉（count=0）时，行为与没有引爆位完全一致。
    #[test]
    fn 引爆为零时等于没有() {
        let a = vec![unit(1, engine()), unit(2, epi())];
        let b = vec![
            unit(1, engine()),
            unit(
                2,
                ChainRoles::none()
                    .with(ChainRole::Epiphany)
                    .with(ChainRole::Detonator),
            ),
        ];
        assert_eq!(resolve(&a, &rules(), 0), resolve(&b, &rules(), 0));
    }

    /// 确定性：同一套输入跑两次，事件序列逐位相同。
    #[test]
    fn 倒转是确定性的() {
        let units = vec![
            unit(7, engine()),
            unit(3, epi()),
            unit(9, epi()),
            unit(5, amp()),
            unit(11, epi()),
        ];
        let r = rules();
        assert_eq!(resolve(&units, &r, 42), resolve(&units, &r, 42));
    }

    /// 换位置不改结果：链只认 id，不认数组下标。
    #[test]
    fn 换位置不改结果() {
        let a = vec![unit(1, engine()), unit(2, epi()), unit(3, epi())];
        let b = vec![unit(3, epi()), unit(2, epi()), unit(1, engine())];
        assert_eq!(resolve(&a, &rules(), 7), resolve(&b, &rules(), 7));
    }

    /// 非法参数必须在加载期报错，而不是运行时静默截断。
    #[test]
    fn 非法参数在加载期报错() {
        let mut r = rules();
        r.engine_count = 0;
        assert_eq!(r.validate(), Err(ReversalError::InvalidEngineCount));

        let mut r = rules();
        r.epiphany_levels = 0;
        assert_eq!(r.validate(), Err(ReversalError::InvalidEpiphanyLevels));

        let mut r = rules();
        r.max_depth = 0;
        assert_eq!(r.validate(), Err(ReversalError::InvalidDepth));

        let mut r = rules();
        r.max_events = 0;
        assert_eq!(r.validate(), Err(ReversalError::InvalidBudget));

        let mut r = rules();
        r.max_levels = 0;
        assert_eq!(r.validate(), Err(ReversalError::InvalidLevels));

        let mut r = rules();
        r.max_levels = r.epiphany_levels - 1;
        assert_eq!(r.validate(), Err(ReversalError::LevelsBelowOneHop));
    }

    /// 战报标签：没触发是空串（不是"未触发"）。
    #[test]
    fn 标签在没触发时是空串() {
        let out = resolve(&[unit(1, epi())], &rules(), 0);
        assert_eq!(out.label(), "");
    }
}
