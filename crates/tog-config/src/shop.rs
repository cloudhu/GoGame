//! `config/shop.ron`：阶位概率、类别权重、牌池、保底、效果牌内容。
//!
//! # 为什么阶位表在这里，而阶位上限在 `pilot.ron`
//!
//! 两者是同一件事的两个投影，但形态不同：
//!
//! - `pilot.ron` 的 `rank_cap` 是**一个数字**：这一级最高能出几阶。
//!   它被棋手层直接读（HUD 要显示），所以属于棋手。
//! - 本文件的 `rank_table` 是**一整行分布**：1–6 阶各占多少。
//!   它只在掷骰子时被读，所以属于商店。
//!
//! 一个数写在两处就会漂，所以 `check_shop` 断言
//! **每行最高的非零列 == 该级的 `rank_cap`**——两边必须互相印证，
//! 只写一边的数字都是装饰。

use serde::Deserialize;

use crate::combat::ProtoKeyCfg;
use crate::factions::{GodCfg, PantheonCfg};

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct ShopFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 阶位概率表，行 = 棋手等级。
    pub rank_table: Vec<RankRowCfg>,
    /// 类别权重表，行 = 棋手等级。
    pub category_table: Vec<CategoryRowCfg>,
    /// 牌池规则。
    pub pools: PoolsCfg,
    /// 起手卡组。空棋盘 + 这几张牌，就是试玩版的起手局面。
    ///
    /// 2026-12-03 起默认是**空**：起手英雄牌全部让位给 [`Self::start_gear`]。
    /// 保留字段是因为它仍是"起手指定某几尊神"的唯一表达。
    pub start_deck: Vec<StartCardCfg>,
    /// 起手发几张**随机装备牌**。
    ///
    /// 默认 0（`serde(default)`）：旧存档/旧测试夹具不写这个字段时，
    /// 行为与改动前完全一致——这是"新增字段不许改既有语义"的落地方式。
    ///
    /// 与 `start_deck` 是**并列**而不是互斥：两者相加才是起手牌总数。
    /// 写成互斥会让"三件装备 + 一对同名"这种组合表达不出来，
    /// 而它恰好是下一轮最可能想试的开局。
    #[serde(default)]
    pub start_gear: u8,
    /// 保底规则。
    pub pity: PityCfg,
    /// 十八张效果牌。
    pub effects: Vec<EffectCardCfg>,
}

/// 起手卡组的一项：定位一尊神，给若干张。
///
/// # 为什么按「阵营 + 角色位」而不是写神名
///
/// 写 `"关胜"` 会把起手卡组焊死在某一尊神上：改名、换阵容、做多形态时，
/// 这里不会报错，只会静默失效（找不到就跳过），而症状是"起手只有两张牌"。
/// 用角色位表达的是**设计意图**——"三系核心，其中一系给两张"——
/// 它对配置改名免疫，也让校验能真正检查"这个角色位存在吗"。
///
/// # 为什么还要加 `rank` / `proto`（U9）
///
/// 二元定位在 30 尊的时代够用：一行 6 尊、每原型各 1 尊，`(行, 角色位)`
/// 基本能指到唯一一尊。108 尊入池之后不成立了——金行有 **19 尊 `Tactic`**，
/// 而 `god_by_role` 取的是配置顺序里的第一个，按阶位降序排就是 5 阶的卢俊义。
/// 于是"起手给一张一阶前排"这种需求根本表达不出来，只能被迫接受 5 阶。
///
/// 两个收窄条件都在用，不是为了对称：
/// - 金行的两个 `Support`（朱仝 2 阶 / 燕青 1 阶）**同原型**，只能靠 `rank` 分开；
/// - 一阶的三个 `Tactic`（鲁智深坦克 / 武松刺客 / 石秀战士）**同阶位**，只能靠 `proto` 分开。
///
/// 少任何一个，要么指不到人，要么又变回"取配置里的第一个"。
///
/// # 不唯一的定位是错误，不是"取第一个"
///
/// 收窄到只剩一尊由 `check_shop` 在**加载期**保证（见 `candidates`）。
/// 允许静默取第一个，等于把"策划以为配的是石秀、实际拿到卢俊义"
/// 变成一条永远不报的错——那正是这次要修的东西。
#[derive(Debug, Clone, Deserialize)]
pub struct StartCardCfg {
    /// 阵营 id（`factions.ron` 的 `pantheons[].id`）。
    pub pantheon: String,
    /// 角色位：`Core` / `Support` / `Tactic`。
    pub role: String,
    /// 阶位收窄（1..=5）。`None` 表示不限。
    #[serde(default)]
    pub rank: Option<u8>,
    /// 原型收窄。`None` 表示不限。
    #[serde(default)]
    pub proto: Option<ProtoKeyCfg>,
    /// 张数。≥ 1，合计不超过手牌格数。
    pub count: u8,
}

