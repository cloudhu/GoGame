//! battle —— 一场战斗的开与推进：建单位、导出阵容、按帧推进、清场。
//!
//! 规则本身在 `tog-core`（确定性），这里只负责把 ECS 里的阵容喂进去、
//! 再把结果搬回 ECS。

use super::*;
/// 整备 → 交战：把**单局推进给出的那一波**造成一场战斗。
///
/// **打法**：队伍战力 = `基准 × 平均倍率 × 余量（enemies.ron）`，
/// 按各自倍率与阵营共鸣分摊到个人；敌人取 `Session` 当前波次的 `enemy_pv`。
///
/// 这里曾经是"按战力挑一间 `need` 最接近的房"。那套打法有个致命后果：
/// 玩家变强，敌人跟着变强，于是永远势均力敌、永远不会输——
/// **"再打一场"和"刚才那场"是同一件事，也就没有"局"这个东西。**
#[allow(clippy::too_many_arguments)]
pub(crate) fn begin_battle(
    mut commands: Commands,
    src: Sources,
    mut log: ResMut<BattleLog>,
    mut phase: ResMut<NextState<TurnPhase>>,
    mut next: ResMut<NextState<AppState>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    enemy: Res<crate::enemy_preview::EnemyPreview>,
    enemies: Query<(Entity, &crate::components::enemy::EnemyMarker)>,
    mut sfx: ResMut<crate::sfx::SfxQueue>,
) {
    // 开战鼓点。放在 `begin_battle` 而不是 `click_battle`：空格键与
    // 自动路径也走这里，放在按钮上会让"键盘开战"没有声音——
    // 而这类"某个入口少一段反馈"的分叉，正是把音效钉在入口上会得到的。
    sfx.push(crate::sfx::Sfx::BattleStart);
    // 拆开只读包：下面的读取路径因此一行不用改。
    // 这**不是第二份状态**——`Res` 是 Copy 的借用句柄，拆出来的每一项
    // 与 `src` 里的那一项指向同一个资源（见 `ctx.rs` 的说明）。
    let Sources {
        data,
        shape,
        session,
        roster,
        gear,
        pilot,
    } = src;

    // 空阵容不能开战。
    //
    // 这里必须把状态推回 `Ready`：`flow_hotkeys` 已经把状态切成 `Battle`，
    // 直接 `return` 会留下一个"在战斗状态里、但没有 BattleSession"的死局，
    // 空格按不出任何东西，玩家只能关窗口。
    if roster.gods().is_empty() {
        log.push("! 阵容为空：先点击手牌，再点己方格布阵");
        next.set(AppState::Ready);
        return;
    }

    let rules = &data.rules;
    // 逐人战力，**含阵营共鸣**。与整备面板上那个"我 XXX"共用 `run::god_pv`：
    // 两处各写一遍，迟早会变成"面板说优势、打起来是劣势"。
    let pvs = crate::run::god_pv(&roster, rules, &data.config);
    // 天赋的属性账，整场只算一次：它是十几个枚举的匹配，
    // 逐尊重算不慢，但"每尊各算一次"会让将来加一条带条件的属性加成
    // （比如按人数加）时，漏改某一种单位类型而不自知。
    let talent = pilot.talent_bonus(&data.config);
    // 前线的判据：**本方 row 0 靠河**（`BoardShape::seat` 把 row 0 摆在河岸），
    // 而 `pick_target` 取同列 row 最小者。两处合起来只有一个答案，
    // 所以"前排"= 前半场那几行，不是后半场。写反过一次，见 `StatScope` 的注释。
    let front_rows = shape.rows_per_side() / 2;
    // 战报/日志上那个"我方 N" = 逐人之和。与整备面板的 `run::team_pv`
    // 是同一个数（它就是逐人之和），这里不重新算一遍公式。
    let team_pv: f32 = pvs.iter().sum();

    // 该打哪一波由**单局推进**决定，不再按队伍战力挑"最接近的敌人"。
    //
    // 这一行是整个 Demo 的转折点。原来是 `min_by(|need - team_pv|)`：
    // 玩家变强，敌人跟着变强，于是永远势均力敌、永远不会输，也就永远没有"局"。
    // 改成按波次取之后，敌人的强度是**固定曲线**，玩家必须真的成长才能跟上——
    // "再打一场"终于和"刚才那场"不是同一件事。
    let Some(wave) = session.wave().copied() else {
        // 一局已结束却还进了战斗态：推去结束界面，不要留一个没有会话的死局。
        next.set(AppState::RunOver);
        return;
    };

    // 敌方不再在这里另算：整备期生成的 `EnemyPreview` 是唯一真源，
    // 玩家在面板上读到的和战斗里挨打的是同一组数字。
    let mut units = Vec::with_capacity(6 + 3);
    let mut player_ids = Vec::with_capacity(roster.gods().len());
    let last_local_row = shape.rows_per_side().saturating_sub(1);
    let last_col = shape.cols.saturating_sub(1);

    // 玩家：逐人战力由 `god_pv` 给出（等级倍率 × 阵营共鸣 / 人数）。
    // 集中度在这里变成"一个人打全场"。
    for (i, god) in roster.gods().iter().enumerate() {
        let pv = pvs[i];
        // 每尊神用自己的原型换算：**同一个 PV，不同的形状**。
        // 战士把 PV 摊成攻+血+防，法师全压在法强上——所以"6 尊神数值不同"
        // 不需要 6 套数值表，只需要 6 个原型向量。
        let Some(proto) = data.config.combat.prototype_model(god.proto) else {
            // 走到这里说明 `combat.ron` 与 `factions.ron` 对不上，而
            // `Config::validate` 本应拦住。运行期不 panic：此刻还没 spawn
            // 任何实体（敌人阵列在后面），退回整备是干净的一步。
            // 崩溃会把"少配一个原型"变成"窗口闪退"，而归因信息只剩一行 backtrace。
            let msg = format!("原型 {:?} 不在 combat.ron，本波中止", god.proto);
            log.push(format!("! {msg}"));
            println!("! {msg}");
            next.set(AppState::Ready);
            return;
        };
        // 装备在这一步一次性写进属性，**不进战斗循环**。
        // 整场不变的东西没有理由每帧重算；更重要的是这样 `combat::step` 里
        // 那些 `attacker.stats.atk_speed` 的读取一行都不用改，分流点保持只有一处。
        let standing = gear.white_for_god(god.id);
        // 五道乘区一次性算完，顺序见 `layered_stats` 的注释。
        // 伤害腿：原型给默认值，逐人的 `damage` 覆盖优先。
        // 真伤是"拳脚与内伤"四个人的身份（武松/李逵/燕青/焦挺），
        // 不写在原型上——写上去会让整行二十多尊一起变真伤。
        // 定位与伤害覆盖是配置身份，按名字回查一次（`run::god_def`）。
        // 不把它们塞进 `GodEntry`：那会让十几处与本机制无关的测试夹具一起改。
        let def = crate::run::god_def(&data.config, &god.name);
        let kind = def
            .and_then(|g| g.damage)
            .map_or_else(|| proto.kind(), |d| d.to_kind());
        let stats = layered_stats(
            proto.stats(pv),
            &StatLayers {
                art: god.art,
                kind,
                carve_ratio: data.config.factions.arts.carve_ratio,
                standing: &standing,
                awake: god.awake,
                awake_mult: session.awake_mult,
                talent: &talent,
                is_front: god.row < front_rows,
            },
        );
        let unit_id = unit_id(PLAYER_ID_BASE, i);
        player_ids.push(unit_id);
        // 射程来自原型：战士/坦克/刺客贴脸，游侠/法师隔排。
        // 这是"坦克顶前排、远程缩后排"能成立的前提——没有它，站位只是画面上的摆放。
        let range = data
            .config
            .combat
            .prototype(god.proto)
            .map_or(0, |p| p.range);
        units.push(
            Unit::new(
                unit_id,
                Side::Player,
                god.level,
                stats,
                // 阵位的唯一真相在 `Roster`（`board.rs` 的 `ROSTER_SEATS`）里，
                // 这里不再维护第二张表——两张表迟早有一张忘记改，
                // 症状是"画面上站这儿、战斗里打那儿"，最难查的一类错。
                BoardPos::new(god.row.min(last_local_row), god.col.min(last_col)),
            )
            .with_damage_kind(kind)
            // 功能定位：只改选靶偏好（主将收割、法师打最密列），不改数值。
            // `Some(..)` 而不是 `None`：这是配置给的战术身份，不是可选装饰。
            .with_func(def.map(|g| g.func.to_func()))
            // 词条：本命 + Lv100 的相生第二槽（见 `run::god_tags`）。
            .with_tags(crate::run::god_tags(god, rules, &data.config))
            // 五行取自这尊神所属的那一行。**查不到就是 `None`**，不是"随便给一行"：
            // 相克是一个新乘区，默认必须是 1.0，否则一份没配五行的旧数据
            // 会凭空多出一个 ×1.15 或 ×0.90 而没人知道它是哪来的。
            .with_element(data.config.factions.element_of(&god.pantheon.id))
            .with_range(range)
            // 触发器交给单位自己推进：触发判定读的是"这个单位第几次出手"，
            // 天生属于单位，放在 `Battle` 里就得维护一张迟早会不同步的旁表。
            //
            // 战技排在装备之前：两者共用同一个计数器，下标 0 留给"这尊神自己的打法"，
            // 装备的触发器从 1 开始。战报与量具都按下标反查，
            // 混着排的话"这一下是哪来的"要翻两个来源。
            .with_gear({
                let mut t = vec![god.art.trigger()];
                t.extend(gear.triggers_for_god(god.id));
                t
            }),
        );
    }

    // 敌方：直接搬整备期生成的预览。属性、等级、阵位、id 全来自同一份
    // `EnemyUnit`——这一段不再有任何公式，有公式就会和玩家读到的面板漂移。
    let enemy_pv = enemy.total_pv;
    for unit in &enemy.units {
        units.push(unit.to_battle_unit());
    }

    // 敌方模型：整备期已经站在敌方半场（没有 March），开战时下达行军令；
    // `TOG_AUTOBATTLE` 跳过整备时没有模型，则现生成一批带 March 的。
    // 两条路径共用同一个生成函数，起点就不会出现两套坐标。
    if enemies.is_empty() {
        crate::ui::enemy_view::spawn_enemy_views(
            &mut commands,
            &mut meshes,
            &mut materials,
            &enemy,
            &shape,
            true,
        );
    } else {
        for (entity, marker) in &enemies {
            if let Some(unit) = enemy.find(marker.0) {
                // 开战不额外推一格：位置来自规则层纵深（`front_seat`），
                // 规则层会在够不着时自己推进并把 `Advance` 写进战报。
                commands.entity(entity).insert(March(shape.front_seat(
                    tog_core::combat::Unit::front_of(Side::Enemy, unit.row),
                    unit.col,
                )));
            }
        }
    }

    log.push(format!(
        "> 房 {} {} · 第 {}/{} 波：我方 {:.0} 对敌 {:.0}",
        wave.room,
        wave.kind.name(),
        wave.index,
        wave.total,
        team_pv,
        enemy_pv
    ));
    // 战报里必须能看出"这局穿了装备"。不写这一行的话，穿与不穿的区别
    // 只剩血线上的几个百分点，玩家没法把它归因给装备——`docs/08 P2`
    // 要的是"让失败可归因"，这条同样适用于成功。
    if gear.total_worn() > 0 {
        let who: Vec<String> = roster
            .gods()
            .iter()
            .map(|g| format!("{}:{}", g.name, gear.describe(g.id)))
            .filter(|s| !s.ends_with('—'))
            .collect();
        log.push(format!(
            "> 装备 {} 件 · {}",
            gear.total_worn(),
            who.join("  ")
        ));
    }
    println!(
        "开始战斗：第 {} 波（房 {}·{}）我方 {:.0} / 敌方 {:.0}",
        session.run.wave_no(),
        wave.room,
        wave.kind.name(),
        team_pv,
        enemy_pv
    );

    // 开战连携必须走 `open_battle`：直接 `Battle::new` 会让"实机有连携、
    // 量具没有"成为默认状态，而那意味着所有基线都在量一个不存在的游戏。
    let battle = tog_core::synergy::open_battle(units, rules.battle, &rules.synergy);
    // 把连携链写进战报首行。玩家看到的不是"属性 +3%"这种无量纲数字，
    // 而是"哪几条词条串起来了"——这是他下一局要复盘的东西。
    let mut chain: Vec<&str> = Vec::new();
    let mut hops = 0usize;
    for e in &battle.log {
        if let tog_core::BattleEvent::Synergy { tag, depth, .. } = e {
            hops += 1;
            if *depth == 0 && !chain.contains(&tag.name()) {
                chain.push(tag.name());
            }
        }
    }
    if hops > 0 {
        log.push(format!("> 共鸣 {} · 共 {hops} 跳", chain.join("→")));
        println!("共鸣：{}（{hops} 跳）", chain.join("→"));
    }
    // 对账导出（`TOG_EXPORT_PARTY`）：**装配完成之后、开战之前**。
    //
    // 时点是这件事的全部：单位已经拿到最终属性与触发器，但血量还是满的、
    // 计数器还是零。晚一步（开战中）导出，量具读到的是一支已经挨过打、
    // 触发过几次的队伍——那正是"重放结果对不上"的经典来源。
    export_party(&battle, &roster, &wave, team_pv, enemy_pv, &mut log);

    commands.insert_resource(BattleSession {
        battle,
        acc: 0.0,
        room: wave.room,
        // 开战这一刻的波号。结算会推进游标，之后再算就对不上了——见字段文档。
        wave_no: session.run.wave_no(),
        enemy_pv,
        player_pv: team_pv,
        player_ids,
    });
    phase.set(TurnPhase::Running);
}

