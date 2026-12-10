//! 单测。

use super::*;
use crate::components::god::{DiedState, Fallen, GodRoot, PrepareState};

/// 禁用组件会**冻结整棵子树**的传播——这才是 `Fallen` 不能提前挂的根本原因。
///
/// # 这条测试钉的是"禁用 ≠ 只是查询看不见"
///
/// `register_disabling_component` 的文档说得很轻：*"Disabled entities do not
/// show up in queries unless the query explicitly mentions them"*。读到这句，
/// 很容易得出"禁用只影响业务查询"的结论，于是把 `Fallen` 提前到阵亡那一帧
/// 挂上——毕竟业务判据都在规则层，多看见一具尸体不会算错。
///
/// 但 `TransformSystems::Propagate` 与可见性传播**也是查询**，它们没有显式
/// 提及 `Fallen`，所以被禁用的根实体连同整棵子树一起被跳过：子实体保留最后
/// 一份 `GlobalTransform`，继续按原样画在棋盘上。实机症状是"我方阵亡既没有
/// 倒下动画、也没有消失"——而 `animate_deaths` 每帧都在写 `Transform`，
/// 日志一行不缺，只有画面是死的。
///
/// # 为什么拆成两次断言
///
/// 只断言"禁用之后不动"会漏掉"本来就不动"这种假通过（比如查询压根没匹配到）。
/// 所以先证明启用时它会跟着走，再证明禁用时它不动，最后证明 `Allow<Fallen>`
/// 又能让它走——三步合起来才说明是**禁用**这一个变量在起作用。
#[test]
fn 禁用组件冻结子树传播() {
    use bevy::transform::systems::propagate_transforms_for;
    // `run_system_once` 是扩展 trait 提供的，不在 `prelude` 里。
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.register_disabling_component::<Fallen>();

    let root = world
        .spawn((
            GodRoot { id: 0 },
            Transform::from_xyz(0.0, 0.0, 0.0),
            GlobalTransform::default(),
        ))
        .id();
    let child = world
        .spawn((
            Transform::from_xyz(0.0, 1.0, 0.0),
            GlobalTransform::default(),
            ChildOf(root),
        ))
        .id();
    let at = |world: &World| world.get::<GlobalTransform>(child).unwrap().translation();

    // ① 启用状态：父动，子跟着动。
    world
        .run_system_once(propagate_transforms_for::<()>)
        .unwrap();
    assert_eq!(at(&world), Vec3::new(0.0, 1.0, 0.0));

    world.get_mut::<Transform>(root).unwrap().translation = Vec3::new(5.0, 0.0, 0.0);
    world
        .run_system_once(propagate_transforms_for::<()>)
        .unwrap();
    assert_eq!(
        at(&world),
        Vec3::new(5.0, 1.0, 0.0),
        "没挂 Fallen 时子实体必须跟着父实体走"
    );

    // ② 挂上禁用组件：父再动，子**一动不动**。
    world.entity_mut(root).insert(Fallen);
    world.get_mut::<Transform>(root).unwrap().translation = Vec3::new(9.0, 0.0, 0.0);
    world
        .run_system_once(propagate_transforms_for::<()>)
        .unwrap();
    assert_eq!(
        at(&world),
        Vec3::new(5.0, 1.0, 0.0),
        "禁用之后传播被跳过——子实体冻在上一帧，这正是\"尸体站着不动\"的原因"
    );

    // ③ 连 `Allow<Fallen>` 都救不回来。
    //
    // 这是这条测试最值钱的一半：外层查询写 `Allow` 只让**子实体**进了循环，
    // 而 `TransformHelper::compute_global_transform` 内部还要再查一次父实体
    // 的 `Transform`——那是一个独立的、默认过滤的查询，它照样看不见被禁用的
    // 根。于是 `compute_global_transform` 返回 `Err`，子实体保持原值。
    //
    // 换句话说：**没有任何一条"在业务侧写 `Allow`"的路能救回渲染**。
    // 唯一正确的做法是不在动画期间禁用（见 `animate_deaths` 的 `gone` 分支）。
    world
        .run_system_once(propagate_transforms_for::<Allow<Fallen>>)
        .unwrap();
    assert_eq!(
        at(&world),
        Vec3::new(5.0, 1.0, 0.0),
        "Allow 只放行外层查询；`TransformHelper` 内部那次父实体查询仍然被过滤"
    );
}

