//! 单位牌：浮在每个上阵单位头顶的名称、等级、血条、蓝条。
//!
//! # 为什么用 UI 节点，而不是 3D 里的 `Text2d`
//! 相机是 48° 俯视 + 50° 广角（`main.rs::setup_camera`）。把字放进世界空间，
//! 会同时吃到三件事：透视近大远小、斜视产生的梯形变形、以及格子缩放带来的字号漂移。
//! 前排的字比后排大一圈、边缘的字被拉成斜体——那不是"风格化"，是读不出来。
//! UI 节点钉在投影点上，字号恒定、条宽精确到像素。
//!
//! # 为什么每帧都投影，而不是挂在单位下面
//! UI 节点必须挂在 UI 树上（父节点也得是 UI），挂不到 3D 实体下面。
//! 所以位置每帧由 `world_to_viewport` 算一次。6 个单位的开销可以忽略，
//! 而"把世界坐标抄成 UI 坐标"这件事只此一处——多一个地方抄，就多一个地方会忘。
//!
//! # 蓝条是什么
//! 接的是 `Unit::atb`（行动条 0..100）：这个游戏里唯一一条"正在积累、
//! 满了就出手"的资源。技能系统落地后如果引入真正的法力，改的是
//! `BattleSession::player_bars` 的数据来源，本模块一行都不用动。

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy::window::PrimaryWindow;

use crate::board::{GodEntry, GodRoot, Roster};
use crate::hud::{INK, text_style};
use crate::state::BattleSession;

/// 牌宽（像素）。要放得下 `关胜 Lv138 ●●○`——比只写名字等级宽一档，
/// 窄了会把合成进度挤出牌外，而进度正是"还差几张觉醒"的唯一读数。
const PLATE_W: f32 = 88.0;

/// 血条 / 蓝条宽度。
const BAR_W: f32 = 68.0;

/// 血条高度。
const HP_H: f32 = 5.0;

/// 蓝条高度。比血条细一档：优先读的是血。
const ATB_H: f32 = 3.0;

/// 一块牌的总高：一行文本 + 间隙 + 血条 + 间隙 + 蓝条 + 头顶留白。
///
/// 写成一个常数而不是让布局自己撑：牌的 `top` 要按"底边对齐投影点"算，
/// 而布局高度只有排完版才知道。用常数把两者对齐，
/// 代价是改字号时这里要跟着改——但那是可控的一处，而"等布局算完再回头改位置"
/// 会晚一帧，表现为牌跟着单位移动时轻微抖动。
const PLATE_H: f32 = 34.0;

/// 血条色。**红=存活**，与棋盘上的敌我识别同一套直觉。
const HP_COLOR: Color = Color::srgb(0.86, 0.24, 0.22);

/// 蓝条色。行动条选青蓝而不是深蓝：压在深色棋盘上，深蓝几乎看不见。
const ATB_COLOR: Color = Color::srgb(0.32, 0.68, 0.98);

/// 觉醒后的名字色（白金）。与「未觉醒一律白字」拉开档次，
/// 玩家扫一眼棋盘就知道哪一尊是金身。
const AWAKE_INK: Color = Color::srgb(1.00, 0.93, 0.62);

/// 条槽底色。
///
/// 不能太暗：槽是"满值"的参照物，槽看不见，玩家就不知道血还剩多少——
/// 一条 60% 的红条写在纯黑背景上，读起来和一条 100% 的红条没有区别，
/// 因为读者无从判断"到底了没有"。第一版用了 0.02 的近黑色，
/// 放大截图里红条后面的槽完全融进棋盘。
const TRACK: Color = Color::srgba(0.13, 0.15, 0.21, 0.86);

/// 单位牌插件。
pub struct UnitPlatePlugin;

impl Plugin for UnitPlatePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup_layer)
            .add_systems(PostUpdate, sync_plates.after(TransformSystems::Propagate));
    }
}

/// 牌层的根。铺满屏幕，**完全不拦点击**——它压在棋盘上方，
/// 一旦可拾取，玩家点格子布阵会点在牌上。
///
/// 但**单块牌本体**是可拾取的（`spawn_plate` 里挂 `Pickable`）：
/// 它只有 88×34px、钉在单位头顶上方，不覆盖任何格子。
/// 点它是"查看这尊神的属性"，点下面的格子仍是布阵/撤下——
/// 两者落点不同，picking 的优先级因此不会把布阵吃掉。
#[derive(Component)]
struct PlateLayer;

