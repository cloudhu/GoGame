//! 「开战」按钮按下之后。
//!
//! HUD 上唯一会改状态的东西。它不写任何文本：切到 `Battle` 之后，
//! `refresh` 下一帧自然会看到新的阶段，缓存一比就重画。

use super::*;

/// 点「开战」：与空格走同一条状态切换。
///
/// 空阵容在这里就挡掉，而不是让它进 `begin_battle` 再被推回来——
/// 那条路会先切状态、再切回来，画面上是一帧战斗背景的闪烁，
/// 玩家读到的却是"我点了开战，然后什么都没发生"。
pub(crate) fn click_battle(
    _: On<PointerClick>,
    state: Res<State<AppState>>,
    roster: Res<Roster>,
    mut toast: ResMut<crate::cards::Toast>,
    mut next: ResMut<NextState<AppState>>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    if roster.gods().is_empty() {
        toast.warn("先把手里的人打到场上：点手牌，再点己方格");
        return;
    }
    next.set(AppState::Battle);
}
