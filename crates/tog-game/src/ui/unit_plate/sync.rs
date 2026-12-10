//! 每帧把牌子对齐到单位：位置、血条宽度、充能条宽度、可见性。
//!
//! 全部走“比一比，不一样才写”——`needs_move` / `nearly` 两个小判据
//! 就是为了不把没有变化的 `Val::Px` 写回布局系统。每帧全量写会让
//! 整棵 UI 每帧重新布局一次，而症状不是掉帧，是文字**抖动**。

use bevy::prelude::*;

use super::*;

use crate::components::enemy::EnemyMarker;
use crate::components::god::{DeadGod, GodRoot};
use crate::resources::board::Roster;
use crate::resources::enemy::EnemyPreview;
use crate::state::BattleSession;
use bevy::ecs::system::SystemParam;
use bevy::window::PrimaryWindow;

/// 屏幕与图层：把世界坐标换算成屏幕坐标要用的三样。
#[derive(SystemParam)]
pub(crate) struct Screen<'w, 's> {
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
pub(crate) struct Plates<'w, 's> {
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
pub(crate) struct Sources<'w> {
    /// 己方阵容：名字 / 等级 / 觉醒 / 合成进度。
    roster: Res<'w, Roster>,
    /// 敌方阵容：名字 / 等级 / 金身。
    preview: Res<'w, EnemyPreview>,
    /// 当前战斗。整备期没有，此时血满、条空。
    session: Option<Res<'w, BattleSession>>,
}

/// 每帧：增删牌、摆位置、写数值。
pub(crate) fn sync_plates(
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
        Vec::with_capacity(roster.gods().len() + preview.units.len());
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

/// 只在真的需要时写 `Visibility`。
///
/// 写它会触发可见性传播把整棵子树重算；牌卡在视口边缘时每帧都会被判一次
/// "出去 / 进来"，无条件写等于让传播永不空闲。
pub(crate) fn set_visible(visibility: &mut Visibility, want: bool) {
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
pub(crate) fn needs_move(cur: Val, want: f32) -> bool {
    !matches!(cur, Val::Px(x) if nearly(x, want))
}

/// 浮点比较：变化小于半个像素就不重写。
///
/// 不这样就每帧都在写 `Node.width`——那会把 UI 布局标记整棵树为脏，
/// 6 块牌 × 每帧一次，白白让 UI 每帧重排。
pub(crate) fn nearly(a: f32, b: f32) -> bool {
    // NaN 表示"还没写过"，永远要走一次写入。
    if a.is_nan() {
        return false;
    }
    (a - b).abs() < 0.005
}
