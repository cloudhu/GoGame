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

/// 五位棋手（`docs/16 §3`）。
///
/// 定义放在这里而不是 `meta.rs`：棋手是"局内 1–6 级"的那个实体，
/// 铭文只是挂在它身上的商品。谁定义谁，不能因为铭文先写完就反过来。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum PilotId {
    /// 穿越者：起手 −2 体力，神火上限 +1。**默认棋手**。
    Traveler,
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
    ///
    /// 顺序即界面顺序，**第一位是默认棋手**（见 [`Self::default_pilot`]）。
    /// 把穿越者放在首位不是排版偏好：它是第一局唯一会出现的棋手，
    /// 排在其他四位之后会让"默认"与"第一行"这两件事在界面上互相矛盾。
    pub const ALL: [Self; 5] = [
        Self::Traveler,
        Self::Ascetic,
        Self::Priest,
        Self::Wanderer,
        Self::Keeper,
    ];

    /// 新玩家（以及没有设置调试开关的每一局）用的棋手。
    ///
    /// # 为什么默认棋手要显式写成一个函数
    ///
    /// 它此前硬编码在 `tog-game::pilot::Pilot::from_config` 里（`PilotId::Ascetic`）。
    /// 那样写的问题是**默认值有两个读者**：装配棋手的人，和之后判断
    /// "棋手有没有改神火上限"的人。两处各写一遍字面量，换默认棋手时
    /// 必然漏一处——而症状是"默认是穿越者，但火还是 5 格"。
    /// 收敛到这里之后，只有一个地方能回答"默认是谁"。
    #[must_use]
    pub fn default_pilot() -> Self {
        Self::Traveler
    }

    /// 该棋手的主动技。
    ///
    /// 铭文的第三层（`Signature`）必须改写**自己**的技能，不能借别人的。
    /// 这条约束在 `lib.rs` 的 `check_meta` 里强制。
    #[must_use]
    pub fn skill(self) -> SkillId {
        match self {
            Self::Traveler => SkillId::PageTurn,
            Self::Ascetic => SkillId::BurnBody,
            Self::Priest => SkillId::Prayer,
            Self::Wanderer => SkillId::CloudStep,
            Self::Keeper => SkillId::AddFuel,
        }
    }
}

