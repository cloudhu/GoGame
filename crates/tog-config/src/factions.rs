//! `config/factions.ron`：8 阵营、11 词条、8 流派、双子共鸣、掉落权重与节奏。
//!
//! 未建模的字段（`opposition` / `faction_passives` / `boss_resistance` /
//! `scouting`）目前没有代码消费。serde 默认忽略未知字段，
//! 所以它们仍留在文件里给策划看，等实现到那一层再加类型——现在建模等于写死一堆
//! 没人读的结构体，反而增加维护面。
//!
//! `dual_resonance` 例外：卡面要显示"这尊神和谁共鸣"，它是玩家看得见的字段，
//! 所以已经建模（[`DualResonanceCfg`]）。

use serde::Deserialize;

use crate::combat::ProtoKeyCfg;

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct FactionsFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 8 个阵营。
    pub pantheons: Vec<PantheonCfg>,
    /// 11 个词条。
    pub tags: Vec<TagCfg>,
    /// 8 个流派。
    pub loadouts: Vec<LoadoutCfg>,
    /// 双子共鸣（两阵营配对）。
    pub dual_resonance: Vec<DualResonanceCfg>,
    /// 掉落权重。
    pub drop_weights: DropWeightsByRoomCfg,
    /// 掉落节奏。
    pub drop_pacing: DropPacingCfg,
    /// 阵营锁定参数。
    pub faction_lock: FactionLockCfg,
}

impl FactionsFile {
    /// 某阵营参与的双子共鸣。没有配对时返回 `None`（8 阵营里必然有，但别假定）。
    #[must_use]
    pub fn resonance_of(&self, pantheon: &str) -> Option<&DualResonanceCfg> {
        self.dual_resonance
            .iter()
            .find(|r| r.pair.iter().any(|p| p == pantheon))
    }

    /// 某阵营的**本命词条**：`native` 指向本阵营，且乘法维度与阵营一致的那一条。
    ///
    /// 为什么要"维度一致"这一条件：儒的本命词条有两条（供奉 / 礼序），
    /// 供奉是通用词条（任何神系都要烧香），礼序才是儒"站对位置越站越强"的那个机制。
    /// 卡面上写"供奉"会让玩家以为儒的核心是通用操作——错的是信息，不是数值。
    /// 维度对不上时（例如阿萨的 Reuse 没有专属词条）回落到第一条本命词条，
    /// 宁可写一条不够精确的，也不要在卡面上留白。
    #[must_use]
    pub fn native_tag(&self, pantheon: &PantheonCfg) -> Option<&TagCfg> {
        let mut first: Option<&TagCfg> = None;
        for tag in self.tags.iter().filter(|t| t.native == pantheon.id) {
            if tag.mult_axis == pantheon.mult_axis {
                return Some(tag);
            }
            first = first.or(Some(tag));
        }
        first
    }
}

/// 一个阵营。
#[derive(Debug, Clone, Deserialize)]
pub struct PantheonCfg {
    /// id（与 `equipment.ron` 的 `pantheon` 字段对齐）。
    pub id: String,
    /// 单字名。
    pub name: String,
    /// 全名。
    pub full_name: String,
    /// 文化来源。
    pub culture: String,
    /// 核心机制名。
    pub core_mechanic: String,
    /// 专属资源名。
    pub resource: String,
    /// 乘法发生在哪一维。
    pub mult_axis: MultAxisCfg,
    /// 节奏。
    pub tempo: TempoCfg,
    /// 成型房区间。
    pub form_room: Vec<u8>,
    /// 一句话描述。
    pub one_line: String,
    /// 死法。
    pub death_line: String,
    /// 克制它的东西。
    pub counter: String,
    /// 4 尊神祇。
    pub gods: Vec<GodCfg>,
}

impl PantheonCfg {
    /// 按角色取第一尊神。
    #[must_use]
    pub fn god_by_role(&self, role: &str) -> Option<&GodCfg> {
        self.gods.iter().find(|g| g.role == role)
    }
}

