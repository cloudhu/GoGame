//! 当前这一局是什么：资源形状 + 几个只读问题。
//!
//! # 哪些字段不该放进 `Run`
//!
//! `Run` 是规则层的进度（波次、香火、火、血）。放进 `Session` 的字段都是
//! **表现层的补偿或缓存**：`rallied`（背水是补偿不是规则）、`round_no`
//! （开战那一刻记死，避免会话被删后算错）、`xp_round`（经验闸门）。
//! 每往 `Run` 里加一个只影响 UI 的字段，就多一个"必须在单测里被证明
//! 改了会怎样"的负担。

use bevy::prelude::*;
use tog_config::run::RunPlan;
use tog_core::run::WaveSpec;
use tog_core::{Run, rules::Rules};

use super::preview::counter_label;
use super::resonance::resonance_label;
use super::{EnemyPreview, Verdict, team_pv};
use crate::board::Roster;
use tog_config::Config;

/// 当前这一局。
#[derive(Resource)]
pub struct Session {
    /// 规则层的一局进度。
    pub run: Run,
    /// 装配好的波次序列。保留它是因为重开一局要重新建 `Run`，
    /// 而重建只该复用同一份序列——重新装配会让"重开"变成"换一局"。
    ///
    /// # 2026-12-07 之后它不再是"实况"
    ///
    /// 地图上线后一局的形状由玩家选出来（`crate::route`），`plan` 退化成
    /// **默认路线**的整局序列：重启一局不重新装配，量具拿它做基线。
    /// 任何"这一局走到哪、装了几波"的问题都读 `run`，不读它。
    pub plan: RunPlan,
    /// 商店阶位每阶给的个人等级（`shop.ron` 的 `pools.rank_levels`）。
    pub rank_levels: u16,
    /// 同名卡每次转化给的等级（`shop.ron` 的 `pools.same_name_levels`）。
    pub merge_levels: u16,
    /// 同名卡本局最多叠几次（`pools.same_name_max_stacks`）。叠满即觉醒。
    pub merge_max: u8,
    /// 觉醒后的面板乘区（`pools.awake_pv_mult`）。
    pub awake_mult: f32,
    /// 累计几次合成换一张锦囊（`pools.pact_need`）。
    pub pact_need: u8,
    /// 本局是否已经用过"背水"（首次失败补满体力）。
    ///
    /// 存在 `Session` 而不是 `Run`：这是**表现层的补偿**，不是推进规则。
    /// 放进 `Run` 会让规则层多一个只影响 UI 的字段，而规则层的每个字段
    /// 都得在单测里被证明"改了会怎样"。
    pub rallied: bool,
    /// 刚打完的那一波推进到的**回合号**（1 起）。`None` = 还没打过 / 正在重打。
    ///
    /// # 为什么要存一份，而不是到用的时候再算
    ///
    /// 发自然经验的地方在 `OnExit(Reward)`，那时战斗会话（`BattleSession`）
    /// 已经被 `cleanup_battle` 删掉了，而 `Run::wave_no()` 在"房已清空、
    /// 下一房还没装进来"的那一刻会**钳在最后一波**上（`min(len)`）——
    /// 于是过地图的那一回合会静默丢掉一次经验，而症状只是"等级比表慢"。
    ///
    /// 所以回合号在**结算那一刻**（战斗会话还在、游标刚推进）记下来，
    /// 存在这里。这是"开战那一刻记死"那条原则的延续：真源取一次，
    /// 之后所有消费者读同一个数。
    pub round_no: Option<u8>,
    /// 已经发过自然经验的**最高回合号**（0 = 还没发过）。
    ///
    /// # 为什么需要它
    ///
    /// 输一波会退回本房第一波重打（`Run::settle_loss`）。重打那一场本身不发经验
    /// （`RoundOpen::Retry`），但**重打赢了之后**会照常结算下一回合——
    /// 于是"输 → 重打 → 再赢"可以让同一回合的经验发两次。
    ///
    /// 这跟"故意输换体力"是同一类漏洞：输的代价（神火、血）有限，
    /// 而收益是白拿经验。加一道"回合号只增不减"的闸之后，
    /// 重打期间经验不再增长，推进过上一次的最远点才恢复。
    pub xp_round: u8,
    /// 倒转链在本局累积的等级。
    ///
    /// # 为什么它必须是**存储量**
    ///
    /// 等级本身是派生量（`faith + own`），每次结算重算。倒转的收益不能进
    /// 那两条线里的任何一条：香火是打出来的、同名卡是买出来的，而倒转是
    /// **阵容凑齐后白送的**。塞进 `faith` 会让"香火"这个词失去意义，
    /// 塞进 `own` 会让"阶位 + 合成"的账对不上。
    ///
    /// 所以它是第三条线：`level = faith + own + reversal`。
    /// 与 `merges` 同源的理由——它是**跨回合累积**的，不是这一帧算出来的。
    pub reversal_levels: u16,
    /// 已经结算过倒转的波次号。
    ///
    /// # 为什么需要它
    ///
    /// 倒转挂在 `OnExit(Ready)`（开战前一刻）。输一波会退回本房重打，
    /// 而"回整备 → 再点开战"同样会离开 `Ready`——没有这道闸，
    /// 输一次就白涨一次级，而症状只是"某些局升级特别快"。
    ///
    /// 与 `xp_round` 是同一条思路，但键不同：经验按**回合**发（重打不发），
    /// 倒转按**波次**算（同一波只算一次）。用回合号会让"过了地图那一回合"
    /// 静默丢掉一次结算，那是 `round_no` 那段注释里已经踩过的坑。
    pub reversal_done: Option<usize>,
}

