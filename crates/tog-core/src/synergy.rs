//! 词条连携：一条词条点燃另一条，链式兑现。
//!
//! # 为什么需要"链"
//!
//! `factions.ron` 里的 11 条词条此前只有**经济面**：它们决定掉落权重、
//! 卡面写什么、流派怎么拼。真正打起来，一尊神带不带词条没有任何区别——
//! 词条是"局外运营"的语言，不是"这一波为什么赢"的语言。
//!
//! 这一层给每条词条补上**战斗面**（`battle` 段），并且让它们能互相点燃：
//! 一条词条触发后，可以再点着另一个友军的词条，后者再点下一个。
//! 于是"阵容"不再只是"五个能打的人"，而是**一串可以被点着的节点**——
//! 玩家要算的不只是谁的数值高，还有"先手点谁、链能不能接上"。
//!
//! # 三个必须钉死的性质
//!
//! 1. **确定性**。链上的"随机"目标由 id 与链深混合出的伪随机数选出，
//!    同一场阵容重打一百次，链的形状逐位相同。战斗本身的零随机原则不破。
//! 2. **有界**。链深上限（`max_depth`）与每条词条的触发次数上限（`max_stack`）
//!    两道闸。没有它们，A 点 B、B 点 A 就是一个死循环，
//!    而症状是"某一波战斗卡住不动"。
//! 3. **旧局不变**。没挂词条的单位（旧夹具、量具基准、杂兵）一个事件都不会收到，
//!    所以定位与连携上线不会动历史基线——这是本项目所有新机制的准入条件。
//!
//! # 词条的两面
//!
//! | 面 | 在哪 | 什么时候生效 | 谁在读 |
//! |---|---|---|---|
//! | 经济面 `axis/phase/native` | `factions.ron` | 掉落、流派、卡面 | 商店、卡面 |
//! | 战斗面 `battle` | 同一份 `factions.ron` | 开战 / 命中 / 阵亡 / 行动 | 本模块、`combat::step` |
//!
//! 两面共用同一个 `id`，不另开一张表：词条一旦分两份，"卡面写显圣、
//! 打起来是供奉"这种错就没有任何机制能拦住。

use crate::combat::{Battle, BattleEvent, BattleRules, Side, Unit};
use crate::role::Func;

/// 一条词条。与 `factions.ron` 的 11 个 id 一一对应。
///
/// 用枚举而不是字符串：链上每一步都要比较词条，`&str` 比较既慢又可能拼错，
/// 而拼错的症状是"这条链永远接不上"——一个不会报错的静默失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Tag {
    /// 显圣：登场。
    Epiphany,
    /// 供奉：整备。
    Offering,
    /// 神战：开战。
    DivineWar,
    /// 献祭：阵亡。
    Sacrifice,
    /// 轮转：再触发。
    Reincarnation,
    /// 备战：装备轴。
    Preparation,
    /// 礼序：位次轴。
    Rite,
    /// 丹成：存量轴。
    Alchemy,
    /// 霜蚀：命中减益。
    Frostbite,
    /// 布道：击杀转化。
    Sermon,
    /// 丰饶：复利。
    Growth,
}

impl Tag {
    /// 全部 11 条，顺序与 `factions.ron` 的 `axis_resolve_order` 无关——
    /// 结算顺序由配置给（`SynergyRules::order`），这里只提供全集。
    pub const ALL: [Self; 11] = [
        Self::Epiphany,
        Self::Offering,
        Self::DivineWar,
        Self::Sacrifice,
        Self::Reincarnation,
        Self::Preparation,
        Self::Rite,
        Self::Alchemy,
        Self::Frostbite,
        Self::Sermon,
        Self::Growth,
    ];

    /// 中文名（战报用）。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Epiphany => "显圣",
            Self::Offering => "供奉",
            Self::DivineWar => "神战",
            Self::Sacrifice => "献祭",
            Self::Reincarnation => "轮转",
            Self::Preparation => "备战",
            Self::Rite => "礼序",
            Self::Alchemy => "丹成",
            Self::Frostbite => "霜蚀",
            Self::Sermon => "布道",
            Self::Growth => "丰饶",
        }
    }
}

