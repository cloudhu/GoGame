//! refresh —— 由 ui/cards.rs 拆分而来。

use super::*;

// ── 每帧刷新 ──────────────────────────────────────────────────────────

/// 每帧：显隐、文本、买得起与否。
///
/// # 卡面不在这里建
///
/// 手牌的增删由 `sync_hand_entities` 负责（比对 `Hand.slots` 与实体，
/// 只动差异的那几张），布局由 `sync_hand_layout` 负责；货架同理，
/// 由 `sync_shop_entities` 负责。这里曾经是一段"拼指纹 → 变了就整排
/// despawn 重铺"的代码，它的三个代价写在 `sync_shop_entities` 的文档里。
///
/// 拖拽期间的"冻结重建"也随之消失：不再重建，就没有"把正在拖的那张炸掉"
/// 这条路径。这比加一个 `if dragging` 的守卫更根本——守卫只是在绕开
/// 重建的副作用，而不是消灭重建本身。
///
/// # 参数只剩两个
///
/// 读的一包（[`CardWorld`]）、节点查询一包（[`CardNodes`]）。
/// 指纹（`UiSig`）与命令一起离场：整排重建删掉之后，这里不再增删任何实体。
pub(crate) fn refresh_card_ui(world: CardWorld, nodes: CardNodes) {
    let CardWorld {
        shop,
        stamina,
        pilot,
        data,
        toast,
    } = world;
    let CardNodes {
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

    // ② 卡面实体：不在这里增删。
    //
    // 手牌由 `sync_hand_entities`（比对 `Hand.slots` 与实体，只动差异的那几张）、
    // 货架由 `sync_shop_entities`（同上，逐格比 `Card`）负责，两者都排在
    // 这条系统之前并 `chain()` 过——所以下面的底色与文本读到的，
    // 就是这一帧最终的那批实体。

    // ③ 固定文本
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
