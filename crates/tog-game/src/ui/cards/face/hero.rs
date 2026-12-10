//! 英雄脸：名字、费用、阶位徽记、六项属性条、觉醒金冠。
//!
//! 这是卡面里唯一需要"布局"的一段：三行文字 + 一根条 + 两个角标，
//! 位置是相对卡宽算出来的。所以它单独一个文件——改"属性条多高"不该
//! 碰到装备卡的标题行。

use super::*;

/// 画一张卡，返回根实体。
///
/// 版式照参考图从上到下四段：
/// ```text
/// ┌──────────────┐
/// │(3)     立绘  │  ← 左上角能量角标 + 阵营单字水印
/// │     关胜      │  ← 名字压在立绘下沿
/// ├──────────────┤
/// │ 词条 礼序     │  ← 中下：词条 / 机制说明 / 共鸣
/// │ 位次加成源…   │
/// │ 共鸣 礼法自然  │
/// ├──────────────┤
/// │   礼乐·儒门   │  ← 底部阵营色带
/// └──────────────┘
/// ```
///
/// `margin_left` 是给手牌折叠用的负外边距（见 [`hand_step`]）。
/// `offer` 为 `Some(i)` 时挂点击观察者——只有商店的卡能点着买：
/// 手牌点了没有语义（打出还没做），给手牌挂观察者只会骗玩家去点。
/// `deployed` 仅在货架上为"这张牌与场上某尊同名"时为真：描一圈高光，
/// 玩家不用记住上阵名单就知道"买它可以直接合成"。
#[allow(clippy::too_many_arguments)] // 版面参数一律来自一次绘制调用，打包成结构只会多一层间接
pub(crate) fn build_hero_face(
    commands: &mut Commands,
    root: Entity,
    card: &Card,
    w: f32,
    affordable: bool,
    margin_left: f32,
    offer: Option<usize>,
    deployed: bool,
    selected: bool,
) {
    let m = CardMetrics::of(w);
    // 阵营色描边是"未选中"的样子，也是选中被取消后要还原的那一色。
    let accent = shade(card.color, 0.95);

    commands.entity(root).insert((
        Node {
            width: Val::Px(m.w),
            height: Val::Px(m.h),
            margin: UiRect::left(Val::Px(margin_left)),
            flex_direction: FlexDirection::Column,
            border: UiRect::all(Val::Px(if deployed {
                DEPLOYED_EDGE_W
            } else if selected {
                2.0
            } else {
                1.0
            })),
            border_radius: BorderRadius::all(Val::Px(7.0)),
            ..default()
        },
        BackgroundColor(if affordable { CARD_BG } else { POOR_BG }),
        // 选中与"已上阵"都改边框：折叠状态下每张卡只露出 80% 宽，
        // 换个底色反而看不出来，边框是唯一"每张都完整可见"的边。
        // 两者撞在一起时以选中为准——拖拽/选中是正在发生的操作，
        // 高光是静态提示，操作态必须赢。
        BorderColor::all(if selected {
            INK_HOT
        } else if deployed {
            DEPLOYED_EDGE
        } else {
            accent
        }),
        CardBorder(accent),
        CardRoot,
    ));

    // ① 立绘区
    let portrait = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(m.portrait),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(shade(card.color, 0.52)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();

    // 没有美术资源时，一个低透明度的大字比一块纯色更像"立绘占位"：
    // 纯色卡一眼看不出是哪一家，大字一眼就是。
    commands.spawn((
        Text::new(card.pantheon.clone()),
        text_style(m.portrait * 0.56, Color::srgba(1.0, 1.0, 1.0, 0.09)),
        Pickable::IGNORE,
        ChildOf(portrait),
    ));

    // 名字牌：压在立绘下沿。半透明黑底是必须的——
    // 亮阵营色（道门的金）上直接写白字，对比度只有 2:1 上下，读不清。
    let plate = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                height: Val::Px(m.portrait * 0.38),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.04, 0.58)),
            Pickable::IGNORE,
            ChildOf(portrait),
        ))
        .id();
    commands.spawn((
        Text::new(card.name.clone()),
        text_style(m.name, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(plate),
    ));

    // 能量角标（左上）。圆形 + 金边：与体力面板同一个强调色，
    // 玩家不需要被告知"这就是要花的东西"。
    let badge = m.w * 0.21;
    let badge_node = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(3.0),
                top: Val::Px(3.0),
                width: Val::Px(badge),
                height: Val::Px(badge),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Percent(50.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.04, 0.07, 0.94)),
            BorderColor::all(INK_HOT),
            Pickable::IGNORE,
            ChildOf(portrait),
        ))
        .id();
    commands.spawn((
        Text::new(card.cost.to_string()),
        text_style(m.w * 0.115, INK_HOT),
        Pickable::IGNORE,
        ChildOf(badge_node),
    ));

    // ② 中下：词条与共鸣
    let desc = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                padding: UiRect::new(Val::Px(6.0), Val::Px(6.0), Val::Px(4.0), Val::Px(3.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(1.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.05, 0.09, 0.97)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(card.proto_label.clone()),
        text_style(m.body * 1.04, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    commands.spawn((
        Text::new(if card.is_neutral {
            // 中立的词条栏写事实，不写"客卿"：它不吃掉落层词条，
            // 而"词条 · 客卿"会被读成"它有一条叫客卿的词条"。
            "词条 · 不入石碣".to_string()
        } else if card.tag.is_empty() {
            format!("词条 · {}", card.role)
        } else {
            format!("词条 {}", card.tag)
        }),
        text_style(m.body * 1.04, INK_HOT),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    // 战技：这一行是这一版**新增且唯一一条"打起来会变"的卡面信息**。
    //
    // 放在机制说明之前：说明是设定（"礼，位次加成源"），战技是规则（"每 3 击 ×1.6"）。
    // 版面从上到下依次是"它是什么 → 它怎么打 → 它的背景"，玩家扫一眼就能做取舍。
    commands.spawn((
        Text::new(format!("战技 {}", card.art.label())),
        text_style(m.body * 1.04, INK_HOT),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    commands.spawn((
        Text::new(card.note.clone()),
        text_style(m.body, INK),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    if !card.resonance.is_empty() {
        commands.spawn((
            Text::new(format!("共鸣 {}", card.resonance)),
            text_style(m.body * 0.95, INK_DIM),
            Pickable::IGNORE,
            ChildOf(desc),
        ));
    }

    // ③ 底部阵营色带
    let band = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(m.band),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(shade(card.color, 0.82)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(card.pantheon_full.clone()),
        text_style(m.band * 0.52, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(band),
    ));

    if let Some(i) = offer {
        commands
            .entity(root)
            .insert(OfferBg(i))
            .observe(click_offer);
    }
}
