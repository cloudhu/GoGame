//! 启动时建局：**配置唯一被读的那一处**。
//!
//! # 2026-12-03：从「只装幕一」改成 `full_run()`，2026-12-07 再改成「只装第一站」
//!
//! 第一次改的理由记在 `docs/18 §6.7`：`enemies.ron` 的完整 15 房曲线在幕间
//! 是一次跳变，而幕一（100 → 301）恰好是当时唯一能配平的一段。
//! 那个判断依赖"玩家侧只有香火一条成长线"，装备线接通后它不再成立，
//! 于是把三幕都装了进来。
//!
//! 第二次改的理由不同：三幕装了，但**一局的形状在开跑那一刻就定死了**——
//! `full_run()` 把 27 波一次装完，玩家从来没有面对过一张图。
//! 现在 `crate::route::blank_run` 只建一个空气的局，
//! `crate::route::resolve_first` 装第一站，其余十一站由玩家在图上选。

use bevy::prelude::*;

use super::levels::apply_levels;
use super::session::Session;
use crate::board::Roster;
use crate::data::GameData;

pub(crate) fn init_session(
    mut commands: Commands,
    data: Res<GameData>,
    pilot: Res<crate::pilot::Pilot>,
    mut roster: ResMut<Roster>,
    mut route: ResMut<crate::route::Route>,
) {
    let plan = data
        .config
        .full_run()
        .unwrap_or_else(|e| panic!("波次装配失败（检查 rooms.ron / enemies.ron）：{e}"));
    // 地图从第一幕第一位次起。**先定路线再建局**：`blank_run` 要读
    // `config.rooms.life.max`，而"第一条路装哪一段"由路线决定——
    // 反过来的话，建出来的局会是一张没有波次的空图。
    *route = crate::route::Route::start(&data.config);
    let mut run = crate::route::blank_run(&plan, &data.config, &data.rules);
    // 棋手对神火上限的修正（穿越者 +1）在建局之后落进去。
    //
    // 为什么不改 `plan.flame_cap`：`plan` 是**这一局的地图**，它回答"这局有多难"；
    // 棋手回答"谁在下"。把两者揉在一起，"同一张图换个人下"就再也测不出来了。
    //
    // 只在真的改了数时才打一行：其余四位棋手不碰神火，基线局的日志
    // 必须与本轮之前逐字一致，否则"读数没变"就不可证明了。
    let (f0, f1) = pilot.apply_flame_max(&mut run, &data.config);
    if f1 != f0 {
        println!("棋手·{}：神火上限 {f0} → {f1}", pilot.name(&data.config));
    }
    // 第一站装进来。三幕首位都是固定战斗房，所以开局**没有选择**可做——
    // 玩家第一步是布阵，不是选路。装完指针就停在第二位，那也是地图第一次出现的地方。
    let first = crate::route::resolve_first(&data.config, &mut run, &mut route);
    let pools = &data.config.shop.pools;
    let session = Session {
        run,
        plan,
        rank_levels: pools.rank_levels,
        merge_levels: pools.same_name_levels,
        merge_max: pools.same_name_max_stacks,
        awake_mult: pools.awake_pv_mult,
        pact_need: pools.pact_need,
        rallied: false,
        round_no: None,
        xp_round: 0,
        reversal_levels: 0,
        reversal_done: None,
    };
    // 建局之后**当场**把等级写进阵容。
    //
    // 少了这一步，第一场战斗用的是 `Roster::from_config` 给的起步等级（Lv1），
    // 而 HUD 顶上写着"全队 Lv47"——玩家看到的是 47 级，打出来的是 1 级的战力，
    // 且这个错位只发生在**第一场**（第一场结算之后 `apply_levels` 就会追平），
    // 是最难被怀疑到的一类偏差：后面每一场都对得上。
    apply_levels(&mut roster, &session, &data.rules);
    println!(
        "▶ 一局开始：第 1 站 {} 波 · 三幕共 {} 波（{} 房）· 起手香火 {} · 全队 +{} 级· 棋手血 {}",
        first,
        session.plan.len(),
        session.plan.rooms().len(),
        session.plan.start_faith,
        session.run.level(),
        session.run.life()
    );
    // 香火是自动进度（非钱包），原理不说玩家就只会盯着数字发呆：
    // 打赢波次会给香火、什一税每波 extras、香火牌一次性 +800、满火添薪折香火；
    // 香火每 /12 折算一级全队加成。个人等级靠买高阶牌与同名卡合成，那才是他能操作的。
    println!(
        "▶ 等级口径：英雄等级 = 个人（阶位×{} + 合成×{}）+ 香火全队加成；\
         香火 /{} 折一级，靠打赢波次、什一税、香火牌、满火添薪累积",
        session.rank_levels, session.merge_levels, data.config.grades.level.faith_bonus_divisor,
    );
    commands.insert_resource(session);
}
