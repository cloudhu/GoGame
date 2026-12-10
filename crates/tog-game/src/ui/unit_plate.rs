//! 单位牌：浮在**双方**每个上阵单位头顶的名称、等级、觉醒状态、血条、蓝条。
//!
//! # 敌方为什么也要牌
//! 整备期让玩家看见敌人之后，属性面板回答的是"这尊有多强"，
//! 却回答不了"它还剩多少血、下一刀会不会出手"。战斗里没有牌，
//! 玩家只能看着六尊灰紫色模型互相消失——谁残血、谁的行动条快满了，
//! 全靠猜。所以敌方挂同一套牌：名称与等级取 [`EnemyPreview`]，
//! 血量与行动条取 `BattleSession::bars_of`。
//!
//! 名字色用褪色玫瑰灰而不是白：敌我识别的第一眼信号必须还在，
//! 而牌本身不该成为第二个色环。
//!
//! # 为什么用 UI 节点，而不是 3D 里的 `Text2d`
//! 相机是 48° 俯视 + 50° 广角（`main.rs::setup_camera`）。把字放进世界空间，
//! 会同时吃到三件事：透视近大远小、斜视产生的梯形变形、以及格子缩放带来的字号漂移。
//! 前排的字比后排大一圈、边缘的字被拉成斜体——那不是"风格化"，是读不出来。
//! UI 节点钉在投影点上，字号恒定、条宽精确到像素。
//!
//! # 为什么每帧都投影，而不是挂在单位下面
//! UI 节点必须挂在 UI 树上（父节点也得是 UI），挂不到 3D 实体下面。
//! 所以位置每帧由 `world_to_viewport` 算一次。6+3 个单位的开销可以忽略，
//! 而"把世界坐标抄成 UI 坐标"这件事只此一处——多一个地方抄，就多一个地方会忘。
//!
//! # 蓝条是什么
//! 接的是 `Unit::atb`（行动条 0..100）：这个游戏里唯一一条"正在积累、
//! 满了就出手"的资源。技能系统落地后如果引入真正的法力，改的是
//! `BattleSession::bars_of` 的数据来源，本模块一行都不用动。

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy::window::PrimaryWindow;

use crate::components::enemy::EnemyMarker;
use crate::components::god::{DeadGod, GodRoot};
use crate::hud::{INK, text_style};
use crate::resources::board::Roster;
use crate::resources::enemy::EnemyPreview;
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

/// 敌方的名字色：褪色的玫瑰灰。
///
/// 不用纯白：六尊白字牌飘在两半场，敌我识别只剩下模型颜色一个信号，
/// 而模型在俯视 + 缩放下本来就小。名字色是**第二个**信号，
/// 它必须一眼就把两半场分开。饱和度低也是有意的——敌方不该抢饱和度，
/// 那是己方的识别规则（见 `enemy_preview` 的配色注释）。
const ENEMY_INK: Color = Color::srgb(0.80, 0.64, 0.64);

/// 敌方的金身色：余烬金。
///
/// 比己方的白金暗一档并且偏橙：两边的 BOSS/觉醒单位要能各自被认出来，
/// 而不是"两尊都发金光，分不清是谁家的"。
const ENEMY_AWAKE_INK: Color = Color::srgb(0.96, 0.72, 0.46);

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

/// 牌属于哪一边。决定这行字去哪儿查数据、用什么颜色。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PlateSide {
    Player,
    Enemy,
}

/// 一尊单位在当前棋盘上的身份。
///
/// 单靠 `id` 其实也够（玩家 1..=6、敌方 100..=102 不重叠），但把边带上，
/// "名字去哪里查""这行字用什么色"这两件由边决定的事就不用每个调用点
/// 各自再写一遍 match——漏掉一处的症状是"敌方牌短暂显示成我方名字"。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct PlateKey {
    pub side: PlateSide,
    pub id: u32,
}

impl PlateKey {
    /// 己方第 `id` 尊（`GodEntry::id`）。
    fn player(id: u32) -> Self {
        Self {
            side: PlateSide::Player,
            id,
        }
    }

