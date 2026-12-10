//! hotkeys —— 装备界面的键盘：`G` 面板、数字键选人。

use super::*;
/// 整备阶段的装备按键：`G` 给选中神穿下一件，`Shift+G` 卸下最后一件。
///
/// # 为什么是"穿下一件"而不是"选一件"
/// 真正的装备选择界面需要卡面（ΔPV、条件、代价），那是 `docs/04 §8 R14`
/// 要求的"卡面必须标 ΔPV"。在那之前做一个"点开列表 → 挑一件"的界面，
/// 玩家只能看到 20 个名字，等于在瞎选。
///
/// 所以这一步只做**链路**：`G` 证明"穿得上、战斗里生效"，顺序无所谓——
/// 顺序甚至故意是配置顺序，让玩家知道这不是推荐顺序。
#[allow(clippy::too_many_arguments)]
pub(crate) fn gear_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<crate::state::AppState>>,
    data: Res<crate::data::GameData>,
    pilot: Res<crate::pilot::Pilot>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
    mut hand: ResMut<crate::cards::Hand>,
    mut toast: ResMut<crate::cards::Toast>,
) {
    use crate::state::AppState;
    if *state.get() != AppState::Ready {
        return;
    }
    // 三选一的面板在正中，装备面板在右侧——两者同时响应按键会让
    // "选天赋"和"换装备"混成一件事。
    if crate::pilot::talent_locked(&pilot) {
        return;
    }
    let Some(mut pool) = pool else { return };
    let slots = &data.config.equipment.slots;
    let Some(god) = roster.gods().get(roster.selected) else {
        return;
    };
    let god_id = god.id;
    let god_name = god.name.clone();

    if keys.just_pressed(KeyCode::KeyG) {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        if shift {
            let Some(&last) = pool.worn_on(god_id).last() else {
                toast.show(format!("{god_name} 身上没有装备"));
                return;
            };
            if !slots.removable {
                toast.show("本局规则不允许拆卸装备");
                return;
            }
            let name = pool.entries()[last].cfg.name.clone();
            // 与双击、拖出面板走**同一个出口**：拆下来的是一张装备牌。
            // 在这里自己 `unequip` 一句的话，"手牌满了怎么办"就只有另两条路处理。
            let returned = crate::gear_ui::return_worn_to_hand(
                &mut pool,
                &mut hand,
                last,
                god_id,
                &data.config.equipment.tiers,
            );
            match returned {
                Ok(_) => toast.show(format!(
                    "{god_name} 卸下 {name} · 已回手牌 · 拖到英雄身上重穿"
                )),
                Err(e) => toast.warn(e.message()),
            }
            return;
        }

        // 找一件**还有空闲份数、且这尊还没到同名上限**的。
        //
        // `free_copies` 而不是 `owned`：同名的三份可能已经全穿出去了，
        // 那件仍然"已拥有"，但给不出第二份。
        // `worn_by < stack_limit` 而不是 `wearer.is_none()`：同名上限为 1 的件
        // 穿上一件后就该跳过，上限为 3 的件则要允许同一尊再穿两次。
        let next = pool
            .entries()
            .iter()
            .position(|e| e.free_copies() > 0 && e.worn_by(god_id) < e.cfg.stack_limit);
        let Some(index) = next else {
            // 没有可穿的了。给一句能指导下一步的话——按键静默失效
            // 在玩家那里与"坏了"没有区别。
            let worn_here = pool.worn_on(god_id).len();
            if worn_here >= usize::from(slots.per_god) {
                toast.show(format!(
                    "{god_name} 已穿满 {} 槽（Shift+G 卸下）",
                    slots.per_god
                ));
            } else {
                toast.show("手里没有空闲装备：先在整备页按 F 用基础件铸一件");
            }
            return;
        };
        let name = pool.entries()[index].cfg.name.clone();
        match pool.equip(index, god_id, &roster, slots) {
            Ok(Fit::Native) => toast.show(format!("{god_name} 穿上 {name}（适配）")),
            Ok(Fit::OffProto) => {
                let want = pool.entries()[index].cfg.target_proto.name();
                toast.show(format!("{god_name} 穿上 {name}（本是{want}件，收益打折）"))
            }
            Err(err) => toast.show(err.message()),
        }
    }
}
