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
    /// 棋手血量规则。
    pub life: LifeCfg,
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
    /// 这类房会给什么。
    ///
    /// # 这个字段曾经是死数据
    ///
    /// `rooms.ron` 的每个房型都写了 `grants: [Faith, BasicGearForge]`，
    /// 而 `RoomTypeCfg` 里没有这一项——serde 忽略未知字段，于是
    /// "战斗房给基础件、精英房给成装、事件房给词条"这些设计意图
    /// 从来没有一行代码读过。装备零入口的直接原因就在这里：
    /// 装备的获取入口不是没写，是**写了但没人读**。
    ///
    /// 补建模之后每一条都必须有消费者，或是 [`GrantCfg::is_wired`]
    /// 明确列为"未接线"。`check_rooms` 会拦，理由见那个函数的注释。
    pub grants: Vec<GrantCfg>,
    /// 奖励。
    pub reward: RewardCfg,
    /// 选择理由。
    pub why_choose: String,
    /// 错过的代价。
    pub miss_out: String,
}

/// 一类房给什么。与 `rooms.ron` 的 `grants` 数组一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum GrantCfg {
    /// 香火。**由 `economy.ron` 投放**，这里只是声明，不重复给。
    Faith,
    /// 基础件：拿到后由玩家定向铸造。
    BasicGearForge,
    /// 已成装：跳过铸造直接穿。
    AdvancedGear,
    /// 淬炼石。**由 `economy.ron` 投放**，这里只是声明。
    ForgeStones,
    /// 带诅咒的成装（`docs/04 §5` 的负和件）。
    CursedGear,
    /// 一张神祇牌。
    God,
    /// 一个词条。
    Tag,
    /// 可以用体力购买（商店）。
    BuyWithStamina,
    /// 献祭换全队等级。
    AltarSacrifice,
    /// 三选一神祇（神谕房）。
    GodChoice3,
}

impl GrantCfg {
    /// 全部取值，按枚举声明顺序。
    ///
    /// 存在的理由是"清单要稳定"：[`crate::Config::unwired_grants`] 的返回顺序
    /// 若跟着房型遍历顺序走，删掉一个房型就会让一条断言红——
    /// 而那次删除跟"哪个产出没接线"毫无关系。把顺序钉在这里，
    /// 断言只对内容敏感。
    pub const ALL: [Self; 10] = [
        Self::Faith,
        Self::BasicGearForge,
        Self::AdvancedGear,
        Self::ForgeStones,
        Self::CursedGear,
        Self::God,
        Self::Tag,
        Self::BuyWithStamina,
        Self::AltarSacrifice,
        Self::GodChoice3,
    ];

    /// 这一类产出在当前代码里**有没有消费者**。
    ///
    /// # 为什么要一张显式的表，而不是"实现了就自然有"
    ///
    /// 这张表就是 `docs/18` 那份断链清单的机器可读版本。没有它，
    /// 补一个字段的人无法回答"我现在补的这条到底算不算接上了"——
    /// 而"看起来接上了、其实没人读"正是这一版反复撞的那堵墙
    /// （`standing_pool` 被当白值用、`grants` 躺了两个 schema）。
    ///
    /// 返回 `false` 不是错误，是**声明**：`check_rooms` 会要求
    /// 未接线的项数与 `docs/18` 的债务表对得上，于是"实现了一部分却忘了
    /// 改这张表"会红——那正是最容易发生的事。
    #[must_use]
    pub fn is_wired(self) -> bool {
        match self {
            // 香火与淬炼石走 `economy.ron` 的 `room_rewards`，
            // 这里只是把它写在了房型上——两处必须一致，`check_rooms` 会验。
            Self::Faith | Self::ForgeStones => true,
            // 2026-12-03 接通：战斗/精英房掉基础件，整备页可定向铸造。
            Self::BasicGearForge => true,
            // 以下六项在 `tog-game` 里仍是零消费者。列出来是为了让
            // "还差什么"有一个可数的答案，而不是每次都要 grep 一遍。
            Self::AdvancedGear
            | Self::CursedGear
            | Self::God
            | Self::Tag
            | Self::BuyWithStamina
            | Self::AltarSacrifice
            | Self::GodChoice3 => false,
        }
    }

