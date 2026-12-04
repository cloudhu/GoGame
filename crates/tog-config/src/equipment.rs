//! `config/equipment.ron`：基础件、成装、淬炼阶梯、战力当量。
//!
//! # schema 3（2026-12-01）：白值百分比化 + 条件结构化
//!
//! schema 2 把 `pv_t1` 从"一句没人验的话"变成"加载期会炸的断言"，
//! 但只解决了**声明与事实对不对得上**，没解决**20 件之间有没有区别**。
//! 20 件都是"加两个属性的绝对值"，玩家当然只挑数值最高的那 2–3 件。
//!
//! schema 3 把强度拆成两半：
//!
//! | 半 | 形态 | 承担什么 |
//! |---|---|---|
//! | 白值 [`GearCfg::standing`] | **百分比** | 基数。同腿跨度从 34% 降到 0–2% |
//! | 条件 [`GearCfg::cond`] | 计数触发 | 性格。同样是 +50 PV，节奏完全不同 |
//! | 代价 [`GearCfg::drawback`] | 负百分比 | 取舍。"这件给谁"才有答案 |
//!
//! ## 为什么白值必须是百分比
//! 绝对值加成天然"缺什么补什么"：同一件 `+74 攻击`，给攻击 105 的战士值 50 PV、
//! 给攻击 68 的坦克值 65 PV。百分比没有这个性质——`sqrt(EHP×DPS)` 对百分比
//! 等于开方，与原型形状无关。实测 20 件的同腿跨度中位 **0%**、最大 2%。
//!
//! ## 为什么白值不许写速率类
//! 攻速/暴击/暴伤的上限是**绝对量**（`docs/17 §2.2`：单件 +30% / +25pp / +0.6），
//! 而白值现在按百分比给。`暴击 ×1.25` 在暴击 15 的刺客身上是 +3.75pp、
//! 在暴击 0 的战士身上是 0——同一句话两个意思。这类属性只能进条件
//! （[`BurstCfg::Gain`] 用绝对值），不进白值。
//!
//! ## 为什么条件只有四种
//! 引擎能观测的时机只有"自己出手、自己受击、击杀、血量跌破"四种。
//! 万象棋的"周围 1 格有敌军时"在本作没有观测点——`combat.rs` 无位置战斗。
//! 写进来就是第 41 条没人读的字符串。

use crate::combat::ProtoKeyCfg;
use serde::Deserialize;

/// 文件根。
#[derive(Debug, Clone, Deserialize)]
pub struct EquipmentFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 六种基础件。
    pub materials: Vec<MaterialCfg>,
    /// 二十件成装。
    pub gear: Vec<GearCfg>,
    /// 淬炼阶梯。
    pub tiers: Vec<TierCfg>,
    /// 各阶战力当量。
    pub pv_by_tier: PvByTierCfg,
    /// 三槽规则。
    pub slots: GearSlotsCfg,
    /// 同系共鸣（三件同神系）。key 是 `factions.ron` 的阵营 id。
    ///
    /// 原来这项**没有进结构体**，RON 里写得挺整齐却从来没被读过——
    /// 于是 `"Norse"`（早已不在配置里）在里面躺了不知多久。
    /// 建模进来的唯一理由是：只有建模了才可能被校验。
    pub resonance: std::collections::HashMap<String, String>,
    /// 神系适配加成。
    pub native_gear_bonus: f32,
}

