//! 棋手的代价与收益怎么落到一局上：体力、神火、淬炼。
//!
//! # 为什么基数从 `economy.ron` 读，而修正从 `pilot.ron` 读
//!
//! 两张表各管一半：`stamina.start` 回答"没有棋手时是多少"，
//! 棋手的 `cost`/`gain` 回答"这位棋手把它改成多少"。
//! 在任一表里写一个能推出来的数，都会变成双真源——
//! 症状是"改了配置，界面和结算各说一个数"。

use tog_config::Config;
use tog_core::run::Run;

use super::state::Pilot;

impl Pilot {
    /// 起手体力：`clamp(economy 基数 + 棋手修正, 0, max)`。
    ///
    /// # 为什么夹到上限而不是允许超过
    ///
    /// `start` 与 `max` 在 `economy.ron` 里是两个数（8 与 12），
    /// 起手低于上限是常态。夹上界的唯一目的是防"某位棋手 +N 起手"
    /// 把那 4 点预留空间吃掉——那会让第一回合就能花掉一整局的预算。
    /// 夹下界是防负数：`u32` 上回绕会变成四十多亿点体力。
    #[must_use]
    pub fn stamina_start(&self, config: &Config) -> u32 {
        let base = config.economy.stamina.start;
        let max = config.economy.stamina.max;
        let delta = config
            .pilot
            .pilot(self.id)
            .map_or(0, tog_config::pilot::PilotCfg::stamina_start_delta);
        let v = i64::from(base) + i64::from(delta);
        // 夹在 `0..=max` 内之后，`u32::try_from` 一定成功；兜底走 0 而不是
        // `unwrap`，因为这条路径在 release 下不该有能力把整局打成 panic。
        u32::try_from(v.clamp(0, i64::from(max))).unwrap_or(0)
    }

    /// 每回合恢复的体力：`max(0, economy 基数 + 棋手修正)`。
    ///
    /// 不夹上界：`per_turn` 是"每回合给多少"，而 `start_round` 里
    /// `(current + per_turn).min(max)` 已经把它夹住了。在这里再夹一次
    /// 会让"每回合 +5、上限 12"这种配置在两处各算一遍，而两处的边界不一样。
    #[must_use]
    pub fn stamina_per_turn(&self, config: &Config) -> u32 {
        let base = config.economy.stamina.per_turn;
        let delta = config
            .pilot
            .pilot(self.id)
            .map_or(0, tog_config::pilot::PilotCfg::stamina_per_turn_delta);
        u32::try_from((i64::from(base) + i64::from(delta)).max(0)).unwrap_or(0)
    }

    /// 这位棋手的淬炼是否免费（守炉人的收益）。
    ///
    /// 读配置而不是缓存成字段：缓存要在"换棋手 / 重开一局"两处失效，
    /// 而漏掉一处的症状是"重开后淬炼突然收费了"——只在第二局出现。
    #[must_use]
    pub fn reforge_free(&self, config: &Config) -> bool {
        config
            .pilot
            .pilot(self.id)
            .is_some_and(|p| p.reforge_free())
    }

    /// 这位棋手对**神火上限**的修正（穿越者的收益）。
    #[must_use]
    pub fn flame_max_delta(&self, config: &Config) -> i32 {
        config
            .pilot
            .pilot(self.id)
            .map_or(0, tog_config::pilot::PilotCfg::flame_max_delta)
    }

    /// 把神火上限的修正落进一局，返回 `(旧上限, 新上限)`。
    ///
    /// # 为什么正负两侧都要接
    ///
    /// 只接正的那一侧，`FlameMax(-1)` 会变成一条**配置写得出、审计数得出、
    /// 打开游戏却什么都没少**的账。那正是 `DeployCap` 空转两轮的形态，
    /// 也是这一轮 `check_pilot` 加对称性校验要防的东西——校验只能保证
    /// "两侧都标了 live"，保证不了"标了 live 的那两侧都真的改了数"。
    /// 所以这里按符号分两支，两支都落到 `Run` 上。
    ///
    /// 调用方不要拿返回值打日志除非 `before != after`：
    /// 其余四位棋手不碰神火，它们在默认局里必须一行都不多打。
    pub fn apply_flame_max(&self, run: &mut Run, config: &Config) -> (u8, u8) {
        let before = run.flame_max();
        let delta = self.flame_max_delta(config);
        if delta > 0 {
            run.grow_flame_max(u8::try_from(delta).unwrap_or(u8::MAX));
        } else if delta < 0 {
            // `shrink_flame_max` 把当前火一起夹到新上限，这正是"代价"该有的样子：
            // 上限是容错总量，降了就该当场收走超出的那部分。
            run.shrink_flame_max(u8::try_from(-delta).unwrap_or(u8::MAX));
        }
        (before, run.flame_max())
    }
}
