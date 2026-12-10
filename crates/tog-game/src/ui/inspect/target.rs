//! 什么能被指着看。
//!
//! [`Target`] 是**数据的来路**（手牌槽 / 货架槽 / 阵容 id / 天赋 id / 装备 + 穿戴者），
//! 不是"要显示什么"。文案由 `text` 目录去查表，所以加一类可检查物只动这两个地方。
//!
//! [`attach`] 是给实体挂上可检查身份的唯一入口：它同时挂 [`Inspectable`]
//! 与两个观察者——挂上去那一步就决定了"指着它会发生什么"。

use bevy::prelude::*;

use super::*;

// ── 目标 ────────────────────────────────────────────────────────────────

/// 检查面板当前看的是什么。
///
/// 用枚举而不是"字符串 + 类型标记"：四类目标的数据来源完全不同
/// （手牌槽 / 货架槽 / 阵容 id / 天赋 id），字符串反查会让"这张牌已经打出去
/// 了"变成空面板而不是明确的一句提示。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Target {
    /// 手牌第 n 格。
    Hand(usize),
    /// 货架第 n 格。
    Offer(usize),
    /// 上阵英雄（按 id，不是下标——布阵会改下标）。
    God(u32),
    /// 某尊上阵英雄身上的第 `gear` 件装备。
    ///
    /// # 为什么是"装备下标 + 英雄 id"两个字段
    ///
    /// 同名装备可叠三份，而且**同一件可能同时穿在三个人身上**
    ///（`GearEntry::wearers` 是列表，见 `gear.rs` 的说明）。
    /// 只说"这件装备"根本回答不了"谁的这件"——面板要写的穿戴者、
    /// 库存剩几份、能不能卸，全都取决于这两者一起。
    Gear { gear: usize, god: u32 },
    /// 敌方英雄（按战斗单位 id）。整备期的敌情情报。
    Enemy(u32),
    /// 待选天赋第 n 项。
    Talent(usize),
}

/// 可检查实体的标记。observer 挂在实体上，靠这个组件回答"我是谁"。
///
/// 不直接给每种卡片建一个组件：四类目标共用一套 observer，
/// 而 `Target` 已经把身份编码进去了。多一个组件就多一处
/// "建 UI 时忘了插"的静默失败。
#[derive(Component)]
pub(crate) struct Inspectable(pub(crate) Target);

// ── observer ────────────────────────────────────────────────────────────

/// 给一张可检查的实体挂全套 observer。
///
/// 手牌 / 货架 / 单位牌 / 天赋行都走这一个入口——四处各写一遍的话，
/// "手牌能悬停、单位牌不能"这种漏挂不会报错，只会让玩家以为功能没做。
pub(crate) fn attach(commands: &mut EntityCommands, target: Target) {
    commands
        .insert(Inspectable(target))
        .observe(hover_in)
        .observe(hover_out)
        .observe(pin_click);
}
