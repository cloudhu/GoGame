//! 棋手经验：+N，走 `gain_xp` 而不是 `add_xp`。

use crate::cards::*;

/// # 为什么必须走 `gain_xp`
///
/// 它会连锁升级、会触发升级返还、也会排天赋三选一。
/// 走 `add_xp` 的话，这张牌就是一条绕过所有升级后果的捷径——
/// 而"升级要付代价"正是这套系统的全部张力所在。
///
/// # 为什么报的是阵容容量，不是 `pilot.deploy_cap`
///
/// 演示态两者不等（阵容钉在 6，Lv1 棋手基础上限 3）。报棋手的数会与
/// HUD 上的「全队 6/6」对不上，而"同一个量两个数"正是玩家报过的那类缺陷。
pub(super) fn apply(n: u32, t: &mut EffectTable) -> String {
    let before = t.pilot.level();
    let gain = t
        .pilot
        .gain_xp(n, &t.roster, t.pool.cards(), &t.data.config);
    let after = t.pilot.level();
    let refund = if gain.refunded > 0 {
        format!("，升级返还 +{}", gain.refunded)
    } else {
        String::new()
    };
    if after > before {
        format!(
            "棋手经验 +{n}{refund}：Lv{before} → Lv{after}，人口上限 {} 人",
            Roster::capacity_for(&t.data.config, &t.pilot, t.roster.pinned_capacity())
        )
    } else {
        format!(
            "棋手经验 +{n}{refund}：仍为 Lv{after}，还差 {}",
            t.pilot.to_next(&t.data.config).unwrap_or(0)
        )
    }
}
