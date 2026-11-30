//! 确定性战斗引擎。
//!
//! # 零随机（docs/02 §1）
//! 这个文件里**不允许出现任何随机数**。暴击改写为计数制：每 N 次攻击必暴击第 N 次。
//! 理由不是洁癖——有随机数，玩家就无法从失败中学习，会把失败归因于运气然后重复同样错误。
//!
//! # 为什么要有血量维度（docs/12 §6 的结论）
//! 上一版模拟器用 `PV >= need` 的布尔判定，导致胜率对战力是**阶跃函数**：
//! 战力 +2% 能让胜率从 18.6% 跳到 47.5%。这种模型下配平无法插值。
//! 本引擎改为真实推进血量，胜负由"谁先被打空"决定，并保留超时按剩余血量比例判定。

use crate::level::{Grade, level_mult};

/// 战斗超时（秒）。超时后按剩余血量比例判胜负（docs/02 §2）。
pub const BATTLE_TIMEOUT_SECS: f32 = 45.0;

/// 逻辑帧率。所有战斗结算固定在此频率，与渲染帧率解耦。
pub const TICK_HZ: f32 = 60.0;

/// 减免公式的软上限常数。`DEF/(DEF+300)`，DEF=300 时减免 50%。
pub const MITIGATION_K: f32 = 300.0;
/// 减免率硬上限。没有这条，堆防会变成无敌。
pub const MITIGATION_CAP: f32 = 0.75;

/// 阵营。目前只需区分敌我。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Player,
    Enemy,
}

impl Side {
    pub fn opposite(self) -> Side {
        match self {
            Side::Player => Side::Enemy,
            Side::Enemy => Side::Player,
        }
    }
}

/// 九宫阵位。`row` 0 为前排（承伤最重），`col` 0 为最左。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BoardPos {
    pub row: u8,
    pub col: u8,
}

impl BoardPos {
    pub const fn new(row: u8, col: u8) -> Self {
        Self { row, col }
    }
}

/// 战斗属性。基准值对应 1 级裸装（docs/02 §3）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub atk: f32,
    pub mag: f32,
    pub max_hp: f32,
    pub def: f32,
    pub res: f32,
    /// 行动条填充速率。0.80 = 每 2.08 秒出手一次。
    pub atk_speed: f32,
    /// 暴击率的百分比值（25.0 表示 25%），用于换算计数周期。
    pub crit_rate: f32,
    /// 暴击伤害倍率。默认 1.5。
    pub crit_dmg: f32,
    /// 穿透比例 0..1。
    pub pen: f32,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            atk: 100.0,
            mag: 100.0,
            max_hp: 1000.0,
            def: 50.0,
            res: 50.0,
            atk_speed: 0.80,
            crit_rate: 0.0,
            crit_dmg: 1.5,
            pen: 0.0,
        }
    }
}

/// 计数制暴击。`need == 0` 表示永不暴击。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CritCounter {
    /// 每 `need` 次攻击暴击一次。
    pub need: u32,
    /// 已累计的攻击次数。
    pub count: u32,
}

impl CritCounter {
    /// 由暴击率百分比换算周期。`25%` → 每 4 次第 4 次暴击。
    pub fn from_rate(rate_pct: f32) -> Self {
        if rate_pct <= 0.0 {
            return Self { need: 0, count: 0 };
        }
        let need = (100.0 / rate_pct).ceil().max(1.0) as u32;
        Self { need, count: 0 }
    }

    /// 记录一次攻击，返回本次是否暴击。
    pub fn register_hit(&mut self) -> bool {
        if self.need == 0 {
            return false;
        }
        self.count += 1;
        if self.count >= self.need {
            self.count = 0;
            true
        } else {
            false
        }
    }

    /// 每波开始重置计数（docs/02 §1）。
    pub fn reset(&mut self) {
        self.count = 0;
    }
}

/// 战斗单位。
#[derive(Debug, Clone)]
pub struct Unit {
    pub id: u32,
    pub side: Side,
    pub level: u16,
    pub stats: Stats,
    pub pos: BoardPos,
    pub hp: f32,
    pub atb: f32,
    pub crit: CritCounter,
    pub alive: bool,
}

impl Unit {
    /// 按等级与属性构造单位。`hp` 初始化为满。
    pub fn new(id: u32, side: Side, level: u16, stats: Stats, pos: BoardPos) -> Self {
        let hp = stats.max_hp;
        Self {
            id,
            side,
            level,
            stats,
            pos,
            hp,
            atb: 0.0,
            crit: CritCounter::from_rate(stats.crit_rate),
            alive: true,
        }
    }

