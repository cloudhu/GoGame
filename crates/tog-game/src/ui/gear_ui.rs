//! 装备的鼠标交互：双击拆下、拖拽转移或拆下。
//!
//! # 为什么单独一个模块
//!
//! `gear.rs` 管**规则**（谁穿了什么、还能不能穿），`inspect.rs` 管**面板画什么**。
//! 这个模块夹在中间：读面板上的点击与拖拽，调规则层的 `equip` / `unequip`，
//! 再把结果翻成一句人话。塞进任一既有模块，那个模块就要开始关心另一半的事——
//! 这类耦合的症状是"改面板布局时装备穿不上了"，而编译期一句话都不会说。
//!
//! # 三条路径
//!
//! | 手势 | 落点 | 结果 |
//! |---|---|---|
//! | 双击装备行 | — | **拆回手牌**（一张装备牌，可再拖给任何人） |
//! | 拖装备行 | 己方另一尊 | 转移（先卸后穿，失败不丢装备） |
//! | 拖装备行 | 空地 / 手牌 / 商店 | **拆回手牌** |
//!
//! 三条路都收在 [`return_worn_to_hand`] 一个出口：各写一遍的话，
//! "手牌满了怎么办"迟早只在其中一条上被处理。
//!
//! # 为什么"拖回原处"与"未超阈值"都不算操作
//!
//! `PointerDragStart` 在指针**首次移动**时就触发（它没有距离阈值），所以一次
//! 单击也可能走一遍 start/end。不拦这两条，单击装备行就等于卸下装备——
//! 而玩家根本不知道自己做错了什么，只会觉得"这游戏装备会自己掉"。

use bevy::prelude::*;

use crate::board::Roster;
use crate::cards::{GearCard, Hand, HandCard, Toast};
use crate::data::GameData;
use crate::deploy::DRAG_SLOP;
use crate::gear::GearPool;
use crate::inspect::{Inspectable, Inspector, Target};
use crate::sale::DropZones;
use crate::state::AppState;
use tog_config::equipment::TierCfg;

/// 正在被拖的一件装备。
#[derive(Resource, Default)]
pub(crate) struct GearDrag {
    /// `(装备下标, 原穿戴者 id)`。`None` = 没有进行中的拖拽。
    from: Option<(usize, u32)>,
    /// 位移是否超过 [`DRAG_SLOP`]。没超过就只是一次点击，不改任何装备。
    moved: bool,
}

pub(crate) struct GearUiPlugin;

impl Plugin for GearUiPlugin {
    fn build(&self, app: &mut App) {
        // observer 挂在装备行实体上（`inspect::setup_panel` 建行时挂），
        // 不走 schedule；这里只准备拖拽状态。
        app.init_resource::<GearDrag>();
    }
}

/// 拖拽开始：锁定这一行指向的那件装备。
///
/// 只响应**左键**：右键在单位上是换位/出售，在装备行上没有任何语义，
/// 让它落进同一个状态机会把两条手势链混成一条。
pub(crate) fn gear_drag_start(
    event: On<PointerDragStart>,
    rows: Query<&Inspectable>,
    state: Res<State<AppState>>,
    mut drag: ResMut<GearDrag>,
    mut insp: ResMut<Inspector>,
) {
    if event.button != PointerButton::Primary || *state.get() != AppState::Ready {
        return;
    }
    let Ok(mark) = rows.get(event.entity) else {
        return;
    };
    let Target::Gear { gear, god } = mark.0 else {
        return;
    };
    drag.from = Some((gear, god));
    drag.moved = false;
    // 拖动过程中把面板钉在这件装备上：玩家得知道自己手里拿的是什么，
    // 否则"我在拖哪一件"只能靠记忆，而三槽里常常有两件长得一样。
    insp.pin_to(Some(mark.0));
}

