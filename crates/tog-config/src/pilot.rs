//! `config/pilot.ron`：棋手 1–6 级、天赋三选一、四个主动技。
//!
//! # 为什么棋手要单独一个文件
//!
//! 棋手是**局内唯一一个"花资源变强"的公共投资**：买牌是私兵，买经验是人口与牌池。
//! 这两件事抢同一个钱包（体力），所以它们的价格必须能被并排看见，
//! 而不是一个写在 `economy.ron`、一个写在 `rooms.ron` 里靠读者自己拼。
//!
//! 本文件只管"棋手自己那一半"：等级门槛、每级给什么、天赋池、四个主动技。
//! **经验购买价不在这里**——它在 `economy.ron` 的 `stamina` 段。
//! 同一个价格写两处，迟早有一处忘记改，症状是"界面写 2、扣的是 3"。
//!
//! # 天赋分三档，只有银档能靠现有代码兑现
//!
//! `docs/16 §2` 把天赋按"能改什么"分档：银档改单项数值，金档加条件或代价，
//! 彩档改规则。落到代码上，这个分档变成一条硬边界：
//!
//! - 银档 10 条**全部**只碰属性向量与体力/手牌/刷新价 → 现在就能读
//! - 金档 9 条里有 4 条要等战斗层（阵亡事件、减速、真伤通道、技能 CD）
//! - 彩档 5 条**全部**要等阵容/商店层
//!
//! 所以 [`TalentCfg::status`] 不是装饰。抽到一条 `Pending` 的牌等于空过一回合，
//! 界面必须显示出来。若把 Pending 混进 Live，玩家会拿着"技能 CD −15%"
//! 打一整局而没有技能——那比缺功能更伤，因为玩家会以为是自己没看懂。
//!
//! [`TalentCfg::needs`] 写的是**依赖哪个系统**，校验只要求它非空。
//! 但 `status` 与 [`TalentEffect::is_live`] 必须一致：不能把 `Stats` 标成 Pending
//! 来逃避校验，也不能把 `SkillCdr` 标成 Live 来冒充已实装。

use serde::Deserialize;

// ══ 棋手与技能的身份 ══════════════════════════════════════

/// 四位棋手（`docs/16 §3`）。
///
/// 定义放在这里而不是 `meta.rs`：棋手是"局内 1–6 级"的那个实体，
/// 铭文只是挂在它身上的商品。谁定义谁，不能因为铭文先写完就反过来。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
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
    /// 这条约束在 `lib.rs` 的 `check_meta` 里强制。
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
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

// ══ 天赋 ══════════════════════════════════════════════════

/// 天赋档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum TalentTier {
    /// 银：单项数值，≤ 12%。
    Silver,
    /// 金：≤ 20%，可带条件或代价。
    Gold,
    /// 彩：改写规则，不写数值。
    Prism,
}

impl TalentTier {
    /// 全部档位，按解锁顺序。
    pub const ALL: [Self; 3] = [Self::Silver, Self::Gold, Self::Prism];

    /// 中文名（界面用）。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Silver => "银",
            Self::Gold => "金",
            Self::Prism => "彩",
        }
    }
}

/// 属性加成的适用范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum StatScope {
    /// 全队。
    All,
    /// 前排（行 2–3）。位置由 `board.rs` 的 `ROSTER_SEATS` 决定。
    Front,
    /// 后排（行 0–1）。
    Back,
    /// 同阵营 ≥N 的那批单位。
    SamePantheon,
}

/// 可被百分比加成的属性。
///
/// **刻意不含暴击率**：暴击率走的是"绝对百分点"，与"百分比放大"是两种量纲。
/// 混进同一个 `pct` 字段，`+8` 会变成"+8% 暴击率"（0% × 1.08 = 0%），
/// 静默失效且看不出来。所以暴击率单独一个 [`TalentEffect::CritRateFlat`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum StatKind {
    /// 物理攻击。
    Atk,
    /// 法术强度。
    Mag,
    /// 生命上限。
    Hp,
    /// 物理防御。
    Def,
    /// 法术抗性。
    Res,
    /// 攻速（ATB 填充速率）。
    AtkSpeed,
}

