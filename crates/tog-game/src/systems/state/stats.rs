//! stats —— 面板上那个"打起来会是多少"的预览数值。
//!
//! 与战斗里真正的属性计算同源（都走 `tog-core` 的分层），但**不参与判定**：
//! 它只回答玩家在看整备页时的问题。

use super::*;
/// 一尊己方单位的最终属性：**原型 → 战技切出 → 装备 → 觉醒 → 天赋**。
///
/// # 为什么收成一个函数
///
/// 五道乘区的先后决定了"谁先把谁抬高"，而顺序写错的症状只是数值偏一点——
/// 没人会在战报里发现。收成函数之后它才**可测**：`属性五道乘区一道都不许漏`
/// 直接调它，而不是启动一整个 Bevy 世界去打一场。
///
/// # 顺序为什么是这个顺序
///
/// - **战技切出在装备之前**：切的是*原型的属性*，不是装备的。反过来的话，
///   "每 3 击 ×1.6"会把玩家花体力买来的那件装备一起削一截，
///   而卡面上写的是"每 3 击"，没人会读出"顺便削弱装备"这层意思。
/// - **觉醒在装备之后**：等于"金身让你身上的每一件装备都更值钱"。
/// - **天赋在最后**：它的语义是"把你现在这套整体抬高 x%"。
///   放在前面会被装备与觉醒摊薄——银档是最先抽到的两张，
///   却变成越到后期越不值钱，而卡面上写着固定的 +10%。
///
/// 前四道都是"乘在同一个数上"，所以它们的先后在**数值上**可交换；
/// 真正会变的是将来某一道改成加法（例如"固定 +50 攻"）的时候。
/// 那时候顺序就是结论，而这个函数是唯一要改的地方。
///
/// # 为什么输入收成一个结构体
///
/// 九个参数排成一行时，"谁喂给哪一道"只能靠位置去数——而位置正是这段代码
/// 唯一会写错的地方（把 `awake_mult` 和 `carve_ratio` 换个位置，编译器不会报，
/// 只会安静地算出另一组数）。字段名把这件事说清，而且字段的**书写顺序**
/// 就是乘区顺序，读一遍等于读了一遍流程。
pub(crate) struct StatLayers<'a> {
    /// 战技：切谁、往哪个方向切。
    pub(crate) art: tog_core::Art,
    pub(crate) kind: tog_core::combat::DamageKind,
    /// 切出比例，来自 `factions.ron` 的 `arts.carve_ratio`。
    pub(crate) carve_ratio: f32,
    /// 装备：这一尊身上穿的那几件。
    pub(crate) standing: &'a [tog_core::gear::Standing],
    /// 是否觉醒（金身）。
    pub(crate) awake: bool,
    /// 觉醒倍率，来自单局进度（神火会影响它）。
    pub(crate) awake_mult: f32,
    /// 天赋：整场一份，逐尊共用。
    pub(crate) talent: &'a tog_config::pilot::TalentBonus,
    /// 是否前排。天赋里有只对前排生效的条目（`StatScope`）。
    pub(crate) is_front: bool,
}

pub(crate) fn layered_stats(
    base: tog_core::combat::Stats,
    l: &StatLayers<'_>,
) -> tog_core::combat::Stats {
    let stats = match l.art.carve(l.kind, l.carve_ratio) {
        Some(cut) => cut.apply(base),
        None => base,
    };
    let stats = tog_core::gear::apply_standing(stats, l.standing);
    let stats = if l.awake {
        tog_core::gear::awaken(stats, l.awake_mult)
    } else {
        stats
    };
    let mut stats = stats;
    l.talent.apply(&mut stats, l.is_front);
    stats
}

/// 整备期给检查面板用的属性预览。**必须与 [`begin_battle`] 走同一条链**——
/// 面板上显示的攻防血若与开战后真正装配出来的数不同，玩家会照着面板
/// 做决策，然后在战斗里得到一个说不通的结果。这属于"量的和玩的
/// 是两个游戏"，`docs/18` 记过三次同型偏差，不能再加第四次。
///
/// 唯一刻意的区别：这里不取 `god_pv`（那是逐人分摊后的战力），
/// 而是取**该原型的基准向量** `proto.stats(100)`。理由：尚未开战时，
/// 一尊神分到多少 PV 取决于最终阵容（人数、共鸣），面板若显示一个
/// 随别人上阵而跳动的数字，玩家没法比较两张牌。基准向量是配平锚点，
/// 稳定、可对照——卡面说"这是谁"，面板说"它裸体时什么形状"。
///
/// 装备 / 觉醒 / 天赋这三道照旧生效：它们是已经落到这尊神身上的、确定的东西。
#[must_use]
pub(crate) fn preview_stats(
    god: &GodEntry,
    data: &crate::data::GameData,
    shape: &crate::board::BoardShape,
    gear: &GearPool,
    session: &Session,
    pilot: &Pilot,
) -> Option<tog_core::combat::Stats> {
    let model = data.config.combat.prototype_model(god.proto)?;
    let standing = gear.white_for_god(god.id);
    let talent = pilot.talent_bonus(&data.config);
    let front_rows = shape.rows_per_side() / 2;
    Some(layered_stats(
        model.stats(100.0),
        &StatLayers {
            art: god.art,
            kind: model.kind(),
            carve_ratio: data.config.factions.arts.carve_ratio,
            standing: &standing,
            awake: god.awake,
            awake_mult: session.awake_mult,
            talent: &talent,
            is_front: god.row < front_rows,
        },
    ))
}