/// 棋手的五个主动技（`docs/16 §3`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum SkillId {
    /// 穿越者·翻页：退回本房第一波，不消耗神火。
    PageTurn,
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
    /// 换集中度：一次退两房，但每局次数 2 → 1（`PageTurn`）。
    ///
    /// 与 [`Self::TwinTier`] 是**同一种改写**（把 N 次小动作换成 1 次大动作），
    /// 只是换了个落点。不新造一类语义，是因为"换集中度"已经是这四个变体里
    /// 唯一一条既能加强又能收窄的形态——再发明一个同义的第五类，
    /// 只会让"四技能各拿一种改写"这条互斥规则失去意义。
    TwinRoom,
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
///
/// # 前后排的判据是「行号小 = 靠河」
///
/// 这条曾经写反过（注释说前排是行 2–3）。真正的判据在 `combat::pick_target`：
/// 它选目标时取**同列 row 最小**的那一个，而 `BoardShape::seat` 把本方 row 0
/// 摆在最靠河的一行。两处合起来只有一个结论——**row 0 是前线**，吃了最多火力。
///
/// 写反的后果不是报错，是「先锋」变成一条后排卡的增益：
/// 数值全对、卡面写着 +20% ATK、结算也确实加了，只是加给了站得最远的两排。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum StatScope {
    /// 全队。
    All,
    /// 前排（本方 row 0–1，靠河的那两行）。
    Front,
    /// 后排（本方 row 2–3）。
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
    /// 立即换体力：用**神火上限**买现在。
    ///
    /// # 为什么不是"局末按未还数额扣神火"
    ///
    /// 原形态写的是"本局结束时每 5 点未还扣 1 神火"。那句话在结构上是**空炮**：
    /// 扣款发生在局末，而神火是局内容错——局已经结束，火多火少不再影响任何事。
    /// 它等于"白送 20 体力"，而且不会报错（`docs/18 §6.18.1`）。
    ///
    /// 改成**降上限**：上限是这一局剩余容错的总量，降了就是真的降了，
    /// 而且它永远可用——不像"扣当前火"那样在火只剩 1 点时变成一张死牌。
    BorrowStamina {
        /// 立即获得多少体力（可超过本回合上限，本回合内花掉）。
        amount: u8,
        /// 本局神火上限降多少（当前火跟着降到新上限）。
        flame_cost: u8,
    },
    /// 棋手**每升一级**额外返还多少经验（`docs/29 §7`）。
    ///
    /// # 为什么它不是「属性」
    ///
    /// 它不进战斗、不改任何单位的数值，只改**升级这条曲线的斜率**。
    /// 放进 `TalentBonus` 是为了让"这一局的经验加成"有一个聚合点：
    /// 英雄被动（朱武）与天赋走同一个加法，`Pilot::xp_bonus` 一次读全。
    ///
    /// # 为什么必须在升级时读取，而不是拿到天赋时结算
    ///
    /// 它在**升级事件**上触发。若在拿到它的那一刻就把经验加回去，
    /// 等于"选这张牌白送 N 点"，而它的卖点恰恰是"往后每一级都便宜一点"——
    /// 前者是一张一次性兑换券，后者才是一条策略。
    ///
    /// 也因此：本次升级**拿到**的这条天赋，不会在这次升级里生效。
    /// 加成在 `Pilot::add_xp` 开头快照一次，之后的连锁只按快照算。
    XpOnLevelUp {
        /// 每次升级返还多少经验（= 等量体力，汇率在 `economy.ron`）。
        amount: u32,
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
            | Self::BorrowStamina { .. }
            | Self::XpOnLevelUp { .. } => None,
        }
    }

    /// 是否已有代码消费它。
    ///
    /// 判据是"效果的数值语义能被现有字段或函数直接承接，不需要新增系统"：
    ///
    /// - 属性与暴击率 → 战斗单位的属性向量（`TalentBonus::apply`）
    /// - 香火 → `Run` 的每波结算
    /// - 刷新价 / 手牌 → `economy.ron` 的 `stamina` 段
    ///
    /// # 这条判据被收紧过两次，两次都是因为「声明」跑在了「实现」前面
    ///
    /// ① `Stats { scope: SamePantheon }`：同阵营判定要读阵中尊数，
    ///    而聚合器只认全队/前/后三档。它曾被笼统地算作 live，
    ///    于是配一条就静默 +0%。
    /// ② `StaminaCarryOver`：字面意思是"没花完的体力按比例结转"，
    ///    但**现有体力本来就是全额结转的**（`start_round` 只做
    ///    `min(current + per_turn, max)`，从不丢弃余额）。给它标 live 等于
    ///    让「囤积」这张牌描述一件本来就会发生的事——抽到它等于什么都没发生。
    ///
    /// 两次的教训同一条：**"这个字段能承接"不等于"已经有人在读它"**。
    /// 上一个人（我）就是这样让 `DeployCap` 空转了两轮的。
    #[must_use]
    pub fn is_live(self) -> bool {
        match self {
            Self::Stats { scope, .. } => scope != StatScope::SamePantheon,
            Self::CritRateFlat { .. }
            | Self::FaithPerWave { .. }
            | Self::RerollCost { .. }
            | Self::HandSlots { .. }
            // 即时效果有消费者：`tog-game::pilot::apply_instant` 在选牌那一刻结算。
            // 它不进 `TalentBonus`（那本账记的是"持续修正"），所以在 `add` 里
            // 什么都不留是**正确的**，不是漏了一个落点。
            | Self::BorrowStamina { .. } => true,
            // 升级返还的消费者是 `Pilot::xp_bonus`：每次升级读一次账，
            // 与英雄被动（朱武）同一条加法。它不改战斗数值，所以不进属性乘区。
            Self::XpOnLevelUp { .. } => true,
            Self::Resonance { .. }
            | Self::StaminaCarryOver { .. }
            | Self::OnDeathBuff { .. }
            | Self::OnHitSlow { .. }
            | Self::OnCritTrueDamage { .. }
            | Self::SkillCdr { .. }
            | Self::OffTierOffer { .. }
            | Self::CloneHighest
            | Self::AscendLowest { .. }
            | Self::ChainOnDeath
            | Self::TierCapBonus { .. } => false,
        }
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

// ══ 天赋的账：一局拿到的那几条，合起来改了什么 ═════════════

/// 一局已拿天赋的**聚合账**。
///
/// # 为什么要有这一层
///
/// 天赋效果散成 19 种，每种要在**不同**的运行时落点生效（属性向量、暴击、
/// 香火、刷新价、手牌）。如果每个落点自己去遍历一遍「已拿清单 + 效果枚举」，
/// 就会有三份互不相认的 match：加一种效果时改了其中两份，第三份静默漏掉——
/// 症状是「界面说有 +10%，结算里没有」，而且没有任何东西会报错。
///
/// 所以聚合成一个具体的账本：**谁要读谁就来问这本账**，
/// 枚举不穷尽则编译不过（`add` 里的 match 是穷尽的，写 `_ => {}` 的地方只有一处，
/// 且带 `debug_assert` 兜底）。
///
/// # 为什么逐条存而不合并成一个合计
///
/// 属性加成是按 `(范围, 属性)` 两维分开的：全队 ATK +10% 与 前排 ATK +20%
/// 对同一尊单位是 +30%，对后排是 +10%。合并成一个「总加成」会把这个区别抹掉。
/// 逐条留着还有一个副作用好处：界面能说清「+30% 里哪 10% 是哪张牌给的」。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TalentBonus {
    /// 属性加成，逐条保留：`(范围, 属性, 百分点)`。
    stats: Vec<(StatScope, StatKind, i16)>,
    /// 暴击率，绝对百分点。
    pub crit_pp: i16,
    /// 每波额外香火。
    pub faith_per_wave: i32,
    /// 刷新费变化（负为降价）。
    pub reroll_delta: i8,
    /// 手牌上限变化。
    pub hand_delta: i8,
    /// 棋手每升一级额外返还的经验（`docs/29 §7`）。
    ///
    /// 与英雄被动（`Card::xp_on_level_up`）分开记，最后在
    /// `Pilot::xp_bonus` 里相加：日志要能说清"这 2 点是朱武给的还是天赋给的"，
    /// 合成一个数之后就只剩"总共 +N"，排查时得回去数配置。
    pub xp_on_level_up: u32,
}

