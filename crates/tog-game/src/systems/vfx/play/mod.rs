//! 一条视觉事件 → 一堆实体。
//!
//! # 为什么节拍和分派在同一个系统里
//!
//! 「每 0.07 秒只能播一条」是**全局**约束：一场混战里六个人同时出手，
//! 逻辑层一帧能给十条战报，人眼只读得进一条。若把五类事件各写一个独立
//! 消费者（像 `ui/cards` 的三种牌那样），节拍就得复制五份，而"谁先播"
//! 会变成系统调度顺序的副作用——那是不该交给调度器决定的事。
//!
//! 所以分工是：**节拍是一道闸，分派是闸后的一次 switch**。闸只有一个，
//! `match` 只有一个（`dispatch`），每个分支各自成文件——要改"命中怎么表现"
//! 只打开 `hit.rs`，不必读别人的规则。
//!
//! # 为什么五条消息不如一个 switch
//!
//! 卡牌域拆成三条消息是对的：那里**输入形状不同**（拨一下 / 拖到某个格子），
//! 分派依据是实体上的组件。这里恰恰相反——所有事件都从同一个队列里按同一个
//! 节拍取出，分派依据只是数据本身。再包一层消息只会把"只能播一条"这件事
//! 散到五个系统里，而那正是这个模块存在的理由。

mod advance;
mod death;
mod hit;
mod reaction;
mod synergy;

/// 这条判据只有测试需要从外面看见（`death::play` 自己是用模块内路径调它）。
/// 判据本身写得像"画面喜好"，所以在 `tests.rs` 里被钉死；不 `pub` 是因为
/// 放开会让"谁该消散"多出一个外部写者。
#[cfg(test)]
pub(crate) use death::disposes_on_death;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::{MAX_PER_FRAME, PLAY_GAP, Units, VfxLayer, VfxState, VisualEvent};
use crate::resources::board::BoardShape;
use crate::sfx::SfxQueue;

/// 画出一件事所需的全部材料。
///
/// # 为什么聚成一个包
///
/// 这些资源在一条事件的播放里本来就要串行地轮着用（先 spawn 飘字、
/// 再 spawn 光球、再 push 音效），聚起来不会让任何两个系统从并行变串行；
/// 而散着传会让每个 `play_*` 都挂七八个参数——参数表一长，
/// 「这一臂到底用了什么」就没人读了。
#[derive(SystemParam)]
pub(crate) struct Canvas<'w, 's> {
    commands: Commands<'w, 's>,
    vfx: ResMut<'w, VfxState>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    transforms: Query<'w, 's, &'static Transform>,
    layers: Query<'w, 's, Entity, With<VfxLayer>>,
    units: Units<'w, 's>,
    shape: Res<'w, BoardShape>,
    sfx: ResMut<'w, SfxQueue>,
}

impl Canvas<'_, '_> {
    /// 飘字层。还没建好时返回 `None`——启动首帧的次序不保证。
    fn layer(&self) -> Option<Entity> {
        self.layers.single().ok()
    }
}

/// 节拍闸：每 `PLAY_GAP` 秒放行一条，一帧最多 `MAX_PER_FRAME` 条。
pub(crate) fn play_events(time: Res<Time>, mut canvas: Canvas) {
    canvas.vfx.acc += time.delta_secs();
    if canvas.layer().is_none() {
        return;
    }
    let mut count = 0;
    while canvas.vfx.acc >= PLAY_GAP && count < MAX_PER_FRAME {
        let Some(event) = canvas.vfx.pending.pop_front() else {
            break;
        };
        canvas.vfx.acc -= PLAY_GAP;
        count += 1;
        dispatch(event, &mut canvas);
    }
}

/// 闸后的那一次 switch。每个分支都在自己的文件里。
fn dispatch(event: VisualEvent, canvas: &mut Canvas) {
    match event {
        VisualEvent::Hit {
            attacker,
            target,
            damage,
            crit,
            crushed,
        } => hit::play(attacker, target, damage, crit, crushed, canvas),
        VisualEvent::Death { unit, side } => death::play(unit, side, canvas),
        VisualEvent::Synergy { unit, tag, pct } => synergy::play(unit, tag, pct, canvas),
        VisualEvent::Reaction {
            attacker,
            target,
            kind,
            element,
            amount,
        } => reaction::play(attacker, target, kind, element, amount, canvas),
        // `from` 只是给规则层对账用的，表现层不需要它。
        VisualEvent::Advance { unit, to, .. } => advance::play(unit, to, canvas),
    }
}
