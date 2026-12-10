//! 尸体这一段：掐掉动作 → 播倒下与化掉 → 演完退出视野 → 下一波原位重生。
//!
//! 只在 `FALL_SECS + GONE_SECS`（0.56 秒）内活着。它写两个东西：`DeadGod`（演进到哪）
//! 与 `Fallen`（演完才挂的禁用组件）。**`Fallen` 的时机只能由这里决定**——
//! 早挂一秒，`Transform` / `Visibility` 的传播会跳过它，三层子实体冻在原地继续画，
//! 实机症状是“我方阵亡没有死亡动画”。

use bevy::prelude::*;

use super::*;

use crate::components::god::{DeadGod, DiedState, Fallen, GodRoot, March};
use crate::data::GameData;
use crate::resources::board::{BoardShape, Roster};
use crate::state::BattleSession;

/// 阵亡 → 化掉 → 下一波原位重生。
///
/// # 为什么表现层要单独做这件事
///
/// 规则层每波都从 `Roster` 重建单位（等级、觉醒、装备、词条全部保留），
/// 所以"死亡"在数据上只属于一场战斗——下一波就是满血重生。
/// 但如果画面上什么都不发生，玩家读到的信息是"我的人明明还站着，
/// 却打不出伤害"，那会被归因成数值 bug，而不是"这一波打输了"。
/// **倒下 + 消失 + 复活是这个机制唯一的可观测面**。
///
/// # 死亡瞬间先掐掉动作
///
/// `March`（开战行军）与 `Lunge`（出手前冲）都会每帧直接写 `Transform`。
/// 不掐的话，一个死在半路上的单位会继续朝对面走——画面上就是
/// "尸体还在往前冲"，玩家会以为死亡判定没生效。规则层早在
/// `Battle::step` 里把死者从选靶与出手里剔掉了（`alive` 过滤），
/// 所以这里要做的只是**让表现跟上规则**。
///
/// # 为什么不改缩放以外的任何东西
/// `apply_level_visuals` 按 `roster.is_changed()` 管缩放（等级越高越大）。
/// 这里只在化掉阶段动 `scale`，复活时按等级重算一次再交还给它——
/// 两个系统同时改同一个字段，症状是"人一会儿大一会儿小"。
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn animate_deaths(
    session: Option<Res<BattleSession>>,
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    data: Res<GameData>,
    time: Res<Time>,
    mut commands: Commands,
    mut gods: Query<
        (
            Entity,
            &GodRoot,
            &mut Transform,
            &mut Visibility,
            Option<&DiedState>,
            Option<&mut DeadGod>,
            // 只为了"演完之后不再每帧重复插一次"。
            Option<&Fallen>,
        ),
        (
            Without<crate::components::enemy::EnemyMarker>,
            // `Fallen` 是禁用组件，默认查询会跳过挂了它的实体。
            // 本系统是**唯一**该看见"已退出战场"角色的系统——它负责演完死亡、
            // 以及下一波把角色扶起来。不加这一条，阵亡瞬间就看不见了，
            // 动画卡在第一帧，复活也不会发生。
            Allow<Fallen>,
        ),
    >,
    mut enemies: Query<
        (&crate::components::enemy::EnemyMarker, &mut Transform),
        (Without<GodRoot>, Without<DeadGod>),
    >,
) {
    let dt = time.delta_secs();
    let max_level = f32::from(data.rules.level.range().max).max(1.0);

    for (entity, root, mut t, mut vis, died, dead, fallen) in &mut gods {
        if died.is_some() {
            let (age, base, base_scale) = match dead {
                Some(mut d) => {
                    d.age += dt;
                    (d.age, d.base, d.base_scale)
                }
                None => {
                    // 第一次发现阵亡：掐掉行军与前冲，从当前站姿开始倒。
                    // `base` 记的是**这一刻**的位置——之后所有插值都以它为锚。
                    crate::vfx::cancel_motion(&mut commands, entity);
                    commands.entity(entity).remove::<March>();
                    let base = t.translation;
                    let base_scale = t.scale.x;
                    commands.entity(entity).insert(DeadGod {
                        age: 0.0,
                        base,
                        base_scale,
                    });
                    // 这一行是**验收面**：倒下的动画只有 0.5 秒，截图撞不到，
                    // 而"死了还站着"正是这一轮用户报的症状。日志能 grep。
                    println!(
                        "▶ 阵亡：{} 倒下 · {:.2}s 后消失 · 下一波原位复活",
                        god_name(&roster, root.id),
                        FALL_SECS + GONE_SECS
                    );
                    (0.0, base, base_scale)
                }
            };

            // ① 倒下：`tilt` 自己收敛到 90°，不需要按进度手算角度。
            tilt(&mut t, true, dt);

            // ② 化掉：缩小 + 下沉。姿态由 `death_pose` 这个纯函数给出，
            //    以 `base` 为锚而不是读当前值——否则每帧再乘一次 (1-p)，
            //    模型会指数级塌陷，最后一帧直接从棋盘上"弹"没。
            let (at, scale, gone) = death_pose(age, base, base_scale);
            t.translation = at;
            t.scale = scale;
            if gone {
                // 化完了：藏起来，并**在这一帧**才挂 `Fallen`。
                //
                // # 为什么 `Fallen` 必须等到这里（2026-12-09 用户报的 bug）
                //
                // `Fallen` 是禁用组件，而禁用不只挡查询：`TransformSystems::Propagate`
                // 与可见性传播用的也是默认查询，被禁用的根实体连同整棵子树
                // **一起被跳过**。于是三层子实体（冠/身/底）保留着最后一份
                // `GlobalTransform`，继续按原样画在棋盘上——英雄既不倒下、
                // 也不消失，只是站着不动。而 `animate_deaths` 明明每帧都在写
                // `Transform`，日志也照打"倒下"，只有画面是死的。
                //
                // 所以时序只能是：**先演完，再退出视野**。阵亡那一刻只挂
                // `DiedState`（见 `sync_god_lifecycle`），`Fallen` 由这里补。
                // 动画期间状态机让路（`holds_pose`），所以"一波 0.56s 内结束
                // 会把动画截断"那个老问题不会再回来。
                //
                // `Visibility::Hidden` 沿 `ChildOf` 继承：父节点一隐藏，
                // 三层子实体一起不可见。但它**也**要等一帧——传播系统
                // （`visibility_propagate_system`）的 `changed` 查询与
                // `visibility_query` 都是默认过滤，禁用之后这棵树同样进不去，
                // Hidden 就停在根节点上，子实体仍按 `Inherited` 继续画。
                //
                // 所以分两步落（见 [`gone_step`]）：这一帧只写 Hidden，让传播
                // 系统在 PostUpdate 里把三层子实体的 `InheritedVisibility` 翻成
                // false；下一帧才挂 `Fallen` 退出所有业务查询。一帧的代价换掉
                // "尸体隐身失败"这种只在某些帧序下复现的 bug。
                match gone_step(matches!(*vis, Visibility::Hidden), fallen.is_some()) {
                    GoneStep::Hide => *vis = Visibility::Hidden,
                    GoneStep::Disable => {
                        commands.entity(entity).insert(Fallen);
                    }
                    GoneStep::Done => {}
                }
            }
            continue;
        }

        // ── 活着（或整备期）──
        if dead.is_some() {
            // 复活：**下一波开战前**回到阵位、站直、按等级重新定尺寸。
            //
            // 位置不读"死在哪"，读布阵表（`home_seat`）——战斗里推进到哪、
            // 前冲到哪，都是这一场的事，跨回合不该继承。
            commands.entity(entity).remove::<DeadGod>();
            if let Some(home) = home_seat(&roster, &shape, root.id) {
                t.translation = home;
            }
            t.rotation = Quat::IDENTITY;
            let level = roster
                .find(root.id)
                .and_then(|i| roster.gods().get(i))
                .map_or(1.0, |g| f32::from(g.level));
            t.scale = Vec3::splat(
                crate::components::god::GOD_BASE_SCALE * (1.0 + level / max_level * 0.35),
            );
            println!(
                "▶ 复活：{} 站回阵位（Lv{:.0} · 满血）",
                god_name(&roster, root.id),
                level
            );
        } else {
            // 没死过也不该歪：收兵、复活、换阵容都走这一条，
            // 保证"只有 `DiedState` 才允许躺着"。
            tilt(&mut t, false, dt);
        }
        *vis = Visibility::Visible;
    }

    // 敌方模型每场重新生成（`spawn_ready_enemies`），死亡由 `vfx` 的
    // `Dissolve` 收尾；这里只管"倒下"，不管销毁。
    let is_down = |uid: u32| {
        session.as_ref().is_some_and(|s| {
            s.battle
                .units
                .iter()
                .find(|u| u.id == uid)
                .is_some_and(|u| !u.alive)
        })
    };
    for (mark, mut t) in &mut enemies {
        tilt(&mut t, is_down(mark.0), dt);
    }
}
