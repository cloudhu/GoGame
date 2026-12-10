//! talent —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 关掉天赋册面板（若开着）。
///
/// 与 [`open_talent_book`] 成对：开一处必须先关另一处，而"关"这条路径
/// 有三个调用方（商店按钮、`B` 键、天赋三选一），各写一遍迟早会漏。
///
/// `why` 只进日志。这个面板没有"为什么关"的界面位，而自动局里
/// "它到底是没打开还是被谁关了"只能靠这一行读出来。
pub(crate) fn close_talent_book(root: &mut Query<&mut Node, With<PilotBookRoot>>, why: &str) {
    for mut node in root.iter_mut() {
        if node.display != Display::None {
            node.display = Display::None;
            println!("▶ 天赋册：收起（{why}）");
        }
    }
}

/// 打开天赋册并填内容。返回是否真的打开了（面板实体缺失时 `false`）。
fn open_talent_book(
    commands: &mut Commands,
    root: &mut Query<&mut Node, With<PilotBookRoot>>,
    body: &Query<Entity, With<PilotBookBody>>,
    pilot: &Pilot,
    config: &Config,
) -> bool {
    let Ok(mut node) = root.single_mut() else {
        return false;
    };
    node.display = Display::Flex;
    if let Ok(body) = body.single() {
        fill_talent_book(commands, body, pilot, config);
    }
    true
}

/// 回合推进：离开结算 = 新回合开始，恢复体力。
///
/// # 为什么这里允许 `too_many_arguments`
///
/// 与 `ctx.rs` 那一节不矛盾：那一条针对的是"十六个参数里有十个是同一件事"。
/// 这里的八项分属四组，没有哪一组是可收的——`stamina` / `pilot` / `shop`
/// 要写、`pool` / `roster` / `data` 只读、`session` 是回合号、`toast` 是 UI。
/// 想用现成的 [`crate::ctx::Sources`] 也不行：那里 `pilot` 是 `Res`，
/// 而这里必须 `ResMut`（要发经验）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn grant_stamina(
    mut stamina: ResMut<Stamina>,
    mut pilot: ResMut<Pilot>,
    mut shop: ResMut<Shop>,
    pool: Res<CardPool>,
    roster: Res<crate::board::Roster>,
    data: Res<GameData>,
    mut session: ResMut<crate::run::Session>,
    mut toast: ResMut<Toast>,
) {
    // 回合号 = **结算那一刻**记下的"刚推进到的回合"（见 `Session::round_no`）。
    //
    // # 这里曾经读的是 `BattleSession`，而它在实机上是空的
    //
    // 原实现读 `Option<Res<BattleSession>>` 的 `wave_no + 1`，注释写着
    // "读不到会话（无头夹具 / 战斗还没建）就按不结算经验处理"。
    // 但 `BattleSession` 由 `cleanup_battle` 在 `OnExit(Battle)` 移除，
    // 而这个系统跑在 `OnExit(Reward)`——**它永远读不到**。
    // 于是自然经验在实机上一分都没发过，棋手只能靠花体力升级；
    // 而症状是"等级比设计表慢"，看起来像数值问题。
    //
    // 单测发现不了它：`逐回合开张…` 直接调 `start_round`，绕过了这个系统；
    // 抓到它的是**实机日志**——那一行打出了"第 — 回合 · 自然经验 +0"。
    //
    // 换成 `Session::round_no` 之后也不能改读 `Run::wave_no()`：清完房、
    // 下一房还没装进来的那一帧它被 `min(len)` 钳住，过地图那一回合会少发。
    //
    // # 还要再挡一次"回头重打"
    //
    // 输一波会退回本房第一波。重打那一场本身不发（`RoundOpen::Retry`），
    // 但重打赢了之后会照常结算下一回合——于是"输 → 重打 → 再赢"能把
    // 同一回合的经验领两次。`claim_round` 只在**推进过上一次最远点**时放行。
    let round = session.round_no;
    let grant = session.claim_round();
    let open = grant.map_or(RoundOpen::Unknown, RoundOpen::Advance);
    let r = start_round(
        &mut stamina,
        &mut pilot,
        &mut shop,
        &pool.0,
        &roster,
        &data.config,
        open,
    );

    // 这一回合到底发了什么，写成**一行**。
    //
    // 原来只在升级时打印经验，于是"第 1 回合 0 / 拍卖 3 / 普通 1"这条规则
    // 在实机上根本读不出来——规则写对了也没人验得了，只能靠单测。
    // 体力与经验是同一个入口结算的，分成两行则"这回合发了几点经验"永远要心算。
    //
    // 三种"0 经验"必须能被区分开：重打（规则不许）、过地图那一帧（没有下一波）、
    // 以及回合号还没推进（刚开一局）。混成一个 +0，下一次排查就得重新推一遍。
    let kind = match (round, grant) {
        (Some(r), Some(_)) if data.config.pilot.natural.is_auction(r) => " · 拍卖回合",
        (Some(_), None) => " · 重打，经验不重复发",
        (None, _) => " · 没有下一波",
        _ => "",
    };
    // 返还单独成段，不并进 `自然经验 +N`：那 2 点不是这一回合的规则给的，
    // 是"升级本身又还了你一点"（朱武 / 勤学）。并进去之后，
    // 读日志的人看到拍卖回合 `+5` 会以为时点表写错了。
    let refund = if r.xp_refunded > 0 {
        format!(" · 升级返还 +{}", r.xp_refunded)
    } else {
        String::new()
    };
    println!(
        "新回合（第 {} 回合{kind}）：体力 {} → {} / {} · 自然经验 +{}{refund}",
        round.map_or_else(|| "—".to_string(), |r| r.to_string()),
        r.stamina_before,
        stamina.current,
        stamina.max,
        r.xp_gained
    );

    if r.level_after > r.level_before {
        // 报**阵容容量**而不是 `pilot.deploy_cap`：演示态两者不等（阵容钉在 6，
        // Lv1 棋手基础上限 3），报棋手的数会和 HUD 上的「全队 6/6」对不上。
        let cap =
            crate::board::Roster::capacity_for(&data.config, &pilot, roster.pinned_capacity());
        toast.show(format!("棋手升到 Lv{}：人口上限 {cap} 人", r.level_after));
        println!(
            "棋手：Lv{} → Lv{}（+{} 经验），人口上限 {cap}",
            r.level_before, r.level_after, r.xp_gained
        );
    } else if r.gained > 0 {
        toast.show(format!("新回合：体力 +{}", r.gained));
    } else {
        toast.show("新回合：体力已满");
    }
}

