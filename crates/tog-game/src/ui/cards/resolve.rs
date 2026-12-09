//! resolve —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 一次「非英雄牌」的使用请求。
///
/// # 为什么用消息，而不是在点击 observer 里直接结算
///
/// 结算要改 `GearPool` / `Forge` / `Session` / `Stamina` 四个资源，而 observer
/// 的参数表就是系统参数表——把五个 `ResMut` 塞进三个 observer（单击、拖拽结束、
/// 双击）等于同一份依赖抄三遍，且每一次都可能少抄一个。
/// 转发成消息之后，三个入口只负责"认出这是非英雄牌"，结算只有一份。
#[derive(Message)]
pub(crate) struct SpecialPlay {
    /// 手牌槽位。
    pub slot: usize,
}

/// 一次「把装备牌穿给某尊」的请求。
///
/// # 为什么装备牌不复用 `SpecialPlay`
///
/// 它和其它非英雄牌有一条根本区别：**有落点**。锦囊与效果牌拖到哪儿都一样，
/// 装备牌拖到谁身上就是谁的。`SpecialPlay` 只有一个 `slot`，
/// 硬塞一个字段进去会让"松手就结算"那条规则变成"看情况结算"，
/// 而那正是这轮要修掉的东西。
///
/// `god_id = None` 是**自动路径**：由 `auto_use_special` 发出，让结算自己挑
/// 一尊穿得最少的。玩家手动拖拽永远给 `Some`——拖到谁就是谁。
#[derive(Message)]
pub(crate) struct EquipRequest {
    /// 手牌槽位。
    pub slot: usize,
    /// 穿给谁。`None` = 自动挑一尊。
    pub god_id: Option<u32>,
}

/// 结算装备牌：**先判能不能穿，再落账**，失败不消耗手牌。
///
/// # 为什么不能先扣牌
///
/// `grant` 会把一份装备记进库存。若先 grant 再 `equip` 失败（该神三槽满了 /
/// 同名到上限 / 这件没货），那张牌就得回滚——回滚路径一旦漏掉，
/// 玩家看到的是"牌没了，装备也没穿上"。把判据放在前面，就没有回滚这回事；
/// 仍保留一次 `revoke` 兜底，因为 `equip` 还可能在 grant 之后失败。
///
/// # 形参多的理由
///
/// 与 [`resolve_special_plays`] 同一条：它确实要动装备池、手牌、提示三处，
/// 三者语义不在一处。这里多出来的 `commands` / `cards` 是"删掉手牌实体"
/// 需要的——视图与实体必须一起改（见 `drop_hand_entity`）。
/// 抽 SystemParam 只服务这一个系统，换来的是一层要单独维护的样板。
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_equip_requests(
    mut requests: MessageReader<EquipRequest>,
    state: Res<State<AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    mut hand: ResMut<Hand>,
    mut gear: ResMut<GearPool>,
    mut toast: ResMut<Toast>,
    mut commands: Commands,
    cards: Query<(Entity, &SlotIndex), With<InHand>>,
) {
    // 与 `resolve_special_plays` 同一条：不在整备阶段就把队列读空。
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }
    let slots = &data.config.equipment.slots;
    let tiers = &data.config.equipment.tiers;

    for req in requests.read() {
        let Some(HandCard::Gear(card)) = hand.slots.get(req.slot).and_then(Option::as_ref) else {
            continue;
        };
        let (idx, tier, name) = (card.idx, card.tier, card.name.clone());
        // 自动路径：挑穿得最少的一尊（同数按阵容顺序）。
        let god_id = req.god_id.or_else(|| {
            roster
                .gods
                .iter()
                .min_by_key(|g| gear.worn_on(g.id).len())
                .map(|g| g.id)
        });
        let Some(god_id) = god_id else {
            toast.warn("阵中还没有英雄，装备无处可穿");
            continue;
        };
        let god_name = roster
            .gods
            .iter()
            .find(|g| g.id == god_id)
            .map_or_else(|| "英雄".to_string(), |g| g.name.clone());
        // 手里这一份还没入库？可叠的件在`copies < stack_limit`时仍然算"新的一份"。
        let need_grant = gear.entries().get(idx).is_some_and(|e| e.can_grant());
        if need_grant && !gear.grant(idx, tier, tiers) {
            toast.warn(format!("{name} 已经到叠加上限，穿不上更多"));
            continue;
        }
        match gear.equip(idx, god_id, &roster, slots) {
            Ok(fit) => {
                // 穿上了才消耗手牌。顺序反过来的话，equip 失败时牌已经没了。
                // 视图与实体一起清——只清视图的话，投影下一帧会把它救回来。
                hand.slots[req.slot] = None;
                drop_hand_entity(&mut commands, &cards, req.slot);
                // 打一行日志：装备牌这条路**必须能被日志回答**。
                // 自动局里没人按 G，若"装备牌到底上没上身"只写在 toast 里，
                // 跑完一局也判不出来——`docs/18 §6.26` 记的就是这个坑。
                println!(
                    "▶ 装备：{god_name} 穿上 {name}（{}/{} 槽 · {}）",
                    gear.worn_on(god_id).len(),
                    slots.per_god,
                    match fit {
                        crate::gear::Fit::Native => "适配",
                        crate::gear::Fit::OffProto => "跨原型，收益打折",
                    }
                );
                match fit {
                    crate::gear::Fit::Native => {
                        toast.show(format!("{god_name} 穿上 {name}（适配）"));
                    }
                    crate::gear::Fit::OffProto => {
                        let want = gear.entries()[idx].cfg.target_proto.name();
                        toast.show(format!("{god_name} 穿上 {name}（本是{want}件，收益打折）"));
                    }
                }
            }
            Err(err) => {
                // 这一份是刚 grant 的就撤回去：别留下一件"到手却没人穿"的孤儿。
                if need_grant {
                    gear.revoke(idx, tiers);
                }
                println!("▶ 装备：{name} 没穿上 —— {}", err.message());
                toast.warn(err.message());
            }
        }
    }
}

