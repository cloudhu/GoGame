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
    pub start_deck: Vec<StartCardCfg>,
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
    ///
    /// 这里只有自由文本，没有结构化枚举——因为**没有消费者**。
    /// 见文件头与 `docs/18` 断链表：等运行时建起来，第一件事是给它加枚举，
    /// 那时它一加就有读者，而不是现在写 18 个没人读的变体。
    pub desc: String,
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
}