/// 把已拿天赋的**非战斗**部分落到运行时上：刷新价、手牌格、每波香火。
///
/// # 为什么是一个"重算"系统，而不是"选的时候加一点"
///
/// 选天赋时加一次，听起来更省事，但它把**基数**藏进了当前值里：
/// 抽到「节用」把刷新价 1 → 0，再抽到第二条同类就会在 0 上继续减，
/// 而配置里的基数从未参与。洗点、改配置、重开一局之后，
/// 这些增量会一层层叠上去，且没有任何东西会报错。
///
/// 所以这里每次都从配置的基数重算（`base + Σ`）。代价是每次天赋变动
/// 都要重算一遍，收益是**只有一个真源**。
///
/// # 只扩不缩的那一处
///
/// 手牌格是唯一不能无条件重算的：缩小会丢牌。天赋里没有负的手牌修正，
/// 所以现在只走"扩"分支；若将来出现 −N 的手牌天赋，
/// 正确的做法是"缩到目标，但先确认空槽够用"，而不是直接 `truncate`。
pub(crate) fn sync_talent_effects(
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut stamina: ResMut<Stamina>,
    mut hand: ResMut<Hand>,
    mut session: ResMut<crate::run::Session>,
) {
    if !pilot.is_changed() {
        return;
    }
    let bonus = pilot.talent_bonus(&data.config);

    // ① 刷新价：基数来自 `economy.ron`，下限 0（免费刷新是合法状态，
    //    负数会让"刷新还倒赚体力"成为可能）。
    //
    // 全程走 i64 再**显式夹回** u32。原写法是 `i32::try_from(u32).unwrap_or(1)`
    // 配 `u32::try_from(i32).unwrap_or(0)`：两头都在"把越界变成一个看起来合法的值"——
    // 基数过大时刷新静默变成 1（等于白送），修正为负时静默变成 0。
    // 夹取之后越界只会落在边界上，不会跳到另一端，而且没有失败分支要猜。
    let base_reroll = i64::from(data.config.economy.stamina.reroll_cost);
    let reroll = (base_reroll + i64::from(bonus.reroll_delta)).clamp(0, i64::from(u32::MAX));
    // 已经夹在 `0..=u32::MAX` 内，这个 `as` 是精确的。
    stamina.reroll_cost = reroll as u32;

    // ② 手牌格：只扩不缩。空槽是 `None`，扩格不产生任何实体；
    //    下一次 `sync_hand_entities` 因为 `Hand` 变过而重跑，多出来的格子
    //    自然保持空着，不需要在这里碰实体。
    let base_slots = i32::from(data.config.economy.stamina.hand_slots);
    let want = (base_slots + i32::from(bonus.hand_delta)).max(1);
    // `want >= 1` 且来自 i32（上界远小于 usize），转换精确。
    let want = want as usize;
    while hand.slots.len() < want {
        hand.slots.push(None);
    }

    // ③ 每波香火：写进 `Run` 而不是在结算后补一笔（见该字段的注释）。
    //    负数修正夹到 0：香火是累加量，"每波 −300" 没有意义。
    //    夹过之后非负，`as u32` 精确。
    session
        .run
        .set_faith_bonus_per_wave(bonus.faith_per_wave.max(0) as u32);
}