impl TalentBonus {
    /// 记一条效果。未实装的效果会被忽略——但只在它**确实**没标 live 时。
    ///
    /// 那句 `debug_assert` 是这一层唯一的价值所在：它把
    /// 「枚举里有、但没有落点」从静默变成一次开发期崩溃。
    /// `DeployCap` 空转两轮、`StaminaCarryOver` 谎报一轮，都是这个模式。
    pub fn add(&mut self, effect: TalentEffect) {
        match effect {
            TalentEffect::Stats { scope, stat, pct } => {
                // `SamePantheon` 需要"阵中同阵营尊数"这个上下文，
                // 而聚合器拿不到阵容——`is_live` 因此把它判成未实装。
                // 这里再挡一次：万一有人把它标成 Live，也不会悄悄按全队算。
                debug_assert!(
                    effect.is_live(),
                    "效果 {effect:?} 标着 Live 却没有落点：加落点，或把它改回 Pending"
                );
                self.stats.push((scope, stat, pct));
            }
            TalentEffect::CritRateFlat { pp } => self.crit_pp = self.crit_pp.saturating_add(pp),
            TalentEffect::FaithPerWave { amount } => {
                self.faith_per_wave = self.faith_per_wave.saturating_add(amount);
            }
            TalentEffect::RerollCost { delta } => {
                self.reroll_delta = self.reroll_delta.saturating_add(delta);
            }
            TalentEffect::HandSlots { delta } => {
                self.hand_delta = self.hand_delta.saturating_add(delta);
            }
            TalentEffect::XpOnLevelUp { amount } => {
                self.xp_on_level_up = self.xp_on_level_up.saturating_add(amount);
            }
            // 即时效果：选牌那一刻一次性结算（`tog-game::pilot::apply_instant`）。
            // 这里留空是对的——它不是一条持续修正，聚合进账本会让
            // "每波都 +20 体力"成为可能，而那个错只在玩家连打两波后才显形。
            TalentEffect::BorrowStamina { .. } => {}
            // 其余全部是 Pending。静默跳过是**正确的**：它们本来就不该生效。
            // 但下面这句保证"跳过"只发生在未实装的效果上。
            other => debug_assert!(
                !other.is_live(),
                "效果 {other:?} 标着 Live 却没有落点：加落点，或把它改回 Pending"
            ),
        }
    }

