//! panel —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 货架上这张牌是不是"场上已有同名英雄"。
///
/// # 为什么按名字而不是按卡对象
/// 同名卡可能来自不同阶位（同名不同阶不能合成），但**已上阵提示问的是
/// "这张牌有没有用"**：阶位不同仍值得买来凑同名（规则层会拒绝不同阶合成，
/// 但卡面先提示、再让规则拒绝，比一声不吭地买回来更可解释）。
/// 这里只负责"值不值得多看一眼"，合成判定仍归 `deploy`。
#[must_use]
pub(crate) fn offer_is_deployed(card: &Card, roster: &Roster) -> bool {
    roster.gods.iter().any(|g| g.name == card.name)
}

/// 把当前货架铺进行里。
/// 按 `Shop.offers` 把货架铺出来。
///
/// 这里**不再接收** `Stamina` / `Roster`：买不买得起、要不要高亮，
/// 由 `on_hero_face_added` 从资源里自己取。少两个参数的意义不是省字，
/// 而是"货架的铺排"与"卡面怎么画"解耦——前者改不动后者。
pub(crate) fn fill_shop(commands: &mut Commands, row: Entity, shop: &Shop) {
    let m = CardMetrics::of(132.0);
    for (i, offer) in shop.offers.iter().enumerate() {
        match offer {
            Some(card) => {
                // 同手牌：一条 spawn 说完"哪张牌、第几格"，卡面由 observer 建。
                let card_e = commands
                    .spawn((
                        CardRoot,
                        ChildOf(row),
                        InShop,
                        SlotIndex(i),
                        HeroFace(card.clone()),
                    ))
                    .id();
                crate::inspect::attach(
                    &mut commands.entity(card_e),
                    crate::inspect::Target::Offer(i),
                );
            }
            None => {
                // 买走的位留着不塌缩：位置固定，玩家才不会觉得"刷新后牌跳了位"。
                let box_e = commands
                    .spawn((
                        Node {
                            width: Val::Px(m.w),
                            height: Val::Px(m.h),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: BorderRadius::all(Val::Px(7.0)),
                            ..default()
                        },
                        BackgroundColor(EMPTY_BG),
                        BorderColor::all(LINE),
                        OfferBg(i),
                        SlotIndex(i),
                        Pickable::default(),
                        ChildOf(row),
                    ))
                    .id();
                commands.spawn((
                    Text::new("已购入"),
                    text_style(13.0, INK_DIM),
                    Pickable::IGNORE,
                    ChildOf(box_e),
                ));
            }
        }
    }
}

// ── UI 骨架 ────────────────────────────────────────────────────────────

