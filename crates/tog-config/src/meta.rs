//! `config/meta.ron`：局外天赋树（32 节点）、十枚符文、十二枚棋手铭文。
//!
//! # 为什么这张表必须被解析
//!
//! 到 2026-12-01 为止，`meta.ron` 从未进入 [`crate::Config`]——`lib.rs` 的注释
//! 写着"局外系统，暂时不加载"。代价是三处错误一直没人发现：
//!
//! 1. 符文池三档解锁 `4 + 4 + 6 = 14`，而符文只有 10 枚：D7 付 600 神格买空气。
//! 2. `pantheon: Norse` 不是八个阵营中的任何一个（北欧在 `factions.ron` 里
//!    拆成 Aesir / Vanir / Jotunn），只因从未解析才没报错。
//! 3. 32 个节点的价格合计是否等于 `pacing.total_cost`，没有任何地方核对。
//!
//! "不装的配置不会有人误以为它生效了"这句话是对的，但它还有另一半：
//! **装不进来的配置也无法被检查**。现在它进来了，错误由 CI 报，不靠人眼。
//!
//! # 铁律：effect 只允许枚举型
//!
//! [`MetaEffect`] 不实现任何 `f32` 字段的反序列化，从类型层面堵死"攻击 +10%"。
//! 数量（`u32` / `i8`）与比例（`i16` 千分点 → 这里用百分点 `i16`）是允许的，
//! 因为它们拨的是**资源的进出**，不是**属性的高低**。这两者的区别是：
//! 属性高低在 `tog-core` 里会被战力换算放大，资源进出不会。

use crate::pilot::{PilotId, SkillId, SkillVariant};
use serde::Deserialize;

/// 八个阵营。与 `factions.ron` 的 `pantheons[].id` 一一对应。
///
/// 用枚举而不是 `String` 的原因：`meta.ron` 曾经写着 `pantheon: Norse`，
/// 而八个阵营里根本没有 `Norse`（它是 Aesir / Vanir / Jotunn 的上位概念）。
/// 换成 `String` 就永远查不出来。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Pantheon {
    /// 儒。
    Confucian,
    /// 释。
    Buddhist,
    /// 道。
    Daoist,
    /// 北欧·阿萨神族。
    Aesir,
    /// 北欧·华纳神族。
    Vanir,
    /// 北欧·霜巨人。
    Jotunn,
    /// 印度。
    Vedic,
    /// 新大陆。
    NewWorld,
}

// `PilotId` / `SkillId` / `SkillVariant` 定义在 `pilot.rs`（见文件头部的 use）。
// 它们曾经在这里，因为铭文先写完、棋手后写。但棋手才是"局内 1–6 级"的
// 那个实体，铭文只是挂在它身上的商品——谁定义谁不该由写作顺序决定。

/// 铭文的三层。每位棋手每层恰好一枚。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum InscriptionLayer {
    /// 承：把原有的代价与收益同时推深，同一玩法走更远。
    Deepen,
    /// 换：放弃棋手的身份，换回基准或换到另一条线。
    Redirect,
    /// 技：改写主动技的形态。
    Signature,
}

