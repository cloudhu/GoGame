//! 一段里的位置与姿态怎么算。
//!
//! 全是纯函数：`dt` 与 `age` 是入参而不是 `Res<Time>`，于是“倒下必须恰好 90°”
//! “0.56 秒必须消失”这两条能被单测直接钉住——它们只在那半秒内可见，截图撞不上。
//!
//! 这里也是**位置的两个唯一来源**：`home_seat`（布阵表里的家）与 `death_pose`
//! （尸体该沉到哪里）。别处自己算位置，就会出现“收兵回错格”“尸体沉到棋盘外”
//! 这类只在某一帧可见的错。

use bevy::prelude::*;

use crate::resources::board::{BoardShape, Roster};
use tog_core::combat::Side;

/// 倒下速度（每秒插值比例）。
///
/// 7.0 是"0.15 秒倒下去"的手感：比一次出手（约 1 秒）短得多，
/// 但长到能看见过程——瞬间归位的话，玩家会分不清"倒下了"和"掉帧了"。
pub(crate) const DOWN_SPEED: f32 = 7.0;

/// 倒下阶段时长（秒）。到点才开始化掉。
pub(crate) const FALL_SECS: f32 = 0.22;

/// 化掉阶段时长（秒）。
pub(crate) const GONE_SECS: f32 = 0.34;

/// 化掉时下沉的深度（世界单位）。
///
/// 0.45 略小于一格（1.3）的三分之一：看得见"沉下去"，又不会穿过棋盘。
pub(crate) const SINK_DEPTH: f32 = 0.45;

/// 阵亡表现还没播完时，状态机必须让路。
///
/// # 判据为什么是 `Fallen` 而不是一个计时器
///
/// `DeadGod` 说"这具尸体有动画在播"，`Fallen` 说"它已经演完、退出了视野"。
/// 两者同时为真才是"动画播完"——这正是 `animate_deaths` 在 `gone` 之后
/// 那两步的终点（见 [`gone_step`]），所以不存在"计时器到点了但画面还没完"
/// 的第三种状态。
///
/// # 为什么必须有这道闸
///
/// 规则层的"这一波结束了"会把会话整个移除，于是 `phase_of` 立刻从
/// `Died` 翻回 `Prepare`。没有闸的话，一波在 0.56 秒内结束时，倒下动画
/// 会被"复活"截在半路——而当年正是为了绕开这件事，才把 `Fallen` 提前到
/// 阵亡那一帧（见 `Fallen` 的文档）。那道闸换回来的是**动画能播完**，
/// 代价只是"尸体多留在默认查询里 0.56 秒"，而 0.56 秒内没有任何系统
/// 会因为多看见一具尸体而算错——战斗判据全在规则层（`battle.units[].alive`）。
#[must_use]
pub(crate) fn holds_pose(dead: bool, fallen: bool) -> bool {
    dead && !fallen
}

/// 化完之后还要做什么：**先藏一帧，再退出业务查询**。
///
/// # 为什么不能一步做完
///
/// `Fallen` 是禁用组件，被禁用的实体连**可见性传播**都进不去——
/// `visibility_propagate_system` 的 `changed` 查询与 `visibility_query`
/// 都是默认过滤（对比 `propagate_transforms_for::<Allow<Fallen>>`，那条至少
/// 还有 `Allow` 可用，这里连参数都没有）。于是同帧"写 Hidden + 挂 Fallen"
/// 的结局是：Hidden 停在根节点上，三层子实体的 `InheritedVisibility`
/// 还是上一帧的 `true`，它们照旧画——只不过 `GlobalTransform` 也冻住了。
/// 症状和"尸体站着不动"是同一个病根：**禁用跑在了传播前面**。
///
/// 分成两步之后，中间那一帧的 PostUpdate 会把 `false` 铺满整棵子树，
/// 下一帧再禁用就只是"从所有业务查询里消失"，不再承担"让人看不见"这件事。
///
/// # 为什么用 `Visibility` 而不是再插一个标记组件
///
/// `Hidden` 本身就是"已经藏过了"的证据，多插一个组件就多一处可能不同步的状态。
#[must_use]
pub(crate) fn gone_step(hidden: bool, fallen: bool) -> GoneStep {
    match (hidden, fallen) {
        (_, true) => GoneStep::Done,
        (true, false) => GoneStep::Disable,
        (false, false) => GoneStep::Hide,
    }
}

/// [`gone_step`] 的三种落点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoneStep {
    /// 这一帧只写 `Visibility::Hidden`，留给传播系统一帧。
    Hide,
    /// 已经藏过一帧，可以挂 `Fallen` 退出所有业务查询了。
    Disable,
    /// 已经禁用，什么都不用做。
    Done,
}

/// 把模型放倒或扶正。用 `slerp` 而不是按欧拉角插值：后者在 ±π 附近会绕一圈，
/// 模型原地转一整圈才站起，看起来像卡住了。
///
/// `dt` 而不是 `&Time`：把"过了多久"变成入参，这条动画就能脱开 Bevy 单测——
/// 而"倒下必须恰好 90°"是一个可以直接断言的事实，不该只能靠截图认。
pub(crate) fn tilt(t: &mut Transform, down: bool, dt: f32) {
    let target = if down {
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
    } else {
        Quat::IDENTITY
    };
    let step = (dt * DOWN_SPEED).clamp(0.0, 1.0);
    t.rotation = t.rotation.slerp(target, step);
}

/// 阵亡表现第 `age` 秒的姿态：`(位置, 缩放, 是否已消失)`。
///
/// 抽成纯函数是为了让"到点必须消失"能被直接断言。这条动画只活
/// `FALL_SECS + GONE_SECS`（0.56 秒），截图撞不到，而"死了不消失"、
/// "尸体沉到棋盘外"这两个症状都只在实机上半秒内可见。
///
/// `base` 是倒下瞬间的位置与缩放。**不读 `Transform` 的当前值**：
/// 每帧按当前值再插一次会逐帧累积，最后模型沉到棋盘外面去。
#[must_use]
pub(crate) fn death_pose(age: f32, base: Vec3, base_scale: f32) -> (Vec3, Vec3, bool) {
    if age <= FALL_SECS {
        return (base, Vec3::splat(base_scale), false);
    }
    let p = ((age - FALL_SECS) / GONE_SECS).clamp(0.0, 1.0);
    (
        base - Vec3::Y * (SINK_DEPTH * p),
        Vec3::splat(base_scale * (1.0 - p)),
        p >= 1.0,
    )
}

/// 一尊神在布阵表里的家。**收兵与复活时唯一的位置来源**。
///
/// 不读战斗单位的位置：规则层允许它为了够不着目标往前推，那是这一场的事；
/// 布阵表里的 `row/col` 才是玩家亲手摆出来的阵型，跨回合不该被战斗改写。
#[must_use]
pub(crate) fn home_seat(roster: &Roster, shape: &BoardShape, id: u32) -> Option<Vec3> {
    let god = roster.find(id).and_then(|i| roster.gods().get(i))?;
    Some(shape.seat(Side::Player, god.row, god.col))
}

/// 神祇的显示名。查不到就报编号。
///
/// 日志里宁可见一个 `#7`，也不要因为少一个名字而整行不打印——
/// "阵亡/复活"这两行是这一轮唯一的验收面。
pub(crate) fn god_name(roster: &Roster, id: u32) -> String {
    roster
        .find(id)
        .and_then(|i| roster.gods().get(i))
        .map_or_else(|| format!("#{id}"), |g| g.name.clone())
}