/// 把这一波的双方单位写成对账文件（`TOG_EXPORT_PARTY=<path>`）。
///
/// 开关没设时是一个 `Option` 的判空，比调用方写 `if` 少一处"两个出口各判一次"。
///
/// # 为什么失败只写日志、不中止
///
/// 导出是**旁路**：它服务于对账，不参与玩法。一个写不进去的路径（目录只读、
/// 磁盘满）不该让玩家输掉这一局——那会把"量具不能用"变成"游戏不能玩"。
/// 但也不能静默：不写战报就没人知道这次跑出来的结论没有对账文件支撑。
pub(crate) fn export_party(
    battle: &Battle,
    roster: &Roster,
    wave: &WaveSpec,
    team_pv: f32,
    enemy_pv: f32,
    log: &mut BattleLog,
) {
    let Some(path) = crate::flags::get().export_party.as_deref() else {
        return;
    };
    let units = battle
        .units
        .iter()
        .map(|unit| {
            let label = match unit.side {
                // 己方单位编号是 `1..=n`，与 `roster.gods()` 的下标一一对应
                // （`unit_id` 是唯一构造点）。查不到就给编号，不编一个名字。
                Side::Player => unit
                    .id
                    .checked_sub(PLAYER_ID_BASE)
                    .and_then(|i| roster.gods().get(i as usize))
                    .map_or_else(|| format!("#{}", unit.id), |god| god.name.clone()),
                Side::Enemy => format!("敌兵{}", unit.id.saturating_sub(ENEMY_ID_BASE)),
            };
            UnitSnap::capture(label, unit)
        })
        .collect();
    let file = PartyFile {
        writer: format!("tog-game {}", env!("CARGO_PKG_VERSION")),
        room: wave.room,
        kind: wave.kind.name().to_string(),
        index: wave.index,
        total: wave.total,
        team_pv,
        enemy_pv,
        units,
    };
    match file.save(std::path::Path::new(path)) {
        Ok(()) => {
            let msg = format!(
                "对账导出：{path}（房 {}·{} 第 {}/{} 波 · 我方 {team_pv:.0} 对敌 {enemy_pv:.0}）",
                wave.room,
                wave.kind.name(),
                wave.index,
                wave.total
            );
            log.push(format!("> {msg}"));
            println!("{msg}");
        }
        Err(e) => {
            let msg = format!("! 对账导出失败：{e}");
            log.push(msg.clone());
            println!("{msg}");
        }
    }
}