/// 花体力买棋手经验的**唯一规则入口**（`E` 键与按钮共用）。
///
/// 这是"公共投资 vs 私兵"在操作层的落点：按一次就少买一张牌。
/// 提示里必须同时给出**代价与收益**，否则玩家会把升级当成免费的；
/// 升级时还要点出天赋已解锁——那是这一笔钱真正买到的东西。
///
/// # 补齐制（`docs/29 §3`）
///
/// 一次点击付清**当前等级的全额缺口**，不是"买 2 点"。
/// 允许零存的话，升级会被拆成无感的碎片消费，而"这笔体力买战力还是
/// 买等级"是本作唯一的公共投资决策。补齐制下，"还差 1 点"和"还差 6 点"
/// 的体力成本差异是刚性的，自然经验白送的那几点才有真实的省体力价值。
pub(crate) fn try_buy_pilot_xp(
    stamina: &mut Stamina,
    pilot: &mut Pilot,
    roster: &crate::board::Roster,
    pool: &[Card],
    config: &Config,
    toast: &mut Toast,
) {
    if crate::pilot::talent_locked(pilot) {
        return;
    }
    if pilot.progress.is_max() {
        toast.show("棋手已满级（Lv6）");
        return;
    }
    let Some(cost) = pilot.energy_to_next(config) else {
        toast.show("棋手已满级（Lv6）");
        return;
    };
    // 缺口为 0 只会出现在"经验刚好够、还没结算"的那一帧；这不是可购买的状态。
    if cost == 0 {
        toast.show("经验已满，等待结算");
        return;
    }
    if stamina.current < cost {
        // 说清差多少，而不是只说"不够"：补齐制下玩家需要知道攒到哪一步。
        toast.warn(format!(
            "体力不足：升 Lv{}→{} 要 {cost} 点，还差 {}",
            pilot.level(),
            pilot.level() + 1,
            cost - stamina.current
        ));
        return;
    }
    stamina.current -= cost;
    let gap = pilot.to_next(config).unwrap_or(0);
    // 走 `gain_xp`：先按当前阵容刷新返还加成。上阵朱武之后这一手会多还 2 点，
    // 而那 2 点可能直接推动下一级——所以用 `gain_xp` 的返回值，不要自己再加。
    let gain = pilot.gain_xp(gap, roster, pool, config);
    match gain.last_level() {
        Some(level) => {
            let talent = if pilot.has_pending_talent() {
                " · 天赋三选一已解锁"
            } else {
                ""
            };
            let refund = if gain.refunded > 0 {
                format!(" · 升级返还 +{}", gain.refunded)
            } else {
                String::new()
            };
            toast.show(format!(
                "棋手 Lv{level}（-{cost} 体力）：人口上限 {} 人{talent}{refund}",
                pilot.deploy_cap(config)
            ));
            println!(
                "棋手升至 Lv{}：-{cost} 体力 / +{gap} 经验{refund} · 人口 {} / 商店 {} 阶{talent}",
                level,
                pilot.deploy_cap(config),
                pilot.rank_cap(config)
            );
        }
        None => {
            // 补齐制下"付了钱没升级"只可能是满级竞态；照实报，不吞掉这笔钱。
            stamina.current += cost;
            toast.warn(format!("升级未结算，{cost} 体力已退回"));
        }
    }
}