/// 一尊神祇。
#[derive(Debug, Clone, Deserialize)]
pub struct GodCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 角色：`Core` / `Support` / `Tactic`。
    pub role: String,
    /// 属性原型（`config/combat.ron` 的 `prototypes` 里的一把钥匙）。
    ///
    /// 这是字段**不是可选**：`#[serde(default)]` 会让漏写的神祇悄悄退化成某个默认原型，
    /// 而症状是"这尊神打不出伤害"，查起来要翻六个文件。宁可加载期直接炸。
    pub proto: ProtoKeyCfg,
    /// 商店阶位 1..=6（`docs/16 §4.2`）。
    ///
    /// 阶位是**神的属性**，所以放在这里而不是 `shop.ron`。
    /// 若另建一张「神 → 阶位」的映射表，那张表与本字段必有一处会漂——
    /// 而漂的后果是"卡面写 5 阶、商店按 2 阶出"，玩家永远看不出规律。
    ///
    /// 阶位决定**能不能刷到**，不决定强弱：价格一律 3 体力（`docs/16 §4.1`）。
    pub rank: u8,
    /// 机制说明。
    pub note: String,
}

/// 乘法维度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum MultAxisCfg {
    /// 触发链。
    Chain,
    /// 时间复利。
    Compound,
    /// 转化。
    Conversion,
    /// 死亡复用。
    Death,
    /// 装备。
    Gear,
    /// 反向削弱敌人。
    Inversion,
    /// 线性。
    Linear,
    /// 位次。
    Position,
    /// 复活重用。
    Reuse,
    /// 分裂。
    Split,
    /// 单点。
    Star,
    /// 存量阈值。
    Stockpile,
}

/// 节奏。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TempoCfg {
    /// 快。
    Fast,
    /// 中。
    Mid,
    /// 慢。
    Slow,
}

/// 一个词条。
#[derive(Debug, Clone, Deserialize)]
pub struct TagCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 作用的轴。
    pub axis: TagAxisCfg,
    /// 触发时机。
    pub phase: TagPhaseCfg,
    /// 本命阵营。
    pub native: String,
    /// 乘法维度。
    pub mult_axis: MultAxisCfg,
    /// 最大叠层。
    pub max_stack: u8,
}

/// 词条作用轴。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TagAxisCfg {
    /// 等级。
    Level,
    /// 装备。
    Gear,
    /// 减益。
    Debuff,
    /// 转化。
    Convert,
}

/// 词条触发时机。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TagPhaseCfg {
    /// 抽卡阶段。
    Summon,
    /// 整备阶段。
    Prepare,
    /// 战斗开始。
    BattleStart,
    /// 死亡时。
    Death,
    /// 显圣时。
    OnEpiphany,
    /// 商店。
    Shop,
    /// 回合结束。
    TurnEnd,
    /// 命中时。
    OnHit,
    /// 击杀时。
    OnKill,
}

/// 一个流派。
#[derive(Debug, Clone, Deserialize)]
pub struct LoadoutCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 拓扑。
    pub topology: TopologyCfg,
    /// 参与的阵营。
    pub pantheons: Vec<String>,
    /// 核心词条配比。
    pub tags: Vec<String>,
    /// 特征。
    pub feature: String,
    /// 死法。
    pub death: String,
    /// 成型房区间。
    pub form_room: Vec<u8>,
}

/// 流派拓扑。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TopologyCfg {
    /// 链式。
    Chain,
    /// 转化。
    Conversion,
    /// 延时。
    Delay,
    /// 反转。
    Inversion,
    /// 位次。
    Position,
    /// 复用。
    Reuse,
    /// 分裂。
    Split,
    /// 单点。
    Star,
}

