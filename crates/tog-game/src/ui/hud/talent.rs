//! talent —— 天赋三选一：面板、键选、自动选。
//!
//! 它是**模态**的：挂着的时候商店、热键、选人都要让位，否则玩家会点数
//! 一块被半透明面板盖住的卡，然后得到一句"你买的不是这个"。

use super::*;
/// 天赋三选一的面板根节点（全屏居中容器）。
///
/// 用"常驻 + 切 `Display`"而不是"每次升级 spawn 一次"：
/// `Text` 一 spawn 就要重排版整段，而升级是密集发生的（一波可能连升两级）。
/// 常驻节点只改字符串，省掉实体增删的那一帧抖动——截图里最难看的就是那帧。
#[derive(Component)]
pub(crate) struct TalentRoot;

/// 面板里的正文（标题 + 已拿列表）。
#[derive(Component)]
pub(crate) struct TalentBody;

/// 三选一里的一行（可悬停查详情）。
#[derive(Component)]
pub(crate) struct TalentRow(usize);

/// 天赋行的文字。文字 `Pickable::IGNORE`，命中的是行本体。
#[derive(Component)]
pub(crate) struct TalentRowText(usize);

pub(crate) fn setup_talent_panel(mut commands: Commands) {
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
            // 根节点不挡点击：面板本身挡（见子节点）。
            // 根节点铺满全屏，若它可拾取，玩家点棋盘边缘都会被它吃掉，
            // 而症状是"某些格子点不动"——极难归因。
            Pickable::IGNORE,
            TalentRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(540.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(6.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    ..default()
                },
                BackgroundColor(MODAL),
                BorderColor::all(INK_HOT),
            ))
            .with_children(|panel| {
                // 标题 + 三张可悬停的天赋行。三行各自是实体：
                // 检查面板要回答"我悬停的是哪一张天赋"，整块 Text 做不到——
                // 它只有一个实体，三行共用一个身份。
                panel.spawn((Text::new(""), text_style(13.0, INK), TalentBody));
                for i in 0..3 {
                    panel
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::all(Val::Px(3.0)),
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.10, 0.12, 0.18, 0.75)),
                            // 天赋面板里的行可拾取：悬停要看详情。
                            // 面板本身 Full-Screen 遮挡由中间那块 panel 承担，
                            // 这里只占三行，不会吃掉棋盘。
                            TalentRow(i),
                            crate::inspect::Inspectable(crate::inspect::Target::Talent(i)),
                        ))
                        .observe(crate::inspect::hover_in)
                        .observe(crate::inspect::hover_out)
                        .observe(crate::inspect::pin_click)
                        .with_children(|r| {
                            r.spawn((
                                Text::new(""),
                                text_style(12.0, INK),
                                Pickable::IGNORE,
                                TalentRowText(i),
                            ));
                        });
                }
            });
        });
}

/// 三选一挂起时收起商店与天赋册。
///
/// # 为什么必须互斥，而不是把面板挪开
///
/// 三选一面板在屏幕正中（540 宽）、商店在屏幕上方（`top: 9%`）、天赋册
/// 在正中（560 宽）——三块抢的是同一片区域。把其中一块往下挪，它仍然
/// 会与另一块相交，而"哪块在上面"取决于 spawn 顺序，那是玩家读不出来、
/// 我们也说不清的一件事。
///
/// 规则简单到可以一句话说完：**同一时刻只开一块**。
pub(crate) fn close_panels_for_talent(
    pilot: Res<crate::pilot::Pilot>,
    mut shop: ResMut<crate::cards::Shop>,
    mut book: Query<&mut Node, With<crate::cards::PilotBookRoot>>,
) {
    if !pilot.has_pending_talent() {
        return;
    }
    if shop.is_open() {
        shop.close();
        println!("▶ 商店：收起（天赋三选一挂起）");
    }
    for mut node in &mut book {
        if node.display != Display::None {
            node.display = Display::None;
            println!("▶ 天赋册：收起（天赋三选一挂起）");
        }
    }
}

