//! refresh —— 由 ui/cards.rs 拆分而来。

use super::*;

// ── 每帧刷新 ──────────────────────────────────────────────────────────

/// 每帧：显隐、文本、买得起与否，以及**按内容指纹重建卡面**。
///
/// 为什么重建而不是原地改文本：卡面的信息量来自结构（角标、色带、四段版式），
/// "改一张卡"实际要改六七个节点。买卖是低频事件（一次点击一次重建），
/// 重建的成本远低于维护一套增量更新卡面的逻辑——后者每加一个字段就要多一处同步。
///
/// 参数只剩四个：读的一包（[`CardWorld`]）、节点查询一包（[`CardNodes`]）、
/// 指纹与命令各一个。拆包之后正文一行没改——离场的是签名，不是逻辑。
pub(crate) fn refresh_card_ui(
    world: CardWorld,
    nodes: CardNodes,
    mut sig: ResMut<UiSig>,
    mut commands: Commands,
) {
    let CardWorld {
        shop,
        roster,
        stamina,
        pilot,
        data,
        toast,
    } = world;
    let CardNodes {
        shop_row,
        offer_cards,
        mut root,
        mut texts,
        mut offer_bgs,
    } = nodes;
    // ① 商店显隐
    let want = if shop.open {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut root {
        if node.display != want {
            node.display = want;
        }
    }

    // ② 手牌：**内容**变了才整行重建。
    //
    // 选中态不进指纹——这一条是双击能不能工作的全部原因。选中会让整行重建，
    // 重建换掉了卡实体，而 picking 的连击计数与"按下的实体"都是按实体记的：
    // 第二下点击落到一张新实体上，`count` 从 1 重来，`>= 2` 的分支永远进不去。
    // 选中只是一圈描边，改它不需要动实体树（见 [`sync_selection`]）。
    // ② 手牌：**不在这里重建**。
    //
    // 增删由 `sync_hand_entities` 负责（它比对 `Hand.slots` 与实体，只动
    // 差异的那几张），布局由 `sync_hand_layout` 负责（它按槽位算折叠间距）。
    // 这里曾经是一段"拼指纹 → 变了就整排 despawn 重铺"的代码，它的三个代价
    // 写在 `sync_hand_entities` 的文档里。
    //
    // 拖拽期间的"冻结重建"也随之消失：不再重建，就没有"把正在拖的那张炸掉"
    // 这条路径。这比加一个 `if dragging` 的守卫更根本——守卫只是在绕开
    // 重建的副作用，而不是消灭重建本身。

    // ③ 货架：同上。指纹只看"哪几张、还剩几张"，
    //    买得起买不起不进指纹——那只改底色，进指纹会让每次体力变化都重建整排。
    let mut shop_sig = shop
        .offers
        .iter()
        .map(|o| o.as_ref().map_or("-", |c| c.name.as_str()))
        .collect::<Vec<_>>()
        .join("|");
    // 高光也进指纹：货架没变但玩家刚把同名卡打上场时，边框要立刻亮起来。
    // 反过来若漏了这一半，玩家看到的是"我上了他，货架却没反应"——
    // 和按钮点了没反应一样，属于静默失效。
    shop_sig.push('#');
    shop_sig.push_str(
        &roster
            .gods
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>()
            .join("|"),
    );
    if sig.shop.as_deref() != Some(shop_sig.as_str()) {
        for entity in &offer_cards {
            commands.entity(entity).despawn();
        }
        if let Some(row_entity) = shop_row.iter().next() {
            fill_shop(&mut commands, row_entity, &shop);
            sig.shop = Some(shop_sig);
        }
    }

    // ④ 固定文本
    for (slot, mut text, mut color) in &mut texts {
        let (next, ink) = match *slot {
            CardUi::Stamina => (
                format!("体力 {}/{}", stamina.current, stamina.max),
                if stamina.current == 0 {
                    INK_DIM
                } else {
                    INK_HOT
                },
            ),
            // 棋手等级放在这里而不是单独开一块面板：它和体力是同一笔预算，
            // 分两块放会让玩家以为它们是两件事。
            CardUi::StaminaHint => (
                {
                    // 人口写成"6+3=9"而不是只写 9：玩家看到一个比等级表大的数，
                    // 必须能当场归因到天赋/棋手上，否则会以为界面算错了。
                    let (base, delta, real) = pilot.capacity_breakdown(&data.config);
                    let pop = if delta == 0 {
                        format!("人口 {real}")
                    } else {
                        format!("人口 {base}{delta:+}={real}")
                    };
                    format!(
                        "下回合 +{} · {} Lv{}（{pop}）",
                        stamina.per_turn,
                        pilot.name(&data.config),
                        pilot.level(),
                    )
                },
                INK_DIM,
            ),
            CardUi::XpButton => {
                // 价格**只能**从 `energy_to_next` 取（补齐制：一次付清本级缺口）。
                // 界面上写死 `缺口 × 汇率` 的那一行算术，迟早与真正的扣费分叉，
                // 而症状是"按钮写 12、扣了 17"——不崩、不报，只是玩家不再信这个数。
                if pilot.progress.is_max() {
                    ("棋手已满级  E".to_string(), INK_DIM)
                } else if pilot.has_pending_talent() {
                    ("先选天赋 · 再升级".to_string(), INK_DIM)
                } else {
                    let cost = pilot.energy_to_next(&data.config).unwrap_or(0);
                    (
                        format!("升级棋手  E · {cost}体力"),
                        if stamina.current >= cost {
                            AWAKE_GOLD
                        } else {
                            INK_DIM
                        },
                    )
                }
            }
            CardUi::XpHint => {
                let need = pilot.to_next(&data.config);
                let label = match need {
                    None => format!("Lv{} · 天赋已开完", pilot.level()),
                    Some(left) => {
                        let have = pilot.progress.xp();
                        let total = have + left;
                        format!("Lv{} · {have}/{total}", pilot.level())
                    }
                };
                (label, INK_DIM)
            }
            CardUi::Toast => (
                if toast.ttl > 0.0 {
                    toast.text.clone()
                } else {
                    String::new()
                },
                if toast.awake {
                    AWAKE_GOLD
                } else if toast.warn {
                    WARN
                } else {
                    INK_HOT
                },
            ),
        };
        if text.0 != next {
            text.0 = next;
        }
        if color.0 != ink {
            color.0 = ink;
        }
    }

    // ⑤ 买得起 / 买不起只改卡底亮度，不重建
    for (bg, mut color) in &mut offer_bgs {
        let want = match shop.offers.get(bg.0) {
            Some(Some(card)) if card.cost <= stamina.current => CARD_BG,
            Some(Some(_)) => POOR_BG,
            _ => EMPTY_BG,
        };
        if color.0 != want {
            color.0 = want;
        }
    }
}

/// 提示计时。
pub(crate) fn tick_toast(time: Res<Time>, mut toast: ResMut<Toast>) {
    if toast.ttl <= 0.0 {
        return;
    }
    toast.ttl -= time.delta_secs();
    if toast.ttl < 0.0 {
        toast.ttl = 0.0;
        toast.text.clear();
    }
}
