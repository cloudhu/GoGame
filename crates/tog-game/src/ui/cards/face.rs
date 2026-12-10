//! face —— 由 ui/cards.rs 拆分而来。

use super::*;

/// 面板圆角。
pub(crate) const RADIUS: f32 = 6.0;

/// 商店面板底色：比普通面板更实。
///
/// 弹出层浮在棋盘正上方，0.78 的透明会让棋盘线穿过来，三张卡的边界就糊了。
/// 普通 HUD 面板贴在四角的暗背景上，可以透；弹出层必须压住底下。
pub(crate) const SHOP_PANEL: Color = Color::srgba(0.02, 0.03, 0.06, 0.96);

/// 卡面底色（可买）。
pub(crate) const CARD_BG: Color = Color::srgba(0.09, 0.11, 0.18, 0.94);

/// 买不起的卡：压暗而不是隐藏，玩家要看得见"差多少"。
pub(crate) const POOR_BG: Color = Color::srgba(0.06, 0.07, 0.10, 0.94);

/// 空槽（只有商店会有：买走的位留着，方便记"我买的是第几张"）。
pub(crate) const EMPTY_BG: Color = Color::srgba(0.14, 0.16, 0.22, 0.30);

/// 卡名用的近白色。比 `INK` 更亮，因为它压在花色底板上。
const CARD_NAME: Color = Color::srgb(0.97, 0.96, 0.93);

/// 警告色（"这一下没做成"）。比正红浅一档：它压在深色棋盘上，
/// 纯红在暗底上发闷，偏橙的珊瑚色才既醒目又不刺眼。
pub(crate) const WARN: Color = Color::srgb(1.00, 0.55, 0.44);

/// 觉醒色（白金）。
///
/// 比 `INK_HOT`（1.00, 0.82, 0.42）更亮、更接近白：金色的"更金"是量变，
/// 玩家在深色底上分不出两条黄色提示；**往白里推**才读得出"这一条不一样"。
pub(crate) const AWAKE_GOLD: Color = Color::srgb(1.00, 0.96, 0.74);

/// 商店里"这张牌的英雄已经上阵"的边缘高光。
///
/// 选青白而不是金：金色已经属于选中与觉醒，同一个颜色两种含义会让玩家
/// 分不清"我点过了"和"这张能合"。加粗到 2.6px 是因为卡在 132px 宽、
/// 三张并排时，1px 的亮边在 1280×720 下几乎看不见。
pub(crate) const DEPLOYED_EDGE: Color = Color::srgb(0.55, 0.94, 0.95);
pub(crate) const DEPLOYED_EDGE_W: f32 = 2.6;

// ── 卡面 ──────────────────────────────────────────────────────────────

/// 卡面的几何参数，全部由卡宽等比推出。
///
/// 手牌 112 宽、商店 132 宽：两处必须"看起来是同一张卡"，
/// 所以比例只写一份。写两套写死的尺寸，改一处另一处就走形。
#[derive(Clone, Copy)]
pub(crate) struct CardMetrics {
    /// 卡宽。
    pub(crate) w: f32,
    /// 卡高。
    pub(crate) h: f32,
    /// 立绘区高。
    portrait: f32,
    /// 名字字号。
    name: f32,
    /// 正文字号。
    body: f32,
    /// 底部色带高。
    band: f32,
}

impl CardMetrics {
    pub(crate) fn of(w: f32) -> Self {
        Self {
            w,
            h: w * 1.46,
            portrait: w * 0.60,
            name: w * 0.125,
            body: w * 0.082,
            band: w * 0.145,
        }
    }
}

