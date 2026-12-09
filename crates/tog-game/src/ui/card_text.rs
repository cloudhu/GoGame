//! 卡面文案：把数据变成一行字。
//!
//! # 为什么这些函数不在 `components/card.rs` 里
//!
//! 它们原来住在 `impl Card` / `impl GearCard` 块里，长这样：
//!
//! ```ignore
//! impl Card {
//!     pub(crate) fn subtitle(&self) -> String { format!("{} · {} · {} 阶", ...) }
//! }
//! ```
//!
//! 这不是"数据的方法"，是"界面的文案"。判据很简单：**改一次排版要不要动数据层？**
//! 要，就说明它站错层了。`components/` 回答"这张牌是什么"，`ui/` 回答"怎么把它写出来"。
//!
//! 搬家之后，`Card` 变成纯数据（只有字段），而"副行怎么拼"集中在同一个文件里——
//! 下次要改文案，只需要看这一处，不会漏掉某个藏在数据层里的 `format!`。

use crate::components::card::{Card, GearCard};

/// 卡面副行：`儒 · 核心 · 5 阶`。
///
/// 中立卡不写角色位：`客 · 客卿 · 3 阶` 里"客"与"客卿"是同一个意思，
/// 并列只会让玩家以为漏看了某个字段。它真正需要说的是**它不在座次上**——
/// 那是它全部特殊规则的来源（不吃相克、不计羁绊、借势）。
pub(crate) fn card_subtitle(card: &Card) -> String {
    if card.is_neutral {
        return format!("{} · 不在石碣 · {} 阶", card.pantheon, card.rank);
    }
    if card.rank == 0 {
        return format!("{} · {}", card.pantheon, card.role);
    }
    format!("{} · {} · {} 阶", card.pantheon, card.role, card.rank)
}

/// 装备牌副行：`战士件 · 儒 · T1`。
pub(crate) fn gear_subtitle(gear: &GearCard) -> String {
    format!(
        "{}件 · {} · T{}",
        gear.target_proto.name(),
        gear.pantheon,
        gear.tier
    )
}
