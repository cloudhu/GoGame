//! 战报 → 视觉事件。
//!
//! 规则层说的是「谁对谁造成了多少伤害」，人眼要看的是「谁打谁、多重、为什么疼」。
//! 两个词表不一样，翻译只在这一处发生：`VisualEvent` 是**表现层自己的类型**，
//! 它不带任何规则语义（没有 HP、没有射程、没有 ATB），所以表现层改一次
//! 飘字口径不必碰 `tog_core`，反之亦然。

use bevy::prelude::*;
use tog_core::combat::{BattleEvent, Side};

use super::VfxState;
use crate::state::BattleSession;

/// 一条可播放的视觉事件。规则层不认识它，只由战报翻译而来。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum VisualEvent {
    Hit {
        attacker: u32,
        target: u32,
        damage: f32,
        crit: bool,
        crushed: bool,
    },
    Death {
        unit: u32,
        side: Side,
    },
    /// 朝目标推进一步。位置是规则层给的，这里只负责把模型挪过去。
    Advance {
        unit: u32,
        from: i16,
        to: i16,
    },
    /// 词条连携：谁的词条亮了、加了多少。
    ///
    /// 做成一枚小飘字而不是光球：连携是"属性层面的变化"，
    /// 用打击感的表现（球 + 粒子）会把它读成一次伤害。
    Synergy {
        unit: u32,
        tag: tog_core::Tag,
        pct: f32,
    },
    /// 一次元素附着或反应。
    ///
    /// # 为什么它要单独成一条视觉事件
    ///
    /// 反应发生在**伤害结算之内**（蒸发折算进主伤害）或**紧随其后**
    /// （爆发补一段）。若只靠 `Hit` 播，玩家看到的是"伤害数字变大了"，
    /// 而说不出"为什么变大"——那正是元素反应这条机制最该被读懂的地方。
    Reaction {
        attacker: u32,
        target: u32,
        kind: tog_core::combat::ReactionKind,
        element: tog_core::Element,
        amount: f32,
    },
}

/// 从新增战报里抽视觉事件。`cursor` 是已经消费到的下标，只前进不回退。
///
/// 纯函数，单测可以直接喂一段战报验证「不重放、不漏放」。
#[must_use]
pub(crate) fn drain_events(log: &[BattleEvent], cursor: &mut usize) -> Vec<VisualEvent> {
    let start = (*cursor).min(log.len());
    let mut out = Vec::new();
    for event in &log[start..] {
        match *event {
            BattleEvent::Attack {
                attacker,
                target,
                damage,
                crit,
                crushed,
                ..
            } => out.push(VisualEvent::Hit {
                attacker,
                target,
                damage,
                crit,
                crushed,
            }),
            BattleEvent::Death { unit, side, .. } => out.push(VisualEvent::Death { unit, side }),
            BattleEvent::Advance { unit, from, to, .. } => {
                out.push(VisualEvent::Advance { unit, from, to })
            }
            BattleEvent::Synergy { unit, tag, pct, .. } => {
                out.push(VisualEvent::Synergy { unit, tag, pct })
            }
            BattleEvent::Reaction {
                attacker,
                target,
                kind,
                element,
                amount,
                ..
            } => out.push(VisualEvent::Reaction {
                attacker,
                target,
                kind,
                element,
                amount,
            }),
            BattleEvent::Timeout { .. } => {}
        }
    }
    *cursor = log.len();
    out
}

/// 把上一帧以来新增的战报搬进待播队列。翻译与排队是同一步的两面，
/// 所以它们同在这一个系统里——中间不落任何持久状态。
pub(crate) fn collect_events(session: Option<Res<BattleSession>>, mut vfx: ResMut<VfxState>) {
    let Some(session) = session else { return };
    let events = drain_events(&session.battle.log, &mut vfx.cursor);
    vfx.pending.extend(events);
}