/// 把颜色按比例压暗。立绘底板与底部色带是"同一个阵营色、两个明度"，
/// 用同一个函数推，色相就不会在两处漂移。
fn shade(color: Color, k: f32) -> Color {
    let l = LinearRgba::from(color);
    Color::linear_rgb(l.red * k, l.green * k, l.blue * k)
}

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
fn build_hero_face(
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

/// 手牌卡宽与间距。
pub(crate) const HAND_CARD_W: f32 = 112.0;
pub(crate) const HAND_GAP: f32 = 8.0;

/// 手牌栏的最大跨度（像素）。
///
/// 760 是"两块侧面板之间的净宽"：左面板右缘 248、右面板左缘 1032，中间 784。
/// 写成 100% 会让手牌盖住侧面板——面板里是等级和战报，
/// 手牌遮住它们等于让玩家在"看牌"和"看队伍"之间二选一。
pub(crate) const HAND_MAX_SPAN: f32 = 760.0;

/// 每张卡前进多少像素。小于卡宽时即折叠（后一张压住前一张的右缘）。
///
/// 折叠不是"超过 N 张就折"——那个 N 会随窗口宽度失效。这里直接解：
/// 总宽超了就把间距压到"正好铺满 [`HAND_MAX_SPAN`]"，压到负值自然开始叠。
/// 于是 8 张时每张露 92px（约 82%），再多也不会溢出屏幕。
pub(crate) fn hand_step(n: usize, w: f32) -> f32 {
    if n <= 1 {
        return w + HAND_GAP;
    }
    let total = n as f32 * w + (n - 1) as f32 * HAND_GAP;
    if total <= HAND_MAX_SPAN {
        w + HAND_GAP
    } else {
        (HAND_MAX_SPAN - w) / (n - 1) as f32
    }
}

/// 非英雄牌的三条色。
///
/// 刻意与英雄牌的"阵营色"分开：手牌栏里英雄用五行色，非英雄用这三色，
/// 一眼就能分出"这张是上阵的"和"这张是用掉的"。
/// 三者都取低饱和——它们不该盖过阵营色的存在感。
const GEAR_TINT: Color = Color::srgb(0.56, 0.78, 0.94);
const TRICK_TINT: Color = Color::srgb(0.95, 0.80, 0.46);
const EFFECT_TINT: Color = Color::srgb(0.78, 0.64, 0.96);

/// 非英雄牌那三类的共同版式：类型标签 / 名字 / 副行。
///
/// 它**不认识** `HandCard`：三类牌各传各的字段进来。少一层 `match`，
/// 就少一处"新加一种牌要回来补分支"的地方——加一种牌只要写一个新的
/// `build_*_face` 再挂一个 observer（与 diplopod 的 `add_mesh` 同一条路）。
struct PlainLook<'a> {
    label: &'static str,
    accent: Color,
    title: &'a str,
    sub: &'a str,
}

