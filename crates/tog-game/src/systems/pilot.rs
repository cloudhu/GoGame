//! 棋手层：局内 1–6 级、人口上限、天赋记录。
//!
//! # 这一层为什么在 game 而不在 core
//!
//! 规则（加经验、连升、抽候选）在 `tog_core::pilot` 里，那里零依赖、可秒级单测。
//! 本文件只做三件事：从配置装配一个 [`Pilot`]、把等级翻成这一局的上限、
//! 记录已经拿过的天赋。
//!
//! 把它独立成模块而不是塞进 `cards.rs`：体力与棋手共用同一笔预算，
//! 但它们的**规则**不是一个东西。写在一起之后，下一个改体力的人会顺手改到棋手，
//! 而这两处的失败模式完全不同——体力算错是"多买一张牌"，棋手算错是"整局少一个人"。
//!
//! # 等级从哪来
//!
//! 正常路径是经验（每波 +2、花 2 体力买 2 经验）。
//! `TOG_DEMO_PILOT_LV=n` 可强制指定，供截图与"直接从后期开始试"。
//!
//! # 这里没有"已拿的天赋"
//!
//! 天赋三选一需要"升级时弹三个候选"的界面与"选了立刻生效"的消费点。
//! 前者要 UI，后者要战斗层的属性乘区——两样都还没有。
//! 所以本资源只记等级与身份，不记天赋：**记了却没人读的字段，
//! 下一个人会以为它在生效**。等三选一做起来时再加，那时它一加就有消费者。
//! 这是 `docs/16 §1.2` 明写过的开关——文档声明了而代码没有，就是一句空话，
//! 所以它在本文件里有了落点。

use bevy::prelude::*;
use tog_config::Config;
use tog_config::pilot::{PilotId, TalentBonus, TalentCfg, TalentEffect, TalentTier};
use tog_core::pilot::{Draft, LevelUp, MAX_LEVEL, PilotProgress};
use tog_core::run::Run;

use crate::board::Roster;
use crate::cards::Card;

/// 棋手资源。
#[derive(Resource)]
pub struct Pilot {
    /// 身份。决定主动技与可用铭文（铭文运行时尚未建立，见 `docs/18 §5`）。
    pub id: PilotId,
    /// 等级与经验。
    pub progress: PilotProgress,
    /// 人口修正（棋手自带 + 天赋 + 铭文 + 效果牌）。
    ///
    /// 存成"带来源的列表"而不是一个 `i8` 合计：玩家看到"人口 6"时
    /// 无法判断是自己等级不够，还是被棋手扣了一格；把来源留着，
    /// 界面才能说清"棋手·祭司 −1"。这也是 `sync_roster_capacity`
    /// 敢允许容量下降的前提——可见的代价才是代价。
    pub capacity_mods: Vec<CapacityMod>,
    /// 本局已拿的天赋 id（按拿到的顺序）。
    ///
    /// 存 id 而不是存整条 [`TalentCfg`]：天赋的数值口径只能有一份，
    /// 那就是 `pilot.ron`。缓存整条配置之后，改一次数值就会出现
    /// "本局拿的还是旧版本"的幽灵——而它只在跨版本读档时才看得见。
    pub taken: Vec<String>,
    /// 待选的天赋（升级时排队，选一张就弹出队首）。
    ///
    /// 用队列而不是单个字段：一次加经验可能连升两级（`add_xp` 返回 `Vec`），
    /// 而界面一次只显示三张。用一个字段会让第二次升级**覆盖**第一次，
    /// 症状是"连升两级只给了一次天赋"，且没有任何东西会报。
    pub offers: Vec<TalentOffer>,
    /// 每升一级额外返还的经验，按来源拆开（`docs/29 §7`）。
    ///
    /// 这是一个**派生缓存**，不是独立状态：真源在
    /// 「在场英雄的 `xp_on_level_up`」与「已拿天赋的 `TalentBonus`」。
    /// 缓存它的唯一原因是 `add_xp` 拿不到 `Roster`，而每次升级都去遍历
    /// 一遍阵容又太脏。刷新点收敛在 [`Pilot::sync_xp_bonus`]，
    /// 由 [`Pilot::gain_xp`] 在加经验前**强制**调一次——三个入口都走它，
    /// 于是"上阵朱武之后这一手买经验该不该便宜"不需要额外约定。
    pub xp_bonus: XpBonus,
}

/// 每升一级额外返还的经验，按来源拆开。
///
/// # 为什么不合成一个数
///
/// 日志要能说清"这 2 点是朱武给的，还是勤学天赋给的"。合成之后
/// 排查时只能回去数配置，而配置会变。拆开的成本是两个 `u32`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct XpBonus {
    /// 在场英雄被动（朱武的「神机」）。
    pub hero: u32,
    /// 已拿天赋（银档「勤学」）。
    pub talent: u32,
}

impl XpBonus {
    /// 合计返还量。
    #[must_use]
    pub fn total(self) -> u32 {
        self.hero.saturating_add(self.talent)
    }
}

/// 一次加经验的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XpGain {
    /// 升级事件，按发生顺序（含连锁返还引起的那些）。
    pub ups: Vec<LevelUp>,
    /// 因升级而额外返还的经验总量。
    ///
    /// 它已经加进进度里了，这个数只是给日志与界面用的账：
    /// "这一手买经验，升级本身又还了我 4 点"。
    pub refunded: u32,
}

impl XpGain {
    /// 最终停在哪一级（没有升级时为 `None`）。
    #[must_use]
    pub fn last_level(&self) -> Option<u8> {
        self.ups.last().map(|u| u.level)
    }
}

/// 一次天赋三选一。
#[derive(Debug, Clone)]
pub struct TalentOffer {
    /// 哪一档。
    pub tier: TalentTier,
    /// 触发它的等级（界面写"Lv4 金档"用）。
    pub level: u8,
    /// 候选天赋 id，长度 = 该档的 `picks`（池子不足时更短）。
    pub ids: Vec<String>,
}

/// 一条人口修正。
#[derive(Debug, Clone)]
pub struct CapacityMod {
    /// 来源（界面与日志用）。
    pub source: String,
    /// 增量，可正可负。
    pub delta: i8,
}