/// 一种基础件。
#[derive(Debug, Clone, Deserialize)]
pub struct MaterialCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 主属性。
    pub stat: GearStatCfg,
    /// 基础值。
    pub base: u32,
    /// 可铸造方向数。
    ///
    /// **它必须等于该材质下的成装数**，`check_equipment` 会验。
    /// 这条不是形式约束：`forge_dirs: 4` 而该材质只有 3 件成装，
    /// 意味着配置表说"四选一"而玩家只能看到三个选项——
    /// 少的那一个永远不会出现，也不会有任何报错。
    pub forge_dirs: u8,
    /// 掉落的房型 id（`rooms.ron` 的 `room_types[].id`）。
    ///
    /// # 这个字段曾经是死数据
    ///
    /// RON 里六种基础件都认认真真写了 `drops: ["battle", "elite"]`，
    /// 而 `MaterialCfg` 里没有这一项——serde 默认忽略未知字段，
    /// 于是它躺了不知道多久，`docs/04 §2` 那张"掉落房间"列
    /// 一直在描述一件代码不知道的事。
    ///
    /// 补建模的唯一理由是：**建模了才可能被校验**。`check_equipment`
    /// 现在会验每个 id 都真实存在于 `rooms.ron`，写错一个是加载期错误，
    /// 而不是"这个房型永远不掉东西"。
    pub drops: Vec<String>,
}

impl MaterialCfg {
    /// 这种基础件是否会在 `room` 这种房里掉。
    #[must_use]
    pub fn drops_in(&self, room: &str) -> bool {
        self.drops.iter().any(|r| r == room)
    }
}

impl EquipmentFile {
    /// 某材质能铸出的成装下标，按配置顺序。
    ///
    /// 顺序即铸造面板的方向顺序。用配置顺序而不是按 id 排序：
    /// 陨铁系的四件是按"输出→生存"的意图排的（破军/弑神/斩业/逐日），
    /// 按 id 排会把这个意图打散。
    #[must_use]
    pub fn forge_targets(&self, material: &str) -> Vec<usize> {
        self.gear
            .iter()
            .enumerate()
            .filter(|(_, g)| g.material == material)
            .map(|(i, _)| i)
            .collect()
    }

    /// 会在 `room` 这种房里掉落的材质下标。
    #[must_use]
    pub fn materials_dropping(&self, room: &str) -> Vec<usize> {
        self.materials
            .iter()
            .enumerate()
            .filter(|(_, m)| m.drops_in(room))
            .map(|(i, _)| i)
            .collect()
    }

    /// 第 `tier` 阶的配置。越界返回 `None`。
    #[must_use]
    pub fn tier_cfg(&self, tier: u8) -> Option<&TierCfg> {
        self.tiers.iter().find(|t| t.tier == tier)
    }

    /// 从 `from` 阶升到 `from + 1` 要花多少淬炼石。
    ///
    /// 已满阶（或阶位不存在）返回 `None`——**不是 0**。
    /// 返回 0 会让"已经 T5 了"和"升阶免费"这两件完全不同的事
    /// 在调用点长得一模一样，而调用点正是决定"能不能点这个按钮"的地方。
    ///
    /// # 为什么必须收在这里
    ///
    /// 量具（`tools/sim`）有自己的 `tier_cumulative_cost` + 相减，
    /// 实机若再写一遍"查 `tiers` 找 `cost`"，两边就有两个实现。
    /// 相减与直取在**当前**配置下恰好相等（`cost` 就是非累计值），
    /// 但只要有人把 `cost` 改成累计值，量具会静默地贵一倍——
    /// 而那是一条曲线，跑出来不像错，只像"这一版变难了"。
    #[must_use]
    pub fn upgrade_cost(&self, from: u8) -> Option<u32> {
        if from == 0 {
            return None;
        }
        // 上界**不写死**。原来这里是 `from >= 5`，而 `max_tier()` 是从
        // `tiers` 表算出来的——两处各自回答"最高几阶"。当前配置恰好都是 5，
        // 所以它们相等；哪天阶位表加到 6 阶，`raise_tier` 会认为 T5 还能升，
        // 而这里返回 `None`，症状是"升不上去，也不报错"。
        // 让阶梯表当唯一真源：查不到 `from + 1` 就是到顶了。
        self.tier_cfg(from + 1).map(|t| t.cost)
    }

    /// 满阶是几阶。铸造出来的装备从 T1 起，最多升到这里。
    #[must_use]
    pub fn max_tier(&self) -> u8 {
        self.tiers.iter().map(|t| t.tier).max().unwrap_or(1)
    }
}

