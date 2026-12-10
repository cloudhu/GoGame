//! auto —— 自动选路（`TOG_AUTOFLOW`）：等一会儿再替玩家点一个。
//!
//! 它是量具的一部分：自动局要能整局跑完，而地图每次都要停在三个选择前
//! 等一个永远不会来的点击。

use super::*;
/// 自动选路的计时器（`TOG_AUTOPLAY` / `TOG_AUTOFLOW`）。
#[derive(Resource)]
pub(crate) struct MapAutoTimer(Timer);

impl Default for MapAutoTimer {
    fn default() -> Self {
        // 0.8 秒：够自动局往下走，又不至于让它等太久。
        // `TOG_MAP_DWELL` 可以拉长它——那个开关存在的唯一理由是截图，
        // 0.8 秒的窗口靠运气撞不上。
        Self(Timer::from_seconds(
            crate::flags::get().map_dwell.unwrap_or(0.8),
            TimerMode::Once,
        ))
    }
}

/// 自动路径：停 0.8 秒后选第一条路。
///
/// 与「开战」同一条判据集合：`TOG_AUTOPLAY` 是"自动玩一局"，
/// `TOG_AUTOFLOW` 是"结算页自动往前走"。两条都意味着"没人按键"，
/// 于是地图也必须自己走——否则无人值守会停在地图上，
/// 而症状是"窗口卡住了"，不是"地图坏了"。
pub(crate) fn auto_pick(
    time: Res<Time>,
    mut timer: ResMut<MapAutoTimer>,
    data: Res<crate::data::GameData>,
    mut table: Table,
    mut next: ResMut<NextState<AppState>>,
) {
    let f = crate::flags::get();
    if !f.autoplay && !f.autoflow {
        return;
    }
    if !timer.0.tick(time.delta()).just_finished() {
        return;
    }
    timer.0.reset();
    let offers = table.route.offers(&data.config);
    if offers.is_empty() {
        return;
    }
    // 越界钳到最后一条：固定位次只有一条路，写 `TOG_AUTO_PICK=1` 在那里
    // 静默卡死，症状是"窗口不动了"——比"选了你写的那个之外的那条"更难查。
    let idx = crate::flags::get()
        .auto_pick
        .unwrap_or(0)
        .min(offers.len() - 1);
    let offer = offers[idx].clone();
    println!("▶ 自动选路 #{idx}：{}（{}）", offer.name, offer.summary());
    walk(&offer, &data, &mut table, &mut next);
}

/// 真正走一步：装配 → 记账 → 决定去哪。
///
/// # 为什么战斗房与非战斗房在这里分叉
///
/// 战斗房要进 `Ready` 整备（有当前波次、有敌人情报）；非战斗房什么都不用准备，
/// 结算完就留在图上接着选。两条路都**先装配再推进指针**：反过来会出现
/// "指针已经走到下一位、波次还没装上"的一帧，而那一帧里 HUD 会显示
/// 下一位的进度、`Ready` 会拿不到当前波次。
pub fn walk(
    offer: &Offer,
    data: &crate::data::GameData,
    table: &mut Table,
    next: &mut NextState<AppState>,
) {
    let Some((act, slot)) = table.route.next() else {
        return;
    };
    let k = u32::try_from(table.session.run.cleared_waves()).unwrap_or(0);
    let waves: Vec<WaveSpec> = match data.config.room_waves(act, slot, &offer.kind, k) {
        Ok(w) => w,
        Err(e) => {
            table
                .log
                .push(format!("! 装配失败（{act}/{slot} · {}）：{e}", offer.kind));
            return;
        }
    };

    if waves.is_empty() {
        // 非战斗房：结算产出，留在图上。
        let lines = crate::forge::grant_room_drops(offer.room, &offer.kind, data, &mut table.forge);
        if offer.gains.is_empty() {
            table.log.push(format!(
                "> 路过房 {} · {}（未实装：本房型没有产出）",
                offer.room, offer.name
            ));
        }
        let faith = data
            .config
            .rooms
            .room_types
            .iter()
            .find(|r| r.id == offer.kind)
            .map_or(0, |r| r.reward.faith);
        if faith > 0 {
            table.session.run.add_faith(u64::from(faith));
        }
        for line in lines {
            table.log.push(line);
        }
        table.log.push(format!(
            "> 路线 · 房 {} {}：跳过战斗{}",
            offer.room,
            offer.name,
            if offer.gains.is_empty() {
                String::new()
            } else {
                format!("，{}", offer.gains.join(" "))
            }
        ));
        table.route.advance(&data.config, &offer.kind);
        // 走完最后一位：这一局通关，进结局结算。
        // `finish` 自己会挡"最后一站的波次还没打完"那种情况——那时返回
        // `false`，于是留在图上（下一帧的选项会刷新出来）。
        if table.route.finish(&mut table.session.run) {
            println!("一局结束：通关（路线走完）");
            next.set(AppState::RunOver);
        }
        // 否则留在 `Map`：下一站的选项会在下一帧刷新出来。
        return;
    }

    let n = table.session.run.append(waves);
    table.route.advance(&data.config, &offer.kind);
    table.log.push(format!(
        "> 路线 · 房 {} {}：{} 波，敌 {}",
        offer.room, offer.name, n, offer.enemy_pv
    ));
    next.set(AppState::Ready);
}