impl Pilot {
    /// 按配置与环境变量装配（`PilotId::default_pilot`，当前是穿越者）。
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        Self::for_pilot(config, demo_pilot().unwrap_or(PilotId::default_pilot()))
    }

    /// 装配指定棋手。
    ///
    /// 抽出来是为了让"换棋手"这件事有落点：棋手的代价与收益是配置里的
    /// `cost`/`gain`，人口修正在装配时读一次。写死 `Ascetic` 的话，
    /// 祭司的 −1 就永远测不到——而测不到的东西，下一个人会以为它不存在。
    #[must_use]
    pub fn for_pilot(config: &Config, id: PilotId) -> Self {
        let mut me = Self {
            id,
            progress: PilotProgress::new(),
            capacity_mods: Vec::new(),
            taken: Vec::new(),
            offers: Vec::new(),
            xp_bonus: XpBonus::default(),
        };
        // 棋手自带的代价与收益在装配时就落进修正表。
        //
        // 这一步让"人口 −1"**第一次真的生效**：在此之前
        // `Pilot::deploy_cap` 只是一行查表，祭司标价的那一格从来没扣过
        // （docs/19 §12.6）。默认棋手是苦修者，它的代价不碰人口，
        // 所以这条改动不会动到历史基线。
        if let Some(p) = config.pilot.pilot(id) {
            for (source, delta) in p.deploy_mods() {
                me.set_capacity_mod(source, delta);
            }
        }
        if let Some(lv) = demo_level() {
            me.progress = PilotProgress::at_level(lv);
        }
        // 配置越短越该早报错；`check_pilot` 已保证六级齐，这里只是把错误说清楚。
        debug_assert!(config.pilot.levels.len() >= usize::from(MAX_LEVEL));
        me
    }

    /// 当前等级。
    #[must_use]
    pub fn level(&self) -> u8 {
        self.progress.level()
    }

    /// 棋手的中文名（配置里那一份，不在代码里另写一遍）。
    #[must_use]
    pub fn name<'a>(&self, config: &'a Config) -> &'a str {
        config
            .pilot
            .pilot(self.id)
            .map_or("棋手", |p| p.name.as_str())
    }

    /// 这一级**基础**允许的上阵人数（等级表原值，不含修正）。
    #[must_use]
    pub fn base_deploy_cap(&self, config: &Config) -> u8 {
        config.pilot.level(self.level()).deploy_cap
    }

    /// 这一级**有效**上阵人数：`clamp(基础 + Σ修正, 1, 几何上限)`。
    ///
    /// 三个分量的分工见 `docs/19 §12.5`。这里只强调一件事：
    /// **几何上限是 32，不是 6，也不是 8**。棋盘回答"放不放得下"，
    /// "设计允不允许"由修正项的配平负责。
    #[must_use]
    pub fn deploy_cap(&self, config: &Config) -> u8 {
        tog_config::pilot::effective_capacity(
            self.base_deploy_cap(config),
            self.capacity_mods.iter().map(|m| m.delta),
            config.rooms.board.geometric_capacity(),
        )
    }

    /// 记一条人口修正。同来源覆盖，不叠加——
    /// 否则同一枚铭文被重复应用时会静默涨人口，而没有任何东西会报错。
    pub fn set_capacity_mod(&mut self, source: impl Into<String>, delta: i8) {
        let source = source.into();
        if let Some(slot) = self.capacity_mods.iter_mut().find(|m| m.source == source) {
            slot.delta = delta;
        } else {
            self.capacity_mods.push(CapacityMod { source, delta });
        }
    }

    /// 当前生效的人口修正（界面显示"基础 6 · 修正 +3 = 9"用）。
    #[must_use]
    pub fn capacity_breakdown(&self, config: &Config) -> (u8, i16, u8) {
        let base = self.base_deploy_cap(config);
        let sum: i16 = self.capacity_mods.iter().map(|m| i16::from(m.delta)).sum();
        (base, sum, self.deploy_cap(config))
    }

    /// 这一级能刷到的最高商店阶位。
    ///
    /// 商店层还没建，这个值现在只出现在界面上——但它必须是**从配置读的**，
    /// 而不是界面上写死的"6 阶"，否则商店建起来那天会发现两处不一致。
    #[must_use]
    pub fn rank_cap(&self, config: &Config) -> u8 {
        config.pilot.level(self.level()).rank_cap
    }

    /// 起手体力：`clamp(economy 基数 + 棋手修正, 0, max)`。
    ///
    /// # 为什么基数从 `economy.ron` 读，而修正从 `pilot.ron` 读
    ///
    /// 两张表各管一半：`stamina.start` 回答"没有棋手时是多少"，
    /// 棋手的 `cost`/`gain` 回答"这位棋手把它改成多少"。
    /// 在任一表里写一个能推出来的数，都会变成双真源——
    /// 症状是"改了配置，界面和结算各说一个数"。
    ///
    /// # 为什么夹到上限而不是允许超过
    ///
    /// `start` 与 `max` 在 `economy.ron` 里是两个数（8 与 12），
    /// 起手低于上限是常态。夹上界的唯一目的是防"某位棋手 +N 起手"
    /// 把那 4 点预留空间吃掉——那会让第一回合就能花掉一整局的预算。
    /// 夹下界是防负数：`u32` 上回绕会变成四十多亿点体力。
    #[must_use]
    pub fn stamina_start(&self, config: &Config) -> u32 {
        let base = config.economy.stamina.start;
        let max = config.economy.stamina.max;
        let delta = config
            .pilot
            .pilot(self.id)
            .map_or(0, tog_config::pilot::PilotCfg::stamina_start_delta);
        let v = i64::from(base) + i64::from(delta);
        // 夹在 `0..=max` 内之后，`u32::try_from` 一定成功；兜底走 0 而不是
        // `unwrap`，因为这条路径在 release 下不该有能力把整局打成 panic。
        u32::try_from(v.clamp(0, i64::from(max))).unwrap_or(0)
    }

    /// 每回合恢复的体力：`max(0, economy 基数 + 棋手修正)`。
    ///
    /// 不夹上界：`per_turn` 是"每回合给多少"，而 `start_round` 里
    /// `(current + per_turn).min(max)` 已经把它夹住了。在这里再夹一次
    /// 会让"每回合 +5、上限 12"这种配置在两处各算一遍，而两处的边界不一样。
    #[must_use]
    pub fn stamina_per_turn(&self, config: &Config) -> u32 {
        let base = config.economy.stamina.per_turn;
        let delta = config
            .pilot
            .pilot(self.id)
            .map_or(0, tog_config::pilot::PilotCfg::stamina_per_turn_delta);
        u32::try_from((i64::from(base) + i64::from(delta)).max(0)).unwrap_or(0)
    }

    /// 这位棋手的淬炼是否免费（守炉人的收益）。
    ///
    /// 读配置而不是缓存成字段：缓存要在"换棋手 / 重开一局"两处失效，
    /// 而漏掉一处的症状是"重开后淬炼突然收费了"——只在第二局出现。
    #[must_use]
    pub fn reforge_free(&self, config: &Config) -> bool {
        config
            .pilot
            .pilot(self.id)
            .is_some_and(|p| p.reforge_free())
    }

    /// 这位棋手对**神火上限**的修正（穿越者的收益）。
    #[must_use]
    pub fn flame_max_delta(&self, config: &Config) -> i32 {
        config
            .pilot
            .pilot(self.id)
            .map_or(0, tog_config::pilot::PilotCfg::flame_max_delta)
    }

    /// 把神火上限的修正落进一局，返回 `(旧上限, 新上限)`。
    ///
    /// # 为什么正负两侧都要接
    ///
    /// 只接正的那一侧，`FlameMax(-1)` 会变成一条**配置写得出、审计数得出、
    /// 打开游戏却什么都没少**的账。那正是 `DeployCap` 空转两轮的形态，
    /// 也是这一轮 `check_pilot` 加对称性校验要防的东西——校验只能保证
    /// "两侧都标了 live"，保证不了"标了 live 的那两侧都真的改了数"。
    /// 所以这里按符号分两支，两支都落到 `Run` 上。
    ///
    /// 调用方不要拿返回值打日志除非 `before != after`：
    /// 其余四位棋手不碰神火，它们在默认局里必须一行都不多打。
    pub fn apply_flame_max(&self, run: &mut Run, config: &Config) -> (u8, u8) {
        let before = run.flame_max();
        let delta = self.flame_max_delta(config);
        if delta > 0 {
            run.grow_flame_max(u8::try_from(delta).unwrap_or(u8::MAX));
        } else if delta < 0 {
            // `shrink_flame_max` 把当前火一起夹到新上限，这正是"代价"该有的样子：
            // 上限是容错总量，降了就该当场收走超出的那部分。
            run.shrink_flame_max(u8::try_from(-delta).unwrap_or(u8::MAX));
        }
        (before, run.flame_max())
    }

    /// 升到下一级还差多少经验。满级返回 `None`。
    #[must_use]
    pub fn to_next(&self, config: &Config) -> Option<u32> {
        let curve = xp_curve(config);
        self.progress.remaining(&curve)
    }

    /// **补齐制**下升到下一级要花多少体力。满级返回 `None`。
    ///
    /// # 为什么 UI 不许自己算
    ///
    /// "缺口 × 汇率"看起来是一行算术，但它有四个输入（当前经验、等级曲线、
    /// 汇率、以及将来的折扣天赋）。任何一处被写进界面，就会出现
    /// "按钮上写 12、扣的是 17"——这类缺陷不会崩，只会让玩家失去信任。
    /// 所以价格只有这一个出口，按钮、toast、日志、量具都读它。
    ///
    /// 缺口为 0 时返回 `Some(0)`：那一帧刚好够升级、只是还没结算。
    /// 调用方按 `>= 1` 判断"这一笔值不值得点"，不要在这里替它编一个最小值。
    #[must_use]
    pub fn energy_to_next(&self, config: &Config) -> Option<u32> {
        let gap = self.to_next(config)?;
        let rate = config.economy.stamina.xp_per_energy.max(1);
        Some(gap.saturating_mul(rate))
    }

    /// 结算一个回合的**自然经验**，返回升级事件。
    ///
    /// `round` 从 1 起；`None` = 这一回合不结算（背水重打同一波）。
    ///
    /// # 为什么"重打"要显式传 `None`，而不是靠调用方自己判断
    ///
    /// 输了烧神火重打会**再走一遍** `start_round`。若这里无条件发经验，
    /// "故意输"就变成刷经验的最优解——输一波少一波香火，但那一波本来
    /// 也打不赢，于是刷经验永远划算。而症状是"某些局升级特别快"，
    /// 归因不到任何一处。所以"发不发"是调用方的显式决定，不是默认行为。
    ///
    /// 三条规则本身在 `tog_config::pilot::NaturalXp::for_round` 里，
    /// 这里只负责把它接到进度上——**规则与接线分开**，
    /// 于是"拍卖回合只发 3"这条能被单测直接钉住，不需要跑一局。
    ///
    /// # 为什么它要 `roster` 与 `pool`
    ///
    /// 自然经验也会触发升级，而升级会触发返还（朱武 / 勤学）。
    /// 返还量必须在这一刻按**当前阵容**算——所以这个入口不能只收 `round`。
    /// 走 [`Pilot::gain_xp`] 统一同步加成，避免"每波的经验不享受返还、
    /// 只有花钱买的才享受"这种只在实机才看得出来的差异。
    pub fn gain_natural_xp(
        &mut self,
        round: Option<u8>,
        roster: &Roster,
        pool: &[Card],
        config: &Config,
    ) -> XpGain {
        let Some(round) = round else {
            return XpGain::default();
        };
        let amount = config.pilot.natural.for_round(round);
        self.gain_xp(amount, roster, pool, config)
    }

    /// 按当前阵容与已拿天赋刷新 [`Pilot::xp_bonus`]。
    ///
    /// # 同名只算一次（取最大，不叠加）
    ///
    /// 上阵两张朱武占两个格子，但被动**不翻倍**。理由与
    /// [`Pilot::set_capacity_mod`] 的"同来源覆盖"同一条：允许叠加的话，
    /// "复制同名"会变成刷经验的最优解，而合成系统本来就在防这件事
    /// （`MergeBook` 的 `same_name_max_stacks`）。占位成本翻倍、
    /// 收益不翻倍，玩家就没有动机去钻这个洞。
    pub fn sync_xp_bonus(&mut self, roster: &Roster, pool: &[Card], config: &Config) {
        let hero = roster
            .gods
            .iter()
            .filter_map(|g| pool.iter().find(|c| c.name == g.name))
            .map(|c| c.xp_on_level_up)
            .max()
            .unwrap_or(0);
        let talent = self.talent_bonus(config).xp_on_level_up;
        self.xp_bonus = XpBonus { hero, talent };
    }

    /// 加经验，**先按当前阵容刷新返还加成**，再结算。
    ///
    /// # 这是唯一的对外入口
    ///
    /// 三条来源（回合自然经验、花体力买、效果牌「研读会」）都走它。
    /// 直接调 [`Pilot::add_xp`] 会漏掉 `sync_xp_bonus`——那不会崩，
    /// 只会让"上阵朱武之后买的经验没有返还"，而症状是"我明明上了朱武，
    /// 怎么没见它返还"。所以对外一律用这个，`add_xp` 留给夹具。
    pub fn gain_xp(
        &mut self,
        amount: u32,
        roster: &Roster,
        pool: &[Card],
        config: &Config,
    ) -> XpGain {
        self.sync_xp_bonus(roster, pool, config);
        self.add_xp(amount, config)
    }

    /// 加经验，返回升级事件。每次升级顺手把三选一排进队列。
    ///
    /// # 为什么排队写在这里，而不是各个调用点
    ///
    /// 「加经验」有三个入口：每波保底（`start_round`）、花体力买（`buy_pilot_xp`）、
    /// 效果牌「研读会」。任何一个入口漏掉排队，那一级的天赋就静默消失——
    /// 玩家只会觉得"这次升级没给我东西"，而日志里看不出任何异常。
    /// 收敛到这一个函数之后，新增入口**不可能**漏。
    ///
    /// # 连锁返还（`docs/29 §7`）
    ///
    /// 升级会触发"每级返还 N 经验"（朱武在场 / 勤学天赋）。返还的经验
    /// 可能又够升一级，于是要再来一轮。这是**正反馈**，必须证明它收敛：
    /// 返还 2 点、最小需求 7 点，每轮最多把进度推进 2/7，不可能自举。
    /// 但配置写错（`xp_on_level_up ≥ 每级需求`）会真的挂死，所以有一道
    /// `MAX_CHAIN` 硬闸——宁可少升一级并打一行日志，也不要卡住整个进程。
    ///
    /// 加成在循环**外**快照一次：本次升级**拿到**的「勤学」不该在这次
    /// 升级里生效。否则"选牌 → 返还 → 再升级 → 再选牌"会在一次点击里雪崩，
    /// 而玩家看到的是等级连跳三四级、天赋面板叠成一摞。
    pub fn add_xp(&mut self, amount: u32, config: &Config) -> XpGain {
        let curve = xp_curve(config);
        let bonus = self.xp_bonus.total();
        let mut ups: Vec<LevelUp> = Vec::new();
        let mut refunded = 0u32;
        let mut to_add = amount;
        // 正常最多 2–3 轮；32 是"配置被改坏"的硬闸，不是设计参数。
        const MAX_CHAIN: u32 = 32;
        let mut chains = 0u32;

        loop {
            let step = self.progress.add_xp(to_add, &curve);
            let levels = u32::try_from(step.len()).unwrap_or(u32::MAX);
            for up in &step {
                if let Some(offer) = self.make_offer(config, up.level) {
                    self.offers.push(offer);
                }
            }
            ups.extend(step);

            // 没升级 = 这一笔经验只是进了进度，连锁到此为止。
            if levels == 0 || bonus == 0 {
                break;
            }
            let refund = levels.saturating_mul(bonus);
            refunded = refunded.saturating_add(refund);
            to_add = refund;

            chains += 1;
            if chains >= MAX_CHAIN {
                println!(
                    "! 升级返还在 {MAX_CHAIN} 轮后仍未收敛（每级返还 {bonus}）：\
                     检查 xp_on_level_up 是否 ≥ 该级需求"
                );
                break;
            }
        }

        XpGain { ups, refunded }
    }

    /// 本局已拿天赋的聚合账。
    ///
    /// 每次调用都重算，不缓存：账的成本是十几条枚举的匹配，
    /// 而缓存要维护"什么时候失效"——失效漏一处的症状是
    /// "新拿的天赋不生效，重进一次才生效"，最难复现的一类。
    ///
    /// 直接把 `&self.taken` 交给配置层（那边对 `AsRef<str>` 泛型），
    /// 不再拼一个 `Vec<&str>`：那是一次纯粹为了适配签名而做的堆分配。
    #[must_use]
    pub fn talent_bonus(&self, config: &Config) -> TalentBonus {
        config.pilot.talent_bonus(&self.taken)
    }

    /// 是否有一张待选的天赋。为真时其它输入应当锁住。
    ///
    /// 不锁的后果不是崩溃，是玩家能在选天赋的同时开战——
    /// 于是这一波打完了、天赋还没选，而面板还挂着。
    #[must_use]
    pub fn has_pending_talent(&self) -> bool {
        !self.offers.is_empty()
    }

    /// 队首那次三选一。
    #[must_use]
    pub fn pending_talent(&self) -> Option<&TalentOffer> {
        self.offers.first()
    }

    /// 选队首那次三选一里的第 `idx` 张。
    ///
    /// 越界或没有待选时返回 `None`（不改任何状态）：界面可能因为
    /// 一帧的时序差异点到一个已经弹出的面板，拒绝比 `panic` 合适。
    ///
    /// # 为什么返回借用，而不是一份拷贝
    ///
    /// 名字与说明**属于配置**，调用方只是拿去格式化一行提示。以前这里返回
    /// 一个自带三个 `String` 的 `PickedTalent`，等于每点一次天赋做三次
    /// 堆分配，只为了让调用方读一遍就扔掉。返回 `&'a TalentCfg` 之后
    /// 分配只剩一次——`id` 那一次躲不掉，它要进 `taken` 成为本局的所有权数据。
    ///
    /// 借用来自 `config`（`'a`）而不是 `self`，所以调用方可以一边拿着
    /// 这张卡的名字、一边继续读 `self.taken`——`self` 在这一步已经改完了。
    pub fn pick_talent<'a>(
        &mut self,
        idx: usize,
        config: &'a Config,
    ) -> Option<(&'a TalentCfg, TalentTier)> {
        let tier = self.offers.first()?.tier;
        let id = self.offers.first()?.ids.get(idx)?.clone();
        // 配置里查不到这张：说明 id 的来源与 `pilot.ron` 脱节了。
        // 这种时候**不能**默默把 offer 弹掉——那等于白送一次升级。
        //
        // 也不 panic：候选池里的 id 全部来自 `talents.items`，所以这条分支
        // 在构造上不可达；真被触发只可能是有人手改了 `offers`。
        // 一行日志 + 不弹队首，玩家还能选另外两张，而游戏不会闪退。
        let Some(cfg) = config.pilot.talents.items.iter().find(|t| t.id == id) else {
            println!("! 天赋 id「{id}」不在 pilot.ron：这张候选跳过（队首未弹出）");
            return None;
        };
        self.taken.push(id);
        self.offers.remove(0);
        Some((cfg, tier))
    }

    /// 这一级该给哪一档的三张候选。
    ///
    /// 抽不满时返回剩下的那几张（`Draft::offer` 不重复凑数）——
    /// 金档 9 条里有 6 条还没实装，但**仍在池子里**：
    /// 滤掉它们会让 Lv4 只剩两行候选、Lv6 一张都抽不出，
    /// 那等于用一个看不见的规则告诉玩家"你的升级没了"。
    fn make_offer(&self, config: &Config, level: u8) -> Option<TalentOffer> {
        let tier = config.pilot.level(level).talent_tier?;
        let full: Vec<String> = config
            .pilot
            .talent_pool(tier, &[])
            .into_iter()
            .map(|t| t.id.clone())
            .collect();
        let mut draft: Draft<String> = Draft::new();
        // 已拿的、**以及队列里还没选的那几组候选**，都算已占用。
        //
        // 为什么队列里的也要占位：一次加经验可能连升两级，两次候选在同一轮里
        // 生成，而 `taken` 要到玩家点选才变。不排除的话，第一组和第二组可能
        // 同时出现「淬火」——玩家从第一组选走它，第二组还摆着一张已经拿过的，
        // 选它就是拿第二遍。
        //
        // 代价是第二组从略小的池子里抽（银档 10 条少 3 条，仍然够三选一），
        // 换来的是"同一时刻不存在两张重复候选"这个硬保证。
        let queued = || self.offers.iter().flat_map(|o| o.ids.iter());
        for item in &config.pilot.talents.items {
            if item.tier != tier {
                continue;
            }
            if self.taken.contains(&item.id) || queued().any(|q| *q == item.id) {
                draft.take(item.id.clone());
            }
        }
        let picks = config
            .pilot
            .tier_rule(tier)
            .map_or(3, |r| usize::from(r.picks));
        let mut state = talent_seed(level, self.taken.len());
        let mut roll = |upper: usize| -> usize {
            if upper == 0 {
                return 0;
            }
            // splitmix64 的一步：常数来自参考实现，不自己编。
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            usize::try_from((z ^ (z >> 31)) % upper as u64).unwrap_or(0)
        };
        let ids = draft.offer(&full, picks, &mut roll);
        if ids.is_empty() {
            return None;
        }
        Some(TalentOffer { tier, level, ids })
    }

    /// 退回开局状态。新一局必须调用。
    ///
    /// 之前 `restart_run` 重置了阵容、手牌、体力、商店、装备，**唯独没有重置棋手**。
    /// 症状是第二局一起手就带着上一局的等级——而等级直接给人口与商店阶位，
    /// 于是"第二局特别容易"会被归因成数值问题，永远查不到这行漏掉的重置。
    /// 天赋加进来之后这条更贵：上一局抽的牌会跟着进新的一局。
    pub fn reset_for_new_run(&mut self, config: &Config) {
        *self = Self::for_pilot(config, self.id);
    }
}

