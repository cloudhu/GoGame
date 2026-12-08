//! 敌方棋手的经验账本：**和玩家同一套系统**。
//!
//! # 为什么不是另一张曲线
//!
//! 在这之前，敌方棋手的等级来自 `enemy_ai.ron` 的 `min_wave` 表——一张
//! "第几波到几级"的固定日程。它和玩家那张经验表是两套时钟：
//! 玩家花 20 点体力抢到 Lv5，对面还按表走。于是"抢等级"只买到自己变强，
//! 对手毫无反应——那不是对手，是一个计时器。
//!
//! 现在它和玩家共用三样东西，一条都不另写：
//!
//! | 项 | 真源 |
//! |---|---|
//! | 曲线（7/13/17/23/27，累计 87） | `pilot.ron` 的 `levels` |
//! | 回合发放（第 1 回合 0 / 普通 1 / 拍卖 3） | `pilot.ron` 的 `natural` |
//! | 体力换经验 | `economy.ron` 的 `xp_per_energy` |
//!
//! 唯一属于敌方的是 `enemy_ai.ron` 的 `energy_per_round`：它每回合花多少
//! 体力买经验。那笔体力不进玩家的钱包，但**汇率是同一杆秤**——
//! 否则两边都写着 Lv4、实际强度却不同源。
//!
//! # 它还会合成
//!
//! 玩家靠"同名三张"把一尊神顶到金身；敌方棋手现在也会：每回合从**敌将册**
//! 里抽一张牌，同名累计到 `same_name_max_stacks` 就觉醒。次数与
//! 等级加成全部读 `shop.ron` 的 `pools`——那是玩家那一套的数值，
//! 不给敌方另写一份"敌方合成更弱"的表。
//!
//! # 牌库是整本敌将册，不是本房编成（2026-12-08 实机修正）
//!
//! 第一版从**当前房的编成**里抽牌。单测用一张牌的编成测过，绿；
//! 实机跑一局，20 个回合的日志里 `合成 0 次`。
//!
//! 原因很硬：合成要 `same_name_max_stacks + 1 = 4` 张同名，而一个房只打
//! 1~2 个回合，那三张牌最多各抽到一次。**规则本身没问题，是抽牌池太小**。
//!
//! 所以牌库改成 `enemy_cards.ron` 里全部非预备役的牌。这不等于"县衙房
//! 抽出梁山的将"——抽到的牌只记在账本上（"对面在攒这一尊"），
//! **上场阵容仍由本房编成决定**。它攒的那一尊什么时候露面，看它打到哪一房。
//!
//! # 为什么"认准一尊攒到觉醒"
//!
//! 抽牌不是随机抓一张，而是像玩家一样**认准一尊喂**：在尚未觉醒的牌里挑
//! 自己攒得最多的那张，同分按牌库顺序。零随机，同一局重打抽到的还是同一张。
//!
//! 按 1 张/回合、4 张成觉醒算，它在第 4 / 8 / 12 / 16 回合各觉醒一尊。
//! 而牌库按"被几个房用到"降序排，最前面那几张正是跨房复用的通用编制，
//! 于是"合出来的那尊"总会在后面某一房真的站到棋盘上——
//! 攒了却永远不露面，和没攒是一样的（这一条也是实机抓出来的）。
//!
//! # 为什么账本在游戏层，而曲线在配置层
//!
//! 曲线是**规则**（`tog-core` + `pilot.ron`），账本是**这一局的过程**
//! （攒了多少、抽到了谁）。把过程写进配置就成了存档，而配置每次开局都该是干净的。

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::*;
use tog_config::Config;
use tog_core::pilot::PilotProgress;

use crate::data::GameData;
use crate::run::Session;

