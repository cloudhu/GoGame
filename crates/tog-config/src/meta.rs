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

/// 四位棋手（`docs/16 §3`）。
///
/// 棋手本身就是"局外解锁、局内 1–6 级"的那个实体，所以铭文挂在这里而不是挂在神祇上。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum PilotId {
    /// 苦修者：香火 −30%，每神词条槽 +1。
    Ascetic,
    /// 祭司：人口 −1，起手 +3 体力、每波 +1 体力。
    Priest,
    /// 游方僧：装备槽 −1，每房间免费换位 1 次。
    Wanderer,
    /// 守炉人：起手 −4 体力，淬炼不耗体力。
    Keeper,
}

impl PilotId {
    /// 全部棋手。新增棋手必须同时改这里、`docs/16 §3` 与铭文表，
    /// 校验会检查"每位棋手恰好 3 枚铭文"。
    pub const ALL: [Self; 4] = [Self::Ascetic, Self::Priest, Self::Wanderer, Self::Keeper];

    /// 该棋手的主动技。
    ///
    /// 铭文的第三层（`Signature`）必须改写**自己**的技能，不能借别人的。
    /// 这条约束靠 [`MetaFile::check_inscriptions`] 强制。
    #[must_use]
    pub fn skill(self) -> SkillId {
        match self {
            Self::Ascetic => SkillId::BurnBody,
            Self::Priest => SkillId::Prayer,
            Self::Wanderer => SkillId::CloudStep,
            Self::Keeper => SkillId::AddFuel,
        }
    }
}

/// 棋手的四个主动技（`docs/16 §3`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum SkillId {
    /// 苦修者·燃身：牺牲 1 名单位，全队 +25 级。
    BurnBody,
    /// 祭司·祷告：本波全体 ATB +40。
    Prayer,
    /// 游方僧·云游：立即重排全部阵位。
    CloudStep,
    /// 守炉人·添薪：免费把 1 件装备升 1 阶。
    AddFuel,
}

/// 主动技的改写形态。
///
/// 四个变体是四种**不同性质**的改写，不是四个数值档：
/// 换代价 / 换时机 / 换主被动 / 换集中度。一个棋手只拿一种，
/// 所以"技能铭"之间不会互相叠加成公式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum SkillVariant {
    /// 换代价：不再牺牲单位，收益减半（`BurnBody`）。
    NoSacrifice,
    /// 换时机：从"整备阶段手动"改为"开战瞬间自动"（`Prayer`）。
    AtBattleStart,
    /// 换主被动：从"玩家选时机"改为"结算后自动触发一次"（`CloudStep`）。
    AutoOnSettle,
    /// 换集中度：一次升 2 阶，但可用次数 3 → 1（`AddFuel`）。
    TwinTier,
}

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
    /// 改写该棋手的主动技形态。
    AlterSkill {
        /// 被改写的技能。
        skill: SkillId,
        /// 改写后的形态。
        variant: SkillVariant,
    },
}

impl MetaEffect {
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