/// 战斗面的触发时机。
///
/// 与经济面的 `phase` **分开**：经济面回答"它在运营里什么时候用"
/// （商店 / 整备 / 战斗开始…），战斗面回答"这一波打起来它什么时候兑现"。
/// 合成一个字段会让"供奉在整备期生效"与"供奉开战加血"互相打架，
/// 而玩家读到的卡面只能写其中一个。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TagWhen {
    /// 开战（链式）。
    BattleStart,
    /// 自己出手时。
    OnAction,
    /// 命中敌人时。
    OnHit,
    /// 击杀时。
    OnKill,
    /// 阵亡时。
    Death,
}

/// 词条加成落在哪一项属性上。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TagStat {
    /// 输出（物理与法术同时涨，涨的是"这个单位的杀伤力"）。
    Offense,
    /// 生命上限。
    MaxHp,
    /// 攻速（行动条填充速度）。
    Speed,
    /// 双防（物防与抗性同时涨）。
    Defense,
    /// 减速：**目标**攻速降低（命中类词条用，例如霜蚀）。
    ///
    /// 单独一个枚举值而不是"负的 Speed"：负百分比会让校验器无法区分
    /// "写错了符号"和"这就是一条减益"，而这两种错一个该拦、一个该放行。
    Slow,
    /// 治疗：立刻回一部分最大生命（击杀类词条用，例如布道）。
    Heal,
}

impl TagStat {
    /// 中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Offense => "输出",
            Self::MaxHp => "生命",
            Self::Speed => "攻速",
            Self::Defense => "双防",
            Self::Slow => "减速",
            Self::Heal => "治疗",
        }
    }

    /// 是否是"落在敌人身上"的减益。校验与表现层都靠它区分配色。
    #[must_use]
    pub fn is_debuff(self) -> bool {
        self == Self::Slow
    }
}

/// 开战加成的目标范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TagTarget {
    /// 自己。
    SelfOnly,
    /// 一个友军（不含自己，没有别人时回落自己）。
    Ally,
    /// 全体友军。
    AllAllies,
}

/// 一条词条的**战斗面**。数值全部来自 `factions.ron`，本模块不含常数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TagRule {
    /// 哪条词条。
    pub tag: Tag,
    /// 什么时候兑现。
    pub when: TagWhen,
    /// 加什么。
    pub stat: TagStat,
    /// 每次加多少（百分比，`4.0` = +4%）。
    pub pct: f32,
    /// 加给谁（只有 [`TagWhen::BattleStart`] 读它）。
    pub target: TagTarget,
    /// 点燃几个友军的词条（0 = 不传播）。
    pub chain: u8,
}

/// 挂在单位身上的一份词条：规则 + 本场剩余触发次数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TagSlot {
    /// 规则。
    pub rule: TagRule,
    /// 本场还能触发几次。
    ///
    /// 上限来自词条的 `max_stack`（配置）。它与链深上限是两道独立的闸：
    /// 链深挡的是"A 点 B 点 A"的循环，次数挡的是"同一场里被点着十次"的堆叠。
    pub left: u8,
}

/// 全部词条的规则 + 链的上限。
#[derive(Debug, Clone, PartialEq)]
pub struct SynergyRules {
    /// 词条规则表（按 `factions.ron` 的 `axis_resolve_order` 排序）。
    pub tags: Vec<TagRule>,
    /// 链深上限（含起始那一跳，1 表示只有起始、不再传播）。
    pub max_depth: u8,
    /// 一场战斗最多结算多少个词条事件（总量闸，防配置失误放大）。
    pub max_events: u32,
}

/// 连携参数非法。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SynergyError {
    /// 链深上限必须 ≥ 1。
    InvalidDepth,
    /// 事件总量上限必须 ≥ 1。
    InvalidBudget,
    /// 加成百分比必须是有限正数。
    InvalidPct(Tag),
    /// 同一个词条出现了两条规则。
    DuplicateTag(Tag),
}

