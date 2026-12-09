//! round —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 一次"新回合开张"的结果。给提示行用，不参与任何判定。
pub(crate) struct RoundStart {
    /// 开张前的体力。
    pub stamina_before: u32,
    /// 实际恢复的体力（可能因上限被截断）。
    pub gained: u32,
    /// 开张前的棋手等级。
    pub level_before: u8,
    /// 开张后的棋手等级。
    pub level_after: u8,
    /// 这一回合实际发到的自然经验（0 = 第 1 回合 / 重打 / 已满级）。
    pub xp_gained: u32,
    /// 因升级而**额外**返还的经验（朱武在场 / 勤学天赋，`docs/29 §7`）。
    ///
    /// 与 `xp_gained` 分开：前者是规则给的，后者是"升级本身又还了你一点"。
    /// 合在一起的话，日志里 `+3` 到底是拍卖回合的 3、还是 1+2 的返还，
    /// 读的人要回去查时点表才能判断。
    pub xp_refunded: u32,
    /// 是否补满（背水那一次）。
    pub refilled: bool,
}

/// 这一次"开张"是哪一种来路。
///
/// # 为什么值得一个类型
///
/// 体力补不补满、经验发不发，本来是两件不同的事，但在 [`start_round`] 里
/// 它们永远一起被决定。分开写成 `refill: bool` + `round: Option<u8>` 的时候，
/// 四种组合全都合法，而其中两种是 bug：
///
/// | 组合 | 后果 |
/// |---|---|
/// | `(false, Some(r))` | 正常：打赢出结算页 |
/// | `(true, None)` | 正常：首次失败背水补满 |
/// | `(false, None)` | 正常：再次失败，只恢复不补满 |
/// | `(true, Some(r))` / `(false, Some(r))` 用在重打 | 刷经验 |
///
/// 收成枚举之后，第三列那种写法根本写不出来。这与 `ctx.rs` 那一节同源：
/// 聚合的目的不是省参数，是**让非法状态不可表达**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoundOpen {
    /// 回合真的推进到了第 `round` 回合：按 `pilot.ron` 的 `natural` 发经验。
    ///
    /// 回合号从 1 起，第 1 回合发 `first_round`（配置里是 0）。
    Advance(u8),
    /// 输了一波，退回本房第 1 波重打**同一波**：体力照给、货架照换，**经验不发**。
    ///
    /// 发经验就等于把"故意输"变成刷经验的最优解——输一波少一波香火，
    /// 而那一波本来也打不赢，于是刷经验永远划算。
    Retry {
        /// 首次失败补满体力（每局一次）。给两次同样会变成"故意输换体力"。
        refill: bool,
    },
    /// 拿不到回合号（这一波是最后一波 / 一局已结束）：体力与货架照常，**经验不发**。
    ///
    /// 与 [`RoundOpen::Retry`] 分开写，是因为两者"为什么不发"的理由不同：
    /// 一个是规则不许，一个是**没有下一回合可结算**。合成一支的话，
    /// 下一个人会以为"打完了最后一波"等于"这是一次重打"。
    Unknown,
}

