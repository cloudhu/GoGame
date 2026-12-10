//! 装备：随机到手一件指定阶位的成装，并顺手穿上。

use crate::cards::*;

/// # 为什么挑 `can_grant` 而不是 `!owned`
///
/// 可叠三件的装备在拿到第一件之后**仍然应该**被效果牌选中——
/// `can_grant` 问的是"还能不能再记一份"，`owned` 问的是"有没有过"。
/// 用后者会让"可叠三件"这条属性对效果牌失效，而且不报错。
///
/// # 为什么顺手穿上
///
/// 效果牌给的是"一件装备"，不是"一次穿戴操作"。让玩家为一张效果牌
/// 再拖一次，等于把系统替他做的决定又推回去一遍。
pub(super) fn apply(tier: u8, t: &mut EffectTable) -> String {
    let free: Vec<usize> = t
        .gear
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, e)| e.can_grant())
        .map(|(i, _)| i)
        .collect();
    let Some(i) = free.get(t.rng.below(free.len())).copied() else {
        return "库存里已经没有可到手的装备了".to_string();
    };
    let name = t.gear.entries()[i].cfg.name.clone();
    let tiers = &t.data.config.equipment.tiers;
    let slots = &t.data.config.equipment.slots;
    t.gear.grant(i, tier, tiers);
    // 上限是全队件数：按每神槽数铺满。
    let cap = usize::from(slots.per_god).saturating_mul(t.roster.gods().len());
    let worn = t.gear.auto_equip(&t.roster, slots, cap);
    format!("{name} T{tier} 到手 · 全队已穿 {worn} 件")
}