/// `E` 键入口。按钮走同一个 [`try_buy_pilot_xp`]，不许两套价格。
///
/// # 为什么允许 `too_many_arguments`
///
/// 与 `grant_stamina` 同一条：这八项分属四组（按键 / 状态 / 两份可写资源 /
/// 三份只读数据 / toast），没有哪一组是可收的。`roster` 与 `pool` 是这一轮
/// 新加的——买经验要按当前阵容算升级返还，拿不到阵容就只能发旧价。
#[allow(clippy::too_many_arguments)]
pub(crate) fn buy_pilot_xp(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    mut stamina: ResMut<Stamina>,
    mut pilot: ResMut<Pilot>,
    roster: Res<crate::board::Roster>,
    pool: Res<CardPool>,
    data: Res<GameData>,
    mut toast: ResMut<Toast>,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::KeyE) {
        return;
    }
    try_buy_pilot_xp(
        &mut stamina,
        &mut pilot,
        &roster,
        &pool.0,
        &data.config,
        &mut toast,
    );
}

/// 点「升级棋手」按钮。与 `E` 同一判据、同一扣费、同一天赋解锁。
///
/// 参数多一个 `roster` / `pool`，理由同 [`buy_pilot_xp`]：返还量按阵容算。
#[allow(clippy::too_many_arguments)]
pub(crate) fn click_pilot_upgrade(
    _: On<PointerClick>,
    state: Res<State<AppState>>,
    mut stamina: ResMut<Stamina>,
    mut pilot: ResMut<Pilot>,
    roster: Res<crate::board::Roster>,
    pool: Res<CardPool>,
    data: Res<GameData>,
    mut toast: ResMut<Toast>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    try_buy_pilot_xp(
        &mut stamina,
        &mut pilot,
        &roster,
        &pool.0,
        &data.config,
        &mut toast,
    );
}

/// 点「棋手天赋」：打开时按当前 `Pilot` 重建正文，再点一次收起。
pub(crate) fn click_pilot_book(
    _: On<PointerClick>,
    mut commands: Commands,
    mut root: Query<&mut Node, With<PilotBookRoot>>,
    body: Query<Entity, With<PilotBookBody>>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut shop: ResMut<Shop>,
) {
    let Ok(node) = root.single_mut() else {
        return;
    };
    if node.display == Display::None {
        // 与商店互斥：两块面板抢的是同一片屏幕中央。
        shop.open = false;
        open_talent_book(&mut commands, &mut root, &body, &pilot, &data.config);
    } else {
        close_talent_book(&mut root, "再次点击按钮");
    }
}

/// `T` 键与按钮同一条路径：开/关的是同一个面板，不做第二份状态。
///
/// # 为什么这里允许 `too_many_arguments`
///
/// 八个形参里没有一个是可省的：键盘与状态是闸门，命令与两个查询是面板本身，
/// `Pilot` 与 `config` 是正文的数据源，`Shop` 是"与商店互斥"那一条规则。
/// 收进 `SystemParam` 只是把同样八行挪到别处，再添一层要单独维护的样板——
/// 而真正需要共享的那部分（开 / 关）已经在 `open_talent_book` /
/// `close_talent_book` 里了。
#[allow(clippy::too_many_arguments)]
pub(crate) fn pilot_book_hotkey(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    mut commands: Commands,
    mut root: Query<&mut Node, With<PilotBookRoot>>,
    body: Query<Entity, With<PilotBookBody>>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut shop: ResMut<Shop>,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::KeyT) {
        return;
    }
    let Ok(node) = root.single_mut() else {
        return;
    };
    if node.display == Display::None {
        shop.open = false;
        open_talent_book(&mut commands, &mut root, &body, &pilot, &data.config);
    } else {
        close_talent_book(&mut root, "再按一次 T");
    }
}