impl Session {
    /// 打出同名卡时需要的几个数。
    #[must_use]
    pub fn deploy_ctx(&self) -> crate::deploy::DeployCtx {
        crate::deploy::DeployCtx {
            faith_bonus: self.run.level(),
            rank_levels: self.rank_levels,
            merge_levels: self.merge_levels,
            merge_max: self.merge_max,
            awake_mult: self.awake_mult,
            pact_need: self.pact_need,
        }
    }

    /// 当前该打的那一波。已结束时为 `None`。
    #[must_use]
    pub fn wave(&self) -> Option<&WaveSpec> {
        self.run.current()
    }

    /// 认领这一回合的自然经验：只有**推进过上一次最远点**才发。
    ///
    /// # 为什么不是"有回合号就发"
    ///
    /// 输一波会退回本房第一波重打。重打那一场本身不发（`RoundOpen::Retry`），
    /// 但重打赢了之后会照常结算下一回合——于是"输 → 重打 → 再赢"能把同一回合的
    /// 经验领两次。这跟"故意输换体力"是同一类漏洞：代价有限，收益白拿。
    ///
    /// 抽成方法而不是写在系统里，是因为它是**规则**，而系统里那一份没法单测
    /// （`grant_stamina` 要整套 Bevy 资源）。规则错在这里的症状是"某些局升级特别快"，
    /// 归因不到任何一处。
    pub fn claim_round(&mut self) -> Option<u8> {
        let round = self.round_no.filter(|&r| r > self.xp_round)?;
        self.xp_round = round;
        Some(round)
    }

    /// 认领这一波的倒转结算权。**同一波只认领一次**。
    ///
    /// # 为什么抽成方法而不是写在系统里
    ///
    /// 与 [`Self::claim_round`] 同一条理由：它是**规则**，而系统里那一份
    /// 没法单测（`resolve_reversal` 要整套 Bevy 资源）。规则错在这里的症状是
    /// "输一次白涨一次级"，归因不到任何一处——它只会表现为"某些局升级特别快"。
    ///
    /// # 为什么键是波次号而不是回合号
    ///
    /// 经验按**回合**发（重打不发），倒转按**波次**算。用回合号会让
    /// "过了地图那一回合"静默丢掉一次结算——那是 `round_no` 那段注释里
    /// 已经踩过的坑（`Run::wave_no()` 在房已清空时会钳在最后一波上）。
    pub fn claim_reversal(&mut self) -> bool {
        let wave = self.run.wave_no();
        if self.reversal_done == Some(wave) {
            return false;
        }
        self.reversal_done = Some(wave);
        true
    }

    /// 整备阶段能看到的"下一波敌情"。
    ///
    /// 已结束或没有下一波时返回 `None`。
    #[must_use]
    pub fn enemy_preview(
        &self,
        roster: &Roster,
        rules: &Rules,
        config: &Config,
    ) -> Option<EnemyPreview> {
        let wave = self.wave()?;
        // 与 `begin_battle` 同源：重打时这里显示的是折后的敌人。
        let enemy = self.run.enemy_pv().unwrap_or(wave.enemy_pv) as f32;
        let mine = team_pv(roster, rules, config);
        // 敌方五行与 `begin_battle` 同一个来源（`enemies.ron` 按房打标签）。
        // 面板与实战各查一次是安全的：它们是同一次纯函数查询，
        // 不像"面板按公式算、实战按另一条公式算"那样会分叉。
        let enemy_element = config.enemies.room_element(wave.room);
        Some(EnemyPreview {
            enemy_pv: enemy,
            team_pv: mine,
            verdict: Verdict::of(mine, enemy),
            resonance: resonance_label(roster, config),
            element: enemy_element,
            counter: counter_label(roster, enemy_element, config, rules),
        })
    }
}

/// 用**默认路线**的整局序列建一个新的 `Run`。只给夹具用。
///
/// 产线不再走这里：一局的形状由玩家在地图上选出来（`crate::route::blank_run`），
/// 整局一次装完等于"路线在开跑那一刻就定死了"——而那正是地图要修的那件事。
/// 夹具还需要它：拿它当基线，才能钉住"逐位装配与整局装配一致"。
#[cfg(test)]
pub fn build_run(plan: &RunPlan, rules: &Rules) -> Run {
    Run::new(plan.waves.clone(), rules.xp, &rules.level, plan.start_faith)
        .unwrap_or_else(|e| panic!("建局失败：{e}"))
        .with_flame(plan.flame)
        // 上限单独设：`with_flame` 会把上限也设成起手值，
        // 而"神火能靠薪火涨上去"正是这一轮加的东西。
        .with_flame_cap(plan.flame_cap)
}
