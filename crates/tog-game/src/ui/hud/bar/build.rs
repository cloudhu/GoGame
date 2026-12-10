//! 开局把六格建出来。**只跑一次**。
//!
//! 这里没有任何"值计算"：所有数字都在 `refresh` 里。建的时候写死一个占位符，
//! 是为了让首帧的空字符串不会把布局撑成零高——`Text` 从空到非空会触发一次
//! 重新布局，而那一次在启动时看得见。

use super::*;

/// 「开战」按钮。只用来给观察者挂事件，没有状态。
///
/// `pub(crate)` 是为了让 `input_sim` 能找到它并合成一次点击——
/// 否则"点开战能不能进战斗"只能靠人手验证，而那正是上一版漏掉的东西。
#[derive(Component)]
pub(crate) struct BattleButton;

pub(crate) fn setup_hud(mut commands: Commands, data: Res<crate::data::GameData>) {
    // ── 顶栏：左标题+状态，右整局 Roadmap ──
    //
    // # 为什么 Roadmap 放在顶栏**里面**，而不是顶栏下面再挂一条
    //
    // 相机是按"上边不出 HUD（y ≥ 76）"反解出来的，顶栏每高一像素就从棋盘
    // 吃掉一像素。做成顶栏右侧的第二栏，高度由左边的两行文字撑定（约 44px），
    // Roadmap 只是填满右边那块本来就空着的地方——**零成本**。
    // 真挂一条独立横条的话，`PANEL_TOP`、左侧两列、属性面板行数全都要跟着挪，
    // 而它们各自都有"再挪就压到别的东西"的边界。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                // 顶栏左右都钉住：宽度交给布局算，窗口多宽它就多宽。
                right: Val::Px(12.0),
                top: Val::Px(10.0),
                padding: UiRect::new(Val::Px(12.0), Val::Px(12.0), Val::Px(7.0), Val::Px(7.0)),
                flex_direction: FlexDirection::Row,
                // 两端对齐：左边标题贴左缘，Roadmap 贴右缘。
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: Val::Px(16.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(LINE),
            Pickable::IGNORE,
        ))
        .with_children(|bar| {
            bar.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..default()
            })
            .with_children(|c| {
                c.spawn((Text::new("水浒108"), text_style(14.0, INK), HudSlot::Status));
                c.spawn((Text::new(""), text_style(11.5, INK_DIM), HudSlot::Hint));
            });

            // ── Roadmap：三幕 × 五节点 ──
            //
            // 三幕十五站全部**启动时建满**，之后只改颜色与一句话。
            // 动态增删节点会在鼠标正好停在上面时销毁重建实体——症状是
            // "地图闪一下又弹回"，且没有任何报错（装备行那次已经踩过）。
            bar.spawn(Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd,
                row_gap: Val::Px(4.0),
                ..default()
            })
            .with_children(|c| {
                c.spawn((
                    Text::new(""),
                    text_style(10.0, INK_DIM),
                    Pickable::IGNORE,
                    RoadmapSummary,
                ));
                c.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(12.0),
                    ..default()
                })
                .with_children(|row| {
                    for act in &data.config.rooms.acts {
                        row.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(3.0),
                            ..default()
                        })
                        .with_children(|group| {
                            group.spawn((
                                Text::new(crate::route::act_name(act.act)),
                                text_style(9.0, INK_DIM),
                                Pickable::IGNORE,
                            ));
                            for slot in 1..=data.config.slots_of(act.act).max(1) {
                                group.spawn((
                                    Node {
                                        width: Val::Px(7.0),
                                        height: Val::Px(7.0),
                                        border: UiRect::all(Val::Px(1.0)),
                                        border_radius: BorderRadius::all(Val::Px(4.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::NONE),
                                    BorderColor::all(LINE),
                                    Pickable::IGNORE,
                                    RoadmapDot { act: act.act, slot },
                                ));
                            }
                        });
                    }
                });
            });
        });

    // ── 左侧：一列两块（选中详情 / 战报）──
    //
    // **两块必须在同一列里自然排下去，不能各自写死 `top`。**
    // 曾经的写法是详情 `top: 66`、战报 `top: 228`，而详情的高度由文字撑开：
    // 一尊 999 级的神能写到近 200px，底边压到 265——比战报的 228 还低。
    // 后 spawn 的战报于是**盖住了详情的最后一行**（面板底色 0.78 不透明，
    // 看起来就像"文字画到面板外面去了"）。
    //
    // 换成 flex 列之后，位置由内容决定，谁长谁短都不会互相压。
    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(12.0),
            top: Val::Px(66.0),
            width: Val::Px(236.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(8.0),
            ..default()
        })
        .with_children(|col| {
            col.spawn((
                Node {
                    padding: UiRect::all(Val::Px(12.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(LINE),
                Pickable::IGNORE,
            ))
            .with_children(|card| {
                card.spawn((Text::new("整备"), text_style(15.0, INK_HOT), HudSlot::Title));
                card.spawn((Text::new(""), text_style(12.5, INK), HudSlot::Card));
            });

            // 战报：`min_height` 让"还没有交战记录"时也是一块完整的板，
            // 否则开局它会缩成一条细线，看起来像没画完。
            col.spawn((
                Node {
                    min_height: Val::Px(72.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(LINE),
                Pickable::IGNORE,
            ))
            .with_children(|log| {
                log.spawn((Text::new("战报"), text_style(11.5, INK_DIM), HudSlot::Log));
            });
        });

    // ── 右侧：全队一览（参考图同侧，靠近棋盘右缘）──
    commands
        .spawn(panel_right(66.0, 236.0, 12.0))
        .with_children(|list| {
            list.spawn((Text::new("全队"), text_style(12.5, INK), HudSlot::Roster));
        });

    // ── 开战按钮：右下、商店按钮上方 ──
    //
    // 为什么需要一个按钮：整备阶段唯一"必须做"的动作就是开战，而它原来只绑了
    // 空格键。一个只有键盘入口的界面，第一次见到的人会以为"卡住了"——
    // 尤其开局是空棋盘，画面上本来就没有任何可以点的东西。
    //
    // 标签里写阵位数（`开战 · 2/3`）：起手空盘时，玩家需要一个数字告诉他
    // "还差几个人"，而这个数字比一句提示更早被看见。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(126.0),
                width: Val::Px(150.0),
                height: Val::Px(40.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.11, 0.09, 0.05, 0.92)),
            BorderColor::all(INK_HOT),
            // 不必挂 `Pickable`：没有该组件的 UI 节点默认就接收事件并阻挡下层。
            // 真正要显式挂的是**文字**上的 `Pickable::IGNORE`——不挂它，
            // 鼠标停在字上时命中的是文字而不是按钮本体。
            BattleButton,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new("开战"),
                text_style(17.0, INK_HOT),
                // 文字退出去：命中的应当是**按钮本体**。
                // 不退出的话指针下压着的是文字，点击靠冒泡照样能到按钮上，
                // 但"我停的是不是那个按钮"就无从核对——工具与人都需要一个确定的答案。
                Pickable::IGNORE,
                HudSlot::Battle,
            ));
        })
        .observe(click_battle);

    // ── 敌情：开战按钮正上方 ──
    //
    // 放在按钮上方而不是左侧面板：**做决定的那一刻**才需要这个数。
    // 左侧那块是"我有什么"，这里是"它有多强"；两者隔着一整个画面时，
    // 玩家得来回看，而看第二眼的时候还得记住第一眼的数字——
    // 那正是"布阵靠猜"的来源。
    //
    // 标签写"敌 / 我"而不是"敌方战力 / 我方战力"：这两个数只用来做比值，
    // 名字越长，越容易被当成两个独立的成绩去比较。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                // 让开属性面板：它右缘 12、宽 `PANEL_W`，再留 12 的间隔。
                //
                // 原来这里是 12（与属性面板同一列）。两块同时出现时——
                // 钉住一尊英雄就会——"相克 金×15%"直接叠在属性正文上，
                // 而这两个数恰好是布阵时要放在一起看的。
                right: Val::Px(crate::inspect::PANEL_W + 24.0),
                bottom: Val::Px(172.0),
                width: Val::Px(150.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new(""),
                text_style(11.0, INK_DIM),
                Pickable::IGNORE,
                HudSlot::Enemy,
            ));
        });

    commands.insert_resource(HudCache::default());
}