/// 有待选天赋就显示面板，选完就收起。
#[allow(clippy::type_complexity)]
pub(crate) fn refresh_talent_panel(
    pilot: Res<crate::pilot::Pilot>,
    data: Res<GameData>,
    mut root: Query<&mut Node, With<TalentRoot>>,
    mut body: Query<&mut Text, (With<TalentBody>, Without<TalentRowText>)>,
    mut rows: Query<(&TalentRow, &mut Node), (Without<TalentRowText>, Without<TalentRoot>)>,
    mut labels: Query<(&TalentRowText, &mut Text), (Without<TalentBody>, Without<TalentRoot>)>,
) {
    let want = if pilot.has_pending_talent() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut root {
        if node.display != want {
            node.display = want;
        }
    }
    let Some(offer) = pilot.pending_talent() else {
        return;
    };

    let mut text = format!(
        "【升级 · Lv{} · {}档】按 1 / 2 / 3 选一张 · 悬停看详情",
        offer.level,
        offer.tier.name()
    );

    // 三张卡各自的文字写进独立行节点；检查面板靠 TalentRow(i) 认身份。
    for (row, mut node) in &mut rows {
        let Some(id) = offer.ids.get(row.0) else {
            node.display = Display::None;
            continue;
        };
        node.display = Display::Flex;
        let Some(t) = data.config.pilot.talents.items.iter().find(|t| &t.id == id) else {
            continue;
        };
        // `Pending` 必须当场标出来。这张牌**留在池子里**是刻意的
        // （金档只有 2 条已实装、彩档只有「赊账」一条，滤掉会让 Lv4 只剩两行、Lv6 只剩一张），
        // 但它这一局什么都不会做——不写清楚，玩家会以为自己选了个强的。
        let mark = if t.status == tog_config::pilot::TalentStatus::Live {
            ""
        } else {
            "（未实装）"
        };
        let label = format!("{}　{}{}　— {}", row.0 + 1, t.name, mark, t.desc);
        for (slot, mut label_text) in &mut labels {
            if slot.0 == row.0 && label_text.0 != label {
                label_text.0 = label.clone();
            }
        }
    }

    if !pilot.taken.is_empty() {
        let names: Vec<&str> = pilot
            .taken
            .iter()
            .filter_map(|id| {
                data.config
                    .pilot
                    .talents
                    .items
                    .iter()
                    .find(|t| &t.id == id)
                    .map(|t| t.name.as_str())
            })
            .collect();
        text.push_str(&format!("\n已拿：{}", names.join("、")));
    }

    for mut t in &mut body {
        // 内容没变就不写：重写会触发整段文本重排，而本系统每帧都在跑。
        if t.0 != text {
            t.0 = text.clone();
        }
    }
}

/// 数字键 1/2/3 选取。
///
/// 为什么是键盘而不是三个按钮：这一版没有按钮的 hover/press 视觉，
/// 一个"看起来能点但没有反馈"的方块比一行"按 1/2/3"更让人犹豫。
/// 等有按钮样式时再把这三个按键映射到点击上即可，规则不用改。
pub(crate) fn pick_talent_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut pilot: ResMut<crate::pilot::Pilot>,
    data: Res<GameData>,
    mut toast: ResMut<crate::cards::Toast>,
    mut stamina: ResMut<crate::cards::Stamina>,
    mut session: ResMut<crate::run::Session>,
) {
    if !pilot.has_pending_talent() {
        return;
    }
    let pressed = keys.get_just_pressed().find_map(|k| match k {
        KeyCode::Digit1 | KeyCode::Numpad1 => Some(0),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some(1),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some(2),
        _ => None,
    });
    // 无人值守模式自动选第一张。
    //
    // 不这样做，`TOG_AUTOPLAY` / `TOG_SIM_INPUT` 会**卡死在这里**：
    // 它们在整备页自动开战，而开战被三选一锁住，于是窗口停在面板上一动不动，
    // 看起来像"游戏挂了"。这条只影响自动化开关，正常玩仍然要按键。
    let idx = match pressed {
        Some(i) => i,
        None if auto_talent() => 0,
        None => return,
    };
    let Some((cfg, tier)) = pilot.pick_talent(idx, &data.config) else {
        return;
    };
    // 即时效果（赊账这类）：在**选牌这一帧**结算一次。
    //
    // 它不走 `TalentBonus`——那本账记的是"本局持续修正"，消费点是每帧
    // 或每次结算。把它混进去，任何一个按帧读账的地方都会变成每帧 +20 体力。
    // 这里也必须是唯一入口：如果只在界面里加、不在规则层留函数，
    // 测试就只能靠点键盘，而那种测试没人会写。
    let instant = crate::pilot::apply_instant(cfg.effect, &mut stamina, &mut session.run);
    // 实装与否是卡面上的一个字段，不是两份真值：`live` 只在这里读一次。
    if cfg.status == tog_config::pilot::TalentStatus::Live {
        toast.show(match instant.as_deref() {
            Some(line) => format!("天赋 · {}：{line}", cfg.name),
            None => format!("天赋 · {}（{}档）：{}", cfg.name, tier.name(), cfg.desc),
        });
    } else {
        toast.warn(format!(
            "{}：{}档天赋还没实装，本局不生效",
            cfg.name,
            tier.name()
        ));
    }
    println!(
        "天赋：拿到「{}」（{}档·{}）{}· 已拿 {} 张",
        cfg.name,
        tier.name(),
        cfg.id,
        instant.map_or(String::new(), |s| format!("· {s}")),
        pilot.taken.len()
    );
}

/// 无人值守模式：自动选天赋。
///
/// 判据在 `flags.rs` 里，因为它一次读三个环境变量，而本函数挂在每帧都会跑的
/// 系统上（有待选时每帧调一次）。
pub(crate) fn auto_talent() -> bool {
    crate::flags::get().auto_talent
}
