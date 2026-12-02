//! `config/rooms.ron`：房间类型、15 房推进图、整备阶段、神火、棋盘尺寸、劫数。

use serde::Deserialize;

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct RoomsFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 六类房间。
    pub room_types: Vec<RoomTypeCfg>,
    /// 三幕推进图。
    pub acts: Vec<ActCfg>,
    /// 不重复规则。
    pub uniqueness: UniquenessCfg,
    /// 整备阶段规则。
    pub prep: PrepCfg,
    /// 神火规则。
    pub flame: FlameCfg,
    /// 图腾格规则。
    pub totem: TotemCfg,
    /// 九宫阵位。
    pub board: BoardCfg,
    /// 时间预算。
    pub time_budget: TimeBudgetCfg,
    /// 劫数阶梯。
    pub ascension: Vec<AscensionCfg>,
}

/// 一类房间。
#[derive(Debug, Clone, Deserialize)]
pub struct RoomTypeCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 波数，0 表示非战斗房。
    pub waves: u8,
    /// 决策类型，`None` 表示无决策。
    pub decision_type: Option<DecisionCfg>,
    /// 奖励。
    pub reward: RewardCfg,
    /// 选择理由。
    pub why_choose: String,
    /// 错过的代价。
    pub miss_out: String,
}

/// 房间决策类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum DecisionCfg {
    /// 风险定价（精英房的"加价打"）。
    RiskPricing,
    /// 叙事选择（事件房）。
    Narrative,
    /// 经济选择（商店）。
    Economy,
    /// 献祭定价。
    SacrificePricing,
    /// 稀有抽取（神谕房）。
    RarePick,
}

/// 房间奖励。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct RewardCfg {
    /// 香火。
    pub faith: u32,
    /// 淬炼石。
    pub forge_stones: u32,
    /// 神格倍率。
    pub essence_mult: f32,
}

/// 一幕的推进图。
#[derive(Debug, Clone, Deserialize)]
pub struct ActCfg {
    /// 幕号。
    pub act: u8,
    /// 该幕基础战力。
    pub base_power: u32,
    /// 五个位次。
    pub slots: Vec<SlotCfg>,
}

/// 幕内一个位次：要么固定房型，要么是二选一的"门"。
#[derive(Debug, Clone, Deserialize)]
pub struct SlotCfg {
    /// 位次 1..=5。
    pub slot: u8,
    /// 固定房型（门位次留空）。
    #[serde(default)]
    pub fixed: String,
    /// 门候选（固定位次为空）。
    #[serde(default)]
    pub gate: Vec<String>,
}

/// 位次类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotKind<'a> {
    /// 固定房型。
    Fixed(&'a str),
    /// 二选一的门。
    Gate(&'a [String]),
}

impl SlotCfg {
    /// 判定位次类型。两者都填或都空属于配置错误，返回 `None`。
    #[must_use]
    pub fn kind(&self) -> Option<SlotKind<'_>> {
        match (self.fixed.is_empty(), self.gate.is_empty()) {
            (false, true) => Some(SlotKind::Fixed(&self.fixed)),
            (true, false) => Some(SlotKind::Gate(&self.gate)),
            _ => None,
        }
    }
}

/// 不重复规则。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct UniquenessCfg {
    /// 同幕内同类房间是否允许重复。
    pub same_type_within_act: bool,
    /// 献祭房单局上限。
    pub altar_max_per_run: u8,
    /// 神谕房单局上限。
    pub oracle_max_per_run: u8,
    /// 神谕房固定位次。
    pub oracle_fixed_slot: SlotRefCfg,
}

/// 幕内位次引用。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct SlotRefCfg {
    /// 幕号。
    pub act: u8,
    /// 位次。
    pub slot: u8,
}

/// 整备阶段规则。
///
/// **价格不在这里。** 局内唯一的动作面额是体力，单价统一定义在
/// `economy.ron` 的 `stamina` 段；本结构只描述"能做什么"与"多长时间"。
/// 原来的 `points_per_turn` / `does_not_accumulate` 随整备点一并废止
/// （见 `docs/00` 裁决 B′）。`actions[].cost` 就是体力价，契约测试
/// `整备动作单价与体力段一致` 会把它和 `economy.stamina` 绑死。
#[derive(Debug, Clone, Deserialize)]
pub struct PrepCfg {
    /// 决策超时秒数。
    pub timeout_seconds: u32,
    /// 可执行动作。
    pub actions: Vec<PrepActionCfg>,
    /// 每次遭遇的神力次数。
    pub divine_uses_per_encounter: u8,
}

