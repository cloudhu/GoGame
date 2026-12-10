//! 羁绊这一本账：某一行几尊、该显示哪一行字。
//!
//! # 计数是唯一真相源
//!
//! `resonance_counts` 回答"这个阵营场上有几尊"，`resonance_label` 只是把它
//! 渲染成一行字。战力（`power`）、相克提示、HUD 都读同一份计数——
//! 在消费端各过滤一次中立，迟早漏一处。

use tog_config::Config;

use crate::board::Roster;

/// 同阵营尊数：`(阵营 id, 尊数)`，按 id 排序。
///
/// 共鸣判定只看"这个阵营场上有几尊"。**同名合并出来的那几张不算**——
/// 两张关胜合成一尊仍然是 1 尊，否则起手那对同名卡就自动满足共鸣，
/// "凑同阵营"这个决策在开局就被白送了。
#[must_use]
pub fn resonance_counts(roster: &Roster) -> Vec<(&str, usize)> {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for god in roster.gods() {
        // 【S2】中立「江湖客」不计数。它若计入，会有两个后果，
        // 而且都不会报错：
        //   ① 场上 3 尊江湖客会凑出一个叫 "Neutral" 的"行"，
        //      `resonance_label` 查不到对应的行名，HUD 上出现 `Neutral×3 +6%`；
        //   ② 更强的一条：玩家可以拿 8 张中立凑满羁绊，五行的"凑同行"
        //      被完全绕开——骨架塌掉，但进度条照涨。
        // 过滤放在这里而不是在 `god_pv` 里，是因为**计数**是唯一的真相源：
        // 面板、战斗、相克提示都读它。在消费端各过滤一次，迟早漏一处。
        if god.pantheon.is_neutral {
            continue;
        }
        *counts.entry(god.pantheon.id.as_str()).or_default() += 1;
    }
    counts.into_iter().collect()
}

/// 五行羁绊的档位表，折成规则层要的 `(人数, 加成)`。
///
/// 每次都现折而不是缓存：5 个元组的折算是纳秒级，而"缓存一份、配置改了忘更新"
/// 会让面板与战斗用两套数——那种错不会报错，只会让 HUD 的数字对不上实际血量。
#[must_use]
pub(crate) fn resonance_tiers(config: &Config) -> Vec<(u8, f32)> {
    config
        .factions
        .resonance
        .tiers
        .iter()
        .map(|t| (t.count, t.pct))
        .collect()
}

/// 当前生效的五行羁绊，给 HUD 的一行字：`羁绊 金×3 +6%`。
///
/// 【S1】从"单档"改成"三档"，所以一行字里可能出现多行并列：
/// `羁绊 金×3 +6% 水×5 +12%`。每一行显示**它自己达成的那一档**，
/// 而不是全队统一一个百分比——三档之后"全队一个数"已经是错的。
///
/// 空串表示没有羁绊——**不写"无羁绊"**：一块常驻面板上写着"无"，
/// 玩家会以为那是一个坏掉的开关。没有就不占地方。
#[must_use]
pub fn resonance_label(roster: &Roster, config: &Config) -> String {
    let tiers = resonance_tiers(config);
    let hits: Vec<String> = resonance_counts(roster)
        .into_iter()
        .filter_map(|(id, c)| {
            // 未达第一档就整条不显示：显示"金×2 +0%"只会让人以为系统坏了。
            let mult = tog_core::resonance_mult(c, &tiers);
            if (mult - 1.0).abs() < 1e-6 {
                return None;
            }
            let name = config
                .factions
                .pantheons
                .iter()
                .find(|p| p.id == id)
                .map_or(id, |p| p.name.as_str());
            Some(format!("{name}×{c} +{:.0}%", (mult - 1.0) * 100.0))
        })
        .collect();
    if hits.is_empty() {
        return String::new();
    }
    format!("羁绊 {}", hits.join(" "))
}
