//! 战斗定位：**距离**、**伤害**、**功能**三条轴。
//!
//! # 为什么定位要成为一等公民
//!
//! 在定位上线之前，一张英雄牌进战斗只带三样东西：原型（六种数值形状）、
//! 五行、战技。原型里其实**已经**藏了距离（`range`）与伤害腿（`damage`），
//! 但它们只是数值形状的两个字段：卡面上写"战士 · 物理"，
//! 玩家读到的是"它用物理打人"，读不到"它必须贴脸才能打"。
//! 于是"该把谁放前排"这件事只能靠试错。
//!
//! 三条轴各自回答一个不同的问题，缺一条，布阵就少一条依据：
//!
//! | 轴 | 取值 | 回答的问题 |
//! |---|---|---|
//! | 距离 [`Reach`] | 近战 / 中距 / 远程 | 它要站多近才打得到 |
//! | 伤害 [`DamageKind`] | 物理 / 法术 / 真实 | 它绕不绕得开对方的防御 |
//! | 功能 [`Func`] | 主将 / 坦克 / 法师 / 辅助 / 召唤 | 它在队伍里负责什么 |
//!
//! # 为什么距离与伤害**不**另存一份
//!
//! 它们已经是 [`crate::combat::Unit::range`] 与 [`crate::combat::Unit::dmg_kind`]。
//! 再存一份 `BattleRole { reach, damage }` 就会有两个真相：改配置只改一处，
//! 卡面说"远程"、打起来贴脸——这是本项目反复栽过的坑（见 `docs/19 §7`）。
//!
//! 所以这里的 [`BattleRole`] 是**组合出来的视图**：由 `range` 反推 [`Reach`]、
//! 由 `dmg_kind` 直接取伤害轴、由单位自带的 [`Func`] 取功能轴。
//! 它没有独立的存储，也就没有分叉的可能。
//!
//! # 为什么功能轴是逐人配的
//!
//! 距离与伤害是**原型的形状**（战士贴脸、法师隔排），108 尊逐人写会立刻
//! 分叉成 108 个"我为什么这么远"，而它们全是六个数字的派生。
//! 功能不是：同是战士，李逵是主将（要人保），鲁智深是坦克（保别人）。
//! 这条差异只能逐人写进 `factions.ron`，也是"同原型不同职责"的唯一来源。

use crate::combat::DamageKind;

/// 距离定位。与 [`crate::combat::Unit::range`] 一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Reach {
    /// 近战：纵深 1 格，只能打相邻。必须站前排，够不着就先走。
    Melee,
    /// 中距：纵深 2 格，能越过对方一排。
    Mid,
    /// 远程：纵深 3 格，站在自家后排也够得着对方前排。
    Ranged,
}

impl Reach {
    /// 三条轴，顺序固定（由近到远）。
    pub const ALL: [Self; 3] = [Self::Melee, Self::Mid, Self::Ranged];

    /// 中文名。卡面与战报都用它。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Melee => "近战",
            Self::Mid => "中距",
            Self::Ranged => "远程",
        }
    }

    /// 它对应的攻击距离（战场纵深格）。
    #[must_use]
    pub fn range(self) -> u8 {
        match self {
            Self::Melee => 1,
            Self::Mid => 2,
            Self::Ranged => 3,
        }
    }

    /// 由射程反推距离定位。
    ///
    /// `0` 是"不设限"的哨兵（旧夹具、量具的基准单位）：它没有距离概念，
    /// 归到 [`Reach::Ranged`] 只是因为"打得比谁都远"在展示上最不容易误导。
    /// 真实单位不会走到这一支——`combat.ron` 的六个原型都写了 1..=3。
    #[must_use]
    pub fn of_range(range: u8) -> Self {
        match range {
            0 | 3.. => Self::Ranged,
            2 => Self::Mid,
            _ => Self::Melee,
        }
    }
}

