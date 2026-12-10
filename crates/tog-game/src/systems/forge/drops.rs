//! drops —— 装备从哪儿来：开局铺货，房型结算后按 `grants` 发基础件。

use super::*;
/// 启动时把铸造台放进资源。
///
/// 与 `GearPool` 一样在 `Startup`：两者都是"一局的容器"，
/// 而 `restart_run` 只清内容、不重建资源——见 `Forge::reset`。
pub(crate) fn init_forge(mut commands: Commands, data: Res<GameData>) {
    commands.insert_resource(Forge::new(&data));
}

/// 房间结算的产出。返回给战报用的几行人话。
///
/// `room` 是 `enemies.ron` 的房号，`kind` 是房型 id（`battle` / `elite` / `boss`）。
/// 两样都要：`kind` 决定给什么，`room` 决定给哪一种材质（确定性掉落）。
#[must_use]
pub(crate) fn grant_room_drops(
    room: u8,
    kind: &str,
    data: &GameData,
    forge: &mut Forge,
) -> Vec<String> {
    use tog_config::rooms::GrantCfg;

    // 重打会再走一次 `room_cleared`，所以房号要记账。见 `granted_rooms`。
    if forge.granted_rooms.contains(&room) {
        return Vec::new();
    }
    forge.granted_rooms.push(room);

    let Some(rt) = data.config.rooms.room_types.iter().find(|r| r.id == kind) else {
        return Vec::new();
    };
    let mut out = Vec::new();

    // 淬炼石：**金额取 rooms.ron 的 reward**，不取 economy 的。
    // 两处数值由 `check_rooms` 钉死（写错一处加载期就炸），
    // 所以取哪一份都对；取房型上的那一份是因为它就在"这个房给什么"的上下文里。
    if rt.grants.contains(&GrantCfg::ForgeStones) && rt.reward.forge_stones > 0 {
        forge.stones = forge.stones.saturating_add(rt.reward.forge_stones);
        out.push(format!("> 淬炼石 +{}", rt.reward.forge_stones));
    }

    // 基础件：掉哪一种由房号决定，理由见模块文档。
    if rt.grants.contains(&GrantCfg::BasicGearForge) {
        let cands = data.config.equipment.materials_dropping(&rt.id);
        if !cands.is_empty() {
            let pick = cands[(usize::from(room) * 7) % cands.len()];
            let m = &data.config.equipment.materials[pick];
            forge.add(pick, 1);
            out.push(format!("> 基础件 {} ×1（按 F 定向铸造）", m.name));
        }
    }

    out
}
