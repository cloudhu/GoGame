//! 牌多宽、手牌怎么排、以及「给实体挂一张脸」这个入口。
//!
//! 手牌的宽度是可推算的：`hand_step(n, w)` 在牌少时按固定间距，
//! 牌多时压缩到 `HAND_MAX_SPAN` 以内——否则 9 张牌会顶出屏幕。
//! 这条算式只有一份，商店与手牌都调它。

use super::*;

/// 手牌卡宽与间距。
pub(crate) const HAND_CARD_W: f32 = 112.0;

pub(crate) const HAND_GAP: f32 = 8.0;

/// 手牌栏的最大跨度（像素）。
///
/// 760 是"两块侧面板之间的净宽"：左面板右缘 248、右面板左缘 1032，中间 784。
/// 写成 100% 会让手牌盖住侧面板——面板里是等级和战报，
/// 手牌遮住它们等于让玩家在"看牌"和"看队伍"之间二选一。
pub(crate) const HAND_MAX_SPAN: f32 = 760.0;

/// 每张卡前进多少像素。小于卡宽时即折叠（后一张压住前一张的右缘）。
///
/// 折叠不是"超过 N 张就折"——那个 N 会随窗口宽度失效。这里直接解：
/// 总宽超了就把间距压到"正好铺满 [`HAND_MAX_SPAN`]"，压到负值自然开始叠。
/// 于是 8 张时每张露 92px（约 82%），再多也不会溢出屏幕。
pub(crate) fn hand_step(n: usize, w: f32) -> f32 {
    if n <= 1 {
        return w + HAND_GAP;
    }
    let total = n as f32 * w + (n - 1) as f32 * HAND_GAP;
    if total <= HAND_MAX_SPAN {
        w + HAND_GAP
    } else {
        (HAND_MAX_SPAN - w) / (n - 1) as f32
    }
}

/// 把「这张牌是什么」与「拨它一下走哪条规则」一起挂成组件。
///
/// 四个 Face 互斥，这里按 `HandCard` 的变体分派。看起来只是把 enum
/// 拆成四个组件，但查询侧的差别是实质的：
/// "手里有几张英雄牌"从 `hand.cards().filter(|c| c.as_hero().is_some())`
/// 变成 `Query<&HeroFace, With<InHand>>`——筛选交给 archetype，不写 match。
///
/// # 这里是 `PlayKind` 唯一的写者
///
/// Face 与 [`PlayKind`] 必须同时插入：前者回答"它是什么"，后者回答
/// "拨它一下走哪条规则"。分两处写就迟早有一处漏掉，而漏掉的症状是
/// "这张牌点了没反应"——查起来要跨三个模块。
///
/// 一条 arm 就是一次登记：**加一种牌，只改这里**。点击、拖拽、自动局
/// 三条入口读的都是 `PlayKind`，它们一行都不用动。
pub(crate) fn attach_face(commands: &mut EntityCommands, card: &HandCard) {
    match card {
        HandCard::Hero(c) => {
            commands.insert((HeroFace(c.clone()), PlayKind::Deploy));
        }
        HandCard::Gear(g) => {
            commands.insert((GearFace(g.clone()), PlayKind::Equip));
        }
        HandCard::Effect(e) => {
            commands.insert((EffectFace(e.clone()), PlayKind::Use));
        }
        HandCard::Trick => {
            commands.insert((TrickFace, PlayKind::Open));
        }
    }
}

/// 货架卡宽。比手牌宽一点，但比例同源（见 [`CardMetrics`]）。
///
/// `pub(crate)`：占位框（`spawn_empty_slot`）要跟真卡一样宽，
/// 否则买走一格之后整排会重新排版——而"位置固定"正是占位框存在的理由。
pub(crate) const SHOP_CARD_W: f32 = 132.0;
