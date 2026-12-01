//! 布阵：把手牌打到棋盘上、再撤回来。
//!
//! # 为什么点击走 picking 的 observer，而不是自己读鼠标
//! 手牌在 UI 层、格子在 3D 场景里。如果布阵系统自己去读 `MouseButton::just_pressed`
//! 再算射线，那么"点手牌"这一下会同时被手牌和格子看到——玩家点一下牌，
//! 牌被选中，同时脚下某格凭空多出一尊。给己方格挂 `Pickable` 之后，
//! UI 在上层、格子在底层，由 picking 统一仲裁优先级，两边各自收到自己的事件。
//!
//! 这也解释了为什么**没有** UiClickGuard 这类帧号守卫：那是在没有 picking 时
//! 手工模拟优先级，顺序一旦反过来就漏判，而且没人测得到。
//!
//! # 为什么逻辑抽成纯函数
//! `click_cell` 不碰 ECS，只动 `Roster` / `Hand` / `Deploy` 三个数据结构。
//! 于是"上阵超编""格位已占""手牌满时回收"这些拒绝路径可以直接单测，
//! 不必拉起一个 App 再假装点了一下鼠标——后者在无头环境里根本点不出来。

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::board::{
    BoardShape, CELL, CellTile, GodAssets, GodEntry, GodRoot, PantheonView, Roster, spawn_god,
};
use crate::cards::{CardPool, Hand, Toast};
use crate::state::AppState;

/// 布阵状态。
#[derive(Resource, Default)]
pub struct Deploy {
    /// 手上选中的手牌槽位。`None` 表示没有待放置的牌。
    pub selected: Option<usize>,
    /// 鼠标当前指向的己方格（相对行, 列）。只用于高亮，不参与判定。
    pub hover: Option<(u8, u8)>,
}

impl Deploy {
    /// 是否处于"手上有牌待放置"的状态。
    #[must_use]
    pub fn pending(&self) -> bool {
        self.selected.is_some()
    }
}

/// 一次点击的后果。系统按它决定要不要生成/销毁模型。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ClickOutcome {
    /// 新上阵了一尊（需要生成模型）。
    Deployed(GodEntry),
    /// 撤下了一尊（需要按 id 销毁模型）。
    Undeployed(u32),
    /// 被拒绝，附带要显示给玩家的一句话。
    Rejected(&'static str),
    /// 没事发生（点到了空格且手上没牌）。
    Idle,
}

/// 处理一次格子点击。
///
/// 两态语义，不需要"模式切换"按钮：
/// - 手上有选中的牌 → 放置（格子已占或超编则拒绝）
/// - 手上没选牌 → 撤下该格的单位
pub(crate) fn click_cell(
    roster: &mut Roster,
    hand: &mut Hand,
    pool: &CardPool,
    deploy: &mut Deploy,
    row: u8,
    col: u8,
) -> ClickOutcome {
    if let Some(slot) = deploy.selected {
        if roster.occupant(row, col).is_some() {
            return ClickOutcome::Rejected("该格已有单位");
        }
        if !roster.has_room() {
            return ClickOutcome::Rejected("上阵已满，先撤下一尊");
        }
        let Some(card) = hand.take(slot) else {
            // 选中的槽位被别处清空了：状态自愈，不要让玩家卡在"手上没牌却说要放置"
            deploy.selected = None;
            return ClickOutcome::Rejected("这张牌已经打出去了");
        };
        let god = GodEntry {
            id: 0,
            name: card.name.clone(),
            pantheon: PantheonView {
                id: card.pantheon_id.clone(),
                name: card.pantheon.clone(),
                color: card.color,
            },
            proto: card.proto,
            level: 1,
            row,
            col,
        };
        match roster.deploy(god) {
            Some(id) => {
                deploy.selected = None;
                // 按 id 回查而不是取 `last()`：`deploy` 把新单位追加到末尾是当前实现细节，
                // 一旦以后改成按行排序，`last()` 就会拿到别的单位。
                match roster.find(id).and_then(|i| roster.gods.get(i)) {
                    Some(placed) => ClickOutcome::Deployed(placed.clone()),
                    None => ClickOutcome::Idle,
                }
            }
            None => {
                // 前两道检查已经拦过，走到这里说明 `Roster::deploy` 的不变量变了。
                // 无论谁错，卡都不能凭空消失——放回手牌，让玩家能重试。
                hand.push(card);
                ClickOutcome::Rejected("上阵失败")
            }
        }
    } else {
        let Some((id, name)) = roster.occupant(row, col).map(|g| (g.id, g.name.clone())) else {
            return ClickOutcome::Idle;
        };
        let Some(card) = pool.by_name(&name).cloned() else {
            return ClickOutcome::Rejected("卡池里找不到这张牌");
        };
        // 先回手牌、再删单位：反过来的话，手牌满时会出现"人没了、牌也没了"。
        if !hand.push(card) {
            return ClickOutcome::Rejected("手牌已满，无法回收");
        }
        if roster.undeploy(id).is_none() {
            return ClickOutcome::Rejected("下阵失败");
        }
        ClickOutcome::Undeployed(id)
    }
}

