//! `config/enemies.ron`：敌人强度曲线、单位构成、三幕词条、BOSS。

use serde::Deserialize;
use std::collections::HashMap;

use crate::factions::ElementCfg;

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct EnemiesFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 曲线参数。
    pub curve: CurveCfg,
    /// 逐房预计算表。
    pub rooms: Vec<RoomEnemyCfg>,
    /// 单位构成。
    pub composition: Vec<CompositionCfg>,
    /// 三幕敌人词条。
    pub act_modifiers: Vec<ActModifierCfg>,
    /// BOSS 表。
    pub bosses: Vec<BossCfg>,
    /// 超时判定。
    pub timeout: TimeoutCfg,
}

impl EnemiesFile {
    /// 某房敌人的五行。未知房号或非战斗位返回 `None`。
    ///
    /// **为什么五行挂在房上而不是挂在"敌人"上**：敌人不是个体，是
    /// `composition` 按 `layout` 摊出来的一坨数值（`enemies.ron` 里没有"这只敌人"这个东西）。
    /// 给一坨数值编造性格是虚构；给一个**房间**打标签则是策划本来就在做的事——
    /// "这一关的敌人属木"读起来是在说关卡设计，不是在说某个不存在的敌兵。
    ///
    /// 副作用是顺带的收益：重打同一房，敌人五行不变，玩家的相克优势也不会因为
    /// 重开一局而随机翻转——相克是**可规划的**，不是抽奖。
    #[must_use]
    pub fn room_element(&self, room: u8) -> Option<tog_core::Element> {
        self.rooms
            .iter()
            .find(|r| r.room == room)
            .and_then(|r| r.element)
            .map(ElementCfg::to_element)
    }
}

/// 曲线参数。
#[derive(Debug, Clone, Deserialize)]
pub struct CurveCfg {
    /// 幕内每个位次的增长倍率。
    pub growth: f64,
    /// 玩家需求余量。
    pub player_headroom: f64,
    /// 房间类型系数。
    pub type_coeff: HashMap<String, f64>,
}

/// 逐房敌人战力。
#[derive(Debug, Clone, Deserialize)]
pub struct RoomEnemyCfg {
    /// 房间号 1..=15。
    pub room: u8,
    /// 幕号。
    pub act: u8,
    /// 幕内位次。
    pub slot: u8,
    /// 房间类型（`battle` / `elite` / `boss` / `none`）。
    #[serde(rename = "type")]
    pub kind: String,
    /// 基础战力。
    pub base: u32,
    /// 类型系数。
    pub coeff: f64,
    /// 该房总战力。
    pub pv: u32,
    /// 玩家过关所需战力。
    pub need: u32,
    /// 该房敌人的五行。
    ///
    /// 非战斗位（`type: "none"`，歇脚/商店）没有敌人，因此必须是 `None`。
    /// 这不是可选美化：`element_mult` 对 `None` 恒返回 1.0，
    /// 若给歇脚位也随手填一行，就等于宣称"这儿有一场相克战斗"，而那儿什么都没有。
    pub element: Option<ElementCfg>,
}

/// 波内单位构成。
#[derive(Debug, Clone, Deserialize)]
pub struct CompositionCfg {
    /// 房间类型。
    #[serde(rename = "type")]
    pub kind: String,
    /// 幕号。
    pub act: u8,
    /// 单位数。
    pub units: u8,
    /// 战力分布。
    pub layout: LayoutCfg,
}

/// 战力分布方式。
#[derive(Debug, Clone, Copy, Deserialize)]
pub enum LayoutCfg {
    /// 均分。
    Even,
    /// 1 主 + 2 卫。
    EliteLed {
        /// 主单位占比。
        pct_main: f64,
        /// 卫兵占比。
        pct_escort: f64,
    },
    /// 1 BOSS + 护卫。
    BossLed {
        /// BOSS 占比。
        pct_boss: f64,
        /// 护卫占比。
        pct_guard: f64,
    },
}

/// 幕内敌人词条。
#[derive(Debug, Clone, Deserialize)]
pub struct ActModifierCfg {
    /// 幕号。
    pub act: u8,
    /// 名称。
    pub name: String,
    /// 行为特征。
    pub traits: Vec<EnemyTraitCfg>,
    /// 设计意图。
    pub desc: String,
}

/// 敌人行为特征（不改数值，只改行为）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum EnemyTraitCfg {
    /// 低血。
    LowHp,
    /// 无治疗。
    NoHeal,
    /// 带治疗。
    Healer,
    /// 开场护盾。
    ShieldOnSpawn,
    /// 反弹伤害。
    Reflect,
    /// 复活一次。
    ReviveOnce,
    /// 群伤。
    AoE,
}

/// BOSS 定义。
#[derive(Debug, Clone, Deserialize)]
pub struct BossCfg {
    /// 所在房间。
    pub room: u8,
    /// 名称。
    pub name: String,
    /// 战力。
    pub pv: u32,
    /// 机制。
    pub mechanic: String,
    /// 反制手段。
    pub counter: String,
    /// 教学目标。
    pub teaches: String,
}

/// 超时判定。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct TimeoutCfg {
    /// 超时秒数。
    pub seconds: f32,
    /// 判定方式。
    pub resolution: TimeoutResolutionCfg,
    /// 比例相同时的结果。
    pub tie_result: TimeoutOutcomeCfg,
    /// 双方全灭时的结果。
    pub both_dead_result: TimeoutOutcomeCfg,
}

/// 超时判定方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TimeoutResolutionCfg {
    /// 比较剩余生命百分比。
    CompareHpPercent,
}

/// 超时结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TimeoutOutcomeCfg {
    /// 判负。
    Lose,
    /// 判胜。
    Win,
}