/// 效果牌档位 → 玩家等级（1–2 阶 / 3–4 阶 / 5–6 阶，见 `EffectCardCfg::rank_range`）。
///
/// 单独一个函数而不是在开奖处内联：档位边界一变，这里与配置的
/// `bracket` 语义必须同时改，写在一起才有机会被下一个人看见。
fn trick_bracket(level: u8) -> u8 {
    if level <= 2 {
        1
    } else if level <= 4 {
        2
    } else {
        3
    }
}

/// 结算非英雄牌：装备到手、锦囊打开、效果生效。
///
/// # 形参多的理由
///
/// 它确实要动四样东西，而这四样的语义本来就不在一处（装备在 `gear`、
/// 石料在 `forge`、局进度在 `session`、体力在自己那一份）。
/// 收进一个 `SystemParam` 只是把同样四行挪到别处，外加一层要单独维护的样板；
/// 而这里没有第二个系统会用同一组依赖，聚合起来没人受益。
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_special_plays(
    mut requests: MessageReader<SpecialPlay>,
    state: Res<State<AppState>>,
    data: Res<GameData>,
    pool: Res<CardPool>,
    roster: Res<Roster>,
    // 效果牌「研读会」要给棋手加经验，而加经验会升级、会排天赋——
    // 所以这一份必须可变。只读的话，那张牌会变成"点了没反应"。
    mut pilot: ResMut<Pilot>,
    mut hand: ResMut<Hand>,
    mut gear: ResMut<GearPool>,
    mut forge: ResMut<Forge>,
    mut session: ResMut<Session>,
    mut stamina: ResMut<Stamina>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    mut commands: Commands,
    cards: Query<(Entity, &SlotIndex), With<InHand>>,
) {
    // 不在整备阶段就把队列读空：留着的话，下一轮整备会突然生效一张牌，
    // 玩家看到的是"我什么都没点，怎么多了件装备"。
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }
    let slots_cfg = &data.config.equipment.slots;
    let tiers = &data.config.equipment.tiers;

    for req in requests.read() {
        // **只读不取。** 以前这里是 `hand.take(slot)`，然后在"不该消耗"的分支
        // 里再放回去——一次取出 + 一次放回，中间任何一条 `continue` 漏掉放回，
        // 牌就没了。现在只有真正要消耗的分支才动实体，其余分支什么都不做。
        let Some(card) = hand.slots.get(req.slot).and_then(Option::as_ref).cloned() else {
            continue;
        };
        match card {
            // 英雄牌不该走这条路：什么都不做，牌留在原处。
            HandCard::Hero(_) => {}
            HandCard::Gear(_) => {
                // 装备牌**不再"点一下就到手"**（2026-12-04）。
                // 它必须拖到某个英雄身上——见 `end_drag` 与 `resolve_equip_requests`。
                toast.warn("装备要拖到英雄身上才穿得上");
            }
            HandCard::Trick => {
                // 档位取**打开这一刻**的棋手等级，不是发出那一刻。
                // 攒到 Lv5 才开的锦囊不该退化成一张 Lv1 的牌——
                // "攒着不开"本来就是策略，不该被惩罚。
                let bracket = trick_bracket(pilot.level());
                let picks: Vec<_> = data.config.shop.live_effects_of(bracket).collect();
                let roll = deploy.next_rand();
                let picked = if picks.is_empty() {
                    None
                } else {
                    picks.get((roll % picks.len() as u64) as usize).copied()
                };
                let Some(cfg) = picked else {
                    // `check_shop` 保证每档至少一张，走到这里说明校验被绕过了。
                    // 锦囊留在原处：烧掉它等于"这张牌神秘消失"。
                    toast.warn("这一档没有可用的效果牌（check_shop 本应拦住）");
                    continue;
                };
                let Some(kind) = cfg.effect else {
                    toast.warn("这张效果牌还没有落点");
                    continue;
                };
                toast.show(format!("锦囊开出一张：{}（{}）", cfg.name, cfg.desc));
                // 同格替换：锦囊占了这一格，打开后效果牌**还在这一格**。
                // 换成"打开后腾出一格"的话，玩家会看到手牌栏抖一下，
                // 而他要的东西没有出现在原处。
                hand.slots[req.slot] = Some(HandCard::Effect(EffectCard {
                    id: cfg.id.clone(),
                    name: cfg.name.clone(),
                    desc: cfg.desc.clone(),
                    kind,
                }));
                // 同格换牌：删掉锦囊的卡面实体，`sync_hand_entities`
                // 下一帧看到"视图里有、实体里没有"，会补建一张效果牌的卡面。
                drop_hand_entity(&mut commands, &cards, req.slot);
            }
            HandCard::Effect(e) => {
                // 打出即消耗：**先清账再结算**。顺序反过来（先结算再清账）的话，
                // 结算里任何一条 `continue` 都会留下一张"已经用过但还在手里"的牌。
                hand.slots[req.slot] = None;
                drop_hand_entity(&mut commands, &cards, req.slot);
                let line = match e.kind {
                    EffectKind::Faith(n) => {
                        session.run.add_faith(u64::from(n));
                        format!("香火 +{n}")
                    }
                    EffectKind::Stone(n) => {
                        forge.stones = forge.stones.saturating_add(u32::from(n));
                        format!("淬炼石 +{n}（现 {} 块）", forge.stones)
                    }
                    // **不夹上限**：超上限是一次性窗口，夹住等于
                    // "说好给 6 点，实际只到 2 点"，而且不报错。
                    EffectKind::Stamina(n) => {
                        stamina.current = stamina.current.saturating_add(n);
                        format!("体力 +{n}（现 {}/{}）", stamina.current, stamina.max)
                    }
                    EffectKind::HandSlot(n) => {
                        for _ in 0..n {
                            hand.slots.push(None);
                        }
                        format!("手牌槽 +{n}（现 {} 格）", hand.slots.len())
                    }
                    EffectKind::Gear(tier) => {
                        let roll = deploy.next_rand();
                        // `can_grant` 而不是 `!owned`：可叠三件的装备
                        // 在拿到第一件之后仍然能被效果牌选中。
                        let free: Vec<usize> = gear
                            .entries()
                            .iter()
                            .enumerate()
                            .filter(|(_, e)| e.can_grant())
                            .map(|(i, _)| i)
                            .collect();
                        // `max(1)` 防除零；空表时 `get(0)` 自然是 `None`。
                        match free
                            .get((roll % free.len().max(1) as u64) as usize)
                            .copied()
                        {
                            Some(i) => {
                                let name = gear.entries()[i].cfg.name.clone();
                                gear.grant(i, tier, tiers);
                                // `n` 是全队件数：按每神槽数铺满。
                                // 效果牌给的是"一件装备"，但自动路径顺手把它穿上，
                                // 免得玩家为一张效果牌再拖一次。
                                let cap = usize::from(slots_cfg.per_god)
                                    .saturating_mul(roster.gods.len());
                                let worn = gear.auto_equip(&roster, slots_cfg, cap);
                                format!("{name} T{tier} 到手 · 全队已穿 {worn} 件")
                            }
                            None => "库存里已经没有可到手的装备了".to_string(),
                        }
                    }
                    // 研读会：直接给棋手经验。走 `gain_xp` 而不是 `add_xp`，
                    // 所以它会连锁升级、会触发升级返还、也会排天赋三选一。
                    // 走 `add_xp` 的话，这张牌就是一条绕过所有升级后果的捷径，
                    // 而"升级要付代价"正是这套系统的全部张力所在。
                    EffectKind::Xp(n) => {
                        let before = pilot.level();
                        let gain = pilot.gain_xp(n, &roster, pool.cards(), &data.config);
                        let after = pilot.level();
                        let refund = if gain.refunded > 0 {
                            format!("，升级返还 +{}", gain.refunded)
                        } else {
                            String::new()
                        };
                        if after > before {
                            format!(
                                "棋手经验 +{n}{refund}：Lv{before} → Lv{after}，人口上限 {} 人",
                                // 报**阵容容量**而不是 `pilot.deploy_cap`：演示态两者不等
                                // （阵容钉在 6，Lv1 棋手基础上限 3）。报棋手的数会和
                                // HUD 上的「全队 6/6」对不上，而"同一个量两个数"
                                // 正是这一轮用户报的那类缺陷。
                                Roster::capacity_for(
                                    &data.config,
                                    &pilot,
                                    roster.pinned_capacity()
                                )
                            )
                        } else {
                            format!(
                                "棋手经验 +{n}{refund}：仍为 Lv{after}，还差 {}",
                                pilot.to_next(&data.config).unwrap_or(0)
                            )
                        }
                    }
                    EffectKind::RecruitHero => {
                        let roll = deploy.next_rand();
                        let cap = pilot.rank_cap(&data.config);
                        let cands: Vec<&Card> =
                            pool.cards().iter().filter(|c| c.rank <= cap).collect();
                        let picked = if cands.is_empty() {
                            None
                        } else {
                            cands.get((roll % cands.len() as u64) as usize).copied()
                        };
                        match picked {
                            Some(c) => {
                                let name = c.name.clone();
                                match hand.append_slot() {
                                    Some(slot) => {
                                        hand.slots[slot] = Some(HandCard::Hero(c.clone()));
                                        format!("{name} 入袋")
                                    }
                                    None => format!("{name} 无处安放：手牌已满"),
                                }
                            }
                            None => "没有可征募的英雄".to_string(),
                        }
                    }
                };
                toast.show(format!("{}：{line}", e.name));
                // 自动局没人看 toast。锦囊 → 效果牌这条链是本轮新规则，
                // 日志里没有它，验收就只剩"我点过，好像出来了"。
                // 带上配置 id：名字可能重复，id 不会。
                println!("▶ 效果牌 {}（id {}）：{line}", e.name, e.id);
            }
        }
    }
}
