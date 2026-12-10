//! 这一帧它该属于哪一段。
//!
//! 判据全是**规则层**（`BattleSession` 的存活位）与**名单**（在不在 `Roster` 里），
//! 不读 `Transform`、不读组件——所以它是纯函数，可以被直接断言。
//!
//! `GodPhase` 与实体上挂的那三个标记组件是**两件事**：前者是“算出来的应当”，
//! 后者是“世界里此刻的事实”。`sync` 负责把前者写成后者，本文件不写世界。

use crate::resources::board::Roster;
use crate::state::BattleSession;

/// 角色在表现层的三种状态。
///
/// 组件是真相，这个枚举只用于**日志与测试**：把三个 `Option<&…>` 折成
/// 一个可比较的值，断言才写得出来。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GodPhase {
    /// 整备：可布阵、可查看。
    Prepare,
    /// 战斗：可出手、可被击。
    War,
    /// 本波阵亡：不出手、不被选靶。
    Died,
}

impl GodPhase {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Prepare => "整备",
            Self::War => "战斗",
            Self::Died => "阵亡",
        }
    }
}

/// 规则层判据 → 表现层状态。纯函数，可脱开 Bevy 单测。
///
/// # 三种输入各自的含义
///
/// - 没有 `BattleSession`：还没开打（或已收兵），一律整备；
/// - 有会话但查不到这一尊：**算战斗中**。查不到只可能是装配映射缺失，
///   把它当"死了"会让一尊活人躺下，当"整备"会让它不倒下却也不出手；
/// - 查到且 `alive == false`：阵亡。
#[must_use]
pub(crate) fn phase_of(session: Option<&BattleSession>, roster: &Roster, id: u32) -> GodPhase {
    let Some(session) = session else {
        return phase_from(false, None);
    };
    let alive = roster
        .find(id)
        .and_then(|i| session.player_ids.get(i).copied())
        .and_then(|uid| session.battle.units.iter().find(|u| u.id == uid))
        .map(|u| u.alive);
    phase_from(true, alive)
}

/// 判据的三值折叠：会话在不在 × 单位活没活。
///
/// 单独抽出来是为了让三个分支都能被单测覆盖——`BattleSession` 有私有字段，
/// 在测试里造一个完整的会话要跨模块改可见性，而这段逻辑本来就不需要它。
#[must_use]
pub(crate) fn phase_from(session_present: bool, alive: Option<bool>) -> GodPhase {
    if !session_present {
        return GodPhase::Prepare;
    }
    match alive {
        Some(false) => GodPhase::Died,
        // 查不到这一尊算战斗中：映射缺失不该让一个活人躺下。
        Some(true) | None => GodPhase::War,
    }
}
