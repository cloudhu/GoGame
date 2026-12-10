//! 一类目标的文案。输入是数据，输出是字符串。

use bevy::prelude::*;

use super::*;

use crate::cards::GearCard;
use crate::data::GameData;
use crate::gear::GearPool;

/// 装备牌的增益：白值、代价、条件三段。
///
/// 白值是**百分比**，不换算成绝对点数——同一件 +35% 攻击给战士和法师
/// 的点数不同，写死一个数字就是错的。给谁穿由适配原型决定，这一行必须留。
pub(crate) fn gear_text(g: &GearCard, data: &GameData) -> String {
    let Some(cfg) = data.config.equipment.gear.get(g.idx) else {
        return "装备索引失效，找不到这件装备的配置。".to_string();
    };
    let mut out = gear_body(cfg, g.tier);
    out.push("拖到己方英雄身上装备。".to_string());
    cap(out)
}

/// 装备的白值 / 代价 / 条件 / 当量。手牌里的装备牌与「已穿详情」共用这一段。
///
/// # 为什么必须共用
/// 两处各写一遍的话，某天加一种 `Standing`（例如新增"吸血"）会只在一处生效，
/// 而症状是"卡面写着 +8%，穿上却一点没加"——玩家只会归因成装备坏了。
pub(crate) fn gear_body(cfg: &tog_config::equipment::GearCfg, tier: u8) -> Vec<String> {
    let mut out = Vec::new();
    out.push(format!("{} · T{}", cfg.name, tier));
    out.push(format!(
        "适配  {} 原型 · {} 神系",
        cfg.target_proto.name(),
        cfg.pantheon
    ));
    out.push(format!("同名上限  {} 件", cfg.stack_limit));
    out.push("── 白值 ──".to_string());
    if cfg.standing.is_empty() {
        out.push("  （无白值）".to_string());
    }
    for s in &cfg.standing {
        out.push(format!("  {}  {:+.0}%", s.stat.name(), s.pct * 100.0));
    }
    if !cfg.drawback.is_empty() {
        out.push("── 代价 ──".to_string());
        for s in &cfg.drawback {
            out.push(format!("  {}  {:+.0}%", s.stat.name(), s.pct * 100.0));
        }
    }
    if !cfg.cond.is_empty() {
        out.push("── 条件 ──".to_string());
        for c in &cfg.cond {
            out.push(format!("  {}：{}", c.when.describe(), c.burst.describe()));
        }
    }
    out.push(format!("战力当量  PV {}", cfg.pv_t1));
    out
}

/// 已穿上的一件装备：在 [`gear_body`] 之上补「谁的、还能不能动」。
///
/// 这一段才是玩家做决定的地方——要不要拆给别人、这尊还能不能再叠一件。
/// 只写白值的话，面板回答了"它多强"，却没回答"我现在能拿它干什么"。
pub(crate) fn gear_detail(
    gear: usize,
    god_id: u32,
    owner: &str,
    data: &GameData,
    pool: &GearPool,
) -> String {
    let Some(entry) = pool.entries().get(gear) else {
        return format!("装备索引 {gear} 失效：配置里找不到这件。");
    };
    let mut out = gear_body(&entry.cfg, entry.tier);
    out.push("── 穿戴 ──".to_string());
    out.push(format!("穿戴者  {owner}"));
    // 同名上限按**这一尊身上**数，与 `GearPool::equip` 的判定同一口径：
    // 写全局份数会让玩家以为还能再叠，而实际上是他自己已经满了。
    out.push(format!(
        "本尊同名  {} / {} 件",
        entry.worn_by(god_id),
        entry.cfg.stack_limit
    ));
    out.push(format!(
        "库存  {}/{} 份 · 空闲 {}",
        entry.copies,
        entry.cfg.stack_limit,
        entry.free_copies()
    ));
    out.push(if data.config.equipment.slots.removable {
        "双击卸下 · 拖到空地卸下 · 拖到其他英雄身上转移".to_string()
    } else {
        "本局规则不允许拆卸".to_string()
    });
    cap(out)
}