    /// 某一尊单位的某项属性加成（百分点）。
    ///
    /// `is_front` 由调用方按阵位给出——见 [`StatScope`] 的注释：
    /// **row 0 是前线**，判据与 `pick_target` 同源。
    #[must_use]
    pub fn stat_pct(&self, is_front: bool, stat: StatKind) -> i16 {
        self.stats
            .iter()
            .filter(|(scope, s, _)| *s == stat && scope.hits(is_front))
            .map(|(_, _, pct)| *pct)
            .sum()
    }

    /// 把账落到一尊单位的属性上。
    ///
    /// # 为什么是乘区而不是加区
    ///
    /// 属性向量此刻已经过「原型 → 战技切出 → 装备 → 觉醒」四道，
    /// 天赋排在最后并**乘**上去，语义是"把你现在这套东西整体抬高 10%"。
    /// 若改成加在原型那一层，+10% ATK 会随装备一起被稀释，
    /// 后期抽到银档等于浪费一次升级——而银档正是最先抽到的那两张。
    ///
    /// 暴击率是唯一走加法的一项：它是绝对百分点（0%→8%），不是倍率。
    /// 混进乘区会变成 `0.0 × 1.08 = 0.0`，静默失效（`StatKind` 的注释写过同一件事）。
    pub fn apply(&self, stats: &mut tog_core::combat::Stats, is_front: bool) {
        let scale = |kind: StatKind| 1.0 + f32::from(self.stat_pct(is_front, kind)) / 100.0;
        stats.atk *= scale(StatKind::Atk);
        stats.mag *= scale(StatKind::Mag);
        stats.max_hp *= scale(StatKind::Hp);
        stats.def *= scale(StatKind::Def);
        stats.res *= scale(StatKind::Res);
        stats.atk_speed *= scale(StatKind::AtkSpeed);
        stats.crit_rate += f32::from(self.crit_pp);
    }

    /// 账上有没有东西。空账时调用方可以整段跳过属性运算。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stats.is_empty()
            && self.crit_pp == 0
            && self.faith_per_wave == 0
            && self.reroll_delta == 0
            && self.hand_delta == 0
    }
}

