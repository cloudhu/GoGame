//! 棋手层：局内 1–6 级、人口上限、天赋记录。
//!
//! # 这一层为什么在 game 而不在 core
//!
//! 规则（加经验、连升、抽候选）在 `tog_core::pilot` 里，那里零依赖、可秒级单测。
//! 本文件只做三件事：从配置装配一个 [`Pilot`]、把等级翻成这一局的上限、
//! 记录已经拿过的天赋。
//!
//! 把它独立成模块而不是塞进 `cards.rs`：体力与棋手共用同一笔预算，
//! 但它们的**规则**不是一个东西。写在一起之后，下一个改体力的人会顺手改到棋手，
//! 而这两处的失败模式完全不同——体力算错是"多买一张牌"，棋手算错是"整局少一个人"。
//!
//! # 等级从哪来
//!
//! 正常路径是经验（每波 +2、花 2 体力买 2 经验）。
//! `TOG_DEMO_PILOT_LV=n` 可强制指定，供截图与"直接从后期开始试"。
//!
//! # 这里没有"已拿的天赋"
//!
//! 天赋三选一需要"升级时弹三个候选"的界面与"选了立刻生效"的消费点。
//! 前者要 UI，后者要战斗层的属性乘区——两样都还没有。
//! 所以本资源只记等级与身份，不记天赋：**记了却没人读的字段，
//! 下一个人会以为它在生效**。等三选一做起来时再加，那时它一加就有消费者。
//! 这是 `docs/16 §1.2` 明写过的开关——文档声明了而代码没有，就是一句空话，
//! 所以它在本文件里有了落点。

use bevy::prelude::*;
use tog_config::Config;
use tog_config::pilot::PilotId;
use tog_core::pilot::{LevelUp, MAX_LEVEL, PilotProgress};

/// 棋手资源。
#[derive(Resource)]
pub struct Pilot {
    /// 身份。决定主动技与可用铭文（铭文运行时尚未建立，见 `docs/18 §5`）。
    pub id: PilotId,
    /// 等级与经验。
    pub progress: PilotProgress,
}

impl Pilot {
    /// 按配置与环境变量装配。
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        let mut me = Self {
            id: PilotId::Ascetic,
            progress: PilotProgress::new(),
        };
        if let Some(lv) = demo_level() {
            me.progress = PilotProgress::at_level(lv);
        }
        // 配置越短越该早报错；`check_pilot` 已保证六级齐，这里只是把错误说清楚。
        debug_assert!(config.pilot.levels.len() >= usize::from(MAX_LEVEL));
        me
    }

    /// 当前等级。
    #[must_use]
    pub fn level(&self) -> u8 {
        self.progress.level()
    }

    /// 棋手的中文名（配置里那一份，不在代码里另写一遍）。
    #[must_use]
    pub fn name<'a>(&self, config: &'a Config) -> &'a str {
        config
            .pilot
            .pilot(self.id)
            .map_or("棋手", |p| p.name.as_str())
    }

    /// 这一级允许的上阵人数。
    #[must_use]
    pub fn deploy_cap(&self, config: &Config) -> u8 {
        config.pilot.level(self.level()).deploy_cap
    }

    /// 这一级能刷到的最高商店阶位。
    ///
    /// 商店层还没建，这个值现在只出现在界面上——但它必须是**从配置读的**，
    /// 而不是界面上写死的"6 阶"，否则商店建起来那天会发现两处不一致。
    #[must_use]
    pub fn tier_cap(&self, config: &Config) -> u8 {
        config.pilot.level(self.level()).tier_cap
    }

    /// 升到下一级还差多少经验。满级返回 `None`。
    #[must_use]
    pub fn to_next(&self, config: &Config) -> Option<u32> {
        let curve = xp_curve(config);
        self.progress.remaining(&curve)
    }

    /// 加经验，返回升级事件。调用方负责把事件转成提示与天赋三选一。
    pub fn add_xp(&mut self, amount: u32, config: &Config) -> Vec<LevelUp> {
        let curve = xp_curve(config);
        self.progress.add_xp(amount, &curve)
    }
}

/// 从配置取出六级需求曲线。
#[must_use]
pub fn xp_curve(config: &Config) -> Vec<u32> {
    config.pilot.levels.iter().map(|l| l.xp_to_next).collect()
}

/// 调试开关：`TOG_DEMO_PILOT_LV=n`。
///
/// 越界值被夹到 1–6 而不是报错：这是个开发期开关，
/// 打错一个数字就崩窗口会让截图流程很难受；而它永远不会进正式构建的玩法路径。
#[must_use]
pub fn demo_level() -> Option<u8> {
    std::env::var("TOG_DEMO_PILOT_LV")
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .map(|lv| lv.clamp(1, MAX_LEVEL))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::load_dir(&Config::default_dir()).expect("配置应能加载")
    }

    #[test]
    fn 一级棋手只能上三个人满级才能铺满() {
        let c = config();
        let me = Pilot {
            id: PilotId::Ascetic,
            progress: PilotProgress::new(),
        };
        assert_eq!(me.deploy_cap(&c), 3, "Lv1 人口上限应与 pilot.ron 一致");
        assert_eq!(me.tier_cap(&c), 2, "Lv1 只出 1–2 阶");
        assert_eq!(me.to_next(&c), Some(4));

        let max = Pilot {
            id: PilotId::Ascetic,
            progress: PilotProgress::at_level(MAX_LEVEL),
        };
        assert_eq!(max.deploy_cap(&c), 6, "满级应能铺满 6 格");
        assert_eq!(max.to_next(&c), None);
    }

    #[test]
    fn 升一级之后人口上限才涨() {
        let c = config();
        let mut me = Pilot {
            id: PilotId::Ascetic,
            progress: PilotProgress::new(),
        };
        // 4 经验 = Lv1→Lv2（曲线首项），刚好一级
        let ups = me.add_xp(4, &c);
        assert_eq!(ups.len(), 1);
        assert_eq!(me.level(), 2);
        assert_eq!(me.deploy_cap(&c), 4, "Lv2 人口 4");
        assert_eq!(me.tier_cap(&c), 3, "Lv2 起能刷 3 阶");
    }
}