/// 从配置取出六级需求曲线。
#[must_use]
pub fn xp_curve(config: &Config) -> Vec<u32> {
    config.pilot.levels.iter().map(|l| l.xp_to_next).collect()
}

/// 天赋三选一没选完时，锁住其它输入。
///
/// # 为什么必须锁
///
/// 不只是"体验上应该锁"。`board.rs` 的 `handle_input` 用**数字键 1–6 选神**，
/// 而三选一也用 1/2/3。不锁的话按一次 `1` 会同时做两件事：选中场上第一尊，
/// 并从三张里挑走第一张——玩家以为自己只是在选天赋，回头发现选中的神变了。
///
/// 这类"两个系统抢同一个键"的冲突，症状是"偶尔选错"，最难归因的一类。
#[must_use]
pub fn talent_locked(pilot: &Pilot) -> bool {
    pilot.has_pending_talent()
}

/// 结算一条**即时**天赋效果（选牌那一刻发生一次）。
///
/// # 为什么单独一条路径，而不是塞进 `TalentBonus`
///
/// `TalentBonus` 的语义是"本局持续生效的修正"：属性、暴击、香火/波。
/// 它们的消费点是每帧或每次结算。赊账不是——它是一次交换，
/// 若混进那本账，任何一个"每次读账就应用一次"的消费点都会让它
/// **每帧 +20 体力**，而症状是"体力怎么花不完"。
///
/// 所以即时效果显式走这个函数，且**只有选牌这一个入口**。
/// 返回值是给界面的一行结果说明：交换发生了多少，要报出来。
pub fn apply_instant(
    effect: TalentEffect,
    stamina: &mut crate::cards::Stamina,
    run: &mut Run,
) -> Option<String> {
    let TalentEffect::BorrowStamina { amount, flame_cost } = effect else {
        return None;
    };
    let lost = run.shrink_flame_max(flame_cost);
    // 饱和加而不是夹到 `max`：这张牌的卖点就是"本回合能多花"，
    // 夹到上限等于把 20 体力在 8/12 的局里削成 4 点。
    // 多出来的部分在下一回合 `start_round` 时被上限夹回——那是
    // "本回合内花掉"这句说明的实现，不是 bug。
    stamina.current = stamina.current.saturating_add(u32::from(amount));
    Some(format!(
        "体力 +{amount}（本回合花掉）· 神火上限 -{flame_cost}（收走 {lost} 点）"
    ))
}