/// 面板开着时，棋手一变（买经验 / 选天赋）就重画。
///
/// 不重画的症状很具体：面板上写着 `Lv2 · 0/6`，玩家在它背后按了 `E`，
/// 等级涨了、天赋解锁了，而眼前这张表还是旧的——他会以为升级没生效。
pub(crate) fn refresh_pilot_book(
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut commands: Commands,
    root: Query<&Node, With<PilotBookRoot>>,
    body: Query<Entity, With<PilotBookBody>>,
) {
    if !pilot.is_changed() {
        return;
    }
    let Ok(node) = root.single() else { return };
    if node.display == Display::None {
        return;
    }
    if let Ok(body) = body.single() {
        fill_talent_book(&mut commands, body, &pilot, &data.config);
    }
}

/// `TOG_TALENT_BOOK`：进整备页时把面板摆出来，只为截图。
///
/// 只做一次（`Local<bool>`），否则玩家关掉之后每一帧又会被重新打开。
///
/// 走的是玩家那条 `open_talent_book`，不是直接改 `Display`：调试开关若能
/// 造出玩家到不了的状态（商店与天赋册同时开着），那它拍到的"证据"
/// 就不是这个游戏的样子——而需求④修的正是那个状态。
pub(crate) fn debug_open_talent_book(
    mut commands: Commands,
    mut root: Query<&mut Node, With<PilotBookRoot>>,
    body: Query<Entity, With<PilotBookBody>>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut shop: ResMut<Shop>,
    mut done: Local<bool>,
) {
    if *done || !crate::flags::get().talent_book {
        return;
    }
    if root.single().is_err() {
        return;
    }
    // 与按钮 / `T` 键同一条规则：开天赋册就收起商店。
    shop.open = false;
    open_talent_book(&mut commands, &mut root, &body, &pilot, &data.config);
    *done = true;
}

/// 把「已解锁的天赋」与「还没解锁的路径」写进面板。
///
/// 全部从 `Pilot` 与 `pilot.ron` 现算：面板不缓存任何等级/档位，
/// 否则买经验之后就会出现"面板与结算各说一个数"的第二次真源。
fn fill_talent_book(commands: &mut Commands, body: Entity, pilot: &Pilot, config: &Config) {
    commands.entity(body).despawn_related::<Children>();
    let lines = talent_book_lines(pilot, config);
    commands.entity(body).with_children(|p| {
        for line in lines {
            let color = if line.hot { INK_HOT } else { line.color };
            p.spawn((
                Text::new(line.text),
                text_style(line.size, color),
                Pickable::IGNORE,
            ));
        }
    });
}

/// 天赋面板的一行。`hot` 是"这一行是标题/当前可做的事"，颜色由它决定。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TalentBookLine {
    pub text: String,
    pub size: f32,
    pub hot: bool,
    /// 非标题行的颜色（`hot` 为真时被覆盖）。
    pub color: Color,
}