    /// 中文名，日志与面板用。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Faith => "香火",
            Self::BasicGearForge => "基础件",
            Self::AdvancedGear => "成装",
            Self::ForgeStones => "淬炼石",
            Self::CursedGear => "诅咒成装",
            Self::God => "神祇",
            Self::Tag => "词条",
            Self::BuyWithStamina => "体力购买",
            Self::AltarSacrifice => "献祭",
            Self::GodChoice3 => "神祇三选一",
        }
    }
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
///
/// # 神火是"预算"，薪火是"收入"
///
/// 在薪火落地之前，神火只有一个方向：起手 3 点、输了烧 1 点、烧完止步。
/// 那不是一个资源，是一根引信——玩家对它唯一的操作是"省着用"，
/// 而"省着用"不是一个决策，只是忍耐。
///
/// 薪火（`ember`）补上了另一半：整备时铸件与升阶会攒柴，
/// 攒够就能"添薪"换回 1 点神火。于是神火第一次有了**收入端**，
/// 玩家也第一次需要在"这一房多升一阶"和"下一房能多试一次"之间选。
///
/// 上限（[`FlameCfg::cap`]）是这套机制不失控的**唯一**保证：
/// 没有它，添薪就等于取消失败，第一局可以靠反复重打推平全图。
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
    /// 上限比起手值多几点。
    ///
    /// 这个数直接决定"第一局的地图有多长"：每多 1 点，就多一次
    /// 「敌 −15% 重打」。取 2 是按 `docs/22 §8` 反推的——
    /// 幕三 BOSS 从 1277 连降 5 次是 566，而玩家在房 13 前约 487，
    /// **仍然打不过**。取 3 就会打穿，整张难度曲线作废。
    pub max_extra: u8,
    /// 一次添薪要多少薪火。
    pub ember_per_ignite: u8,
    /// 铸一件成装给几点薪火。
    pub ember_on_forge: u8,
    /// 装备升一阶给几点薪火。高于铸造，因为升阶要花淬炼石。
    pub ember_on_tier_up: u8,
    /// 场上有"核心"（`role: Core`）上阵时，每次整备额外给几点。
    ///
    /// 这是从万象棋的日落海借来的形：那个阵营的整备动作会喂养
    /// 场上的核心，核心再把它分给全队。这里只借"核心放大整备收益"
    /// 这一层——它让"上谁"多一条与数值无关的理由。
    pub ember_core_bonus: u8,
    /// 神火已满时，一次添薪折成多少香火。
    ///
    /// 必须给一个出口：火满之后薪火如果只是堆着，玩家每次升阶都会
    /// 看到一条不再动的进度条，而那会被读成"这个系统坏了"。
    pub ember_to_faith: u32,
    /// 一次助燃要多少薪火：把薪火直接烧成**一件成装**（免基础件、免体力）。
    ///
    /// # 为什么薪火需要第二个出口
    ///
    /// 只有添薪一个出口时，每次攒够 5 点薪火都只有一个答案——
    /// 存成火。玩家没有"现在花掉"这个选项，于是薪火仍然是
    /// 一条自动流水线：整备产柴、够了就点，决策只在"什么时候按 H"。
    ///
    /// 助燃给了第二个答案：**烧一件装备出来**。它对应万象棋日落海
    /// 核心能量的另一半——那套机制里，核心既可以把能量存着保命，
    /// 也可以在开战时分给全队换战力。只有两个出口都存在，
    /// "存还是花"才是一个真选择。
    ///
    /// # 为什么必须 ≥ `ember_per_ignite`
    ///
    /// 装备是**永久**的，容错是**一次性**的。战力比保险便宜时，
    /// 所有人都会先烧装备，添薪变成没人按的按钮——两个出口里
    /// 死掉一个，比只有一个出口更糟（它看起来像有选择）。
    /// `check_rooms` 会拦这个关系。
    pub ember_per_burn: u8,
}