/// 按房间类型分组的掉落权重。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct DropWeightsByRoomCfg {
    /// 战斗房。
    pub battle: DropWeightsCfg,
    /// 精英房。
    pub elite: DropWeightsCfg,
    /// 事件房。
    pub event: DropWeightsCfg,
    /// 商店。
    pub shop: DropWeightsCfg,
}

impl DropWeightsByRoomCfg {
    /// 按房间类型取权重表（未知类型回落到战斗房）。
    #[must_use]
    pub fn get(&self, room: &str) -> &DropWeightsCfg {
        match room {
            "elite" => &self.elite,
            "event" => &self.event,
            "shop" => &self.shop,
            _ => &self.battle,
        }
    }
}

/// 11 个词条的基础权重。
///
/// 用结构体而不是 `HashMap`：RON 的 `(epiphany: 13)` 是 struct 语法而非 map 语法，
/// 而且固定 11 个字段能让配置漏项在编译期/加载期就暴露。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct DropWeightsCfg {
    /// 显圣。
    pub epiphany: u32,
    /// 供奉。
    pub offering: u32,
    /// 神战。
    pub divine_war: u32,
    /// 献祭。
    pub sacrifice: u32,
    /// 轮转。
    pub reincarnation: u32,
    /// 备战。
    pub preparation: u32,
    /// 礼序。
    pub rite: u32,
    /// 丹成。
    pub alchemy: u32,
    /// 霜蚀。
    pub frostbite: u32,
    /// 布道。
    pub sermon: u32,
    /// 丰饶。
    pub growth: u32,
}

impl DropWeightsCfg {
    /// 按词条 id 取权重（未知 id 返回 0）。
    #[must_use]
    pub fn get(&self, tag_id: &str) -> u32 {
        match tag_id {
            "epiphany" => self.epiphany,
            "offering" => self.offering,
            "divine_war" => self.divine_war,
            "sacrifice" => self.sacrifice,
            "reincarnation" => self.reincarnation,
            "preparation" => self.preparation,
            "rite" => self.rite,
            "alchemy" => self.alchemy,
            "frostbite" => self.frostbite,
            "sermon" => self.sermon,
            "growth" => self.growth,
            _ => 0,
        }
    }

    /// 全部条目 `(id, weight)`，顺序固定，便于产出确定性结果。
    #[must_use]
    pub fn entries(&self) -> [(&'static str, u32); 11] {
        [
            ("epiphany", self.epiphany),
            ("offering", self.offering),
            ("divine_war", self.divine_war),
            ("sacrifice", self.sacrifice),
            ("reincarnation", self.reincarnation),
            ("preparation", self.preparation),
            ("rite", self.rite),
            ("alchemy", self.alchemy),
            ("frostbite", self.frostbite),
            ("sermon", self.sermon),
            ("growth", self.growth),
        ]
    }
}

/// 双子共鸣：两个阵营各带 ≥2 尊神时解锁的联动效果。
#[derive(Debug, Clone, Deserialize)]
pub struct DualResonanceCfg {
    /// id。
    pub id: String,
    /// 共鸣名。
    pub name: String,
    /// 配对的两个阵营 id。
    pub pair: Vec<String>,
    /// 效果。
    pub effect: String,
    /// 触发条件。
    pub condition: String,
}

/// 掉落节奏。
#[derive(Debug, Clone, Deserialize)]
pub struct DropPacingCfg {
    /// 单局掉落次数。
    pub count: u8,
    /// 每次几选一。
    pub draft: u8,
}

/// 阵营锁定参数。
#[derive(Debug, Clone, Deserialize)]
pub struct FactionLockCfg {
    /// 是否强制锁定。
    pub required: bool,
    /// 可锁定数量。
    pub pick_count: u8,
    /// 本命词条权重。
    pub weight_primary: f64,
    /// 盟友词条权重。
    pub weight_ally: f64,
    /// 其他词条权重。
    pub weight_other: f64,
    /// 永不受压制的通用词条。
    pub universal_tags: Vec<String>,
    /// 是否压制通用词条。
    pub lock_common: bool,
}