/// 建三块固定界面：底部手牌栏、右下体力、居中商店。
///
/// 全部绝对定位：UI 要像参考图那样"浮在战场上"，就不能占掉中间那块给棋盘。
/// 手牌和货架的**内容**不在这里建——它们随买卖变化，由 [`refresh_card_ui`]
/// 按内容指纹重建，骨架只建一次。
pub(crate) fn setup_card_ui(mut commands: Commands) {
    // ── 手牌栏：底部居中，空容器，卡由 `sync_hand_entities` 补 ──
    let hand_root = commands
        .spawn((
            HandRoot,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(14.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                // 显式写 Row：默认布局若被全局样式改掉，卡会竖着叠，
                // 而"从左到右"这件事没有任何断言挡得住——只能靠这一行写死。
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::FlexEnd,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .id();
    // 空手牌提示：**常驻**，由 `sync_hand_entities` 切显隐。
    // 以前它在空手牌时被 spawn、有牌时不建，于是"手牌有没有牌"变成
    // "那个实体建没建"——增量同步里这会变成第二套判据。
    commands.spawn((
        HandEmptyHint,
        Text::new("手牌为空 · 按 B 打开商店"),
        text_style(13.0, INK_DIM),
        Pickable::IGNORE,
        ChildOf(hand_root),
    ));

    // ── 提示行：手牌栏正上方，居中 ──
    //
    // 这一行以前只画在商店面板的标题里。商店默认收起，于是"上阵已满""该格已有单位"
    // 这类拒绝**一个字都看不见**——玩家双击一张牌，画面毫无变化，只能得出
    // "双击坏了"这个结论，而实际上规则正常、提示也在，只是被藏起来了。
    //
    // 拒绝类提示必须出现在**玩家视线所在的位置**：他正在看手牌和棋盘，
    // 不在看一个没打开的面板。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(190.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|row| {
            row.spawn((Text::new(""), text_style(15.0, INK_HOT), CardUi::Toast));
        });

    // ── 体力：右下 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(12.0),
                width: Val::Px(150.0),
                padding: UiRect::all(Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(LINE),
            Pickable::IGNORE,
        ))
        .with_children(|panel| {
            panel.spawn((
                Text::new("体力 8/12"),
                text_style(20.0, INK_HOT),
                CardUi::Stamina,
            ));
            panel.spawn((
                Text::new("下回合 +3"),
                text_style(12.0, INK_DIM),
                CardUi::StaminaHint,
            ));
        });

    // ── 商店按钮：右下、体力上方 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(84.0),
                width: Val::Px(150.0),
                height: Val::Px(34.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(LINE),
            // 与「开战」按钮同一个道理：不挂 `Pickable` 的 UI 节点不参与拾取，
            // 按钮画得出来却点不动。这里此前只靠 `B` 键能用，鼠标一直是死的。
            Pickable::default(),
            ShopButton,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new("卡牌商店  B"),
                text_style(13.0, INK),
                Pickable::IGNORE,
            ));
        })
        .observe(click_shop_button);

    // ── 升级棋手按钮：**左下角**，与体力同一笔预算 ──
    //
    // 规则早就有 `E` 买经验，但唯一入口藏在键位表里：玩家盯着"体力 8/12"
    // 时看不到"这 2 点还能换棋手等级"，于是钱只流向买牌。
    // 按钮与 `E` 收敛到同一个 `try_buy_pilot_xp`，两条入口不可能给出两种价格。
    //
    // 2026-12-08：从右下（`right: 12, bottom: 124`）挪到左下。
    // 右下那一列依次是体力、商店、开战，`bottom: 124 + height 44` 正好
    // 压在开战按钮（`bottom: 126, height 40`）上——两个都能点的按钮叠在一起，
    // 玩家点到的永远是后 spawn 的那个，而画面上两个都"看起来能点"。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                bottom: Val::Px(126.0),
                width: Val::Px(150.0),
                height: Val::Px(44.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(1.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(INK_HOT),
            Pickable::default(),
            PilotUpgradeButton,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new("升级棋手  E"),
                text_style(13.0, INK),
                Pickable::IGNORE,
                CardUi::XpButton,
            ));
            b.spawn((
                Text::new("Lv1 · 0/4"),
                text_style(11.0, INK_DIM),
                Pickable::IGNORE,
                CardUi::XpHint,
            ));
        })
        .observe(click_pilot_upgrade);

    // ── 棋手天赋：左下角、升级按钮上方 ──
    //
    // 天赋是"升级买到了什么"的唯一兑现物，但它此前只在升级瞬间以三选一出现，
    // 选完就再也看不见。玩家花体力升到 Lv4，无法回答"我现在有几个天赋、
    // 下一个在哪一级"——那让升级变成一次性的抽奖，而不是一条可见的成长路径。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                bottom: Val::Px(176.0),
                width: Val::Px(150.0),
                height: Val::Px(34.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(LINE),
            Pickable::default(),
            PilotBookButton,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new("棋手天赋  T"),
                text_style(13.0, INK),
                Pickable::IGNORE,
            ));
        })
        .observe(click_pilot_book);

    // ── 棋手天赋面板：居中，默认收起 ──
    //
    // 根节点铺满全屏但 `Pickable::IGNORE`，只有中间那块面板可拾取。
    // 根节点若可拾取，点棋盘边缘会被它吃掉，症状是"某些格子点不动"。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            },
            PilotBookRoot,
            Pickable::IGNORE,
        ))
        .with_children(|wrap| {
            wrap.spawn((
                Node {
                    width: Val::Px(560.0),
                    max_height: Val::Percent(78.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(5.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(SHOP_PANEL),
                BorderColor::all(INK_HOT),
                Pickable::default(),
            ))
            .with_children(|panel| {
                panel.spawn((
                    Text::new("棋手天赋"),
                    text_style(16.0, INK_HOT),
                    Pickable::IGNORE,
                ));
                panel.spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0),
                        ..default()
                    },
                    PilotBookBody,
                    Pickable::IGNORE,
                ));
                panel.spawn((
                    Text::new("点「棋手天赋」按钮关闭 · T 键也可开关"),
                    text_style(11.0, INK_DIM),
                    Pickable::IGNORE,
                ));
            });
        });

    // ── 商店面板：居中偏上，默认收起 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(9.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            ShopRoot,
            Pickable::IGNORE,
        ))
        .with_children(|wrap| {
            wrap.spawn((
                Node {
                    width: Val::Px(452.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    ..default()
                },
                BackgroundColor(SHOP_PANEL),
                BorderColor::all(LINE),
                Pickable::IGNORE,
            ))
            .with_children(|panel| {
                // 标题行：左边标题，右边提示
                panel
                    .spawn((
                        Node {
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|row| {
                        // 提示不再画在这里：商店默认收起，画在收起的面板里等于没画。
                        // 唯一的提示行在手牌上方（见 [`setup_card_ui`]）。
                        row.spawn((Text::new("卡牌商店"), text_style(16.0, INK_HOT)));
                    });

                // 货架行：位置固定在标题与提示之间，卡由 refresh 填
                panel.spawn((
                    ShopRow,
                    Node {
                        column_gap: Val::Px(10.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    Pickable::IGNORE,
                ));

                // 操作提示
                panel.spawn((
                    Text::new("F 刷新（1 体力）    A 买第一张    点击卡片直接买    B 关闭"),
                    text_style(12.0, INK_DIM),
                ));
            });
        });
}
