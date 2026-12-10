//! settle —— 战斗出结果之后：胜负判定、战利品、装备与香火结算。
//!
//! 它是全项目最长的一条纯逻辑，也是"一次算完、不许中途读世界"的唯一一处。

use super::*;
/// 战斗出结果：扣血、写战报、推进单局、写结算单、转入结算/地图/结局。
///
/// # 三个出口，判据各不相同
///
/// | 出口 | 判据 | 屏 |
/// |---|---|---|
/// | `Ready`（重打） | `Step::retried` | 无（直接回整备） |
/// | `Reward` | 赢了且地图后面还有位次 | 战果结算 |
/// | `RunOver` | 血尽 / 路线走完 | 结局结算 |
///
/// **重打不进结算屏**：那一波什么都没换来，让玩家在空账单上按一次空格
/// 等于多收一次过路费。但重打**要写结算单**——血量与神火是"我还能输几次"
/// 的唯一观测面。
pub(crate) fn settle_battle(
    battle: Res<BattleSession>,
    data: Res<GameData>,
    mut table: Table,
    mut settlement: ResMut<crate::settle::Settlement>,
    mut next: ResMut<NextState<AppState>>,
) {
    let Some(result) = battle.battle.result else {
        return;
    };
    let won = battle.battle.player_won();
    let hp = battle.battle.hp_ratio(Side::Player) * 100.0;
    let secs = battle.battle.elapsed;
    // 烧火之前先记一笔：`settle_loss` 只在有火时才烧，
    // 于是"神火 -1"这句话到底成不成立，只能拿结算前后的差去问。
    let flame_before = table.session.run.flame();
    // 这一场的结算单，边算边往里塞。攒在本地而不是直接写资源：
    // 出口有三条（重打 / 战果 / 结局），三条的标题与提示语各不相同，
    // 而明细是同一份——先攒、后按出口补齐另外三样，才不会写出
    // "重打的标题配着战果的明细"那种中间态。
    let mut rows: Vec<String> = Vec::new();

    table.log.fights += 1;
    if won {
        table.log.wins += 1;
    }

    let how = match result {
        BattleResult::Annihilation(side) => match side {
            Side::Player => "全歼敌方",
            Side::Enemy => "我方全灭",
        },
        BattleResult::Timeout(None) => "超时平局",
        BattleResult::Timeout(Some(_)) => "超时判血",
    };
    // 战报要能回答"我为什么输"：谁挨得最重，比一句"失败"有用
    let (victim, dmg) = heaviest_hit(&battle.battle.log);
    table.log.push(format!(
        "{} 房 {} · {} · {:.1}s · 血线 {:.0}% · 最重一击 {:.0} 打在单位 {}",
        // 不用 ✔ / ✖ / ▶：U+2714 这一类会被系统按彩色 emoji 渲染，
        // 一块蓝底白勾贴在深色面板上非常刺眼。ASCII 记号没有这个问题。
        if won { "[胜]" } else { "[败]" },
        battle.room,
        how,
        secs,
        hp,
        dmg,
        victim
    ));

    // 装备触发次数。条件效果的强度全靠"一局触发几次"，而这个数在战报里
    // 看不到的话，玩家只会觉得"这件装备好像有点用"——
    // 那和"它其实一次没触发"是两种完全不同的体验，长得却一模一样。
    //
    // 从下标 1 起算：下标 0 是这尊神自己的战技（见 `with_gear`），
    // 把它算进来，一件装备没穿上时也会报出一个漂亮的数字。**不是**四舍五入的偏差，
    // 是让"装备没生效"彻底没有观测面——这个 bug 就这样躲过了一整局实机。
    let procs: u32 = battle
        .battle
        .units
        .iter()
        .filter(|u| u.side == Side::Player)
        .map(|u| u.gear.fired_since(1))
        .sum();
    if procs > 0 {
        table.log.push(format!("> 装备触发 {procs} 次"));
    }

    // 走位次数。射程上线后"这一场冲了几步"是一个真实发生的机制，
    // 不留数字的话它只会表现为"输出好像低了一点"——而那个症状
    // 与"这一波敌人更肉"完全无法区分。
    let steps = battle
        .battle
        .log
        .iter()
        .filter(|e| matches!(e, tog_core::combat::BattleEvent::Advance { .. }))
        .count();
    if steps > 0 {
        table.log.push(format!("> 走位 {steps} 次"));
    }

    // 阵亡数。规则层每波从 `Roster` 重建单位（等级/觉醒/装备/词条全保留），
    // 所以"死了"只属于这一场。但这句话必须写在玩家看得见的地方：
    // 下一波英雄满血站回阵位时，没有这一行，玩家只会怀疑是"复活 bug"。
    let down = battle
        .battle
        .units
        .iter()
        .filter(|u| u.side == Side::Player && !u.alive)
        .count();
    if down > 0 {
        table.log.push(format!(
            "> 阵亡 {down} 尊 · 下一波满血复活（等级/装备/词条保留）"
        ));
    }

    // 元素反应。三种分开数：爆发/蒸发是进攻成果，滋生是续航，混成一个数字
    // 会让玩家读到"发生了 7 次反应"却不知道自己赢在哪。
    //
    // 只数**我方出手引出的**反应：敌人之间也会反应，而那与"我的队伍配得怎样"
    // 无关，混进来会让玩家把一场惨败里的敌方内战读成自己的战绩。
    let mut burst = 0usize;
    let mut vapor = 0usize;
    let mut nurture = 0usize;
    for e in &battle.battle.log {
        if let tog_core::combat::BattleEvent::Reaction { side, kind, .. } = e
            && *side == Side::Player
        {
            match kind {
                tog_core::combat::ReactionKind::Burst => burst += 1,
                tog_core::combat::ReactionKind::Vaporize => vapor += 1,
                tog_core::combat::ReactionKind::Nurture => nurture += 1,
                tog_core::combat::ReactionKind::Attach => {}
            }
        }
    }
    if burst + vapor + nurture > 0 {
        table.log.push(format!(
            "> 五行反应：爆发 {burst} · 蒸发 {vapor} · 滋生 {nurture}"
        ));
    }

    // 金身也要留一笔。觉醒是这一局最重的正反馈，而它的表现只有一块金冠和
    // 一条四秒就消失的提示——不留进战报，玩家事后只能记得"好像闪过一下"。
    let awake = table.roster.book.awake_count();
    if awake > 0 {
        table.log.push(format!("> 金身 {awake} 尊"));
    }
    if procs > 0 || awake > 0 || steps > 0 || burst + vapor + nurture > 0 {
        // 这两样写在结算单的同一行：它们都是"这一场我的装备/觉醒有没有在工作"，
        // 分两行会让单子长到玩家不再读第三行。
        let mut parts: Vec<String> = Vec::new();
        if procs > 0 {
            parts.push(format!("装备触发 {procs} 次"));
        }
        if awake > 0 {
            parts.push(format!("金身 {awake} 尊"));
        }
        if steps > 0 {
            parts.push(format!("走位 {steps} 步"));
        }
        // 反应单独一项：它回答的是"我的五行配得对不对"，与前两项不是同一类事。
        let reactions = burst + vapor + nurture;
        if reactions > 0 {
            parts.push(format!("五行反应 {reactions} 次"));
        }
        rows.push(format!("发威　{}", parts.join(" · ")));
    }
    if down > 0 {
        // 与"发威"分开一行：那是收获，这是代价，混在一行会让玩家
        // 把"阵亡 3 尊"读成"这波赚了 3 尊"。
        rows.push(format!("阵亡　{down} 尊 · 下一波满血复活"));
    }

    // ── 挨打先记账 ──
    //
    // 顺序不能反：`settle` 的第一件事就是看 `Run::life`——血尽是止步的唯一判据。
    // 先 settle 再扣血的话，"把血打光的那一场"会先被判成"还能打"，
    // 于是玩家会拿到一次回整备的机会，而血条已经是 0。
    //
    // 伤害量取决于**敌方剩多少血**：被压着打（敌人几乎满血）最重，
    // 险败（敌人也只剩一口气）最轻。两个数写在 `rooms.ron` 的 `life` 段。
    if !won {
        let foe_hp = battle.battle.hp_ratio(Side::Enemy);
        let dmg = data.config.rooms.life.damage_for(foe_hp);
        let applied = table.session.run.hurt(dmg);
        if applied > 0 {
            let line = format!(
                "受创　-{applied} · 棋手血 {}/{}",
                table.session.run.life(),
                table.session.run.life_max()
            );
            table.log.push(format!("> {line}"));
            rows.push(line);
        }
    }

    // ── 推进单局 ──
    //
    // 顺序不能反：先 settle 拿到新等级，再把等级写进阵容。
    // 反过来会让"这一波刚涨的等级"晚一波才生效，而玩家在战报上看到的是
    // 新等级、下一场打的却是旧数值——最难受的一类不一致。
    let step = table.session.run.settle(won);
    crate::run::apply_levels(&mut table.roster, &table.session, &data.rules);

    // 把"下一回合是第几回合"记下来，**就在这一刻**。
    //
    // 为什么必须在这里写：`battle.wave_no` 是开战那一刻记死的波次（见该字段的
    // 注释），+1 就是刚推进到的回合；而 `BattleSession` 会在 `OnExit(Battle)`
    // 被 `cleanup_battle` 删掉，发经验的地方却在 `OnExit(Reward)`——晚了一步。
    // 也不能改读 `Run::wave_no()`：清完房、下一房还没装进来的那一帧，
    // 它被 `min(len)` 钳在最后一波上，过地图的那一回合会静默少发一次经验。
    //
    // 输了（`retried`）写 `None`：重打的是同一波，发经验会让"故意输"变成最优解。
    table.session.round_no = if step.retried {
        None
    } else {
        u8::try_from(battle.wave_no + 1).ok()
    };

    if step.faith_gained > 0 {
        let lv = table.session.run.level();
        // 倍率按**香火档位**查（那是配平量），加成只报"全队 +N 级"。
        // 拿加成去查 mult 会得到 2 级对应的 1.01，而实际英雄是十几级，玩家一对数就发现不对。
        let tier = table.session.run.faith_tier();
        let mut line = format!(
            "> 香火 +{} · 全队 +{lv} 级（档位 Lv{tier} ×{:.2}）",
            step.faith_gained,
            data.rules.level.mult(tier)
        );
        if step.leveled_up() {
            line.push_str(&format!(
                "（加成 +{} 级）",
                step.level_after - step.level_before
            ));
        }
        table.log.push(line);
        // 结算单只报玩家能对账的两个数：香火进账、全队涨了几级。
        // 档位倍率是配平信息，留给战报那一行——它在这张单子上没有决策价值。
        rows.push(format!(
            "收获　香火 +{} · 全队 +{} 级",
            step.faith_gained, step.level_after
        ));
    }
    if let Some(room) = step.room_cleared {
        table.log.push(format!("> 房 {room} 清空"));
        rows.push(format!("房 {room} 清空"));
        // 装备产出挂在**整房清空**上，与香火的整房奖励同一个时机。
        // 波次给会让"三波房"给三次、而"一波 BOSS"只给一次——
        // 那让"打长房"变成刷装备的最优解，与 `rooms.ron` 的房型设计无关。
        //
        // 房型决定给什么（`grants`），房号决定给哪一种材质（确定性掉落）。
        let kind = data
            .config
            .enemies
            .rooms
            .iter()
            .find(|r| r.room == room)
            .map(|r| r.kind.clone())
            .unwrap_or_default();
        let drops = crate::forge::grant_room_drops(room, &kind, &data, &mut table.forge);
        for line in drops {
            // 掉落的行自带 "> "（战报的缩进记号）。结算单是一块面板，
            // 把那个记号带上去会让每一行都像是引用——去掉的是记号，不是内容。
            rows.push(line.trim_start_matches("> ").to_string());
            table.log.push(line);
        }
    }

    // 控制台也打一行。截图里看得到战报，但无头环境（`TOG_AUTOBATTLE` +
    // `TOG_AUTO_EQUIP` 的对照实验）里没有眼睛，只有 stdout——
    // "穿了装备的那场血线更高"这个结论必须能被 diff 出来。
    println!(
        "战斗结果：{} 第 {} 波 · {how} · 血线 {hp:.0}% · 装备触发 {procs} 次 · 走位 {steps} 步 · 香火 {} · 全队 +{} 级",
        if won { "[胜]" } else { "[败]" },
        // 读开战时存下的波号，不读 `cleared_waves()`：后者是"已清波数"，
        // 输的那一场会比实际小 1（结算不推进游标）。见 `BattleSession::wave_no`。
        battle.wave_no,
        table.session.run.faith(),
        table.session.run.level()
    );

    // ── 输了：扣血、烧火（有火才有折扣）、退回本房第一波重打 ──
    //
    // 这一支**不能**走 Reward：结算页的全部内容都是"这一波换来了什么"，
    // 而输掉的这一波什么都换不来（香火 0、等级不动）。让玩家在读空战报的
    // 结算页上按一次空格，等于多收一次过路费。
    //
    // 但**仍然要写一张结算单**：血扣了多少、还剩多少，是玩家唯一能在屏幕上
    // 确认"我还能输几次"的地方。写在结算单上而不是只在战报里滚过去，
    // 是因为它决定下一步该谨慎还是该拼。
    if step.retried {
        let room = battle.room;
        let left = step.flame_left;
        // 有没有真的烧掉一点火：血是命、火是折扣，两笔代价必须分开报，
        // 否则"这局已经没火了"会被写成"神火 -1"——而屏幕上那一排圈明明全空。
        let burned = flame_before > step.flame_left;
        table.log.push(if burned {
            format!("[败] 房 {room} · 神火 -1（剩 {left}）· 退回本房第 1 波")
        } else {
            format!("[败] 房 {room} · 无神火可烧（无折扣）· 退回本房第 1 波")
        });
        rows.push(if burned {
            format!("代价　神火 -1（剩 {left}）· 退回房 {room} 第 1 波")
        } else {
            format!("代价　神火已尽（无折扣）· 退回房 {room} 第 1 波")
        });

        // 首次失败补满体力，每局一次。
        //
        // 这不是"安慰奖"，是**翻盘手段**：重打若只是重复挨同一顿打，
        // 神火就只是把死亡延后了 3 次。补满的那一次让玩家能真的改阵容
        // （多买 3 张、多合一次），"我上次输在哪"才有机会被推翻。
        //
        // 只给一次同样重要：给两次就变成"故意输换体力"的最优解——
        // 输一波 = 少一波香火，但那一波本来也打不赢，于是刷体力永远划算。
        let had_rally = table.session.rallied;
        if !had_rally {
            table.session.rallied = true;
        }
        let r = crate::cards::start_round(
            &mut table.stamina,
            &mut table.pilot,
            &mut table.shop,
            table.pool.cards(),
            &table.roster,
            &data.config,
            // `Retry`：背水重打的是**同一波**，体力照给、货架照换，
            // 但自然经验不重复发。否则"故意输"就是刷经验的最优解——
            // 输一波少一波香火，而那一波本来也打不赢，于是刷经验永远划算。
            //
            // 补满体力只给首次失败那一次（`!had_rally`）：给两次同样会
            // 变成"故意输换体力"。
            crate::cards::RoundOpen::Retry { refill: !had_rally },
        );

        // 三句提示合成一句：`burned` 决定"神火 -1"还是"无火可烧"，
        // 背水与体力补给各自挂尾巴。分开三分支写会把这条区别埋进三个地方。
        let cost = if burned {
            format!("神火 -1（剩 {left}）")
        } else {
            "神火已尽（无折扣）".to_string()
        };
        if r.refilled {
            table
                .toast
                .warn(format!("背水：体力补满（本局仅此一次）· {cost}"));
        } else if r.gained > 0 {
            table.toast.warn(format!(
                "{cost} · 体力 +{} · 退回房 {room} 第 1 波",
                r.gained
            ));
        } else {
            table
                .toast
                .warn(format!("{cost} · 退回房 {room} 第 1 波重打"));
        }
        println!(
            "重打{}：房 {room} 第 1 波 · 神火剩 {left} · 棋手血 {}/{} · 体力 {} / {} · 香火 {} · 全队 +{} 级",
            // 背水那一次必须标出来：自动跑时体力本来就常满，
            // "12 / 12"在两次重打里长得一模一样，而"那一次是补满，之后只 +3"
            // 正是这条规则的核心。不标，验证就只能靠读代码。
            if r.refilled {
                "（背水·体力补满）"
            } else {
                ""
            },
            table.session.run.life(),
            table.session.run.life_max(),
            table.stamina.current,
            table.stamina.max,
            table.session.run.faith(),
            table.session.run.level()
        );
        settlement.write(
            format!("第 {} 波 · {how}", battle.wave_no),
            crate::settle::Tone::Loss,
            rows,
            format!("空格 → 回整备（房 {room} 第 1 波重打）"),
        );
        next.set(AppState::Ready);
        return;
    }

    // ── 最后一站的最后一波：这一局通关 ──
    //
    // 判据在 `Route::finish` 里（地图没有下一位 **且** 局没有当前波），
    // 那两件事必须同时成立：多波房里地图的游标总是先走完，只看它会在
    // 第 1 波打完那一刻就封盘。
    //
    // 也不读 `step.outcome`：`Run` 是可延长的局（`with_open`），它**不会**
    // 因为序列见底就判通关——那是 `Route` 唯一的所有权。
    table.route.finish(&mut table.session.run);
    let outcome = table.session.run.outcome();

    match outcome {
        Outcome::Playing => {
            // 赢了才走到这里（输的分支上面已经 return）。
            // 给一张结算单，再决定"继续打本房"还是"上地图"——
            // 那个决定在 `after_reward` 里，只写一次，两个入口共用。
            let more_waves = table.session.run.current().is_some();
            settlement.write(
                format!("第 {} 波 · {how}", battle.wave_no),
                crate::settle::Tone::Win,
                rows,
                if more_waves {
                    format!("空格 → 房 {} 的下一波", battle.room)
                } else {
                    "空格 → 看地图，选下一条路".to_string()
                },
            );
            next.set(AppState::Reward);
        }
        Outcome::Cleared | Outcome::Defeated => {
            table.log.push(match outcome {
                // 文案不能写"幕一全清"：装配改成三幕之后，这一行会在
                // 打完房 15 BOSS 时出现，而它当时的意思已经不是幕一了。
                // 写死幕数的地方每加一幕都要改一次，这次干脆不写。
                Outcome::Cleared => "=== 通关：三幕全清 ===".to_string(),
                _ => format!(
                    "=== 止步：第 {} 波（房 {}）· 按 R 重开 ===",
                    battle.wave_no, battle.room
                ),
            });
            println!(
                "一局结束：{}（棋手血 {}/{} · 神火 {}）",
                match outcome {
                    Outcome::Cleared => "通关",
                    _ => "止步",
                },
                table.session.run.life(),
                table.session.run.life_max(),
                table.session.run.flame()
            );
            // 结局屏不读结算单（它回答的是**整局**，见 `settle` 模块文档），
            // 但这里仍然写一张：RunOver 之后按 R 重开，这张单子会被
            // `OnExit(Reward)` 之外的另一条路清掉——留着它不会有任何一行
            // 被画出来，但"资源里躺着一张写着上一局的单子"本身就是个隐患。
            settlement.write(
                format!("第 {} 波 · {how}", battle.wave_no),
                crate::settle::Tone::End,
                rows,
                "按 R 重开一局",
            );
            next.set(AppState::RunOver);
        }
    }
}

/// 战报里挑出最重的一击。返回 `(受击单位 id, 伤害)`。
pub(crate) fn heaviest_hit(events: &[BattleEvent]) -> (u32, f32) {
    let mut best = (0u32, 0.0f32);
    for e in events {
        if let BattleEvent::Attack { target, damage, .. } = e
            && *damage > best.1
        {
            best = (*target, *damage);
        }
    }
    best
}