/// 一条百分比加成。
///
/// `pct = 0.25` 表示 ×1.25，`-0.10` 表示 ×0.90。
///
/// 同属性的多条**相加**（加法池），跨属性**相乘**——理由见
/// `tog_core::gear::apply_standing` 的文档：它决定三件装备叠起来是 ×2.5 还是 ×3.375，
/// 而前者才与"三件 = 150 PV"的加法口径一致。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct StandingCfg {
    /// 属性。
    pub stat: GearStatCfg,
    /// 放大比例。
    pub pct: f32,
}

/// 一条条件。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct CondCfg {
    /// 何时。
    pub when: TriggerCfg,
    /// 做什么。
    pub burst: BurstCfg,
}

/// 触发时机（配置侧）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TriggerCfg {
    /// 每第 N 次出手。
    EveryNthHit(u32),
    /// 每第 N 次受击。
    EveryNthHurt(u32),
    /// 击杀时。
    OnKill,
    /// 血量首次跌破该百分点。
    OnHpBelow(u32),
}

impl TriggerCfg {
    /// 转成引擎枚举。
    #[must_use]
    pub fn to_core(self) -> tog_core::gear::Trigger {
        use tog_core::gear::Trigger;
        match self {
            Self::EveryNthHit(n) => Trigger::EveryNthHit(n),
            Self::EveryNthHurt(n) => Trigger::EveryNthHurt(n),
            Self::OnKill => Trigger::OnKill,
            Self::OnHpBelow(p) => Trigger::OnHpBelow(p),
        }
    }

    /// 中文描述，卡面用。
    #[must_use]
    pub fn describe(self) -> String {
        match self {
            Self::EveryNthHit(n) => format!("每 {n} 次攻击"),
            Self::EveryNthHurt(n) => format!("每 {n} 次受击"),
            Self::OnKill => "击杀时".to_string(),
            Self::OnHpBelow(p) => format!("生命首次低于 {p}%"),
        }
    }
}

/// 触发后发生什么（配置侧）。
#[derive(Debug, Clone, Copy, Deserialize)]
pub enum BurstCfg {
    /// 本次出手伤害乘数。
    HitMult(f32),
    /// 挡掉下一次受到的伤害。
    Dodge,
    /// 按生命上限比例回血。
    HealSelf(f32),
    /// 永久提升一项属性（绝对值）。
    Gain {
        /// 属性。
        stat: GearStatCfg,
        /// 加多少。
        value: f32,
    },
}

impl BurstCfg {
    /// 转成引擎枚举。返回 `None` 表示这一项属性引擎不认识。
    #[must_use]
    pub fn to_core(self) -> Option<tog_core::gear::Burst> {
        use tog_core::gear::Burst;
        Some(match self {
            Self::HitMult(m) => Burst::HitMult(m),
            Self::Dodge => Burst::Dodge,
            Self::HealSelf(p) => Burst::HealSelf(p),
            Self::Gain { stat, value } => Burst::Gain {
                stat: stat.to_core()?,
                value,
            },
        })
    }

    /// 中文描述，卡面用。
    #[must_use]
    pub fn describe(self) -> String {
        match self {
            Self::HitMult(m) => format!("伤害 ×{m:.2}"),
            Self::Dodge => "免疫该次伤害".to_string(),
            Self::HealSelf(p) => format!("回复 {:.0}% 最大生命", p * 100.0),
            Self::Gain { stat, value } => format!("{} +{value:.0}", stat.name()),
        }
    }
}

