//! 什么时候刷、怎么刷。
//!
//! 两段：[`hud_dirty`] 只回答"要不要重画"（比缓存，不拼串），
//! [`refresh_hud`] 才拼串并写回。分开的价值是前者可以被单测，
//! 而后者是纯穷举——**它长是因为要显示的东西多，不是因为耦合**。

use super::*;

/// HUD 什么时候需要重画。
///
/// # 为什么不能"有变化才跑"
///
/// `refresh_hud` 每帧要拼 8 段字符串（全队名单里每尊还要 `pad_display` 一次），
/// 而缓存只挡住了**写入** `Text`、没挡住**构造**。`Ready` 是玩家停留最久的
/// 状态，空闲时这份构造每秒白跑 60 遍——而它换来的只是"跟上一帧比一次字符串"。
///
/// # 交战中为什么必须每帧跑
///
/// 状态行里挂着 `elapsed` 与血线百分比，这两个数每帧都在变。
/// 判据放在这里而不是拆成六个 `run_if`：条件只有一个入口，
/// 漏判的后果是"HUD 卡住不动"，而漏判一处的地方只有一个。
// 8 个形参：每一个都是"重画依赖的资源"，收进 `SystemParam` 只是把同样 8 行
// 挪到别处，还多一层要跟着资源列表维护的样板。而这里的形参**就是**判据本身。
#[allow(clippy::too_many_arguments)]
pub(crate) fn hud_dirty(
    state: Res<State<AppState>>,
    phase: Option<Res<State<TurnPhase>>>,
    roster: Res<Roster>,
    log: Res<BattleLog>,
    gear: Option<Res<GearPool>>,
    forge: Option<Res<crate::forge::Forge>>,
    session: Option<Res<BattleSession>>,
    run: Option<Res<crate::run::Session>>,
) -> bool {
    if *state.get() == AppState::Battle {
        return true;
    }
    // 进出战斗时 `BattleSession` 会被插入/移除，而那一刻状态一定也变了，
    // 所以不必单独记"这个资源刚才在不在"。
    state.is_changed()
        || phase.as_ref().is_some_and(|p| p.is_changed())
        || roster.is_changed()
        || log.is_changed()
        || gear.as_ref().is_some_and(|g| g.is_changed())
        || forge.as_ref().is_some_and(|f| f.is_changed())
        || session.as_ref().is_some_and(|s| s.is_changed())
        || run.as_ref().is_some_and(|r| r.is_changed())
}

