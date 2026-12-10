//! 文本生成（纯函数）。
//!
//! 这里没有一个 `Query`，也不发一条消息：输入是（目标 + 数据），输出是 `String`。
//! 所以面板的排版与“这句话该怎么说”是两件事，可以各自改而互不影响。
//!
//! 按目标类型分文件，[`describe`] 是唯一的分派点——加一类可检查物时，
//! 只在这个 `match` 里多一臂、在对应文件里多一个函数。

mod card;
mod enemy;
mod gear;
mod god;
mod talent;

// 兄弟文件之间互相取用（`card` 要 `range_line`，`god` 要 `stats_lines`）。
pub(crate) use card::*;
pub(crate) use enemy::*;
pub(crate) use gear::*;
pub(crate) use god::*;
pub(crate) use talent::*;

use bevy::prelude::*;

use super::*;

use crate::cards::{CardPool, Hand, HandCard, Shop};
use crate::data::GameData;
use crate::gear::GearPool;
use crate::pilot::Pilot;
use crate::resources::board::{BoardShape, Roster};
use crate::run::Session;

pub(crate) fn target_name(t: Target) -> String {
    match t {
        Target::Hand(i) => format!("手牌 {}", i + 1),
        Target::Offer(i) => format!("货架 {}", i + 1),
        Target::God(id) => format!("上阵英雄 #{id}"),
        Target::Gear { gear, god } => format!("装备 #{gear} · 英雄 #{god}"),
        Target::Enemy(id) => format!("敌方英雄 #{id}"),
        Target::Talent(i) => format!("天赋 {}", i + 1),
    }
}

/// 按目标生成 (标题, 正文)。
///
/// 参数收成函数而不是内联在 `refresh_panel` 里，是因为这一整段文本生成
/// 可以脱开 Bevy 单测——属性口径一旦漂移，测试要在编译期之外先红。
#[allow(clippy::too_many_arguments)]
pub(crate) fn describe(
    target: Target,
    hand: &Hand,
    shop: &Shop,
    pool: &CardPool,
    data: &GameData,
    gear: &GearPool,
    roster: &Roster,
    shape: &BoardShape,
    session: &Session,
    pilot: &Pilot,
    enemy: &crate::enemy_preview::EnemyPreview,
) -> (String, String) {
    match target {
        Target::Hand(slot) => match hand.slots.get(slot).and_then(Option::as_ref) {
            Some(card) => (
                format!("手牌 {} · {}", slot + 1, card.kind_label()),
                card_text(card, data),
            ),
            None => ("手牌".to_string(), "这一格已经空了。".to_string()),
        },
        Target::Offer(slot) => match shop.offers.get(slot).and_then(Option::as_ref) {
            Some(card) => (
                format!("货架 {} · 英雄", slot + 1),
                card_text(&HandCard::Hero(card.clone()), data),
            ),
            None => ("货架".to_string(), "这一格已经买走了。".to_string()),
        },
        Target::God(id) => match roster.gods.iter().find(|g| g.id == id) {
            Some(god) => (
                format!("上阵 · {}", god.name),
                god_text(god, data, pool, gear, shape, session, pilot),
            ),
            None => ("上阵".to_string(), "这尊神已经不在场上。".to_string()),
        },
        Target::Gear { gear: index, god } => match roster.gods.iter().find(|g| g.id == god) {
            Some(owner) => (
                format!("装备 · {}", gear_name(gear, index)),
                gear_detail(index, owner.id, &owner.name, data, gear),
            ),
            None => (
                "装备".to_string(),
                "这件装备的穿戴者已经不在场上。".to_string(),
            ),
        },
        Target::Enemy(id) => match enemy.find(id) {
            Some(unit) => (format!("敌方 · {}", unit.name), enemy_text(unit, enemy)),
            None => ("敌方".to_string(), "这一波已经打完了。".to_string()),
        },
        Target::Talent(i) => talent_text(i, data, pilot),
    }
}

/// 限制正文行数，保证面板不顶到开战按钮。
pub(crate) fn cap(mut lines: Vec<String>) -> String {
    if lines.len() > MAX_LINES {
        lines.truncate(MAX_LINES);
        lines.push("…".to_string());
    }
    lines.join("\n")
}