/// 一件成装。
#[derive(Debug, Clone, Deserialize)]
pub struct GearCfg {
    /// id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 材质 id。
    pub material: String,
    /// 这件装备设计给哪个原型。
    ///
    /// **它是 `pv_t1` 的坐标系。** 同一套白值，在战士身上值 50 PV、
    /// 在法师身上值 16 PV（法师不读 `atk`）——"50 PV"这句声明必须说清
    /// 是在谁身上量的，否则它不可验。
    pub target_proto: ProtoKeyCfg,
    /// 白值（百分比）。只允许线性属性。
    pub standing: Vec<StandingCfg>,
    /// 代价（负百分比）。可以留空，但一旦有，必须全为负。
    #[serde(default)]
    pub drawback: Vec<StandingCfg>,
    /// 条件效果。可以留空，但一旦有，必须能被 `tog_core::gear::price` 定价。
    #[serde(default)]
    pub cond: Vec<CondCfg>,
    /// 适配神系 id（与 `factions.ron` 的 pantheon id 对齐）。
    pub pantheon: String,
    /// T1 战力当量。**声明值**，由 `Config::check_equipment` 逐件对账实算。
    pub pv_t1: u32,
    /// 同名叠加上限：**1 = 唯一件，3 = 可叠三件**。
    ///
    /// # 它取代了 `slots.same_name_stacking`
    ///
    /// 那个布尔是全局的：要么全 20 件都能叠，要么都不能。而"能不能叠"
    /// 本来就是**每件装备自己的设定**——唯一神器叠三把没有意义，
    /// 量产护具叠三件才是玩家会做的事。
    ///
    /// 省略时默认 1（唯一件）。选择"默认不可叠"而不是"默认可叠"：
    /// 可叠是会改变强度的（三件同名人物的白值是三倍），
    /// 漏填一件就静默变成三倍，而漏填一件唯一件只是维持原样。
    #[serde(default = "one_stack")]
    pub stack_limit: u8,
}

/// `stack_limit` 的缺省值：不可叠。
fn one_stack() -> u8 {
    1
}

impl GearCfg {
    /// 全部等效加成（白值 + 代价 + 条件的折算）。
    ///
    /// 返回 `None` 表示有条件**不可定价**——调用方必须拒绝，不能当作 0。
    /// 当作 0 会让"不可定价"悄悄变成"没有强度"，于是配置里写什么都行，
    /// 而卡面上写着 50 PV。
    #[must_use]
    pub fn standing_pool(
        &self,
        kind: tog_core::combat::DamageKind,
    ) -> Option<Vec<tog_core::gear::Standing>> {
        let mut out = self.base_pool()?;
        for c in &self.cond {
            out.extend(tog_core::gear::price(
                c.when.to_core(),
                c.burst.to_core()?,
                kind,
            )?);
        }
        Some(out)
    }

    /// 白值 + 代价，**不含条件的折算**。
    ///
    /// # 为什么引擎必须用这一份，而不是 [`Self::standing_pool`]
    ///
    /// 条件在引擎里是**真触发器**（[`Self::triggers`] → `Unit::with_gear`），
    /// 每次触发都真的多打一下、真的挡一次伤害。而 `standing_pool` 里的
    /// `price()` 是同一条件的**期望值折算**。两个都用，同一个条件就吃两遍——
    /// 2026-12-03 对账时才查出来：量具只吃折算、实机既吃折算又执行触发器，
    /// 于是"同一批单位"在两边差 8% 的攻，而谁都以为对方算的是同一件事。
    ///
    /// 分工从此写死：
    /// - **引擎**用 `base_pool` + 真触发器（兑现什么就吃什么）；
    /// - **定价**用 `standing_pool`（`check_equipment` 的"实算 = 声明"要一个
    ///   与出手机制无关的常数，否则一件装备的 PV 会随目标形状漂）。
    ///
    /// 两个函数都留，是因为它们回答的问题不同，不是因为有一份该删。
    #[must_use]
    pub fn base_pool(&self) -> Option<Vec<tog_core::gear::Standing>> {
        let mut out: Vec<tog_core::gear::Standing> =
            Vec::with_capacity(self.standing.len() + self.drawback.len());
        for s in self.standing.iter().chain(self.drawback.iter()) {
            out.push(tog_core::gear::Standing::new(s.stat.to_core()?, s.pct));
        }
        Some(out)
    }

