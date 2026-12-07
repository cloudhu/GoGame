//! `config/combat.ron`：减免常数、逻辑帧率、1 级裸装基准属性、六原型向量。

use serde::Deserialize;
use tog_core::PowerModel;
use tog_core::combat::{DamageKind, Elements, Mitigation, Stats};

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct CombatFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 逻辑帧率。
    pub tick_hz: f32,
    /// 减免参数。
    pub mitigation: MitigationCfg,
    /// 防御/抗性随 PV 的缩放指数。
    ///
    /// `1.0` = 与生命/攻击同比例（旧口径，会让队伍摊薄时总有效血量下降）；
    /// `0.0` = 绝对值（参考表口径，也是"总战力守恒"的唯一精确解）。
    /// 取值理由见 `tog_core::PowerModel::stats`。
    pub def_growth: f32,
    /// 五行相克的伤害倍率（S1 新增）。
    pub elements: ElementsCfg,
    /// 五行附着与连锁反应（2026-12-07）。
    ///
    /// 缺省关闭：`#[serde(default)]` 让旧配置照常加载，且行为与接线前相同。
    #[serde(default)]
    pub reactions: ReactionsCfg,
    /// 1 级裸装基准属性。
    pub base_stats: BaseStatsCfg,
    /// 六个原型向量。
    pub prototypes: Vec<PrototypeCfg>,
    /// 是否记录战报。
    pub capture_log: bool,
    /// 暴击策略。
    pub crit: CritCfg,
    /// 走位（够不着目标时前进）的代价。
    pub advance: AdvanceCfg,
    /// 真实伤害的基数折扣。
    pub true_damage: TrueDamageCfg,
}

/// 真实伤害参数。
///
/// 单独成段而不是塞进 `base_stats`：它不改变任何一尊神的属性，
/// 只回答"无视减免要付多少代价"。与 `mitigation` / `elements` 同类。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct TrueDamageCfg {
    /// 真实伤害相对攻击基数的倍率（`(0, 1)`）。
    ///
    /// 取 0.62 的理由：减免封顶 75% 时，物理只能打出 25%，
    /// 而真伤打 62%——对重甲是 2.5 倍收益；对纸甲（减免 14%）则是 0.72 倍，
    /// 明显吃亏。两端都成立，"真伤克坦克、被脆皮克制"才是一条真对策。
    pub mult: f32,
}

/// 走位参数。
///
/// 单独成段而不是塞进 `base_stats`：它不回血、不加攻，它回答的是
/// "一次走位背多少债"。与 `mitigation` / `elements` 同类——是**节奏参数**。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct AdvanceCfg {
    /// 前进一步扣多少行动条（0..=100）。
    ///
    /// 取 100 等于"走一步 = 少打一轮"，近战从后排到贴脸白丢两轮，
    /// 整条近战职业会因此不可用；取 50 是"走一步 = 半轮"，
    /// 惩罚真实但不至于让前排变负担。
    pub cost: f32,
}

impl CombatFile {
    /// 按原型键取原型。
    #[must_use]
    pub fn prototype(&self, key: ProtoKeyCfg) -> Option<&PrototypeCfg> {
        self.prototypes.iter().find(|p| p.key == key)
    }

    /// 某原型的战力换算器。
    ///
    /// 锚点取 `base_stats.atk`（就是 `docs/02 §3` 的「PV 基准 100」），
    /// **不取原型自己的 `atk`**——法师原型的 `atk` 是 0。
    #[must_use]
    pub fn prototype_model(&self, key: ProtoKeyCfg) -> Option<PowerModel> {
        self.prototype(key).map(|p| {
            PowerModel::anchored(p.to_stats(), self.base_stats.atk)
                .with_kind(p.damage.to_kind())
                .with_def_growth(self.def_growth)
        })
    }
}

/// 五行相克倍率。
///
/// **关系**（谁克谁）不在这里，在 `tog_core::Element::beats`：那是五行的定义，
/// 不是可调参数。这里只有两个数，因为只有它们是"配平"而非"定义"。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ElementsCfg {
    /// 克制方打被克方的伤害倍率（设计案：`1.15`，即 +15%）。
    pub advantage: f32,
    /// 被克方打克制方的伤害倍率（设计案：`0.90`，即 −10%）。
    pub disadvantage: f32,
}

