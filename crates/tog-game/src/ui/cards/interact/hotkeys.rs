//! hotkeys —— 键盘：B 开关 / F 刷新 / A 买。

use crate::cards::*;

/// 快捷键：B 开关 / F 刷新 / A 买。只在 `Ready` 生效。
///
/// `wallet` 是 [`CardWallet`]：这里要改的四样（商店、手牌、体力、提示）
/// 加上要读的四样（牌池、配置、棋手、阵容）。收成一份不是"把字段换个地方写"——
/// 它让"一次按键能改什么"变成签名上的一句话，而不再靠数参数。
pub(crate) fn card_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    mut wallet: CardWallet,
    mut book: Query<&mut Node, With<PilotBookRoot>>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    // 三选一优先：面板挂着时，B/F/A 都先不响应。
    if crate::pilot::talent_locked(&wallet.pilot) {
        return;
    }
    if keys.just_pressed(KeyCode::KeyB) {
        toggle_shop(&mut wallet.shop, &mut wallet.toast);
        if wallet.shop.is_open() {
            close_talent_book(&mut book, "与商店互斥");
        }
        return;
    }
    if !wallet.shop.is_open() {
        return;
    }
    if keys.just_pressed(KeyCode::KeyF) {
        let ctx = reroll_ctx(
            &wallet.data.config,
            &wallet.shop,
            &wallet.roster,
            &wallet.pool.0,
            &wallet.pilot,
        );
        reroll(
            &mut wallet.shop,
            &wallet.pool.0,
            &mut wallet.stamina,
            &mut wallet.toast,
            &ctx,
        );
    }
    if keys.just_pressed(KeyCode::KeyA)
        && let Some(i) = wallet.shop.affordable(wallet.stamina.current)
    {
        buy(
            &mut wallet.shop,
            &mut wallet.hand,
            &mut wallet.stamina,
            &mut wallet.toast,
            i,
        );
    }
}
