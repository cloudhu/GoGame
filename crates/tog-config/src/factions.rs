//! `config/factions.ron`：5 行、11 词条、5 流派、相生相克、掉落权重与节奏。
//!
//! # v3（水浒108 · S1）
//!
//! 8 神系 × 4 神 → **5 行 × 6 将**。这不是"换名字"，是换骨架：
//! 阵营数、每阵营人数、阶位上界（6 → 5）、共鸣档位（1 档 → 3 档）同时变。
//! 迁移的对账与验收条件在 `docs/19-水浒108改造对账.md`。
//!
//! `element` 是**新字段，且不是装饰**：它进战斗结算（相克 +15% / −10%），
//! 由 `tog_core::combat::Element` 使用。其余字段（`core_mechanic` / `resource` /
//! `death_line` …）仍然只做卡面显示——那不是本文件能解决的，记在 `docs/19 §7`。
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
    /// 词条的结算顺序（id 列表）。
    ///
    /// 顺序不是装饰：词条加成是乘法，谁先落在谁头上决定链的形状。
    /// 它必须与 `tags` 的键集完全一致——`check_factions` 盯着这件事。
    pub axis_resolve_order: Vec<String>,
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
    /// 阵营共鸣：同阵营凑够几尊给多少战力。
    pub resonance: ResonanceCfg,
    /// 战技的兑现率补偿。
    pub arts: ArtsCfg,
    /// 词条连携参数（链深、事件上限）。
    pub synergy: SynergyCfg,
}

/// 连携参数。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct SynergyCfg {
    /// 链深上限（含起始那一跳）。
    pub max_depth: u8,
    /// 一场战斗最多结算多少条词条事件（总量闸）。
    pub max_events: u32,
}

impl FactionsFile {
    /// 按 id 取词条。
    #[must_use]
    pub fn tag(&self, id: &str) -> Option<&TagCfg> {
        self.tags.iter().find(|t| t.id == id)
    }

    /// 某阵营**相生**出的下一行。
    ///
    /// `dual_resonance` 的 `pair` 是有序的：`[Metal, Water]` 表示金生水。
    /// 这张表同时被"双子共鸣"和"第二词条槽"消费——后者是 2026-12-07 新增：
    /// 一尊五行神在 Lv100 解锁第二词条时，拿到的正是**它所生那一行**的本命词条。
    /// 于是"相生"第一次有了战斗层的手感，而不只是卡面上一行说明。
    #[must_use]
    pub fn generates(&self, pantheon: &str) -> Option<&str> {
        self.dual_resonance
            .iter()
            .find(|r| r.pair.first().is_some_and(|p| p == pantheon))
            .and_then(|r| r.pair.get(1))
            .map(String::as_str)
    }

    /// 把 11 条词条折成规则层的连携表，顺序取 `axis_resolve_order`。
    ///
    /// 返回 `None` 表示顺序表与词条键集对不上（漏写、错字、重复）。
    /// 不在 `tog-core` 里做这件事：规则层不认识字符串 id。
    #[must_use]
    pub fn synergy_rules(&self) -> Option<tog_core::SynergyRules> {
        let mut tags = Vec::with_capacity(self.tags.len());
        for id in &self.axis_resolve_order {
            let cfg = self.tag(id)?;
            tags.push(tog_core::TagRule {
                tag: tag_of(&cfg.id)?,
                when: cfg.battle.when.to_when(),
                stat: cfg.battle.stat.to_stat(),
                pct: cfg.battle.pct,
                target: cfg.battle.target.to_target(),
                chain: cfg.battle.chain,
            });
        }
        Some(tog_core::SynergyRules {
            tags,
            max_depth: self.synergy.max_depth,
            max_events: self.synergy.max_events,
        })
    }

    /// 某阵营参与的双子共鸣。没有配对时返回 `None`（8 阵营里必然有，但别假定）。
    #[must_use]
    pub fn resonance_of(&self, pantheon: &str) -> Option<&DualResonanceCfg> {
        self.dual_resonance
            .iter()
            .find(|r| r.pair.iter().any(|p| p == pantheon))
    }