impl StatScope {
    /// 这一档是否命中某尊单位。
    ///
    /// 判据只有三个分支，但必须集中在这里：散在聚合与界面两处，
    /// 迟早会出现「界面预览按前排算、结算按全队算」的偏差。
    #[must_use]
    pub fn hits(self, is_front: bool) -> bool {
        match self {
            Self::All => true,
            Self::Front => is_front,
            Self::Back => !is_front,
            // 需要阵容上下文；`is_live` 已把它判成未实装，走到这里说明配置被判错。
            Self::SamePantheon => false,
        }
    }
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
    /// 神火上限。
    Flame,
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
    /// 神火上限。
    ///
    /// # 为什么这一条不是"神火 +N"
    ///
    /// 增益写在**上限**上而不是当前值上：当前火是会被打掉的资源，
    /// 起手多给 1 点只是"这一波多撑一次"；上限多 1 点则是**整局多一条容错**，
    /// 而且它与薪火体系连得上——上限涨了，添薪的上限也跟着涨。
    ///
    /// 反过来，代价那一侧刻意**不用** `FlameMax(-1)`：降上限在"火只剩 1 点"时
    /// 会把上限夹到 1 以下，等于把棋手变成一个随局势变化的变量。
    /// 想写代价就写别的轴，别在同一根轴上既加又减（`check_pilot` 会拦）。
    FlameMax(i8),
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
            Self::FlameMax(v) => i32::from(v),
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
            Self::FlameMax(_) => Axis::Flame,
        }
    }

    /// 这条改写是否已有代码消费它。
    ///
    /// # 为什么需要这个判据（2026-12-03 接线）
    ///
    /// `PilotEffect` 的 8 个变体里，除 `DeployCap` 外**全仓零消费者**——
    /// 也就是说四位棋手里有三位「只有收益没代价」或「只有代价没收益」。
    /// 契约测试数得出这个数，但数不出**为什么**没有落点：那时没有任何一处
    /// 声明过"这条到底接没接"。
    ///
    /// 判据与 `TalentEffect::is_live` 同源：**已经有人在读它**，
    /// 不是"某个字段能承接"。差别在于棋手多一条硬约束——
    /// 代价与收益必须**成对**实装，见 [`PilotCfg::live_axes`] 与 `check_pilot`。
    ///
    /// # 为什么 `FaithPct` 与 `GearSlotsPerGod` 明明能接却不接
    ///
    /// 两条都不是技术上做不到，而是**它们的另一半不在**：
    ///
    /// - `FaithPct(-30%)` 是苦修者的代价，它的收益是 `TagsPerGod(+1)`，
    ///   而词条槽至今只是一个显示用的数（`Grades::tag_slots`），
    ///   没有任何"词条真的挂上去"的系统。
    /// - `GearSlotsPerGod(-1)` 是游方僧的代价，收益是 `FreeSwapPerRoom(1)`，
    ///   而换位**本来就是免费的**——"每房间免费换位 1 次"描述的是一件
    ///   已经天天在发生的事，写出来等于没写。
    ///
    /// 只接这两条的代价侧，两位棋手就变成纯难度选项：玩家白扣三成香火，
    /// 换到一个谁也看不见的数字。那比"暂时不接"更糟——`DeployCap`
    /// 空转两轮时就是这个症状，而当时没有任何东西报错。
    #[must_use]
    pub fn is_live(self) -> bool {
        match self {
            // 已有落点：`tog-game` 装配体力、`upgrade_once` 读淬炼价。
            Self::DeployCap(_)
            | Self::StaminaStart(_)
            | Self::StaminaPerTurn(_)
            | Self::ReforgeFree
            | Self::FlameMax(_) => true,
            // 收薪火的口径（`Run::faith` 的百分比）还没定；
            // 词条槽 / 装备槽每神 / 免费换位依赖尚未建立的系统。
            Self::FaithPct(_)
            | Self::TagsPerGod(_)
            | Self::GearSlotsPerGod(_)
            | Self::FreeSwapPerRoom(_) => false,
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
            // 其余八条与人口无关。写成显式列举而不是 `_ => None`：
            // 将来加一条碰人口的效果时，编译器会在这里拦住我。
            Self::FaithPct(_)
            | Self::TagsPerGod(_)
            | Self::StaminaStart(_)
            | Self::StaminaPerTurn(_)
            | Self::GearSlotsPerGod(_)
            | Self::FreeSwapPerRoom(_)
            | Self::ReforgeFree
            | Self::FlameMax(_) => None,
        }
    }

    /// 这一条对**起手体力**的修正；不碰时返回 `None`。
    ///
    /// 守炉人的全部代价就是它（`StaminaStart(-4)`）：起手 8 → 4，
    /// 只够买一张牌。这条以前从没扣过，于是「前两回合更难」这个
    /// 唯一的难度设计点根本不存在（`docs/16 §3`）。
    #[must_use]
    pub fn stamina_start_delta(self) -> Option<i16> {
        match self {
            Self::StaminaStart(v) => Some(v),
            Self::FaithPct(_)
            | Self::TagsPerGod(_)
            | Self::DeployCap(_)
            | Self::StaminaPerTurn(_)
            | Self::GearSlotsPerGod(_)
            | Self::FreeSwapPerRoom(_)
            | Self::ReforgeFree
            | Self::FlameMax(_) => None,
        }
    }

    /// 这一条对**每回合体力**的修正；不碰时返回 `None`。
    ///
    /// 祭司的收益有一半在这里：+1/回合。它是"永远不空过一回合"那句
    /// 说明的全部机制内容——少接这一条，祭司就只是"起手多 3 点"，
    /// 而那笔钱在第 3 回合就花完了。
    #[must_use]
    pub fn stamina_per_turn_delta(self) -> Option<i8> {
        match self {
            Self::StaminaPerTurn(v) => Some(v),
            Self::FaithPct(_)
            | Self::TagsPerGod(_)
            | Self::DeployCap(_)
            | Self::StaminaStart(_)
            | Self::GearSlotsPerGod(_)
            | Self::FreeSwapPerRoom(_)
            | Self::ReforgeFree
            | Self::FlameMax(_) => None,
        }
    }

    /// 这一条对**神火上限**的修正；不碰时返回 `None`。
    ///
    /// 与人口、体力三条同形：收敛成一个入口，让新增效果必须在这里表态。
    /// 少了它，`FlameMax(+1)` 会变成一个"配置写了、审计数得出来、
    /// 但每局火还是 5 格"的空账——`DeployCap` 就这样空转过两轮。
    #[must_use]
    pub fn flame_max_delta(self) -> Option<i8> {
        match self {
            Self::FlameMax(v) => Some(v),
            Self::FaithPct(_)
            | Self::TagsPerGod(_)
            | Self::DeployCap(_)
            | Self::StaminaStart(_)
            | Self::StaminaPerTurn(_)
            | Self::GearSlotsPerGod(_)
            | Self::FreeSwapPerRoom(_)
            | Self::ReforgeFree => None,
        }
    }

    /// 这一条是否把淬炼变成免费。
    ///
    /// 只有 `ReforgeFree` 一个变体是布尔语义，所以返回 `bool` 而不是
    /// `Option<bool>`：调用方问的是"免费吗"，而这个问题的答案永远存在
    /// （没有这条效果时就是"不免费"）。
    #[must_use]
    pub fn is_reforge_free(self) -> bool {
        matches!(self, Self::ReforgeFree)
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
    /// 开局的一段引入（可多行）。`None` = 这位棋手没有开场白。
    ///
    /// # 为什么写在配置里而不是代码里
    ///
    /// 它是**文本**，和其他所有文案同源。写进 `main.rs` 的字面量，改一句话要重新
    /// 编译一次，而且没人会去那里找它。`serde(default)` 让它对老棋手透明：
    /// 不加这个字段的条目照常解析，等于"没有开场白"。
    ///
    /// 只有穿越者有。理由与 `docs/16 §3.1` 同：他是第一局唯一会出现的棋手，
    /// 也是唯一一个需要解释"你为什么在这里"的人。其余四位是这个世界本来就有的。
    #[serde(default)]
    pub intro: Option<String>,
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

    /// 这位棋手自带的全部改写（先代价、后收益）。
    ///
    /// 三个合计方法都走这一条：分开写三遍 `chain` 之后，
    /// 将来加第四个合计时漏掉 `gain` 那一侧不会报错，
    /// 症状是"代价生效了、收益没有"——正是本轮要修的那个病。
    fn effects(&self) -> impl Iterator<Item = PilotEffect> + '_ {
        self.cost.iter().chain(self.gain.iter()).copied()
    }

    /// 起手体力的净修正（已实装的部分）。
    ///
    /// 返回**增量**而不是最终值：基数是 `economy.ron` 的 `stamina.start`，
    /// 而这一层看不见那张表。在这里自己写一个默认基数，
    /// 就会出现"配置改到 8、棋手按 6 算"的双真源。
    #[must_use]
    pub fn stamina_start_delta(&self) -> i32 {
        self.effects()
            .filter_map(|e| e.stamina_start_delta())
            .map(i32::from)
            .sum()
    }

    /// 每回合体力的净修正（已实装的部分）。理由同上。
    #[must_use]
    pub fn stamina_per_turn_delta(&self) -> i32 {
        self.effects()
            .filter_map(|e| e.stamina_per_turn_delta())
            .map(i32::from)
            .sum()
    }

    /// 淬炼是否免费。任一条 `ReforgeFree` 都算数——
    /// 它没有"叠两层"的语义（免费不能再免费）。
    #[must_use]
    pub fn reforge_free(&self) -> bool {
        self.effects().any(PilotEffect::is_reforge_free)
    }

    /// 神火上限的净修正（已实装的部分）。
    ///
    /// 与三条体力/人口合计同形：基数是 `rooms.ron` 的
    /// `flame.initial + max_extra`，这里只给增量。
    /// 在配置里直接写成品数值会出现"rooms 改了、棋手没跟上"的双真源。
    #[must_use]
    pub fn flame_max_delta(&self) -> i32 {
        self.effects()
            .filter_map(|e| e.flame_max_delta())
            .map(i32::from)
            .sum()
    }

    /// 已实装的维度：`(代价那一侧, 收益那一侧)`。
    ///
    /// `check_pilot` 用它回答那个唯一要紧的问题——**两侧的实装程度是否相同**。
    /// 只接一侧的棋手不是"半成品"，是**骗局**：
    /// 只接代价 = 纯难度选项，只接收益 = 纯强化，两者都不是设计
    /// （见 `config/pilot.ron` 文件头第一条）。
    ///
    /// 未实装的条目**不进**集合。这不是遗漏：校验要问的是
    /// "有没有只接了一半的维度"，而不是"一共接了几条"。
    #[must_use]
    pub fn live_axes(&self) -> (Vec<Axis>, Vec<Axis>) {
        let pick = |src: &[PilotEffect]| -> Vec<Axis> {
            src.iter()
                .filter(|e| e.is_live())
                .map(|e| e.axis())
                .collect()
        };
        (pick(&self.cost), pick(&self.gain))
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
    /// 退回若干房的第一波，且不消耗神火。
    ///
    /// # 为什么这条与神火不是同一件事
    ///
    /// 神火是**输了才自动触发**的容错；这条是**玩家主动选**的时机。
    /// 差别落在"赢了但赢得很难看"这种情况：神火帮不了你（你没输），
    /// 而翻页可以——它买的是"把这一房重打一遍"的选择权，不是"多一条命"。
    ///
    /// # 为什么它仍是 Pending
    ///
    /// 退回之后，本房已结算过的波次会被**再打一遍**，香火于是二次入账。
    /// 要让它成立，`Run` 得记一份"本房起始香火 / 已得薪火"的快照，
    /// 退回时一并回滚——那份快照现在没有。见 `docs/18 §6.20.5`。
    RewindRoom {
        /// 退回几房。1 = 回到本房第一波。
        rooms: u8,
    },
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
    /// 自然经验（回合推进这条轨）。
    pub natural: NaturalXp,
    /// 六级表。
    pub levels: Vec<LevelCfg>,
    /// 四位棋手。
    pub pilots: Vec<PilotCfg>,
    /// 四个主动技。
    pub skills: Vec<SkillCfg>,
    /// 天赋三档。
    pub talents: TalentsCfg,
}

