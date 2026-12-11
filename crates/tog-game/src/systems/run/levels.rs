//! 把全队等级写回每尊神。
//!
//! # 为什么等级是派生量
//!
//! 一局里，一尊神的等级 = **全队等级（香火折算）+ 同名卡转化来的额外等级**。
//! 它不独立存储，而是每次结算后重算——否则"香火涨了但神没涨"和
//! "手改了等级但香火没动"这两种不一致会同时存在，而账面上都说得通。

use bevy::prelude::*;
use tog_core::rules::Rules;

use super::session::Session;
use crate::board::Roster;
use crate::data::GameData;

/// 把全队等级同步到"香火等级 + 同名卡加成"。
///
/// 挂在 `OnExit(Reward)`：结算完成后、下一次整备开始前。
/// 这个时机是刻意的——玩家在整备阶段看到的等级、与下一场战斗实际用的等级，
/// 必须是同一个数。写在 `OnEnter(Ready)` 也行，但那会让"刚打完那一帧"的 HUD
/// 显示旧等级，而玩家正是在那一刻看战报。
pub(crate) fn sync_levels(
    data: Res<GameData>,
    session: Option<Res<Session>>,
    mut roster: ResMut<Roster>,
) {
    let Some(session) = session else {
        return;
    };
    apply_levels(&mut roster, &session, &data.rules);
}

/// 把 `Session` 的等级写进阵容。重开一局时也走这一条。
///
/// **`TOG_DEMO_LEVELS` 生效时它什么都不做**。那个开关的用途是"把每尊神依次
/// 摆到各质变档位，一张截图对比全部档位"——一局的等级会把它整片覆盖掉，
/// 剩下六尊同级的神，那张截图就白拍了。
pub fn apply_levels(roster: &mut Roster, session: &Session, rules: &Rules) {
    if std::env::var("TOG_DEMO_LEVELS").is_ok() {
        return;
    }
    // 香火加成是全队普涨的那一份；个人等级（阶位 + 合成）才是玩家挣来的。
    // 两者分开相加，合成的 24 级才不会被"新买的也白拿 19 级"稀释掉。
    let faith = session.run.level();
    // 第三条线：倒转链攒下的等级。它与前两条分开，理由见 `Session::reversal_levels`。
    let reversal = session.reversal_levels;
    let max = rules.level.range().max;
    // 先把账本读成一张"该写成什么"的清单，再一次性写回：这样账本与英雄
    // 不会在循环中途互相看见对方的半截状态，也就不必靠借用检查器来提醒。
    let plan: Vec<(u32, u8, bool, u16)> = roster
        .gods()
        .iter()
        .map(|god| {
            // 镜像同步：账本是唯一真相，`GodEntry` 上的三个字段只是给它做缓存，
            // 让战斗组装与单位牌不必每次反查哈希表。
            let state = roster.state_of(god);
            let own = tog_core::personal_level(
                god.rank,
                state.merges(),
                session.rank_levels,
                session.merge_levels,
            );
            (
                god.id,
                state.merges(),
                state.awake,
                faith.saturating_add(own).saturating_add(reversal).min(max),
            )
        })
        .collect();
    for (id, merges, awake, level) in plan {
        roster.mirror_merge(id, merges, awake, level);
    }
}
