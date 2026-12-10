//! 装备 / 锦囊 / 效果：三张平牌。
//!
//! 它们的结构完全一样（标题 + 说明 + 一条色带），差异只有配色与文案，
//! 所以共用一个 `PlainLook` 参数结构而不是三段复制粘贴的布局代码。
//! 加第四种平牌 = 加一个 `PlainLook` 常量 + 一个 `build_*_face`。

use super::*;

/// 非英雄牌的三条色。
///
/// 刻意与英雄牌的"阵营色"分开：手牌栏里英雄用五行色，非英雄用这三色，
/// 一眼就能分出"这张是上阵的"和"这张是用掉的"。
/// 三者都取低饱和——它们不该盖过阵营色的存在感。
pub(crate) const GEAR_TINT: Color = Color::srgb(0.56, 0.78, 0.94);

pub(crate) const TRICK_TINT: Color = Color::srgb(0.95, 0.80, 0.46);

pub(crate) const EFFECT_TINT: Color = Color::srgb(0.78, 0.64, 0.96);

/// 非英雄牌那三类的共同版式：类型标签 / 名字 / 副行。
///
/// 它**不认识** `HandCard`：三类牌各传各的字段进来。少一层 `match`，
/// 就少一处"新加一种牌要回来补分支"的地方——加一种牌只要写一个新的
/// `build_*_face` 再挂一个 observer（与 diplopod 的 `add_mesh` 同一条路）。
pub(crate) struct PlainLook<'a> {
    pub(crate) label: &'static str,
    pub(crate) accent: Color,
    pub(crate) title: &'a str,
    pub(crate) sub: &'a str,
}

/// 画一张非英雄牌的骨架（装备 / 锦囊 / 效果共用）。
///
/// # 为什么版式比英雄牌少三段
///
/// 不是省事。英雄牌那四段（立绘水印、名字、词条、战技）全在回答"它是谁"；
/// 而这三类牌只有一个动作：穿上 / 打开 / 生效。给装备牌也摆一块立绘占位，
/// 手牌栏里三种牌看起来就都是"某个角色"，而它们的用法完全不同——
/// 这正是玩家第一局最容易误会的地方（把装备牌当英雄打出去）。
pub(crate) fn build_plain_face(
    commands: &mut Commands,
    root: Entity,
    w: f32,
    margin_left: f32,
    selected: bool,
    look: PlainLook<'_>,
) {
    let m = CardMetrics::of(w);
    let PlainLook {
        label,
        accent,
        title,
        sub,
    } = look;

    commands.entity(root).insert((
        Node {
            width: Val::Px(m.w),
            height: Val::Px(m.h),
            margin: UiRect::left(Val::Px(margin_left)),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            row_gap: Val::Px(w * 0.03),
            padding: UiRect::all(Val::Px(w * 0.04)),
            border: UiRect::all(Val::Px(if selected { 2.0 } else { 1.0 })),
            border_radius: BorderRadius::all(Val::Px(7.0)),
            ..default()
        },
        BackgroundColor(CARD_BG),
        BorderColor::all(if selected { INK_HOT } else { accent }),
        CardBorder(accent),
        CardRoot,
    ));

    // ① 类型标签。它比名字更靠上，因为"这是什么"比"它叫什么"重要——
    //    第一局的玩家还不认识任何一件装备的名字。
    commands.spawn((
        Text::new(label),
        text_style(m.body * 0.95, accent),
        Pickable::IGNORE,
        ChildOf(root),
    ));

    // ② 名字。
    commands.spawn((
        Text::new(title),
        text_style(m.name, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(root),
    ));

    // ③ 副行。限宽 + 居中，长说明会自己折行——不限宽的话
    //    "立即获得 1 件 T4 成装"会撑出卡面，压到隔壁那张牌上。
    let line = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(sub),
        text_style(m.body * 0.85, INK_DIM),
        TextLayout::new(Justify::Center, bevy::text::LineBreak::WordBoundary),
        Pickable::IGNORE,
        ChildOf(line),
    ));
}

/// 装备牌：类型 / 名字 / "给谁穿"。
pub(crate) fn build_gear_face(
    commands: &mut Commands,
    root: Entity,
    g: &GearCard,
    w: f32,
    margin_left: f32,
    selected: bool,
) {
    build_plain_face(
        commands,
        root,
        w,
        margin_left,
        selected,
        PlainLook {
            label: "装备",
            accent: GEAR_TINT,
            title: &g.name,
            sub: &gear_subtitle(g),
        },
    );
}

/// 效果牌：类型 / 名字 / 一句话说明。
pub(crate) fn build_effect_face(
    commands: &mut Commands,
    root: Entity,
    e: &EffectCard,
    w: f32,
    margin_left: f32,
    selected: bool,
) {
    build_plain_face(
        commands,
        root,
        w,
        margin_left,
        selected,
        PlainLook {
            label: "效果",
            accent: EFFECT_TINT,
            title: &e.name,
            sub: &e.desc,
        },
    );
}

/// 锦囊牌：三类里唯一没有载荷的一种——"开出什么"由开牌那一刻的等级决定。
pub(crate) fn build_trick_face(
    commands: &mut Commands,
    root: Entity,
    w: f32,
    margin_left: f32,
    selected: bool,
) {
    build_plain_face(
        commands,
        root,
        w,
        margin_left,
        selected,
        PlainLook {
            label: "锦囊",
            accent: TRICK_TINT,
            title: "锦囊",
            sub: "打开：得 1 张效果牌",
        },
    );
}