/// 敌方阵位：`(相对行, 列)`，0 = 该方最前排（贴河）。
///
/// **列 2、5，不要用 3、4**。第一版让敌人正对己方（列 3、4），结果开战后
/// 双方前沿同时停在河岸，两排人马的 x 完全重合——48° 俯视下敌人被己方
/// 整排遮住，画面上只看得到一个灰点。错开一列之后两军是"咬合"的，
/// 谁在哪一格一眼能数清。侧翼两列同时也是对称的（8 列的中轴在 3.5）。
pub(crate) const ENEMY_SEATS: [(u8, u8); 3] = [(0, 2), (0, 5), (1, 3)];

/// 己方单位编号的基址。敌方从 [`ENEMY_ID_BASE`] 起，两段不重叠。
///
/// 中间留出的空档（7–99）不是随手取的：将来加召唤物、图腾一类的东西会插在这里，
/// 而不是在 1..=6 里挑一个空号——后者只要有人调了上阵人数就会撞。
pub(crate) const PLAYER_ID_BASE: u32 = 1;
pub(crate) const ENEMY_ID_BASE: u32 = 100;

/// 给第 `i` 个单位编号。
///
/// # 为什么不是 `unwrap_or(0)`
///
/// 原写法是 `u32::try_from(i).unwrap_or(0) + 1`。它在越界时**不报错**，
/// 而是把第 0 号当成默认值——于是第一尊和第 N 尊共用一个 id。
/// 症状不是崩溃，是"血条打错人"：`player_ids` 记录的是 id，
/// 战报里的"最重一击打在单位 1"会指向两个实体，而没有任何东西会报错。
///
/// `i` 的上界是棋盘几何上限（32，见 `rooms.ron` 的 `geometric_capacity`），
/// 所以这条 `expect` 在构造上永远不会触发。它留在这里是为了让"不可能"这件事
/// 有一个可执行的说法——真到了那一天，报错会直接指到这一行。
pub(crate) fn unit_id(base: u32, i: usize) -> u32 {
    base + u32::try_from(i).expect("单位编号超出 u32：棋盘几何上限只有 32")
}

