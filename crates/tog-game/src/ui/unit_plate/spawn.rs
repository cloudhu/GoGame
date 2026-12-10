//! 一块牌子怎么建出来。
//!
//! 三根条各自是独立实体（血条要在轨道里按百分比收），所以一块牌子是
//! “一层 + 一个背景 + 三根子条”的树。建的时候写满初始值，
//! 之后 `sync` 只改变化的部分。

use bevy::prelude::*;

use super::*;

use crate::hud::text_style;

pub(crate) fn setup_layer(mut commands: Commands) {
    commands.spawn((
        PlateLayer,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        Pickable::IGNORE,
    ));
}

/// 建一块牌：一行文本 + 两条条。
pub(crate) fn spawn_plate(commands: &mut Commands, layer: Entity, key: PlateKey, face: &PlateFace) {
    let plate_e = commands
        .spawn((
            UnitPlate {
                key,
                shown_label: face.text.clone(),
                shown_hp: f32::NAN,
                shown_atb: f32::NAN,
            },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(-999.0),
                top: Val::Px(-999.0),
                width: Val::Px(PLATE_W),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(2.0),
                ..default()
            },
            // 单块牌接收点击（没有 `Pickable` 的 UI 节点默认就参与拾取）。
            // 层根与所有子节点仍是 `Pickable::IGNORE`，所以命中的永远是牌本体，
            // 不会是它肚子里的文字或血条。
            ChildOf(layer),
        ))
        .with_children(|plate| {
            plate.spawn((
                Text::new(face.text.clone()),
                text_style(11.0, face.color),
                PlateLabel(key),
                Pickable::IGNORE,
            ));

            // 血条：槽 + 填充。填充宽度按比例，槽宽固定——
            // 这样"血少了"表现为条变短，而不是整块牌子变窄。
            plate
                .spawn((
                    Node {
                        width: Val::Px(BAR_W),
                        height: Val::Px(HP_H),
                        border_radius: BorderRadius::all(Val::Px(1.5)),
                        ..default()
                    },
                    BackgroundColor(TRACK),
                    Pickable::IGNORE,
                ))
                .with_children(|track| {
                    track.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            border_radius: BorderRadius::all(Val::Px(1.5)),
                            ..default()
                        },
                        BackgroundColor(HP_COLOR),
                        PlateHp(key),
                        Pickable::IGNORE,
                    ));
                });

            plate
                .spawn((
                    Node {
                        width: Val::Px(BAR_W),
                        height: Val::Px(ATB_H),
                        border_radius: BorderRadius::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(TRACK),
                    Pickable::IGNORE,
                ))
                .with_children(|track| {
                    track.spawn((
                        Node {
                            width: Val::Px(0.0),
                            height: Val::Percent(100.0),
                            border_radius: BorderRadius::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(ATB_COLOR),
                        PlateAtb(key),
                        Pickable::IGNORE,
                    ));
                });
        })
        .id();
    // 点牌查属性：两边走同一个 `Target`，只是敌我各自的编号空间。
    let target = match key.side {
        PlateSide::Player => crate::inspect::Target::God(key.id),
        PlateSide::Enemy => crate::inspect::Target::Enemy(key.id),
    };
    crate::inspect::attach(&mut commands.entity(plate_e), target);
}