/// 敌方棋手的整局账本。
#[derive(Resource, Default, Debug)]
pub(crate) struct EnemyPilot {
    /// 等级与当前级内的经验。与玩家同一个结构体、同一条曲线。
    progress: PilotProgress,
    /// 已经结算到的回合号。只增不减——重打同一波不重复发。
    ///
    /// 与玩家的 `Session::xp_round` 是同一个判据，但**分开记**：
    /// 两边的账本生命周期不同（玩家换局会重建 `Session`，敌方在
    /// `restart_run` 里重置），共用一个数会让"玩家重开一局、敌方还记着上一局"
    /// 这种错位变得可能。
    claimed_round: u8,
    /// 同名卡累计张数（按 `enemy_cards.ron` 的牌 id，跨房累计）。
    copies: BTreeMap<String, u8>,
    /// 本局已觉醒的牌 id。
    awake: BTreeSet<String>,
    /// 累计花在买经验上的体力。
    energy_spent: u32,
    /// 已**觉醒**的尊数（`same_name_max_stacks` 次合成算一尊）。
    ///
    /// 不叫"合成次数"：每多一张同名就是一次合成（+`same_name_levels` 级），
    /// 而面板要报的是"对面有几尊已经金身"。两个数混用一个字段，
    /// 面板写"合成 3 次"、场上却一尊星标都没有——实机就是这个症状。
    awakened: u32,
}

/// 一次回合结算的结果，供日志与面板读。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Advance {
    /// 这一回合拿到多少经验（0 = 第 1 回合 / 重打 / 已满级）。
    pub xp: u32,
    /// 其中"买"来的部分。
    pub bought: u32,
    /// 这一回合升到了几级（没升级时与 `level_before` 相同）。
    pub level_before: u8,
    pub level_after: u8,
    /// 这一回合攒的牌 id（没有抽到为 `None`）。
    pub drawn: Option<String>,
    /// 抽到之后是否刚好凑满一份合成。
    pub merged: bool,
}