/// 每帧重建六个格子的文本，内容没变就不写。
///
/// 为什么不拆成六个只在"数据变了"时才跑的系统：Bevy 的 `is_changed` 会在
/// `ResMut` 被借用时置位，而"选中变化""日志追加""状态切换"的触发源分散在三个模块里，
/// 与其维护六条脆弱的 run condition，不如比一次字符串——一帧六次比较，
/// 比一次文本重排便宜得多。
pub(crate) fn refresh_hud(
    world: HudWorld,
    mut cache: ResMut<HudCache>,
    mut texts: Query<(&HudSlot, &mut Text)>,
) {
    // 拆开只读包：字段名与原来的局部名对齐（`battle` / `run` 两个字段
    // 在这里叫 `session` / `run_session`，因为正文里的 "session" 历来指当前这一场）。
    let HudWorld {
        data,
        roster,
        gear,
        forge,
        log,
        state,
        phase,
        battle: session,
        run: run_session,
        enemy_preview,
        route,
    } = world;
    let rules = &data.rules;

    // ① 顶栏主行：阶段 + 当前战况
    let stage = match state.get() {
        // 菜单全屏盖住 HUD，玩家看不到这几行——但 `probe_ui` 与截图会读，
        // 所以给一个诚实的值，而不是让它显示上一帧的"整备"。
        AppState::Menu => "未开局",
        AppState::Intro => "序章",
        AppState::Ready => "整备",
        AppState::Battle => match phase.as_ref().map(|p| *p.get()) {
            Some(TurnPhase::Intro) => "交战 · 布阵",
            Some(TurnPhase::Running) => "交战",
            _ => "交战 · 结算",
        },
        AppState::Reward => "战后",
        AppState::Map => "地图",
        AppState::RunOver => "一局结束",
    };
    let mut status = format!("【{stage}】");
    // 进度行放在最前：它是玩家唯一能确认"这一局走到哪了"的地方。
    // 没有它，第 3 波和第 7 波在画面上完全一样——而这正是这一个版本
    // 最需要被看见的差别。
    if let Some(run) = run_session.as_ref() {
        // 进度读 `route::progress_label`，**不读** `Session` 里那份：
        // 一局的形状现在由玩家选（`route`），而 `Session::plan` 只是
        // 默认路线。两套口径并存的症状是"地图上位次 4、HUD 第 9 波"，
        // 而两个数各自都对——只是属于两条不同的路。
        status.push_str(&format!(
            "   {}   香火 {}   全队 +{} 级",
            crate::route::progress_label(run, &route),
            run.run.faith(),
            run.run.level()
        ));
        // 棋手血：这一局**唯一的止步判据**（神火只是重打的折扣）。
        //
        // 只在开了血量（`life_max > 0`）时显示：没开的话那个 0/0 会让玩家
        // 以为自己已经死了，而实际上这一局按旧口径在跑。
        if run.run.life_max() > 0 {
            status.push_str(&format!("   血 {}/{}", run.run.life(), run.run.life_max()));
        }
        // 神火只有"还剩几点"这一个事实，但它是**这局唯一的容错预算**：
        // 不显示的话，玩家在第 3 次输掉时才发现"原来已经没得退了"，
        // 而那时候他前面每一次失败都可以更谨慎地花。
        //
        // 圈数取 `flame_max()`（上限）而不是起手值：`flame.initial = 3`、上限 5 时
        // 开局画 `●●●○○`——那两个空心圈就是"还能再添两点"。
        // 画 3 个圈的话，添薪成功那一刻会凭空多出两个圈，看起来像 bug 而不像奖励。
        let left = run.run.flame();
        let max = run.run.flame_max();
        if max > 0 {
            let marks: String = (0..max).map(|i| if i < left { "●" } else { "○" }).collect();
            status.push_str(&format!("   神火 {marks}"));
        }
        // 薪火：神火的**收入端**。
        //
        // 只在"能添薪"（上限比起手高）时才显示——不显示一种永远用不上的资源，
        // 比显示了让玩家去攒它更好。攒够时多写一句"按 H 添薪"：
        // 这个按键没有任何卡面或按钮提示它存在，而"攒满了却不知道能按"，
        // 会让整套机制在玩家眼里等于不存在。
        let flame_cfg = &data.config.rooms.flame;
        if flame_cfg.ember_per_ignite > 0 && flame_cfg.cap() > flame_cfg.initial {
            let ember = run.run.ember();
            let need = flame_cfg.ember_per_ignite;
            let mut line = format!("   薪火 {ember}/{need}");
            if ember >= need {
                // 火满时添薪只剩"折香火"这一支。把按键写在它旁边，
                // 而不是让玩家按下去才发现火满——那是一句迟到的解释。
                line.push_str(if run.run.flame() >= run.run.flame_max() {
                    " · H 折香火"
                } else {
                    " · H 添薪"
                });
            }
            // 助燃的提示只在**按了真会成**时出现：薪火够、场上有核心、
            // 这一房还没烧过。三个条件缺一个，按下去就是一条失败提示，
            // 而玩家会把它读成"这个键坏了"。
            let room = run.run.current().map(|w| w.room);
            let core = roster.gods().iter().any(|g| g.is_core);
            let fresh = room.is_none_or(|r| !forge.burned(r));
            if flame_cfg.ember_per_burn > 0 && ember >= flame_cfg.ember_per_burn && core && fresh {
                line.push_str(" · J 助燃");
            }
            status.push_str(&line);
        }
    }
    // 合成契约：攒到第几次。
    //
    // 没有这一行，玩家只能靠"手牌栏突然多了一张锦囊"才知道这条规矩，
    // 而那时他已经错过两次合成——第三次才看见，等于第一次是白合的。
    // 与薪火行同级而不是塞进提示行：它和薪火一样，是**可以被攒起来的资源**。
    let pact_need = data.config.shop.pools.pact_need;
    if pact_need > 0 {
        let pact = roster.book.pact();
        // 满了就写"下一张合成即得"，比写 `3/3` 更有下一步感。
        let tail = if pact + 1 >= pact_need {
            " · 再合 1 次得锦囊"
        } else {
            ""
        };
        status.push_str(&format!("   合成 {pact}/{pact_need}{tail}"));
    }
    if let Some(s) = &session {
        status.push_str(&format!(
            "   敌 {:.0}   我方 {:.0}   {:.1}s   血线 {:.0}%",
            s.enemy_pv,
            s.player_pv,
            s.battle.elapsed,
            s.battle.hp_ratio(Side::Player) * 100.0
        ));
    } else {
        status.push_str(&format!("   {} 胜 / {} 场", log.wins, log.fights));
    }

    // 布阵是这一版的主交互，放在提示行最前——玩家第一次打开游戏时，
    // "怎么让手里那张牌上场"是唯一会卡住他的问题。
    //
    // 分阶段给提示：交战中还挂着"点击布阵"，玩家会以为战斗里也能补人。
    let hint = match state.get() {
        // 空串而不是"点新游戏"：那句话说在菜单上，菜单自己有按钮。
        AppState::Menu => String::new(),
        // 序章自己的面板会写"按任意键"：这里重复一遍就变成两处真值，
        // 改一处漏一处。HUD 在片头期间被全屏面板盖住，本来也看不见。
        AppState::Intro => String::new(),
        // 空棋盘是第一分钟唯一会卡住人的状态，提示必须回答"下一步点哪里"，
        // 而不是先罗列全部按键。
        AppState::Ready if roster.gods().is_empty() => format!(
            "棋盘是空的 · 点下方手牌 → 再点己方格布阵（{} 个阵位）",
            roster.capacity
        ),
        AppState::Ready => format!(
            "点手牌 → 点己方格布阵 · 双击同名卡合成 · B 商店 · 空格/开战 开打（{}/{}）",
            roster.gods().len(),
            roster.capacity
        ),
        AppState::Battle => "交战中 · 空格 继续".to_string(),
        // 本房还有波就接着打，本房打完才上地图——与 `state::after_reward`
        // 同一条判据。这里只是把它说出来，判据不在 UI 里。
        AppState::Reward
            if run_session
                .as_ref()
                .is_some_and(|s| s.run.current().is_some()) =>
        {
            "空格 → 本房下一波".to_string()
        }
        AppState::Reward => "空格 → 地图，选下一条路".to_string(),
        // 地图的按键提示归地图面板自己写（`route::refresh_map`）：
        // 那个面板知道这一位有几条路，这里只知道"现在是地图"。
        AppState::Map => String::new(),
        AppState::RunOver => "这一局结束 · R 重开".to_string(),
    };

    // ② 选中卡片：标题单独上强调色
    let (title, card) = roster.gods().get(roster.selected).map_or_else(
        || {
            (
                "（空阵容）".to_string(),
                "点击手牌，再点己方格布阵".to_string(),
            )
        },
        |g| {
            (
                format!("{}（{}系）", g.name, g.pantheon.name),
                god_card(g, rules),
            )
        },
    );

    // ③ 全队
    //
    // 装备名跟着神名一起列，每神一行。**不另开一块"装备区"**：
    // 装备的价值是"这尊神变强了多少"，脱离神去单独看一张装备表，
    // 玩家就得自己在脑子里做一次配对——而配对正是他刚才做的决定。
    //
    // 铸造台那一行放在最前：它回答"我现在能做什么"，而全队名单回答
    // "我现在有什么"。玩家在整备页的下一步动作（按 F 铸、按 T 升、
    // 按 G 穿）全都由这一行决定；没有它，F/T/G 三个键只能靠猜。
    let mut team = format!(
        "铸造台 {}（拥有 {} 件 · 上身 {} PV）\n全队 {}/{}\n",
        forge.label(&data),
        gear.owned_count(),
        gear.pv_total(&data.config.equipment.pv_by_tier),
        roster.gods().len(),
        roster.capacity
    );
    for (i, g) in roster.gods().iter().enumerate() {
        // 用 ASCII 的 `>` 而不是 `▶`：后者会被系统按彩色 emoji 渲染，在深色面板上很刺眼。
        let mark = if i == roster.selected { ">" } else { " " };
        team.push_str(&format!(
            "{mark} {} Lv{:<3} ×{:<5.2} {}\n",
            pad_display(&g.name, 7),
            g.level,
            rules.level.mult(g.level),
            rules.grades.name(g.level)
        ));
        let worn = gear.describe(g.id);
        if worn != "—" {
            team.push_str(&format!("    └ {worn}\n"));
        }
    }

    // ④ 战报
    let mut lines = String::new();
    if log.lines.is_empty() {
        lines.push_str("（还没有交战记录）");
    } else {
        // 战报按**视觉行数**截断，不按条目数。
        //
        // `BattleLog::CAP` 限的是条目（9 条），但一条战报能折成三行
        // （"…最重一击 301 打在单位 102" 这类），九条最长能折出二十多行。
        // 面板是从 `top: 228` 往下长的绝对定位节点，长出去就把最后一行
        // 切成一半——**半行字比没有字更难看**，而且它看起来像渲染坏了。
        //
        // 代价是"最旧的几条在地板上看不到"，这没关系：它们本来就会被
        // `CAP` 丢掉，且玩家看战报永远从最新一条往下读。
        let mut used = 0;
        let mut shown: Vec<&str> = Vec::new();
        for l in &log.lines {
            let n = visual_lines(l);
            // 留一行给"还有 N 条"那句，否则截断本身又会顶出去。
            if used + n > LOG_VISUAL_LINES - 1 && !shown.is_empty() {
                break;
            }
            used += n;
            shown.push(l);
        }
        let folded = log.lines.len() - shown.len();
        lines.push_str(&shown.join("\n"));
        if folded > 0 {
            lines.push_str(&format!("\n… 还有 {folded} 条更早的"));
        }
    }

    // ⑤ 开战按钮：只写"现在点它会怎样"，不写解释。
    //    空阵容的提示在点击时给（那时玩家才需要被教），按钮上只保留事实。
    let battle = match state.get() {
        AppState::Menu => "未开局".to_string(),
        AppState::Intro => "序章".to_string(),
        AppState::Ready if roster.gods().is_empty() => "开战 · 空阵容".to_string(),
        AppState::Ready => format!("开战 · {}/{}", roster.gods().len(), roster.capacity),
        AppState::Battle => "交战中…".to_string(),
        AppState::Reward => "战后 · 空格继续".to_string(),
        // 地图上那个按钮不是"开战"，是"选路"——写"开战"会让玩家以为
        // 地图上的两条路只是换个地方打同一场仗。
        AppState::Map => "选路 …".to_string(),
        AppState::RunOver => "一局结束".to_string(),
    };

    // ⑥ 敌情。
    //
    // 只在整备阶段显示：交战里顶栏已经有实时的"敌 / 我方 / 血线"，
    // 再挂一块预估就是同一件事说两遍，而且两处的数会不一致
    // （预估按开战前的布阵算，交战中有人倒下它就不该再变）。
    //
    // 已结束的局显示空串而不是留着最后一个数：一局打完还挂着"劣势"，
    // 玩家会以为下一局还是这个敌人。
    let enemy = match (state.get(), run_session.as_deref()) {
        (AppState::Ready, Some(s)) => {
            s.enemy_preview(&roster, rules, &data.config)
                .map_or_else(String::new, |p| {
                    // 四行封顶：敌/我 → 三档 → 羁绊 → 相克。
                    //
                    // 羁绊必须显示出来，否则"凑三尊同一行 +6%"是玩家永远发现不了的规则——
                    // 而它正是这一版给"要不要买第二尊金系"这个决策唯一的正反馈。
                    // 相克同理：它是 ±15% 的乘区，但在战斗里只表现为血条快慢，
                    // 面板不写，玩家只能靠猜。
                    //
                    // 后两行没有内容时都留空串，不写"无羁绊"/"无相克"：
                    // 常驻面板上写着"无"，玩家会以为那是一个坏掉的开关。
                    let mut t = format!("{}\n{}", p.label(), p.verdict.name());
                    if !p.resonance.is_empty() {
                        t.push('\n');
                        t.push_str(&p.resonance);
                    }
                    if !p.counter.is_empty() {
                        t.push('\n');
                        t.push_str(&p.counter);
                    }
                    // 具名阵容：这三个名字就是棋盘上悬浮可查的三尊。
                    // 不写"敌兵 1/2/3"——玩家要能对着名字规划站位与相克。
                    //
                    // `★` 只标**合成觉醒**（`awake_from_merge`），不标 BOSS：
                    // BOSS 的金身是这一房的身份，不影响属性；合成来的金身
                    // 真的乘了 `awake_pv_mult`。两者混成一个星号，玩家会以为
                    // "打 BOSS 那一波敌人更硬"，而它其实只是换了个名字。
                    if !enemy_preview.units.is_empty() {
                        let lineup = enemy_preview
                            .units
                            .iter()
                            .map(|u| {
                                let star = if u.awake_from_merge { "★" } else { "" };
                                let merge = if u.merges > 0 {
                                    format!(" 合{}", u.merges)
                                } else {
                                    String::new()
                                };
                                format!("{}{star} Lv{}{merge}", u.name, u.level)
                            })
                            .collect::<Vec<_>>()
                            .join(" · ");
                        t.push('\n');
                        t.push_str(&lineup);
                    }
                    // 敌方棋手必须露脸：只报"敌 300"而不报他几级、出了什么牌，
                    // 玩家会把 AI 的成长读成"关卡暗改数值"。这两行是明账。
                    //
                    // 摘要里带"已买 N 体力 · 合成 N 次"：对面和玩家用的是
                    // 同一套经验系统，玩家该能看见它也在攒、也在合。
                    t.push('\n');
                    t.push_str(&format!(
                        "敌棋手 {} +{}% · {}",
                        enemy_preview.ai_summary,
                        enemy_preview.ai_power_pct,
                        crate::enemy_ai::situation_name(enemy_preview.ai_situation)
                    ));
                    if !enemy_preview.ai_cards.is_empty() {
                        t.push('\n');
                        t.push_str(&format!("敌牌 {}", enemy_preview.ai_cards.join("·")));
                    }
                    t
                })
        }
        _ => String::new(),
    };

    let fresh = [status, hint, title, card, team, lines, battle, enemy];
    for (slot, mut text) in &mut texts {
        let i = slot.index();
        if cache.0[i] == fresh[i] {
            continue;
        }
        // 两份数据一次拷贝：`text.0` 需要的是自己的一份 `String`，
        // 缓存需要的也是。原先 `fresh[i].clone()` 多分配了一次，
        // 而 `clone_from` 会复用已有缓冲——这里已经是热路径了。
        cache.0[i].clone_from(&fresh[i]);
        text.0.clone_from(&cache.0[i]);
    }
}
