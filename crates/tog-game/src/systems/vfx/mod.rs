//! 战斗视觉特效：把规则层的 `BattleEvent` 翻译成看得见的打击感。
//!
//! # 为什么要有事件层
//!
//! `tog_core::combat` 一帧可以打好几次（ATB 满了就出手），而人眼一次只跟得上
//! 一个飘字。直接每事件生成特效会得到一团糊在网点上的数字。这里把战报当
//! **事件源**，按固定节拍投放：逻辑照旧确定性推进，表现慢慢播。
//!
//! # 坐标口径
//!
//! 飘字走 UI 层，用与 `unit_plate` 同一个 `world_to_viewport` 投影；
//! 动作 / 粒子 / 消散走 3D。二者不互相抄坐标——各用各的原生坐标系。
//!
//! # 尺寸与配色的两个硬约束
//!
//! 1. **光球必须小于被指示的单位**。它是"打中这里"，不是主角。
//!    膨胀以 `Flash::base` 为基准（不是从 1.0 起算），否则 spawn 传的缩放是死参数。
//! 2. **颜色编码归属，字形编码轻重**。飘字、光球、粒子都读 `units.tint(attacker)`，
//!    玩家按上阵槽位取色、敌人统一赤红——这样才能回答"这一下是谁打的"。
//!
//! # 为什么不改共享材质做闪白
//!
//! 敌方躯干材质是所有敌人共用的一个 handle。改它的自发光会让**全场**
//! 敌人一起闪。受击反馈因此用独立的半透明闪光球，不碰共享资源。
//!
//! # 文件分工
//!
//! ```text
//! event      战报 → VisualEvent（表现层自己的词表）
//! timing     多快播、播到哪了（节拍 + VfxState）
//! units      单位 id → 实体 / 配色 / 五行 / 弹道（查表，不画东西）
//! palette    颜色：谁打的（槽位色 / 敌方色 / 提亮）
//! grain      五行形态：什么属性（形状 / 重力 / 寿命 / 尺寸）
//! label      数字怎么写（飘字文本 + 字号）
//! ballistic  远程弹道的轨迹数学（纯函数）
//! play/      一条事件 → 一堆实体（节拍闸 + 一次 switch，每类事件一个文件）
//! fx/        一种特效的完整寿命（组件 + spawn + tick 三件套）
//! ```
//!
//! 依赖方向是单向的：`play/` 读得到 `fx/`、`palette`、`grain`、`ballistic`、
//! `units`；反过来一个都不成立。`fx/` 只读 `timing::hold` 与它用到的配色常量。

mod ballistic;
mod event;
mod fx;
mod grain;
mod label;
mod palette;
mod play;
mod timing;
mod units;

#[cfg(test)]
mod tests;

pub(crate) use ballistic::*;
pub(crate) use event::*;
pub(crate) use fx::*;
pub(crate) use grain::*;
pub(crate) use label::*;
pub(crate) use palette::*;
pub(crate) use play::*;
pub(crate) use timing::*;
pub(crate) use units::*;

use bevy::prelude::*;

use crate::state::AppState;

pub(crate) struct VfxPlugin;

impl Plugin for VfxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VfxState>()
            .add_systems(Startup, setup_layer)
            .add_systems(OnEnter(AppState::Battle), reset_vfx)
            .add_systems(
                Update,
                (
                    collect_events,
                    play_events,
                    tick_float_texts,
                    tick_lunges,
                    tick_projectiles,
                    tick_trail_dots,
                    tick_flashes,
                    tick_sparks,
                    tick_dissolves,
                    tick_shake,
                )
                    .chain(),
            );
    }
}