/// 一块单位牌。
#[derive(Component)]
pub(crate) struct UnitPlate {
    /// 对应 `GodEntry::id`。
    id: u32,
    /// 已经写进 UI 的整行文本（名字 + 等级 + 合成进度）。变了才重写——
    /// 每帧重写会触发整段文本重排。
    ///
    /// 存整串而不是只存等级：觉醒与合成进度都会改这一行，
    /// 只比等级的话，叠到 2/3 与觉醒当天都不会刷新。
    shown_label: String,
    /// 已经写进 UI 的血量比。
    shown_hp: f32,
    /// 已经写进 UI 的行动条比。
    shown_atb: f32,
}

/// 血条填充节点。存 id 是为了把"哪个单位的条"这件事写进组件，
/// 而不是靠父子层级去猜——层级一改，猜法就错。
#[derive(Component)]
struct PlateHp(u32);

/// 蓝条填充节点。
#[derive(Component)]
struct PlateAtb(u32);

/// 名称 + 等级文本。
#[derive(Component)]
struct PlateLabel(u32);

fn setup_layer(mut commands: Commands) {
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
fn spawn_plate(commands: &mut Commands, layer: Entity, god_id: u32, label: &str) {
    let plate_e = commands
        .spawn((
            UnitPlate {
                id: god_id,
                shown_label: label.to_string(),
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
            // 单块牌可拾取：点它查看属性。层根与所有子节点仍 IGNORE，
            // 所以命中的永远是牌本体，不会是它肚子里的文字或血条。
            Pickable::default(),
            ChildOf(layer),
        ))
        .with_children(|plate| {
            plate.spawn((
                Text::new(label.to_string()),
                text_style(11.0, INK),
                PlateLabel(god_id),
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
                        PlateHp(god_id),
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
                        PlateAtb(god_id),
                        Pickable::IGNORE,
                    ));
                });
        })
        .id();
    let mut plate_cmd = commands.entity(plate_e);
    crate::inspect::attach(&mut plate_cmd, crate::inspect::Target::God(god_id));
}

/// 屏幕与图层：把世界坐标换算成屏幕坐标要用的三样。
#[derive(SystemParam)]
struct Screen<'w, 's> {
    /// 主相机。
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform)>,
    /// 窗口尺寸（视口大小）。
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    /// 牌层根节点，不存在时整段跳过。
    layer: Query<'w, 's, Entity, With<PlateLayer>>,
}

/// 牌面上的四个查询。
///
/// 两个填充查询的类型看着复杂，但那两个 `Without` 是**必需的**：
/// 它们都碰 `&mut Node`，只有互相声明"不含对方的标记"才能让 Bevy 静态证明不冲突。
/// 抽成 type alias 会把这个理由藏起来，而它是这段代码唯一容易写错的地方。
#[allow(clippy::type_complexity)]
#[derive(SystemParam)]
struct Plates<'w, 's> {
    /// 牌本体：实体、归属单位、定位、显隐。
    plates: Query<
        'w,
        's,
        (
            Entity,
            &'static mut UnitPlate,
            &'static mut Node,
            &'static mut Visibility,
        ),
    >,
    /// 牌上的文字（名字、等级、血条数字）。
    labels: Query<
        'w,
        's,
        (
            &'static PlateLabel,
            &'static mut Text,
            &'static mut TextColor,
        ),
    >,
    /// 血条填充。
    hp_fills: Query<
        'w,
        's,
        (&'static PlateHp, &'static mut Node),
        (Without<UnitPlate>, Without<PlateAtb>),
    >,
    /// 行动条填充。
    atb_fills: Query<
        'w,
        's,
        (&'static PlateAtb, &'static mut Node),
        (Without<UnitPlate>, Without<PlateHp>),
    >,
}

