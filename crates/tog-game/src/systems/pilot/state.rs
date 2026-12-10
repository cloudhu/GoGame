//! 资源的形状、装配、以及"退回开局"。
//!
//! # 为什么装配要能在装配时就把代价落进去
//!
//! 棋手的代价与收益是配置里的 `cost` / `gain`。装配时读一次，之后整个
//! 一局都靠那份修正表——而不是每次查人口都回去问配置。两种写法都"能跑"，
//! 但后者的症状是"改了爵位之后人口没变，因为某条路径忘了查"。

use bevy::prelude::*;
use tog_config::Config;
use tog_config::pilot::PilotId;
use tog_core::pilot::{MAX_LEVEL, PilotProgress};

use super::env::{demo_level, demo_pilot};
use super::{CapacityMod, TalentOffer, XpBonus};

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
    /// 本局已拿的天赋 id（按拿到的顺序）。
    ///
    /// 存 id 而不是存整条 `TalentCfg`：天赋的数值口径只能有一份，
    /// 那就是 `pilot.ron`。缓存整条配置之后，改一次数值就会出现
    /// "本局拿的还是旧版本"的幽灵——而它只在跨版本读档时才看得见。
    pub taken: Vec<String>,
    /// 待选的天赋（升级时排队，选一张就弹出队首）。
    ///
    /// 用队列而不是单个字段：一次加经验可能连升两级（`add_xp` 返回 `Vec`），
    /// 而界面一次只显示三张。用一个字段会让第二次升级**覆盖**第一次，
    /// 症状是"连升两级只给了一次天赋"，且没有任何东西会报。
    pub offers: Vec<TalentOffer>,
    /// 每升一级额外返还的经验，按来源拆开（`docs/29 §7`）。
    ///
    /// 这是一个**派生缓存**，不是独立状态：真源在
    /// 「在场英雄的 `xp_on_level_up`」与「已拿天赋的 `TalentBonus`」。
    /// 缓存它的唯一原因是 `add_xp` 拿不到 `Roster`，而每次升级都去遍历
    /// 一遍阵容又太脏。刷新点收敛在 `Pilot::sync_xp_bonus`，
    /// 由 `Pilot::gain_xp` 在加经验前**强制**调一次——三个入口都走它，
    /// 于是"上阵朱武之后这一手买经验该不该便宜"不需要额外约定。
    pub xp_bonus: XpBonus,
}

impl Pilot {
    /// 按配置与环境变量装配（`PilotId::default_pilot`，当前是穿越者）。
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        Self::for_pilot(config, demo_pilot().unwrap_or(PilotId::default_pilot()))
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
            taken: Vec::new(),
            offers: Vec::new(),
            xp_bonus: XpBonus::default(),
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

    /// 退回开局状态。新一局必须调用。
    ///
    /// 之前 `restart_run` 重置了阵容、手牌、体力、商店、装备，**唯独没有重置棋手**。
    /// 症状是第二局一起手就带着上一局的等级——而等级直接给人口与商店阶位，
    /// 于是"第二局特别容易"会被归因成数值问题，永远查不到这行漏掉的重置。
    /// 天赋加进来之后这条更贵：上一局抽的牌会跟着进新的一局。
    pub fn reset_for_new_run(&mut self, config: &Config) {
        *self = Self::for_pilot(config, self.id);
    }
}