/// 画一张非英雄牌的骨架（装备 / 锦囊 / 效果共用）。
///
/// # 为什么版式比英雄牌少三段
///
/// 不是省事。英雄牌那四段（立绘水印、名字、词条、战技）全在回答"它是谁"；
/// 而这三类牌只有一个动作：穿上 / 打开 / 生效。给装备牌也摆一块立绘占位，
/// 手牌栏里三种牌看起来就都是"某个角色"，而它们的用法完全不同——
/// 这正是玩家第一局最容易误会的地方（把装备牌当英雄打出去）。
fn build_plain_face(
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

/// 把「这张牌是什么」与「拨它一下走哪条规则」一起挂成组件。
///
/// 四个 Face 互斥，这里按 `HandCard` 的变体分派。看起来只是把 enum
/// 拆成四个组件，但查询侧的差别是实质的：
/// "手里有几张英雄牌"从 `hand.cards().filter(|c| c.as_hero().is_some())`
/// 变成 `Query<&HeroFace, With<InHand>>`——筛选交给 archetype，不写 match。
///
/// # 这里是 `PlayKind` 唯一的写者
///
/// Face 与 [`PlayKind`] 必须同时插入：前者回答"它是什么"，后者回答
/// "拨它一下走哪条规则"。分两处写就迟早有一处漏掉，而漏掉的症状是
/// "这张牌点了没反应"——查起来要跨三个模块。
///
/// 一条 arm 就是一次登记：**加一种牌，只改这里**。点击、拖拽、自动局
/// 三条入口读的都是 `PlayKind`，它们一行都不用动。
pub(crate) fn attach_face(commands: &mut EntityCommands, card: &HandCard) {
    match card {
        HandCard::Hero(c) => {
            commands.insert((HeroFace(c.clone()), PlayKind::Deploy));
        }
        HandCard::Gear(g) => {
            commands.insert((GearFace(g.clone()), PlayKind::Equip));
        }
        HandCard::Effect(e) => {
            commands.insert((EffectFace(e.clone()), PlayKind::Use));
        }
        HandCard::Trick => {
            commands.insert((TrickFace, PlayKind::Open));
        }
    }
}

/// 货架卡宽。比手牌宽一点，但比例同源（见 [`CardMetrics`]）。
///
/// `pub(crate)`：占位框（`spawn_empty_slot`）要跟真卡一样宽，
/// 否则买走一格之后整排会重新排版——而"位置固定"正是占位框存在的理由。
pub(crate) const SHOP_CARD_W: f32 = 132.0;

/// 建卡面所需的上下文，全部由 observer 从**实体与资源**里推导。
///
/// 这是 diplopod 的 `add_mesh` 在本项目的对应物：spawn 点只说
/// "这是哪张牌、在第几格"，至于画多宽、买不买得起、要不要高亮，
/// 由这里统一回答。以前这些答案是从 `spawn_card` 的七个实参传进去的，
/// 于是每一个 spawn 点都被迫知道卡面版式——`gear_ui` 拆装备时
/// 差点也要知道，上一轮只好退成"只写视图、下一帧补建"。
#[derive(Clone, Copy)]
struct FaceCtx {
    w: f32,
    offer: Option<usize>,
    affordable: bool,
    deployed: bool,
    selected: bool,
}

/// 从实体自身推导卡面参数。推导不出（没挂 `SlotIndex`）就放弃——
/// 卡面是表现，表现层不该因为数据不全而 panic。
fn face_ctx(
    entity: Entity,
    slots: &Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<&Stamina>,
    roster: Option<&Roster>,
    deploy: Option<&Deploy>,
    card: Option<&Card>,
) -> Option<FaceCtx> {
    let (slot, in_shop) = slots.get(entity).ok()?;
    Some(FaceCtx {
        w: if in_shop { SHOP_CARD_W } else { HAND_CARD_W },
        offer: if in_shop { Some(slot.0) } else { None },
        affordable: match (card, stamina) {
            (Some(c), Some(s)) => c.cost <= s.current,
            _ => true,
        },
        deployed: match (card, roster) {
            (Some(c), Some(r)) => in_shop && offer_is_deployed(c, r),
            _ => false,
        },
        selected: matches!(deploy, Some(d) if d.selected == Some(slot.0)),
    })
}

// ── 四个 observer：事实出现 → 表现跟上 ──────────────────────────────
//
// 这四个函数就是 diplopod 的 `food::add_mesh`。注册在 `CardPlugin` 上，
// 于是"往世界里放一张英雄牌"这件事，从**一条 spawn 语句**就完成了，
// 不需要调用方再记得"顺便把卡面建出来"。
//
// 分开写而不是合成一个泛型，是因为 `On<Add<T>>` 的 T 各不相同——
// 泛型 observer 在 Bevy 里要额外包一层，可读性反而更差。

pub(crate) fn on_hero_face_added(
    face: On<Add<HeroFace>>,
    faces: Query<&HeroFace>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) {
    let Ok(hero) = faces.get(face.entity) else {
        return;
    };
    let Some(ctx) = face_ctx(
        face.entity,
        &slots,
        stamina.as_deref(),
        roster.as_deref(),
        deploy.as_deref(),
        Some(&hero.0),
    ) else {
        return;
    };
    build_hero_face(
        &mut commands,
        face.entity,
        &hero.0,
        ctx.w,
        ctx.affordable,
        0.0,
        ctx.offer,
        ctx.deployed,
        ctx.selected,
    );
}

pub(crate) fn on_gear_face_added(
    face: On<Add<GearFace>>,
    faces: Query<&GearFace>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) {
    let Ok(g) = faces.get(face.entity) else {
        return;
    };
    let Some(ctx) = face_ctx(
        face.entity,
        &slots,
        stamina.as_deref(),
        roster.as_deref(),
        deploy.as_deref(),
        None,
    ) else {
        return;
    };
    build_gear_face(&mut commands, face.entity, &g.0, ctx.w, 0.0, ctx.selected);
}

pub(crate) fn on_effect_face_added(
    face: On<Add<EffectFace>>,
    faces: Query<&EffectFace>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) {
    let Ok(e) = faces.get(face.entity) else {
        return;
    };
    let Some(ctx) = face_ctx(
        face.entity,
        &slots,
        stamina.as_deref(),
        roster.as_deref(),
        deploy.as_deref(),
        None,
    ) else {
        return;
    };
    build_effect_face(&mut commands, face.entity, &e.0, ctx.w, 0.0, ctx.selected);
}

pub(crate) fn on_trick_face_added(
    face: On<Add<TrickFace>>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) {
    let Some(ctx) = face_ctx(
        face.entity,
        &slots,
        stamina.as_deref(),
        roster.as_deref(),
        deploy.as_deref(),
        None,
    ) else {
        return;
    };
    build_trick_face(&mut commands, face.entity, ctx.w, 0.0, ctx.selected);
}
