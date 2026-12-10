//! 整备阶段的敌情：三档判定 + 相克提示。
//!
//! # 这三样为什么是"给人读"的而不是"给规则用"的
//!
//! 规则层只认一个数：敌人总战力。要不要告诉玩家"这是苦战"、要不要提他
//! "你的木行 +15%"，是表现层的判断。所以这里没有任何东西被战斗读取——
//! 战斗读的是 `power::god_pv` 的逐人值。

use tog_config::Config;
use tog_core::rules::Rules;

use crate::board::Roster;

/// 整备阶段展示的敌情。
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyPreview {
    /// 下一波敌人总战力。
    pub enemy_pv: f32,
    /// 我方当前布阵的总战力（含装备、觉醒乘区、阵营共鸣）。
    pub team_pv: f32,
    /// 三档判定。
    pub verdict: Verdict,
    /// 生效中的五行羁绊，形如 `羁绊 金×3 +6%`。没有时为空串。
    pub resonance: String,
    /// 敌方五行。`None` = 这一房没有敌人（或没打标签）。
    pub element: Option<tog_core::Element>,
    /// 相克提示，形如 `相克 木+15% 水-10%`（**我方伤害**的增减）。
    ///
    /// 只列已上阵的行；没有相克关系时为空串，调用方整行不显示。
    pub counter: String,
}

impl EnemyPreview {
    /// 给 HUD 的一行字。空阵容时我方 PV 是 0，判定必然"劣势"——
    /// 那是对的：空阵容上去就是输，没必要说得好听。
    #[must_use]
    pub fn label(&self) -> String {
        format!("敌 {:.0} · 我 {:.0}", self.enemy_pv, self.team_pv)
    }
}

/// 敌我战力比的三档判定。
///
/// 阈值来自 `tools/sim` 的九波实测（我方 PV ÷ 敌 PV → 战后血线），
/// 不是拍出来的：≥1.15 对应 75–82% 血线、0.85–1.15 对应 57–60%、
/// <0.85 一路掉到全灭。所以这三档说的是"**大概会打成什么样**"，
/// 而不是"你会不会输"——`enemies.ron` 的 `need` 本来偏保守，
/// 实测里幕一 BOSS 218/301 仍以 52% 血线通关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 明显优势。
    Edge,
    /// 势均力敌。
    Even,
    /// 劣势。
    Thin,
}

impl Verdict {
    /// 按战力比判档。
    #[must_use]
    pub fn of(mine: f32, enemy: f32) -> Self {
        // 敌人为 0 时按"没有敌人"处理，给优势——除零会得到 NaN，
        // 而 NaN 在两次比较里都是 false，会静默落到 `Thin` 上。
        if enemy <= 0.0 {
            return Self::Edge;
        }
        let ratio = mine / enemy;
        if ratio >= 1.15 {
            Self::Edge
        } else if ratio >= 0.85 {
            Self::Even
        } else {
            Self::Thin
        }
    }

    /// 面板上的两个字。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Edge => "优势",
            Self::Even => "苦战",
            Self::Thin => "劣势",
        }
    }
}

/// 相克提示：我方哪几行在吃加成 / 吃亏。
///
/// # 为什么必须显示出来
///
/// 相克是 ±15% 的乘区，作用在每一次出手上，但它在战斗里**没有单独的提示**——
/// 玩家看到的是血条掉得快一点或慢一点，而那个差别要跨好几场才能察觉。
/// 面板上不写这一行，相克就退化成一个"配了但玩家学不会"的机制，
/// 而"配了没人读"正是这一版被反复咬的那类洞。
///
/// 只列**已上阵**的行：手里没有木行牌的时候写"木 +15%"是在教玩家
/// 去打一场他打不了的仗。没有相克关系（同属性、或敌人无五行）时返回空串，
/// 调用方整行不显示——常驻面板上写"无相克"会让人以为那是个坏掉的开关。
///
/// 数值用 `rules.battle.elements`，与 `combat::element_mult` 同源：
/// 这里写死 15% 而配置改成 20% 的话，面板会长期撒谎而测试不会红。
pub(crate) fn counter_label(
    roster: &Roster,
    enemy: Option<tog_core::Element>,
    config: &Config,
    rules: &Rules,
) -> String {
    let Some(enemy) = enemy else {
        return String::new();
    };
    let el = &rules.battle.elements;
    let mut seen: Vec<&str> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    for god in roster.gods() {
        let id = god.pantheon.id.as_str();
        // 同一行站三尊只写一次：面板要回答"我这套阵容克不克他"，
        // 不是"我有几个单位在克他"——后者是战力面板的事。
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let Some(mine) = config.factions.element_of(id) else {
            continue;
        };
        let name = config
            .factions
            .pantheons
            .iter()
            .find(|p| p.id == id)
            .map_or(id, |p| p.name.as_str());
        if mine.beats() == enemy {
            parts.push(format!("{name}+{:.0}%", (el.advantage - 1.0) * 100.0));
        } else if enemy.beats() == mine {
            parts.push(format!("{name}-{:.0}%", (1.0 - el.disadvantage) * 100.0));
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    format!("相克 {}", parts.join(" "))
}