impl core::fmt::Display for SynergyError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidDepth => write!(f, "连携链深上限必须 ≥ 1"),
            Self::InvalidBudget => write!(f, "连携事件上限必须 ≥ 1"),
            Self::InvalidPct(tag) => {
                write!(f, "词条「{}」的加成百分比非法（须为有限正数）", tag.name())
            }
            Self::DuplicateTag(tag) => write!(f, "词条「{}」重复定义", tag.name()),
        }
    }
}

impl std::error::Error for SynergyError {}

impl SynergyRules {
    /// 校验：链深、预算、百分比、去重。
    ///
    /// # Errors
    /// 任一参数越界或词条重复时返回 [`SynergyError`]。
    pub fn validate(&self) -> Result<(), SynergyError> {
        if self.max_depth == 0 {
            return Err(SynergyError::InvalidDepth);
        }
        if self.max_events == 0 {
            return Err(SynergyError::InvalidBudget);
        }
        let mut seen: Vec<Tag> = Vec::with_capacity(self.tags.len());
        for rule in &self.tags {
            if !rule.pct.is_finite() || rule.pct <= 0.0 {
                return Err(SynergyError::InvalidPct(rule.tag));
            }
            if seen.contains(&rule.tag) {
                return Err(SynergyError::DuplicateTag(rule.tag));
            }
            seen.push(rule.tag);
        }
        Ok(())
    }

    /// 某条词条的规则。
    #[must_use]
    pub fn rule(&self, tag: Tag) -> Option<&TagRule> {
        self.tags.iter().find(|r| r.tag == tag)
    }

    /// 按词条造一份槽位（`stacks` 来自配置的 `max_stack`）。
    #[must_use]
    pub fn slot(&self, tag: Tag, stacks: u8) -> Option<TagSlot> {
        self.rule(tag).map(|rule| TagSlot {
            rule: *rule,
            left: stacks.max(1),
        })
    }
}

/// 一条连携事件。进战报，也供表现层做"哪儿亮了"。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SynergyEvent {
    /// 谁的词条被点着。
    pub unit: u32,
    /// 加成落在谁身上。
    pub target: u32,
    /// 阵营（表现层按它取配色）。
    pub side: Side,
    /// 哪条词条。
    pub tag: Tag,
    /// 链深（0 = 开战那一刻自己亮的）。
    pub depth: u8,
    /// 加什么。
    pub stat: TagStat,
    /// 加多少（百分比）。
    pub pct: f32,
}

/// 把一份加成落到单位上。
///
/// `MaxHp` 同时抬当前血：只抬上限不抬当前血，会让"开战 +10% 生命"在
/// 满血开局里等于零收益——单位本来就是满血，上限涨了，比例反而变低。
pub fn apply_stat(unit: &mut Unit, stat: TagStat, pct: f32) {
    let k = pct / 100.0;
    match stat {
        TagStat::Offense => {
            unit.stats.atk *= 1.0 + k;
            unit.stats.mag *= 1.0 + k;
        }
        TagStat::MaxHp => {
            let gain = unit.stats.max_hp * k;
            unit.stats.max_hp += gain;
            unit.hp = (unit.hp + gain).min(unit.stats.max_hp);
        }
        TagStat::Speed => {
            unit.stats.atk_speed *= 1.0 + k;
        }
        TagStat::Defense => {
            unit.stats.def *= 1.0 + k;
            unit.stats.res *= 1.0 + k;
        }
        TagStat::Slow => {
            // 减速**不设硬下限**：安全的边界由词条自己的 `max_stack` 保证
            // （配置里霜蚀上限 3 次，叠满也只是 −12%）。在这里写一个 0.35 的
            // 常数会把配平数值搬进代码（`docs/07 §7` 红线），
            // 而且它还会把攻速本就低于它的单位"减"成加速。
            unit.stats.atk_speed *= 1.0 - k;
        }
        TagStat::Heal => {
            unit.hp = (unit.hp + unit.stats.max_hp * k).min(unit.stats.max_hp);
        }
    }
}

