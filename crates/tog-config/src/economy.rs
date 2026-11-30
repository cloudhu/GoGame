//! `config/economy.ron`：三货币投放与回收。

use serde::Deserialize;

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct EconomyFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 货币定义。
    pub currencies: Vec<CurrencyCfg>,
    /// 香火。
    pub faith: FaithCfg,
    /// 淬炼石。
    pub forge_stone: ForgeStoneCfg,
    /// 神格。
    pub essence: EssenceCfg,
    /// 商店规则。
    pub shop: ShopCfg,
    /// 整备点。
    pub prep_point: PrepPointCfg,
    /// 体力。
    pub stamina: StaminaCfg,
}

/// 一种货币。
#[derive(Debug, Clone, Deserialize)]
pub struct CurrencyCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 作用域。
    pub scope: CurrencyScopeCfg,
    /// 唯一用途。
    pub sole_use: String,
    /// 单局结束是否重置。
    pub reset_on_run_end: bool,
    /// 是否允许交叉购买。
    pub cross_purchase_allowed: bool,
}

/// 货币作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum CurrencyScopeCfg {
    /// 局内。
    InRun,
    /// 跨局。
    Meta,
}

/// 香火。
#[derive(Debug, Clone, Deserialize)]
pub struct FaithCfg {
    /// 波次公式。
    pub wave_formula: WaveFormulaCfg,
    /// 单波总量区间。
    pub wave_total_range: Vec<u32>,
    /// 房间奖励。
    pub room_rewards: FaithRoomRewardsCfg,
    /// 单局总量。
    pub run_total: u32,
    /// 回收方式。
    pub sink: FaithSinkCfg,
}

/// 波次公式：`base + per_wave × (k-1)`。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct WaveFormulaCfg {
    /// 基础值。
    pub base: u32,
    /// 每波增量。
    pub per_wave: u32,
}

/// 香火房间奖励。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct FaithRoomRewardsCfg {
    /// 普通战斗房。
    pub battle: u32,
    /// 精英房。
    pub elite: u32,
    /// BOSS 房。
    pub boss: u32,
}

/// 香火回收。
#[derive(Debug, Clone, Deserialize)]
pub struct FaithSinkCfg {
    /// 升级说明。
    pub level_up: String,
    /// 溢出转淬炼石汇率。
    pub overflow_to_forge: u32,
}

/// 淬炼石。
#[derive(Debug, Clone, Deserialize)]
pub struct ForgeStoneCfg {
    /// 房间奖励。
    pub room_rewards: ForgeRoomRewardsCfg,
    /// 单局总量。
    pub run_total: u32,
    /// 回收方式。
    pub sink: ForgeSinkCfg,
}

/// 淬炼石房间奖励。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ForgeRoomRewardsCfg {
    /// 精英房。
    pub elite: u32,
    /// BOSS 房。
    pub boss: u32,
    /// 事件房选项。
    pub event_option: u32,
}

/// 淬炼石回收。
#[derive(Debug, Clone, Deserialize)]
pub struct ForgeSinkCfg {
    /// T1→T2 … T4→T5 的消耗（长度必须为 4）。
    pub tier_up: Vec<u32>,
}

/// 神格。
#[derive(Debug, Clone, Deserialize)]
pub struct EssenceCfg {
    /// 每房间。
    pub per_room: u32,
    /// 每精英。
    pub per_elite: u32,
    /// 每 BOSS。
    pub per_boss: u32,
    /// 通关奖励。
    pub clear_bonus: u32,
    /// 结算倍率。
    pub modifiers: EssenceModifiersCfg,
}

/// 神格结算倍率。
#[derive(Debug, Clone, Deserialize)]
pub struct EssenceModifiersCfg {
    /// 献祭房当次结算倍率。
    pub altar_room: f32,
    /// 各劫数的神格倍率（长度必须为 6）。
    pub ascension: Vec<f32>,
    /// 首次通关奖励。
    pub first_clear_per_ascension: u32,
}

/// 商店。
#[derive(Debug, Clone, Deserialize)]
pub struct ShopCfg {
    /// 候选数量。
    pub candidates: u8,
    /// 是否不花香火。
    pub does_not_cost_faith: bool,
    /// 同次刷新是否禁止重复词条。
    pub no_duplicate_tag_id: bool,
}

/// 整备点。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PrepPointCfg {
    /// 每回合点数。
    pub per_turn: u8,
    /// 是否累积。
    pub accumulates: bool,
}

/// 体力：回合内的行动资源。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct StaminaCfg {
    /// 起手值。
    pub start: u32,
    /// 上限。
    pub max: u32,
    /// 每回合恢复。
    pub per_turn: u32,
    /// 买一张卡的费用。
    pub card_cost: u32,
    /// 刷新一次商店的费用。
    pub reroll_cost: u32,
    /// 卡牌栏格数。
    pub hand_slots: u8,
}