    /// 该单位的等级战力倍率。
    pub fn power_mult(&self) -> f32 {
        level_mult(self.level)
    }

    /// 是否可被「神威碾压」：自身已达 999 级，且目标等级低于自身 50%。
    pub fn crushes(&self, target: &Unit) -> bool {
        Grade::of(self.level).has_crushing() && (target.level as f32) < (self.level as f32) * 0.5
    }
}

/// 有效减免率。先算穿透，再套 `DEF/(DEF+K)`，最后封顶。
pub fn mitigation(def: f32, pen: f32) -> f32 {
    let effective_def = (def * (1.0 - pen.clamp(0.0, 1.0))).max(0.0);
    (effective_def / (effective_def + MITIGATION_K)).min(MITIGATION_CAP)
}

/// 单次伤害（docs/02 §4.1）。纯函数，无状态。
///
/// `supp` 是神威碾压等外部增伤系数，平时传 1.0。
pub fn damage(
    atk: f32,
    target_def: f32,
    pen: f32,
    crit_mult: f32,
    skill_mult: f32,
    supp: f32,
) -> f32 {
    let mit = mitigation(target_def, pen);
    (atk * (1.0 - mit) * crit_mult * skill_mult * supp).max(0.0)
}

/// 一条战报记录。战报的存在意义是「让失败可归因」（docs/08 P2 验收线）。
#[derive(Debug, Clone, PartialEq)]
pub enum BattleEvent {
    Attack {
        tick: u32,
        attacker: u32,
        target: u32,
        damage: f32,
        crit: bool,
        crushed: bool,
        target_hp_left: f32,
    },
    Death {
        tick: u32,
        unit: u32,
        side: Side,
    },
    Timeout {
        winner: Option<Side>,
        player_hp_ratio: f32,
        enemy_hp_ratio: f32,
    },
}

/// 战斗结束原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BattleResult {
    /// 一方全灭。
    Annihilation(Side),
    /// 超时，按剩余血量比例判定；比例相同为平局。
    Timeout(Option<Side>),
}

/// 确定性战斗状态机。
pub struct Battle {
    pub units: Vec<Unit>,
    pub tick: u32,
    pub log: Vec<BattleEvent>,
    pub result: Option<BattleResult>,
}

impl Battle {
    pub fn new(mut units: Vec<Unit>) -> Self {
        // 初始排序：行 → 列 → id。保证 ATB 同值时出手顺序完全确定。
        units.sort_by_key(|u| (u.pos.row, u.pos.col, u.side == Side::Enemy, u.id));
        Self {
            units,
            tick: 0,
            log: Vec::new(),
            result: None,
        }
    }

    /// 某方存活单位的当前血量总和。
    pub fn hp_sum(&self, side: Side) -> f32 {
        self.units
            .iter()
            .filter(|u| u.side == side && u.alive)
            .map(|u| u.hp.max(0.0))
            .sum()
    }

    /// 某方初始血量总和。
    pub fn max_hp_sum(&self, side: Side) -> f32 {
        self.units
            .iter()
            .filter(|u| u.side == side)
            .map(|u| u.stats.max_hp)
            .sum()
    }

    fn alive_count(&self, side: Side) -> usize {
        self.units
            .iter()
            .filter(|u| u.side == side && u.alive)
            .count()
    }

    /// 按 id 查单位。战报里记的是 id，UI 与测试都通过它反查。
    pub fn index_of(&self, id: u32) -> Option<usize> {
        self.units.iter().position(|u| u.id == id)
    }