    /// 某阵营的五行。未知阵营返回 `None`。
    ///
    /// 返回 `Option` 而不是"回到第一行"：`None` 的语义是**无五行**，
    /// 相克倍率恒为 1.0。这个区分在实机里是有用的——
    /// 玩家的五行从这里查（阵营 → 行），敌人的五行从
    /// [`EnemiesFile::room_element`](crate::enemies::EnemiesFile::room_element) 查（房 → 行），
    /// 两条路都可能拿不到，拿不到时相克就该安静地不生效，而不是替调用方挑一行。
    #[must_use]
    pub fn element_of(&self, pantheon: &str) -> Option<tog_core::Element> {
        self.pantheons
            .iter()
            .find(|p| p.id == pantheon)
            // 中立行没有五行。返回 `None` 不是"查不到"，是"这一行本来就不在五行里"——
            // 上游 `counter_label` 见到 `None` 就跳过，相克栏少写一行，
            // 这正是"江湖客不吃相克"想要的效果，不需要另加分支。
            .filter(|p| !p.is_neutral)
            .map(|p| p.element.to_element())
    }

    /// 中立行（「江湖客」）。没有配置时为 `None`。
    ///
    /// 单数访问器：中立行**至多一个**，由 `check_factions` 断言。
    /// 允许多个会让 `resonance_counts` 的过滤条件变成"哪些 id 是中立"的集合查询，
    /// 而那个集合一旦与配置漂移，症状同样是"某张卡忽然开始凑羁绊"。
    #[must_use = "中立行存在与否是一个必须被处理的分支（未配置时不应静默当空）"]
    pub fn neutral(&self) -> Option<&PantheonCfg> {
        self.pantheons.iter().find(|p| p.is_neutral)
    }

