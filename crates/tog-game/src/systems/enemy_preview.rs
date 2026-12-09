//! 敌情生成：把 `Session` + 配置摊成一份 [`EnemyPreview`]。
//!
//! 两个入口都挂（`OnEnter(Ready)` / `OnEnter(Battle)`）：整备期要给玩家看，
//! 战斗期要保证跳过整备时也有数据。同一份逻辑跑两次比“只在整备期生成”安全。

use bevy::prelude::*;

use crate::data::GameData;
use crate::resources::enemy::{EnemyPreview, EnemyUnit, FormationShape, PreviewLog};
use crate::run::Session;

/// 两尊敌人谁该更靠前。
///
/// 纯函数 + `Ordering` 而不是一个分数：分数要挑权重，而"射程差 1 等于
/// 多少点防"是一个永远调不准的问题。字典序不需要权重，也不会因为
/// 某个属性整体膨胀而悄悄改变另一条规则的地位。
#[must_use]
fn front_order(a: &FormationShape, b: &FormationShape) -> std::cmp::Ordering {
    a.range
        .cmp(&b.range)
        // 防、血都是"越大越靠前"，所以比较时反过来。
        // `total_cmp` 而不是 `partial_cmp().unwrap()`：NaN 在配置写错时
        // 是可能出现的，而 `unwrap` 会在战斗装配里 panic。
        .then_with(|| b.def.total_cmp(&a.def))
        .then_with(|| b.max_hp.total_cmp(&a.max_hp))
}

/// 把牌排到座位上：返回 `order[座位下标] = 牌下标`。
///
/// # 为什么座位要先自己排一遍
///
/// `ENEMY_SEATS` 是人手写的常量，它的顺序**不保证**由前到后
/// （当前是 `(0,2) (0,5) (1,3)`：两个前排夹一个后排，字面顺序前后交错）。
/// 若直接拿它的下标当"第几前"，第一尊坦克会被塞到第二个座位，
/// 而两个前排之间看不出区别——症状是"布阵规则明明改了，画面没变"。
///
/// 座位按 `front_of(Enemy, row)` 升序、同层按 `col` 升序排，得到一条
/// 从己方河岸往后走的轴；同层按列是从左到右，只是为了结果确定。
#[must_use]
pub(crate) fn formation_order(shapes: &[FormationShape], seats: &[(u8, u8)]) -> Vec<usize> {
    // 稳定排序（`sort_by` 而非 `sort_unstable_by`）：同分时保持编成顺序，
    // 于是"这一波敌人是谁"仍然可复现——零随机是这个模块的既有承诺。
    let mut by_front: Vec<usize> = (0..shapes.len()).collect();
    by_front.sort_by(|&a, &b| front_order(&shapes[a], &shapes[b]));

    let mut seat_axis: Vec<usize> = (0..seats.len()).collect();
    seat_axis.sort_by_key(|&i| {
        (
            tog_core::combat::Unit::front_of(tog_core::combat::Side::Enemy, seats[i].0),
            seats[i].1,
        )
    });

    let mut order = vec![0usize; seats.len()];
    for (rank, &seat_idx) in seat_axis.iter().enumerate() {
        // 牌可能比座位少（`seats.len()` 才是单位数，调用方按它取牌，
        // 所以这里两者恒等）；`min` 只是不让越界变成 panic。
        let card = by_front[rank.min(by_front.len().saturating_sub(1))];
        order[seat_idx] = card;
    }
    order
}

/// 纵深排号 → 站位名。**相对本波实际用到的最深一排**，不是绝对排号。
///
/// # 为什么不能按绝对排号写死
///
/// 棋盘单边有 4 排，但 `ENEMY_SEATS` 只用前两排。按绝对排号写的表会把
/// `row 1` 叫成"中排"——于是敌方唯一那排远程兵在面板上显示"中排"，
/// 而玩家看得见后面还空着两排，只会以为布阵漏人了。
///
/// 按相对位置说的才是玩家要的那句话："这一波里，它是最靠后的一批"。
/// 敌方 `row 0` 贴河（`front == 1`），所以是前排；我方 `row 0` 才是
/// 己方前排——同一个数字在两侧是两片地。
#[must_use]
pub(crate) fn line_label(row: u8, deepest: u8) -> &'static str {
    if row == 0 {
        "前排"
    } else if row >= deepest {
        "后排"
    } else {
        "中排"
    }
}

