//! refresh —— 由 ui/cards.rs 拆分而来。
//!
//! # 一条系统回答一个问题
//!
//! 这里曾经是 `refresh_card_ui`：一条系统同时管商店显隐、体力文本、人口提示、
//! 升级按钮、天赋进度、提示行、货架底色——七件事。它的参数是两个"包"
//! （`CardWorld` / `CardNodes`），而包的作用正是把七件事挤进一个签名里。
//!
//! 拆开之后判据只有一条：**每条系统只读它必须回应的那几个资源**，
//! 于是"什么时候该跑"变成一个可以写在签名上的事实（`run_if`），
//! 而不是"反正每帧都跑一遍"。这与 diplopod 的
//! `movement.run_if(on_timer(..))`、`game_over.run_if(on_message::<GameOver>)`
//! 是同一个动作：**让触发条件出现在装配处，而不是藏在系统体里**。
//!
//! # 卡面不在这里建
//!
//! 手牌的增删由 `sync_hand_entities` 负责（比对 `Hand.slots` 与实体，
//! 只动差异的那几张），布局由 `sync_hand_layout` 负责；货架同理，
//! 由 `sync_shop_entities` 负责。这里曾经是一段"拼指纹 → 变了就整排
//! despawn 重铺"的代码，它的三个代价写在 `sync_shop_entities` 的文档里。
//!
//! 拖拽期间的"冻结重建"也随之消失：不再重建，就没有"把正在拖的那张炸掉"
//! 这条路径。这比加一个 `if dragging` 的守卫更根本——守卫只是在绕开
//! 重建的副作用，而不是消灭重建本身。

use super::*;

// ── 每帧刷新 ──────────────────────────────────────────────────────────

/// 商店面板显隐。**只读 `Shop.open`**。
///
/// 从 `refresh_card_ui` 里拆出来的第一件事，理由最直白：它写的是
/// `ShopRoot` 的 `Node.display`，与其余六件事没有任何共享数据。
/// 合在一起时，"改一下体力字号"和"商店开没开"住在同一个函数里。
pub(crate) fn show_shop(shop: Res<Shop>, mut root: Query<&mut Node, With<ShopRoot>>) {
    let want = if shop.is_open() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut root {
        if node.display != want {
            node.display = want;
        }
    }
}

/// 卡面上的固定文本：体力、人口、升级按钮、天赋进度、提示行。
///
/// # 为什么这五格还在一条系统里
///
/// 它们共用**一次查询**（`CardUi` 一个枚举 + 一个 `Query`）。拆成五条就要给
/// 每一格一个标记组件，于是五条查询互相之间必须写 `Without` 链来让 Bevy
/// 静态证明不冲突——那是本项目已经推翻过一次的形状（见 `components/card.rs`
/// 对 `CardUi` 的说明）。
///
/// 合起来的那一份代价是"要读四个资源"，而它被 `run_if` 收在装配处：
/// 四个资源都没变时，这条系统整帧不跑。
pub(crate) fn refresh_card_texts(
    stamina: Res<Stamina>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
    toast: Res<Toast>,
    mut texts: Query<(&CardUi, &mut Text, &mut TextColor)>,
) {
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
                match toast.kind {
                    ToastKind::Awake => AWAKE_GOLD,
                    ToastKind::Refused => WARN,
                    ToastKind::Info => INK_HOT,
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
}

/// 货架底色：买得起 / 买不起 / 已购入。
///
/// 只改亮度、不重建（重建会把 picking 的连击计数与拖拽状态一起扔掉，
/// 见 `CardBorder` 的注释）。
pub(crate) fn tint_offer_bg(
    shop: Res<Shop>,
    stamina: Res<Stamina>,
    mut offer_bgs: Query<(&OfferBg, &mut BackgroundColor), Without<CardUi>>,
) {
    for (bg, mut color) in &mut offer_bgs {
        let want = match shop.offers().get(bg.0) {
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
