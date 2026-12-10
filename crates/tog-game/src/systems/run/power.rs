//! 战力这一本账：每人多少、全队多少、反过来是几级。
//!
//! # 为什么三个数要来自同一个函数
//!
//! 整备阶段给玩家看的"我 301"，必须就是开战后真正上场的那个数。
//! 两处各写一遍的后果不是报错，而是"面板说优势、打起来是劣势"——
//! 那种错误玩家只会归因成"这游戏数值乱"。`team_pv` 因此只是 `god_pv` 的和，
//! 而 `begin_battle` 与敌情面板都调它。

use tog_config::Config;
use tog_core::rules::Rules;

use super::resonance::{resonance_counts, resonance_tiers};
use crate::board::Roster;

/// 每位上阵神的战力（PV），**含阵营共鸣**。
///
/// 返回逐人的值而不是只返回总和：`begin_battle` 要按这个数分摊属性，
/// 敌情面板要显示总和。两处各算一遍的后果不是报错，是"面板说优势、打起来是劣势"。
///
/// # 为什么要除以人数
///
/// 团队战力是 `基准 × 平均倍率 × 余量`，**不随人数增长**——6 尊神与 3 尊神
/// 总战力相同，人多的那一队每人更弱。这是"人口扩张是摊薄而不是加总"的口径，
/// 也是"少一个人不是少一份战力，而是同样的战力摊得更薄"那句话的实现。
///
/// # 余量为什么读配置
///
/// 这个 `1.15` 原本在代码里写死，而 `enemies.ron` 的 `curve.player_headroom`
/// 是同一个数（那边用它算 `need` 列）。两个 1.15 相等纯属当时手抄对了——
/// 一边改一边不改，症状是"难度曲线与面板战力同时动了，但没人说得清是谁动的"。
/// 改成读配置之后，这个数只有一个来源。
#[must_use]
pub fn god_pv(roster: &Roster, rules: &Rules, config: &Config) -> Vec<f32> {
    if roster.gods().is_empty() {
        return Vec::new();
    }
    let n = roster.gods().len() as f32;
    let counts = resonance_counts(roster);
    let tiers = resonance_tiers(config);
    let margin = config.enemies.curve.player_headroom as f32;
    roster
        .gods()
        .iter()
        .map(|god| {
            // 【S2】中立「江湖客」：借势。
            //
            // 取**全场最高一行**的尊数去查羁绊表，而不是 0、也不是自己的尊数
            // （它自己根本不进 `counts`）。这样它在任何阵容里的表现都等于
            // "换成一张同阶同行卡，但不推进档位"：
            //   · 场上最高一行 3 尊（+6%）→ 它也 +6%，此时与同行卡完全等价；
            //   · 场上最高一行 5 尊（+12%）→ 它也 +12%，仍不落后；
            //   · 场上一行都凑不够 3 尊 → 它 +0%，纯白板。
            //
            // 第三条是它的代价，也是"江湖客必须投靠山寨"的机制形态：
            // 全中立阵容会集体退化成白板，所以它永远不能自成一派。
            //
            // 为什么不是"取自己的 0 档 + 固定补偿数值"：那会变成一张
            // 与阵容无关的万能卡，买它就对了，没有决策；而"借势"让它的价值
            // **取决于你把五行阵容搭得多好**——阵容本身成了它的强度来源。
            let mult = if god.pantheon.is_neutral {
                let best = counts.iter().map(|(_, c)| *c).max().unwrap_or(0);
                tog_core::resonance_mult(best, &tiers)
            } else {
                let count = counts
                    .iter()
                    .find(|(id, _)| *id == god.pantheon.id)
                    .map_or(0, |(_, c)| *c);
                tog_core::resonance_mult(count, &tiers)
            };
            rules.base_stats.atk * margin * rules.level.mult(god.level) * mult / n
        })
        .collect()
}

/// 我方布阵的总战力：逐人之和。
///
/// 与 `begin_battle` 用的是**同一个函数**，所以抽到这里：
/// 整备阶段给玩家看的"我 301"，必须就是开战后真正上场的那个数。
#[must_use]
pub fn team_pv(roster: &Roster, rules: &Rules, config: &Config) -> f32 {
    god_pv(roster, rules, config).iter().sum()
}

/// 由「整队战力」反查等价的棋手等级。这是 [`team_pv`] 的逆函数。
///
/// ```text
/// team_pv = base.atk × margin × mult(Lv) × 共鸣
/// ⇒ mult  = pv / (base.atk × margin)
/// ⇒ Lv    = level_for_mult(mult)
/// ```
///
/// # 敌方等级为什么必须走这里（2026-12-08 用户报的 bug）
///
/// 敌方等级原来按「**单兵**战力 ÷ 基准攻击」反查，而玩家侧的等级是按
/// **整队**战力定的（`god_pv` 会把整队 PV 摊到 n 尊身上）。两个口径差一个 n：
/// 房 1 的敌人整队 110、单兵 37，反查出来 `0.37 < 1.0`，被夹成 **Lv1**；
/// 而玩家那尊写着 Lv18。玩家读到的是「Lv1 弓手打赢我 Lv18」——
/// 等级是玩家唯一能横向比较的数，两侧不是同一把尺子，它就只是一串噪声。
///
/// 换成整队口径之后，同一波敌人写 Lv3、玩家写 Lv3，输赢与数字同向。
///
/// # 为什么不含共鸣
/// 共鸣是玩家阵容挣来的加成（`resonance_mult`）。把它折进敌人的等级，
/// 会让同一个敌人随玩家的阵容换一个 Lv——那是第二个真源。
/// 敌人写的是「不考虑你凑了几行，这一队的战力相当于几级」。
#[must_use]
pub fn level_of_team_pv(pv: f32, rules: &Rules, config: &Config) -> u16 {
    let margin = config.enemies.curve.player_headroom as f32;
    let anchor = (rules.base_stats.atk * margin).max(f32::EPSILON);
    rules.level.level_for_mult((pv / anchor).max(0.0))
}