impl ElementsCfg {
    /// 转成规则层类型。
    #[must_use]
    pub fn to_elements(&self) -> Elements {
        Elements {
            advantage: self.advantage,
            disadvantage: self.disadvantage,
        }
    }
}

/// 元素附着与连锁反应的参数。
///
/// # 为什么整段可以缺省
///
/// `#[serde(default)]` + 缺省即关闭：加这一段之前写好的 `combat.ron`
/// 仍然能加载，而"关掉时战斗逐位回到接线之前"这条契约由 `enabled: false`
/// 兜住。反过来（必填 + 默认开启）会让每一份历史配置在加载期就报
/// "缺字段"，而那个报错会被读成"配置坏了"，不是"新功能上线了"。
#[derive(Debug, Clone, Copy, Deserialize, Default)]
pub struct ReactionsCfg {
    /// 总开关。缺省关闭。
    #[serde(default)]
    pub enabled: bool,
    /// 附着持续秒数。
    #[serde(default = "default_aura_secs")]
    pub aura_secs: f32,
    /// 爆发额外伤害 = 主伤害 × 本系数。
    #[serde(default = "default_burst_mult")]
    pub burst_mult: f32,
    /// 蒸发对主伤害的倍率。
    #[serde(default = "default_vapor_mult")]
    pub vapor_mult: f32,
    /// 滋生回复的最大生命比例。
    #[serde(default = "default_nurture_pct")]
    pub nurture_pct: f32,
}

fn default_aura_secs() -> f32 {
    6.0
}

fn default_burst_mult() -> f32 {
    0.45
}

fn default_vapor_mult() -> f32 {
    1.30
}

fn default_nurture_pct() -> f32 {
    0.04
}

impl ReactionsCfg {
    /// 转成规则层类型。
    #[must_use]
    pub fn to_reactions(&self) -> tog_core::combat::Reactions {
        tog_core::combat::Reactions {
            enabled: self.enabled,
            aura_secs: self.aura_secs,
            burst_mult: self.burst_mult,
            vapor_mult: self.vapor_mult,
            nurture_pct: self.nurture_pct,
        }
    }
}

/// 减免参数。
#[derive(Debug, Clone, Deserialize)]
pub struct MitigationCfg {
    /// 软上限常数。
    pub k: f32,
    /// 减免率硬上限。
    pub cap: f32,
}

/// 基准属性。
#[derive(Debug, Clone, Deserialize)]
pub struct BaseStatsCfg {
    /// 攻击。
    pub atk: f32,
    /// 法强。
    pub mag: f32,
    /// 生命。
    pub max_hp: f32,
    /// 物防。
    pub def: f32,
    /// 抗性。
    pub res: f32,
    /// 攻速。
    pub atk_speed: f32,
    /// 暴击率百分比。
    pub crit_rate: f32,
    /// 暴伤倍率。
    pub crit_dmg: f32,
    /// 穿透。
    pub pen: f32,
}

/// 暴击策略。
#[derive(Debug, Clone, Deserialize)]
pub struct CritCfg {
    /// 计算模式（目前只有 `Counter`）。
    pub mode: CritModeCfg,
    /// 换算参考值（25 → 每 4 次暴击一次）。
    pub reference_rate: f32,
}

/// 暴击模式。概率模式在 `docs/02 §1` 已被禁止，这里只保留计数制。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum CritModeCfg {
    /// 计数制。
    Counter,
}

impl MitigationCfg {
    /// 转成规则层类型。
    #[must_use]
    pub fn to_mitigation(&self) -> Mitigation {
        Mitigation {
            k: self.k,
            cap: self.cap,
        }
    }
}

impl BaseStatsCfg {
    /// 转成规则层属性。
    #[must_use]
    pub fn to_stats(&self) -> Stats {
        Stats {
            atk: self.atk,
            mag: self.mag,
            max_hp: self.max_hp,
            def: self.def,
            res: self.res,
            atk_speed: self.atk_speed,
            crit_rate: self.crit_rate,
            crit_dmg: self.crit_dmg,
            pen: self.pen,
        }
    }
}

