//! 一类目标的文案。输入是数据，输出是字符串。

use bevy::prelude::*;

use super::*;

use crate::cards::CardPool;
use crate::data::GameData;
use crate::gear::GearPool;
use crate::pilot::Pilot;
use crate::resources::board::{BoardShape, GodEntry};
use crate::run::Session;
use tog_core::combat::DamageKind;

/// 上阵英雄：实时属性，走与开战装配完全相同的五道乘区。
pub(crate) fn god_text(
    god: &GodEntry,
    data: &GameData,
    pool: &CardPool,
    gear: &GearPool,
    shape: &BoardShape,
    session: &Session,
    pilot: &Pilot,
) -> String {
    let mut out = Vec::new();
    out.push(format!(
        "Lv{} · {} · {} 排 {} 列",
        god.level,
        god.proto.name(),
        god.row + 1,
        god.col + 1
    ));
    let Some(stats) = crate::state::preview_stats(god, data, shape, gear, session, pilot) else {
        out.push("属性无法装配：原型不在配置里。".to_string());
        return cap(out);
    };
    let kind = data
        .config
        .combat
        .prototype_model(god.proto)
        .map_or(DamageKind::Physical, |m| m.kind());

    // ── 决策信息在前，数值在后 ──
    //
    // 面板有行数上限（`MAX_LINES`），超出会截断。
    // 装备行已经不在这里了（2026-12-08 搬到角色卡右边的 `GearDockRoot`），
    // 所以上限从 14 放到 17——省下来的三行还给正文。
    // 截断必须落在"属性数值"这一段的尾巴上，不能落在词条/觉醒上：
    // 数值回答"它为什么强"，词条与觉醒回答"我要不要用它、还要不要合它"。
    // 反过来排过一次，结果是面板最后一行写着"…（详见战报）"，
    // 而玩家最需要的"距觉醒还差几张"正好被这句截掉。
    //
    // 词条名从卡池反查：`GodEntry` 只存上阵必需字段，卡面文案留在池里。
    // 与 `deploy::withdraw_at` 的反查同理——不把卡字段复制进单位。
    let tag = pool.by_name(&god.name).map_or_else(String::new, |c| {
        if c.tag.is_empty() {
            c.role.clone()
        } else {
            c.tag.clone()
        }
    });
    out.push(format!(
        "词条    {} · {} 槽",
        tag,
        data.rules.grades.tag_slots(god.level)
    ));
    out.push(format!("战技    {}", god.art.label()));
    // 装备不再写进正文：钉住这尊神时，**左侧角色卡右边**那块浮层就是它
    // （`GearDockRoot`），而且那里能拆、能拖、能看详细属性。同一份信息
    // 写两遍的代价不是多一行字，是玩家会以为"面板上这行是操作入口"，
    // 点了却没反应。
    if god.awake {
        out.push(format!("已觉醒 · 面板 ×{:.2}", session.awake_mult));
    } else {
        let max = session.merge_max;
        let left = max.saturating_sub(god.merges);
        out.push(format!("距觉醒还差 {left} 张同名卡"));
    }
    // 射程必须看得见：它决定"这一尊会不会先冲出去"，而这件事
    // 在战斗里表现为"他怎么半天没打"。玩家读不到这个数，
    // 就只能把它归因成"这个英雄很废"。
    out.push(range_line(god.proto, data));

    out.push("── 战斗属性（含装备/天赋）──".to_string());
    out.extend(stats_lines(&stats, kind));
    out.push(format!("穿透    {:.0}%", stats.pen * 100.0));
    cap(out)
}
