//! 经验这一本账：返还怎么算、连升怎么收敛、每次升级顺手排队天赋。
//!
//! # 三条来源，一个入口
//!
//! 回合自然经验、花体力买、效果牌「研读会」——三条路都走 `gain_xp`。
//! 直接调 `add_xp` 会漏掉 `sync_xp_bonus`：那不会崩，只会让"上阵朱武之后
//! 买的经验没有返还"，而症状是"我明明上了朱武，怎么没见它返还"。
//! 所以对外一律用 `gain_xp`，`add_xp` 留给夹具。

use tog_config::Config;
use tog_core::pilot::LevelUp;

use super::level::xp_curve;
use super::state::Pilot;
use super::{XpBonus, XpGain};
use crate::board::Roster;
use crate::cards::Card;

impl Pilot {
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

    /// 按当前阵容与已拿天赋刷新 `Pilot::xp_bonus`。
    ///
    /// # 同名只算一次（取最大，不叠加）
    ///
    /// 上阵两张朱武占两个格子，但被动**不翻倍**。理由与
    /// `Pilot::set_capacity_mod` 的"同来源覆盖"同一条：允许叠加的话，
    /// "复制同名"会变成刷经验的最优解，而合成系统本来就在防这件事
    /// （`MergeBook` 的 `same_name_max_stacks`）。占位成本翻倍、
    /// 收益不翻倍，玩家就没有动机去钻这个洞。
    pub fn sync_xp_bonus(&mut self, roster: &Roster, pool: &[Card], config: &Config) {
        let hero = roster
            .gods()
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
    /// 这是唯一的对外入口：三条来源（回合自然经验、花体力买、效果牌「研读会」）
    /// 都走它。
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
}