/// 自然经验的三个数与拍卖时点。
///
/// # 为什么这三条规则只能有一个出口
///
/// 策划案 §4.2 的规则 A 说得很直白：**拍卖回合只发 3，不发 1**，不是 4。
/// 这是本系统最容易写错的一处——只要有一个调用点把"回合基础经验"和
/// "拍卖奖励"当成两笔分别发放，就会变成 1+3。而它的症状是**玩家更快到 6 级**，
/// 看起来像配平偏松，不像 bug。
///
/// 所以三个数一起进来，由 [`NaturalXp::for_round`] 一个函数算出唯一答案，
/// 配置里不存在第二个加法点。
#[derive(Debug, Clone, Deserialize)]
pub struct NaturalXp {
    /// 第 1 回合发多少。策划案定为 0：开局必须是 Lv1 / 0 经验。
    pub first_round: u32,
    /// 普通回合（战斗结算）。
    pub battle: u32,
    /// 拍卖回合。**替换** `battle`，不是叠加。
    pub auction: u32,
    /// 哪几回合是拍卖回合（1 起）。
    pub auction_rounds: Vec<u8>,
}

impl NaturalXp {
    /// 第 `round` 回合的自然经验。`round` 从 1 起。
    ///
    /// 三个分支的**顺序**有意义：先判第 1 回合，再判拍卖。
    /// 反过来写（先判拍卖）会让"第 1 回合恰好是拍卖回合"这种配置
    /// 直接发 3 点——而开局经验必须是 0，否则"初始等级为 1"这句话
    /// 在下一回合就不成立了。
    ///
    /// `round == 0` 按第 1 回合处理：调用方漏传时宁可少发，不要多发。
    #[must_use]
    pub fn for_round(&self, round: u8) -> u32 {
        if round <= 1 {
            return self.first_round;
        }
        if self.auction_rounds.contains(&round) {
            return self.auction;
        }
        self.battle
    }

