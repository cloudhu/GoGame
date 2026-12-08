//! `config/enemy_ai.ron`：敌方棋手的等级收益与应对策略。
//!
//! # 等级从哪来（2026-12-08 改）
//!
//! **不再由本文件的波次表决定。** 敌方棋手和玩家走同一套经验系统：
//! `pilot.ron` 的六级曲线、`natural` 的回合发放规则、`economy.ron` 的
//! 体力换经验汇率，一条都不另写。它每回合也发自然经验，也按
//! `energy_per_round` 买经验——只是那笔体力不进玩家的钱包。
//!
//! 所以这个文件里**没有 `min_wave`** 了。同一件事有两个答案（攒了多少经验 /
//! 波次表说几级）时，界面写着一个、发牌按另一个，而没有任何东西会报错。
//!
//! # 这个文件还剩什么
//!
//! 只剩"这一级值多少强度"：`power_pct` 与三类牌槽。那是**配平**，
//! 与玩家那份"升级买到什么"（人口、阶位、天赋）本来就该分开调——
//! 把两种语义塞进 `pilot.ron`，改玩家曲线时会连带改 AI，而两者要调的
//! 方向通常相反。
//!
//! # 硬边界
//!
//! `AiCardKind` 只有装备 / 天赋 / 锦囊。玩家英雄牌**不进敌方目录**，
//! 因为那会让"敌方也用关胜"变成可能——一旦发生，胜负就不再是阵容问题，
//! 而是"对面凭什么有我的牌"。

use serde::Deserialize;

/// 敌方棋手的一级：**这一级值多少强度**。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct AiLevelCfg {
    /// 1..=6。
    pub level: u8,
    /// 相对本波基准 PV 的加成百分点。
    pub power_pct: i16,
    /// 这一级能拿几张装备牌。
    pub gear_slots: usize,
    /// 这一级能拿几张天赋牌。
    pub talent_slots: usize,
    /// 这一级能打几张锦囊牌。
    pub trick_slots: usize,
}

/// 玩家画像（与规则层的 `AiSituation` 一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum AiSituationCfg {
    Even,
    FrontHeavy,
    BackHeavy,
    MagicHeavy,
    Spread,
}

impl AiSituationCfg {
    /// 全部画像。校验用它保证五种都有权重，不靠数手写几条。
    pub const ALL: [Self; 5] = [
        Self::Even,
        Self::FrontHeavy,
        Self::BackHeavy,
        Self::MagicHeavy,
        Self::Spread,
    ];

    /// 转成规则层枚举。映射集中在这里，免得每个调用点各写一遍 match。
    #[must_use]
    pub fn to_core(self) -> tog_core::AiSituation {
        match self {
            Self::Even => tog_core::AiSituation::Even,
            Self::FrontHeavy => tog_core::AiSituation::FrontHeavy,
            Self::BackHeavy => tog_core::AiSituation::BackHeavy,
            Self::MagicHeavy => tog_core::AiSituation::MagicHeavy,
            Self::Spread => tog_core::AiSituation::Spread,
        }
    }
}

/// 一条"局面 → 三型权重"的规则。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct AiTacticCfg {
    pub situation: AiSituationCfg,
    pub offense: i16,
    pub defense: i16,
    pub tempo: i16,
}

impl AiTacticCfg {
    /// 转成规则层规则。
    #[must_use]
    pub fn to_core(self) -> tog_core::AiTactic {
        tog_core::AiTactic {
            situation: self.situation.to_core(),
            weights: tog_core::AiWeights {
                offense: self.offense,
                defense: self.defense,
                tempo: self.tempo,
            },
        }
    }
}

/// 锦囊牌的兑现参数。
///
/// 只有三种锦囊有落点（其余效果牌涉及玩家站位、手牌或商店，
/// 对敌方无从谈起），所以这里写的是**数值**，不是牌名——
/// 牌名到 `shop.ron` 的 `effects` 里查，删了牌会在加载期报错。
#[derive(Debug, Clone, Deserialize)]
pub struct AiTrickCfg {
    /// 「借势」：全队属性加成百分点。
    pub party_buff_pct: i16,
    /// 「传法」：全队加几级。
    pub grade_levels: u16,
    /// 「通感」：给首领补的词条 id（引用 `factions.ron` 的 tags）。
    pub extra_tags: Vec<String>,
}

/// 敌方 AI 总表。
#[derive(Debug, Clone, Deserialize)]
pub struct EnemyAiFile {
    pub schema_version: u32,
    /// 敌方棋手每回合花在**买经验**上的体力。
    ///
    /// 它不是玩家的钱，但汇率是同一个（`economy.ron` 的 `xp_per_energy`）：
    /// 敌方棋手"也在买等级"这件事必须和玩家用同一杆秤，
    /// 否则两边同样写着 Lv4、实际强度却不同源。
    ///
    /// 3 是这么来的：玩家每回合 6 点体力，一半拿来买等级是 3 点；
    /// 配合 `natural` 的 1（拍卖回合 3），敌方大约每 4 点经验/回合，
    /// 87 点满级正好落在第 21 波前后——与旧波次表（Lv6 @ 波 21）几乎重合。
    pub energy_per_round: u32,
    pub levels: Vec<AiLevelCfg>,
    pub tactics: Vec<AiTacticCfg>,
    pub tricks: AiTrickCfg,
}

impl EnemyAiFile {
    /// 转成规则层等级表。
    #[must_use]
    pub fn levels(&self) -> Vec<tog_core::AiLevel> {
        self.levels
            .iter()
            .map(|l| tog_core::AiLevel {
                level: l.level,
                power_pct: l.power_pct,
                gear_slots: l.gear_slots,
                talent_slots: l.talent_slots,
                trick_slots: l.trick_slots,
            })
            .collect()
    }

    /// 转成规则层策略表。
    #[must_use]
    pub fn tactics(&self) -> Vec<tog_core::AiTactic> {
        self.tactics.iter().map(|t| t.to_core()).collect()
    }
}