/// 推进战斗。一个系统负责全部推进，保证确定性。
pub(crate) fn advance_battle(
    time: Res<Time>,
    data: Res<GameData>,
    settings: Res<crate::settings::Settings>,
    mut session: ResMut<BattleSession>,
    mut phase: ResMut<NextState<TurnPhase>>,
) {
    let hz = data.rules.battle.tick_hz.max(1.0);
    let fixed = 1.0 / hz;
    // 倍速来自常规设置（默认 4.0，与旧常量同值）。
    // 它只改"一帧喂进去多少逻辑时间"，**不改逻辑帧长**——
    // 战斗结果因此与倍速无关，1× 和 4× 打出来的是同一场。
    session.acc += time.delta_secs() * settings.speed;
    // 上限防掉帧后瞬间追帧：一帧最多补 4 个逻辑帧，否则一次卡顿会跳过整场
    let mut budget = 4;
    while session.acc >= fixed && budget > 0 {
        session.battle.step(fixed);
        session.acc -= fixed;
        budget -= 1;
        if session.battle.result.is_some() {
            break;
        }
    }
    if session.battle.result.is_some() {
        phase.set(TurnPhase::Resolved);
    }
}

/// 整备期把敌人摆在敌方半场，供玩家悬浮/单击查看。
///
/// 战斗期只给这些实体下达行军令，不重建模型——身份由 `EnemyMarker` 固定。
/// 换房或重打时先清干净，否则上一场的敌人会和新一批叠在一起。
pub(crate) fn spawn_ready_enemies(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    enemy: Res<crate::enemy_preview::EnemyPreview>,
    shape: Res<BoardShape>,
    existing: Query<Entity, With<crate::components::enemy::EnemyView>>,
) {
    for entity in &existing {
        commands.entity(entity).despawn();
    }
    if enemy.units.is_empty() {
        return;
    }
    crate::ui::enemy_view::spawn_enemy_views(
        &mut commands,
        &mut meshes,
        &mut materials,
        &enemy,
        &shape,
        false,
    );
}

/// 离开战斗时把会话与敌方阵列一起清掉。
///
/// 只删资源不删实体会留下"幽灵敌人"：下一场开始时它们还杵在那儿，
/// 玩家会以为敌人数量在累加。实体和状态必须同生同灭。
pub(crate) fn cleanup_battle(
    mut commands: Commands,
    enemies: Query<Entity, With<crate::components::enemy::EnemyView>>,
) {
    for entity in &enemies {
        commands.entity(entity).despawn();
    }
    commands.remove_resource::<BattleSession>();
}