/// 拖拽中：累计位移过阈值才算"拖"。
pub(crate) fn gear_drag_move(
    event: On<PointerDrag>,
    state: Res<State<AppState>>,
    mut drag: ResMut<GearDrag>,
) {
    if event.button != PointerButton::Primary || *state.get() != AppState::Ready {
        return;
    }
    if drag.from.is_some() && event.distance.length() >= DRAG_SLOP {
        drag.moved = true;
    }
}

/// 松手：按落点决定转移还是卸下。
///
/// 参数多，但这八项各自都是不同资源，收成一个结构只会把"谁在改什么"藏起来。
#[allow(clippy::too_many_arguments)]
pub(crate) fn gear_drag_end(
    event: On<PointerDragEnd>,
    zones: DropZones,
    mut drag: ResMut<GearDrag>,
    mut pool: ResMut<GearPool>,
    mut hand: ResMut<Hand>,
    roster: Res<Roster>,
    data: Res<GameData>,
    mut insp: ResMut<Inspector>,
    mut toast: ResMut<Toast>,
    mut sfx: ResMut<crate::sfx::SfxQueue>,
) {
    let Some((gear, from)) = drag.from.take() else {
        return;
    };
    let moved = std::mem::take(&mut drag.moved);
    if event.button != PointerButton::Primary || !zones.in_ready() {
        return;
    }
    // 没超过阈值 = 一次点击，交给 `pin_click` / `gear_double_click`。
    if !moved {
        return;
    }

    let slots = &data.config.equipment.slots;
    let gear_name = pool.name_at(gear).unwrap_or_default();
    let from_name = god_name(&roster, from);

    // 商店面板浮在棋盘上方：落在面板上必须算"卸下"，
    // 不能被"这一格恰好在面板下面"偷换成转移。
    let target = if zones.over_shop(event.pointer.position) {
        None
    } else {
        zones
            .cell_at(event.pointer.position)
            .and_then(|(row, col)| roster.occupant(row, col))
            .map(|g| g.id)
    };

    let Some(to) = target else {
        // 空地 / 手牌 / 商店 = 拆下。三处落点都是"我不想让他穿了"，
        // 而不是"我要卖掉"——装备没有价格，拆下来唯一的去处就是手牌。
        if unequip_to_hand(
            &mut pool,
            &mut hand,
            &data.config.equipment.tiers,
            gear,
            from,
            &from_name,
            &gear_name,
            slots.removable,
            &mut insp,
            &mut toast,
        ) {
            sfx.push(crate::sfx::Sfx::Unequip);
        }
        return;
    };
    if to == from {
        // 拖回原处 = 取消。撤销视线移动，但不改装备——
        // 否则"拿起又放下"等于卸下，这个手势就没人敢用了。
        insp.pin_to(Some(Target::God(from)));
        return;
    }
    if !slots.removable {
        // 与 `unequip_to_pool` 同一句话：同一条规则在两个手势上说两种话，
        // 玩家会以为是两条不同的限制。
        toast.warn("本局规则不允许拆卸装备");
        return;
    }

    // 先卸后穿：`equip` 的"空闲份数"检查要求这件此刻没被穿走。
    //
    // 唯一的失败窗口是目标槽满 / 同名到上限 / 库存里没有空闲份数——那时装备
    // 已经在库存里，玩家没有损失，只是没穿到目标身上。反过来先穿后卸
    // 会在失败时留下一件"两份同时存在"的装备，那才是真的丢东西。
    // （原型不合**不是**失败：`equip` 只降白值，不拒绝，见 `Fit::OffProto`。）
    pool.unequip(gear, from);
    let to_name = god_name(&roster, to);
    match pool.equip(gear, to, &roster, slots) {
        Ok(_) => {
            toast.show(format!("{from_name} → {to_name}：{gear_name} 已转移"));
            insp.pin_to(Some(Target::God(to)));
            println!("▶ 装备转移：{gear_name} {from_name} → {to_name}");
        }
        Err(e) => {
            // 穿不回去就退回原主，而不是把装备晾在库存里。
            //
            // "晾在库存"在 2026-12-07 之前是说得通的（那时拆卸本来也回库存），
            // 现在装备要么在身上、要么是一张手牌——多出来的第三种状态会让
            // 玩家按 `G` 也找不回来那件他明明看见过的东西。
            // 退回去不会失败：状态与一秒前完全相同，`free_copies` 刚好是 1。
            let back = pool.equip(gear, from, &roster, slots).is_ok();
            debug_assert!(back, "退回原主必须成功：状态与拖拽开始时相同");
            toast.warn(format!(
                "{} · {gear_name} {}",
                e.message(),
                if back {
                    format!("仍穿在 {from_name} 身上")
                } else {
                    "已回库存（G 键重穿）".to_string()
                }
            ));
            insp.pin_to(Some(Target::God(from)));
            println!(
                "▶ 装备转移失败：{}（{gear_name} 留在 {from_name}）",
                e.message()
            );
        }
    }
}