    /// 五行行（不含中立），按配置顺序。
    #[must_use = "遍历五行行的结果必须被消费；丢掉它等于什么都没过滤"]
    pub fn elemental(&self) -> impl Iterator<Item = &PantheonCfg> {
        self.pantheons.iter().filter(|p| !p.is_neutral)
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
    /// 五行归属。**进战斗结算**（相克），不是显示字段。
    ///
    /// 中立行（`is_neutral: true`）的这个值是**占位**，不进任何结算：
    /// [`FactionsFile::element_of`] 对中立行直接返回 `None`。
    /// 之所以仍然必填，是因为 `ElementCfg` 只有五个变体，
    /// 为它加一个 `None` 会让 `to_element()` 的签名从 `Element` 变成 `Option<Element>`，
    /// 波及所有直接读 `p.element` 的地方——而真正需要区分的只有"是不是中立"这一个布尔。
    pub element: ElementCfg,
    /// 是否中立：不属五行，不入羁绊、不吃相克（S2「江湖客」）。
    ///
    /// 用**显式字段**而不是 `id == "Neutral"` 判断题：id 是字符串，
    /// 改名册时手滑改掉 id 而没改判断，症状是"中立卡忽然开始吃相克"，
    /// 而这种错不会报任何东西。布尔字段则改一处即可见。
    ///
    /// `#[serde(default)]` 让已有的 5 个五行行不必逐行补写 `is_neutral: false`，
    /// 缺省即"属五行"——这是安全方向：漏写只会让中立卡退化成五行卡，
    /// 而不会让五行行悄悄变成中立。
    #[serde(default)]
    pub is_neutral: bool,
    /// 核心机制名（械/荣/谲/燎/壁）。卡面显示用，不进战斗。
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
    /// 6 尊将（S1 白盒阶段，六大原型各一）。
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
    /// 商店阶位 1..=5（`docs/16 §4.2`）。
    ///
    /// 阶位是**神的属性**，所以放在这里而不是 `shop.ron`。
    /// 若另建一张「神 → 阶位」的映射表，那张表与本字段必有一处会漂——
    /// 而漂的后果是"卡面写 5 阶、商店按 2 阶出"，玩家永远看不出规律。
    ///
    /// 阶位决定**能不能刷到**，不决定强弱：价格一律 3 体力（`docs/16 §4.1`）。
    pub rank: u8,
    /// 功能定位：`Carry` / `Guard` / `Mage` / `Support` / `Summoner`。
    ///
    /// # 为什么逐人写，而不是从原型推
    ///
    /// 距离（射程）与伤害腿是**原型的形状**：战士贴脸、法师隔排，六个数字就能定。
    /// 功能不是：同是战士，李逵是主将（全队保他），鲁智深是坦克（他保全队）。
    /// 这条差异只能逐人写，也是"同原型不同职责"的唯一来源。
    ///
    /// 必填。漏写的症状是"这尊神在卡面与选靶上都退回主将"，
    /// 而主将会优先收割残血——一条看不见的战术变化，查起来要翻整份名册。
    pub func: FuncCfg,
    /// 伤害腿覆盖：`Physical` / `Magical` / `True`。
    ///
    /// 不写时用原型的伤害腿（绝大多数如此）。写出来只为一类卡：
    /// **拳脚与内伤**（武松、李逵、燕青、焦挺）——他们无视甲胄，
    /// 在原型的物理腿上打不出"破甲"的性格，只能单独标真实伤害。
    ///
    /// 为什么是覆盖而不是把原型改成真伤：原型是**数值形状**，
    /// 改一个原型会让二十多尊神一起变成真伤；而"拳脚高手"是四个人。
    #[serde(default)]
    pub damage: Option<crate::combat::DamageKindCfg>,
    /// 战技：这尊神"什么时候来一下"（`tog_core::Art`）。
    ///
    /// 也是**必填**，理由与 `proto` 相同。它进战斗，是"108 尊神只有 6 种打法"
    /// 那个缺陷的补丁：没有它，同阶同原型的两尊神在战斗里逐位可互换。
    ///
    /// 配置里只写一个枚举名，触发条件与效果由 `tog_core::art` 的表给出；
    /// 切出多少属性由 `Art::carve` 现场算——**不在这里写数字**，
    /// 否则改一处触发参数就得记得改另一处切出量。
    pub art: ArtCfg,
    /// 机制说明。
    pub note: String,
    /// 这尊英雄**在场**时，棋手每升一级额外返还多少经验（`docs/29 §7`）。
    ///
    /// # 为什么挂在英雄身上，而不是做成一张"经验牌"
    ///
    /// 它是**持有成本**：占一个上阵位、占一张牌的钱，换一条更快的升级曲线。
    /// 做成效果牌就变成"点一下白拿"，没有取舍；挂在英雄上，玩家要在
    /// "这一格放个能打的"和"这一格放个教书的"之间做选择——那才是决策。
    ///
    /// # 为什么默认 0 而不是必填
    ///
    /// 108 尊里只有个位数会有这条被动。必填等于让 100 多行配置各写一个 `0`，
    /// 而"写满 0"会让读者以为这个字段对每尊神都有意义。
    #[serde(default)]
    pub xp_on_level_up: u32,
}

/// 功能定位的配置侧镜像。
///
/// 与 [`ArtCfg`] 同理：`tog-core` 不依赖 serde，两侧各写一份，
/// 映射在 [`FuncCfg::to_func`] 里一次写死，加一个功能时两边都会编译报错。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum FuncCfg {
    /// 主将（ADC）。
    Carry,
    /// 坦克。
    Guard,
    /// 法师。
    Mage,
    /// 辅助。
    Support,
    /// 召唤。
    Summoner,
}

impl FuncCfg {
    /// 全部五种，顺序与 `tog_core::role::Func::ALL` 一致。
    pub const ALL: [Self; 5] = [
        Self::Carry,
        Self::Guard,
        Self::Mage,
        Self::Support,
        Self::Summoner,
    ];

    /// 折成规则层的功能定位。
    #[must_use]
    pub fn to_func(self) -> tog_core::Func {
        match self {
            Self::Carry => tog_core::Func::Carry,
            Self::Guard => tog_core::Func::Guard,
            Self::Mage => tog_core::Func::Mage,
            Self::Support => tog_core::Func::Support,
            Self::Summoner => tog_core::Func::Summoner,
        }
    }
}

/// 战技的配置侧镜像（`tog-core` 不依赖 serde，所以枚举各写一份）。
///
/// 两侧的映射在 [`ArtCfg::to_art`] 里一次写死：`match` 是穷尽的，
/// 加一门战技时两边都会编译报错，不会出现"配置认、运行时认不出来"的中间态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum ArtCfg {
    /// 疾风。
    Swift,
    /// 破军。
    Cleave,
    /// 蓄势。
    Charge,
    /// 铁壁。
    Bulwark,
    /// 背水。
    LastStand,
}