/// 布阵插件。
pub struct DeployPlugin;

impl Plugin for DeployPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Deploy>()
            .add_systems(Startup, setup_hover_tile)
            .add_systems(
                Update,
                (
                    attach_tile_observers,
                    track_hover,
                    update_hover_tile,
                    hotkey_deploy,
                    auto_deploy,
                )
                    .chain(),
            );
    }
}

/// 鼠标当前指向的格子。用射线与地面求交，**不依赖 mesh picking**。
///
/// 高亮只是提示，允许它比点击"宽一点"：即使鼠标停在 UI 面板上，
/// 只要射线穿过的是己方格，格子照样亮。这比"鼠标一进面板高亮就消失"更稳定，
/// 也不会因为 UI 层级调整而出现闪烁。
fn track_hover(
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    shape: Res<BoardShape>,
    state: Res<State<AppState>>,
    mut deploy: ResMut<Deploy>,
) {
    let next = if *state.get() == AppState::Ready {
        cursor_cell(&windows, &cameras, &shape)
    } else {
        None
    };
    // 只在变化时写：每帧无条件赋值会把 `Deploy` 标记成 changed，
    // 下游所有 `is_changed()` 判断都会退化成"每帧都跑"。
    if deploy.hover != next {
        deploy.hover = next;
    }
}

fn cursor_cell(
    windows: &Query<&Window, With<PrimaryWindow>>,
    cameras: &Query<(&Camera, &GlobalTransform)>,
    shape: &BoardShape,
) -> Option<(u8, u8)> {
    let window = windows.iter().next()?;
    let cursor = window.cursor_position()?;
    let (camera, cam_transform) = cameras.iter().next()?;
    let ray = camera.viewport_to_world(cam_transform, cursor).ok()?;

    let dir = ray.direction.as_vec3();
    if dir.y.abs() < 1e-5 {
        return None;
    }
    let distance = -ray.origin.y / dir.y;
    if distance <= 0.0 {
        return None;
    }
    let hit = ray.origin + dir * distance;
    shape.player_cell_at(hit.x, hit.z)
}

/// 高亮方块。比格子略小，压在上面一点点——与格子同尺寸会在边缘产生 z-fighting。
#[derive(Component)]
struct HoverTile;

fn setup_hover_tile(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        HoverTile,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(CELL * 0.9, CELL * 0.9))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(1.0, 1.0, 1.0, 0.2),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.015, 0.0),
        Visibility::Hidden,
    ));
}

fn update_hover_tile(
    deploy: Res<Deploy>,
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    mut tiles: Query<
        (
            &mut Transform,
            &mut Visibility,
            &MeshMaterial3d<StandardMaterial>,
        ),
        With<HoverTile>,
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !deploy.is_changed() {
        return;
    }
    for (mut transform, mut visibility, material) in &mut tiles {
        let Some((row, col)) = deploy.hover else {
            *visibility = Visibility::Hidden;
            continue;
        };
        *visibility = Visibility::Visible;
        let pos = shape.seat(tog_core::combat::Side::Player, row, col);
        transform.translation = Vec3::new(pos.x, 0.015, pos.z);

        // 绿色 = 这一下会放上去；红色 = 放了没用（没选牌或格子已占）。
        // 用颜色而不是只靠"亮不亮"：选中之后玩家最想知道的是"放这儿行不行"。
        let ok = deploy.pending() && roster.occupant(row, col).is_none();
        let color = if ok {
            Color::srgba(0.30, 1.0, 0.60, 0.32)
        } else {
            Color::srgba(1.0, 0.35, 0.28, 0.22)
        };
        if let Some(mut m) = materials.get_mut(&material.0) {
            m.base_color = color;
        }
    }
}

/// 把手牌第一张打到最靠前的空格。返回新上阵的那一尊。
///
/// `Enter`、`TOG_AUTO_DEPLOY`、以及未来的"自动补齐"都走这一个函数：
/// 三个入口各写一份，规则迟早分叉——最典型的是有一处忘了查上阵上限。
fn push_first_free(
    roster: &mut Roster,
    hand: &mut Hand,
    pool: &CardPool,
    deploy: &mut Deploy,
    shape: &BoardShape,
) -> Option<GodEntry> {
    let slot = hand.slots.iter().position(Option::is_some)?;
    let (row, col) = first_free_cell(roster, shape)?;
    deploy.selected = Some(slot);
    match click_cell(roster, hand, pool, deploy, row, col) {
        ClickOutcome::Deployed(god) => Some(god),
        _ => None,
    }
}