impl StartCardCfg {
    /// 本项在该行里能匹配到的**全部**神祇，按配置顺序。
    ///
    /// 这是定位逻辑的**唯一实现**：`check_shop` 用它证明"恰好一尊"，
    /// `fill_start_deck` 与量具用它取人。三处各写一遍 `filter` 的后果不是报错，
    /// 是校验说"唯一"而填充取到了另一尊——两个函数都自认正确。
    #[must_use]
    pub fn candidates<'a>(&self, pantheon: &'a PantheonCfg) -> Vec<&'a GodCfg> {
        pantheon
            .gods
            .iter()
            .filter(|g| g.role == self.role)
            .filter(|g| self.rank.is_none_or(|r| g.rank == r))
            .filter(|g| self.proto.is_none_or(|p| g.proto == p))
            .collect()
    }

    /// 定位条件的人话形式，供报错用。
    ///
    /// 报错信息里必须有它：只说"定位不唯一"而不说定位条件，
    /// 策划得回去翻 `shop.ron` 才知道是哪一项。
    #[must_use]
    pub fn locator(&self) -> String {
        let mut out = format!("{} / {}", self.pantheon, self.role);
        if let Some(r) = self.rank {
            out.push_str(&format!(" / {r} 阶"));
        }
        if let Some(p) = self.proto {
            out.push_str(&format!(" / {p:?}"));
        }
        out
    }
}

/// 阶位概率表的一行。
#[derive(Debug, Clone, Deserialize)]
pub struct RankRowCfg {
    /// 棋手等级 1..=6。
    pub level: u8,
    /// 1–6 阶各自的百分比。长度必须是 6，合计必须是 100。
    pub ranks: Vec<u32>,
}

impl RankRowCfg {
    /// 行和。
    #[must_use]
    pub fn sum(&self) -> u32 {
        self.ranks.iter().sum()
    }

    /// 最高可用阶（最高的非零列，1 基）。全零时返回 0。
    ///
    /// 这是与 `pilot.ron` 的 `rank_cap` 对账的那个量。
    #[must_use]
    pub fn max_rank(&self) -> u8 {
        let mut hi = 0u8;
        for (i, pct) in self.ranks.iter().enumerate() {
            if *pct > 0 {
                hi = u8::try_from(i + 1).unwrap_or(u8::MAX);
            }
        }
        hi
    }
}

/// 类别权重表的一行。
#[derive(Debug, Clone, Deserialize)]
pub struct CategoryRowCfg {
    /// 棋手等级 1..=6。
    pub level: u8,
    /// 英雄。
    pub hero: u32,
    /// 装备。
    pub gear: u32,
    /// 效果。
    pub effect: u32,
    /// 天赋。恒为 0——天赋走升级三选一，不走商店。
    pub talent: u32,
}

impl CategoryRowCfg {
    /// 行和。
    #[must_use]
    pub fn sum(&self) -> u32 {
        self.hero + self.gear + self.effect + self.talent
    }

    /// 按类别下标取值（0 英雄 / 1 装备 / 2 效果 / 3 天赋）。
    #[must_use]
    pub fn weight(&self, category: CardKindCfg) -> u32 {
        match category {
            CardKindCfg::Hero => self.hero,
            CardKindCfg::Gear => self.gear,
            CardKindCfg::Effect => self.effect,
            CardKindCfg::Talent => self.talent,
        }
    }
}