    /// 这一回合是不是拍卖回合。
    #[must_use]
    pub fn is_auction(&self, round: u8) -> bool {
        round > 1 && self.auction_rounds.contains(&round)
    }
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

    /// 某档还能抽的天赋（排除已拿的）。
    ///
    /// `Pending` **留在池子里**是设计，不是疏忽：
    /// 金档 9 条里只有 2 条已实装、彩档 5 条一条都没有。把它们滤掉，
    /// Lv4 的三选一会只剩两行候选、Lv6 会一张都抽不出来——
    /// 那等于用一个看不见的规则告诉玩家"你的升级没了"。
    /// 留着并在界面上标「未实装」，玩家至少知道自己选了什么、为什么没变化。
    #[must_use]
    pub fn talent_pool(&self, tier: TalentTier, taken: &[&str]) -> Vec<&TalentCfg> {
        self.talents
            .items
            .iter()
            .filter(|t| t.tier == tier && !taken.contains(&t.id.as_str()))
            .collect()
    }

    /// 把一局已拿的天赋聚合成一本账。
    ///
    /// 未知 id 会被跳过并 `debug_assert`：它的来源只可能是配置或存档，
    /// 两者都该在加载期对得上。release 下跳过而不是 panic，
    /// 是因为"少一条天赋"比"整局打不开"更能接受。
    ///
    /// 入参对 `AsRef<str>` 泛型，而不是写死 `&[&str]`：调用方手里有的是
    /// `Vec<String>`（`tog-game` 的 `Pilot::taken`），写死 `&[&str]` 会逼它
    /// 每次先拼一个临时 `Vec<&str>`——一次纯粹为了适配签名的堆分配。
    /// 测试里那些 `&["silver_forge"]` 字面量同样能进来，两边都不用改。
    #[must_use]
    pub fn talent_bonus<S: AsRef<str>>(&self, taken: &[S]) -> TalentBonus {
        let mut bonus = TalentBonus::default();
        for id in taken {
            let Some(t) = self.talents.items.iter().find(|t| t.id == id.as_ref()) else {
                debug_assert!(
                    false,
                    "天赋 id「{}」不在 pilot.ron：它不会生效，也没人会知道",
                    id.as_ref()
                );
                continue;
            };
            bonus.add(t.effect);
        }
        bonus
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
