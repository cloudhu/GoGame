//! 一尊神带进战斗的词条（本命 / 相生）。
//!
//! # 为什么在这里现算，而不是存在 `God` 上
//!
//! 词条槽数取决于等级（Lv100 解锁第二槽），而等级是**派生量**
//! （`run::levels` 的口径：全队等级随香火变）。把结果存进 `God` 就得在
//! 每次等级变化后重算一遍，而漏算一处的症状是"升到 100 级了但没有第二词条"，
//! 不会报错。现算只花几次查表。

use tog_config::Config;
use tog_core::rules::Rules;

/// 按名字回查配置里的那一尊神。
#[must_use]
pub fn god_def<'a>(config: &'a Config, name: &str) -> Option<&'a tog_config::factions::GodCfg> {
    config
        .factions
        .pantheons
        .iter()
        .flat_map(|p| p.gods.iter())
        .find(|g| g.name == name)
}

/// 一尊神带进战斗的词条。
///
/// # 两条来源
///
/// 1. **本命词条**：所属五行的本命（`FactionsFile::native_tag`）。
///    这是"你是哪一行的人"，与卡面上「词条 X」那一行同源。
/// 2. **相生词条**：Lv100 解锁第二槽（`Grades::tag_slots`），
///    取**你所生那一行**的本命词条（金→水、水→木…，见 `generates`）。
///
/// 第二条是 2026-12-07 新增的：`dual_resonance` 表原本只有卡面显示、
/// 没有战斗结算（`factions.ron` 里那五条"未接线"的说明）。把"相生"
/// 落成"多一条词条"，它第一次有了可玩的手感——而且是**乘法**：
/// 两行的链能接在一起，单行阵容接不上。
///
/// # 为什么按名字回查
///
/// `GodEntry` 只带"上阵那一刻的镜像"（名字/原型/等级/阵位），
/// 定位与词条这类**配置身份**按名字回查一次——名字在 108 名册里唯一，
/// 而给 `GodEntry` 加字段会逼着十几处测试夹具一起改，
/// 那些夹具与本机制毫无关系。
#[must_use]
pub fn god_tags(
    god: &crate::board::GodEntry,
    rules: &Rules,
    config: &Config,
) -> Vec<tog_core::TagSlot> {
    let mut out = Vec::new();
    let factions = &config.factions;
    // `GodEntry` 带的是 `PantheonView`（id/名/色/中立），而 `native_tag`
    // 要的是配置里的 `PantheonCfg`。按 id 回查一次：id 是稳定标识，
    // 名字在改名册时可能变。
    let Some(pantheon) = factions.pantheons.iter().find(|p| p.id == god.pantheon.id) else {
        return out;
    };
    let Some(primary) = factions.native_tag(pantheon) else {
        return out;
    };
    push_tag(&mut out, &primary.id, rules, config);
    if rules.grades.tag_slots(god.level) >= 2
        && let Some(next) = factions.generates(&god.pantheon.id)
        && let Some(partner) = factions.pantheons.iter().find(|p| p.id == next)
        && let Some(second) = factions.native_tag(partner)
        && second.id != primary.id
    {
        push_tag(&mut out, &second.id, rules, config);
    }
    out
}

/// 把一条词条折成槽位。查不到（id 拼错、规则缺失）时**静默丢弃**：
/// 配置校验已经在加载期拦过一遍，这里再 panic 只会把"少一条词条"
/// 升级成"开战时闪退"，而归因信息只剩一行 backtrace。
fn push_tag(out: &mut Vec<tog_core::TagSlot>, id: &str, rules: &Rules, config: &Config) {
    let Some(cfg) = config.factions.tag(id) else {
        return;
    };
    let Some(tag) = tog_config::factions::tag_of(id) else {
        return;
    };
    if let Some(slot) = rules.synergy.slot(tag, cfg.max_stack) {
        out.push(slot);
    }
}