/// 三选一的种子。
///
/// 与商店同一条约定：**固定**。种子固定意味着同一级永远抽到同一组候选，
/// 于是截图、录像、复现 bug 都对得上。代价是"每局的升级顺序一样"——
/// 一个 Demo 阶段可以接受，等有正式的 run seed 时换成它即可（只需改这一行）。
///
/// 分量是 `(等级, 已拿张数)`：只用等级不行——同一级可能因为连升被排两次，
/// 两次给同一组候选等于三选一变成"二选一 + 一张废牌"。
fn talent_seed(level: u8, taken: usize) -> u64 {
    let mut s = 0x7A1E_57C0_DEAD_BEEFu64 ^ u64::from(level);
    s = s.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ taken as u64;
    s ^ (s >> 29)
}

/// 调试开关：`TOG_DEMO_PILOT=n`。
///
/// 越界值被夹到 1–6 而不是报错：这是个开发期开关，
/// 打错一个数字就崩窗口会让截图流程很难受；而它永远不会进正式构建的玩法路径。
#[must_use]
pub fn demo_level() -> Option<u8> {
    std::env::var("TOG_DEMO_PILOT_LV")
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .map(|lv| lv.clamp(1, MAX_LEVEL))
}

/// 调试开关：`TOG_DEMO_PILOT=Keeper`（按 `PilotId` 的名字，大小写不敏感）。
///
/// # 为什么需要这个开关
///
/// 四位棋手的代价与收益互斥，而默认是苦修者——它两侧都还没接，
/// 于是"守炉人起手 −4 体力"、"祭司每回合 +1"这两条在实机上**永远看不到**。
/// 本项目的记录里，"只靠单测证明"已经骗过两次（薪火接线、助燃接线都是
/// 量的与玩的两个游戏）。有了这个开关，实机日志里能直接读到
/// `体力 4/12` 与一行不扣体力的升阶。
///
/// 认不出来就当作没设，而不是 panic：开发期开关打错一个字母就崩窗口，
/// 会让截图与验证流程很难受；它永远不会进正式玩法路径。
#[must_use]
pub fn demo_pilot() -> Option<PilotId> {
    let raw = std::env::var("TOG_DEMO_PILOT").ok()?;
    let raw = raw.trim();
    PilotId::ALL
        .into_iter()
        .find(|id| format!("{id:?}").eq_ignore_ascii_case(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::load_dir(&Config::default_dir()).expect("配置应能加载")
    }

    /// 造一张只关心经验被动的卡。其余字段与"谁在场上"无关，给占位值。
    fn xp_card(name: &str, xp_on_level_up: u32) -> Card {
        Card {
            name: name.to_string(),
            pantheon_id: "Earth".to_string(),
            pantheon: "土".to_string(),
            pantheon_full: "山河·土德".to_string(),
            role: "战术".to_string(),
            proto: tog_config::combat::ProtoKeyCfg::Mage,
            proto_label: "法师 · 法术".to_string(),
            tag: "阵图".to_string(),
            note: String::new(),
            resonance: String::new(),
            color: Color::WHITE,
            art: tog_core::Art::Bulwark,
            rank: 4,
            cost: 3,
            is_neutral: false,
            is_core: false,
            xp_on_level_up,
        }
    }

    /// 造一个上阵单位。名字是唯一被读的字段（在场判定按名字）。
    fn god(name: &str, id: u32) -> crate::board::GodEntry {
        crate::board::GodEntry {
            id,
            name: name.to_string(),
            pantheon: crate::board::PantheonView {
                id: "Earth".to_string(),
                name: "土".to_string(),
                color: Color::WHITE,
                is_neutral: false,
            },
            proto: tog_config::combat::ProtoKeyCfg::Mage,
            level: 1,
            merges: 0,
            awake: false,
            rank: 4,
            art: tog_core::Art::Bulwark,
            row: 0,
            col: 0,
            is_core: false,
        }
    }

    /// 只有朱武在场才给返还；同名上两张**不叠加**。
    ///
    /// # 为什么钉"不叠加"
    ///
    /// 允许叠加的话，"复制同名"会成为刷经验的最优解，而合成系统
    /// （`MergeBook` 的 `same_name_max_stacks`）本来就在防这件事。
    /// 占位成本翻倍、收益不翻倍，玩家才没有动机去钻这个洞。
    #[test]
    fn 只有朱武在场才给返还且同名不叠加() {
        let c = config();
        let pool = vec![xp_card("朱武", 2), xp_card("林冲", 0)];
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);

        let mut none = crate::board::Roster::empty(6);
        none.deploy(god("林冲", 1));
        me.sync_xp_bonus(&none, &pool, &c);
        assert_eq!(me.xp_bonus.hero, 0, "林冲没有经验被动");

        let mut one = crate::board::Roster::empty(6);
        one.deploy(god("朱武", 1));
        me.sync_xp_bonus(&one, &pool, &c);
        assert_eq!(me.xp_bonus.hero, 2, "朱武在场，每级返还 2");

        let mut two = crate::board::Roster::empty(6);
        two.deploy(god("朱武", 1));
        two.deploy(god("朱武", 2));
        me.sync_xp_bonus(&two, &pool, &c);
        assert_eq!(me.xp_bonus.hero, 2, "同名两张不叠加：取最大，不求和");
    }

    /// 天赋的「勤学」也进同一个账，且与英雄被动**相加**。
    #[test]
    fn 勤学天赋与英雄被动相加() {
        let c = config();
        let pool = vec![xp_card("朱武", 2)];
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.taken.push("silver_study".to_string());

        let mut roster = crate::board::Roster::empty(6);
        roster.deploy(god("朱武", 1));
        me.sync_xp_bonus(&roster, &pool, &c);
        assert_eq!(me.xp_bonus.hero, 2);
        assert_eq!(me.xp_bonus.talent, 2, "银档勤学 = 每级 +2");
        assert_eq!(me.xp_bonus.total(), 4, "两个来源相加，不是取最大");
    }

    /// 升一级只返还一次，返还量进**下一级**的进度。
    #[test]
    fn 升级返还一次且进下一级进度() {
        let c = config();
        let need = c.pilot.level(1).xp_to_next;
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.xp_bonus = XpBonus { hero: 2, talent: 0 };

        // 恰好够一级：升级后返还 2 点，落在 Lv2 的进度里。
        let gain = me.add_xp(need, &c);
        assert_eq!(gain.ups.len(), 1, "刚好一级，不该连锁");
        assert_eq!(me.level(), 2);
        assert_eq!(gain.refunded, 2, "一级返还 2 点");
        assert_eq!(me.progress.xp(), 2, "返还要真的进 Lv2 的进度，不能只记账");
    }

    /// 返还可以连锁，但**不会自举**：2 点换不来一级（最小需求 7）。
    ///
    /// 这条钉的是"正反馈必须收敛"。若哪天有人把返还调到 ≥ 每级需求，
    /// 这里会从"多升一级"变成挂死——`MAX_CHAIN` 是兜底，这条测试是预警。
    #[test]
    fn 返还可以连锁但不会自举() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.xp_bonus = XpBonus { hero: 2, talent: 2 };
        // 给足"Lv1 + Lv2"两级再多一点：Lv1→2 后返还 4，Lv2→3 后返还 4，
        // 之后 4 点不足以撑起 Lv3→4（17），连锁停在这里。
        let two = c.pilot.level(1).xp_to_next + c.pilot.level(2).xp_to_next;
        let gain = me.add_xp(two + 1, &c);
        assert_eq!(me.level(), 3, "两级本金 + 返还不足以进 Lv4");
        assert_eq!(gain.refunded, 8, "升两级 × 每级 4 点返还");
        assert!(
            gain.ups.len() <= 3,
            "连锁次数应很少，实际 {} 次",
            gain.ups.len()
        );
    }

    /// 满级之后返还立刻停：不能出现"经验一直涨、等级不动"的假账。
    #[test]
    fn 满级后不再返还() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.progress = PilotProgress::at_level(MAX_LEVEL);
        me.xp_bonus = XpBonus { hero: 2, talent: 2 };
        let gain = me.add_xp(100, &c);
        assert!(gain.ups.is_empty(), "满级不该再有升级事件");
        assert_eq!(gain.refunded, 0, "没升级就没有返还");
    }

    #[test]
    fn 一级棋手只能上三个人满级才能铺满() {
        let c = config();
        let me = Pilot {
            id: PilotId::Ascetic,
            progress: PilotProgress::new(),
            capacity_mods: Vec::new(),
            taken: Vec::new(),
            offers: Vec::new(),
            xp_bonus: XpBonus::default(),
        };
        assert_eq!(me.deploy_cap(&c), 3, "Lv1 人口上限应与 pilot.ron 一致");
        assert_eq!(me.rank_cap(&c), 2, "Lv1 只出 1–2 阶");
        // 需求从配置读，不写死 7：曲线本身由 `config_contract` 钉，
        // 这里钉的是"Lv1 的上限与需求接得上"。
        assert_eq!(me.to_next(&c), Some(c.pilot.level(1).xp_to_next));

        let max = Pilot {
            id: PilotId::Ascetic,
            progress: PilotProgress::at_level(MAX_LEVEL),
            capacity_mods: Vec::new(),
            taken: Vec::new(),
            offers: Vec::new(),
            xp_bonus: XpBonus::default(),
        };
        assert_eq!(max.deploy_cap(&c), 6, "满级应能铺满 6 格");
        assert_eq!(max.to_next(&c), None);
    }

    #[test]
    fn 升一级之后人口上限才涨() {
        let c = config();
        let mut me = Pilot {
            id: PilotId::Ascetic,
            progress: PilotProgress::new(),
            capacity_mods: Vec::new(),
            taken: Vec::new(),
            offers: Vec::new(),
            xp_bonus: XpBonus::default(),
        };
        // 恰好一级：需求量从配置读，不写死
        let gain = me.add_xp(c.pilot.level(1).xp_to_next, &c);
        assert_eq!(gain.ups.len(), 1);
        assert_eq!(me.level(), 2);
        assert_eq!(me.deploy_cap(&c), 4, "Lv2 人口 4");
        assert_eq!(me.rank_cap(&c), 3, "Lv2 起能刷 3 阶");
    }

    /// 祭司的人口 −1 必须真的生效：满级 6 → 5。
    ///
    /// 这条以前不可能通过——`DeployCap(-1)` 在配置里写了两轮，
    /// 却从来没有消费者，祭司只拿到了体力、没付代价（docs/19 §12.6）。
    #[test]
    fn 祭司真的少一格人口() {
        let c = config();
        let mut priest = Pilot::for_pilot(&c, PilotId::Priest);
        priest.progress = PilotProgress::at_level(MAX_LEVEL);
        assert_eq!(priest.base_deploy_cap(&c), 6, "基础仍是 6");
        assert_eq!(priest.deploy_cap(&c), 5, "祭司的人口上限应比基础少一格");
        assert_eq!(
            priest.capacity_breakdown(&c),
            (6, -1, 5),
            "拆解应能归因到修正上，否则界面上无法解释为什么少一格"
        );
    }

    /// 天赋的正修正把人口推上去，且**同来源覆盖不叠加**。
    ///
    /// 叠加会让同一枚天赋被重复应用时静默涨人口——而那不报错，
    /// 只会在某局里出现一个多出来的位子。
    #[test]
    fn 天赋正修正推高人口且不重复叠加() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.progress = PilotProgress::at_level(MAX_LEVEL);
        for i in ["阵位扩展 I", "阵位扩展 II", "阵位扩展 III"] {
            me.set_capacity_mod(format!("天赋·{i}"), 1);
        }
        assert_eq!(me.deploy_cap(&c), 9, "基础 6 + 三格天赋 = 9");
        me.set_capacity_mod("天赋·阵位扩展 I", 1);
        assert_eq!(me.deploy_cap(&c), 9, "同来源应覆盖，不是叠加");
    }

    /// 升级会排一次三选一，档位跟着等级表走。
    #[test]
    fn 升级排一次三选一且档位跟着等级() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        assert!(me.offers.is_empty(), "Lv1 不该有待选");

        let gain = me.add_xp(c.pilot.level(1).xp_to_next, &c); // Lv1→Lv2
        assert_eq!(gain.ups.len(), 1);
        assert_eq!(me.offers.len(), 1, "升一级应排一次");
        let offer = me.pending_talent().expect("应有一次待选");
        assert_eq!(offer.tier, TalentTier::Silver, "Lv2 给银档");
        assert_eq!(offer.ids.len(), 3, "三选一 = 三张候选");
        assert_eq!(offer.level, 2);
    }

    /// 连升两级要排两次，而且两组候选**不许重叠**。
    ///
    /// 重叠的后果不是崩溃：玩家从第一组选走「淬火」，第二组还摆着一张淬火，
    /// 选它就是拿第二遍——而"同档不重复"是设计里的一条硬规则。
    #[test]
    fn 连升两级排两次且两组候选不重叠() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        // 一次给够两级：Lv1→2 与 Lv2→3 的需求之和。
        let two = c.pilot.level(1).xp_to_next + c.pilot.level(2).xp_to_next;
        let gain = me.add_xp(two, &c);
        assert_eq!(gain.ups.len(), 2, "{two} 点经验应连升两级");
        assert_eq!(me.offers.len(), 2, "两级应排两次，不许互相覆盖");

        let a = &me.offers[0].ids;
        let b = &me.offers[1].ids;
        let overlap: Vec<&String> = a.iter().filter(|id| b.contains(id)).collect();
        assert!(overlap.is_empty(), "两次候选出现重叠：{overlap:?}");
    }

    /// 选一张：入账、出队、并立刻进入聚合账。
    #[test]
    fn 选一张会记账并出队() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.add_xp(c.pilot.level(1).xp_to_next, &c);

        let before = me.offers.len();
        let (picked, tier) = me.pick_talent(0, &c).expect("应能选中");
        assert_eq!(me.taken, vec![picked.id.clone()], "选中的 id 必须入账");
        assert_eq!(tier, TalentTier::Silver, "Lv2 的候选是银档");
        assert_eq!(me.offers.len(), before - 1, "选完应出队");

        // 账要立刻反映出来：不需要"再启动一次"才生效。
        let bonus = me.talent_bonus(&c);
        let any = bonus.crit_pp != 0
            || bonus.faith_per_wave != 0
            || bonus.reroll_delta != 0
            || bonus.hand_delta != 0
            || bonus.stat_pct(true, tog_config::pilot::StatKind::Atk) != 0
            || bonus.stat_pct(true, tog_config::pilot::StatKind::Mag) != 0
            || bonus.stat_pct(true, tog_config::pilot::StatKind::Def) != 0
            || bonus.stat_pct(true, tog_config::pilot::StatKind::Res) != 0
            || bonus.stat_pct(true, tog_config::pilot::StatKind::Hp) != 0
            || bonus.stat_pct(true, tog_config::pilot::StatKind::AtkSpeed) != 0;
        assert!(any, "刚拿的天赋在账上是空的：{}", picked.name);
    }

    /// 拿过的银档不会再出现在银档候选里（跨档不受影响——但本作 id 不跨档）。
    #[test]
    fn 同档不会重复给已拿的() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.add_xp(c.pilot.level(1).xp_to_next, &c);
        let taken = me.pick_talent(0, &c).expect("应能选中").0.id.clone();

        // 越过金档直接再要一组银档候选：它不该包含已经拿过的那张。
        let again = me.make_offer(&c, 2).expect("银档池子还够");
        assert!(
            again.ids.iter().all(|id| *id != taken),
            "已拿的「{taken}」又出现在候选里"
        );
    }

    /// 天赋乘区真的落到属性上，且前排/后排各拿各的。
    ///
    /// 这条测的是"接上了"，不是"数值对不对"——数值在 config 的契约测试里。
    /// 两处分开的理由：乘区写错（比如乘成加法）在配置层看不出来。
    #[test]
    fn 天赋乘区落到属性且分前后排() {
        use tog_config::pilot::TalentBonus;
        use tog_core::combat::Stats;

        let c = config();
        let mut bonus = TalentBonus::default();
        // 直接用配置里的两条真效果，不手编数字：手编的数字会和配置漂开。
        for id in ["gold_vanguard", "silver_edge"] {
            let t = c
                .pilot
                .talents
                .items
                .iter()
                .find(|t| t.id == id)
                .expect("配置里应有这条");
            bonus.add(t.effect);
        }

        let base = |atk: f32| Stats {
            atk,
            mag: 0.0,
            max_hp: 100.0,
            def: 0.0,
            res: 0.0,
            atk_speed: 1.0,
            crit_rate: 0.0,
            crit_dmg: 1.5,
            pen: 0.0,
        };

        let mut front = base(100.0);
        bonus.apply(&mut front, true);
        assert!((front.atk - 120.0).abs() < 1e-4, "前排应 +20% ATK");
        assert!((front.crit_rate - 8.0).abs() < 1e-4, "暴击率是绝对百分点");

        let mut back = base(100.0);
        bonus.apply(&mut back, false);
        assert!((back.atk - 100.0).abs() < 1e-4, "后排不该吃到先锋");
        assert!(
            (back.crit_rate - 8.0).abs() < 1e-4,
            "暴击率对全队，不分前后"
        );

        // 空账必须是恒等：否则"没拿天赋"的局会凭空变强一点，
        // 而那点偏差会一路滚进曲线标定。
        let mut plain = base(100.0);
        TalentBonus::default().apply(&mut plain, true);
        assert!((plain.atk - 100.0).abs() < 1e-6);
        assert!((plain.crit_rate - 0.0).abs() < 1e-6);
    }

    /// 新一局必须把棋手退回开局：等级、天赋都要清。
    #[test]
    fn 重开一局会清掉等级与天赋() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.add_xp(c.pilot.level(1).xp_to_next, &c);
        let _ = me.pick_talent(0, &c);
        assert!(me.level() > 1 && !me.taken.is_empty());

        me.reset_for_new_run(&c);
        assert_eq!(me.level(), 1, "重开应回到 Lv1");
        assert!(me.taken.is_empty(), "重开应清掉天赋");
        assert!(me.offers.is_empty(), "重开应清掉待选");
    }

    /// 棋手的体力两条腿真的落地：起手、每回合。
    ///
    /// # 为什么默认棋手那两行最重要
    ///
    /// 苦修者不碰体力。它必须恰好等于 `economy.ron` 的基值——
    /// 因为它是默认棋手，而**整条量具基线、每一份历史日志、
    /// 每一个既有夹具都建立在那两个数上**。这一条红了意味着
    /// 所有"和上一轮对得上"的读数都不再可比，而症状是
    /// "曲线突然变了"，没人会想到是棋手。
    #[test]
    fn 体力修正按棋手落地() {
        let c = config();
        let base_start = c.economy.stamina.start;
        let base_turn = c.economy.stamina.per_turn;
        let of = |id| Pilot::for_pilot(&c, id);

        let ascetic = of(PilotId::Ascetic);
        assert_eq!(ascetic.stamina_start(&c), base_start, "苦修者不碰起手体力");
        assert_eq!(ascetic.stamina_per_turn(&c), base_turn, "也不碰每回合");

        let priest = of(PilotId::Priest);
        assert_eq!(
            priest.stamina_start(&c),
            base_start + 3,
            "祭司起手 +3（配置的 gain）"
        );
        assert_eq!(
            priest.stamina_per_turn(&c),
            base_turn + 1,
            "祭司每回合 +1——少了这一条，那 3 点在第 3 回合就花完了"
        );

        let keeper = of(PilotId::Keeper);
        assert_eq!(
            keeper.stamina_start(&c),
            base_start - 4,
            "守炉人起手 −4：只够买一张牌，这是四条棋手里唯一一个立刻兑现的代价"
        );
        assert_eq!(keeper.stamina_per_turn(&c), base_turn, "守炉人不碰每回合");

        // 穿越者是默认棋手，它的代价必须**当场**兑现——这条红了意味着
        // 第一局起手还是 8 点，而界面上写着"起手 −2"。
        let traveler = of(PilotId::Traveler);
        assert_eq!(
            traveler.stamina_start(&c),
            base_start - 2,
            "穿越者起手 −2（他是 1997 年的普通人，不是练家子）"
        );
        assert_eq!(traveler.stamina_per_turn(&c), base_turn, "不碰每回合");

        // 游方僧两侧都没接（等换位限制与装备槽系统），所以它在体力上是恒等。
        // 断言它而不是删掉，是为了让"第四位棋手存在但无事发生"这件事
        // 在测试里明说一次，而不是留给读者去猜。
        let wanderer = of(PilotId::Wanderer);
        assert_eq!(
            (wanderer.stamina_start(&c), wanderer.stamina_per_turn(&c)),
            (base_start, base_turn)
        );
    }

    /// 穿越者的收益：神火上限 +1，而且**只有他一个人**碰这根轴。
    ///
    /// # 为什么这条要逐个棋手点名
    ///
    /// 默认棋手从苦修者换成穿越者，是**第一次有默认棋手真的改动局内资源**。
    /// 若接线写错（比如 `flame_max_delta` 读错了人），症状是全队每一局都多一格火，
    /// 而那看起来像配平，不像 bug。所以这里逐个点名，而不是只断言穿越者。
    #[test]
    fn 只有穿越者改动神火上限() {
        let c = config();
        for id in PilotId::ALL {
            let want = if id == PilotId::Traveler { 1 } else { 0 };
            assert_eq!(
                Pilot::for_pilot(&c, id).flame_max_delta(&c),
                want,
                "{id:?} 对神火上限的修正不对"
            );
        }
        assert_eq!(
            PilotId::default_pilot(),
            PilotId::Traveler,
            "默认棋手是穿越者：第一局玩家看到的应该是他"
        );
    }

    /// 神火上限的修正确实落到 `Run` 上，且正负两支都走。
    ///
    /// 负那一支现在没有棋手用，但它必须是通的：只接正侧的话，
    /// 将来有人写一条 `FlameMax(-1)` 当代价，配置能过、审计数得出、
    /// 打开游戏却什么都没少——`DeployCap` 就这样空转过两轮。
    #[test]
    fn 神火上限修正落到局里且两侧都走() {
        use tog_core::level::{LevelCurve, LevelRange, LevelSegment, XpCurve};
        use tog_core::run::{RoomKind, Run, WaveSpec};

        let c = config();
        let curve = LevelCurve::new(
            LevelRange { min: 1, max: 999 },
            &[LevelSegment {
                from: 1,
                to: 999,
                per_level: 0.006,
            }],
        )
        .expect("夹具曲线");
        let mut run = Run::new(
            vec![WaveSpec {
                room: 1,
                kind: RoomKind::Battle,
                index: 1,
                total: 1,
                enemy_pv: 100,
                faith: 100,
            }],
            XpCurve {
                base: 15.0,
                per_level: 1.2,
                bonus_divisor: 12,
            },
            &curve,
            0,
        )
        .expect("夹具一局")
        .with_flame(5)
        .with_flame_cap(5);

        let traveler = Pilot::for_pilot(&c, PilotId::Traveler);
        assert_eq!(traveler.apply_flame_max(&mut run, &c), (5, 6));
        assert_eq!(run.flame(), 5, "上限涨了，当前火不动");

        // 苦修人：不碰这根轴，`before == after`——基线局靠这一条守住。
        let ascetic = Pilot::for_pilot(&c, PilotId::Ascetic);
        assert_eq!(ascetic.apply_flame_max(&mut run, &c), (6, 6));
    }

    /// 起手体力夹在 `0..=max` 内：`u32` 上回绕会变成四十多亿点。
    #[test]
    fn 起手体力夹在上限之内() {
        let c = config();
        // 直接改一份配置太贵（Config 不是随便构造的），所以这里验的是
        // `clamp` 的两个边界本身：任何棋手的修正都落在同一个夹取里，
        // 而"哪一位棋手 +N"是配置的事，不是这段代码的事。
        let start = Pilot::for_pilot(&c, PilotId::Priest).stamina_start(&c);
        assert!(
            start <= c.economy.stamina.max,
            "起手 {start} 超过了上限 {}：超过意味着第一回合就能花掉整局预算",
            c.economy.stamina.max
        );
    }

    /// 只有守炉人的淬炼免费。
    ///
    /// 这条用一个**否定**断言把另外三位钉住：`reforge_free` 若是写成
    /// "配置里有 `ReforgeFree` 就免费"之外的口径（比如按 `gain` 非空判断），
    /// 祭司与苦修人也会免费，而那会让整条淬炼经济线失效——
    /// 症状是"淬炼石永远够用"，看起来像配平宽松。
    #[test]
    fn 只有守炉人淬炼免费() {
        let c = config();
        for id in PilotId::ALL {
            let want = id == PilotId::Keeper;
            assert_eq!(
                Pilot::for_pilot(&c, id).reforge_free(&c),
                want,
                "{id:?} 的淬炼免费状态不对"
            );
        }
    }

    /// 赊账的即时结算：**一次**换体力、降上限，而不是每帧一次。
    ///
    /// # 为什么这条必须存在
    ///
    /// 即时效果最可能的错法不是"没生效"，是"生效太多次"：把它塞进
    /// `TalentBonus` 之后，任何一个按帧读账的消费点都会变成每帧 +20 体力，
    /// 而症状是"体力怎么花不完"——玩家会以为是自己算错了。
    /// 这条钉住"调用一次只发生一次"，并且钉住非即时效果在同一个入口上是恒等。
    #[test]
    fn 赊账即时结算一次且其它效果不动体力() {
        use tog_core::level::{LevelCurve, LevelRange, LevelSegment, XpCurve};
        use tog_core::run::{RoomKind, Run, WaveSpec};

        let curve = LevelCurve::new(
            LevelRange { min: 1, max: 999 },
            &[LevelSegment {
                from: 1,
                to: 999,
                per_level: 0.006,
            }],
        )
        .expect("夹具曲线");
        let mut run = Run::new(
            vec![WaveSpec {
                room: 1,
                kind: RoomKind::Battle,
                index: 1,
                total: 1,
                enemy_pv: 100,
                faith: 100,
            }],
            XpCurve {
                base: 15.0,
                per_level: 1.2,
                bonus_divisor: 12,
            },
            &curve,
            0,
        )
        .expect("夹具一局")
        .with_flame(5)
        .with_flame_cap(5);
        let mut stamina = crate::cards::Stamina {
            current: 8,
            max: 12,
            per_turn: 3,
            reroll_cost: 1,
        };

        let line = apply_instant(
            TalentEffect::BorrowStamina {
                amount: 20,
                flame_cost: 1,
            },
            &mut stamina,
            &mut run,
        )
        .expect("赊账是即时效果");
        assert!(line.contains("体力 +20"), "{line}");
        assert_eq!(
            stamina.current, 28,
            "可以超过上限：这张牌的卖点就是本回合多花"
        );
        assert_eq!(run.flame_max(), 4, "上限降 1");
        assert_eq!(run.flame(), 4, "当前火跟着降到新上限");

        // 再来一次就再扣一次——"一次"指的是"每次调用一次"，
        // 而不是"整局只许一次"；次数由 `offers` 与 `taken` 保证。
        apply_instant(
            TalentEffect::BorrowStamina {
                amount: 20,
                flame_cost: 1,
            },
            &mut stamina,
            &mut run,
        );
        assert_eq!(run.flame_max(), 3);

        // 非即时效果：不动体力、不动火。
        let before = (stamina.current, run.flame(), run.flame_max());
        assert!(
            apply_instant(TalentEffect::CritRateFlat { pp: 8 }, &mut stamina, &mut run).is_none(),
            "持续效果不该走即时入口"
        );
        assert_eq!((stamina.current, run.flame(), run.flame_max()), before);
    }
}