    /// 目标选择（docs/02 §6）。完全确定，无随机。
    ///
    /// 规则：优先同列最前排；同列无人则取列距最近的列，再取该列最前排。
    fn pick_target(&self, attacker: &Unit) -> Option<usize> {
        let enemy = attacker.side.opposite();

        let candidate = |idx: usize, col: u8| {
            let u = &self.units[idx];
            u.side == enemy && u.alive && u.pos.col == col
        };

        // 先看同列：取 row 最小（最前）者
        let same_col: Option<usize> = (0..self.units.len())
            .filter(|&i| candidate(i, attacker.pos.col))
            .min_by_key(|&i| (self.units[i].pos.row, self.units[i].id));

        if same_col.is_some() {
            return same_col;
        }

        // 同列无人：按列距升序找最近列
        let mut best: Option<(u8, usize)> = None;
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.side != enemy || !u.alive {
                continue;
            }
            let dist = u.pos.col.abs_diff(attacker.pos.col);
            let key = (dist, u.pos.row, u.id);
            match best {
                None => best = Some((dist, i)),
                Some((bd, bi)) => {
                    let bkey = (bd, self.units[bi].pos.row, self.units[bi].id);
                    if key < bkey {
                        best = Some((dist, i));
                    }
                }
            }
        }
        best.map(|(_, i)| i)
    }

    /// 推进一个逻辑帧。返回是否已分出胜负。
    pub fn step(&mut self, dt: f32) -> bool {
        if self.result.is_some() {
            return true;
        }

        self.tick += 1;

        // ① ATB 填充
        for u in self.units.iter_mut() {
            if u.alive {
                u.atb += u.stats.atk_speed * TICK_HZ * dt;
            }
        }

        // ② 收集本帧可行动者，按 (row, col, side, id) 排序保证确定性
        let mut ready: Vec<usize> = self
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.alive && u.atb >= 100.0)
            .map(|(i, _)| i)
            .collect();
        ready.sort_by_key(|&i| {
            let u = &self.units[i];
            (u.pos.row, u.pos.col, u.side == Side::Enemy, u.id)
        });

        // ③ 逐个行动
        for idx in ready {
            // 行动前可能已被同帧其他单位击杀
            if !self.units[idx].alive {
                continue;
            }
            self.units[idx].atb -= 100.0;

            let Some(target_idx) = self.pick_target(&self.units[idx]) else {
                continue;
            };

            // 借用拆分，三步走，避免同时持有两个可变借用：
            // ① 推进暴击计数（只碰 attacker）——必须真正推进一次，不能只判定
            let crit = self.units[idx].crit.register_hit();

            // ② 计算伤害（只读双方）
            let (dmg, crushed) = {
                let attacker = &self.units[idx];
                let target = &self.units[target_idx];
                let crushed = attacker.crushes(target);
                let crit_mult = if crit { attacker.stats.crit_dmg } else { 1.0 };
                let supp = if crushed { 3.0 } else { 1.0 };
                let dmg = damage(
                    attacker.stats.atk,
                    target.stats.def,
                    attacker.stats.pen,
                    crit_mult,
                    1.0,
                    supp,
                );
                (dmg, crushed)
            };

            // ③ 落伤害（只碰 target）
            let target = &mut self.units[target_idx];
            target.hp -= dmg;
            let killed = target.hp <= 0.0;
            if killed {
                target.hp = 0.0;
                target.alive = false;
            }
            let hp_left = target.hp;

            self.log.push(BattleEvent::Attack {
                tick: self.tick,
                attacker: self.units[idx].id,
                target: self.units[target_idx].id,
                damage: dmg,
                crit,
                crushed,
                target_hp_left: hp_left,
            });

            if killed {
                let side = self.units[target_idx].side;
                let id = self.units[target_idx].id;
                self.log.push(BattleEvent::Death {
                    tick: self.tick,
                    unit: id,
                    side,
                });
            }
        }

        // ④ 判胜负
        if self.alive_count(Side::Enemy) == 0 {
            self.result = Some(BattleResult::Annihilation(Side::Player));
            return true;
        }
        if self.alive_count(Side::Player) == 0 {
            self.result = Some(BattleResult::Annihilation(Side::Enemy));
            return true;
        }

        // ⑤ 超时按血量比例判（这是"加维度"的核心）
        let elapsed = self.tick as f32 / TICK_HZ;
        if elapsed >= BATTLE_TIMEOUT_SECS {
            let p = self.hp_sum(Side::Player) / self.max_hp_sum(Side::Player).max(1.0);
            let e = self.hp_sum(Side::Enemy) / self.max_hp_sum(Side::Enemy).max(1.0);
            // 只有真正数值相等才算平局。早先用 |p-e| < 0.02 判平局，
            // 会把"双方都几乎满血"判成平局——超时本意是"进攻方没在时限内解决战斗"，
            // 那种情况必须给出明确胜方，否则玩家无法判断自己该改进什么。
            const EPS: f32 = 1e-6;
            let winner = if p > e + EPS {
                Some(Side::Player)
            } else if e > p + EPS {
                Some(Side::Enemy)
            } else {
                None
            };
            self.log.push(BattleEvent::Timeout {
                winner,
                player_hp_ratio: p,
                enemy_hp_ratio: e,
            });
            self.result = Some(BattleResult::Timeout(winner));
            return true;
        }

        false
    }

    /// 跑到分出胜负（或超时）。返回结果。
    pub fn run_to_end(&mut self) -> BattleResult {
        let dt = 1.0 / TICK_HZ;
        // 上限 = 超时帧数 + 余量，防止逻辑错误导致死循环
        let max_ticks = (BATTLE_TIMEOUT_SECS * TICK_HZ) as u32 + 10;
        while self.result.is_none() && self.tick < max_ticks {
            self.step(dt);
        }
        self.result.unwrap_or(BattleResult::Timeout(None))
    }

    /// 玩家是否获胜。
    pub fn player_won(&self) -> bool {
        matches!(
            self.result,
            Some(BattleResult::Annihilation(Side::Player))
                | Some(BattleResult::Timeout(Some(Side::Player)))
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(id: u32, side: Side, level: u16, pos: BoardPos) -> Unit {
        Unit::new(id, side, level, Stats::default(), pos)
    }

    #[test]
    fn 减免公式锚点() {
        // 文档 §4.1 给的三个锚点
        assert!((mitigation(50.0, 0.0) - 0.142857).abs() < 1e-4);
        assert!((mitigation(300.0, 0.0) - 0.5).abs() < 1e-6);
        assert!((mitigation(900.0, 0.0) - 0.75).abs() < 1e-6);
        // 超过 900 必须封顶，否则堆防无敌
        assert!((mitigation(9000.0, 0.0) - 0.75).abs() < 1e-6);
    }

    #[test]
    fn 穿透降低有效防御() {
        let plain = mitigation(300.0, 0.0);
        let pierced = mitigation(300.0, 0.5);
        assert!(pierced < plain);
        assert!((pierced - 0.333333).abs() < 1e-4);
    }

    #[test]
    fn 计数制暴击每四次触发一次() {
        let mut c = CritCounter::from_rate(25.0);
        assert_eq!(c.need, 4);
        let hits: Vec<bool> = (0..8).map(|_| c.register_hit()).collect();
        assert_eq!(
            hits,
            vec![false, false, false, true, false, false, false, true],
            "25% 应等价于每 4 次第 4 次暴击"
        );
    }

    #[test]
    fn 零暴击率永不暴击() {
        let mut c = CritCounter::from_rate(0.0);
        assert_eq!(c.need, 0);
        for _ in 0..100 {
            assert!(!c.register_hit());
        }
    }

    #[test]
    fn 每波重置后重新计数() {
        let mut c = CritCounter::from_rate(50.0); // need = 2
        assert!(!c.register_hit());
        assert!(c.register_hit());
        c.reset();
        assert!(!c.register_hit(), "重置后应重新从第 1 次算起");
    }

    #[test]
    fn atb出手间隔符合文档() {
        // AS=0.80 → 2.08 秒出手；用帧数验证
        let mut u = unit(1, Side::Player, 1, BoardPos::new(0, 0));
        let dt = 1.0 / TICK_HZ;
        let mut ticks = 0;
        while u.atb < 100.0 && ticks < 1000 {
            u.atb += u.stats.atk_speed * TICK_HZ * dt;
            ticks += 1;
        }
        let secs = ticks as f32 / TICK_HZ;
        assert!((secs - 2.08).abs() < 0.05, "实际 {secs:.3}s，应约 2.08s");
    }

    #[test]
    fn 同列优先选最前排() {
        let attacker = unit(1, Side::Player, 100, BoardPos::new(1, 1));
        let back = unit(2, Side::Enemy, 100, BoardPos::new(2, 1));
        let front = unit(3, Side::Enemy, 100, BoardPos::new(0, 1));
        let b = Battle::new(vec![attacker, back, front]);
        // Battle::new 会按阵位重排，必须按 id 反查而不是假设索引
        let ai = b.index_of(1).expect("attacker 存在");
        let ti = b.pick_target(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 3, "应打同列最前排 (row 0)");
    }

    #[test]
    fn 同列无人时取最近列() {
        let attacker = unit(1, Side::Player, 100, BoardPos::new(1, 0));
        let far = unit(2, Side::Enemy, 100, BoardPos::new(0, 2));
        let near = unit(3, Side::Enemy, 100, BoardPos::new(0, 1));
        let b = Battle::new(vec![attacker, far, near]);
        let ai = b.index_of(1).expect("attacker 存在");
        let ti = b.pick_target(&b.units[ai]).expect("应有目标");
        assert_eq!(b.units[ti].id, 3, "应打列距更近的 col 1");
    }

    #[test]
    fn 阵位排序保证出手确定性() {
        // new() 的排序键：(row, col, side==Enemy, id)
        let b = Battle::new(vec![
            unit(9, Side::Enemy, 1, BoardPos::new(0, 0)),
            unit(5, Side::Player, 1, BoardPos::new(0, 0)),
            unit(1, Side::Player, 1, BoardPos::new(0, 1)),
        ]);
        let order: Vec<u32> = b.units.iter().map(|u| u.id).collect();
        // 同为 (row0,col0) 时玩家先于敌人；col1 排在 col0 之后
        assert_eq!(order, vec![5, 9, 1]);
    }

    #[test]
    fn 完全确定性_同输入同结果() {
        let build = || {
            let mut units = Vec::new();
            for i in 0..3u32 {
                units.push(unit(i + 1, Side::Player, 200, BoardPos::new(0, i as u8)));
                units.push(unit(i + 10, Side::Enemy, 200, BoardPos::new(0, i as u8)));
            }
            Battle::new(units)
        };
        let mut a = build();
        let mut b = build();
        let ra = a.run_to_end();
        let rb = b.run_to_end();
        assert_eq!(ra, rb);
        assert_eq!(a.tick, b.tick, "帧数必须一致");
        assert_eq!(a.log.len(), b.log.len(), "战报长度必须一致");
    }

    #[test]
    fn 战力悬殊时强者获胜() {
        let mut units = Vec::new();
        units.push(unit(1, Side::Player, 999, BoardPos::new(0, 0)));
        units.push(unit(2, Side::Enemy, 1, BoardPos::new(0, 0)));
        let mut b = Battle::new(units);
        b.run_to_end();
        assert!(b.player_won());
    }

    #[test]
    fn 神威碾压只对等级低于自身一半的目标生效() {
        let boss = unit(1, Side::Player, 999, BoardPos::new(0, 0));
        let weak = unit(2, Side::Enemy, 400, BoardPos::new(0, 0));
        let strong = unit(3, Side::Enemy, 600, BoardPos::new(0, 0));
        assert!(boss.crushes(&weak), "400 < 999×0.5，应触发碾压");
        assert!(!boss.crushes(&strong), "600 > 999×0.5，不应触发");
    }

    #[test]
    fn 未到999级不触发碾压() {
        let lv500 = unit(1, Side::Player, 500, BoardPos::new(0, 0));
        let weak = unit(2, Side::Enemy, 1, BoardPos::new(0, 0));
        assert!(!lv500.crushes(&weak), "碾压是 999 级专属机制");
    }

    #[test]
    fn 超时按血量比例判定而不是直接判负() {
        // 双方都极硬，45 秒打不死，看血量比例
        let mut hard = Stats::default();
        hard.max_hp = 1_000_000.0;
        hard.atk = 1.0;
        hard.def = 800.0;

        let mut units = Vec::new();
        units.push(Unit::new(1, Side::Player, 100, hard, BoardPos::new(0, 0)));
        let mut enemy_stats = hard;
        enemy_stats.max_hp = 1_000.0; // 敌人血更少，所以比例掉得更快
        units.push(Unit::new(
            2,
            Side::Enemy,
            100,
            enemy_stats,
            BoardPos::new(0, 0),
        ));

        let mut b = Battle::new(units);
        let r = b.run_to_end();
        assert!(
            matches!(r, BattleResult::Timeout(_)),
            "硬到打不死时应走超时分支，实际 {r:?}"
        );
        assert!(b.player_won(), "玩家血量比例更高，超时应判玩家胜");
    }

    #[test]
    fn 全灭判定优先于超时() {
        let mut units = Vec::new();
        units.push(unit(1, Side::Player, 300, BoardPos::new(0, 0)));
        units.push(unit(2, Side::Enemy, 1, BoardPos::new(0, 0)));
        let mut b = Battle::new(units);
        let r = b.run_to_end();
        assert_eq!(r, BattleResult::Annihilation(Side::Player));
        assert!(b.tick < (BATTLE_TIMEOUT_SECS * TICK_HZ) as u32);
    }
}
