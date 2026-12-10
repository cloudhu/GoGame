//! 面板骨架与刷新。
//!
//! 左上的检查面板只有一块，节点在 `setup_panel` 里一次建好，
//! 之后每帧只改文字（[`PanelText`] 的下标就是"第几行"）。
//! 重建整棵 UI 会更简单，但每帧都在动 `Entity`——面板正是最难察觉
//! “实体被换掉了”的地方（指针下面的东西一换，悬停就断）。

use bevy::prelude::*;

use super::*;

use bevy::ecs::system::SystemParam;

use crate::cards::{CardPool, Hand, Shop};
use crate::data::GameData;
use crate::gear::GearPool;
use crate::hud::{INK, INK_DIM, INK_HOT, text_style};
use crate::pilot::Pilot;
use crate::resources::board::{BoardShape, Roster};
use crate::run::Session;
use crate::state::AppState;

/// 面板根节点。只切 `Display`。
#[derive(Component)]
pub(crate) struct PanelRoot;

/// 面板标题（"卡牌档案" / "[钉住]"）。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PanelText {
    Title,
    Body,
}

/// 面板宽度。236 与左右两块面板同宽，视觉上是一列。
///
/// `pub(crate)`：`hud.rs` 的敌情块要按它算左移量，否则两块的文字会叠在
/// 一起——而那个位置正是玩家布阵时要对着看的"敌方 115 · 我 125"。
pub(crate) const PANEL_W: f32 = 236.0;

/// 面板顶边。全队面板从 66 起。
///
/// 250 是 2026-12-07 下调后的值（原 286）。2026-12-08 装备行搬去
/// [`GearDockRoot`] 之后，这里的高度不再被它挤占，但**没有调回去**：
/// 顶边一动，`docs/28` 里的截图对账就全部作废，而它换来的只是
/// "正文能早 40px 开始读"——不值得。真正被浪费的那段空白在下面
/// （见 `setup_panel` 的说明），改的是它。
pub(crate) const PANEL_TOP: f32 = 250.0;

/// 正文最多写几行。超出时截断并加一行"…（详见战报）"——
/// 让面板高度有上界，否则一段长词条会把面板顶到开战按钮上。
///
/// 14 → 17（2026-12-08）：装备行搬出面板之后，标题与正文之间不再有
/// 那三行空位，同样的面板高度能装下三行正文。17 是搬出之前的原值。
pub(crate) const MAX_LINES: usize = 17;

pub(crate) fn setup_panel(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                top: Val::Px(PANEL_TOP),
                width: Val::Px(PANEL_W),
                padding: UiRect::all(Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.94)),
            BorderColor::all(INK_HOT),
            // 面板只是展示：它压在棋盘上方，可拾取会吃掉格子点击。
            Pickable::IGNORE,
            PanelRoot,
        ))
        .with_children(|p| {
            p.spawn((Text::new(""), text_style(11.0, INK_HOT), PanelText::Title));
            // 这里**只有**标题与正文。装备槽在 [`setup_gear_dock`] 那一块，
            // 因为它要能点、能拖，而属性面板整块是 `Pickable::IGNORE` 的
            // （它盖在棋盘上，可拾取会吃掉格子点击）。
            p.spawn((Text::new(""), text_style(10.0, INK), PanelText::Body));
        });
}

// ── 面板刷新 ────────────────────────────────────────────────────────────