/// 一个局外效果。
///
/// 分三组：天赋树存量、符文存量、铭文新增。新增铭文时**只许用第三组**，
/// 由 [`MetaFile::check_inscriptions`] 强制——否则"每局 +9999 香火"也能写成铭文。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum MetaEffect {
    // ── 第一组：天赋树与符文共用（存量，不改）──────────────
    /// 初始神祇候选 +N。
    GrantInitialCandidate(u32),
    /// 可选神系上限 = N。
    UnlockPantheonSlot(u8),
    /// 神谕房候选 +N。
    GrantOracleCandidate(u32),
    /// 开局 1 个神祇带本命词条。
    GrantRandomGodNativeTag,
    /// 图腾格 +N。
    GrantTotemCell(u32),
    /// 上阵上限 +N（允许负数用于棋手代价）。
    GrantDeploySlot(i8),
    /// 解锁中排前移。
    UnlockMidRowPlacement,
    /// 图腾重 roll +N/房间。
    GrantTotemReroll(u32),
    /// 图腾神系可自选。
    UnlockTotemPantheonChoice,
    /// 开局香火 +N。
    GrantInitialFaith(u32),
    /// 商店重 roll +N/局。
    GrantReroll(u32),
    /// 神火 +N。
    GrantFlame(u32),
    /// 献祭房额外词条 +N。
    GrantAltarExtraTag(u32),
    /// 陨落时保留装备 +N 件。
    GrantGearInheritance(u32),
    /// 符文槽 +N。
    GrantRuneSlot(u32),
    /// 解锁 N 个符文（总量必须等于符文总数，见校验）。
    UnlockRuneCount(u32),
    /// 局内可更换符文 N 次。
    GrantRuneSwapInRun(u32),
    /// 3 个同神系符文触发共鸣。
    UnlockRuneResonance,
    /// 开局 1 个神祇额外带 N 个词条。
    GrantExtraTagToGod(u32),
    /// 开局获得 N 件随机 T1 成装。
    GrantGearAtStart(u32),
    /// 献祭房可执行 N 次（额外）。
    GrantAltarUse(u32),
    /// 开局淬炼石 +N。
    GrantForgeStones(u32),
    /// 每次门选择候选 +N。
    GrantGateCandidate(u32),
    /// 整备时间 +N 秒。
    GrantPrepSeconds(u32),
    /// 神火 −flame，换开局 1 个神祇直接 level 级。
    TradeFlameForLevel {
        /// 付出的神火。
        flame: u32,
        /// 换到的等级。
        level: u32,
    },

    // ── 第二组：铭文专用（一铭一杠杆）──────────────────────
    //
    // 全部是"一侧加、另一侧减"的同一条 trade，不允许单独出现正号。
    // 理由：铭文是 150 神格的商品，只加不减就是可购买的战力。
    /// 香火产出 ±pp，换每神词条槽 ±N。
    TradeFaithForTagSlot {
        /// 香火产出变化（百分点，正为增）。
        faith_pp: i16,
        /// 每神词条槽变化。
        tags_per_god: i8,
    },
    /// 人口上限 ±N，换每波体力 ±N。
    TradeDeploySlotForStamina {
        /// 上阵上限变化。
        deploy: i8,
        /// 每波体力变化（实际由体力段经规则解析，不直接改 `economy.ron`）。
        stamina_per_turn: i8,
    },
    /// 每波体力 ±N，换棋手经验 +N/波。
    TradeStaminaPerTurnForPilotXp {
        /// 每波体力变化。
        stamina: i8,
        /// 每波棋手经验增量。
        xp: u8,
    },
    /// 每神装备槽 ±N，换每房间免费换位 +N 次。
    TradeGearSlotForSwap {
        /// 装备槽变化。
        gear: i8,
        /// 每房间免费换位次数增量。
        swap_per_room: u8,
    },
    /// 免费换位 ±N/房间，换图腾重抽 +N/房间。
    TradeSwapForTotemReroll {
        /// 每房间免费换位次数变化。
        swap_per_room: i8,
        /// 每房间图腾重抽增量。
        totem_reroll_per_room: u8,
    },
    /// 每神装备槽 ±N，换每波免费淬炼 +N 次。
    TradeGearSlotForReforge {
        /// 装备槽变化。
        gear: i8,
        /// 每波免费淬炼次数增量。
        reforges_per_wave: u8,
    },
    /// 淬炼改为消耗体力，换起手体力 ±N。
    TradeReforgeForStamina {
        /// 每次淬炼消耗的体力。
        reforge_stamina: u8,
        /// 起手体力变化。
        stamina_start: i16,
    },
    /// 神火上限 ±N，换起手体力 ∓N。
    ///
    /// # 为什么是"上限"而不是"当前火"
    ///
    /// 与 `PilotEffect::FlameMax` 同一条理由：上限是整局的容错总量，
    /// 是玩家能算账的东西；当前火是会被打掉的余额，写成铭文交易
    /// 就变成了"买一次不亏的重打"，那是消耗品，不是棋手身份。
    TradeFlameForStamina {
        /// 神火上限变化。
        flame: i8,
        /// 起手体力变化。
        stamina_start: i16,
    },
    /// 改写该棋手的主动技形态。
    AlterSkill {
        /// 被改写的技能。
        skill: SkillId,
        /// 改写后的形态。
        variant: SkillVariant,
    },
}

impl MetaEffect {
    /// 这一条对人口上限的修正；不碰人口时返回 `None`。
    ///
    /// 与 `PilotEffect::deploy_delta` 同一形状、同一目的：把"读人口修正"
    /// 收敛到一个入口，免得它继续只被代价审计读着、却从不真的改容量。
    ///
    /// 目前只有两条碰人口：`GrantDeploySlot`（天赋树/符文）与
    /// `TradeDeploySlotForStamina`（铭文，祭司那条线）。
    ///
    /// # 为什么这里用 `_ => None` 而不是穷尽列举
    ///
    /// `MetaEffect` 有三十余个变体，穷尽列举会把这条方法变成一个必须同步维护的清单，
    /// 而真正的防线是**契约测试**：`碰人口的效果都要能被这里读出来`
    /// 逐条点名了这两条。新增一条碰人口的效果时，那条测试会先红。
    #[must_use]
    pub fn deploy_delta(self) -> Option<i8> {
        match self {
            Self::GrantDeploySlot(v) => Some(v),
            Self::TradeDeploySlotForStamina { deploy, .. } => Some(deploy),
            _ => None,
        }
    }