    /// 引擎侧的触发器列表。
    #[must_use]
    pub fn triggers(&self) -> Vec<tog_core::gear::GearTrigger> {
        self.cond
            .iter()
            .filter_map(|c| {
                Some(tog_core::gear::GearTrigger::new(
                    c.when.to_core(),
                    c.burst.to_core()?,
                ))
            })
            .collect()
    }
}

/// 装备属性维度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum GearStatCfg {
    /// 攻击。
    Atk,
    /// 法强。
    Mag,
    /// 生命。
    Hp,
    /// 物防。
    Def,
    /// 抗性。
    Res,
    /// 暴击率（百分点）。
    CritRate,
    /// 暴击伤害（倍率增量）。
    CritDmg,
    /// 攻速。
    AtkSpeed,
    /// 穿透。
    Pen,
    /// 冷却缩减。
    Cdr,
}

impl GearStatCfg {
    /// 中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Atk => "攻击",
            Self::Mag => "法强",
            Self::Hp => "生命",
            Self::Def => "物防",
            Self::Res => "抗性",
            Self::CritRate => "暴击",
            Self::CritDmg => "暴伤",
            Self::AtkSpeed => "攻速",
            Self::Pen => "穿透",
            Self::Cdr => "冷却",
        }
    }

    /// 转成引擎枚举。`Pen` / `Cdr` 在引擎里没有对应项，返回 `None`。
    #[must_use]
    pub fn to_core(self) -> Option<tog_core::gear::GearStat> {
        use tog_core::gear::GearStat;
        Some(match self {
            Self::Atk => GearStat::Atk,
            Self::Mag => GearStat::Mag,
            Self::Hp => GearStat::Hp,
            Self::Def => GearStat::Def,
            Self::Res => GearStat::Res,
            Self::CritRate => GearStat::CritRate,
            Self::CritDmg => GearStat::CritDmg,
            Self::AtkSpeed => GearStat::AtkSpeed,
            Self::Pen | Self::Cdr => return None,
        })
    }

    /// 这一项可以出现在**白值**里。
    ///
    /// 只有五个线性属性。排除的两类各有理由：
    ///
    /// - **速率类**（攻速/暴击/暴伤）：上限是绝对量，白值按百分比给会让
    ///   "暴击 ×1.25"在暴击 15 的刺客身上是 +3.75pp、在暴击 0 的战士身上是 0。
    ///   同一句话两个意思，就不可能有一个 PV。
    /// - **穿透/冷却**：`Pen` 的价值取决于目标 `DEF`（同一件对不同敌人差 7 倍），
    ///   `Cdr` 没有消费者。它们是条件效果的材料，不是白值。
    #[must_use]
    pub fn is_white_stat(self) -> bool {
        matches!(
            self,
            Self::Atk | Self::Mag | Self::Hp | Self::Def | Self::Res
        )
    }
}

/// 一阶淬炼。
#[derive(Debug, Clone, Deserialize)]
pub struct TierCfg {
    /// 阶数 1..=5。
    pub tier: u8,
    /// 属性倍率。
    pub stat_mult: f32,
    /// 特效倍率。
    pub effect_mult: f32,
    /// 升到该阶的消耗。
    pub cost: u32,
    /// 累计消耗。
    pub cumulative: u32,
}

/// 各阶战力当量。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PvByTierCfg {
    /// T1。
    pub t1: u32,
    /// T2。
    pub t2: u32,
    /// T3。
    pub t3: u32,
    /// T4。
    pub t4: u32,
    /// T5。
    pub t5: u32,
}

impl PvByTierCfg {
    /// 按阶取战力当量（越界返回 0）。
    #[must_use]
    pub fn get(&self, tier: u8) -> u32 {
        match tier {
            1 => self.t1,
            2 => self.t2,
            3 => self.t3,
            4 => self.t4,
            5 => self.t5,
            _ => 0,
        }
    }
}