/// 每帧：增删牌、摆位置、写数值。
fn sync_plates(
    mut commands: Commands,
    roots: Query<(&GodRoot, &GlobalTransform)>,
    roster: Res<Roster>,
    session: Option<Res<BattleSession>>,
    screen: Screen,
    plated: Plates,
) {
    let Screen {
        cameras,
        windows,
        layer,
    } = screen;
    let Plates {
        mut plates,
        mut labels,
        mut hp_fills,
        mut atb_fills,
    } = plated;
    let (Ok(layer), Some((camera, cam_transform))) = (layer.single(), cameras.iter().next()) else {
        return;
    };
    let viewport = windows
        .iter()
        .next()
        .map(|w| w.size())
        .unwrap_or(Vec2::new(1280.0, 720.0));

    // 单位的头顶位置。用 `scale` 推高度而不是写死一个数：
    // 等级会放大模型（`apply_level_visuals` 最高 ×1.35），
    // 写死的话高级单位的牌会插进它自己的头里。
    let heads: Vec<(u32, Vec3)> = roots
        .iter()
        .filter_map(|(root, transform)| {
            roster.find(root.id)?;
            let lift = transform.scale().y * 1.45 + 0.12;
            Some((root.id, transform.translation() + Vec3::Y * lift))
        })
        .collect();

    // ① 已经不在棋盘上的单位 → 拆牌
    for (entity, plate, _, _) in &plates {
        if !heads.iter().any(|(id, _)| *id == plate.id) {
            commands.entity(entity).despawn();
        }
    }

    // ② 新单位 → 建牌
    for (id, _) in &heads {
        if plates.iter().any(|(_, plate, _, _)| plate.id == *id) {
            continue;
        }
        let label = roster
            .find(*id)
            .and_then(|slot| roster.gods.get(slot))
            .map(label_of)
            .unwrap_or_default();
        spawn_plate(&mut commands, layer, *id, &label);
    }

    // ③ 摆位置 + 写数值
    for (_, mut plate, mut node, mut visibility) in &mut plates {
        let Some((_, head)) = heads.iter().find(|(id, _)| *id == plate.id) else {
            continue;
        };
        let Ok(screen) = camera.world_to_viewport(cam_transform, *head) else {
            *visibility = Visibility::Hidden;
            continue;
        };
        // 视口外隐藏。不隐藏的话，单位走到屏幕边缘时牌会贴边挂着，
        // 看起来像"界面漏了一块"。
        if screen.x < 0.0 || screen.y < 0.0 || screen.x > viewport.x || screen.y > viewport.y {
            *visibility = Visibility::Hidden;
            continue;
        }
        *visibility = Visibility::Visible;
        node.left = Val::Px(screen.x - PLATE_W * 0.5);
        // 牌的底边留在头顶**上方** 8px：贴着投影点放的话，
        // 血条会正好插进模型的天灵盖里（放大截图里看得很清楚），
        // 而"牌压在头上"比"牌飘高一点"难看得多。
        node.top = Val::Px(screen.y - PLATE_H);

        // 文本变了才写（名字 / 等级 / 合成进度三者任一都会变）。
        let Some(god) = roster.find(plate.id).and_then(|slot| roster.gods.get(slot)) else {
            continue;
        };
        let want = label_of(god);
        if plate.shown_label != want {
            plate.shown_label = want.clone();
            for (label, mut t, mut color) in &mut labels {
                if label.0 == plate.id {
                    *t = Text::new(want.clone());
                    color.0 = if god.awake { AWAKE_INK } else { INK };
                }
            }
        }

        // 血量与行动条。整备阶段没有 `BattleSession`：血满、条空，
        // 那是"还没开打"的诚实状态——把蓝条画满会让玩家以为技能已就绪。
        let (hp, atb) = session
            .as_ref()
            .and_then(|s| roster.find(plate.id).and_then(|slot| s.player_bars(slot)))
            .unwrap_or((1.0, 0.0));

        if !nearly(plate.shown_hp, hp) {
            plate.shown_hp = hp;
            for (fill, mut n) in &mut hp_fills {
                if fill.0 == plate.id {
                    n.width = Val::Percent(hp * 100.0);
                }
            }
        }
        if !nearly(plate.shown_atb, atb) {
            plate.shown_atb = atb;
            for (fill, mut n) in &mut atb_fills {
                if fill.0 == plate.id {
                    n.width = Val::Percent(atb * 100.0);
                }
            }
        }
    }
}

/// 一块牌上那一行字：`关胜 Lv138 ●●○`，觉醒后变成 `关胜 Lv138 ★`。
///
/// # 为什么进度用符号而不是第三条填充条
/// 牌上已经有血条与行动条两条，再加一条就三条并排——在 34px 高、88px 宽的牌上，
/// 三条填充互相稀释，谁都读不准。而且合成进度是**离散的三步**，
/// 填充条是给连续量用的；三个圆点把"还差几次"直接写成了可数的形状。
fn label_of(god: &GodEntry) -> String {
    if god.awake {
        return format!("{} Lv{} ★", god.name, god.level);
    }
    let done = god.merges.min(3);
    let pips: String = (0..3).map(|i| if i < done { '●' } else { '○' }).collect();
    format!("{} Lv{} {}", god.name, god.level, pips)
}

/// 浮点比较：变化小于半个像素就不重写。
///
/// 不这样就每帧都在写 `Node.width`——那会把 UI 布局标记整棵树为脏，
/// 6 块牌 × 每帧一次，白白让 UI 每帧重排。
fn nearly(a: f32, b: f32) -> bool {
    // NaN 表示"还没写过"，永远要走一次写入。
    if a.is_nan() {
        return false;
    }
    (a - b).abs() < 0.005
}
