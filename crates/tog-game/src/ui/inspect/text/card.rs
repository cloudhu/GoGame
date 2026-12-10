//! 一类目标的文案。输入是数据，输出是字符串。

use bevy::prelude::*;

use super::*;

use crate::cards::HandCard;
use crate::data::GameData;

/// 手牌上的卡。英雄牌显示原型基准，其余显示功能描述。
pub(crate) fn card_text(card: &HandCard, data: &GameData) -> String {
    match card {
        HandCard::Hero(c) => {
            let mut out = Vec::new();
            out.push(format!("{} · {} 阶", c.name, c.rank));
            out.push(format!("定位  {}（距离·伤害·功能）", c.proto_label));
            out.push(range_line(c.proto, data));
            out.push(format!(
                "词条  {}",
                if c.tag.is_empty() { &c.role } else { &c.tag }
            ));
            out.push(format!("战技  {}", c.art.label()));
            if let Some(model) = data.config.combat.prototype_model(c.proto) {
                out.push("── 基准属性（PV 100）──".to_string());
                out.extend(stats_lines(&model.stats(100.0), model.kind()));
            }
            out.push(format!("说明  {}", c.note));
            if !c.resonance.is_empty() {
                out.push(format!("共鸣  {}", c.resonance));
            }
            out.push("上阵后按等级/共鸣/装备重算。".to_string());
            cap(out)
        }
        HandCard::Gear(g) => gear_text(g, data),
        HandCard::Trick => cap(vec![
            "锦囊 · 翻开得一张效果牌".to_string(),
            "档位由翻开时的棋手等级决定：".to_string(),
            "  Lv1–2 → 1–2 阶效果".to_string(),
            "  Lv3–4 → 3–4 阶效果".to_string(),
            "  Lv5–6 → 5–6 阶效果".to_string(),
            "同格替换，不额外占手牌位。".to_string(),
        ]),
        HandCard::Effect(e) => cap(vec![
            format!("{} · 效果牌", e.name),
            e.desc.clone(),
            "打出立即结算，不需要落点。".to_string(),
        ]),
    }
}