/// 牌的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum CardKindCfg {
    /// 英雄牌（神祇）。
    Hero,
    /// 装备牌。
    Gear,
    /// 效果牌。
    Effect,
    /// 天赋牌。当前概率恒为 0，只是把空位写出来。
    Talent,
}

impl CardKindCfg {
    /// 全部分类，顺序与 `category_table` 的四列一致。
    pub const ALL: [Self; 4] = [Self::Hero, Self::Gear, Self::Effect, Self::Talent];

    /// 中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Hero => "英雄",
            Self::Gear => "装备",
            Self::Effect => "效果",
            Self::Talent => "天赋",
        }
    }
}

/// 装备牌的来源档。
///
/// 1–2 阶出基础件，3–4 阶出 T2 成装，5–6 阶出 T4 成装（`docs/16 §5.2`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum GearSourceCfg {
    /// 六种基础件。
    Material,
    /// 已铸的 T2 成装（方向固定，比自铸少 15% 属性）。
    T2,
    /// 已铸的 T4 成装。
    T4,
}

/// 牌池规则。
#[derive(Debug, Clone, Deserialize)]
pub struct PoolsCfg {
    /// 每尊神本局最多持有几张（手牌 + 场上）。
    ///
    /// 英雄牌不做物理池：32 × 3 = 96 张的池子，一局抽 60 次都见不了底，
    /// 存在不可感知的池子就是纯负债。持有上限给出同样的约束，可解释性高得多。
    pub hero_hold_cap: u8,
    /// 商店阶位换算的个人等级：每阶给几级（1 阶 = 1×此值）。
    ///
    /// 与 `same_name_levels` 同为"个人等级"的来源，区别是阶位是买牌时自带的，
    /// 合成是玩家主动刷出来的。两者都不走香火，所以不会被全队普涨稀释。
    pub rank_levels: u16,
    /// 同名卡打出去 = 该神加几级。
    pub same_name_levels: u16,
    /// 同名卡本局最多叠几次。**叠满的那一张同时触发觉醒**。
    ///
    /// 「叠满即觉醒」是本作对万象棋「4 张同名 = 1 本体 + 3 次合成」的对应实现：
    /// 万象棋的觉醒点是第 3 次合成，本作的叠加上限也是 3，两个数天然重合，
    /// 所以不再单独给一个 `awake_at` 字段去制造"两个数必须一致"的额外不变量。
    pub same_name_max_stacks: u8,
    /// 觉醒后的面板乘区。作用在开战时的战斗属性上，不进等级。
    ///
    /// 万象棋的觉醒主收益是「卡面词条效果翻倍」，而本作的词条系统（`factions.ron`
    /// 的 `tags`）目前只有配置、没有战斗结算——把"词条翻倍"写进代码只会得到
    /// 一条永远进不来的分支。所以这一轮只兑现**真实生效**的那一半：
    /// 面板乘区。词条那一半的接口留在 `docs/16 §4.5.4`，等词条落地再接线。
    pub awake_pv_mult: f32,
    /// 每种基础件的库存。
    pub material_stock: u8,
    /// 每件 T2 成装的库存。
    pub t2_gear_stock: u8,
    /// 每件 T4 成装的库存。
    pub t4_gear_stock: u8,
    /// 1–6 阶各出哪种装备。长度必须是 6。
    pub gear_by_rank: Vec<GearSourceCfg>,
    /// 效果牌三档（1–2 / 3–4 / 5–6）每种张数。长度必须是 3。
    pub effect_stock: Vec<u8>,
    /// 累计几次**合成**换一张锦囊牌。
    ///
    /// 数的是合成动作（打出一张同名牌 +1，第一张本体不算），跨英雄累加。
    /// 0 表示关闭——`check_shop` 不允许，因为那等于把这条机制删掉，
    /// 而配置里留一个 0 会让人以为它还在。
    pub pact_need: u8,
    /// 教学货架的窗口：前几波固定把一张"打出去就能合成"的牌钉在货架第一格。
    ///
    /// # 它补的是哪一段
    ///
    /// 起手不再发英雄牌之后，第 2 波那句"教「并（合成）」"就落空了——
    /// 同名只能等货架随机刷，而 Lv1 商店只出 1–2 阶、随机撞上同名的概率
    /// 低到一局可能一次都没有。玩家于是会得出"这游戏没有合成"的结论，
    /// 而合成恰好是这一轮新加的核心（3 次合成换一张锦囊）。
    ///
    /// # 三条停止条件
    ///
    /// 教学的目的只有一个：**让第一次合成发生**。所以它同时受三条约束，
    /// 任一成立就停：波数超出窗口、本局已经合成过、手里已经有可打的那张。
    /// 只写第一条的话，一个"就是不想合"的玩家会被塞满整局；
    /// 只写第二条的话，前三波里他可能一直在买别的。
    ///
    /// 0 表示关闭。默认用 `0` 而不是 `3`，是为了让不写这个字段的旧夹具
    /// 行为完全不变——教学货架会改动货架内容，那不该是"没配置就有"的效果。
    #[serde(default)]
    pub tutor_waves: u8,
}

