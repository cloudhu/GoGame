//! deck —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 把 `shop.ron` 的起手卡组填进手牌槽（从 0 号槽开始，顺序即配置顺序）。
///
/// # 为什么反查用「行 + 角色位 + 阶位 + 原型」而不是神名
/// 写死"关胜"的话，改名/换阵容时这里不会报错，只会**静默少一张牌**——
/// 而"起手只有两张"看起来像设计，不像 bug。
///
/// # 为什么这里的定位逻辑不自己写一遍 filter
///
/// 定位的唯一实现在 `StartCardCfg::candidates`，`check_shop` 用同一个函数
/// 证明"恰好一尊"。两边各写一遍的后果不是报错，是**校验说唯一、填充取了另一尊**：
/// 两个函数都自认正确，玩家看到的是"起手给的神和策划写的不一样"。
///
/// # 为什么抽成函数
/// 开局与"重开一局"必须填出**一模一样**的手牌。两份实现迟早分叉，
/// 而分叉的症状是"第二局起手比第一局少一张"，第一次遇到会以为是随机。
fn fill_start_deck(config: &Config, pool: &[Card], slots: &mut [Option<HandCard>], seed: u64) {
    slots.fill(None);
    let mut written = 0usize;
    for item in &config.shop.start_deck {
        let pantheon = config
            .factions
            .pantheons
            .iter()
            .find(|p| p.id == item.pantheon)
            .unwrap_or_else(|| {
                panic!(
                    "起手卡组引用了不存在的行 {}（Config::validate 本应拦住）",
                    item.pantheon
                )
            });
        // 切片模式把"恰好一尊"写成代码而不是注释：多一尊、少一尊都走同一条 panic，
        // 不再有"取第一个"这条路可走。
        let hits = item.candidates(pantheon);
        let [god] = hits.as_slice() else {
            panic!(
                "起手卡组定位不是恰好一尊：{} 匹配到 {} 尊（check_shop 本应拦住）",
                item.locator(),
                hits.len()
            );
        };
        let name = god.name.clone();
        let card = pool
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("卡池里没有 {name}"));
        for _ in 0..item.count {
            if written < slots.len() {
                slots[written] = Some(HandCard::Hero(card.clone()));
                written += 1;
            }
        }
    }
    // 装备牌接在英雄牌后面。两者是并列的（`shop.ron` 的 `start_gear`
    // 与 `start_deck`），不是互斥——"三件装备 + 一对同名"这种开局
    // 下一轮很可能想试，所以顺序写死成"先英雄后装备"，不按需穿插。
    let rest = written.min(slots.len());
    fill_start_gear(config, &mut slots[rest..], seed);
}

/// 起手装备的进程级种子。
///
/// # 为什么不是写死一个常量
///
/// 原先种子写死，20 件成装里只有一件（冰心）会作为起手牌出现，
/// 玩家开了十局拿到十张冰心，而代码注释把它称作"随机"。
/// 这是**静默失效**：配置里 `start_gear: 1` 看着像随机发牌，
/// 量具与截图也都对得上，只有真的连开两局的人才会发现。
///
/// 默认基线取系统熵（单调时钟 + 进程号），每次发牌再叠一个递增序号：
/// 同一进程内重开一局也换牌，不同进程之间更不会重样。
/// `TOG_START_SEED` 固定基线后，第 N 次发牌在两次运行间完全一致——
/// 截图与量具要 diff，靠的就是这条可复现路径，不能靠"每次都撞巧"。
static START_SEED_BASE: OnceLock<u64> = OnceLock::new();
static START_SEED_SEQ: AtomicU64 = AtomicU64::new(0);

