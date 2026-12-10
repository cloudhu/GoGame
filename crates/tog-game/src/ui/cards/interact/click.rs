//! click —— 指针单击：手牌、商店按钮、候选卡。

use crate::cards::*;

/// 点手牌：**双击直接出牌，单击选中**。
///
/// 单选是两段式（选牌 → 点格子），双击是"系统替你挑一格"。
/// 两者都要：两段式是精确布阵，双击是快——一局要打 9 波、每波可能买牌，
/// 每次布阵都点两下会让整备阶段变成操作负担。
///
/// # 双击从哪来
/// picking 已经内置了连击计数：`PointerClick::count` 是"连续第几次点击"，
/// 间隔阈值由 `PickingSettings::multi_click_interval` 决定（默认 500ms）。
/// 自己开一个计时器记"上次点这张牌是什么时候"会与引擎的判定不一致——
/// 玩家在 480ms 内点了两下，引擎认为是双击，自制的计时器可能认为是两次单击。
///
/// # 拖拽的时候这里什么都不做
/// `PointerDragStart` 在**第一次指针移动**时就触发（没有距离阈值），
/// 所以每次点击都可能顺带触发一次拖拽。真正区分"拖"和"按着抖了一下"的
/// 是 `PointerDrag` 里累计的距离（见 [`update_drag`]），在这里表现为
/// `drag_moved()`。已经拖动了就交给 [`end_drag`] 处理落点，
/// 否则松手这一刻会有两条规则同时想处理同一张牌。
///
/// # 它按 `PlayKind` 分派，不看 Face
///
/// "这张牌拨一下会怎样"由实体自己回答（`PlayKind`，出生时登记），
/// 不由 `Hand.slots[槽位]` 回答。这是从 diplopod 学到的第一条
/// （`docs/38 §2`）：
///
/// ```text
/// diplopod  check_collision: match obstacle { .. }   ← 分派依据是实体身上的组件
/// 本项目(旧) cards.get(e) → SlotIndex → hand.slots[i] → match HandCard  ← 把实体当索引用
/// ```
///
/// 旧写法把事件给的实体立刻扔掉、换成一个模型下标，再问模型"这是什么"。
/// 那正是面向对象的形状：实体是视图，资源是模型，视图必须回查模型才能做事。
/// 现在实体自足——`Query<…, With<InHand>>` 限定在手牌里，
/// `PlayKind` 直接回答"拨一下走哪条规则"，`Hand` 一次都不用碰。
pub(crate) fn click_hand_card(
    event: On<PointerClick>,
    cards: Query<(&SlotIndex, &PlayKind), With<InHand>>,
    state: Res<State<AppState>>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    mut intents: Intents,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    let Ok((card, kind)) = cards.get(event.entity) else {
        return;
    };
    if deploy.drag_moved() {
        return;
    }

    // 装备牌：点一下**不穿上**。它的语义是"给这尊神穿"，没有对象就没有意义，
    // 所以只给一句提示，牌留在手里（2026-12-04 的决定，理由见 `equip.rs`）。
    if *kind == PlayKind::Equip {
        deploy.selected = None;
        trace(format!("click：槽 {} 装备牌 → 提示要拖拽", card.0));
        toast.warn("装备要拖到英雄身上才穿得上");
        return;
    }

    // 锦囊 / 效果牌：拨一下就结算，不需要选格子。
    //
    // 放在双击判断**之前**，因为对它们来说"单击 / 双击"没有区别：
    // 双击不会是"打出两次"——第一次结算后槽位已空，第二次在函数开头
    // 就被挡掉了。而锦囊是**同格替换**，双击会顺手把开出的效果牌也用掉，
    // 那正是玩家的本意（连点两下 = 打开并使用）。
    if intents.poke(*kind, card.0) {
        deploy.selected = None;
        trace(format!("click：槽 {} 非布阵牌 → 直接结算", card.0));
        return;
    }

    // 剩下只有布阵（英雄牌）。
    if event.count >= 2 {
        deploy.selected = None;
        trace(format!("click：槽 {} 双击（count=2）→ 出牌", card.0));
        intents.play.write(PlayRequest {
            slot: card.0,
            at: DropAt::Anywhere,
        });
        return;
    }

    trace(format!(
        "click：实体 {} 槽 {} 单击（count={}）→ 选中切换",
        event.entity, card.0, event.count
    ));
    deploy.selected = if deploy.selected == Some(card.0) {
        None
    } else {
        Some(card.0)
    };
    toast.show(if deploy.selected.is_some() {
        "已选中 · 点格子精确布阵，或双击直接打出"
    } else {
        "已取消选择"
    });
}

/// 点商店按钮 = 按 B。
pub(crate) fn click_shop_button(
    _: On<PointerClick>,
    mut shop: ResMut<Shop>,
    mut toast: ResMut<Toast>,
    mut book: Query<&mut Node, With<PilotBookRoot>>,
    pilot: Res<Pilot>,
) {
    // 三选一挂着时不开商店：面板在屏幕正中，商店在它上方，
    // 两块同时出现时货架会压住天赋标题。规则已经在 `card_hotkeys` 里
    // 锁过一次，按钮必须走同一条判据——否则"键盘不让开、鼠标能开"。
    if crate::pilot::talent_locked(&pilot) {
        toast.warn("先选完这张天赋（1 / 2 / 3），再开商店");
        return;
    }
    toggle_shop(&mut shop, &mut toast);
    if shop.is_open() {
        close_talent_book(&mut book, "与商店互斥");
    }
}

/// 点候选卡 = 买那一张。
///
/// `PointerClick` 是实体事件，`event.entity` 就是被点中的实体。
/// 这里用 `Query<&OfferBg>` 反查下标——不把下标塞进 `PointerClick` 里，
/// 因为那是引擎类型，塞不进去。
pub(crate) fn click_offer(
    event: On<PointerClick>,
    offers: Query<&OfferBg>,
    mut shop: ResMut<Shop>,
    mut hand: ResMut<Hand>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<Toast>,
) {
    let Ok(bg) = offers.get(event.entity) else {
        return;
    };
    buy(&mut shop, &mut hand, &mut stamina, &mut toast, bg.0);
}