/// 由当前波次生成敌方阵容。无波次时返回 `None`。
///
/// # 为什么编成缺失时返回 `None` 而不是"用基准向量凑一队"
///
/// 凑一队会让"配置漏了一个房"表现成"这一波敌人没有名字、没有五行、
/// 属性还正常"——一个看起来像 bug、其实像正常的状态。返回 `None`
/// 会让整备面板直接空掉，而 `Config::check_enemy_cards` 在加载期就会拦住。
#[must_use]
pub(crate) fn build_enemy_preview(
    session: &Session,
    data: &GameData,
    player_roster: &crate::board::Roster,
    enemy: &crate::enemy_pilot::EnemyPilot,
) -> Option<EnemyPreview> {
    let wave = session.wave()?;
    let enemy_pv = session.run.enemy_pv().unwrap_or(wave.enemy_pv) as f32;
    let seats = crate::state::ENEMY_SEATS;
    if seats.is_empty() {
        return None;
    }
    let per = enemy_pv / seats.len() as f32;
    // 等级与玩家**同一把尺子**：整队战力 → 等价棋手等级。
    //
    // 这里曾经是 `per / base_stats.atk`（单兵战力 ÷ 基准攻击）。它漏了
    // 玩家侧的两处除法（摊到 n 尊、以及 `player_headroom` 余量），
    // 于是整队 110 的敌人被夹成 Lv1，而 Lv18 的玩家打不过它——
    // 实机日志里就是「县衙弓手 Lv1」对「侯健 Lv18」，两边各说各话。
    // 换算只留一个出口（`run::level_of_team_pv`），面板、头顶牌、日志
    // 三处都读它，才不会有第二个口径。
    let level = crate::run::level_of_team_pv(enemy_pv, &data.rules, &data.config);
    let room_element = data.config.enemies.room_element(wave.room);
    // 房号 1..=15 → 幕 1..=3。房号是唯一真相，不另存一份 act。
    let act = (wave.room.saturating_sub(1) / 5) + 1;
    let modifier = data
        .config
        .enemies
        .act_modifiers
        .iter()
        .find(|m| m.act == act);
    let boss = data
        .config
        .enemies
        .bosses
        .iter()
        .find(|b| b.room == wave.room);

    let synth = &data.rules.synergy;
    let model = tog_core::PowerModel::from_rules(&data.rules);

    // ① 先把这一波要上场的牌取满。
    //
    // 取牌口径与 `card_at` 完全一致（按编成顺序循环取模），只是**不再**
    // 顺手把第 j 张塞进第 j 个座位——座位是"站哪儿"，牌是"谁"，
    // 两者本来就该由布阵规则连起来，而不是由数组下标连起来。
    let roster = data.config.enemy_cards.roster(wave.room)?;
    if roster.is_empty() {
        return None;
    }
    let mut picks = Vec::with_capacity(seats.len());
    for j in 0..seats.len() {
        let id = &roster[j % roster.len()];
        let card = data.config.enemy_cards.card(id)?;
        let proto = data.config.combat.prototype(card.proto)?;
        picks.push((card, proto, model.stats(per)));
    }

    // ② 排座位：射程近的、防高的、血厚的往前坐。
    let shapes: Vec<FormationShape> = picks
        .iter()
        .map(|(_, proto, stats)| FormationShape {
            range: proto.range,
            def: stats.def,
            max_hp: stats.max_hp,
        })
        .collect();
    let order = formation_order(&shapes, &seats);
    // 这一波实际用到的最后一排：站位名按它说"前/后"，不按绝对排号。
    let deepest = seats.iter().map(|s| s.0).max().unwrap_or(0);
    // 首领牌（编成第一位）走 `awake` 金身：它跟**牌**走，不跟座位走。
    // 跟座位走的话，一个射程 3 的首领被排到后排就不再是金身，
    // 而"BOSS 在不在场"是这一房的身份，不该由站位决定。
    let boss_card = roster.first().map(String::as_str);

    let mut units = Vec::with_capacity(seats.len());
    for (seat_idx, &(row, col)) in seats.iter().enumerate() {
        let (card, proto, stats) = &picks[order[seat_idx]];
        // 属性形状恒为基准向量（见文件头）。原型只借出"怎么打"的三项：
        // 射程、伤害腿（可被牌覆盖）、以及面板上的定位串。
        let element = card.element.map(|e| e.to_element()).or(room_element);
        let kind = card
            .damage
            .map_or_else(|| proto.damage.to_kind(), |d| d.to_kind());
        let func = card.func.to_func();
        // 词条：id → 规则 → 槽位（次数上限来自词条自己的 `max_stack`）。
        let mut tags = Vec::new();
        for id in &card.tags {
            if let (Some(cfg), Some(tag)) = (
                data.config.factions.tag(id),
                tog_config::factions::tag_of(id),
            ) && let Some(slot) = synth.slot(tag, cfg.max_stack)
            {
                tags.push(slot);
            }
        }
        let tag_label = tags
            .iter()
            .map(|t| t.rule.tag.name())
            .collect::<Vec<_>>()
            .join("·");
        units.push(EnemyUnit {
            // id 绑**座位**而不是牌：`id` 是"第几个站在那里的敌人"，
            // 面板、受击特效、战报都按它反查；绑牌的话同一张牌循环两次
            // 就会撞 id。
            id: crate::state::ENEMY_ID_BASE + seat_idx as u32,
            name: card.name.clone(),
            rank: card.rank,
            proto_label: tog_core::BattleRole::of(proto.range, kind, func).label(),
            proto: proto.key,
            line: line_label(row, deepest),
            tag: tag_label,
            pantheon: element.map_or_else(String::new, |e| format!("{}系", e.name())),
            art: card.art.to_art(),
            element,
            // 属性按本波 PV 摊分，形状走基准向量：牌只改"怎么打"。
            stats: *stats,
            kind,
            func: Some(func),
            tags,
            level,
            awake: boss_card == Some(card.id.as_str()) && boss.is_some(),
            // 合成成长由下面的 `apply_growth` 统一兑现：它要读账本、
            // 还要按等级表把属性抬一遍，塞进这个字面量会让两处各算一遍。
            awake_from_merge: false,
            merges: 0,
            card_id: card.id.clone(),
            pv: per,
            row,
            col,
            range: proto.range,
            note: card.note.clone(),
            ai: crate::enemy_ai::EnemyBuff::default(),
        });
    }

    // ── 敌方棋手落子 ──
    //
    // 放在编成之后、封装预览之前：AI 只改动属性与词条，不改站位与身份。
    // "谁站哪儿"仍由 `formation_order` 决定，"他是谁"仍由敌将牌决定。
    //
    // 先结算**成长**（同名卡合成 → 等级 → 觉醒），再兑现**这一回合打的牌**：
    // 前者是这尊敌人自己攒出来的，后者是棋手这一手打出去的。顺序反过来
    // 不会算出不同的数（都在同一组线性属性上做乘法），但 `apply` 结尾那句
    // "PV 按兑现后的属性反算"会漏掉成长那一份，面板就会报一个小了的"敌 N"。
    let growth = crate::enemy_ai::apply_growth(&mut units, data, enemy);
    let situation = crate::enemy_ai::read_situation(player_roster, data);
    let plan = tog_core::enemy_ai::plan(
        &data.config.enemy_ai.levels(),
        &data.config.enemy_ai.tactics(),
        &crate::enemy_ai::catalog(&data.config),
        enemy.level(),
        situation,
    );
    // 只取"加成了多少"与"打了哪几张"。等级不在这里带出去：面板与日志都读
    // `enemy.summary()`（账本现算），两处各存一份 Lv 迟早会写出两个数。
    // `p.level` 与 `enemy.level()` 恒等——前者就是后者查表得来的。
    let (ai_power_pct, situation, ai_cards) = match plan {
        Some(p) => {
            let cards = crate::enemy_ai::apply(&p, data, &mut units);
            (p.power_pct, p.situation, cards)
        }
        // 账本等级必在表内（表覆盖 1..=MAX_LEVEL），走不到这里。
        // 真走到了也宁可"没有加成"而不是"按 1 级给一整套牌"。
        None => (0, situation, Vec::new()),
    };
    // 战力与等级**最后才算**，都按"所有加成落定之后"的属性。
    //
    // # 战力：按各自的**自己原型**反算
    //
    // 原先 `apply` 里用战士原型当锚，`with_kind(Magical)` 之后分母是
    // `战士.mag == 0`，被 `EPSILON` 除出 **3.0e10**：实机房 3 的「老都管」
    // 让面板写着「总战力 73953968128」「Lv999」，而它还真的触发了碾压
    //（`Unit::level` 参与碾压判定）。返算现在归 [`crate::enemy_ai::pv_of_unit`]，
    // 用各自原型当锚，法术单位的 PV 回到 `per` 附近。
    //
    // # 等级：两个口径取大值
    //
    // ① **按战力反查**（主口径）：所有加成落定后，按"整队口径"反查一次——
    //    `u.pv × 队数`，因为玩家的等级是按整队 PV 定的（`god_pv` 会把整队
    //    摊到 n 尊）。这是"等级是结果的标签"，玩家看到「Lv1 弓手打赢我 Lv18」
    //    的那次就是这么修的。
    //
    // ② **设计等级 + 成长**（下限）：`apply_growth` / `grade_up` 已经按
    //    "合成 × same_name_levels"、"传法 +3 级"把 `u.level` 抬过，属性也是
    //    照这个等级抬的。它是**加法承诺**，与玩家侧「同名卡 +8 级」同一条规则。
    //
    // # 为什么必须有 ②
    //
    // ① 在锚点附近会被等级下限夹平：房 1 重打两次后整队只有 77 PV，任何
    // 一尊都反查成 Lv1——包括**已经合成觉醒**的那尊。于是头顶牌出现
    // 「步兵 ★ Lv1」：★ 说它长了，Lv 说它没长。这不是数值问题，是面板
    // 自相矛盾。② 保证"成长至少体现在等级上"，而 ① 保证"等级仍然反映
    // 真实强度"，两者取大：成长永远看得见，强度永远不作假。
    //
    // 取大而不是直接换成 ②：棋手打出的 +35% 只改属性、不改等级，
    // 若等级只认 ②，"敌棋手 +35%" 在 Lv 上就完全消失了。
    let units_n = units.len().max(1) as f32;
    let lo = data.rules.level.range().min;
    let hi = data.rules.level.range().max;
    for u in &mut units {
        u.pv = crate::enemy_ai::pv_of_unit(u, data);
        let by_power = crate::run::level_of_team_pv(u.pv * units_n, &data.rules, &data.config);
        // ② 的下限来自 `apply_growth` / `grade_up` 已经写进 `u.level` 的那个数。
        u.level = by_power.max(u.level.clamp(lo, hi));
    }
    let total_pv = units.iter().map(|u| u.pv).sum();

    Some(EnemyPreview {
        room: wave.room,
        units,
        total_pv,
        act_name: modifier.map_or_else(String::new, |m| m.name.clone()),
        act_desc: modifier.map_or_else(String::new, |m| m.desc.clone()),
        boss_name: boss.map(|b| b.name.clone()),
        boss_mechanic: boss.map(|b| b.mechanic.clone()),
        ai_power_pct,
        ai_situation: situation,
        ai_cards,
        ai_summary: enemy.summary(&data.config),
        grown: growth,
    })
}