/// 天赋面板的**全部文案**，纯函数。
///
/// 抽出来不是为了复用，是为了可测：面板一旦只能靠截图验证，
/// "已解锁 1 个"与"还差 2 级"这类数字错了也没人会发现。
pub(crate) fn talent_book_lines(pilot: &Pilot, config: &Config) -> Vec<TalentBookLine> {
    let mut out = Vec::new();
    let mut push = |text: String, size: f32, hot: bool, color: Color| {
        out.push(TalentBookLine {
            text,
            size,
            hot,
            color,
        });
    };

    let level = pilot.level();
    let xp = pilot.progress.xp();
    let name = pilot.name(config);
    let progress = match pilot.to_next(config) {
        Some(left) => format!("Lv{level} · 经验 {xp} · 还差 {left} 升 Lv{}", level + 1),
        None => format!("Lv{level} · 已满级"),
    };
    push(format!("{name} · {progress}"), 12.0, false, INK_DIM);

    // ── 已解锁 ──
    push(
        format!("已解锁天赋（{}）", pilot.taken.len()),
        13.0,
        true,
        INK_HOT,
    );
    if pilot.taken.is_empty() {
        push(
            "尚未获得。升到 Lv2 会解锁第一次三选一。".to_string(),
            12.0,
            false,
            INK_DIM,
        );
    }
    for id in &pilot.taken {
        let Some(t) = config.pilot.talents.items.iter().find(|t| &t.id == id) else {
            // 配置里查不到：如实说，不假装它还在。
            push(format!("· {id}（配置里已不存在）"), 12.0, false, INK_DIM);
            continue;
        };
        let pending = if t.status == tog_config::pilot::TalentStatus::Live {
            ""
        } else {
            "（未实装）"
        };
        push(
            format!("· {} · {}{pending}", t.name, t.desc),
            12.0,
            false,
            INK,
        );
    }

    // ── 待解锁路径 ──
    push("解锁路径".to_string(), 13.0, true, INK_HOT);
    for lv in 1..=tog_core::pilot::MAX_LEVEL {
        let cfg = config.pilot.level(lv);
        let Some(tier) = cfg.talent_tier else {
            continue;
        };
        let (state, color) = if level >= lv {
            ("已解锁".to_string(), INK)
        } else {
            (format!("还差 {} 级", lv - level), INK_DIM)
        };
        push(
            format!(
                "· Lv{lv} {}档 · 三选一 · 人口 {} · {state}",
                tier.name(),
                cfg.deploy_cap
            ),
            12.0,
            false,
            color,
        );
    }

    if let Some(offer) = pilot.pending_talent() {
        push(
            format!(
                "待选：Lv{} {}档 {} 张 · 按 1/2/3 选",
                offer.level,
                offer.tier.name(),
                offer.ids.len()
            ),
            12.0,
            true,
            INK_HOT,
        );
    }
    out
}

/// 阵容容量跟着棋手等级与人口修正走。
///
/// # 为什么现在允许缩小
///
/// 原来只放大（`if cap > roster.capacity`），理由是"不能因为等级算错了把单位踢下去"。
/// 那个担心是对的，但结论错了：容量既然可以被天赋/铭文**减**（祭司 `DeployCap(-1)`），
/// 只放大等于让所有负修正失效——而失效是静默的，玩家只会觉得"这个棋手的代价好像不存在"。
///
/// 正确的做法是**缩上限不踢人**：
/// - 已经在场的单位不动（不会凭空少一个人）
/// - 场上人数 > 容量时，`has_room()` 自然为假，禁止继续上阵
/// - 玩家自己撤到不超编为止，界面上的 `n/cap` 会把这件事说清楚
///
/// # 演示态为什么直接返回
///
/// 演示阵容的容量在装配时就被钉住了（`Roster::pinned_capacity`），本系统
/// **不许**再按棋手等级改它。曾经这里没有这道闸，于是演示态开局第一帧就把
/// 容量从 6 压回 3，面板写着「全队 6/3」——用户报的"上场的英雄超过了人口
/// 限制"就是这个（2026-12-09）。
///
/// 判据读 `Roster` 上的那一位，而不是在这里再读一次 `TOG_DEMO_LEVELS`：
/// 两处读环境变量，改一处漏一处就是同一个 bug 再来一遍。
pub(crate) fn sync_roster_capacity(
    mut roster: ResMut<crate::board::Roster>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
) {
    if roster.pinned_capacity() {
        return;
    }
    let cap = crate::board::Roster::capacity_for(&data.config, &pilot, false);
    if cap == roster.capacity {
        return;
    }
    let before = roster.capacity;
    roster.set_capacity(cap);
    if cap > before {
        println!("人口上限提升到 {cap}（棋手 Lv{}）", pilot.level());
    } else {
        let why: Vec<String> = pilot
            .capacity_mods
            .iter()
            .map(|m| format!("{} {:+}", m.source, m.delta))
            .collect();
        println!(
            "人口上限降到 {cap}（棋手 Lv{}，{}）：场上 {} 尊，撤到 {cap} 以内前无法再上阵",
            pilot.level(),
            if why.is_empty() {
                "等级表".to_string()
            } else {
                why.join("、")
            },
            roster.gods.len()
        );
    }
}
