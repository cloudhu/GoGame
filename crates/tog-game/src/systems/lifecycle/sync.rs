//! 把“该是哪一段”写成组件。
//!
//! 三个标记组件（`PrepareState` / `WarState` / `DiedState`）只有这一处 `insert` /
//! `remove`。这条约束有代价（`sync` 要看见被禁用的实体，见 `Allow<Fallen>`），
//! 但它换来“状态不可能自相矛盾”：两个写者的写法下，某帧同时挂着
//! `WarState` 与 `DiedState` 是迟早的事，而症状是“死人不死也不活”。

use bevy::prelude::*;

use super::*;

use crate::components::god::{DeadGod, DiedState, Fallen, GodRoot, PrepareState, WarState};
use crate::resources::board::Roster;
use crate::state::BattleSession;

/// 把规则层的存活判据投影成三个互斥的状态组件。
///
/// 只在状态真正变化时改组件：每帧先 `remove` 再 `insert` 会让 Archetype
/// 每帧搬一次实体，几百帧下来就是一次可观测的卡顿。
// 查询元组有 5 项、且三个 `Option<&…State>` 是"同一实体的三选一"，
// 抽成 SystemParam 反而会把互斥关系藏起来。与 `animate_deaths` 同一处理。
#[allow(clippy::type_complexity)]
pub(crate) fn sync_god_lifecycle(
    session: Option<Res<BattleSession>>,
    roster: Res<Roster>,
    mut commands: Commands,
    gods: Query<
        (
            Entity,
            &GodRoot,
            Option<&PrepareState>,
            Option<&WarState>,
            Option<&DiedState>,
            // 读 `Fallen` 只为了知道"它现在是不是被禁用着"，
            // **不足以让查询看见它**——见下面 `Allow<Fallen>`。
            Option<&Fallen>,
            // 阵亡表现播到哪儿了。见下面 `holds_pose`。
            Option<&DeadGod>,
        ),
        // 这一条是**必须的**，不是保险。
        //
        // `FilteredAccess::contains` 的文档原话：*"notably excludes `EntityRef` and
        // `EntityMut` along with anything inside `Option<T>`"*。也就是说
        // `Option<&Fallen>` **不算**"显式提及这个组件"，默认查询过滤器照样会给
        // 本查询加上 `Without<Fallen>`。
        //
        // 症状极具迷惑性：`With<Fallen>` 能数到实体，`Option<&Fallen>` 却看不见它，
        // 于是"复活"这段代码永远等不到执行，角色在阵亡后**永久卡死**。
        // `Allow<T>` 才是"我允许被禁用的实体也进来"的正解。
        Allow<Fallen>,
    >,
) {
    for (entity, root, prepare, war, died, fallen, dead) in &gods {
        // 阵亡动画正在播：这一帧什么都不许改。
        //
        // 见 [`holds_pose`]。原先这里没有这道闸，症状是**一波在 0.56 秒内
        // 结束时，倒下动画被"复活"截在半路**——所以当初的修法是把 `Fallen`
        // 提前到阵亡那一帧挂上，让状态机看不见它。那个修法把渲染也一起关了
        // （见 `Fallen` 的文档），于是动画根本没画出来。
        if holds_pose(dead.is_some(), fallen.is_some()) {
            continue;
        }
        let want = phase_of(session.as_deref(), &roster, root.id);
        let have = if died.is_some() {
            GodPhase::Died
        } else if war.is_some() {
            GodPhase::War
        } else if prepare.is_some() {
            GodPhase::Prepare
        } else {
            // 刚 spawn、还没挂任何状态：按"待补 Prepare"处理。
            GodPhase::Prepare
        };
        let bare = prepare.is_none() && war.is_none() && died.is_none();
        if want == have && !bare {
            continue;
        }

        commands
            .entity(entity)
            .remove::<PrepareState>()
            .remove::<WarState>()
            .remove::<DiedState>();
        if fallen.is_some() {
            // 复活的第一动作是"重新进入视野"，第二动作才是切状态。
            // 顺序反了没有意义：`Fallen` 没摘掉，本查询下一帧就看不见它了，
            // 状态切换会卡在"想改却找不到实体"的半途。
            //
            // 只在真挂着时才发命令：`remove` 对不存在的组件是 no-op，
            // 但每个实体每帧都白记一笔命令进 `CommandQueue` 也没必要。
            commands.entity(entity).remove::<Fallen>();
        }
        match want {
            GodPhase::Prepare => {
                commands.entity(entity).insert(PrepareState);
            }
            GodPhase::War => {
                commands.entity(entity).insert(WarState);
            }
            // 阵亡只挂状态，**不挂 `Fallen`**。
            //
            // `Fallen` 是禁用组件，它会让渲染也看不见这具尸体——不是"看不见
            // 语义"，是 `Transform` / `Visibility` 的传播系统直接跳过被禁用的
            // 实体，于是三层子实体（冠/身/底）**冻在原地继续画**：英雄不死、
            // 也不倒，就那么直挺挺站着。实机症状正是"我方阵亡没有死亡动画"。
            //
            // 所以 `Fallen` 的时机只能由动画决定，见 `animate_deaths` 的
            // `gone` 分支：**演完再退出视野**。状态机这边只需要在动画期间
            // 站住不动（`holds_pose`），别把半路的尸体翻回"整备"。
            GodPhase::Died => {
                commands.entity(entity).insert(DiedState);
            }
        };

        // 状态切换是这一轮唯一的可观测面之一。只在真的变了时打一行：
        // 刚 spawn 的那一帧 `have` 也是 Prepare，打出来会是"整备 → 整备"。
        if have != want {
            println!(
                "▶ 状态：{} {} → {}",
                god_name(&roster, root.id),
                have.label(),
                want.label()
            );
        }
    }
}