impl PoolsCfg {
    /// 某阶位出哪种装备（1 基）。
    #[must_use]
    pub fn gear_source(&self, rank: u8) -> Option<GearSourceCfg> {
        self.gear_by_rank
            .get(usize::from(rank).checked_sub(1)?)
            .copied()
    }

    /// 某档效果牌每种几张（1 基）。
    #[must_use]
    pub fn effect_per_copy(&self, bracket: u8) -> Option<u8> {
        self.effect_stock
            .get(usize::from(bracket).checked_sub(1)?)
            .copied()
    }
}

/// 保底规则。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PityCfg {
    /// 连续几次刷新无本命阵营牌后强制一张。0 表示关闭。
    pub pantheon_misses: u8,
    /// 连续几波未出当前最高可用阶后强制一张。0 表示关闭。
    pub rank_drought_waves: u8,
    /// 同一次刷新内是否禁止重名、重类。
    pub no_dupe_within_refresh: bool,
}

/// 一张效果牌真正会做的事。
///
/// # 为什么 2026-12-03 才出现
///
/// 在这之前 `EffectCardCfg` 只有 `desc` 一句自由文本，全仓零消费者——
/// 也就是说 18 张效果牌**从来没有生效过任何一张**，它们只是配置里的一段话。
/// 锦囊牌（`docs/16 §4.5.4` 里被明确标成"不做"的那一条）要来兑现，
/// 就必须先把"这张牌做什么"变成类型，否则"开出一张效果牌"只是发一张纸条。
///
/// # 为什么只有这六种
///
/// 判据与 `TalentEffect::is_live` 同源：**有没有落点**，不是"字段能不能装"。
/// 有一条共同的形状——**不需要选目标**。需要目标的（`gear_refine` 选哪件、
/// `grade_up` 选哪尊、`revive` 选哪位阵亡者）一律留空：
///
/// > 一张"开出来之后要玩家再点一次才算数"的牌，在一个已经有七种点击语义的
/// > 界面上，最可能的结局是玩家不知道自己还有一步没做。
///
/// 带目标的形态等"效果牌统一的目标选择器"建起来再放进来，那时它们一加就有读者。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum EffectKind {
    /// 立即加香火。`Run` 里 `faith` 是累计值，只增不减。
    Faith(u32),
    /// 立即加淬炼石（`Forge::stones`）。
    Stone(u8),
    /// 立即加体力，**可超上限**。
    ///
    /// 与 `BorrowStamina` 同一条理由：超上限是一次性的窗口，
    /// 夹到上限等于"我给了你 6 点，但你只能拿到 2 点"，而且不报错。
    Stamina(u32),
    /// 本局手牌槽 +N（`Hand.slots` 会真的变长）。
    HandSlot(u8),
    /// 立即到手一件随机成装，阶位由参数给定。
    Gear(u8),
    /// 立即获得一张随机英雄牌（按当前阶位表，直接进手牌）。
    RecruitHero,
    /// 立即加棋手经验（`docs/29 §7`）。
    ///
    /// 与 [`Self::Stamina`] 是两条不同的路：体力是**买**经验的钱，
    /// 这张牌是**直接**给经验。区别在决策面上——体力那张要玩家
    /// 在"买牌 / 买等级"之间挪预算，这张是货架替他把预算换成了等级。
    ///
    /// 走 `Pilot::gain_xp`，所以它会触发升级返还（朱武 / 天赋），
    /// 也会排天赋三选一。不走的话，这张牌就是一条绕过所有升级后果的捷径。
    Xp(u32),
}

