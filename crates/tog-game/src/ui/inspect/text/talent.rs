//! 一类目标的文案。输入是数据，输出是字符串。

use bevy::prelude::*;

use super::*;

use crate::data::GameData;
use crate::pilot::Pilot;

/// 待选天赋。面板本来就在屏幕中央显示了名字与一句话；
/// 这里补的是"它到底改了什么"——配置里的 effect 描述和实装状态。
pub(crate) fn talent_text(i: usize, data: &GameData, pilot: &Pilot) -> (String, String) {
    let Some(offer) = pilot.pending_talent() else {
        return ("天赋".to_string(), "当前没有待选天赋。".to_string());
    };
    let Some(id) = offer.ids.get(i) else {
        return ("天赋".to_string(), "这一档没有这么多候选。".to_string());
    };
    let Some(t) = data.config.pilot.talents.items.iter().find(|t| &t.id == id) else {
        return ("天赋".to_string(), format!("配置里找不到天赋 {id}。"));
    };
    let status = if t.status == tog_config::pilot::TalentStatus::Live {
        "已实装"
    } else {
        "未实装 · 本局不生效"
    };
    (
        format!("{} · {}档", t.name, offer.tier.name()),
        cap(vec![
            format!("状态  {status}"),
            format!("说明  {}", t.desc),
            t.needs
                .clone()
                .map_or_else(String::new, |need| format!("依赖  {need}")),
        ]),
    )
}