/// 动画没播完就不许状态机动它。
///
/// 三个组合对应三种真实处境：
/// - `(false, false)` 活着：状态机照常投影；
/// - `(true, false)` 正在倒下：让路，否则一波 0.56 秒内结束就会把动画截断；
/// - `(true, true)` 演完了：让路结束，复活与下一波该由状态机接手。
#[test]
fn 阵亡动画期间状态机让路() {
    assert!(!holds_pose(false, false), "活人不该被拦");
    assert!(holds_pose(true, false), "倒下动画还在播，不许翻状态");
    assert!(!holds_pose(true, true), "演完了就该交还给状态机");
}

/// 化完之后**先藏一帧，再禁用**，顺序不许反。
///
/// # 这条钉的是"隐身失败"
///
/// `Fallen` 一挂上，`visibility_propagate_system` 就再也看不见这棵树
/// （它的 `changed` 与 `visibility_query` 都没有 `Allow` 可用）。同帧做完
/// "写 Hidden + 挂 Fallen"的结局是：根节点写着 Hidden，三层子实体的
/// `InheritedVisibility` 还停在上一帧的 `true`，照旧画——只是画在一份
/// 冻住的 `GlobalTransform` 上。这正是"英雄死了却站着"的同一个病根。
#[test]
fn 化完先藏一帧再禁用() {
    // 第一帧：还没藏、也还没禁用 → 只藏。
    assert_eq!(gone_step(false, false), GoneStep::Hide);
    // 第二帧：藏过了 → 现在才禁用。
    assert_eq!(gone_step(true, false), GoneStep::Disable);
    // 之后：已经禁用，别再插一次。
    assert_eq!(gone_step(true, true), GoneStep::Done);
    // 不可能出现"没藏就禁用"：禁用由 `Hide` 的后一帧产生，
    // 中间必然经过 `hidden == true`。
    assert_ne!(gone_step(false, false), GoneStep::Disable);
}

/// `Fallen` 是禁用组件，但**`Option<&Fallen>` 不足以让查询看见它**。
///
/// # 这条测试钉的是一个实测出来的反直觉行为
///
/// `FilteredAccess::contains` 的文档说它"notably excludes ... anything inside
/// `Option<T>`"。实测更微妙——`Option<&Fallen>` 是否算"提及"**取决于查询形状**：
///
/// | 查询 | 看得见被禁用实体 |
/// |---|---|
/// | `Option<&Fallen>` 单独 | 看得见 |
/// | `(Entity, Option<&Fallen>)` | 看得见 |
/// | `(Entity, &GodRoot, Option<&Fallen>)` | **看不见** |
///
/// 也就是说：**一旦查询里有一个必需组件，`Option<&Fallen>` 就失效了。**
/// 所以 `sync_god_lifecycle` 必须写 `Allow<Fallen>`——那不是保险，是唯一正确写法。
///
/// # 为什么值得专门测
///
/// 漏掉 `Allow` 的症状极其隐蔽：`With<Fallen>` 能数到实体，`Option<&Fallen>`
/// 却看不见，于是"复活"分支永远等不到执行，角色阵亡后**永久卡死**，
/// 而日志上一片干净——只有实机连续打两波才看得见。
///
/// 顺带钉住注册时机：`register_disabling_component` 必须早于任何查询初始化。
#[test]
fn fallen_多组件查询必须显式allow才看得见被禁用实体() {
    let mut world = World::new();
    // `World::new()` 已初始化 `DefaultQueryFilters`（只含 `Disabled`），
    // 这一步是在它之后追加 `Fallen`。
    world.register_disabling_component::<Fallen>();

    let alive = world.spawn((GodRoot { id: 0 }, PrepareState)).id();
    let fallen = world.spawn((GodRoot { id: 1 }, DiedState, Fallen)).id();

    // ① 默认查询：被禁用的那个不出现。
    let mut plain = world.query_filtered::<Entity, With<GodRoot>>();
    assert_eq!(
        plain.iter(&world).collect::<Vec<_>>(),
        vec![alive],
        "挂了 Fallen 的实体不该出现在默认查询里"
    );

    // ② 关键断言：光有 `Option<&Fallen>` **不够**。
    let mut opt_only = world.query::<(Entity, &GodRoot, Option<&DiedState>, Option<&Fallen>)>();
    assert_eq!(
        opt_only.iter(&world).count(),
        1,
        "`Option<&T>` 在多组件查询里不算显式提及——这就是 sync 必须写 `Allow<Fallen>` 的原因"
    );

    // ③ 加上 `Allow` 才看得见两个。
    let mut allowed = world.query_filtered::<Entity, (With<GodRoot>, Allow<Fallen>)>();
    assert_eq!(
        allowed.iter(&world).count(),
        2,
        "`Allow<Fallen>` 让查询同时包含已禁用与未禁用的实体"
    );

    let _ = fallen;
}