/// 功能定位。回答"它在队伍里负责什么"。
///
/// # 为什么是这五个
///
/// 它们覆盖了自走棋里**所有会被玩家当成"位置用途"来思考**的角色：
/// 谁站前排挨打、谁站后排输出、谁提供增益、谁靠数量施压。
/// 原型（六种数值形状）回答"它有多强"，功能回答"它该站哪、跟谁配"。
///
/// # 为什么不叫"职业"
///
/// 职业（`ProtoKey`）是数值形状，功能是战术角色。两者刻意允许错位：
/// 花荣是游侠（形状）也是主将（功能），徐宁是坦克（形状）但功能是主将，
/// 因为他的价值在钩镰枪破骑而不是挨打。**错位本身就是卡牌性格。**
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Func {
    /// 主将（ADC）：持续输出核心，优先收割残血。
    Carry,
    /// 坦克：顶前排承伤，选靶与旧口径一致（最近、同列最前）。
    Guard,
    /// 法师：范围压制，优先打**最密的一列**。
    Mage,
    /// 辅助：低输出，靠词条与增益吃饭。
    Support,
    /// 召唤：靠召唤物/分身施压，词条链上多一跳。
    Summoner,
}

impl Func {
    /// 全五种，顺序固定（配置校验、卡面文案都靠它）。
    pub const ALL: [Self; 5] = [
        Self::Carry,
        Self::Guard,
        Self::Mage,
        Self::Support,
        Self::Summoner,
    ];

    /// 中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Carry => "主将",
            Self::Guard => "坦克",
            Self::Mage => "法师",
            Self::Support => "辅助",
            Self::Summoner => "召唤",
        }
    }

    /// 配置里的英文键（`factions.ron` / `enemy_cards.ron` 用它）。
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Carry => "Carry",
            Self::Guard => "Guard",
            Self::Mage => "Mage",
            Self::Support => "Support",
            Self::Summoner => "Summoner",
        }
    }
}

/// 三条轴的组合视图。**不存储**，只用于展示与一次性换算。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BattleRole {
    /// 距离定位。
    pub reach: Reach,
    /// 伤害定位。
    pub damage: DamageKind,
    /// 功能定位。
    pub func: Func,
}

impl BattleRole {
    /// 由射程、伤害腿、功能装配。
    #[must_use]
    pub fn of(range: u8, damage: DamageKind, func: Func) -> Self {
        Self {
            reach: Reach::of_range(range),
            damage,
            func,
        }
    }

    /// 卡面上一行，例如 `近战·物理·坦克`。
    ///
    /// 用中点而不是空格：卡宽只有 112px（约 20 个汉字列），
    /// 三个词加两个空格会先撞上折行，而折行会把下面那行顶掉（`docs/18 §6.12`）。
    #[must_use]
    pub fn label(&self) -> String {
        format!(
            "{}·{}·{}",
            self.reach.name(),
            self.damage.name(),
            self.func.name()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 射程与距离定位必须互为反函数，且**只有** 1/2/3 三个真实取值。
    #[test]
    fn 射程与距离定位互为反函数() {
        for reach in Reach::ALL {
            assert_eq!(Reach::of_range(reach.range()), reach);
        }
        assert_eq!(Reach::Melee.range(), 1);
        assert_eq!(Reach::Mid.range(), 2);
        assert_eq!(Reach::Ranged.range(), 3);
    }

    /// 哨兵 0 与超界值必须落在"远程"，不能 panic，也不能落回近战。
    ///
    /// 落回近战会让一个没配射程的旧单位在卡面上显示"近战"，
    /// 然后在战斗里被 `range == 0` 放行去打任何人——卡面与规则对不上。
    #[test]
    fn 未设射程归远程() {
        assert_eq!(Reach::of_range(0), Reach::Ranged);
        assert_eq!(Reach::of_range(9), Reach::Ranged);
    }

    /// 伤害轴三种都要有中文名（卡面不许出现 `True` 这种英文）。
    #[test]
    fn 三种伤害都有中文名() {
        assert_eq!(DamageKind::Physical.name(), "物理");
        assert_eq!(DamageKind::Magical.name(), "法术");
        assert_eq!(DamageKind::True.name(), "真实");
    }

    /// 卡面一行必须能塞进 20 个显示列（汉字 2 列）。
    #[test]
    fn 定位文案不折行() {
        for reach in Reach::ALL {
            for damage in [DamageKind::Physical, DamageKind::Magical, DamageKind::True] {
                for func in Func::ALL {
                    let line = BattleRole::of(reach.range(), damage, func).label();
                    let cols: usize = line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
                    assert!(cols <= 16, "「{line}」占 {cols} 列，会折行");
                }
            }
        }
    }

    /// 五功能的中文名不得与"职业名"混淆：这里只钉住映射本身。
    #[test]
    fn 功能中文名固定() {
        let names: Vec<&str> = Func::ALL.iter().map(|f| f.name()).collect();
        assert_eq!(names, ["主将", "坦克", "法师", "辅助", "召唤"]);
    }
}