/// 一个天赋的效果。
///
/// 全部是枚举 + 标量，没有自由文本。理由与 `meta.rs` 的 `MetaEffect` 相同：
/// 文本无法被断言，"某项不超过 12%"就只能靠人眼。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TalentEffect {
    /// 属性百分比。
    Stats {
        /// 作用范围。
        scope: StatScope,
        /// 哪一项。
        stat: StatKind,
        /// 百分点（10 = +10%）。
        pct: i16,
    },
    /// 暴击率，绝对百分点。
    CritRateFlat {
        /// 百分点。
        pp: i16,
    },
    /// 同阵营达到门槛时，该阵营全属性加成。
    Resonance {
        /// 需要的同阵营单位数。
        min_count: u32,
        /// 百分点。
        pct: i16,
    },
    /// 每波香火。
    FaithPerWave {
        /// 香火量。
        amount: i32,
    },
    /// 刷新费变化（负为降价）。
    RerollCost {
        /// 变化量，结果下限为 0。
        delta: i8,
    },
    /// 手牌上限变化。
    HandSlots {
        /// 变化量。
        delta: i8,
    },
    /// 未花完的体力按比例结转下波。
    StaminaCarryOver {
        /// 结转比例（百分点）。
        pct: i16,
        /// 结转上限。
        cap: i8,
    },
    /// 阵亡后给存活单位加攻。
    OnDeathBuff {
        /// 百分点。
        pct: i16,
        /// 每波触发次数。
        per_wave: u32,
    },
    /// 命中减速。
    OnHitSlow {
        /// 每次减速百分点。
        pct: i16,
        /// 最多层数。
        max_stacks: u8,
    },
    /// 暴击附加真伤。
    OnCritTrueDamage {
        /// 目标最大生命的百分点。
        pct_of_max_hp: i16,
    },
    /// 技能冷却缩减。
    SkillCdr {
        /// 百分点。
        pct: i16,
    },
    /// 商店必出一张越阶牌，但更贵。
    OffTierOffer {
        /// 高出的阶数。
        tier_bonus: i8,
        /// 价格百分比（200 = 两倍）。
        price_pct: i16,
    },
    /// 复制场上等级最高的单位。
    CloneHighest,
    /// 每波给等级最低的单位加级。
    AscendLowest {
        /// 加多少级。
        levels: u16,
    },
    /// 阵亡时同列友方立即行动。
    ChainOnDeath,
    /// 商店阶位上限加成。
    TierCapBonus {
        /// 加成阶数。
        delta: u8,
    },
    /// 立即借体力，局末按未还数额扣神火。
    BorrowStamina {
        /// 借到的体力。
        amount: u8,
        /// 每多少点未还扣 1 神火。
        penalty_per: u8,
    },
}

impl TalentEffect {
    /// 数值型效果的百分点上界。`None` 表示这条天赋不写数值。
    ///
    /// 校验用它对照档位表：银 ≤ 12、金 ≤ 20、彩必须为 `None`。
    #[must_use]
    pub fn numeric_pct(self) -> Option<i16> {
        match self {
            Self::Stats { pct, .. }
            | Self::Resonance { pct, .. }
            | Self::OnDeathBuff { pct, .. }
            | Self::OnHitSlow { pct, .. }
            | Self::SkillCdr { pct } => Some(pct),
            Self::CritRateFlat { pp } => Some(pp),
            Self::OnCritTrueDamage { pct_of_max_hp } => Some(pct_of_max_hp),
            Self::FaithPerWave { .. }
            | Self::RerollCost { .. }
            | Self::HandSlots { .. }
            | Self::StaminaCarryOver { .. }
            | Self::OffTierOffer { .. }
            | Self::CloneHighest
            | Self::AscendLowest { .. }
            | Self::ChainOnDeath
            | Self::TierCapBonus { .. }
            | Self::BorrowStamina { .. } => None,
        }
    }

    /// 是否已有代码消费它。
    ///
    /// 判据是"效果的数值语义能被现有字段或函数直接承接，不需要新增系统"：
    ///
    /// - 属性与暴击率 → `PowerModel` 的乘区（`pv_of` 之前那一层）
    /// - 香火 → `tools/sim` 的 `faith_pool`
    /// - 刷新价 / 手牌 / 体力结转 → `economy.ron` 的 `stamina` 段
    ///
    /// 其余全部依赖尚未存在的东西（阵亡事件、减速、真伤通道、技能、商店）。
    #[must_use]
    pub fn is_live(self) -> bool {
        matches!(
            self,
            Self::Stats { .. }
                | Self::CritRateFlat { .. }
                | Self::FaithPerWave { .. }
                | Self::RerollCost { .. }
                | Self::HandSlots { .. }
                | Self::StaminaCarryOver { .. }
        )
    }
}

/// 天赋的实装状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TalentStatus {
    /// 有消费者，抽到就生效。
    Live,
    /// 依赖的系统还没建，抽到等于空过，界面必须标出来。
    Pending,
}

