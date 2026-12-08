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
    /// 体力（局内唯一的动作面额）。
    pub stamina: StaminaCfg,
}

/// 一种货币。
#[derive(Debug, Clone, Deserialize)]
pub struct CurrencyCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 作用域。**这就是钱包层级**：InRun = 局内钱包，Meta = 局外钱包。
    pub scope: CurrencyScopeCfg,
    /// 是否构成一个钱包（存量 + 价格 + 选择权，三位一体）。
    ///
    /// 香火是 `false`：它有存量，但玩家不能决定怎么花，只能设定
    /// 自动分配比例。**没有选择权的资源不是钱包**，只是自动进度条。
    /// 它照样是"集中 vs 分散"唯一的长期旋钮，地位不因这个标记而下降。
    pub is_wallet: bool,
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
    /// 起手香火。
    ///
    /// 这是 `docs/05 §8` 的 C1「起香」在局内的落点。Demo 直接给满，
    /// 理由是低段等级曲线太缓（1→100 级只涨 61%），而敌人第一幕就涨 246%：
    /// 从 1 级硬啃前两房在数学上过不去，玩家会在"还没看懂规则"时先输掉。
    /// 局外天赋落地后，这个字段应当由天赋决定，而不是写死在配置里。
    pub start_faith: u32,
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
    /// 进度 → 神格的示例值。CI 用它核对公式与展示是否一致，
    /// 免得文档里一套数、公式算出另一套。
    pub examples: Vec<EssenceExampleCfg>,
    /// 局外钱包的消费清单。**这是唯一合法的 Meta 侧 sink**，
    /// 校验器据此判定"玩法向占比"与"外观不与强度抢钱"。
    pub sink: Vec<EssenceSinkCfg>,
    /// 结算倍率。
    pub modifiers: EssenceModifiersCfg,
}

/// 一条「进度 → 神格」示例。
#[derive(Debug, Clone, Deserialize)]
pub struct EssenceExampleCfg {
    /// 进度描述，如「幕一通关」。
    pub progress: String,
    /// 该进度应得的神格。
    pub essence: u32,
}

/// 一类局外消费。
#[derive(Debug, Clone, Deserialize)]
pub struct EssenceSinkCfg {
    /// 类别 id：unlock_pilot / talent_tree / inscription / skin。
    pub id: String,
    /// 条目数。
    pub count: u32,
    /// 单价（`talent_tree` 为均值）。
    pub unit_cost: u32,
    /// 该类总价。
    pub total: u32,
    /// 是否影响强度。外观类为 `false`，用于占比断言
    /// （玩法向 total 之和 / 全部 total >= 80%）。
    pub strength: bool,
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

/// 体力：局内钱包，也是唯一的动作面额。
///
/// 原「整备点」已于 v2 删除：它没有存量（每回合 1、不累积）、没有价格
/// （恒 1）、只回答"这回合能不能改"，属于行动闸门而非钱包。它的职责
/// 现在由 `card_cost` 承担 —— 买一张牌 3 点，就是"改一次阵容"的代价。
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
    /// 1 点体力换多少棋手经验（当前 1）。
    ///
    /// # 为什么这里只有一个数，而不是「一次买 X 点」的固定档
    ///
    /// 买经验是**补齐制**：一次付清当前等级的全额缺口，溢出作废。
    /// 固定档（"2 体力买 2 经验"）会让升级被拆成无感的碎片消费，
    /// 而"这笔体力买战力还是买等级"是本作唯一的公共投资决策
    /// （`docs/29 §3`）。所以这里只留一个汇率，档位由等级曲线决定。
    pub xp_per_energy: u32,
    /// 单局效果牌/天赋牌能额外注入的上限。
    ///
    /// 存在理由是体力账必须闭合：基础投放 74 点只能买 14 张牌，
    /// 而一局平均只有 24 抽。注入 24（= 8 张）后买卡上限逼近抽数，
    /// 再往上加钱也买不到东西 —— 这个上限由抽数决定，不是拍的。
    pub inject_cap: u32,
    /// 卡牌栏格数。
    pub hand_slots: u8,
}