/// `Enter`：把手牌第一张放到最靠前的空格。
///
/// 这是布阵的**键盘兜底**。鼠标点击依赖 picking 命中 3D 格子，
/// 而命中链路在无头环境里验证不了；如果它哪天因为相机或层级改动而失效，
/// 至少还有一条能走通的路径，不至于"游戏打不开"。
#[allow(clippy::too_many_arguments)]
fn hotkey_deploy(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    assets: Res<GodAssets>,
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    mut deploy: ResMut<Deploy>,
    pool: Res<CardPool>,
    mut toast: ResMut<Toast>,
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::Enter) {
        return;
    }
    match push_first_free(&mut roster, &mut hand, &pool, &mut deploy, &shape) {
        Some(god) => {
            spawn_god(&mut commands, &assets, &mut materials, &shape, &god);
            toast.show(format!("{} 上阵（最前排空位）", god.name));
        }
        None => toast.show("放不下了：手牌空、或上阵已满"),
    }
}

/// 开发期自动布阵：`TOG_AUTO_DEPLOY=1` 时每隔 0.6 秒把手牌第一张打到最靠前的空格。
///
/// 为什么需要它：鼠标事件在无头环境里点不出来，但"手牌减少 → 棋盘多一尊 →
/// 全队数 +1"这条链路是可以自动验证的。它走的是与真实点击**同一个**
/// [`click_cell`]，唯一的差别是不经过 picking。所以这条开关能证明链路通，
/// 证明不了"鼠标能点中"——后者仍然只能人眼确认一次。
#[allow(clippy::too_many_arguments)]
fn auto_deploy(
    time: Res<Time>,
    shape: Res<BoardShape>,
    state: Res<State<AppState>>,
    assets: Res<GodAssets>,
    mut timer: Local<f32>,
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    mut deploy: ResMut<Deploy>,
    pool: Res<CardPool>,
    mut toast: ResMut<Toast>,
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if std::env::var("TOG_AUTO_DEPLOY").is_err() || *state.get() != AppState::Ready {
        return;
    }
    *timer += time.delta_secs();
    if *timer < 0.6 {
        return;
    }
    *timer = 0.0;

    if let Some(god) = push_first_free(&mut roster, &mut hand, &pool, &mut deploy, &shape) {
        spawn_god(&mut commands, &assets, &mut materials, &shape, &god);
        toast.show(format!("{} 上阵", god.name));
    }
}

/// 最靠前、最靠左的空格（相对行优先）。
fn first_free_cell(roster: &Roster, shape: &BoardShape) -> Option<(u8, u8)> {
    for row in 0..shape.rows_per_side() {
        for col in 0..shape.cols {
            if roster.occupant(row, col).is_none() {
                return Some((row, col));
            }
        }
    }
    None
}

/// 给新出现的己方格挂点击观察者。
///
/// 不在 `setup_board` 里直接 `.observe(...)`：那会让 `board.rs` 反过来依赖布阵模块，
/// 而棋盘几何本不该知道"点击之后会发生什么"。用 `Added<CellTile>` 统一挂，
/// 以后动态加格子（换房间、换棋盘尺寸）也不用再补一遍。
fn attach_tile_observers(mut commands: Commands, tiles: Query<Entity, Added<CellTile>>) {
    for entity in &tiles {
        commands.entity(entity).observe(click_tile);
    }
}