/// 一个整备动作。
#[derive(Debug, Clone, Deserialize)]
pub struct PrepActionCfg {
    /// id。
    pub id: String,
    /// 体力消耗。
    pub cost: u8,
    /// 说明。
    pub note: String,
}

/// 神火规则。
#[derive(Debug, Clone, Deserialize)]
pub struct FlameCfg {
    /// 初始神火。
    pub initial: u8,
    /// 每次失败消耗。
    pub cost_per_encounter_loss: u8,
    /// 归零时的结果。
    pub on_zero: RunEndCfg,
    /// 重打是否保留等级。
    pub retry_keeps_levels: bool,
    /// 重打是否保留装备。
    pub retry_keeps_gear: bool,
}

/// 神火归零结果。目前只有"结束本局"。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum RunEndCfg {
    /// 结束本局。
    RunEnd,
}

/// 图腾格规则。
#[derive(Debug, Clone, Deserialize)]
pub struct TotemCfg {
    /// 每房数量。
    pub count_per_room: u8,
    /// 重roll 是否避开同位置。
    pub reroll_avoid_same_position: bool,
    /// 抽取来源（`owned` = 已拥有神系）。
    pub pantheon_pool: String,
    /// 同神系加成。
    pub same_pantheon_bonus: f32,
    /// 异神系是否有惩罚。
    pub no_penalty_on_mismatch: bool,
}

/// 战场几何。
///
/// # 为什么这里**没有**"最大上阵数"这个字段
///
/// 曾经有：`max_deployed: 6`。它被当成"设计允不允许上 7 个人"来用，
/// 于是任何一个 `+人口` 的天赋都会被 `capacity = min(deploy_cap, max_deployed)`
/// 静默吞掉，而且 `min()` 不报错、不留痕。
///
/// 上阵上限不是一个设计常数：天赋、棋手技能、铭文、效果牌都能改它
/// （`docs/19 §12`）。棋盘能回答的只有一件事——**有没有格子**。
/// 所以这里只留几何，容量由 [`BoardCfg::geometric_capacity`] 推出来。
#[derive(Debug, Clone, Deserialize)]
pub struct BoardCfg {
    /// 行数（含双方半场，河界不占行）。
    pub rows: u8,
    /// 列数。
    pub cols: u8,
    /// 前/中/后排承伤权重（长度必须为 3）。
    pub row_hit_weight: Vec<f32>,
}

impl BoardCfg {
    /// 单边可站的格子数——容量的**硬上界**。
    ///
    /// 取 `(rows / 2) * cols`，与游戏层 `BoardShape::rows_per_side` 同一口径
    /// （奇数行向下取整，多出来的一行算远端）。
    ///
    /// 它回答的是"物理上放不放得下"，不是"设计上该不该放到这么多"。
    /// 后者由基础阶梯与修正项的配平负责（`docs/19 §12.5`）。
    #[must_use]
    pub fn geometric_capacity(&self) -> u8 {
        let per_side = (self.rows / 2).max(1);
        per_side.saturating_mul(self.cols)
    }
}

/// 时间预算（CI 断言用）。
#[derive(Debug, Clone, Deserialize)]
pub struct TimeBudgetCfg {
    /// 单波目标秒数。
    pub wave_seconds: u32,
    /// 单波硬上限。
    pub wave_hard_cap: u32,
    /// 整备秒数。
    pub prep_seconds: u32,
    /// 房间交互秒数。
    pub room_interaction_seconds: u32,
    /// 门选择秒数。
    pub gate_seconds: u32,
    /// 单局目标分钟区间。
    pub run_total_target: Vec<u32>,
    /// 总波数区间。
    pub waves_total_range: Vec<u32>,
}

/// 一档劫数。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct AscensionCfg {
    /// 劫数等级。
    pub level: u8,
    /// 敌人倍率。
    pub enemy_mult: f32,
    /// 附加规则。
    pub rule: Option<AscensionRuleCfg>,
    /// 神格倍率。
    pub essence_mult: f32,
}

/// 劫数附加规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum AscensionRuleCfg {
    /// 精英多一波。
    EliteExtraWave,
    /// 无献祭房。
    NoAltarRoom,
    /// 每回合体力恢复 -1。
    ///
    /// 原为「整备点减半」。整备点已在 v2 删除（见 `economy.ron` 头注释），
    /// 惩罚对象改为局内唯一的动作面额。强度对齐：体力 +3 减半取整即 +2，
    /// 所以 -1 与原来的 -50% 等效，不必重调劫数。
    StaminaPerTurnMinus1,
    /// 神火 -1。
    FlameMinus1,
    /// 全员从 1 级开始。
    AllGodsStartAtLevel1,
}
