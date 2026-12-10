//! 神像的“一生”：站着 → 行军 → 倒下 → 化掉 → 隐藏 → 下一波原位重生。
//!
//! # 五个文件各管一段
//!
//! | 文件 | 管什么 | 一句话判据 |
//! |---|---|---|
//! | `phase` | 这一帧它**该**属于哪一段 | 只读规则层与名单，不碰 `Transform` |
//! | `pose` | 一段里的**位置与姿态**怎么算 | 纯函数，`dt` 是入参，脱开 Bevy 可单测 |
//! | `sync` | 把“该是哪一段”写成组件 | 唯一的 `insert/remove` 状态点 |
//! | `march` | 朝一个点匀速走（去程与回位） | 只有它写 `March` 与 `MARCH_SPEED` |
//! | `fall` | 尸体这一段演到哪儿、演完挂 `Fallen` | 只有它写 `DeadGod` |
//!
//! # 为什么按“一段”切，而不是按“读 / 写”切
//!
//! 这五件事的寿命完全不同：`phase` 每帧都算但只在变的时候有动作；`pose` 是纯算术，
//! 最该被单测钉住；`fall` 只活 0.56 秒。混在一个文件里时，改“化掉多久”要读
//! 175 行的 `animate_deaths`，而它前后夹着行军与状态对齐——那两段跟“多久”无关。
//!
//! # 顺序是声明出来的
//!
//! 注册顺序即执行顺序：先对齐状态，再行军，最后播倒下/复活。
//! 反过来的话，一帧内刚死的人会先被 `march` 推一步再躺下。

mod fall;
mod march;
mod phase;
mod pose;
mod sync;

pub(crate) use fall::*;
pub(crate) use march::*;
pub(crate) use phase::*;
pub(crate) use pose::*;
pub(crate) use sync::*;

#[cfg(test)]
mod tests;

use bevy::prelude::*;

use crate::state::AppState;

/// 生命周期插件。
///
/// 注册顺序即执行顺序：先把状态对齐，再行军，最后播倒下/复活。
/// 反过来的话，一帧内刚死的人会先被 `march` 推一步再躺下。
pub struct LifecyclePlugin;

impl Plugin for LifecyclePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (sync_god_lifecycle, march, animate_deaths).chain())
            .add_systems(OnExit(AppState::Battle), march_home);
    }
}