/// 双击装备行：卸回库存。
///
/// 连击计数由 picking 维护（`PickingSettings::multi_click_interval`，默认 500ms），
/// 自己开计时器会与引擎判定不一致：480ms 内的两下，引擎算双击、
/// 自制的算两次单击——`cards.rs` 的出牌逻辑踩过同一个坑。
///
/// 参数九个，但每一项都是不同资源，收成结构只会把"谁在改什么"藏起来。
#[allow(clippy::too_many_arguments)]
pub(crate) fn gear_double_click(
    event: On<PointerClick>,
    rows: Query<&Inspectable>,
    state: Res<State<AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    mut pool: ResMut<GearPool>,
    mut hand: ResMut<Hand>,
    mut insp: ResMut<Inspector>,
    mut toast: ResMut<Toast>,
    mut sfx: ResMut<crate::sfx::SfxQueue>,
) {
    if *state.get() != AppState::Ready || event.button != PointerButton::Primary {
        return;
    }
    if event.count < 2 {
        return;
    }
    let Ok(mark) = rows.get(event.entity) else {
        return;
    };
    let Target::Gear { gear, god } = mark.0 else {
        return;
    };
    let owner = god_name(&roster, god);
    let gear_name = pool.name_at(gear).unwrap_or_default();
    if unequip_to_hand(
        &mut pool,
        &mut hand,
        &data.config.equipment.tiers,
        gear,
        god,
        &owner,
        &gear_name,
        data.config.equipment.slots.removable,
        &mut insp,
        &mut toast,
    ) {
        sfx.push(crate::sfx::Sfx::Unequip);
    }
}

/// 拆不下来 / 拆下来也无处放。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReturnErr {
    /// 这尊身上没有这一件。
    NotWorn,
    /// 手牌格满了。带上格数，提示语才是可执行的。
    HandFull(usize),
}

impl ReturnErr {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::NotWorn => "这尊身上没有这件装备".to_string(),
            Self::HandFull(n) => format!("手牌已满（{n} 格）：先打出一张再拆装备"),
        }
    }
}