/// 敌方牌库：`enemy_cards.ron` 里全部**会被某房用到**的牌。
///
/// # 为什么不是"本房编成"
///
/// 合成要 4 张同名，而一个房只打 1~2 个回合。从本房那三张里抽，
/// 最多各抽到一次——实机日志里那 20 个回合的 `合成 0 次` 就是这么来的。
/// 牌库必须够大，才谈得上"攒"。
///
/// # 为什么按"被几个房用到"降序排
///
/// 第一版按配置书写顺序排，实机跑出来是这样：第 5 回合合成了一次
/// **杂兵**，而杂兵只在房 6 / 15 出现——玩家从头到尾看不到那一尊变强。
/// 攒了却不露面，和没攒一样。
///
/// 牌库顺序就是"它先认准哪一尊"。排在前面的是被最多房复用的通用编制
/// （步兵 / 骑兵各占三房），于是合出来的那尊在**后面某一房真的会站到
/// 棋盘上**，面板上那颗 ★ 才是一个能看见的结论，而不是日志里的一句话。
///
/// 同分按配置书写顺序（确定性），不用字典序：字典序会让「杜迁」这类
/// 只在一个房里露过一次的具名将排在前面。
///
/// 预备役与不属于任何房的牌直接剔除：攒到觉醒也永远没有上场机会。
#[must_use]
pub(crate) fn bestiary(config: &Config) -> Vec<String> {
    let file = &config.enemy_cards;
    let mut out: Vec<(usize, usize, String)> = Vec::new();
    for (idx, card) in file.cards.iter().enumerate() {
        if card.reserve {
            continue;
        }
        let uses = file
            .rooms
            .iter()
            .filter(|r| r.cards.iter().any(|id| id == &card.id))
            .count();
        if uses == 0 {
            continue;
        }
        out.push((uses, idx, card.id.clone()));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    out.into_iter().map(|(_, _, id)| id).collect()
}

impl EnemyPilot {
    /// 当前等级。
    #[must_use]
    pub(crate) fn level(&self) -> u8 {
        self.progress.level()
    }

    /// 累计经验（含已经花在升级上的）。
    ///
    /// 由 `progress` 现算而不是记一个字段：记一份就要在每次加经验时
    /// 顺手加一次，而它一旦和等级表对不上，没人能判断该信哪个。
    #[must_use]
    pub(crate) fn xp_total(&self, config: &Config) -> u32 {
        self.progress.xp_total(&crate::pilot::xp_curve(config))
    }

    /// 已觉醒的尊数。
    #[must_use]
    pub(crate) fn awakened(&self) -> u32 {
        self.awakened
    }

    /// 某张牌已经合成了几次（0..=`same_name_max_stacks`）。
    ///
    /// 第一次抽到是"本体"，不记合成；所以这里减 1。
    #[must_use]
    pub(crate) fn merges_of(&self, card: &str, max: u8) -> u8 {
        self.copies
            .get(card)
            .copied()
            .unwrap_or(0)
            .saturating_sub(1)
            .min(max)
    }

    /// 这张牌是否已觉醒。
    #[must_use]
    pub(crate) fn is_awake(&self, card: &str) -> bool {
        self.awake.contains(card)
    }

    /// 一局的起点。`restart_run` 必须调用它。
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// 结算一个回合：发经验、买经验、抽一张牌。
    ///
    /// # 三个参数各有各的必要
    ///
    /// - `round`：回合号（1 起）。与玩家同一个数，`None` = 这一回合不结算。
    /// - `pool`：**敌将册**（见 [`bestiary`]），不是本房编成。理由在文件头
    ///   "牌库是整本敌将册"那一节：本房三张牌凑不出四张同名。
    /// - `config`：曲线、汇率、合成上限全在里面，本函数一个数都不写死。
    ///
    /// # 为什么重打不重复发
    ///
    /// 输一波会退回本房第一波，重打赢了会再结算一次同一个回合号。
    /// 没有 `claimed_round` 这道闸，"故意输"就成了给对手送经验的最优解——
    /// 而它的症状是"某些局对面升级特别快"，归因不到任何一处。
    pub(crate) fn advance(
        &mut self,
        round: Option<u8>,
        pool: &[String],
        config: &Config,
    ) -> Advance {
        let Some(round) = round else {
            return Advance::default();
        };
        if round <= self.claimed_round {
            return Advance::default();
        }
        self.claimed_round = round;

        // ① 自然经验：**同一个函数**，不是同一张表的第二份实现。
        let natural = config.pilot.natural.for_round(round);
        // ② 买经验：汇率与玩家相同（`xp_per_energy`），预算来自 `enemy_ai.ron`。
        let rate = config.economy.stamina.xp_per_energy.max(1);
        let bought = config.enemy_ai.energy_per_round.saturating_mul(rate);
        let level_before = self.level();
        // 返回值是逐级明细，面板与日志只用前后两级（`level_before` / `level()`），
        // 所以这里不接。写成一个 `let _ =` 是为了让"我知道它返回了什么"看得见。
        let _ = self
            .progress
            .add_xp(natural + bought, &crate::pilot::xp_curve(config));
        self.energy_spent = self
            .energy_spent
            .saturating_add(config.enemy_ai.energy_per_round);

        // ③ 抽一张牌。**认准一尊攒**，不随机：敌方棋手的成长必须逐局可复现，
        //    同一局重打，它抽到的牌必须还是同一张——否则玩家在整备期看到的
        //    敌人与重打时看到的不是同一批。
        let mut drawn = None;
        let mut merged = false;
        if let Some(card) = self.pick(pool) {
            merged = self.draw(&card, config);
            drawn = Some(card);
        }

        Advance {
            xp: natural + bought,
            bought,
            level_before,
            level_after: self.level(),
            drawn,
            merged,
        }
    }

    /// 这一回合抽哪张：尚未觉醒的牌里，自己攒得最多的那张。
    ///
    /// # 这不是"随机抽卡"，是一个会合卡的对手
    ///
    /// 玩家侧做的是同一件事——把三张同名喂给同一尊，而不是雨露均沾。
    /// 敌方若也雨露均沾，`4` 张同名的门槛在 20 个回合里谁也过不去，
    /// "敌方会合成"就成了一句写在文档里的话。
    ///
    /// 同分保留牌库里靠前的那张（严格大于才换人），所以结果只取决于
    /// 牌库顺序，不取决于抽牌时机——重打同一波抽到的还是同一张。
    /// 已觉醒的牌直接跳过：再攒它没有意义，而它会让对面永远停在第一尊。
    fn pick(&self, pool: &[String]) -> Option<String> {
        let mut best: Option<(&String, u8)> = None;
        for id in pool {
            if self.awake.contains(id) {
                continue;
            }
            let copies = self.copies.get(id).copied().unwrap_or(0);
            if best.is_none_or(|(_, most)| copies > most) {
                best = Some((id, copies));
            }
        }
        best.map(|(id, _)| id.clone())
    }

    /// 记一张同名卡。凑满 `same_name_max_stacks` 次合成就觉醒。
    ///
    /// 返回**这一次是否刚好凑满一份**（用于日志与面板高亮）。
    fn draw(&mut self, card: &str, config: &Config) -> bool {
        let max = config.shop.pools.same_name_max_stacks.max(1);
        let slot = self.copies.entry(card.to_string()).or_insert(0);
        // 上限是"本体 + max 次合成"：再多抽到同一张也没有意义，
        // 记成更大的数会让面板写出 `合成 5/3` 这种读不懂的进度。
        *slot = (*slot).saturating_add(1).min(max.saturating_add(1));
        let merges = slot.saturating_sub(1);
        if merges >= max && self.awake.insert(card.to_string()) {
            self.awakened = self.awakened.saturating_add(1);
            return true;
        }
        false
    }

    /// 面板上的一行：`Lv4 · 37/60 · 已买 12 体力 · 觉醒 1 尊`。
    #[must_use]
    pub(crate) fn summary(&self, config: &Config) -> String {
        let curve = crate::pilot::xp_curve(config);
        let need = if self.progress.is_max() {
            "满级".to_string()
        } else {
            format!(
                "{}/{}",
                self.progress.xp(),
                curve
                    .get(usize::from(self.progress.level() - 1))
                    .copied()
                    .unwrap_or(0)
            )
        };
        format!(
            "Lv{} · {need} · 已买 {} 体力 · 觉醒 {} 尊",
            self.level(),
            self.energy_spent,
            self.awakened
        )
    }
}

/// 每回合结算敌方棋手的经验与抽牌。
///
/// 挂在 `OnExit(Reward)`，与玩家的 `grant_stamina` 同一个时刻：
/// 两边读到的是同一个 `Session::round_no`，于是"这一回合"只有一个定义。
///
/// 读 `Session::round_no` 而不是 `Run::wave_no()`：后者在清完房、
/// 下一房还没装进来的那一帧被 `min(len)` 钳住——过地图那一回合会少发。
/// 这一点与玩家侧踩过的坑完全同源（见 `cards.rs::grant_stamina` 的注释）。
fn advance_enemy_pilot(session: Res<Session>, data: Res<GameData>, mut enemy: ResMut<EnemyPilot>) {
    // 牌库是整本敌将册（见 `bestiary` 的说明），不随房变。
    let pool = bestiary(&data.config);
    // 房号只为日志服务：结算那一刻游标已经推进，要回查**刚打完那一波**
    // 属于哪个房，只能按回合号（`Run::wave_at`）。没有它，日志里那一行
    // 经验就说不清是"哪一房之后发的"，而对账时要的正是这个。
    let room = session
        .round_no
        .and_then(|r| session.run.wave_at(usize::from(r)))
        .map(|w| w.room);

    let r = enemy.advance(session.round_no, &pool, &data.config);
    if r.xp == 0 && r.drawn.is_none() {
        return;
    }
    let draw = r
        .drawn
        .map_or_else(String::new, |id| format!(" · 攒「{id}」"));
    // 累计经验一并报出：单看"这一回合 +3"看不出对面离下一级还差多少，
    // 而玩家真正会问的是"它怎么又升级了"。
    println!(
        "敌棋手（第 {} 回合{}）：经验 +{}（买 {}）· 累计 {} · Lv{} → Lv{}{draw}",
        session
            .round_no
            .map_or_else(|| "—".to_string(), |r| r.to_string()),
        room.map_or_else(String::new, |r| format!(" · 房 {r}")),
        r.xp,
        r.bought,
        enemy.xp_total(&data.config),
        r.level_before,
        r.level_after
    );
    if r.merged {
        println!(
            "敌棋手：同名卡凑满，觉醒一尊（本局第 {} 尊）→ 该牌此后带 ★ 与 ×{:.2} 面板",
            enemy.awakened(),
            data.config.shop.pools.awake_pv_mult
        );
    }
}

/// 敌方棋手的经验账本插件。
pub(crate) struct EnemyPilotPlugin;

impl Plugin for EnemyPilotPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EnemyPilot>()
            .add_systems(OnExit(crate::state::AppState::Reward), advance_enemy_pilot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tog_core::pilot::MAX_LEVEL;

    fn config() -> Config {
        Config::load_dir(&Config::default_dir()).expect("配置应能加载")
    }

    /// 测试用的最小牌库。真实牌库见 [`bestiary`]——它必须有几十张，
    /// 否则"攒四张同名"这件事在整局里根本发生不了（实机踩过）。
    fn pool() -> Vec<String> {
        vec!["za_bing".to_string(), "gong_jian_shou".to_string()]
    }

    /// 敌方与玩家拿到**同一个数**：同一回合、同一个 `natural`。
    ///
    /// 这条是这次改动的全部理由。它一旦漂了，两个棋手的"Lv4"就不是一个东西。
    #[test]
    fn 自然经验与玩家同一份规则() {
        let c = config();
        let mut e = EnemyPilot::default();
        // 第 1 回合不发经验——但买的那部分照发，这是刻意的：
        // 玩家的"第 1 回合 0"是**自然经验**为 0，不是"这一回合什么都不能做"。
        let first = e.advance(Some(1), &pool(), &c);
        let rate = c.economy.stamina.xp_per_energy.max(1);
        assert_eq!(
            first.xp,
            c.pilot.natural.for_round(1) + c.enemy_ai.energy_per_round * rate
        );
        // 第 4 回合是拍卖回合：自然那部分必须是 3，不是 1+3。
        let mut e = EnemyPilot {
            claimed_round: 3,
            ..Default::default()
        };
        let auction = e.advance(Some(4), &pool(), &c);
        assert_eq!(
            auction.xp,
            c.pilot.natural.auction + c.enemy_ai.energy_per_round * rate
        );
        assert!(
            c.pilot.natural.is_auction(4),
            "第 4 回合必须是拍卖回合，否则这条断言什么也没测"
        );
    }

    /// 重打同一波不发第二遍。
    #[test]
    fn 同一回合只结算一次() {
        let c = config();
        let mut e = EnemyPilot::default();
        let first = e.advance(Some(5), &pool(), &c);
        assert!(first.xp > 0);
        let again = e.advance(Some(5), &pool(), &c);
        assert_eq!(again.xp, 0, "重打不重复发：否则故意输就是刷经验");
        assert!(again.drawn.is_none());
        // 推进过上一次最远点才放行。
        let next = e.advance(Some(6), &pool(), &c);
        assert!(next.xp > 0);
    }

    /// 攒够经验就升级，且等级与玩家那张表同源。
    #[test]
    fn 攒够经验就升级且不越过满级() {
        let c = config();
        let mut e = EnemyPilot::default();
        // 一直结算到满级，全程只走同一个入口。
        for round in 1..=60u8 {
            e.advance(Some(round), &pool(), &c);
        }
        assert_eq!(e.level(), MAX_LEVEL, "60 个回合足够买到满级");
        // 累计经验按等级表算：满级之后多出来的部分被丢弃，
        // 所以这里等于曲线的总和（87），而不是 60 回合发了多少。
        let curve_total: u32 = c.pilot.levels.iter().map(|l| l.xp_to_next).sum();
        assert_eq!(e.xp_total(&c), curve_total);
        assert_eq!(
            curve_total,
            c.pilot.levels.iter().map(|l| l.xp_to_next).sum::<u32>(),
            "曲线自检：这条断言的意义是让上面那句读得懂"
        );
    }

    /// 同名卡抽够次数就觉醒，且觉醒后不再重复计数。
    #[test]
    fn 同名卡凑满就觉醒且只算一次() {
        let c = config();
        let max = c.shop.pools.same_name_max_stacks;
        let mut e = EnemyPilot::default();
        // 只有一张牌的编成：每回合都抽到它，最快路径。
        let one = vec!["za_bing".to_string()];
        let mut merged_at = None;
        for round in 1..=20u8 {
            let r = e.advance(Some(round), &one, &c);
            if r.merged {
                merged_at = Some(round);
                break;
            }
        }
        let round = merged_at.expect("同名卡一直抽，必然凑满一份");
        assert_eq!(
            usize::from(round),
            usize::from(max) + 1,
            "本体 + {max} 次合成：第 {} 回合凑满",
            max + 1
        );
        assert!(e.is_awake("za_bing"));
        assert_eq!(e.merges_of("za_bing", max), max, "合成次数封顶");
        // 再抽同一张也不会第二次觉醒。
        let r = e.advance(Some(round + 1), &one, &c);
        assert!(!r.merged, "已经觉醒的牌不该再报一次合成");
    }

    /// 认准一尊攒到觉醒，而不是雨露均沾。
    ///
    /// 这条钉的是实机抓到的第一个 bug：牌库够大但每回合换一张，
    /// `4` 张同名的门槛在 20 个回合里谁也过不去，于是整局 `合成 0 次`。
    #[test]
    fn 认准一尊攒到觉醒再换下一尊() {
        let c = config();
        let max = c.shop.pools.same_name_max_stacks;
        let mut e = EnemyPilot::default();
        let pool = vec![
            "za_bing".to_string(),
            "bu_bing".to_string(),
            "qi_bing".to_string(),
        ];
        let mut first_merge = None;
        for round in 1..=max + 1 {
            let r = e.advance(Some(round), &pool, &c);
            assert_eq!(
                r.drawn.as_deref(),
                Some("za_bing"),
                "牌库里最靠前的那张要先被攒满，不能每回合换人"
            );
            if r.merged {
                first_merge = Some(round);
            }
        }
        assert_eq!(
            first_merge,
            Some(max + 1),
            "本体 + {max} 张：第 {} 回合凑满",
            max + 1
        );
        // 觉醒之后才换下一尊——否则它永远停在第一张上。
        let r = e.advance(Some(max + 2), &pool, &c);
        assert_eq!(r.drawn.as_deref(), Some("bu_bing"));
    }

    /// 生产牌库必须是**整本敌将册**，而且每一张都有露面机会。
    ///
    /// 实机那个 `合成 0 次` 的根因是牌库太小（本房只有 3 张）。这条从
    /// 另一个方向钉住它：牌库要远大于一个房的编成，且不能含"不属于任何房"
    /// 的预备役——攒到觉醒却永远不上场，和没攒是一样的。
    #[test]
    fn 牌库是整本敌将册而不是本房编成() {
        let c = config();
        let pool = bestiary(&c);
        let room1 = c.enemy_cards.roster(1).expect("房 1 有编成");
        assert!(
            pool.len() >= room1.len() * 5,
            "牌库 {} 张，房 1 编成 {} 张：差得不够多，攒不满四张同名",
            pool.len(),
            room1.len()
        );
        let used: std::collections::BTreeSet<&str> = c
            .enemy_cards
            .rooms
            .iter()
            .flat_map(|r| r.cards.iter().map(String::as_str))
            .collect();
        for id in &pool {
            assert!(
                used.contains(id.as_str()),
                "「{id}」不属于任何房：攒到觉醒也永远不露面"
            );
            let card = c.enemy_cards.card(id).expect("牌库里的 id 必须存在");
            assert!(!card.reserve, "预备役不该进牌库");
        }
        // 排在最前的那张必须是"被最多房复用"的：牌库顺序就是它先认准谁，
        // 认准一个只出现一次的具名将，合成在画面上就永远看不到。
        let uses = |id: &str| {
            c.enemy_cards
                .rooms
                .iter()
                .filter(|r| r.cards.iter().any(|x| x == id))
                .count()
        };
        let first = uses(pool.first().expect("牌库不该是空的"));
        let most = pool.iter().map(|id| uses(id)).max().unwrap_or(0);
        assert_eq!(first, most, "牌库首位的复用房数应当是最高的");
        assert!(
            most >= 2,
            "至少要有一张牌被两个以上的房复用，否则合成看不见"
        );
    }

    /// 合成不只是账本上的一个数：它必须真的长到战场上的那一尊身上。
    #[test]
    fn 合成真的长到敌方单位身上() {
        let c = config();
        let data = GameData::load().expect("测试要能读到 config 目录");
        let max = c.shop.pools.same_name_max_stacks;
        let mut e = EnemyPilot::default();
        let one = vec!["za_bing".to_string()];
        for round in 1..=max + 1 {
            e.advance(Some(round), &one, &c);
        }
        assert!(
            e.is_awake("za_bing"),
            "先证明账本已经觉醒，否则下面什么也没测"
        );

        let mut u = crate::enemy_ai::test_unit("杂兵");
        u.card_id = "za_bing".to_string();
        let (atk, lv) = (u.stats.atk, u.level);
        let grown = crate::enemy_ai::apply_growth(std::slice::from_mut(&mut u), &data, &e);

        assert!(!grown.is_empty(), "成长摘要不能是空的：日志要靠它读出来");
        assert_eq!(u.merges, max, "合成次数要落到单位上");
        assert!(u.awake_from_merge, "觉醒要落到单位上");
        assert!(u.level > lv, "等级要真的涨：只改账本不改卡面等于没发生");
        assert!(
            u.stats.atk > atk,
            "属性要跟着涨（等级倍率 + 觉醒乘区），否则面板写着觉醒、打起来是裸的"
        );

        // 没抽到过的那张牌不能凭空长。
        let mut other = crate::enemy_ai::test_unit("弓手");
        other.card_id = "gong_jian_shou".to_string();
        let (atk2, lv2) = (other.stats.atk, other.level);
        let none = crate::enemy_ai::apply_growth(std::slice::from_mut(&mut other), &data, &e);
        assert!(none.is_empty());
        assert_eq!((other.stats.atk, other.level), (atk2, lv2));
    }

    /// 换一局的账本是干净的。
    #[test]
    fn 重置之后回到一级() {
        let c = config();
        let mut e = EnemyPilot::default();
        for round in 1..=10u8 {
            e.advance(Some(round), &pool(), &c);
        }
        assert!(e.level() > 1);
        e.reset();
        assert_eq!(e.level(), 1);
        assert_eq!(e.xp_total(&c), 0);
        assert!(!e.is_awake("za_bing"));
        // 重开之后同一个回合号必须能再发一次（`claimed_round` 也归零）。
        assert!(e.advance(Some(1), &pool(), &c).xp > 0);
    }
}