impl FlameCfg {
    /// 神火上限（起手 + 可涨的额度）。
    #[must_use]
    pub fn cap(&self) -> u8 {
        self.initial.saturating_add(self.max_extra)
    }

    /// 一次整备动作给多少薪火。
    ///
    /// `core_on_board` 是"场上有核心上阵"。把三个数收在一个函数里，
    /// 是为了让实机与量具调同一个式子——两边各写一遍的话，
    /// "自动路径少算核心加成"这种偏差不会报错，只会让两边的曲线慢慢分开。
    #[must_use]
    pub fn ember_for(&self, kind: EmberAction, core_on_board: bool) -> u8 {
        let base = match kind {
            EmberAction::Forge => self.ember_on_forge,
            EmberAction::TierUp => self.ember_on_tier_up,
        };
        if core_on_board {
            base.saturating_add(self.ember_core_bonus)
        } else {
            base
        }
    }
}

/// 会产薪火的整备动作。
///
/// **只列两类，不是省事。** 买牌、买经验、刷新也能花体力，但它们
/// 与"火"没有关系：薪火的叙事是炉火，只有进炉的动作（铸件、升阶）
/// 才添柴。若把它们也算进来，薪火就退化成"体力消耗的副产物"，
/// 而体力本来就要花——那样它是一笔自动发放的补贴，不是一个选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmberAction {
    /// 铸一件成装。
    Forge,
    /// 装备升一阶。
    TierUp,
}

/// 神火归零结果。目前只有"结束本局"。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum RunEndCfg {
    /// 结束本局。
    RunEnd,
}

/// 棋手血量：单局真正的"命"。
///
/// # 它和神火分别回答什么
///
/// 神火是**重打预算**：烧 1 点，退回本房第一波、敌人按庇佑打折。
/// 血量是**命**：每输一波扣一截，扣到 0 这一局就彻底结束。
/// 在此之前只有神火一个时钟，于是"还能挨几下"和"还能重打几次"是同一件事——
/// 玩家读完一次失败就同时失去了两种东西，而画面上只少了一个圈。
///
/// 分开之后：**神火决定"这次能不能翻盘"，血量决定"还能耗多久"**。
/// 没火也能重打（只是没有折扣），那条路会一路掉血——那是玩家自己选的
/// 死亡螺旋，不是系统替他判的死刑。
///
/// # 伤害为什么与敌方剩多少血有关
///
/// 固定扣血会让"惨败"和"差一口气"变成同一件事。按敌方残余血量比折算之后，
/// 打掉敌人八成血再倒下只扣一点点，"被满编碾压"才是重创——
/// 于是"输了这一波"不再是一个二元事件，玩家能读出自己离赢有多远。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct LifeCfg {
    /// 起手血量，同时也是上限。
    pub max: u32,
    /// 输一波至少扣多少（敌方全灭在我方之前的极端情形也不该白输）。
    pub loss_base: u32,
    /// 敌方**残余血量比**每 100% 再扣多少。
    ///
    /// 单次伤害 = `loss_base + round(loss_per_foe_hp × 敌方残余血量比)`，
    /// 落在 `[loss_base, loss_base + loss_per_foe_hp]` 之间。
    pub loss_per_foe_hp: u32,
}

impl LifeCfg {
    /// 这一下输掉要扣多少血。`foe_hp_ratio` 是敌方剩余血量比（0..=1）。
    ///
    /// 不夹 `foe_hp_ratio` 的上界：它是 `Battle::hp_ratio` 的输出，
    /// 而那已经 clamp 过了。这里再夹一次会让"两处都夹、夹的方向不同"
    /// 变成一条永远测不到的分支。
    #[must_use]
    pub fn damage_for(&self, foe_hp_ratio: f32) -> u32 {
        let extra = (self.loss_per_foe_hp as f32 * foe_hp_ratio.max(0.0)).round();
        // `as u32` 在负数上是未定义行为式的饱和（Rust 定义为 0），
        // 但显式写出来更好读：这里只接受非负。
        let extra = if extra > 0.0 { extra as u32 } else { 0 };
        self.loss_base.saturating_add(extra)
    }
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