/// 探针事件：只用于测观察者，不参与业务。
#[derive(EntityEvent)]
struct Probe {
    entity: Entity,
}

#[derive(Resource, Default)]
struct ProbeCount(usize);

/// 禁用组件**挡不住观察者**。
///
/// # 为什么这条必须钉住
///
/// `Fallen` 的作用是"从默认查询里消失"，而观察者不经 `QueryState`：
/// `trigger` 按事件键直接找观察者，压根不查 `DefaultQueryFilters`。
/// 于是上一轮留下的隐患成立——**阵亡并隐藏的角色，照样收得到事件**。
///
/// 现在没出事，靠的是"点角色 = 点脚下的格子"（`click_tile` 只认 `CellTile`），
/// 不是靠禁用。将来若给 `GodRoot` 直接挂 `On<PointerClick>`，这条测试会提醒：
/// 禁用挡不住点击，得自己判 `Fallen`。
#[test]
fn fallen_挡不住观察者() {
    let mut world = World::new();
    world.register_disabling_component::<Fallen>();
    world.init_resource::<ProbeCount>();

    let fallen = world.spawn((GodRoot { id: 0 }, DiedState, Fallen)).id();

    world.add_observer(|_: On<Probe>, mut n: ResMut<ProbeCount>| n.0 += 1);
    world.trigger(Probe { entity: fallen });

    assert_eq!(
        world.resource::<ProbeCount>().0,
        1,
        "被禁用的实体照样收得到事件——禁用是查询过滤器，不是事件过滤器"
    );

    // 对照：查询确实看不见它。两者不矛盾，是两套机制。
    let mut plain = world.query_filtered::<Entity, With<GodRoot>>();
    assert_eq!(plain.iter(&world).count(), 0, "查询侧仍然看不见");
}

/// 传播事件在**每一层**都会跑全局观察者。
///
/// # 为什么项目要在意
///
/// 项目里所有 `On<PointerClick>` / `On<PointerOver>` 都靠传播工作：
/// picking 的事件是 `#[entity_event(propagate = PointerTraversal, auto_propagate)]`，
/// 从命中的节点一路冒泡到根，再到 window。
///
/// 这带来一个反直觉的推论：**全局观察者（`add_observer`）会按层数触发多次。**
/// 如果哪天把"悬停音效"写成全局观察者，鼠标停在一个三层嵌套的卡面上
/// 就会播三次。项目现在把悬停观察者（`menu::hover_in`）挂在按钮实体上，
/// 而 `PointerOver` 只在该实体被命中时触发，所以没暴露。
#[test]
fn 传播事件每层都跑全局观察者() {
    #[derive(Clone, Component, EntityEvent)]
    #[entity_event(propagate, auto_propagate)]
    struct Bubbles {
        entity: Entity,
    }

    let mut world = World::new();
    world.init_resource::<ProbeCount>();

    let root = world.spawn_empty().id();
    let mid = world.spawn(ChildOf(root)).id();
    let leaf = world.spawn(ChildOf(mid)).id();

    world.add_observer(|_: On<Bubbles>, mut n: ResMut<ProbeCount>| n.0 += 1);
    world.trigger(Bubbles { entity: leaf });

    assert_eq!(
        world.resource::<ProbeCount>().0,
        3,
        "leaf → mid → root，全局观察者跑了三次"
    );
}

/// `propagate(false)` 只停**往上**，当前层的其余观察者照样跑完。
///
/// 装备挡伤害就是这个形状：护甲判定挡住了 → 不再传给穿甲的人，
/// 但护甲自己的观察者（减伤、音效）该跑的还是跑了。
#[test]
fn 停止传播不影响当前层() {
    #[derive(Clone, Component, EntityEvent)]
    #[entity_event(propagate, auto_propagate)]
    struct Hit {
        entity: Entity,
    }

    let mut world = World::new();
    world.init_resource::<ProbeCount>();

    let root = world.spawn_empty().id();
    let leaf = world.spawn(ChildOf(root)).id();

    // 第一个观察者挡住传播。
    world.add_observer(|mut hit: On<Hit>| hit.propagate(false));
    // 第二个观察者仍在同一层跑。
    world.add_observer(|_: On<Hit>, mut n: ResMut<ProbeCount>| n.0 += 1);
    world.trigger(Hit { entity: leaf });

    assert_eq!(
        world.resource::<ProbeCount>().0,
        1,
        "挡传播只影响上一层，同层后面的观察者不受影响"
    );
}

