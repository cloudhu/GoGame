//! 征募英雄：一张随机英雄牌直接进手牌。

use crate::cards::*;

/// # 为什么按阶位上限筛
///
/// 与商店同一条：棋手等级决定"能看见几阶"。绕过它的效果牌会让
/// 阶位曲线失效——Lv1 的人开出一张 Lv6 的牌，然后打不出去。
///
/// # 手牌满了怎么办
///
/// `append_slot` 返回 `None`，牌**不入袋**，但这一条要如实报出来。
/// 静默丢弃的话，玩家看到的是"效果牌用掉了，什么都没发生"。
pub(super) fn apply(t: &mut EffectTable) -> String {
    let cap = t.pilot.rank_cap(&t.data.config);
    let cands: Vec<Card> = t
        .pool
        .cards()
        .iter()
        .filter(|c| c.rank <= cap)
        .cloned()
        .collect();
    let Some(card) = cands.get(t.rng.below(cands.len())).cloned() else {
        return "没有可征募的英雄".to_string();
    };
    let name = card.name.clone();
    match t.hand.append_slot() {
        Some(slot) => {
            t.hand.slots[slot] = Some(HandCard::Hero(card));
            format!("{name} 入袋")
        }
        None => format!("{name} 无处安放：手牌已满"),
    }
}