// 两个查询的过滤器都长着一串 `Without`，但每一个都不是装饰：
// 缺一个就是运行期 `B0001`（两块根节点、正文与装备行、标题与正文各是
// 一组 `&mut Node` / `&mut Text`）。收成类型别名只会让"为什么要有这个
// `Without`"离它要解释的那行更远，所以这里允许类型看起来复杂。
#[allow(clippy::type_complexity)]
#[derive(SystemParam)]
pub(crate) struct PanelNodes<'w, 's> {
    // 两块根节点的 `&mut Node` 必须互相声明互斥：它们都只是"一个 Node"，
    // 调度器无法证明同一实体不会同时带 `PanelRoot` 与 `GearDockRoot`。
    roots: Query<'w, 's, &'static mut Node, (With<PanelRoot>, Without<GearDockRoot>)>,
    dock: Query<'w, 's, &'static mut Node, (With<GearDockRoot>, Without<PanelRoot>)>,
    // `Without` 是给调度器看的：正文文本与装备行文本各是一个 `&mut Text`
    // 查询，不声明互斥的话 Bevy 会在运行期报"两个查询重叠"，
    // 而这在编译期是合法的——最容易拖到实机才发现。
    texts: Query<'w, 's, (&'static PanelText, &'static mut Text), Without<GearRowText>>,
    // 装备行：显隐用 `Display` 而不是 `Visibility`（见 `GearRow` 的说明），
    // 拾取开关也逐帧跟着改——空槽不该吃掉下面那一格的点击。
    gear_rows: Query<
        'w,
        's,
        (
            &'static GearRow,
            &'static mut Node,
            &'static mut Inspectable,
            &'static mut Pickable,
        ),
        (Without<PanelRoot>, Without<GearDockRoot>),
    >,
    gear_texts: Query<
        'w,
        's,
        (
            &'static GearRowText,
            &'static mut Text,
            &'static mut TextColor,
        ),
        Without<PanelText>,
    >,
    dock_title: Query<
        'w,
        's,
        &'static mut Text,
        (
            With<GearDockTitle>,
            Without<PanelText>,
            Without<GearRowText>,
        ),
    >,
}

#[derive(SystemParam)]
pub(crate) struct World<'w, 's> {
    insp: Res<'w, Inspector>,
    hand: Res<'w, Hand>,
    shop: Res<'w, Shop>,
    pool: Res<'w, CardPool>,
    data: Res<'w, GameData>,
    gear: Res<'w, GearPool>,
    roster: Res<'w, Roster>,
    shape: Res<'w, BoardShape>,
    session: Res<'w, Session>,
    pilot: Res<'w, Pilot>,
    enemy: Res<'w, crate::enemy_preview::EnemyPreview>,
    state: Res<'w, State<AppState>>,
    nodes: PanelNodes<'w, 's>,
}