/// 六个原型键。
///
/// 原型只定**形状**（各项比例），绝对量由 PV 缩放决定；
/// 所以「108 尊神各有不同属性」不需要 108 套数字，只需要 108 条 `proto` 引用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
pub enum ProtoKeyCfg {
    /// 战士：近战均衡，怕法术。
    Warrior,
    /// 法师：普攻无法术强，抗法。
    Mage,
    /// 坦克：血厚防高，出手慢。
    Tank,
    /// 刺客：脆、快、暴击。
    Assassin,
    /// 游侠：远程速射。
    Ranger,
    /// 辅助：低输出，抗性高。
    Support,
}

impl ProtoKeyCfg {
    /// 全部六种。顺序与 `docs/17 §3` 的表一致。
    pub const ALL: [Self; 6] = [
        Self::Warrior,
        Self::Mage,
        Self::Tank,
        Self::Assassin,
        Self::Ranger,
        Self::Support,
    ];

    /// 中文名。卡面要显示它，界面上不该出现英文。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Warrior => "战士",
            Self::Mage => "法师",
            Self::Tank => "坦克",
            Self::Assassin => "刺客",
            Self::Ranger => "游侠",
            Self::Support => "辅助",
        }
    }
}

/// 伤害类型（配置侧）。
///
/// 与 `tog_core::combat::DamageKind` 同构但独立：`tog-core` 刻意零依赖，
/// 不认识 `serde`。这是数据层与规则层之间那道边界的形状，不是重复定义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum DamageKindCfg {
    /// 物理：`atk` 打 `def`。
    Physical,
    /// 法术：`mag` 打 `res`。
    Magical,
    /// 真实：无视减免，按 `true_damage.mult` 打折。
    True,
}

impl DamageKindCfg {
    /// 转成规则层枚举。
    #[must_use]
    pub fn to_kind(self) -> DamageKind {
        match self {
            Self::Physical => DamageKind::Physical,
            Self::Magical => DamageKind::Magical,
            Self::True => DamageKind::True,
        }
    }
}

/// 一个原型：PV 100 时的属性向量 + 它的伤害腿。
///
/// # 为什么是绝对向量，不是倍率
/// 若写成 `hp_mult: 0.98` 这类相对基准的倍率，`pv` 一变，误差就被一起放大；
/// `def_mult: 1.4` 那种写法还会让高等级坦克的 DEF 冲出减免上限。
/// 绝对向量 + 统一缩放只有一个自由参数（PV），行为可预测。
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct PrototypeCfg {
    /// 键。
    pub key: ProtoKeyCfg,
    /// 物理攻击基数。法术原型为 0（它没有物理腿）。
    pub atk: f32,
    /// 法术强度基数。物理原型为 0。
    pub mag: f32,
    /// 生命上限。
    pub max_hp: f32,
    /// 物防。
    pub def: f32,
    /// 抗性。
    pub res: f32,
    /// 攻速。
    pub atk_speed: f32,
    /// 暴击率百分比。
    pub crit_rate: f32,
    /// 暴伤倍率。
    pub crit_dmg: f32,
    /// 穿透。原型一律为 0——穿透是装备的性格，不该是种族的性格。
    pub pen: f32,
    /// 这个原型的伤害走哪条腿。
    pub damage: DamageKindCfg,
    /// 攻击距离，以战场纵深的格为单位。
    ///
    /// # 为什么在原型上，而不是在每尊神上
    ///
    /// "够不着就先走过去"是**职业的形状**，不是个人的性格：战士贴脸、
    /// 游侠隔排射。108 尊逐人写射程会立刻分叉成 108 个"我为什么这么远"，
    /// 而它们全都只是六个数字的派生。
    ///
    /// 单位是纵深格：我方前排(0) 与敌方前排(1) 相距 1，敌方后排(3) 相距 3。
    /// 所以 1 = 只能打相邻，2～3 = 能越过一排，4+ = 全場。
    pub range: u8,
}

impl PrototypeCfg {
    /// 转成规则层属性（PV 100 的向量）。
    #[must_use]
    pub fn to_stats(&self) -> Stats {
        Stats {
            atk: self.atk,
            mag: self.mag,
            max_hp: self.max_hp,
            def: self.def,
            res: self.res,
            atk_speed: self.atk_speed,
            crit_rate: self.crit_rate,
            crit_dmg: self.crit_dmg,
            pen: self.pen,
        }
    }

    /// 输出腿的基数。PV 校验与反查都靠它。
    #[must_use]
    pub fn offense(&self) -> f32 {
        self.damage.to_kind().offense(&self.to_stats())
    }
}
