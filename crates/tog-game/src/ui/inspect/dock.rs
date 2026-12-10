//! 右侧装备栏。
//!
//! 与检查面板是**两块独立的 UI**：这一块显示“我手里有什么装备、穿在谁身上”，
//! 内容固定为装备池的顺序，不随悬停变化，所以只有钉住的英雄会改它的高亮。

use bevy::prelude::*;

use super::*;

use crate::data::GameData;
use crate::gear::GearPool;
use crate::hud::{INK, INK_HOT, text_style};

/// 装备槽浮层的根节点。只切 `Display`。
#[derive(Component)]
pub(crate) struct GearDockRoot;

/// 浮层标题（`装备 2/3`）。
#[derive(Component)]
pub(crate) struct GearDockTitle;

/// 装备槽浮层的位置：**左侧角色卡的右边**。
///
/// # 为什么从属性面板里搬出来
///
/// 它原先排在属性面板的标题与正文之间，用 `Visibility::Hidden` 隐藏空槽。
/// `Visibility` 只影响渲染，**不影响布局**——于是没穿装备的英雄，面板上
/// 标题与正文之间永远空着三行的位置。截图里那块空白有 48px 高，
/// 面板一打开就是"标题、一大片黑、正文"。
///
/// 换成 `Display::None` 也能修掉空白，但那是把一个操作入口藏在
/// "玩家不一定会打开的第二个面板"里：装备要卸、要拖给别的英雄，
/// 而玩家点开一尊神时看的是**左边那张角色卡**。所以槽位搬到它右边，
/// 就在视线落点上。
pub(crate) const DOCK_LEFT: f32 = 12.0 + PANEL_W + 12.0;

/// 装备槽浮层的顶边。与左侧角色卡对齐（`hud.rs` 的左侧列从 66 起）。
pub(crate) const DOCK_TOP: f32 = 66.0;

/// 浮层宽度。够写「破军 · 战士件」，再宽就压到棋盘中央的敌人身上了。
pub(crate) const DOCK_W: f32 = 132.0;

/// 装备槽浮层：钉住一尊英雄时，出现在**左侧角色卡的右边**。
///
/// # 三个槽**永远都在**，空格也画出来
///
/// 空槽用 `Pickable::IGNORE` 且文字压暗，但仍然占一行。藏掉空格的话，
/// "这尊还能不能再穿一件"就只能靠玩家记住 `per_god` 是多少——
/// 而那正是装备系统的第一道门槛。三行小字比一句教程便宜。
pub(crate) fn setup_gear_dock(mut commands: Commands, data: Res<GameData>) {
    // 槽数来自配置（`slots.per_god`，2026-12-04 起它是唯一的件数上限）。
    let rows = usize::from(data.config.equipment.slots.per_god);
    commands
        .spawn((
            GearDockRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(DOCK_LEFT),
                top: Val::Px(DOCK_TOP),
                width: Val::Px(DOCK_W),
                padding: UiRect::all(Val::Px(6.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.92)),
            BorderColor::all(INK_HOT),
            // 根节点不挡点击：它只比棋盘高一点点，挡了就变成"这几格点不动"。
            Pickable::IGNORE,
        ))
        .with_children(|dock| {
            dock.spawn((
                Text::new("装备 0/3"),
                text_style(10.5, INK_HOT),
                Pickable::IGNORE,
                GearDockTitle,
            ));
            // 启动时按配置建满，之后只改内容与 `Inspectable` 的 target。
            //
            // 不在 `refresh_panel` 里动态 spawn：那会在鼠标正悬停于某一行时
            // 销毁并重建它，指针事件落在已经消失的实体上——表现是"点了一下，
            // 面板闪一下又弹回去"，而代码里没有任何一处报错。
            for slot in 0..rows {
                let mut row = dock.spawn((
                    GearRow(slot),
                    Node {
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(Val::Px(5.0), Val::Px(2.0)),
                        border_radius: BorderRadius::all(Val::Px(3.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.10, 0.15, 0.22, 0.90)),
                    // 空槽不可拾取（由 `refresh_panel` 逐帧改）。
                    Pickable::IGNORE,
                ));
                attach(&mut row, Target::Gear { gear: 0, god: 0 });
                // 装备行自己的一套手势。挂在 `attach` 之后：
                // 双击的第二次点击会先被 `pin_click` 翻成"取消钉住"，
                // 随后 `gear_double_click` 把面板钉回这尊英雄——
                // 顺序反过来会让面板在拆卸后立刻收起。
                row.observe(crate::gear_ui::gear_drag_start)
                    .observe(crate::gear_ui::gear_drag_move)
                    .observe(crate::gear_ui::gear_drag_end)
                    .observe(crate::gear_ui::gear_double_click);
                row.with_children(|r| {
                    r.spawn((
                        Text::new(""),
                        text_style(10.0, INK),
                        Pickable::IGNORE,
                        GearRowText(slot),
                    ));
                });
            }
        });
}

/// 面板里的一行装备。`0` 是列表位置，不是 `GearPool` 下标——
/// 同一个位置在换一尊英雄后指向完全不同的装备。
///
/// 字段是 `pub(crate)`：输入模拟器要按位置挑"第几行"去点，
/// 而它不该知道面板的内部布局。
#[derive(Component)]
pub(crate) struct GearRow(pub(crate) usize);

/// 装备行的文字节点。与 [`GearRow`] 分开：文本在子实体上，
/// 父行负责点击区域与背景，两者职责不同。
#[derive(Component)]
pub(crate) struct GearRowText(pub(crate) usize);

/// 面板标题上的装备名。查不到时给一个能读的占位而不是空串——
/// 空标题会让面板看起来"没打开"，而那正好是"配置里少了这件"的症状。
pub(crate) fn gear_name(pool: &GearPool, index: usize) -> String {
    pool.name_at(index)
        .unwrap_or_else(|| format!("未知装备 #{index}"))
}

/// 装备行的文字：名字（含阶位）+ 它设计给哪个原型。
///
/// 适配原型必须写出来：穿错原型的装备不是不能用，但拿不到全额白值
///（`GearPool::equip` 返回 `Fit::OffProto`）。列表里不写，
/// 玩家只能靠"这件怎么感觉没加成"去猜。
pub(crate) fn gear_row_label(pool: &GearPool, index: usize) -> String {
    let Some(entry) = pool.entries().get(index) else {
        return format!("未知装备 #{index}");
    };
    let name = pool.name_at(index).unwrap_or_default();
    format!("{name}  · {}件", entry.cfg.target_proto.name())
}
