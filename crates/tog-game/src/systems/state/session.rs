//! session —— 一场战斗的记录：`BattleLog`（战报）与 `BattleSession`（推进态）。
//!
//! 两者都是资源，因为战斗是确定性的：推进逻辑必须在一个系统里跑完，
//! 拆进多个系统会让"同一份输入同一份结果"变成运行时才成立的巧合。

use super::*;
/// 已完成的战斗与战报缓冲。
///
/// 战报是 `docs/08 P2` 的验收线：「让失败可归因」。所以这里存的是**已翻译成人话**的行，
/// 不是 `BattleEvent` 原样——UI 层不该知道 `attacker: 27` 是谁。
#[derive(Resource, Default)]
pub struct BattleLog {
    /// 最近的若干行，新的在前。
    pub lines: VecDeque<String>,
    /// 已结算的场次。
    pub fights: u32,
    /// 玩家赢下的场次。
    pub wins: u32,
}

impl BattleLog {
    /// 最多保留的行数。再多屏幕放不下，也没有人会往上翻。
    pub const CAP: usize = 9;

    /// 追加一行，超出上限时丢弃最旧的。
    pub fn push(&mut self, line: impl Into<String>) {
        self.lines.push_front(line.into());
        while self.lines.len() > Self::CAP {
            self.lines.pop_back();
        }
    }
}

/// 当前这一场战斗。
#[derive(Resource)]
pub struct BattleSession {
    /// 规则层战斗实例。
    pub battle: Battle,
    /// 帧累加器：把渲染帧的零碎 delta 攒成逻辑帧。
    ///
    /// `pub(crate)`：推进在 [`super::battle`] 里，而它是这个字段唯一的读者。
    /// 收窄成私有会把"谁在推战斗"变成一件要么读文件、要么改可见性的事。
    pub(crate) acc: f32,
    /// 敌方来源房间号（来自 `enemies.ron`），战报里要报出来。
    pub room: u8,
    /// 这一场的**全局波次号**（1 起），开战那一刻就记死。
    ///
    /// # 为什么要存，而不是结算时再算
    ///
    /// 战报的"第 N 波"原来读 `run.cleared_waves()`（= 已清波数），
    /// 而 `开始战斗` 那一行读 `run.wave_no()`（= 已清 + 1）。两者在**赢**的
    /// 那一场恰好相等，输了就差一 —— 于是幕二 BOSS 那一场，控制台写的是
    /// `开始战斗：第 18 波` / `战斗结果：[败] 第 17 波`，同一次战斗两个编号。
    ///
    /// 结算会推进游标（赢则 +1、输则不动），所以"结算时再算"永远要
    /// 分胜败两种情况各加一个数，而那个 if 就是第二个真源。
    /// 开战时算一次、存下来，两边读同一个值——这是唯一不会漂的口径。
    pub wave_no: usize,
    /// 敌方总战力，用于战报对比。
    pub enemy_pv: f32,
    /// 玩家总战力。
    pub player_pv: f32,
    /// 己方单位 id，**按 `Roster.gods()` 的顺序**排列。
    ///
    /// 为什么单存一张表：单位牌要按"第几尊神"去查血量，而
    /// `begin_battle` 给玩家单位编号用的是 `下标 + 1` —— 那是个隐式约定，
    /// 一旦哪天改成全局递增（或混入敌人 id），这张牌会安静地显示错人的血。
    /// 存一份显式映射，代价是一个 `Vec<u32>`，换来的是"改编号不会错人"。
    pub player_ids: Vec<u32>,
}

impl BattleSession {
    /// 己方第 `slot` 尊（`Roster.gods()` 的下标）的（血量比, 行动条比）。
    ///
    /// 行动条就是玩家眼里的"蓝条"：它是这个游戏里唯一一条"正在积累、
    /// 满了就出手"的资源。技能系统落地后如果引入真正的法力，
    /// 换的是这个函数的数据来源，调用方一行都不用改。
    #[must_use]
    pub fn player_bars(&self, slot: usize) -> Option<(f32, f32)> {
        let id = *self.player_ids.get(slot)?;
        self.bars_of(id)
    }

    /// 任意单位的（血量比, 行动条比），不分敌我。
    ///
    /// 敌方 HUD 必须走这一条，而不是在 `unit_plate` 里自己再除一次——
    /// 两处各写一遍除法，会出现"我方血条按自身上限归一见底、敌方按别的口径"
    /// 这种只在残血时才看得出的偏差，而那时玩家已经在下判断了。
    #[must_use]
    pub fn bars_of(&self, unit_id: u32) -> Option<(f32, f32)> {
        let unit = self.battle.units.iter().find(|u| u.id == unit_id)?;
        let hp = (unit.hp / unit.stats.max_hp.max(1e-6)).clamp(0.0, 1.0);
        // 行动条上限是 100（`tog-core::combat` 的出手阈值），不是 1.0。
        Some((hp, (unit.atb / 100.0).clamp(0.0, 1.0)))
    }

    /// 己方第 `slot` 尊（`Roster.gods()` 的下标）在本波是否已经阵亡。
    ///
    /// # 为什么要有这一条
    /// 阵亡之后这块头顶牌不该继续挂在半空：模型已经倒下、化掉、隐藏，
    /// 牌却还在原地显示 0 血——玩家看到的是"一具尸体还在被读取"，
    /// 而规则层早就把它从选靶与出手里剔掉了。
    ///
    /// 查不到单位时返回 `false`（没上阵 ≠ 阵亡）：整备期与"刚布阵还没开战"
    /// 都会走这条路，把它们当成阵亡会让牌一闪一闪。
    #[must_use]
    pub fn player_down(&self, slot: usize) -> bool {
        self.player_ids
            .get(slot)
            .and_then(|id| self.battle.units.iter().find(|u| u.id == *id))
            .is_some_and(|u| !u.alive)
    }
}