fn start_seed_base() -> u64 {
    *START_SEED_BASE.get_or_init(|| {
        if let Some(fixed) = crate::flags::get().start_seed {
            return fixed;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x5EED_0C0F_FEE1_D00D, |d| d.as_nanos() as u64);
        split_mix(nanos ^ (std::process::id() as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
    })
}

/// 取下一次起手发牌的种子。序号进 splitmix 而不是直接异或：
/// 连续整数异或只改低位，洗出来的牌会明显偏向某几件。
fn next_start_seed() -> u64 {
    let seq = START_SEED_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    split_mix(start_seed_base().wrapping_add(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)))
}

/// 往手牌里塞 `start_gear` 张随机装备牌，返回实际塞进去的张数。
///
/// `seed` 由调用方给（`next_start_seed()`），函数本身保持纯函数：
/// 同一份配置 + 同一颗种子 = 同一手牌，单测才能钉住"20 件件件可能"这类性质。
/// 把熵直接读进这个函数的话，测试就只能断言"看起来差不多"，
/// 而"永远只发第一件"这种 bug 恰恰在统计上过得去。
///
/// # 为什么按原型轮转挑
///
/// 三件都挑成战士件时，玩家买到的是三个法师就一件都穿不上——
/// 而卡面确实写着"战士件"，于是这局看起来像"运气差"，
/// 而不是"开局自己发了一手用不了的牌"。
/// 先保证每个原型各来一件，剩下的名额再补第二件同原型。
pub(crate) fn fill_start_gear(config: &Config, slots: &mut [Option<HandCard>], seed: u64) -> usize {
    let gears = &config.equipment.gear;
    let want = usize::from(config.shop.start_gear);
    if want == 0 || gears.is_empty() || slots.is_empty() {
        return 0;
    }

    // 按下标做一次 splitmix 再排序，等价于"用这颗种子洗牌"，
    // 但不引入 `rand` 依赖：洗牌结果完全由 `seed` 决定，不碰全局 RNG。
    let mut order: Vec<usize> = (0..gears.len()).collect();
    order.sort_by_key(|i| split_mix(seed ^ (*i as u64)));

    let mut picked: Vec<usize> = Vec::new();
    let mut seen_proto: Vec<ProtoKeyCfg> = Vec::new();
    // 两轮：第一轮"每种原型各一件"，第二轮"补满"。
    // 只写第一轮的话，原型比 `want` 少时才够；只写第二轮的话，
    // 前两件可能是同一原型——而"轮到第三件才穿得上"正是要避免的那种开局。
    for pass in 0..2 {
        for &i in &order {
            if picked.len() >= want {
                break;
            }
            // 第二轮从同一个 `order` 重头扫，**必须跳过第一轮已经拿过的下标**：
            // 否则原型比 `want` 少时（现在 20 件只有 5 个原型，`start_gear`
            // 一改到 6 就会撞上）第二轮的 `order[0]` 会把自己再发一次，
            // 玩家手里于是有两张指向同一件库存的牌——第二张永远穿不上，
            // 而一张"点了没反应"的牌比少发一张更难查。
            if picked.contains(&i) {
                continue;
            }
            if pass == 0 && seen_proto.contains(&gears[i].target_proto) {
                continue;
            }
            seen_proto.push(gears[i].target_proto);
            picked.push(i);
        }
    }

    let n = picked.len().min(slots.len());
    for (k, idx) in picked.into_iter().take(n).enumerate() {
        let g = &gears[idx];
        slots[k] = Some(HandCard::Gear(GearCard {
            idx,
            name: g.name.clone(),
            // 一律 T1：起手给 T2 等于白送一次淬炼，
            // 而"精英房值不值得打"（第一局装备层唯一的决策）会被这件事冲掉。
            tier: 1,
            target_proto: g.target_proto,
            pantheon: g.pantheon.clone(),
        }));
    }
    n
}

/// 一次 splitmix64。只用来把下标打散成可复现的伪随机序。
fn split_mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 重开一局：手牌回到起手卡组、体力回到起手值、商店重新开张。
///
/// 抽出来而不是在 `state.rs` 里重写一遍：这三件事的判据都在本模块，
/// 重写就意味着"重开后的商店"和"开局第一家店"用的是两套算法。
///
/// 体力要过 `pilot`（棋手的起手/每回合修正）：在这里再抄一遍 `cfg.start`
/// 会让第二局起手忽然变成"没有棋手"的那一档——而症状只在重开之后出现，
/// 第一局永远是正常的。
pub(crate) fn reset_run_start(
    config: &Config,
    pool: &CardPool,
    hand: &mut Hand,
    stamina: &mut Stamina,
    shop: &mut Shop,
    pilot: &Pilot,
) {
    fill_start_deck(config, &pool.0, &mut hand.slots, next_start_seed());
    stamina.current = pilot.stamina_start(config);
    stamina.per_turn = pilot.stamina_per_turn(config);
    shop.turn = 0;
    shop.reroll_count = 0;
    shop.refills = 0;
    shop.pending_refill.clear();
    shop.held.clear();
    shop.pity = PityStreak::default();
    let pity_cfg = PityCfg {
        pantheon_misses: config.shop.pity.pantheon_misses,
        rank_drought_waves: config.shop.pity.rank_drought_waves,
    };
    // 开局这一手没有 `Roster` 可看（还没上阵任何人），教学货架无从挑牌，
    // 所以给 `None`：第 1 波开战前的 `start_round` 会补上。
    reroll_offers(shop, &pool.0, 1, 2, pity_cfg, None, None);
}

/// 从配置建卡池、手牌、商店、体力。
///
/// 要读 `Pilot`：体力两条腿（起手、每回合恢复）都有棋手修正。
/// 这个资源由 `main` 在构建 App 时插入，早于一切系统，所以 `Startup` 读得到——
/// 与 `build_roster` 曾经读不到的那个坑不同（见函数尾部的注释）。
pub(crate) fn init_cards(
    mut commands: Commands,
    data: Res<GameData>,
    pilot: Res<crate::pilot::Pilot>,
) {
    let cfg = data.config.economy.stamina;
    let factions = &data.config.factions;

    let mut pool = Vec::new();
    for pantheon in &factions.pantheons {
        // 本命词条与共鸣是**阵营级**的，四尊神共用同一个。
        // 逐神写一份只会让 RON 变成四倍长，而且改一处漏三处。
        let tag = factions
            .native_tag(pantheon)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let resonance = factions
            .resonance_of(&pantheon.id)
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let color = pantheon_color(&pantheon.id);
        for god in &pantheon.gods {
            // 原型的伤害类型是卡面信息里唯一"玩家必须知道、但不写在名字里"的一条：
            // 法师打的是抗性，物理系打的是物防。不写出来的话，
            // 玩家会拿"攻击 68 的坦克"去比"法术 129 的法师"，然后得出错误的强弱结论。
            let proto = data.config.combat.prototype(god.proto).unwrap_or_else(|| {
                panic!(
                    "原型 {:?} 不在 combat.ron（Config::validate 本应拦住）",
                    god.proto
                )
            });
            // 卡面这一行给出**三条定位**（距离·伤害·功能），
            // 而不是"战士 · 物理"：后者只说了伤害腿，
            // 玩家读不到"它必须贴脸才能打"，也就没有布阵依据。
            let role_line = tog_core::BattleRole::of(
                proto.range,
                god.damage
                    .map_or_else(|| proto.damage.to_kind(), |d| d.to_kind()),
                god.func.to_func(),
            )
            .label();
            pool.push(Card {
                name: god.name.clone(),
                pantheon_id: pantheon.id.clone(),
                pantheon: pantheon.name.clone(),
                pantheon_full: pantheon.full_name.clone(),
                role: role_name(&god.role),
                proto: god.proto,
                proto_label: role_line,
                tag: tag.clone(),
                note: god.note.clone(),
                resonance: resonance.clone(),
                color,
                art: god.art.to_art(),
                rank: god.rank,
                cost: cfg.card_cost,
                is_neutral: pantheon.is_neutral,
                // 与上面 `role_name(&god.role)` 同一个来源、同一个判断时刻。
                is_core: god.role == "Core",
                // 在场时给棋手升级返还经验（朱武的「神机」）。抄一份而不是
                // 每次回查 `factions.ron`：卡池已经是"配置 → 运行时"的那次搬运，
                // 在这里多搬一个 `u32` 比给 `Pilot` 再开一条配置查询路径便宜。
                xp_on_level_up: god.xp_on_level_up,
            });
        }
    }
    let pool_len = pool.len();

    // 概率表从配置搬进规则层。搬的是**数据**不是引用：
    // `ShopTable` 在构造时就把行和验成 10000，之后每次抽样都不必再查。
    let rank_pct: Vec<[u32; 6]> = data
        .config
        .shop
        .rank_table
        .iter()
        .map(|r| {
            let mut row = [0u32; 6];
            for (i, v) in r.ranks.iter().take(6).enumerate() {
                row[i] = *v;
            }
            row
        })
        .collect();
    let cat_pct: Vec<[u32; 4]> = data
        .config
        .shop
        .category_table
        .iter()
        .map(|r| [r.hero, r.gear, r.effect, r.talent])
        .collect();
    let table = ShopTable::new(&rank_pct, &cat_pct)
        .unwrap_or_else(|e| panic!("shop.ron 的概率表非法（Config::validate 本应拦住）：{e}"));

    let mut shop = Shop {
        open: std::env::var("TOG_SHOP").is_ok(),
        offers: Vec::new(),
        turn: 0,
        reroll_count: 0,
        refills: 0,
        pending_refill: Vec::new(),
        held: std::collections::HashMap::new(),
        hold_cap: data.config.shop.pools.hero_hold_cap,
        table,
        pity: PityStreak::default(),
        offer_count: data.config.economy.shop.candidates as usize,
        run_seed: 0x5EED_0C0F_FEE1_D00D,
    };
    let pity_cfg = PityCfg {
        pantheon_misses: data.config.shop.pity.pantheon_misses,
        rank_drought_waves: data.config.shop.pity.rank_drought_waves,
    };
    reroll_offers(&mut shop, &pool, 1, 2, pity_cfg, None, None);

    let mut slots = vec![None; usize::from(cfg.hand_slots)];
    fill_start_deck(&data.config, &pool, &mut slots, next_start_seed());
    println!(
        "▶ 起手牌：{}",
        slots
            .iter()
            .flatten()
            .map(|c| c.name().to_string())
            .collect::<Vec<_>>()
            .join(" / ")
    );
    // 开发期开关：`TOG_DEMO_HAND=n` 直接塞 n 张不同的牌。
    // 折叠只在 7~8 张时才发生，而"买到 8 张"要按 7 次 A——人手验证可以，
    // 截图验证不行。和 `TOG_DEMO_LEVELS` 同一条理由：可复现的画面才是证据。
    if let Ok(n) = std::env::var("TOG_DEMO_HAND") {
        let n = n.parse::<usize>().unwrap_or(0).min(slots.len());
        for (i, slot) in slots.iter_mut().enumerate().take(n) {
            *slot = pool.get(i % pool.len().max(1)).cloned().map(HandCard::Hero);
        }
    }

    let hand_count = slots.iter().filter(|s| s.is_some()).count();
    commands.insert_resource(CardPool(pool));
    commands.insert_resource(Hand { slots });
    commands.insert_resource(shop);
    // 体力两条腿都过棋手：起手与每回合恢复。此前它们直接抄 `economy.ron`，
    // 于是祭司的 `StaminaStart(3)`/`StaminaPerTurn(1)` 与守炉人的
    // `StaminaStart(-4)` 一条都没落地——四位棋手里有两位的代价或收益
    // 只在配置文件里存在（`docs/18 §6.19`）。
    //
    // 这里存的是**已经算过棋手修正**的值，不是基数：`Stamina` 是玩法侧
    // 唯一的体力真源，HUD、买牌、买经验、升阶全部读它。存基数再在每个读点
    // 加修正，就会出现"HUD 显示 4、买牌判定按 8"这种各算一遍的分叉。
    let start = pilot.stamina_start(&data.config);
    let per_turn = pilot.stamina_per_turn(&data.config);
    commands.insert_resource(Stamina {
        current: start,
        max: cfg.max,
        per_turn,
        reroll_cost: cfg.reroll_cost,
    });
    // `Pilot` 不在这里插：它由 `main` 在构建 App 时插入，早于一切系统。
    // 放在 `PreStartup` 的话，`build_roster`（同样在 `PreStartup`，另一个插件）
    // 读不读得到它取决于调度顺序——这就是 `Roster::from_config` 曾经
    // 自己再造一个棋手的原因。
    commands.insert_resource(Toast::default());

    println!(
        "卡牌：池 {pool_len} 张 / 手牌 {}/{} / 体力 {}/{}（每回合 +{}）",
        hand_count, cfg.hand_slots, start, cfg.max, per_turn
    );
    // 只在真的被改过时报一行。默认棋手（苦修者）不碰体力，所以无头日志
    // 与接棋手之前**一字不差**——那是"基线没动"这句话的唯一证据。
    // 换成守炉人时这一行会把两个数并排写出来：不写基数的话，
    // 读日志的人会以为 `economy.ron` 里写的是 4。
    if start != cfg.start || per_turn != cfg.per_turn {
        println!(
            "棋手·{}：起手体力 {} → {}、每回合 {} → {}（基值 → 实际）",
            pilot.name(&data.config),
            cfg.start,
            start,
            cfg.per_turn,
            per_turn
        );
    }
}

/// `Core` / `Support` / `Tactic` → 中文。配置用英文枚举，界面上不该出现英文。
fn role_name(role: &str) -> String {
    match role {
        "Core" => "核心",
        "Support" => "辅助",
        "Tactic" => "战术",
        other => other,
    }
    .to_string()
}

/// 内容源：把卡池按阶位分桶，交给规则层去抽。
///
/// 规则层不认识"卡"，只认识"某一格里还有几个可选项"——这样 `tog-core` 依然零依赖，
/// 而这层可以自由决定卡怎么存。
///
/// # 两套下标必须分清
///
/// 规则层看到的 `idx` 是**某一阶桶内的第几个**，不是卡池里的位置。
/// 混用不会编译失败，只会让"Lv1 刷出 6 阶牌"——因为 1 阶桶的第 0 个
/// 恰好是池里某张 6 阶卡。这个 bug 真的发生过一次，所以换算只在 [`Self::resolve`] 一处做。
pub(crate) struct HeroSource<'a> {
    pool: &'a [Card],
    /// 每阶的卡池下标。
    by_rank: [Vec<usize>; 6],
    /// 持有数快照。
    ///
    /// 按值拷一份而不是借用 `Shop`：借用会让整个 `Shop` 在抽取期间被冻住，
    /// 而抽完还要写回 `offers` 与 `pity`。最多 32 项，拷一份比绕开借用检查便宜。
    held: std::collections::HashMap<String, u8>,
    cap: u8,
}