/// 三个状态组件必须互斥，且由规则层唯一决定。
///
/// 这条钉的是 `phase_from` 的三个分支：没有会话 → 整备；
/// 有会话且活着 → 战斗；有会话但已死 → 阵亡。
/// 少一个分支，就会出现"死亡状态永远不触发"这种只有实机才看得出的错。
#[test]
fn 状态由规则层唯一决定() {
    assert_eq!(phase_from(false, None), GodPhase::Prepare, "没有会话＝整备");
    assert_eq!(phase_from(true, Some(true)), GodPhase::War, "活着＝战斗");
    assert_eq!(phase_from(true, Some(false)), GodPhase::Died, "死了＝阵亡");
    assert_eq!(
        phase_from(true, None),
        GodPhase::War,
        "查不到单位算战斗中：映射缺失不该让活人躺下"
    );
}

/// 倒下 → 化掉 → 消失的边界必须严丝合缝。
#[test]
fn 阵亡姿态到点消失() {
    let base = Vec3::ZERO;
    let (_, _, gone) = death_pose(FALL_SECS + GONE_SECS, base, 1.0);
    assert!(gone, "到点必须消失");
    let (_, _, gone) = death_pose(FALL_SECS + GONE_SECS - 0.001, base, 1.0);
    assert!(!gone, "差一毫秒不能提前消失");
}

/// 倒下恰好 90°，站起回到原来的朝向。
///
/// 钉两件事：① 角度不是"差不多躺下"，而是绕 Z 轴 π/2；
/// ② 扶正之后 `rotation` 必须精确回到单位四元数——留一点残余角的话，
/// 每打一场就多歪一点，十场之后英雄会斜着站在棋盘上。
#[test]
fn 倒下九十度且能站直() {
    let mut t = Transform::IDENTITY;
    // dt 给足（10 秒），`slerp` 的步长被 clamp 到 1，一步到位。
    tilt(&mut t, true, 10.0);
    let angle = t.rotation.to_euler(EulerRot::XYZ).2.abs();
    assert!(
        (angle - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
        "倒下应当是 90°，实际 {angle}"
    );

    tilt(&mut t, false, 10.0);
    assert!(
        t.rotation.angle_between(Quat::IDENTITY) < 1e-4,
        "站起必须回到原朝向，不能留下残余角"
    );
}

/// 同一帧连调两次不会越转越多：`slerp` 的目标是绝对朝向，不是增量。
#[test]
fn 重复倒下不会转过头() {
    let mut t = Transform::IDENTITY;
    for _ in 0..5 {
        tilt(&mut t, true, 10.0);
    }
    let angle = t.rotation.to_euler(EulerRot::XYZ).2.abs();
    assert!((angle - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
}

/// 阵亡姿态三段：先倒（位置不动）→ 再沉（缩放到 0）→ 到点消失。
///
/// 这条动画只活 0.56 秒，截图撞不到；而用户报的症状恰恰是
/// "死了还站着、还在挨打"。把姿态抽成纯函数之后，"到点必须消失"
/// 才是一个可以直接断言的事实。
#[test]
fn 阵亡姿态先倒再沉最后消失() {
    let base = Vec3::new(1.0, 0.0, 2.0);
    let s = 0.45;

    let (at, scale, gone) = death_pose(0.0, base, s);
    assert_eq!(at, base, "刚倒下时位置不该动");
    assert!(!gone, "刚倒下不能立刻消失");
    assert!((scale.x - s).abs() < 1e-6, "还没开始缩");

    let (at, scale, gone) = death_pose(FALL_SECS + GONE_SECS * 0.5, base, s);
    assert!(at.y < base.y, "后半段要往下沉");
    assert!(
        (scale.x - s * 0.5).abs() < 1e-3,
        "半程应当缩到一半，实得 {}",
        scale.x
    );
    assert!(!gone, "半程不能消失");

    let (at, scale, gone) = death_pose(FALL_SECS + GONE_SECS, base, s);
    assert!(gone, "到点必须消失");
    assert!(scale.x.abs() < 1e-6, "消失前要缩到 0");
    assert!(
        (at.y - (base.y - SINK_DEPTH)).abs() < 1e-6,
        "下沉是有限的一小段，不是每帧累加"
    );

    // 超时之后再问一次：姿态必须钉在终点，不能继续往下沉。
    let (late, late_scale, late_gone) = death_pose(FALL_SECS + GONE_SECS * 5.0, base, s);
    assert!(late_gone);
    assert!((late.y - at.y).abs() < 1e-6, "超时后位置必须钉住");
    assert!(late_scale.x.abs() < 1e-6);
}