impl EffectKind {
    /// 它会不会真的改动某个数。
    ///
    /// 现在恒为 `true`——这个变体只装"已经有落点"的效果。
    /// 保留这个方法是为了让**将来**放进来一条待接线的效果时，
    /// 有地方表态，而不是靠读者相信注释。
    #[must_use]
    pub fn is_live(self) -> bool {
        true
    }
}

/// 一张效果牌。
#[derive(Debug, Clone, Deserialize)]
pub struct EffectCardCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 档位：1 = 1–2 阶，2 = 3–4 阶，3 = 5–6 阶。
    pub bracket: u8,
    /// 效果说明。
    pub desc: String,
    /// 真正的效果。`None` 表示这张牌还没接线。
    ///
    /// # 为什么要写成 `Option` 而不是把没接的全删掉
    ///
    /// 删掉会让配置失去"设计意图"这一层：那 12 条写着"重抽图腾""词条槽 +1"，
    /// 它们指向的是**还没建的系统**，不是写错的内容。留着 + 不放进开奖池，
    /// 等于把待办写在配置里而不是注释里；删掉就等于忘掉。
    ///
    /// `check_shop` 会断言**每一档至少有一张** `effect.is_some()`——
    /// 否则某个档位的锦囊会开出一张空牌。这条不是防手滑：
    /// bracket 是随玩家等级走的，第三档没牌时只有升到 Lv5 才会发现。
    #[serde(default)]
    pub effect: Option<EffectKind>,
}

impl EffectCardCfg {
    /// 该牌的阶位区间（1 基闭区间）。
    #[must_use]
    pub fn rank_range(&self) -> (u8, u8) {
        match self.bracket {
            1 => (1, 2),
            2 => (3, 4),
            _ => (5, 6),
        }
    }

    /// 该档每种几张。
    #[must_use]
    pub fn per_copy(&self, pools: &PoolsCfg) -> u8 {
        pools.effect_per_copy(self.bracket).unwrap_or(0)
    }

    /// 这张牌开出来之后会不会真的发生什么事。
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.effect.is_some_and(EffectKind::is_live)
    }
}

impl ShopFile {
    /// 某等级（1 基）的阶位分布。
    #[must_use]
    pub fn rank_row(&self, level: u8) -> Option<&RankRowCfg> {
        self.rank_table.iter().find(|r| r.level == level)
    }

    /// 某等级（1 基）的类别权重。
    #[must_use]
    pub fn category_row(&self, level: u8) -> Option<&CategoryRowCfg> {
        self.category_table.iter().find(|r| r.level == level)
    }

    /// 某档位的效果牌。
    pub fn effects_of(&self, bracket: u8) -> impl Iterator<Item = &EffectCardCfg> {
        self.effects.iter().filter(move |e| e.bracket == bracket)
    }

    /// 某档位**会真的生效**的效果牌。锦囊的开奖池只认这一份。
    ///
    /// 单独一个方法而不是在调用方 `.filter(|e| e.is_live())`：
    /// 开奖池是这个机制唯一"发牌"的地方，把筛选取在调用方，
    /// 就等于允许将来第二个调用方忘了筛——症状是"开出一张什么都没发生的牌"。
    pub fn live_effects_of(&self, bracket: u8) -> impl Iterator<Item = &EffectCardCfg> {
        self.effects_of(bracket).filter(|e| e.is_live())
    }
}
