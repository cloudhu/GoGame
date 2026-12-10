//! 谁被悬停、谁被钉住。
//!
//! “钉住”（点击固定）优先于“悬停”，这条规则只在 [`Inspector::shown`] 里写一次。
//! 悬停不覆盖钉住也不是排版偏好：玩家读面板时手会经过别的卡，
//! 那时面板跳走等于“读了半行字就被打断”。

use bevy::prelude::*;

use super::*;

use crate::state::AppState;

/// 检查面板的显示状态。
#[derive(Resource, Default)]
pub(crate) struct Inspector {
    /// 当前指针悬停的目标。`None` = 不在任何可检查物上。
    hover: Option<Target>,
    /// 被钉住的目标。点第二下同一个解除。
    pinned: Option<Target>,
}

impl Inspector {
    /// 当前应当展示的目标：钉住优先。
    pub(crate) fn shown(&self) -> Option<Target> {
        self.pinned.or(self.hover)
    }

    /// 悬停进入。钉住时不覆盖——玩家读面板时手会经过别的卡，
    /// 那时面板跳走等于"读了半行字就被打断"。
    pub(crate) fn enter(&mut self, target: Target) {
        if self.pinned.is_none() {
            self.hover = Some(target);
        }
    }

    /// 悬停离开。钉住不受影响。
    pub(crate) fn leave(&mut self, target: Target) {
        if self.hover == Some(target) {
            self.hover = None;
        }
    }

    /// 单击：同一目标再点一次取消钉住；不同目标改钉新目标。
    ///
    /// `pub(crate)` 是因为"点棋盘上的英雄"与"点头顶牌"必须走同一条路：
    /// 两条各自写一遍的话，面板导通/收起的时机迟早分叉。
    pub(crate) fn toggle(&mut self, target: Target) {
        if self.pinned == Some(target) {
            // 第二次点同一目标 = 收起。连 hover 一起清：
            // 指针还停在卡上，但玩家已经明确表示"不想看了"。
            self.pinned = None;
            self.hover = None;
        } else {
            self.pinned = Some(target);
            self.hover = Some(target);
        }
    }

    /// 面板是否被钉住（标题上打标记用）。
    pub(crate) fn is_pinned(&self) -> bool {
        self.pinned.is_some()
    }

    /// 当前钉住的目标。出售快捷键读它来决定卖谁——
    /// 玩家点头顶牌钉住的是同一份数据，不会出现"面板显示 A、S 卖掉 B"。
    pub(crate) fn selected_target(&self) -> Option<Target> {
        self.pinned
    }

    /// 把面板钉到某个目标（`None` = 收起）。
    ///
    /// 用于**程序触发**的视线转移：卸下装备后玩家想看的还是这尊的剩余装备，
    /// 转移到另一尊身上后想看的是接收方。
    ///
    /// 不复用 [`Self::toggle`]：那是"再点一次取消"的开关语义，
    /// 用在程序里会让"对同一个目标连续操作两次"的第二次意外收起面板。
    pub(crate) fn pin_to(&mut self, target: Option<Target>) {
        self.pinned = target;
        self.hover = target;
    }

    /// 目标离场后清空钉住，避免面板停在一尊"已经不在场上"的英雄上。
    pub(crate) fn clear_target(&mut self) {
        self.pinned = None;
        self.hover = None;
    }
}

pub(crate) fn hover_in(
    event: On<PointerOver>,
    marks: Query<&Inspectable>,
    mut insp: ResMut<Inspector>,
) {
    let Ok(mark) = marks.get(event.entity) else {
        return;
    };
    insp.enter(mark.0);
}

pub(crate) fn hover_out(
    event: On<PointerOut>,
    marks: Query<&Inspectable>,
    mut insp: ResMut<Inspector>,
) {
    let Ok(mark) = marks.get(event.entity) else {
        return;
    };
    insp.leave(mark.0);
}

pub(crate) fn pin_click(
    event: On<PointerClick>,
    marks: Query<&Inspectable>,
    state: Res<State<AppState>>,
    mut insp: ResMut<Inspector>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    let Ok(mark) = marks.get(event.entity) else {
        return;
    };
    insp.toggle(mark.0);
}

/// 换局时清空一切。Session 变化在 `restart_run` / `settle_battle` 都会发生；
/// 战报阶段清掉钉住是好的（战斗结束该回到整备视角）。
pub(crate) fn clear_on_restart(mut insp: ResMut<Inspector>) {
    insp.hover = None;
    insp.pinned = None;
}