/// 一条天赋。
#[derive(Debug, Clone, Deserialize)]
pub struct TalentCfg {
    /// id（与 `docs/16 §2.3–§2.5` 的表一一对应）。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 档位。
    pub tier: TalentTier,
    /// 实装状态。必须与 [`TalentEffect::is_live`] 一致。
    pub status: TalentStatus,
    /// 依赖的系统。`Pending` 必填。
    #[serde(default)]
    pub needs: Option<String>,
    /// 一句话说明（界面用）。
    pub desc: String,
    /// 效果。
    pub effect: TalentEffect,
}

/// 一个档位的抽取规则。
#[derive(Debug, Clone, Deserialize)]
pub struct TalentTierCfg {
    /// 哪一档。
    pub tier: TalentTier,
    /// 每次升级给几个候选。
    pub picks: u8,
    /// 数值型上限。彩档为 `None`（不写数值）。
    pub max_pct: Option<i16>,
}

/// 天赋总表。
#[derive(Debug, Clone, Deserialize)]
pub struct TalentsCfg {
    /// 三档的抽取规则。
    pub tiers: Vec<TalentTierCfg>,
    /// 全部条目。
    pub items: Vec<TalentCfg>,
}

// ══ 棋手的开局改写 ════════════════════════════════════════

/// 棋手改写的一个维度。
///
/// 用来断言"代价与收益不碰同一维度"：如果一手砍香火、另一手又加香火，
/// 那就不是 trade，只是把同一个数字改小了一点。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// 香火产出（百分比）。
    Faith,
    /// 每神词条槽。
    Tags,
    /// 人口上限。
    Deploy,
    /// 起手体力。
    StaminaStart,
    /// 每波体力。
    StaminaPerTurn,
    /// 每神装备槽。
    GearSlots,
    /// 每房间免费换位。
    Swap,
    /// 淬炼是否免费。
    Reforge,
}

/// 棋手的一条开局改写。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum PilotEffect {
    /// 香火产出百分比。
    FaithPct(i16),
    /// 每神词条槽。
    TagsPerGod(i8),
    /// 人口上限。
    DeployCap(i8),
    /// 起手体力。
    StaminaStart(i16),
    /// 每波体力。
    StaminaPerTurn(i8),
    /// 每神装备槽。
    GearSlotsPerGod(i8),
    /// 每房间免费换位次数。
    FreeSwapPerRoom(u8),
    /// 淬炼不消耗体力。
    ReforgeFree,
}

impl PilotEffect {
    /// 这条改写的方向：负 = 代价，正 = 收益。
    ///
    /// `ReforgeFree` 与 `FreeSwapPerRoom` 没有负数形态——它们只作为收益出现。
    #[must_use]
    pub fn sign(self) -> i32 {
        match self {
            Self::FaithPct(v) => i32::from(v),
            Self::TagsPerGod(v) => i32::from(v),
            Self::DeployCap(v) => i32::from(v),
            Self::StaminaStart(v) => i32::from(v),
            Self::StaminaPerTurn(v) => i32::from(v),
            Self::GearSlotsPerGod(v) => i32::from(v),
            Self::FreeSwapPerRoom(v) => i32::from(v),
            Self::ReforgeFree => 1,
        }
    }

    /// 它碰的是哪个维度。
    #[must_use]
    pub fn axis(self) -> Axis {
        match self {
            Self::FaithPct(_) => Axis::Faith,
            Self::TagsPerGod(_) => Axis::Tags,
            Self::DeployCap(_) => Axis::Deploy,
            Self::StaminaStart(_) => Axis::StaminaStart,
            Self::StaminaPerTurn(_) => Axis::StaminaPerTurn,
            Self::GearSlotsPerGod(_) => Axis::GearSlots,
            Self::FreeSwapPerRoom(_) => Axis::Swap,
            Self::ReforgeFree => Axis::Reforge,
        }
    }

