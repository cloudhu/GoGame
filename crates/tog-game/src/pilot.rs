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
    /// 人口修正（棋手自带 + 天赋 + 铭文 + 效果牌）。
    ///
    /// 存成"带来源的列表"而不是一个 `i8` 合计：玩家看到"人口 6"时
    /// 无法判断是自己等级不够，还是被棋手扣了一格；把来源留着，
    /// 界面才能说清"棋手·祭司 −1"。这也是 `sync_roster_capacity`
    /// 敢允许容量下降的前提——可见的代价才是代价。
    pub capacity_mods: Vec<CapacityMod>,
}

/// 一条人口修正。
#[derive(Debug, Clone)]
pub struct CapacityMod {
    /// 来源（界面与日志用）。
    pub source: String,
    /// 增量，可正可负。
    pub delta: i8,
}

impl Pilot {
    /// 按配置与环境变量装配（默认棋手）。
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        Self::for_pilot(config, PilotId::Ascetic)
    }

    /// 装配指定棋手。
    ///
    /// 抽出来是为了让"换棋手"这件事有落点：棋手的代价与收益是配置里的
    /// `cost`/`gain`，人口修正在装配时读一次。写死 `Ascetic` 的话，
    /// 祭司的 −1 就永远测不到——而测不到的东西，下一个人会以为它不存在。
    #[must_use]
    pub fn for_pilot(config: &Config, id: PilotId) -> Self {
        let mut me = Self {
            id,
            progress: PilotProgress::new(),
            capacity_mods: Vec::new(),
        };
        // 棋手自带的代价与收益在装配时就落进修正表。
        //
        // 这一步让"人口 −1"**第一次真的生效**：在此之前
        // `Pilot::deploy_cap` 只是一行查表，祭司标价的那一格从来没扣过
        // （docs/19 §12.6）。默认棋手是苦修者，它的代价不碰人口，
        // 所以这条改动不会动到历史基线。
        if let Some(p) = config.pilot.pilot(id) {
            for (source, delta) in p.deploy_mods() {
                me.set_capacity_mod(source, delta);
            }
        }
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

    /// 这一级**基础**允许的上阵人数（等级表原值，不含修正）。
    #[must_use]
    pub fn base_deploy_cap(&self, config: &Config) -> u8 {
        config.pilot.level(self.level()).deploy_cap
    }

    /// 这一级**有效**上阵人数：`clamp(基础 + Σ修正, 1, 几何上限)`。
    ///
    /// 三个分量的分工见 `docs/19 §12.5`。这里只强调一件事：
    /// **几何上限是 32，不是 6，也不是 8**。棋盘回答"放不放得下"，
    /// "设计允不允许"由修正项的配平负责。
    #[must_use]
    pub fn deploy_cap(&self, config: &Config) -> u8 {
        tog_config::pilot::effective_capacity(
            self.base_deploy_cap(config),
            self.capacity_mods.iter().map(|m| m.delta),
            config.rooms.board.geometric_capacity(),
        )
    }

    /// 记一条人口修正。同来源覆盖，不叠加——
    /// 否则同一枚铭文被重复应用时会静默涨人口，而没有任何东西会报错。
    pub fn set_capacity_mod(&mut self, source: impl Into<String>, delta: i8) {
        let source = source.into();
        if let Some(slot) = self.capacity_mods.iter_mut().find(|m| m.source == source) {
            slot.delta = delta;
        } else {
            self.capacity_mods.push(CapacityMod { source, delta });
        }
    }

    /// 当前生效的人口修正（界面显示"基础 6 · 修正 +3 = 9"用）。
    #[must_use]
    pub fn capacity_breakdown(&self, config: &Config) -> (u8, i16, u8) {
        let base = self.base_deploy_cap(config);
        let sum: i16 = self.capacity_mods.iter().map(|m| i16::from(m.delta)).sum();
        (base, sum, self.deploy_cap(config))
    }

    /// 这一级能刷到的最高商店阶位。
    ///
    /// 商店层还没建，这个值现在只出现在界面上——但它必须是**从配置读的**，
    /// 而不是界面上写死的"6 阶"，否则商店建起来那天会发现两处不一致。
    #[must_use]
    pub fn rank_cap(&self, config: &Config) -> u8 {
        config.pilot.level(self.level()).rank_cap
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
            capacity_mods: Vec::new(),
        };
        assert_eq!(me.deploy_cap(&c), 3, "Lv1 人口上限应与 pilot.ron 一致");
        assert_eq!(me.rank_cap(&c), 2, "Lv1 只出 1–2 阶");
        assert_eq!(me.to_next(&c), Some(4));

        let max = Pilot {
            id: PilotId::Ascetic,
            progress: PilotProgress::at_level(MAX_LEVEL),
            capacity_mods: Vec::new(),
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
            capacity_mods: Vec::new(),
        };
        // 4 经验 = Lv1→Lv2（曲线首项），刚好一级
        let ups = me.add_xp(4, &c);
        assert_eq!(ups.len(), 1);
        assert_eq!(me.level(), 2);
        assert_eq!(me.deploy_cap(&c), 4, "Lv2 人口 4");
        assert_eq!(me.rank_cap(&c), 3, "Lv2 起能刷 3 阶");
    }

    /// 祭司的人口 −1 必须真的生效：满级 6 → 5。
    ///
    /// 这条以前不可能通过——`DeployCap(-1)` 在配置里写了两轮，
    /// 却从来没有消费者，祭司只拿到了体力、没付代价（docs/19 §12.6）。
    #[test]
    fn 祭司真的少一格人口() {
        let c = config();
        let mut priest = Pilot::for_pilot(&c, PilotId::Priest);
        priest.progress = PilotProgress::at_level(MAX_LEVEL);
        assert_eq!(priest.base_deploy_cap(&c), 6, "基础仍是 6");
        assert_eq!(priest.deploy_cap(&c), 5, "祭司的人口上限应比基础少一格");
        assert_eq!(
            priest.capacity_breakdown(&c),
            (6, -1, 5),
            "拆解应能归因到修正上，否则界面上无法解释为什么少一格"
        );
    }

    /// 天赋的正修正把人口推上去，且**同来源覆盖不叠加**。
    ///
    /// 叠加会让同一枚天赋被重复应用时静默涨人口——而那不报错，
    /// 只会在某局里出现一个多出来的位子。
    #[test]
    fn 天赋正修正推高人口且不重复叠加() {
        let c = config();
        let mut me = Pilot::for_pilot(&c, PilotId::Ascetic);
        me.progress = PilotProgress::at_level(MAX_LEVEL);
        for i in ["阵位扩展 I", "阵位扩展 II", "阵位扩展 III"] {
            me.set_capacity_mod(format!("天赋·{i}"), 1);
        }
        assert_eq!(me.deploy_cap(&c), 9, "基础 6 + 三格天赋 = 9");
        me.set_capacity_mod("天赋·阵位扩展 I", 1);
        assert_eq!(me.deploy_cap(&c), 9, "同来源应覆盖，不是叠加");
    }
}