/// 确定性伪随机：id / 链深 / 游标混成一个下标。
///
/// 为什么可以叫随机、又不违反零随机：它只依赖输入，不依赖时间或系统熵。
/// 同一套阵容、同一个房号，重打一百次点着的是同一条链——
/// 玩家可以复盘，也可以据此布阵。
pub(crate) fn mix(seed: u32) -> u32 {
    let mut x = seed.wrapping_add(0x9e37_79b9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// 链式结算的游标。把预算与链深收在一个小结构里，避免递归时漏参数。
struct Chain<'a> {
    rules: &'a SynergyRules,
    events: Vec<SynergyEvent>,
    cursor: u32,
}

impl Chain<'_> {
    /// 本场还能不能继续烧。
    fn budget_left(&self) -> bool {
        (self.events.len() as u32) < self.rules.max_events
    }

    /// 在友军里挑一个还能点着的词条。
    ///
    /// 只挑**开战面还有次数**的友军，且不含自己：自点自就是那个死循环的起点。
    fn pick_next(&self, units: &[Unit], self_idx: usize, depth: u8) -> Option<usize> {
        let side = units[self_idx].side;
        let cands: Vec<usize> = units
            .iter()
            .enumerate()
            .filter(|(i, u)| {
                *i != self_idx
                    && u.side == side
                    && u.alive
                    && u.tags
                        .iter()
                        .any(|t| t.rule.when == TagWhen::BattleStart && t.left > 0)
            })
            .map(|(i, _)| i)
            .collect();
        if cands.is_empty() {
            return None;
        }
        let pick = mix(self
            .cursor
            .wrapping_mul(31)
            .wrapping_add(units[self_idx].id.wrapping_mul(7))
            .wrapping_add(u32::from(depth) * 131)) as usize
            % cands.len();
        Some(cands[pick])
    }

    /// 点亮某单位身上**第一条还没烧完的开战词条**。
    fn fire(&mut self, units: &mut [Unit], idx: usize, depth: u8) {
        if depth >= self.rules.max_depth || !self.budget_left() {
            return;
        }
        let Some(slot_idx) = units[idx]
            .tags
            .iter()
            .position(|t| t.rule.when == TagWhen::BattleStart && t.left > 0)
        else {
            return;
        };
        let rule = units[idx].tags[slot_idx].rule;
        units[idx].tags[slot_idx].left -= 1;
        self.cursor = self.cursor.wrapping_add(1);

        // 目标：自己 / 一个友军 / 全体友军。
        let side = units[idx].side;
        let allies: Vec<usize> = units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.side == side && u.alive)
            .map(|(i, _)| i)
            .collect();
        let targets: Vec<usize> = match rule.target {
            TagTarget::SelfOnly => vec![idx],
            TagTarget::Ally => {
                let others: Vec<usize> = allies.iter().copied().filter(|&i| i != idx).collect();
                if others.is_empty() {
                    vec![idx]
                } else {
                    vec![others[self.cursor as usize % others.len()]]
                }
            }
            TagTarget::AllAllies => allies,
        };
        for &ti in &targets {
            apply_stat(&mut units[ti], rule.stat, rule.pct);
            self.events.push(SynergyEvent {
                unit: units[idx].id,
                target: units[ti].id,
                side,
                tag: rule.tag,
                depth,
                stat: rule.stat,
                pct: rule.pct,
            });
        }

        // 传播：召唤的共鸣多传一跳（这是"召唤"这一功能定位在 v1 的兑现方式）。
        let summon_bonus = u8::from(units[idx].func == Some(Func::Summoner));
        let hops = rule.chain.saturating_add(summon_bonus);
        for _ in 0..hops {
            if depth + 1 >= self.rules.max_depth || !self.budget_left() {
                break;
            }
            let Some(next) = self.pick_next(units, idx, depth + 1) else {
                break;
            };
            self.fire(units, next, depth + 1);
        }
    }
}