    /// 这一条对人口上限的修正；不碰人口时返回 `None`。
    ///
    /// # 为什么要有这个访问器
    ///
    /// `DeployCap` 从 S0 就存在，但只被 [`Self::sign`] 与 [`Self::axis`] 读过——
    /// 也就是说它只参与"代价/收益审计"，从来没有真的改过容量。
    /// 症状是**祭司是纯收益**：配置标价"人口 −1"，实拿"起手 +3 体力、每波 +1"，
    /// 那一格从来没扣过（详见 `docs/19 §12.6`）。
    ///
    /// 把"读人口修正"收敛成一个方法，是为了让新增效果**必须**在这里表态：
    /// 漏写就编译不过（match 不穷尽），而不是静默地不生效。
    #[must_use]
    pub fn deploy_delta(self) -> Option<i8> {
        match self {
            Self::DeployCap(v) => Some(v),
            // 其余七条与人口无关。写成显式列举而不是 `_ => None`：
            // 将来加一条碰人口的效果时，编译器会在这里拦住我。
            Self::FaithPct(_)
            | Self::TagsPerGod(_)
            | Self::StaminaStart(_)
            | Self::StaminaPerTurn(_)
            | Self::GearSlotsPerGod(_)
            | Self::FreeSwapPerRoom(_)
            | Self::ReforgeFree => None,
        }
    }
}

/// 一位棋手。
#[derive(Debug, Clone, Deserialize)]
pub struct PilotCfg {
    /// 身份。
    pub id: PilotId,
    /// 中文名。
    pub name: String,
    /// 代价：全部为负。
    pub cost: Vec<PilotEffect>,
    /// 收益：全部为正。
    pub gain: Vec<PilotEffect>,
    /// 一句话说明（界面用，须写出代价）。
    pub desc: String,
}

impl PilotCfg {
    /// 这位棋手自带的全部人口修正（含代价与收益两侧）。
    ///
    /// 返回 `(来源, 增量)`：来源写"棋手名 + 键"，用于界面与日志——
    /// 玩家只看到"人口 6"时无法判断是自己等级不够还是被棋手扣了一格，
    /// 而这类"少一个位子却找不到原因"的体验，正是 `sync_roster_capacity`
    /// 当初决定"只放大不缩小"的起因。把来源带上，才敢让它缩。
    #[must_use]
    pub fn deploy_mods(&self) -> Vec<(String, i8)> {
        self.cost
            .iter()
            .chain(self.gain.iter())
            .filter_map(|e| e.deploy_delta())
            .filter(|d| *d != 0)
            .map(|d| (format!("棋手·{}", self.name), d))
            .collect()
    }
}

// ══ 主动技 ════════════════════════════════════════════════

/// 主动技的次数形态。
///
/// 用枚举而不是 `uses: 0` 加一个 `per_wave` 字段：0 当"无限"的哨兵
/// 总要靠注释解释，而注释不会被校验。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum SkillCharges {
    /// 每局固定次数。
    PerRun(u8),
    /// 每波重置。
    PerWave(u8),
}

impl SkillCharges {
    /// 次数。0 是非法值，校验会拦。
    #[must_use]
    pub fn count(self) -> u8 {
        match self {
            Self::PerRun(n) | Self::PerWave(n) => n,
        }
    }
}

/// 主动技的效果。
///
/// 与天赋不同，这里**不设** `is_live` 判断：四个技能的落点散落在
/// 等级、装备阶、ATB、阵位四处，但它们全都需要一个尚不存在的运行时——
/// "整备阶段可用的主动技"。答案统一是不行，就不该做成一个逐条判断的函数：
/// 逐条判断会给人一种"有的行、有的不行"的错觉，而实际上一条都跑不起来。
///
/// 技能的设计已定（`docs/16 §3`），运行时在 `docs/18 §5` 的待办里。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum SkillEffect {
    /// 牺牲 N 名单位，全队加级。
    SacrificeForLevels {
        /// 牺牲几个。
        sacrifice: u32,
        /// 全队加多少级。
        levels: u32,
    },
    /// 全队 ATB 立即增加。
    PartyAtb {
        /// ATB 增量（满值 100）。
        amount: u32,
    },
    /// 重排全部阵位。
    RearrangeAll,
    /// 免费把装备升阶。
    UpgradeGearTier {
        /// 升几件。
        count: u32,
    },
}

/// 一个主动技。
#[derive(Debug, Clone, Deserialize)]
pub struct SkillCfg {
    /// 身份。
    pub id: SkillId,
    /// 中文名。
    pub name: String,
    /// 说明（界面用）。
    pub desc: String,
    /// 次数。
    pub charges: SkillCharges,
    /// 效果。
    pub effect: SkillEffect,
}

// ══ 等级表 ════════════════════════════════════════════════

/// 一级棋手。
#[derive(Debug, Clone, Deserialize)]
pub struct LevelCfg {
    /// 等级（1–6）。
    pub level: u8,
    /// 升到下一级所需经验。满级为 0。
    pub xp_to_next: u32,
    /// 达到该级后的人口上限。
    pub deploy_cap: u8,
    /// 达到该级后的商店阶位上限。
    pub rank_cap: u8,
    /// 该级是否给一次天赋三选一，以及给哪一档。
    pub talent_tier: Option<TalentTier>,
}