/// 新回合开张：体力、棋手经验、货架，一次做完。
///
/// # 为什么是一个函数而不是两处 `if`
/// "进新回合"有**两个入口**：打赢后从结算页出来（[`grant_stamina`]，
/// 挂在 `OnExit(Reward)`），以及输了烧神火重打（`state::settle_battle`，
/// 从战斗页直接回整备）。两处各写一遍的话，"重打时商店不换货"
/// 这种偏差不会报错，只会让玩家觉得"重打的那一局特别难",
/// 然后把它归因成数值问题。
///
/// # 为什么抽货架也在这里
/// 回合之所以是回合，是因为**它给你新货**。只加体力不换货的话，
/// 第二波看到的三张牌和第一波一模一样，整备就退化成"看旧货架"——
/// 而玩家手里那 3 点体力也就只有"买那两张不想买的"一个去处。
///
/// # `open` 为什么是枚举而不是两个参数
///
/// 它原本是 `refill: bool` + `round: Option<u8>` 两个独立入参，见 [`RoundOpen`]。
/// 合成一个之后，"重打却发经验"与"推进却不发经验"这两种写法不可表达——
/// 而它们各自对应一个查不出来的症状：前者让"故意输"成为刷经验的最优解，
/// 后者让玩家的等级悄悄慢一拍。
pub(crate) fn start_round(
    stamina: &mut Stamina,
    pilot: &mut Pilot,
    shop: &mut Shop,
    pool: &[Card],
    roster: &crate::board::Roster,
    config: &Config,
    open: RoundOpen,
) -> RoundStart {
    let (refill, round) = match open {
        RoundOpen::Advance(round) => (false, Some(round)),
        RoundOpen::Retry { refill } => (refill, None),
        RoundOpen::Unknown => (false, None),
    };
    // 回合推进也要推进抽卡种子的两个分量之一。
    // 不推进的话，每回合的"自动上货"都是同一手牌——
    // 而症状是"商店从来不变"，看起来像 bug，其实是种子少了一个输入。
    shop.turn = shop.turn.saturating_add(1);
    shop.reroll_count = 0;

    let stamina_before = stamina.current;
    let level_before = pilot.level();
    stamina.current = if refill {
        stamina.max
    } else {
        (stamina.current + stamina.per_turn).min(stamina.max)
    };
    let gained = stamina.current - stamina_before;

    // 棋手的自然经验与体力在**同一个入口**结算（`docs/16 §1.1` 的第一条轨）。
    // 另开一个系统也能跑，但两处的时序迟早对不上，
    // 而症状是"偶尔少 1 点经验"——这种偏差不会报错，只会让配平表慢慢失真。
    //
    // 发多少由 `natural` 三个数决定（第 1 回合 0 / 拍卖 3 / 其余 1），
    // 而且**拍卖回合不叠加战斗的 1**——那是策划案规则 A，最容易写成 1+3。
    let xp_gained = round.map_or(0, |r| config.pilot.natural.for_round(r));
    // 走 `gain_natural_xp` 而不是 `add_xp`：它先按当前阵容刷新返还加成
    // （朱武在场 / 勤学天赋），再结算升级。少了这一步，"每波的自然经验"
    // 就不享受返还，而"花钱买的经验"享受——同一套规则两个价，
    // 玩家只会觉得返还是随机的。
    let xp = pilot.gain_natural_xp(round, roster, pool, config);
    let xp_refunded = xp.refunded;

    // ── 自动上货 ──
    //
    // 这里必须走**与手动刷新同一个** `reroll_offers`，包括同一个 `pity`：
    // 免费上货若绕开保底计数，就等于"白嫖一次不推进保底"，
    // 而保底的语义是"连续 N 波没出本命就必出"——被免费轮次冲掉之后，
    // 玩家永远等不到那一次。
    let pity_cfg = PityCfg {
        pantheon_misses: config.shop.pity.pantheon_misses,
        rank_drought_waves: config.shop.pity.rank_drought_waves,
    };
    // 教学货架：先挑，再抽。pin 是"覆盖第一格"的输入，不是抽的一部分
    // （理由见 `reroll_offers` 的文档：改 `count` 会让同一颗种子的整排货架变样）。
    let pin = tutor_card(
        config,
        shop,
        &roster.gods,
        &roster.book,
        pool,
        pilot.rank_cap(config),
    );
    reroll_offers(
        shop,
        pool,
        pilot.level(),
        pilot.rank_cap(config),
        pity_cfg,
        native_pantheon(roster),
        pin,
    );

    // 打一行货架。无头环境里没有眼睛，"这一回合换没换货"必须能被 diff 出来：
    // 否则验证 A1 的唯一手段就是截图，而截图看不出"和上一回合比变了没有"。
    println!(
        "货架：{}",
        shop.offers
            .iter()
            .map(|o| o
                .as_ref()
                .map_or_else(|| "—".to_string(), |c| format!("{}·{}阶", c.name, c.rank)))
            .collect::<Vec<_>>()
            .join(" / ")
    );

    RoundStart {
        stamina_before,
        gained,
        level_before,
        level_after: pilot.level(),
        xp_gained,
        xp_refunded,
        refilled: refill,
    }
}