impl ArtCfg {
    /// 折成规则层的战技。
    #[must_use]
    pub fn to_art(self) -> tog_core::Art {
        match self {
            Self::Swift => tog_core::Art::Swift,
            Self::Cleave => tog_core::Art::Cleave,
            Self::Charge => tog_core::Art::Charge,
            Self::Bulwark => tog_core::Art::Bulwark,
            Self::LastStand => tog_core::Art::LastStand,
        }
    }
}

/// 五行。
///
/// 配置侧镜像。与 [`ArtCfg`] 同理，`tog-core` 不依赖 serde 所以两侧各写一份，
/// 映射在 [`ElementCfg::to_element`] 里一次写死：`match` 穷尽，
/// 加一行时两边都会编译报错。
///
/// **相克关系不在这里**，在 `tog_core::Element::beats`。因为它属于五行定义，
/// 不是可调参数——做成配置项只会多一个能配错的地方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum ElementCfg {
    /// 金。
    Metal,
    /// 木。
    Wood,
    /// 水。
    Water,
    /// 火。
    Fire,
    /// 土。
    Earth,
}

impl ElementCfg {
    /// 折成规则层的五行。
    #[must_use]
    pub fn to_element(self) -> tog_core::Element {
        match self {
            Self::Metal => tog_core::Element::Metal,
            Self::Wood => tog_core::Element::Wood,
            Self::Water => tog_core::Element::Water,
            Self::Fire => tog_core::Element::Fire,
            Self::Earth => tog_core::Element::Earth,
        }
    }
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
    /// 战斗面：这条词条打起来怎么兑现。
    ///
    /// 经济面（`axis` / `phase` / `native`）管掉落与卡面，战斗面管开战/命中/阵亡。
    /// 两面共用同一个 `id`：词条一旦分两份，"卡面写显圣、打起来是供奉"
    /// 就没有任何机制能拦住。
    pub battle: TagBattleCfg,
}

/// 词条的战斗面。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct TagBattleCfg {
    /// 什么时候兑现。
    pub when: TagWhenCfg,
    /// 加成落在哪一项。
    pub stat: TagStatCfg,
    /// 每次加多少（百分比）。
    pub pct: f32,
    /// 加给谁（只有 `BattleStart` 读它）。
    pub target: TagTargetCfg,
    /// 点燃几个友军（链式）。0 = 不传播。
    pub chain: u8,
}

/// 战斗面的触发时机（配置侧镜像）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TagWhenCfg {
    /// 开战（链式）。
    BattleStart,
    /// 自己出手时。
    OnAction,
    /// 命中时。
    OnHit,
    /// 击杀时。
    OnKill,
    /// 阵亡时。
    Death,
}

impl TagWhenCfg {
    /// 折成规则层枚举。
    #[must_use]
    pub fn to_when(self) -> tog_core::TagWhen {
        match self {
            Self::BattleStart => tog_core::TagWhen::BattleStart,
            Self::OnAction => tog_core::TagWhen::OnAction,
            Self::OnHit => tog_core::TagWhen::OnHit,
            Self::OnKill => tog_core::TagWhen::OnKill,
            Self::Death => tog_core::TagWhen::Death,
        }
    }
}

/// 加成的属性（配置侧镜像）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TagStatCfg {
    /// 输出。
    Offense,
    /// 生命上限。
    MaxHp,
    /// 攻速。
    Speed,
    /// 双防。
    Defense,
    /// 减速（落到敌人身上）。
    Slow,
    /// 治疗。
    Heal,
}

impl TagStatCfg {
    /// 折成规则层枚举。
    #[must_use]
    pub fn to_stat(self) -> tog_core::TagStat {
        match self {
            Self::Offense => tog_core::TagStat::Offense,
            Self::MaxHp => tog_core::TagStat::MaxHp,
            Self::Speed => tog_core::TagStat::Speed,
            Self::Defense => tog_core::TagStat::Defense,
            Self::Slow => tog_core::TagStat::Slow,
            Self::Heal => tog_core::TagStat::Heal,
        }
    }
}