/// 有效人口上限：`clamp(基础 + Σ修正, 1, 几何上限)`。
///
/// # 三个分量各自回答什么
///
/// - **基础**来自等级表（`levels[].deploy_cap`），是"白送的部分"；
/// - **修正**来自天赋 / 棋手技能 / 铭文 / 效果牌，可正可负；
/// - **几何上限**来自棋盘（`BoardCfg::geometric_capacity`），只回答"放不放得下"。
///
/// # 为什么下界是 1 而不是 0
///
/// 0 会让发牌直接死：一张牌都放不下，玩家只能看着手牌。配置写错要能被夹住，
/// 而不是把整局变成死局。
///
/// # 为什么上界是几何的
///
/// 超了就没有格子放，这是硬事实。"设计上允不允许 9 个人"是配平问题，
/// 该由修正项的配平去管，不该由棋盘字段替设计做决定（`docs/19 §12.5`）。
///
/// 参数收 `IntoIterator<Item = i8>` 而不是切片：调用方手里的修正可能是
/// `Vec<CapacityMod>` 的字段投影，也可能是配置效果的即时映射，两种都要能直接传。
#[must_use]
pub fn effective_capacity(base: u8, mods: impl IntoIterator<Item = i8>, geometric: u8) -> u8 {
    let geo = i32::from(geometric.max(1));
    let total = i32::from(base) + mods.into_iter().map(i32::from).sum::<i32>();
    // clamp 之后必在 1..=geo（geo ≤ 255），`try_from` 只是把那条保证写成代码而不是注释。
    u8::try_from(total.clamp(1, geo)).unwrap_or(1)
}

/// `pilot.ron` 根。
#[derive(Debug, Clone, Deserialize)]
pub struct PilotFile {
    /// 格式版本。
    pub schema_version: u32,
    /// 每个整备回合的保底经验。
    pub xp_per_wave: u32,
    /// 六级表。
    pub levels: Vec<LevelCfg>,
    /// 四位棋手。
    pub pilots: Vec<PilotCfg>,
    /// 四个主动技。
    pub skills: Vec<SkillCfg>,
    /// 天赋三档。
    pub talents: TalentsCfg,
}

impl PilotFile {
    /// 最高等级。
    #[must_use]
    pub fn max_level(&self) -> u8 {
        self.levels.iter().map(|l| l.level).max().unwrap_or(1)
    }

    /// 取某一级。
    ///
    /// # Panics
    /// 等级不在表内时 panic。表是配置，缺级属于加载期该拦住的事
    /// （`check_pilot` 会先报错），不该在运行期静默返回默认值。
    #[must_use]
    pub fn level(&self, lv: u8) -> &LevelCfg {
        self.levels
            .iter()
            .find(|l| l.level == lv)
            .unwrap_or_else(|| panic!("pilot.ron 缺少 Lv{lv}（check_pilot 本应拦住）"))
    }

    /// 从 Lv1 升到 `lv` 的累计经验需求。
    #[must_use]
    pub fn xp_cumulative_to(&self, lv: u8) -> u32 {
        self.levels
            .iter()
            .filter(|l| l.level < lv)
            .map(|l| l.xp_to_next)
            .sum()
    }

    /// 某档的天赋条数。
    #[must_use]
    pub fn pool_size(&self, tier: TalentTier) -> usize {
        self.talents.items.iter().filter(|t| t.tier == tier).count()
    }

    /// 某档的抽取规则。
    #[must_use]
    pub fn tier_rule(&self, tier: TalentTier) -> Option<&TalentTierCfg> {
        self.talents.tiers.iter().find(|t| t.tier == tier)
    }

    /// 某位棋手。
    #[must_use]
    pub fn pilot(&self, id: PilotId) -> Option<&PilotCfg> {
        self.pilots.iter().find(|p| p.id == id)
    }

    /// 某个技能。
    #[must_use]
    pub fn skill(&self, id: SkillId) -> Option<&SkillCfg> {
        self.skills.iter().find(|s| s.id == id)
    }

    /// 全部待实装的天赋（界面要显示"未生效"的那批）。
    #[must_use]
    pub fn pending_talents(&self) -> Vec<&TalentCfg> {
        self.talents
            .items
            .iter()
            .filter(|t| t.status == TalentStatus::Pending)
            .collect()
    }
}