/// 开战连携：按单位顺序、每条词条各点亮一次，并沿链传播。
///
/// 顺序：先按阵位（行、列、阵营、id），再按 `rules.tags` 里的配置顺序。
/// 为什么不是"全体同词条一起结算"：链的本质是**先后**，
/// 谁先亮决定谁的加成先落到谁头上（加成是乘法），也就决定链的形状。
#[must_use]
pub fn resolve_battle_start(units: &mut [Unit], rules: &SynergyRules) -> Vec<SynergyEvent> {
    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_by_key(|&i| {
        let u = &units[i];
        (u.pos.row, u.pos.col, u.side == Side::Enemy, u.id)
    });
    let mut chain = Chain {
        rules,
        events: Vec::new(),
        cursor: 0,
    };
    for idx in order {
        // 每个单位作为"起点"最多亮一次；后续由链传播点亮。
        if units[idx].alive {
            chain.fire(units, idx, 0);
        }
    }
    chain.events
}

/// 构造一场带连携的战斗：先结算开战词条，再把事件写进战报。
///
/// 所有战斗入口（实机、量具、单测）都应走这里，而不是直接 `Battle::new`：
/// 两条入口会让"实机有连携、量具没有"成为默认状态，
/// 而那意味着所有基线都在量一个不存在的游戏。
#[must_use]
pub fn open_battle(mut units: Vec<Unit>, rules: BattleRules, synergy: &SynergyRules) -> Battle {
    units.sort_by_key(|u| (u.pos.row, u.pos.col, u.side == Side::Enemy, u.id));
    let events = resolve_battle_start(&mut units, synergy);
    let mut battle = Battle::new(units, rules);
    if battle.rules().capture_log {
        for e in events {
            battle.log.push(BattleEvent::Synergy {
                tick: 0,
                unit: e.unit,
                target: e.target,
                side: e.side,
                tag: e.tag,
                depth: e.depth,
                pct: e.pct,
            });
        }
    }
    battle
}

/// 战斗中钩子：取走一条**指定时机**的词条。
///
/// 返回规则本身，调用方负责把它落到谁身上：
/// - `OnAction` → 自己
/// - `OnHit` → 被打的那个敌人
/// - `OnKill` → 自己（回血/加攻）
/// - `Death` → 全体友军（由 `combat::step` 逐个应用）
///
/// 返回值而不是直接改单位：`OnHit` 的目标在另一个下标上，
/// 而此刻 `units` 的两个可变借用无法同时存在（`B0001`）。
#[must_use]
pub fn take_hook(unit: &mut Unit, when: TagWhen) -> Option<TagRule> {
    let idx = unit
        .tags
        .iter()
        .position(|t| t.rule.when == when && t.left > 0)?;
    unit.tags[idx].left -= 1;
    Some(unit.tags[idx].rule)
}