/// 加成目标（配置侧镜像）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TagTargetCfg {
    /// 自己。
    SelfOnly,
    /// 一个友军。
    Ally,
    /// 全体友军。
    AllAllies,
}

impl TagTargetCfg {
    /// 折成规则层枚举。
    #[must_use]
    pub fn to_target(self) -> tog_core::TagTarget {
        match self {
            Self::SelfOnly => tog_core::TagTarget::SelfOnly,
            Self::Ally => tog_core::TagTarget::Ally,
            Self::AllAllies => tog_core::TagTarget::AllAllies,
        }
    }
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

/// 战技的兑现率补偿。
///
/// 战技的收益是"从原型属性里切出来的一份"，切多少按 [`tog_core::gear::price`]
/// 的等价折算——**那是无限次出手的等价**。一场波次战斗只打 5–10 下，
/// 兑现率达不到 100%，所以实际只切 `carve_ratio × 等价量`。
///
/// 这个数**不能拍**：它由 `tog-sim run` 的【P0 三件套】一节反解，
/// 判据是"加战技那一行的最低血线相对基线漂移 ≤ 5pp"。
/// 改任何一门战技的触发参数（每 N 击、阈值、倍率），兑现率都会变，
/// 那时必须重跑量具重解这个数——`check_factions` 只保证它在合理区间内。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ArtsCfg {
    /// 切出量乘以这个比例。`1.0` = 不做补偿（账面严格为零）。
    pub carve_ratio: f32,
}

/// 五行羁绊的一档：同属一行凑够 `count` 尊，该行每尊战力 ×`1 + pct`。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ResonanceTierCfg {
    /// 触发所需同阵营尊数。
    pub count: u8,
    /// 战力加成比例，`0.12` 表示 +12%。
    pub pct: f32,
}

/// 五行羁绊：同阵营人数达到某一档，该阵营每尊战力按档位加成。
///
/// # 为什么是一条全局规则，不是每阵营一份
///
/// 每阵营一份会立刻撞上"属性分腿"的洞：法师的 `atk` 是 0、战士的 `crit_rate` 是 0，
/// 把"金 = 攻击 +10%"写在配置里，落到法师身上就是一个乘 1.1 仍是 0 的空操作。
/// 战力倍率没有这个洞（见 `tog_core::run::resonance_mult`）。
///
/// 五行的性格差异留给**流派与行机制**——那是另一层的事，
/// 现在把性格写进共鸣，只会得到一个"看起来有性格、实际只有一条腿"的假差异。
///
/// # 为什么是阶梯而不是"人越多线性越强"
///
/// 阶梯给出的是"要不要为了下一档多上一个同类"的**决策点**；线性只会让
/// "能凑就凑满"成为唯一解，那等于取消决策。
#[derive(Debug, Clone, Deserialize)]
pub struct ResonanceCfg {
    /// 档位，`count` 必须严格递增。
    pub tiers: Vec<ResonanceTierCfg>,
    /// 说明。
    pub note: String,
}

/// 词条 id → 规则层枚举。
///
/// 写在配置层而不是 `tog-core`：规则层刻意不认识字符串 id
/// （见 `tog_core::synergy::Tag` 的注释）。映射一次写死，
/// 加词条时 `match` 会编译报错，不会出现"配置认、运行时认不出来"。
#[must_use]
pub fn tag_of(id: &str) -> Option<tog_core::Tag> {
    Some(match id {
        "epiphany" => tog_core::Tag::Epiphany,
        "offering" => tog_core::Tag::Offering,
        "divine_war" => tog_core::Tag::DivineWar,
        "sacrifice" => tog_core::Tag::Sacrifice,
        "reincarnation" => tog_core::Tag::Reincarnation,
        "preparation" => tog_core::Tag::Preparation,
        "rite" => tog_core::Tag::Rite,
        "alchemy" => tog_core::Tag::Alchemy,
        "frostbite" => tog_core::Tag::Frostbite,
        "sermon" => tog_core::Tag::Sermon,
        "growth" => tog_core::Tag::Growth,
        _ => return None,
    })
}