    /// 是否属于"铭文专用"那一组。
    ///
    /// 铭文只能用这八种，因为它们全部是成对的 trade 或技能改写，
    /// 没有一种是"凭空加一份资源"。天赋树里的 `GrantInitialFaith(2000)`
    /// 如果出现在铭文上，就等于花 150 神格买 2000 香火——那是可购买的战力。
    #[must_use]
    pub fn is_inscription_only(self) -> bool {
        matches!(
            self,
            Self::TradeFaithForTagSlot { .. }
                | Self::TradeDeploySlotForStamina { .. }
                | Self::TradeStaminaPerTurnForPilotXp { .. }
                | Self::TradeGearSlotForSwap { .. }
                | Self::TradeSwapForTotemReroll { .. }
                | Self::TradeGearSlotForReforge { .. }
                | Self::TradeReforgeForStamina { .. }
                | Self::TradeFlameForStamina { .. }
                | Self::AlterSkill { .. }
        )
    }
}

/// 天赋树一支。
#[derive(Debug, Clone, Deserialize)]
pub struct BranchCfg {
    /// 支 id。
    pub id: String,
    /// 支名。
    pub name: String,
    /// 一句话说明。
    pub desc: String,
    /// 八个节点，价格 40/80/140/220/320/450/600/800。
    pub nodes: Vec<NodeCfg>,
}

/// 天赋节点。
#[derive(Debug, Clone, Deserialize)]
pub struct NodeCfg {
    /// 节点 id。
    pub id: String,
    /// 节点名。
    pub name: String,
    /// 神格价格。
    pub cost: u32,
    /// 效果。
    pub effect: MetaEffect,
}

/// 符文（十枚，通用池）。
#[derive(Debug, Clone, Deserialize)]
pub struct RuneCfg {
    /// id。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 所属神系。
    pub pantheon: Pantheon,
    /// 效果。
    pub effect: MetaEffect,
    /// 说明。
    pub desc: String,
}

/// 铭文（十二枚，棋手专属）。
#[derive(Debug, Clone, Deserialize)]
pub struct InscriptionCfg {
    /// id。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 归属棋手。只有该棋手的局内阵容能装。
    pub pilot: PilotId,
    /// 三层之一。
    pub layer: InscriptionLayer,
    /// 效果。必须是铭文专用变体。
    pub effect: MetaEffect,
    /// 一句话说明。**必须写出代价**，否则读者会以为它是纯增益。
    pub desc: String,
}

/// 解锁节奏。
#[derive(Debug, Clone, Deserialize)]
pub struct PacingCfg {
    /// 天赋树满解锁总价。
    pub total_cost: u32,
    /// 平均每局神格。
    pub avg_essence_per_run: u32,
    /// 满解锁预计局数。
    pub expected_runs_to_full: u32,
    /// 备注。
    pub note: String,
}

/// `meta.ron` 根。
#[derive(Debug, Clone, Deserialize)]
pub struct MetaFile {
    /// 格式版本。
    pub schema_version: u32,
    /// 四支天赋线。
    pub branches: Vec<BranchCfg>,
    /// 十枚通用符文。
    pub runes: Vec<RuneCfg>,
    /// 十二枚棋手铭文。
    pub inscriptions: Vec<InscriptionCfg>,
    /// 解锁节奏。
    pub pacing: PacingCfg,
    /// 禁止项（CI 扫描用）。
    pub forbidden_effects: Vec<String>,
    /// 允许的效果种类（CI 扫描用）。
    pub allowed_effect_kinds: Vec<String>,
}

impl MetaFile {
    /// 通用符文总数。
    #[must_use]
    pub fn rune_count(&self) -> usize {
        self.runes.len()
    }

    /// 全部节点价格合计。
    #[must_use]
    pub fn node_cost_total(&self) -> u32 {
        self.branches
            .iter()
            .flat_map(|b| b.nodes.iter())
            .map(|n| n.cost)
            .sum()
    }

    /// 符文池三档解锁数合计。
    #[must_use]
    pub fn unlocked_rune_total(&self) -> u32 {
        self.branches
            .iter()
            .flat_map(|b| b.nodes.iter())
            .filter_map(|n| match n.effect {
                MetaEffect::UnlockRuneCount(n) => Some(n),
                _ => None,
            })
            .sum()
    }
}