/// 供表现层取"这条词条叫什么"。
#[must_use]
pub fn tag_label(tag: Tag) -> &'static str {
    tag.name()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{BoardPos, DamageKind, Stats};

    fn stats() -> Stats {
        Stats {
            atk: 100.0,
            mag: 100.0,
            max_hp: 1000.0,
            def: 50.0,
            res: 50.0,
            atk_speed: 0.8,
            crit_rate: 0.0,
            crit_dmg: 1.5,
            pen: 0.0,
        }
    }

    fn unit(id: u32, side: Side, row: u8, col: u8) -> Unit {
        Unit::new(id, side, 10, stats(), BoardPos::new(row, col))
            .with_damage_kind(DamageKind::Physical)
    }

    fn rules() -> SynergyRules {
        SynergyRules {
            tags: vec![
                TagRule {
                    tag: Tag::Epiphany,
                    when: TagWhen::BattleStart,
                    stat: TagStat::Offense,
                    pct: 5.0,
                    target: TagTarget::Ally,
                    chain: 1,
                },
                TagRule {
                    tag: Tag::Reincarnation,
                    when: TagWhen::BattleStart,
                    stat: TagStat::Speed,
                    pct: 4.0,
                    target: TagTarget::SelfOnly,
                    chain: 1,
                },
                TagRule {
                    tag: Tag::Sacrifice,
                    when: TagWhen::Death,
                    stat: TagStat::Offense,
                    pct: 6.0,
                    target: TagTarget::AllAllies,
                    chain: 0,
                },
            ],
            max_depth: 3,
            max_events: 64,
        }
    }

    fn slot(tag: Tag) -> TagSlot {
        rules().slot(tag, 1).expect("规则里应有这条词条")
    }

    /// 没有词条的单位一个事件都不该收到——这是"不动历史基线"的准入条件。
    #[test]
    fn 没词条就没有连携() {
        let mut units = vec![unit(1, Side::Player, 0, 0), unit(2, Side::Enemy, 0, 1)];
        let ev = resolve_battle_start(&mut units, &rules());
        assert!(ev.is_empty());
        assert_eq!(units[0].stats.atk, 100.0);
    }

    /// 一条词条点亮后，会把加成落到友军身上，而不是自己。
    #[test]
    fn 显圣把加成落给友军() {
        let mut units = vec![
            unit(1, Side::Player, 0, 0).with_tags(vec![slot(Tag::Epiphany)]),
            unit(2, Side::Player, 1, 0).with_tags(vec![slot(Tag::Epiphany)]),
            unit(3, Side::Enemy, 0, 1),
        ];
        let ev = resolve_battle_start(&mut units, &rules());
        assert!(!ev.is_empty(), "至少要点亮一次");
        // 一人一次，共两条事件（每人给自己/对方各一次加成落到 target）
        assert_eq!(units[0].tags[0].left, 0);
        assert_eq!(units[1].tags[0].left, 0);
        // 有人拿到了 +5% 输出
        let buffed = units[..2]
            .iter()
            .any(|u| (u.stats.atk - 105.0).abs() < 1e-4);
        assert!(buffed);
    }

    /// 链深必须截断：两台互相点着的单位不能把彼此点到天上去。
    #[test]
    fn 链深上限截断() {
        let mut r = rules();
        r.max_depth = 2;
        let mut units = vec![
            unit(1, Side::Player, 0, 0).with_tags(vec![slot(Tag::Epiphany)]),
            unit(2, Side::Player, 1, 0).with_tags(vec![slot(Tag::Epiphany)]),
        ];
        let ev = resolve_battle_start(&mut units, &r);
        assert!(ev.iter().all(|e| e.depth < r.max_depth));
        // 每人只有一次（max_stack=1），链深再大也烧不起来
        assert!(ev.len() <= 2);
    }

    /// 同一条词条的触发次数上限挡的是"一场里被点亮很多次"。
    #[test]
    fn 词条触发次数有上限() {
        let mut r = rules();
        r.max_depth = 8;
        let mut units = vec![
            unit(1, Side::Player, 0, 0).with_tags(vec![slot(Tag::Reincarnation)]),
            unit(2, Side::Player, 1, 0).with_tags(vec![slot(Tag::Reincarnation)]),
            unit(3, Side::Player, 2, 0).with_tags(vec![slot(Tag::Reincarnation)]),
        ];
        let ev = resolve_battle_start(&mut units, &r);
        // 每条最多 1 次，三个单位最多 3 次
        assert!(ev.len() <= 3, "实际 {} 条事件", ev.len());
    }

    /// 确定性：同一套输入，跑两次，事件序列逐位相同。
    #[test]
    fn 连携是确定性的() {
        let make = || {
            vec![
                unit(1, Side::Player, 0, 0).with_tags(vec![slot(Tag::Epiphany)]),
                unit(2, Side::Player, 1, 0).with_tags(vec![slot(Tag::Epiphany)]),
                unit(4, Side::Player, 2, 0).with_tags(vec![slot(Tag::Reincarnation)]),
                unit(8, Side::Enemy, 0, 1).with_tags(vec![slot(Tag::Epiphany)]),
                unit(9, Side::Enemy, 1, 1).with_tags(vec![slot(Tag::Epiphany)]),
            ]
        };
        let r = rules();
        let mut a = make();
        let mut b = make();
        assert_eq!(
            resolve_battle_start(&mut a, &r),
            resolve_battle_start(&mut b, &r)
        );
    }

    /// 敌方也会连携，且链按阵营隔离：敌方的加成绝不落到我方头上。
    ///
    /// 这条必须写成**等式**而不是"没变少"：`>=` 在加成错落到我方时
    /// （正值）同样成立，等于没有断言。
    #[test]
    fn 连携不跨阵营() {
        let mut units = vec![
            unit(1, Side::Player, 0, 0),
            unit(2, Side::Player, 1, 0),
            // 敌方只有一个，"Ally" 无别人可指 → 回落自己
            unit(3, Side::Enemy, 0, 0).with_tags(vec![slot(Tag::Epiphany)]),
        ];
        let ev = resolve_battle_start(&mut units, &rules());
        assert!(!ev.is_empty(), "敌方词条应当被点亮");
        assert!(ev.iter().all(|e| e.side == Side::Enemy));
        assert!(
            (units[2].stats.atk - 105.0).abs() < 1e-4,
            "敌方的显圣应加在敌方身上，实际 {}",
            units[2].stats.atk
        );
        assert!(
            (units[0].stats.atk - 100.0).abs() < 1e-4 && (units[1].stats.atk - 100.0).abs() < 1e-4,
            "我方一丝加成都不该拿到"
        );
    }

    /// 阵亡词条由 `take_hook` 取走，次数上限同样生效。
    #[test]
    fn 阵亡词条只取一次() {
        let mut u = unit(1, Side::Player, 0, 0).with_tags(vec![slot(Tag::Sacrifice)]);
        assert!(take_hook(&mut u, TagWhen::Death).is_some());
        assert!(take_hook(&mut u, TagWhen::Death).is_none());
    }

    /// 参数校验：零深、零预算、负百分比、重复词条都要当场报错。
    #[test]
    fn 非法连携参数在加载期报错() {
        let mut r = rules();
        r.max_depth = 0;
        assert_eq!(r.validate(), Err(SynergyError::InvalidDepth));
        let mut r = rules();
        r.max_events = 0;
        assert_eq!(r.validate(), Err(SynergyError::InvalidBudget));
        let mut r = rules();
        r.tags[0].pct = -1.0;
        assert_eq!(r.validate(), Err(SynergyError::InvalidPct(Tag::Epiphany)));
        let mut r = rules();
        let dup = r.tags[0];
        r.tags.push(dup);
        assert_eq!(r.validate(), Err(SynergyError::DuplicateTag(Tag::Epiphany)));
    }

    /// 开战入口必须把事件写进战报（实机"为什么赢"的唯一凭据）。
    #[test]
    fn 开战事件进战报() {
        let units = vec![
            unit(1, Side::Player, 0, 0).with_tags(vec![slot(Tag::Epiphany)]),
            unit(2, Side::Player, 1, 0).with_tags(vec![slot(Tag::Epiphany)]),
            unit(3, Side::Enemy, 0, 1),
        ];
        let mut r = BattleRules {
            tick_hz: 60.0,
            timeout_secs: 45.0,
            mitigation: crate::combat::Mitigation {
                k: 300.0,
                cap: 0.75,
            },
            def_growth: 0.0,
            elements: crate::combat::Elements {
                advantage: 1.15,
                disadvantage: 0.90,
            },
            crushing: crate::combat::Crushing {
                min_level: 999,
                level_ratio: 0.5,
                damage_mult: 3.0,
            },
            capture_log: true,
            advance_cost: 50.0,
            true_mult: 0.62,
            reactions: crate::combat::Reactions::default(),
        };
        r.capture_log = true;
        let battle = open_battle(units, r, &rules());
        let n = battle
            .log
            .iter()
            .filter(|e| matches!(e, BattleEvent::Synergy { .. }))
            .count();
        assert!(n > 0, "开战连携必须出现在战报里");
    }
}