/// 在切进整备 / 切进战斗时重建预览。
///
/// 两个入口都挂：整备期要给玩家看，战斗期要保证魔改 `TOG_AUTOBATTLE`
/// 跳过整备时也有数据。同一份逻辑跑两次比「只在整备期生成」更安全，
/// 代价是一次几十微秒的查表。
pub(crate) fn prepare_enemy_preview(
    session: Res<Session>,
    data: Res<GameData>,
    pilot: Res<crate::pilot::Pilot>,
    roster: Res<crate::board::Roster>,
    enemy: Res<crate::enemy_pilot::EnemyPilot>,
    mut preview: ResMut<EnemyPreview>,
    // 上一次真正打印出去的那几行。见 `PreviewLog`。
    mut log: ResMut<PreviewLog>,
) {
    match build_enemy_preview(&session, &data, &roster, &enemy) {
        Some(next) => {
            // 同一份敌情只打印一次。
            //
            // 这个函数挂在 `OnEnter(Ready)` 与 `OnEnter(Battle)` **两处**，
            // 而这两处之间存在来回切换的可能（阵容为空时 `begin_battle`
            // 会把状态推回 `Ready`，自动路径下一帧又推进来）。没有这道闸，
            // 一次抖动就变成每帧一行敌情——而它看起来只是"日志有点多"，
            // 真正的症状是那个循环本身。
            //
            // # 为什么判据是"打印出来的文本"（2026-12-08 实机）
            //
            // 原本靠一个 `PreviewKey`（房 + 波 + 战力）判断"这一波有没有变"。
            // 它被打穿了：重打折扣让同一个房在两次弹跳里给出 162 / 137 两个数，
            // key 每帧都在变，闸形同虚设，日志刷成两行交替。
            //
            // 现在直接比**要打印的文本**：文本没变就不打。这比给 key 再加字段稳，
            // 因为它不会漏掉将来新加进日志的任何一项。
            //
            // 日志按**座位顺序**打印，并带站位与射程：布阵规则改完之后，
            // "谁站前排"是唯一能在无人值守日志里核对的东西——
            // 只打名字的话，排序对错在日志上完全看不出来。
            //
            // 合成过的牌带 `★` 与次数：需求要的是"敌方会合成、会变强"，
            // 而单测只能证明账本算对了，实机上它到底有没有长到单位身上，
            // 只有这一行能答。玩家等级一并报出，两边的 `Lv` 才是可对照的。
            let names: Vec<String> = next
                .units
                .iter()
                .map(|u| {
                    let star = if u.awake_from_merge { "★" } else { "" };
                    let merge = if u.merges > 0 {
                        format!("·合{}", u.merges)
                    } else {
                        String::new()
                    };
                    format!(
                        "{}{star} Lv{}[{}/{}/射{}]{merge}",
                        u.name, u.level, u.line, u.proto_label, u.range
                    )
                })
                .collect();
            // 成长与打牌各记一笔：成长是"对面自己攒出来的"，
            // 出牌是"这一手打出去的"。混成一行之后，玩家分不清
            // 对面是靠积累还是靠这一波的运气。
            //
            // 三行各用各的去重键。共用一个键的后果是实机看到的：
            // "总战力"会随重打折扣在 162 / 137 之间抖，于是同一句
            // "步兵 合1 → Lv9"和同一行"敌棋手 Lv2 · 1/13"被反复重印，
            // 而它们其实一个字都没变。
            let grown = next.grown.join(" / ");
            if !grown.is_empty() && grown != log.grown {
                println!("▶ 敌将成长：{grown}");
                log.grown.clone_from(&grown);
            }
            let text = format!(
                "▶ 敌情：房 {} · {} 尊 · 总战力 {:.0} · 幕「{}」 · {}",
                next.room,
                next.units.len(),
                next.total_pv,
                next.act_name,
                names.join(" / ")
            );
            if text != log.enemy {
                println!("{text}");
                log.enemy.clone_from(&text);
            }
            let text = format!(
                "▶ 敌棋手：{} · 玩家 Lv{} · +{}% · 应对「{}」 · 牌 {}",
                next.ai_summary,
                pilot.level(),
                next.ai_power_pct,
                crate::enemy_ai::situation_name(next.ai_situation),
                if next.ai_cards.is_empty() {
                    "—".to_string()
                } else {
                    next.ai_cards.join(" / ")
                }
            );
            if text != log.pilot {
                println!("{text}");
                log.pilot.clone_from(&text);
            }
            *preview = next;
        }
        None => *preview = EnemyPreview::default(),
    }
}