pub(crate) fn refresh_panel(
    world: World,
    mut cache: Local<(Option<Target>, bool, String, Vec<usize>)>,
) {
    let World {
        insp,
        hand,
        shop,
        pool,
        data,
        gear,
        roster,
        shape,
        session,
        pilot,
        enemy,
        state,
        mut nodes,
    } = world;

    // 交战中锁住：战斗时英雄位置每帧在变，面板跟着刷会变成闪烁的数字噪音。
    let playing = *state.get() == AppState::Battle;
    let target = if playing { None } else { insp.shown() };
    let (title, body) = match target {
        Some(t) => describe(
            t, &hand, &shop, &pool, &data, &gear, &roster, &shape, &session, &pilot, &enemy,
        ),
        None => (String::new(), String::new()),
    };

    // 面板停在装备详情时，装备行要留在原地。
    //
    // 只认 `Target::God` 的话会形成一个死锁：点开一件装备 → 面板切到 Gear
    // → 目标不再是 God → 整列装备行被隐藏 → 玩家想点第二件时，那一行
    // 已经不在了，只能先重新点英雄。面板不该因为"你看了它对的一行"而关掉自己。
    let owner = match target {
        Some(Target::God(id)) => Some(id),
        Some(Target::Gear { god, .. }) => Some(god),
        _ => None,
    };
    let worn: Vec<usize> = owner.map_or_else(Vec::new, |id| gear.worn_on(id));

    if cache.0 == target && cache.1 == insp.is_pinned() && cache.2 == body && cache.3 == worn {
        return;
    }
    *cache = (target, insp.is_pinned(), body.clone(), worn.clone());

    let want = if target.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut nodes.roots {
        if node.display != want {
            node.display = want;
        }
    }
    for (slot, mut t) in &mut nodes.texts {
        let want = match slot {
            PanelText::Title => &title,
            PanelText::Body => &body,
        };
        if t.0 != *want {
            *t = Text::new(want.clone());
        }
    }

    // ── 装备槽浮层 ──
    //
    // 只在**钉住/悬停的是一尊上阵英雄（或它身上的一件装备）**时出现。
    // 目标换成手牌、货架、敌人时整块收起：那是别的角色的东西，
    // 摆在这里会让玩家以为"这张手牌也能穿装备"。
    let dock_want = if owner.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut nodes.dock {
        if node.display != dock_want {
            node.display = dock_want;
        }
    }

    // 标题写 `装备 2/3`：份数比"三行里亮着两行"更早被读出来，
    // 而它恰好是"还能不能再穿一件"的直接答案。
    let cap = usize::from(data.config.equipment.slots.per_god);
    for mut t in &mut nodes.dock_title {
        let want = format!("装备 {}/{}", worn.len(), cap);
        if t.0 != want {
            t.0 = want;
        }
    }

    // 装备行：按 `worn_on` 的顺序铺，空槽压暗且**不可拾取**。
    //
    // 顺序必须与 `worn_on` 一致：点击那一行的 `Target::Gear{gear}` 要指向
    // 玩家看到的那一件。自己再排一次（比如按名字）会让"点第三行，
    // 拆下来的是第一件"——而这件事只会在同名多件时发生，极难复现。
    //
    // # 空槽为什么不再用 `Visibility::Hidden`
    //
    // 它只影响渲染，不影响布局：三行空槽照样占掉 48px，于是属性面板的
    // 标题与正文之间永远横着一块黑。而且隐藏的节点在 picking 里是"不存在"
    // 的，那正是我们要的——所以换成 `Pickable::IGNORE` + 压暗文字，
    // 让它**看得见、点不着**，而不是看不见。
    for (row, mut node, mut mark, mut pick) in &mut nodes.gear_rows {
        match (owner, worn.get(row.0).copied()) {
            (Some(god_id), Some(g)) => {
                node.display = Display::Flex;
                *pick = Pickable::default();
                let want = Target::Gear {
                    gear: g,
                    god: god_id,
                };
                if mark.0 != want {
                    mark.0 = want;
                }
            }
            (Some(_), None) => {
                // 有主但这一槽空着：留着行（告诉玩家还有空位），但不吃点击。
                node.display = Display::Flex;
                *pick = Pickable::IGNORE;
            }
            (None, _) => {
                node.display = Display::None;
                *pick = Pickable::IGNORE;
            }
        }
    }
    for (row, mut t, mut color) in &mut nodes.gear_texts {
        match worn.get(row.0).copied() {
            Some(g) => {
                let want = gear_row_label(&gear, g);
                if t.0 != want {
                    t.0 = want;
                }
                color.0 = INK;
            }
            None => {
                // 「空槽」而不是空串：空串会让这一行看起来像"装备名字丢了"。
                if t.0 != "空槽" {
                    t.0 = "空槽".to_string();
                }
                color.0 = INK_DIM;
            }
        }
    }
}

/// 目标变化时打一行日志。自动局没人用鼠标，若"悬停/钉住到底生效没有"
/// 只写在面板上，跑到最后也判不出来——`docs/18` 记的就是这个坑。
pub(crate) fn log_changes(insp: Res<Inspector>, mut last: Local<(Option<Target>, bool)>) {
    let shown = (insp.shown(), insp.is_pinned());
    if shown == *last {
        return;
    }
    *last = shown;
    match shown.0 {
        Some(t) => println!(
            "▶ 属性面板{}：{}",
            if shown.1 {
                "（钉住）"
            } else {
                "（悬停）"
            },
            target_name(t)
        ),
        None => println!("▶ 属性面板：收起"),
    }
}