/// 把一件**已穿**的装备拆回手牌，返回它的淬炼阶。
///
/// 双击、拖出面板、`Shift+G` 三条路共用的唯一出口。
///
/// # 为什么先问手牌有没有空位
///
/// 顺序反了（先 `unequip` 再 `push`）就等于：手牌满时装备已经从英雄身上摘下来，
/// 却无处可去——玩家看到的正是"装备没了，也没多出一张牌"。
/// 所以空位检查必须在**任何**记账动作之前。
///
/// # 账本：手牌里的装备牌不在库存里
///
/// 收回手牌的那一份会从库存里撤掉（[`GearPool::withdraw`]），淬炼阶跟着牌走。
/// 再穿回去时 `cards::resolve_equip_requests` 会 `grant` 一份回来——
/// 从商店买来的装备牌走的正是同一条路，所以"手牌里的装备牌一律不入库"
/// 始终成立，不需要给牌打"从哪来"的标记。多一个标记就多一处可能忘填。
pub(crate) fn return_worn_to_hand(
    pool: &mut GearPool,
    hand: &mut Hand,
    idx: usize,
    god: u32,
    tiers: &[TierCfg],
) -> Result<u8, ReturnErr> {
    if !hand.has_room() {
        return Err(ReturnErr::HandFull(hand.slots.len()));
    }
    if !pool.worn_on(god).contains(&idx) {
        return Err(ReturnErr::NotWorn);
    }
    // 两个前置都成立了，往下不会失败：`withdraw` 只在 `copies == 0` 时返回 `None`，
    // 而"穿着 = copies 覆盖了全部穿戴者"是这个池子的不变式。
    pool.unequip(idx, god);
    let Some(tier) = pool.withdraw(idx, tiers) else {
        // 不变式被破坏（理论上到不了）。把这一份穿回去，至少玩家没损失。
        return Err(ReturnErr::NotWorn);
    };
    let entry = &pool.entries()[idx];
    let card = HandCard::Gear(GearCard {
        idx,
        name: entry.cfg.name.clone(),
        tier,
        target_proto: entry.cfg.target_proto,
        pantheon: entry.cfg.pantheon.clone(),
    });
    // 空位刚查过，这里失败只可能是这一帧里别人也动了手牌：
    // 那就把这一份还回库存，装备不丢，玩家再按 `G` 穿。
    // 只写视图：卡面实体由 `cards::sync_hand_entities` 下一帧补建。
    // 拆装备是低频操作，晚一帧上屏看不出来；而在这里 spawn 卡面
    // 意味着 gear_ui 要懂卡面版式，那是 `cards.rs` 的知识。
    match hand.append_slot() {
        Some(slot) => {
            hand.slots[slot] = Some(card);
            Ok(tier)
        }
        None => {
            pool.grant(idx, tier, tiers);
            Err(ReturnErr::HandFull(hand.slots.len()))
        }
    }
}

/// 拆下一份并给提示。返回**是否真的拆下来了**。
///
/// # 为什么返回 `bool` 而不是 `()`
///
/// 调用方要靠它决定放哪段音效。若在函数里直接发音效，这个"纯提示函数"
/// 就得持有 `SfxQueue`——而它同时被键盘路径（`gear.rs` 的 `Shift+G`）调用，
/// 那条路径上没有 `ResMut`，于是要么再加一个参数，要么那里就静默没声音。
/// 返回一个布尔，判断留给调用方，两边都不用知道对方的存在。
///
/// 参数多，但每一项都是不同资源/配置：收成结构只会把"谁在改什么"藏起来。
#[allow(clippy::too_many_arguments)]
fn unequip_to_hand(
    pool: &mut GearPool,
    hand: &mut Hand,
    tiers: &[TierCfg],
    gear: usize,
    god: u32,
    owner: &str,
    gear_name: &str,
    removable: bool,
    insp: &mut Inspector,
    toast: &mut Toast,
) -> bool {
    if !removable {
        toast.warn("本局规则不允许拆卸装备");
        return false;
    }
    match return_worn_to_hand(pool, hand, gear, god, tiers) {
        Ok(tier) => {
            // 后半句是必需的：装备一拆就离开"装备行"这个唯一的抓手，
            // 提示里不写出下一条路，玩家会认为它被吞了。
            toast.show(format!(
                "{owner} 卸下 {gear_name} · 已回手牌 · 拖到英雄身上重穿"
            ));
            // 视线留在原处：玩家拆完通常还想看这尊剩下的装备，或者再点下一件。
            insp.pin_to(Some(Target::God(god)));
            println!("▶ 装备卸下：{owner} 卸下 {gear_name}（T{tier} → 手牌）");
            true
        }
        Err(e) => {
            toast.warn(e.message());
            false
        }
    }
}

/// 英雄名。查不到时用 id 占位而不是空串——空名字会让提示读起来像
/// " 卸下 破军 · 已回库存"，玩家无法确认是谁。
fn god_name(roster: &Roster, id: u32) -> String {
    roster
        .gods()
        .iter()
        .find(|g| g.id == id)
        .map_or_else(|| format!("英雄 #{id}"), |g| g.name.clone())
}