/// 点击己方格。
#[allow(clippy::too_many_arguments)]
fn click_tile(
    event: On<PointerClick>,
    tiles: Query<&CellTile>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    assets: Res<GodAssets>,
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    mut deploy: ResMut<Deploy>,
    pool: Res<CardPool>,
    mut toast: ResMut<Toast>,
    roots: Query<(Entity, &GodRoot)>,
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    let Ok(tile) = tiles.get(event.entity) else {
        return;
    };
    let (row, col) = (tile.row, tile.col);

    match click_cell(&mut roster, &mut hand, &pool, &mut deploy, row, col) {
        ClickOutcome::Deployed(god) => {
            spawn_god(&mut commands, &assets, &mut materials, &shape, &god);
            toast.show(format!("{} 上阵", god.name));
        }
        ClickOutcome::Undeployed(id) => {
            if let Some((entity, _)) = roots.iter().find(|(_, root)| root.id == id) {
                commands.entity(entity).despawn();
            }
            toast.show("已撤下，回到手牌");
        }
        ClickOutcome::Rejected(reason) => toast.show(reason),
        ClickOutcome::Idle => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::Card;

    fn card(name: &str) -> Card {
        Card {
            name: name.to_string(),
            pantheon_id: "Confucian".to_string(),
            pantheon: "儒".to_string(),
            pantheon_full: "礼乐·儒门".to_string(),
            role: "核心".to_string(),
            proto: tog_config::combat::ProtoKeyCfg::Mage,
            proto_label: "法师 · 法术".to_string(),
            tag: "礼序".to_string(),
            note: "位次加成源".to_string(),
            resonance: "礼法自然".to_string(),
            color: Color::srgb(0.78, 0.26, 0.22),
            rank: 5,
            cost: 3,
        }
    }

    fn fixture(capacity: usize, hand_cards: usize) -> (Roster, Hand, CardPool) {
        let roster = Roster::empty(capacity);
        let mut hand = Hand {
            slots: vec![None; 8],
        };
        for i in 0..hand_cards {
            hand.slots[i] = Some(card(&format!("神{i}")));
        }
        let pool = CardPool::for_test(vec![card("神0"), card("神1"), card("神2"), card("神3")]);
        (roster, hand, pool)
    }

    #[test]
    fn 选中的牌能打到空格上() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            hover: None,
        };
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 3);
        assert!(matches!(outcome, ClickOutcome::Deployed(_)));
        assert_eq!(roster.gods.len(), 1);
        assert_eq!(roster.gods[0].row, 0);
        assert_eq!(roster.gods[0].col, 3);
        assert!(hand.slots[0].is_none(), "打出去的牌必须离开手牌");
        assert!(!deploy.pending(), "放置成功后要清掉选中态");
    }

    /// 占位与超编是两条独立拒绝路径。写成一条 `if` 的话，
    /// "满了但格子是空的"会走到"格子已占"的提示上，玩家会以为自己点错了格。
    #[test]
    fn 占位与超编分别拒绝() {
        let (mut roster, mut hand, pool) = fixture(1, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            hover: None,
        };
        assert!(matches!(
            click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0),
            ClickOutcome::Deployed(_)
        ));

        // 容量 1，再放一尊（不同的格子）→ 超编
        deploy.selected = Some(1);
        let full = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 1, 1);
        assert_eq!(full, ClickOutcome::Rejected("上阵已满，先撤下一尊"));
        assert!(hand.slots[1].is_some(), "被拒绝时牌必须留在手里");

        // 换一个容量足够的阵容，点已经站人的格子 → 占位
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            hover: None,
        };
        click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0);
        deploy.selected = Some(1);
        let taken = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0);
        assert_eq!(taken, ClickOutcome::Rejected("该格已有单位"));
    }

    #[test]
    fn 没选牌时点单位等于撤下() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            hover: None,
        };
        click_cell(&mut roster, &mut hand, &pool, &mut deploy, 2, 4);
        assert_eq!(roster.gods.len(), 1);

        // 手上没牌 → 这一下是撤下
        deploy.selected = None;
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 2, 4);
        assert!(matches!(outcome, ClickOutcome::Undeployed(_)));
        assert!(roster.gods.is_empty());
        assert!(hand.slots.iter().flatten().any(|c| c.name == "神0"));
    }

    #[test]
    fn 手牌满时撤不下来() {
        let (mut roster, mut hand, pool) = fixture(6, 2);
        let mut deploy = Deploy {
            selected: Some(0),
            hover: None,
        };
        click_cell(&mut roster, &mut hand, &pool, &mut deploy, 1, 1);
        // 把手牌全部填满
        for (i, slot) in hand.slots.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(card(&format!("填充{i}")));
            }
        }
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 1, 1);
        assert_eq!(outcome, ClickOutcome::Rejected("手牌已满，无法回收"));
        assert_eq!(roster.gods.len(), 1, "被拒绝时单位不能凭空消失");
    }

    /// 点空格且手上没牌：什么也不该发生，更不能误判成"撤下"。
    #[test]
    fn 点空格无操作() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy::default();
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0);
        assert_eq!(outcome, ClickOutcome::Idle);
        assert!(roster.gods.is_empty());
    }

    /// 选中态指向的槽位被清空时，状态要自愈，否则玩家会卡在"手上有牌"的假状态里。
    #[test]
    fn 选中槽已空时自愈() {
        let (mut roster, mut hand, pool) = fixture(6, 1);
        let mut deploy = Deploy {
            selected: Some(5),
            hover: None,
        };
        let outcome = click_cell(&mut roster, &mut hand, &pool, &mut deploy, 0, 0);
        assert_eq!(outcome, ClickOutcome::Rejected("这张牌已经打出去了"));
        assert!(!deploy.pending());
    }
}
