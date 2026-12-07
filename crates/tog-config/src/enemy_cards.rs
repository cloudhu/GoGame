//! `config/enemy_cards.ron`：敌将牌。
//!
//! # 为什么敌人需要"牌"
//!
//! 在敌将牌之前，一波敌人是"按房间 PV 摊出来的四份同名个体 + 房间五行"。
//! 玩家在整备期读到的是"敌 347 · 土"——那是**结果**，不是**对手**。
//! 他不知道对面站的是弓手还是骑兵，也就无从判断"我该上近战还是远程、
//! 该堆物防还是抗性"。五行相克与射程这两条机制因此只剩一半：
//! 克制关系看得见，但"谁在克我"看不见。
//!
//! 敌将牌把对面的身份补齐：**名字、五行、原型（→ 射程/伤害腿）、
//! 功能定位、词条**。它与英雄牌共用同一套词汇（`tog_core::role`、
//! `tog_core::synergy`），所以"敌方弓手"和我方弓手受同一套规则约束——
//! 不会出现"敌人远程不用走位"这种只有一方生效的机制。
//!
//! # 数值仍然走 PV 摊分
//!
//! 每张敌将牌只定**形状**（原型向量）与身份，不定绝对数值：
//! 个体战力 = 本波总 PV / 单位数，再由原型换算成属性（`PowerModel` 的
//! "同 PV 不同形状"）。这是英雄侧已经在用的口径，也是唯一能让
//! "敌人按剧情换编成"不破坏曲线的做法——换个牌只换形状，不换强度。
//!
//! # 房号是唯一真源
//!
//! `rooms` 段按房号列牌。`enemies.ron` 的 `rooms` 已经定了每房的 PV 与五行，
//! 这里只定"谁站在那里"。两者必须对得上：五行不一致时加载期直接报错，
//! 因为"面板说本房是土、打起来半队是火"会让相克判断彻底失效。

use crate::combat::{DamageKindCfg, ProtoKeyCfg};
use crate::factions::{ArtCfg, ElementCfg, FuncCfg};

/// 文件根。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct EnemyCardsFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 全部敌将牌。
    pub cards: Vec<EnemyCardCfg>,
    /// 逐房编成。
    pub rooms: Vec<RoomRosterCfg>,
}

/// 一张敌将牌。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct EnemyCardCfg {
    /// id。
    pub id: String,
    /// 中文名（面板与战报显示）。
    pub name: String,
    /// 档次：杂兵 / 精锐 / 首领。
    pub kind: EnemyKindCfg,
    /// 数值原型（决定射程与伤害腿）。
    pub proto: ProtoKeyCfg,
    /// 功能定位（决定选靶：主将收割、法师打最密列…）。
    pub func: FuncCfg,
    /// 伤害腿覆盖。`None` = 用原型的腿。
    pub damage: Option<DamageKindCfg>,
    /// 五行。`None` = **随本房五行**。
    ///
    /// 具名将（杨志、何涛、蔡九…）写死五行，因为他们属于某一条故事线；
    /// 通用编制（杂兵、步兵、骑兵、弓箭手）不写，随雇主——
    /// 同一支步兵在金系房里就是金系，在土系房里就是土系。
    ///
    /// 写死时必须与本房 `enemies.ron` 的元素一致：面板说土、
    /// 打起来半队是火，相克判断就彻底失效了（加载期会拦住）。
    pub element: Option<ElementCfg>,
    /// 战技（与英雄同一张表）。
    pub art: ArtCfg,
    /// 展示阶位 1..=5。
    pub rank: u8,
    /// 词条 id 列表（引用 `factions.ron`）。
    pub tags: Vec<String>,
    /// 是否预备役：预备役不要求出现在任何房里（例：高太尉留给后续章节）。
    pub reserve: bool,
    /// 设定说明（面板上给玩家看的一句话）。
    pub note: String,
}

/// 敌人档次。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum EnemyKindCfg {
    /// 杂兵：可以成批出现。
    Troop,
    /// 精锐：精英房的主怪或护卫。
    Elite,
    /// 首领：BOSS 房的第一位。
    Boss,
}

impl EnemyKindCfg {
    /// 中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Troop => "杂兵",
            Self::Elite => "精锐",
            Self::Boss => "首领",
        }
    }
}

/// 一个房间的编成。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RoomRosterCfg {
    /// 房号 1..=15。
    pub room: u8,
    /// 这房的牌（按座位顺序，不够时循环）。
    pub cards: Vec<String>,
}

impl EnemyCardCfg {
    /// 这张牌在本房的五行：写死优先，否则随房。
    #[must_use]
    pub fn element_in(&self, room: Option<ElementCfg>) -> Option<ElementCfg> {
        self.element.or(room)
    }
}

impl EnemyCardsFile {
    /// 按 id 取牌。
    #[must_use]
    pub fn card(&self, id: &str) -> Option<&EnemyCardCfg> {
        self.cards.iter().find(|c| c.id == id)
    }

    /// 某房的编成。没有配置时返回 `None`（加载期校验会拦住）。
    #[must_use]
    pub fn roster(&self, room: u8) -> Option<&[String]> {
        self.rooms
            .iter()
            .find(|r| r.room == room)
            .map(|r| r.cards.as_slice())
    }

    /// 某房第 `seat` 个敌人站的是哪张牌。
    ///
    /// 循环取模而不是"牌不够就报错"：精英房的护卫只有两三张牌，
    /// 却要站三到四个人——重复同一张牌是正常的编制（三个弓手），
    /// 而"牌数必须等于单位数"会让每加一个单位就要补一张牌。
    #[must_use]
    pub fn card_at(&self, room: u8, seat: usize) -> Option<&EnemyCardCfg> {
        let roster = self.roster(room)?;
        if roster.is_empty() {
            return None;
        }
        self.card(&roster[seat % roster.len()])
    }
}
