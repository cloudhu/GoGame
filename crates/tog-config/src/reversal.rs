//! `config/reversal.ron`：倒转链的角色绑定与数值。
//!
//! # 这个文件回答两个问题
//!
//! 1. **谁是谁**：四条词条 id 分别担任引擎 / 登场 / 观察者 / 引爆。
//! 2. **有多强**：每跳涨几级、一次触发几个、三道闸开多大。
//!
//! 分成两段而不是拍平，是因为它们改动的理由完全不同：角色绑定改的是
//! "这套阵容长什么样"（设计决策，一次定死），数值改的是"它有多快"
//! （平衡调整，会反复动）。
//!
//! # 为什么角色绑词条 id 而不是写死在代码里
//!
//! 绑 id 让"换一套阵容"退化成改四行 ron。写死的话，每次想试
//! "如果观察者换成献祭会怎样"都要重编译一次——而这类实验正是配平期的日常。
//!
//! 代价是 id 可能拼错，而拼错的症状是**这条链永远接不上**（一个角色都没有），
//! 不会报错。所以 [`ReversalFile::is_valid`] 与 `Config::validate` 两级都要查：
//! 前者查"四个 id 互不相同"，后者查"四个 id 在 `factions.ron` 里真的存在"。

use serde::Deserialize;
use tog_core::ReversalRules;

/// 倒转链配置。
#[derive(Debug, Clone, Deserialize)]
pub struct ReversalFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 四个角色各绑哪条词条。
    pub roles: ReversalRoleCfg,
    /// 引擎一次触发几个登场。
    pub engine_count: u8,
    /// 一次登场让全队涨几级。
    pub epiphany_levels: u16,
    /// 每次登场让观察者再涨几级。
    pub amplifier_levels: u16,
    /// 引爆一次额外触发几个登场（0 = 关闭引爆）。
    pub detonator_count: u8,
    /// 链深上限。
    pub max_depth: u8,
    /// 一次结算最多触发几个事件。
    pub max_events: u32,
    /// 一次结算最多涨几级。
    pub max_levels: u16,
}

/// 四个角色各绑哪条词条。
///
/// # 默认值为什么是这四条
///
/// | 角色 | 词条 | 所在行 | 为什么是它 |
/// |---|---|---|---|
/// | 引擎 | `rite` 礼序 | 土 | 「礼序」是位次轴——整备时按位次依次启动，是四条里最接近"整备阶段触发"的词条 |
/// | 登场 | `epiphany` 显圣 | 金 | 字面就是"登场"，`phase: Summon` |
/// | 观察者 | `growth` 丰饶 | 木 | 「复利」——每一次登场都被再折一次，正是观察者的语义 |
/// | 引爆 | `frostbite` 霜蚀 | 水 | 语义最弱的一条（霜蚀本是命中减益），所以默认 `detonator_count: 0` 关闭 |
///
/// 前三条是本命词条（`native_tag` 按 `mult_axis` 命中），一定会出现在将身上；
/// 引爆位所在的 `frostbite` 也是水行本命，但它当"引爆"读起来别扭，
/// 所以默认不开——想开就改 `detonator_count`，机制是通的。
#[derive(Debug, Clone, Deserialize)]
pub struct ReversalRoleCfg {
    /// 引擎：整备阶段触发登场的词条 id。
    pub engine: String,
    /// 登场：被触发时全队涨级的词条 id。
    pub epiphany: String,
    /// 观察者：任何登场发生时再涨一级的词条 id。
    pub amplifier: String,
    /// 引爆：登场时额外再引爆的词条 id。
    pub detonator: String,
}

impl ReversalFile {
    /// 折成规则层要的参数。
    #[must_use]
    pub fn rules(&self) -> ReversalRules {
        ReversalRules {
            engine_count: self.engine_count,
            epiphany_levels: self.epiphany_levels,
            amplifier_levels: self.amplifier_levels,
            detonator_count: self.detonator_count,
            max_depth: self.max_depth,
            max_events: self.max_events,
            max_levels: self.max_levels,
        }
    }

    /// 参数是否自洽。
    ///
    /// 两道检查：
    /// 1. 四个词条 id 互不相同——同一个 id 当两个角色，症状是
    ///    "引擎自己触发自己"，链深瞬间烧满，而战报只显示一串重复的行。
    /// 2. 数值闸是否自洽（复用规则层的 [`ReversalRules::validate`]）。
    ///
    /// **不查"id 在 factions.ron 里存在"**：那是跨文件的事，归 `Config::validate`。
    /// 在这里查需要把整份 `factions` 传进来，而配置层的每个文件都只该认识自己。
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let ids = [
            &self.roles.engine,
            &self.roles.epiphany,
            &self.roles.amplifier,
            &self.roles.detonator,
        ];
        if ids.iter().any(|id| id.trim().is_empty()) {
            return false;
        }
        // 四个互不相同。`detonator_count == 0` 时引爆位不生效，
        // 但**仍然要求它填了一个合法 id**：留空会让"想开引爆时"
        // 面对一个必须先去查 factions.ron 的空位。
        for (i, a) in ids.iter().enumerate() {
            for b in ids.iter().skip(i + 1) {
                if a == b {
                    return false;
                }
            }
        }
        self.rules().validate().is_ok()
    }

    /// 四个角色 id（按 [`tog_core::ChainRole`] 的顺序），供校验器遍历。
    #[must_use]
    pub fn role_ids(&self) -> [&str; 4] {
        [
            &self.roles.engine,
            &self.roles.epiphany,
            &self.roles.amplifier,
            &self.roles.detonator,
        ]
    }
}