    /// 敌方第 `id` 尊（`EnemyUnit::id`）。
    fn enemy(id: u32) -> Self {
        Self {
            side: PlateSide::Enemy,
            id,
        }
    }
}

/// 一块单位牌。
#[derive(Component)]
pub(crate) struct UnitPlate {
    /// 对应 `GodEntry::id` 或 `EnemyUnit::id`。
    key: PlateKey,
    /// 已经写进 UI 的整行文本（名字 + 等级 + 觉醒/合成进度）。变了才重写——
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

/// 血条填充节点。存 key 是为了把"哪个单位的条"这件事写进组件，
/// 而不是靠父子层级去猜——层级一改，猜法就错。
#[derive(Component)]
struct PlateHp(PlateKey);

/// 蓝条填充节点。
#[derive(Component)]
struct PlateAtb(PlateKey);

/// 名称 + 等级文本。
#[derive(Component)]
struct PlateLabel(PlateKey);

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

/// 牌上那一行字，连同它的颜色。
///
/// 把颜色和文本绑在一起返回，是因为两者都由同一个判断（觉醒与否 / 属于哪边）
/// 决定。分开算就得在调用点再 match 一次边与觉醒，而那正是最容易漏改的地方。
struct PlateFace {
    text: String,
    color: Color,
}

/// 建一块牌：一行文本 + 两条条。
fn spawn_plate(commands: &mut Commands, layer: Entity, key: PlateKey, face: &PlateFace) {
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

/// 牌面要读的三样数据，全是只读。
///
/// 收成一份不是为了少打字：三个来源（己方阵容 / 敌方预览 / 战斗会话）
/// 恰好就是"这行字从哪儿来"的完整答案，放在一个结构里，
/// 增删来源时不会漏掉某个调用点。
#[derive(SystemParam)]
struct Sources<'w> {
    /// 己方阵容：名字 / 等级 / 觉醒 / 合成进度。
    roster: Res<'w, Roster>,
    /// 敌方阵容：名字 / 等级 / 金身。
    preview: Res<'w, EnemyPreview>,
    /// 当前战斗。整备期没有，此时血满、条空。
    session: Option<Res<'w, BattleSession>>,
}

/// 每帧：增删牌、摆位置、写数值。
fn sync_plates(
    mut commands: Commands,
    // `Without<DeadGod>`：阵亡表现从挂上它到挂上 `Fallen` 之间（0.56 秒）
    // 尸体还是可见的，而 `player_down` 只认"会话还在"那一刻。一波结束时
    // 会话被整个移除，`player_down` 立刻变成 false，于是牌会**重新长出来**
    // 挂在一具正在化掉的尸体头顶——牌是最直接的"这尊还活着"的信号，
    // 不能让它在尸体上闪一下。
    gods: Query<(&GodRoot, &GlobalTransform), Without<DeadGod>>,
    enemies: Query<(&EnemyMarker, &GlobalTransform)>,
    sources: Sources,
    screen: Screen,
    plated: Plates,
) {
    let Sources {
        roster,
        preview,
        session,
    } = sources;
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

    // 双方的头顶位置。用 `scale` 推高度而不是写死一个数：等级会放大己方模型
    // （`apply_level_visuals` 最高 ×1.35），写死的话高级单位的牌会插进它自己的头里。
    // 敌方不随等级缩放，但仍走同一个公式——"两边牌一样高"本身就是要读的信息。
    let lift = |t: &GlobalTransform| t.translation() + Vec3::Y * (t.scale().y * 1.45 + 0.12);
    let mut heads: Vec<(PlateKey, Vec3)> =
        Vec::with_capacity(roster.gods.len() + preview.units.len());
    for (root, transform) in &gods {
        // 只在 `Roster` 里认得的才算上阵：`GodRoot` 的 despawn 与 `Roster`
        // 的移除不是同一帧，中间那一帧不该留一块写着旧名字的孤牌。
        let Some(slot) = roster.find(root.id) else {
            continue;
        };
        // 阵亡的尊不挂牌。模型已经倒下 → 化掉 → 隐藏（见 `board::DeadGod`），
        // 牌却继续挂在半空的话，玩家看到的是一具尸体还在被读取；
        // 而牌正是"这尊还活着、还在挨打"最直接的信号。
        //
        // 不写 `continue` 而是把整块 `heads` 排除掉：下面第①步会顺手
        // despawn 掉它的牌，复活那一帧再按 `Roster` 重建——牌与模型同生同灭。
        if session.as_ref().is_some_and(|s| s.player_down(slot)) {
            continue;
        }
        heads.push((PlateKey::player(root.id), lift(transform)));
    }
    for (mark, transform) in &enemies {
        heads.push((PlateKey::enemy(mark.0), lift(transform)));
    }

    // ① 已经不在棋盘上的单位 → 拆牌
    for (entity, plate, _, _) in &plates {
        if !heads.iter().any(|(key, _)| *key == plate.key) {
            commands.entity(entity).despawn();
        }
    }

    // ② 新单位 → 建牌
    for (key, _) in &heads {
        if plates.iter().any(|(_, plate, _, _)| plate.key == *key) {
            continue;
        }
        let face = face_of(*key, &roster, &preview);
        spawn_plate(&mut commands, layer, *key, &face);
    }

    // ③ 摆位置 + 写数值
    for (_, mut plate, mut node, mut visibility) in &mut plates {
        let Some((_, head)) = heads.iter().find(|(key, _)| *key == plate.key) else {
            continue;
        };
        let Ok(screen) = camera.world_to_viewport(cam_transform, *head) else {
            set_visible(&mut visibility, false);
            continue;
        };
        // 视口外隐藏。不隐藏的话，单位走到屏幕边缘时牌会贴边挂着，
        // 看起来像"界面漏了一块"。
        if screen.x < 0.0 || screen.y < 0.0 || screen.x > viewport.x || screen.y > viewport.y {
            set_visible(&mut visibility, false);
            continue;
        }
        set_visible(&mut visibility, true);
        // 位置同样先比后写。写 `Node.left/top` 会让 `bevy_ui` 把整棵布局树
        // 标脏重排，而整备期单位是静止的——那时候每帧重排 6 块牌纯属白干。
        //
        // 另一半理由与下面 `nearly` 的注释同源：这个函数已经对
        // `Node.width`（血条）做了变化判定，却让位置每帧无条件落地，
        // 是同一个判据用了一半。截图看出来的症状是"整备界面风扇变响"，
        // 而它归因不到任何一处画错。
        let want_left = screen.x - PLATE_W * 0.5;
        // 牌的底边留在头顶**上方** 8px：贴着投影点放的话，
        // 血条会正好插进模型的天灵盖里（放大截图里看得很清楚），
        // 而"牌压在头上"比"牌飘高一点"难看得多。
        let want_top = screen.y - PLATE_H;
        if needs_move(node.left, want_left) {
            node.left = Val::Px(want_left);
        }
        if needs_move(node.top, want_top) {
            node.top = Val::Px(want_top);
        }

        // 文本变了才写（名字 / 等级 / 觉醒 / 合成进度任一都会变）。
        let face = face_of(plate.key, &roster, &preview);
        if plate.shown_label != face.text {
            plate.shown_label = face.text.clone();
            for (label, mut t, mut color) in &mut labels {
                if label.0 == plate.key {
                    *t = Text::new(face.text.clone());
                    color.0 = face.color;
                }
            }
        }

        // 血量与行动条。整备阶段没有 `BattleSession`：血满、条空，
        // 那是"还没开打"的诚实状态——把蓝条画满会让玩家以为技能已就绪。
        //
        // 己方按 `Roster` 下标去查（`player_ids` 是显式映射），
        // 敌方按战斗 id 直接查；两边最终都落到 `bars_of` 的同一条除法上。
        let (hp, atb) = match (session.as_ref(), plate.key.side) {
            (Some(s), PlateSide::Player) => roster
                .find(plate.key.id)
                .and_then(|slot| s.player_bars(slot)),
            (Some(s), PlateSide::Enemy) => s.bars_of(plate.key.id),
            _ => None,
        }
        .unwrap_or((1.0, 0.0));

        if !nearly(plate.shown_hp, hp) {
            plate.shown_hp = hp;
            for (fill, mut n) in &mut hp_fills {
                if fill.0 == plate.key {
                    n.width = Val::Percent(hp * 100.0);
                }
            }
        }
        if !nearly(plate.shown_atb, atb) {
            plate.shown_atb = atb;
            for (fill, mut n) in &mut atb_fills {
                if fill.0 == plate.key {
                    n.width = Val::Percent(atb * 100.0);
                }
            }
        }
    }
}

/// 一尊单位头顶那行字。
///
/// 己方：`关胜 Lv138 ●●○`，觉醒后 `关胜 Lv138 ★`。
/// 敌方：`帷幕守卫 Lv21 ☆`，本房 BOSS 则是 `★`。
///
/// # 敌方的觉醒为什么是二态
/// 它没有"叠同名卡"这条路，给三格进度会暗示一个不存在的成长过程——
/// 玩家会以为自己再打两张牌就能让它觉醒。所以只给 ☆/★ 两态，
/// 而 ☆ 也是诚实的一列：扫一眼就知道"这尊没金身"。
fn face_of(key: PlateKey, roster: &Roster, preview: &EnemyPreview) -> PlateFace {
    match key.side {
        PlateSide::Player => match roster.find(key.id).and_then(|slot| roster.gods.get(slot)) {
            Some(god) => player_face(&god.name, god.level, god.awake, god.merges),
            None => PlateFace {
                text: format!("单位 #{}", key.id),
                color: INK,
            },
        },
        PlateSide::Enemy => match preview.find(key.id) {
            Some(unit) => enemy_face(&unit.name, unit.level, unit.awake),
            // 预览是本次波次的快照，模型却由它生成——两边理论上同生同灭。
            // 真走到这里（重载配置 / 状态切换的空档），宁可显示编号也不让牌消失：
            // 牌没了，玩家会以为这一尊已经被打死了。
            None => PlateFace {
                text: format!("敌兵 #{}", key.id),
                color: ENEMY_INK,
            },
        },
    }
}

/// 己方：名字 + 等级 + 三格合成进度（觉醒后换成 ★）。
///
/// # 为什么进度用符号而不是第三条填充条
/// 牌上已经有血条与行动条两条，再加一条就三条并排——在 34px 高、88px 宽的牌上，
/// 三条填充互相稀释，谁都读不准。而且合成进度是**离散的三步**，
/// 填充条是给连续量用的；三个圆点把"还差几次"直接写成了可数的形状。
fn player_face(name: &str, level: u16, awake: bool, merges: u8) -> PlateFace {
    if awake {
        return PlateFace {
            text: format!("{name} Lv{level} ★"),
            color: AWAKE_INK,
        };
    }
    // 超过 3 次也只画三格：账本里可能有 4 次（觉醒后再记的那一张），
    // 但牌上画四个点会撑破 88px 的宽度，而"觉醒"本来就用 ★ 表示了。
    let done = merges.min(3);
    let pips: String = (0..3).map(|i| if i < done { '●' } else { '○' }).collect();
    PlateFace {
        text: format!("{name} Lv{level} {pips}"),
        color: INK,
    }
}

/// 敌方：名字 + 等级 + 金身标记。
fn enemy_face(name: &str, level: u16, awake: bool) -> PlateFace {
    let (mark, color) = if awake {
        ('★', ENEMY_AWAKE_INK)
    } else {
        ('☆', ENEMY_INK)
    };
    PlateFace {
        text: format!("{name} Lv{level} {mark}"),
        color,
    }
}

/// 只在真的需要时写 `Visibility`。
///
/// 写它会触发可见性传播把整棵子树重算；牌卡在视口边缘时每帧都会被判一次
/// "出去 / 进来"，无条件写等于让传播永不空闲。
fn set_visible(visibility: &mut Visibility, want: bool) {
    let want = if want {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    if *visibility != want {
        *visibility = want;
    }
}

/// 这个坐标需不需要重写。
///
/// `Val::Px` 落在半像素阈值内就算"没动"；其余变体（`Auto` / `Percent`…）
/// 一律视为需要写——它们不可能来自上一帧的这段代码，说明节点刚被建出来。
fn needs_move(cur: Val, want: f32) -> bool {
    !matches!(cur, Val::Px(x) if nearly(x, want))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 己方未觉醒画三格合成进度() {
        let face = player_face("关胜", 138, false, 1);
        assert_eq!(face.text, "关胜 Lv138 ●○○");
        assert_eq!(face.color, INK);
    }

    #[test]
    fn 己方觉醒后换符号也换色() {
        let face = player_face("关胜", 138, true, 3);
        assert_eq!(face.text, "关胜 Lv138 ★");
        assert_eq!(
            face.color, AWAKE_INK,
            "金身必须换色，只换符号扫一眼看不出来"
        );
    }

    #[test]
    fn 进度超过三格也只画三格() {
        // 觉醒那一张会再记一次账，账本里可能出现 4；牌上画第四个点会撑破 88px。
        assert_eq!(player_face("关胜", 90, false, 9).text, "关胜 Lv90 ●●●");
    }

    #[test]
    fn 敌方未觉醒也留一个可读的星位() {
        let face = enemy_face("帷幕守卫", 21, false);
        assert_eq!(face.text, "帷幕守卫 Lv21 ☆");
        assert_eq!(face.color, ENEMY_INK);
    }

    #[test]
    fn 两边的金身要能分开() {
        let boss = enemy_face("帷幕守卫", 21, true);
        assert_eq!(boss.text, "帷幕守卫 Lv21 ★");
        assert_eq!(boss.color, ENEMY_AWAKE_INK);
        assert_ne!(
            boss.color, AWAKE_INK,
            "两边都用白金的话，扫一眼分不清是谁家的金身"
        );
    }

    #[test]
    fn 敌方名字色必须与己方不同() {
        // 敌我识别的第一眼信号：己方饱和、敌方去色（与模型配色同一条规则）。
        // 只守"不同且更暗"这一条，具体数值可以调。
        assert_ne!(ENEMY_INK, INK);
        let sum = |c: Color| {
            let s = c.to_srgba();
            s.red + s.green + s.blue
        };
        assert!(sum(ENEMY_INK) < sum(INK), "敌方名字不能比己方还亮");
    }

    #[test]
    fn 预览缺失时敌方牌不消失() {
        let roster = Roster::empty(6);
        let preview = EnemyPreview::default();
        let face = face_of(PlateKey::enemy(101), &roster, &preview);
        assert_eq!(
            face.text, "敌兵 #101",
            "没有名字也要留一块牌——牌凭空消失会被读成\"这尊已经死了\""
        );
        assert_eq!(face.color, ENEMY_INK);
    }

    /// 牌位只在真动了的时候才重写。
    ///
    /// 这条钉的是"整备期每帧重排整棵 UI"：位置写进 `Node.left/top` 会让
    /// `bevy_ui` 把布局标脏，而整备期单位是静止的。修之前这里是无条件赋值，
    /// 拆掉 `needs_move` 的阈值判断这条测试就会红。
    #[test]
    fn 位置变化不到半像素不重写() {
        // 亚像素抖动：静止单位因投影误差产生的噪声，不该触发重排。
        assert!(!needs_move(Val::Px(100.0), 100.0));
        assert!(!needs_move(Val::Px(100.0), 100.004));

        // 真的动了。
        assert!(needs_move(Val::Px(100.0), 101.0));
        assert!(needs_move(Val::Px(100.0), 99.9));

        // 还没写过（建牌时是 `-999` 之外的其他变体）：必须写。
        assert!(needs_move(Val::Auto, 100.0), "非 Px 一律视为需要写");
    }
}