/// 三槽规则。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct GearSlotsCfg {
    /// 每个神祇的槽数。**这是唯一的件数上限。**
    ///
    /// # `per_team` 为什么在 2026-12-04 退役
    ///
    /// 它原本压在这里，写法是"全队合计三件"，依据是 `docs/04 §4.3` 的
    /// 单局预算（1,500–1,800 淬炼石养一件 T5 或铺三件 T3）。
    ///
    /// 但它与 `per_god` **互相抵消**：四人阵容全队只有三件，一个人最多
    /// 拿到一件多，"每个英雄三槽"永远不会成为约束——那个 3 写在结构里，
    /// 却一次也没生效过。更糟的是它把"同名叠三件"变成不可能：
    /// 一个人叠满三件就吃掉了全队的额度。
    ///
    /// 裁定（2026-12-04）：**全队上限退役，只按每英雄三槽**。代价写在
    /// `docs/18 §6.26`：一局的装备总量上限从 3 变成 `per_god × 上阵数`，
    /// `docs/04 §4.3` 的预算表与 §3.12 的"20 选 3 = 1140 种"要按新上限重算。
    pub per_god: u8,
    /// 是否允许混搭。
    pub mixed_allowed: bool,
    /// 是否可拆卸。
    pub removable: bool,
    /// 铸造是否可回退。
    pub forge_irreversible: bool,
}