impl<'a> HeroSource<'a> {
    pub(crate) fn new(
        pool: &'a [Card],
        held: std::collections::HashMap<String, u8>,
        cap: u8,
    ) -> Self {
        let mut by_rank: [Vec<usize>; 6] = Default::default();
        for (i, c) in pool.iter().enumerate() {
            let r = usize::from(c.rank).saturating_sub(1);
            if let Some(slot) = by_rank.get_mut(r) {
                slot.push(i);
            }
        }
        Self {
            pool,
            by_rank,
            held,
            cap,
        }
    }

    /// 桶下标 → 卡池下标 → 卡。
    pub(crate) fn resolve(&self, rank: u8, idx: usize) -> Option<&'a Card> {
        let bucket = self.by_rank.get(usize::from(rank).checked_sub(1)?)?;
        self.pool.get(*bucket.get(idx)?)
    }
}

impl Source for HeroSource<'_> {
    fn size(&self, kind: CardKind, rank: u8) -> usize {
        if kind != CardKind::Hero {
            // 装备牌与效果牌还没有卡面（`config/shop.ron` 有效果牌内容，
            // 但装备/效果**买到之后没有去向**——没有背包，没有装备槽 UI）。
            // 返回 0 会让抽取器把权重重新归一到英雄上，
            // 这正是现在的实际行为：**阶位层已接，类别层未接**。
            return 0;
        }
        self.by_rank
            .get(usize::from(rank).saturating_sub(1))
            .map_or(0, Vec::len)
    }

    fn available(&self, kind: CardKind, rank: u8, idx: usize) -> bool {
        if kind != CardKind::Hero {
            return false;
        }
        self.resolve(rank, idx)
            .is_some_and(|c| self.held.get(&c.name).copied().unwrap_or(0) < self.cap)
    }

    fn key(&self, kind: CardKind, rank: u8, idx: usize) -> Option<u64> {
        // 键用**卡池下标**：同一尊神只在一个桶里，两种坐标都唯一，
        // 但用池下标能让"去重"与"取卡"共用一套坐标，少一次换算就少一次出错机会。
        let bucket = self.by_rank.get(usize::from(rank).checked_sub(1)?)?;
        let pool_idx = *bucket.get(idx)?;
        Some((u64::from(kind.index() as u8) << 40) | pool_idx as u64)
    }
}
