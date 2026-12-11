//! 倒转链在游戏层的接线：把阵容折成角色，跑一次链，把结果记进 `Session`。
//!
//! # 这一层只做两件事
//!
//! 1. **折**：[`chain_units`] 把每尊将带的词条（[`god_tags`]）翻成 [`ChainRoles`]。
//! 2. **跑**：[`tog_core::reversal::resolve`]——纯函数，本层不碰任何规则。
//!
//! 判据是"这一层能不能删掉只留规则"：能。删掉它，规则层照常可测，
//! 只是没人把阵容喂进去。反过来把链的逻辑写在这里，就再也没法单测了。
//!
//! 所以"同一波只算一次"那条闸不在这里，而在
//! [`Session::claim_reversal`]——它是规则，得能被单测钉住。
//!
//! # 为什么挂在 `OnExit(Ready)` 而不是 `OnEnter`
//!
//! 「整备阶段触发」在玩家眼里是"我布完阵、点开战的那一下"，不是
//! "我走进整备页的那一帧"——后者阵容可能还是空的（容量 3、一格没上），
//! 于是第一次触发必然是 0 级，而玩家会以为这套阵容没用。
//!
//! 挂在开战前还有第二个好处：算完立刻 `sync_levels`，**这一场就用新等级**。
//! 挂在进整备时，等级要等到下一次结算才追平，玩家会看到"涨了但打起来没变"。

use bevy::prelude::*;
use tog_config::Config;
use tog_core::reversal::resolve;
use tog_core::rules::Rules;
use tog_core::{ChainRoles, ChainUnit};

use super::session::Session;
use super::tags::god_tags;
use crate::board::Roster;
use crate::data::GameData;

/// 把阵容折成"每尊将带哪几个角色"。
///
/// # 为什么逐条比较而不是 `match tag`
///
/// 角色是**配置指定的**（`reversal.ron` 的四个 id）。写死成 `match` 就等于
/// 把"换一套阵容"变回改代码——而配平期最常做的事就是换一套试试。
///
/// # 为什么 `tag_of` 的 `None` 不 unwrap
///
/// `Config::validate` 已经在加载期保证四个 id 都存在。但配置层与游戏层之间
/// 隔着一个 `Config` 的拷贝，`unwrap` 会让"将来某次只换了配置"变成一次闪退。
/// 一个角色缺失的症状是"这条链接不上"，比闪退好查得多。
#[must_use]
pub(crate) fn chain_units(roster: &Roster, rules: &Rules, config: &Config) -> Vec<ChainUnit> {
    let cfg = &config.reversal;
    let engine = tog_config::factions::tag_of(&cfg.roles.engine);
    let epiphany = tog_config::factions::tag_of(&cfg.roles.epiphany);
    let amplifier = tog_config::factions::tag_of(&cfg.roles.amplifier);
    let detonator = tog_config::factions::tag_of(&cfg.roles.detonator);

    roster
        .gods()
        .iter()
        .map(|god| {
            let mut roles = ChainRoles::none();
            for slot in god_tags(god, rules, config) {
                let tag = slot.rule.tag;
                if Some(tag) == engine {
                    roles.engine = true;
                }
                if Some(tag) == epiphany {
                    roles.epiphany = true;
                }
                if Some(tag) == amplifier {
                    roles.amplifier = true;
                }
                if Some(tag) == detonator {
                    roles.detonator = true;
                }
            }
            ChainUnit { id: god.id, roles }
        })
        .collect()
}

/// 结算一次倒转，把收益记进 `Session`，返回**这一波**涨了几级。
///
/// # 为什么抽成函数而不是全写在系统里
///
/// 系统体里有四件事：认领、折角色、跑链、写回。后三件都是规则，
/// 而写在系统里就没法单测——`resolve_reversal` 要 `GameData` / `Session` /
/// `Roster` 三个资源，构造它们比被测逻辑本身还长。
///
/// 抽出来之后系统只剩两行胶水，而"土金木凑齐是不是真的涨 6 级"
/// 变成一条能跑的断言。
pub(crate) fn settle(session: &mut Session, roster: &Roster, data: &GameData) -> u16 {
    if !session.claim_reversal() {
        return 0;
    }
    let units = chain_units(roster, &data.rules, &data.config);
    // 种子取波次号：同一波重算挑中同一批人（可复盘），不同波次会换人（有变化）。
    let seed = u32::try_from(session.run.wave_no()).unwrap_or(u32::MAX);
    let out = resolve(&units, &data.config.reversal.rules(), seed);
    if out.is_empty() {
        return 0;
    }
    session.reversal_levels = session.reversal_levels.saturating_add(out.levels);
    println!(
        "▶ {}（本局累计 +{} 级）",
        out.label(),
        session.reversal_levels
    );
    out.levels
}

/// 开战前结算一次倒转。
pub(crate) fn resolve_reversal(
    data: Res<GameData>,
    session: Option<ResMut<Session>>,
    roster: Res<Roster>,
) {
    let Some(mut session) = session else {
        return;
    };
    settle(&mut session, &roster, &data);
}