/// 自动装备的**下一步**：给哪一尊、穿哪一件。
///
/// # 为什么返回"下一步"，而不是一次性分配
///
/// 两个消费者的形态根本不同：实机的阵容是**边长边补**的（每打出一张牌才多一尊），
/// 量具是一次把整支队伍的 proto 列表交进来。写成一次性分配，两边就得各自推导
/// "现在已经穿成什么样了"；写成"给定当前状态，下一件给谁"，两边都只是循环。
///
/// 这不是抽象的洁癖：2026-12-03 对账时发现两边在这条规则上已经分叉了——
/// 实机按阵容顺序**一尊一件**，量具按原型**把一尊填满**。同一个
/// `TOG_AUTO_EQUIP=3`，一边穿成"三尊各一件"，另一边穿成"一尊三件"。
///
/// # 规则
///
/// 1. 在还有空槽的神里挑**穿得最少**的那一尊（同数取阵容靠前的）。
///    不按阵容顺序把第一尊填满：一个都没穿的时候，"三件都给关胜"会变成规则，
///    而规则该是"每人都有份先"；
/// 2. 给它挑一件**还有空闲份数、且原型相同**的；同原型没货就借第一件有货的。
///    兜底不是仁慈——`combat.ron` 里某个原型没有装备时，"宁可空着"会让
///    自动路径永远少一件，而日志上只会看到"穿得比预期少"，看不出为什么。
///
/// # `gear_free` 为什么是"份数"而不是布尔
///
/// 2026-12-04：同名装备可以有多份（`GearCfg::stack_limit`，1 或 3）。
/// 一个 `bool` 只能回答"这件还能不能分配"，回答不了"还能分几份"——
/// 于是叠到第二件时，自动路径会以为整件都没货了，一件都穿不上。
///
/// 份数由调用方算（`GearEntry::free_copies`），这里只按 `> 0` 判断。
/// 同名上限与每神槽位不在这里判：它们是**穿的时候**的规则
/// （`GearPool::equip`），分配规则不该再写一份。`auto_equip` 拿到
/// `equip` 的失败之后会把该件标成 0 继续试下一件。
#[must_use]
pub fn next_auto_equip(
    god_protos: &[ProtoKeyCfg],
    god_worn: &[u8],
    gear_protos: &[ProtoKeyCfg],
    gear_free: &[u8],
    slots: &GearSlotsCfg,
) -> Option<(usize, usize)> {
    let thinnest = god_protos
        .iter()
        .enumerate()
        .filter(|(i, _)| god_worn.get(*i).copied().unwrap_or(0) < slots.per_god)
        .min_by_key(|(i, _)| (god_worn.get(*i).copied().unwrap_or(0), *i))
        .map(|(i, _)| i)?;
    let proto = god_protos[thinnest];
    let pick = gear_protos
        .iter()
        .enumerate()
        .find(|(i, p)| gear_free.get(*i).copied().unwrap_or(0) > 0 && **p == proto)
        .map(|(i, _)| i)
        .or_else(|| gear_free.iter().position(|n| *n > 0))?;
    Some((pick, thinnest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOTS: GearSlotsCfg = GearSlotsCfg {
        per_god: 3,
        mixed_allowed: true,
        removable: true,
        forge_irreversible: true,
    };

    /// 上限是**每神三件**，不是全队三件。
    ///
    /// 2026-12-04：`per_team` 退役。四尊神能穿 12 件而不是 3 件，
    /// 这正是玩家会说的"每个英雄最多三张"。全队三件那版下，
    /// `per_god: 3` 一次都没生效过——一个人最多拿到一件多。
    #[test]
    fn 每个英雄三件四尊就是十二件() {
        let gods = [
            ProtoKeyCfg::Warrior,
            ProtoKeyCfg::Tank,
            ProtoKeyCfg::Mage,
            ProtoKeyCfg::Support,
        ];
        let gears = [
            ProtoKeyCfg::Warrior,
            ProtoKeyCfg::Tank,
            ProtoKeyCfg::Mage,
            ProtoKeyCfg::Support,
        ];
        let mut free = [3u8; 4];
        let mut worn = [0u8; 4];
        let mut got = Vec::new();
        while let Some((g, god)) = next_auto_equip(&gods, &worn, &gears, &free, &SLOTS) {
            free[g] -= 1;
            worn[god] += 1;
            got.push((g, god));
        }
        assert_eq!(got.len(), 12, "四尊各三件：{got:?}");
        assert!(worn.iter().all(|w| *w == 3), "人人满三件：{worn:?}");
    }

    /// 先给穿得最少的，而不是按阵容顺序把第一尊填满。
    ///
    /// 反过来的话，三件全落在关胜身上——玩家的四尊里三尊裸装，
    /// 而日志上只写着"自动穿上 3 件"，看不出分配偏心。
    #[test]
    fn 先补穿得最少的那一尊() {
        let gods = [ProtoKeyCfg::Warrior, ProtoKeyCfg::Warrior];
        let gears = [ProtoKeyCfg::Warrior, ProtoKeyCfg::Warrior];
        let free = [1u8; 2];
        // 第一尊已经穿了 1 件
        let worn = [1u8, 0];
        let (gear, god) = next_auto_equip(&gods, &worn, &gears, &free, &SLOTS).expect("还有槽");
        assert_eq!(god, 1, "第二尊穿得少，该轮到它");
        assert_eq!(gear, 0);
    }

    /// 同原型优先，没货才借用别的原型。
    #[test]
    fn 同原型优先没货才借用() {
        let gods = [ProtoKeyCfg::Mage];
        let gears = [ProtoKeyCfg::Tank, ProtoKeyCfg::Mage];
        let free = [1u8; 2];
        let worn = [0u8; 1];
        let (gear, _) = next_auto_equip(&gods, &worn, &gears, &free, &SLOTS).expect("能穿");
        assert_eq!(gear, 1, "应当挑法师件，而不是库存里第一件坦克件");
    }

    /// 每神槽位独立生效：`per_god = 1` 时一尊神拿不到第二件。
    #[test]
    fn 每神槽位独立生效() {
        let slots = GearSlotsCfg {
            per_god: 1,
            ..SLOTS
        };
        let gods = [ProtoKeyCfg::Warrior];
        let gears = [ProtoKeyCfg::Warrior, ProtoKeyCfg::Warrior];
        let free = [1u8; 2];
        let worn = [1u8];
        assert_eq!(
            next_auto_equip(&gods, &worn, &gears, &free, &slots),
            None,
            "per_god=1 时这尊神已经满了，而队伍里没有第二尊"
        );
    }

    /// 同一件装备有三份时，能连穿三次给同一尊——同名叠加。
    ///
    /// 这是 2026-12-04 加 `stack_limit` 的直接目的。若 `gear_free` 还是布尔，
    /// 第二份会被当成"整件都没货"，一个人最多穿一件同名装备，
    /// 而卡面上写着"可叠三件"。
    #[test]
    fn 同名三份可以叠给同一尊() {
        let gods = [ProtoKeyCfg::Warrior];
        let gears = [ProtoKeyCfg::Warrior];
        let mut free = [3u8];
        let mut worn = [0u8];
        let mut n = 0;
        while let Some((g, god)) = next_auto_equip(&gods, &worn, &gears, &free, &SLOTS) {
            assert_eq!((g, god), (0, 0), "只有一件装备、一尊神");
            free[g] -= 1;
            worn[god] += 1;
            n += 1;
        }
        assert_eq!(n, 3, "三份全叠给这尊");
    }

    /// 没有空闲份数的装备**不能**被当成候选。
    ///
    /// 这条钉的是 2026-12-03 实机第一局的那个 bug：不可分配的那一堆
    /// （没铸出来 / 已经穿完）若被算成"已穿几件"，规则会当场判定全队已满、
    /// 一件都不给穿。现在它只回答"这件还有几份空闲"。
    ///
    /// 断言写成"三件全穿满"而不是"能返回一个 Some"：只断言不返回 `None`
    /// 的话，一个"永远只给第一件"的实现也能过，而那正是这条 bug 降级之后的样子。
    #[test]
    fn 没有空闲份数的装备不算候选() {
        // 20 件定义，只有 3 件到手，其余 17 件仍是空气。
        let mut gears = [ProtoKeyCfg::Warrior; 20];
        gears[1] = ProtoKeyCfg::Tank;
        gears[2] = ProtoKeyCfg::Mage;
        let gods = [ProtoKeyCfg::Warrior, ProtoKeyCfg::Tank, ProtoKeyCfg::Mage];
        let mut free = [0u8; 20];
        free[0] = 1;
        free[1] = 1;
        free[2] = 1;

        let mut worn = [0u8; 3];
        let mut got = Vec::new();
        while let Some((g, god)) = next_auto_equip(&gods, &worn, &gears, &free, &SLOTS) {
            free[g] -= 1;
            worn[god] += 1;
            got.push((g, god));
        }
        assert_eq!(got.len(), 3, "三件到手就该穿上三件：{got:?}");
        assert!(
            got.iter().any(|(g, _)| *g == 1),
            "坦克件不该被 17 件空气埋掉：{got:?}"
        );
    }

    /// 引擎口径不含条件：`base_pool` 必须比 `standing_pool` 少掉条件那一份。
    ///
    /// 这条测的是"同一个条件不许吃两遍"的**数据结构前提**。
    /// 若哪天有人把 `base_pool` 改回 `standing_pool`，这里先红。
    #[test]
    fn 白值池不含条件折算() {
        let cfg = crate::Config::load_dir(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("config"),
        )
        .expect("配置可加载");
        let mut checked = 0;
        for g in &cfg.equipment.gear {
            if g.cond.is_empty() {
                continue;
            }
            let proto = cfg.combat.prototype(g.target_proto).expect("原型存在");
            let kind = proto.damage.to_kind();
            let base = g.base_pool().expect("白值恒可定价");
            let priced = g.standing_pool(kind).expect("check_equipment 已验可定价");
            assert!(
                priced.len() > base.len(),
                "{} 有条件却没折出额外条目：两边会一样",
                g.name
            );
            checked += 1;
        }
        assert!(checked >= 10, "至少要有十件带条件，否则这条测了个空");
    }
}
