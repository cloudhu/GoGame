//! 上阵单位的操作：右键换位、出售（`S` / 拖到商店）。
//!
//! # 为什么单独一个模块
//! `deploy.rs` 管的是"手牌 → 棋盘"这一个方向；这里管的是"已经在棋盘上的人"
//! 怎么移动和离开。两者共用 `Roster`，但输入手势、判定规则和提示完全不同：
//! 混在一起的话，"点格子"三个分支（放置 / 查看 / 换位）会挤在一个 observer 里，
//! 而它们唯一的共同点只是"都发生在格子上"。
//!
//! # 三条规则（2026-12-06）
//! 1. **上阵不可撤下。** 唯一回到手牌的路是四张同名觉醒。
//! 2. **右键拖拽换位。** 拖到空格就移动，拖到有人的格子就两尊互换；
//!    等级、装备、合成账本都跟着英雄走，不跟着阵位走。
//! 3. **出售返 1 点能量。** `S` 出售当前选中的英雄；右键拖到商店按钮或
//!    展开的商店面板松手也出售。固定 1 点，不随等级/阶位浮动——这是万象棋
//!    "卖卡极不划算"的经济闸门，定价浮动会让"买低阶过渡再变现"重新变得可行。

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::cards::{Shop, Stamina, Toast};
use crate::components::god::{CellTile, GodRoot};
use crate::deploy::{DRAG_SLOP, cell_at_screen, trace};
use crate::inspect::{Inspector, Target};
use crate::resources::board::{BoardShape, Roster};
use crate::state::{AppState, SimSet};

/// 一次"把上阵英雄挪到某格"的请求。
///
/// 从指针 observer 发到系统里执行，是因为 observer 拿不到 `Deployer` 需要的
/// 那一整套资源（模型、材质、手牌……），而把生成/移动模型再抄一遍到 observer
/// 里，就等于让两处各自实现一次布阵。
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct MoveRequest {
    pub id: u32,
    pub to: (u8, u8),
}

/// 一次出售请求。来源是 `S` 快捷键或"拖到商店松手"。
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct SellRequest {
    pub id: u32,
}

/// 上阵英雄右键拖拽的进行态。
#[derive(Resource, Default)]
struct UnitDrag {
    /// 正在拖的英雄 id（右键按下时锁定，松手前不换人）。
    id: Option<u32>,
    /// 指针离开按下点的距离是否已经超过阈值。
    moved: bool,
}

/// 一次换位的结果。纯函数返回值，便于单测拒绝路径。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MoveOutcome {
    /// 移动完成。`swapped` 是被动换位的另一尊（拖到空格时为 `None`）。
    Moved {
        id: u32,
        from: (u8, u8),
        to: (u8, u8),
        swapped: Option<u32>,
    },
    /// 英雄不存在（可能是上一帧刚被出售）。
    NoSuchGod,
    /// 原地松手，什么都不做。
    Idle,
}

/// 把一尊上阵英雄移到目标格；目标有人则两尊互换。
///
/// 只改 `row`/`col`，不动 id、等级、合成账本——这些属于英雄本人。
/// 模型位置的更新留给调用方（纯函数不碰 ECS）。
pub(crate) fn move_unit(roster: &mut Roster, id: u32, to: (u8, u8)) -> MoveOutcome {
    let Some(from_idx) = roster.find(id) else {
        return MoveOutcome::NoSuchGod;
    };
    let (from_row, from_col) = (roster.gods[from_idx].row, roster.gods[from_idx].col);
    if (from_row, from_col) == to {
        return MoveOutcome::Idle;
    }
    let swapped = roster
        .gods
        .iter()
        .position(|g| g.id != id && g.row == to.0 && g.col == to.1);
    if let Some(other) = swapped {
        // 交换而非覆盖：被占格的英雄去对方原来的位置，谁都不会掉出阵容。
        roster.gods[other].row = from_row;
        roster.gods[other].col = from_col;
    }
    roster.gods[from_idx].row = to.0;
    roster.gods[from_idx].col = to.1;
    MoveOutcome::Moved {
        id,
        from: (from_row, from_col),
        to,
        swapped: swapped.map(|i| roster.gods[i].id),
    }
}

/// 一次出售的结果。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SellOutcome {
    Sold { id: u32, name: String, energy: u32 },
    NoSuchGod,
}

/// 出售一尊上阵英雄：从阵容移除，返还固定 1 点能量（体力）。
///
/// 能量按 `min(current + 1, max)` 结算：满体力时卖出仍然可以执行（玩家要的是
/// 腾位置），只是那 1 点被上限吃掉——和回合恢复的口径一致，不另开一条规则。
pub(crate) fn sell_unit(roster: &mut Roster, stamina: &mut Stamina, id: u32) -> SellOutcome {
    let Some(name) = roster.find(id).map(|i| roster.gods[i].name.clone()) else {
        return SellOutcome::NoSuchGod;
    };
    if roster.undeploy(id).is_none() {
        return SellOutcome::NoSuchGod;
    }
    stamina.current = stamina.current.saturating_add(1).min(stamina.max);
    SellOutcome::Sold {
        id,
        name,
        energy: 1,
    }
}

pub(crate) struct SalePlugin;

impl Plugin for SalePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UnitDrag>()
            .add_message::<MoveRequest>()
            .add_message::<SellRequest>()
            // observer 函数不能塞进 schedule：它们的第一个参数是 `On<E>`，
            // 那是 observer 专用的 SystemParam，不是普通系统参数。
            // 挂点由 `attach_unit_observers` 完成，三个拖拽回调只随事件运行。
            .add_systems(Update, attach_unit_observers.in_set(SimSet::Input))
            .add_systems(
                Update,
                (hotkey_sell, handle_moves, handle_sells)
                    .chain()
                    .in_set(SimSet::Input),
            );
    }
}

/// 给新出现的己方格挂右键拖拽观察者。与 `deploy::attach_tile_observers` 分开：
/// 那边是左键放置/查看，这边是右键换位/出售，两条链互不触发。
///
/// **必须挂在 `CellTile` 上，不是 `GodRoot`**：神像根实体没有 mesh，三个部件
/// 又都是 `Pickable::IGNORE`（射线要穿过它们打到脚下的格子）。挂在 `GodRoot`
/// 上等于给一个永远收不到 picking 事件的实体挂 observer——编译通过、运行沉默。
/// Bevy 的拖拽事件从按下时的目标实体发出，即使松手时指针已经在商店 UI 上，
/// `PointerDragEnd` 仍然会送到这一格。
fn attach_unit_observers(mut commands: Commands, tiles: Query<Entity, Added<CellTile>>) {
    for entity in &tiles {
        commands
            .entity(entity)
            .observe(right_drag_start)
            .observe(right_drag_move)
            .observe(right_drag_end);
    }
}

/// 右键按下并开始拖动：锁定这一格站着的英雄。
fn right_drag_start(
    event: On<PointerDragStart>,
    tiles: Query<&CellTile>,
    state: Res<State<AppState>>,
    roster: Res<Roster>,
    mut drag: ResMut<UnitDrag>,
    mut toast: ResMut<Toast>,
) {
    if event.button != PointerButton::Secondary || *state.get() != AppState::Ready {
        return;
    }
    let Ok(tile) = tiles.get(event.entity) else {
        return;
    };
    let Some(god) = roster.occupant(tile.row, tile.col) else {
        return;
    };
    drag.id = Some(god.id);
    drag.moved = false;
    trace(format!(
        "右键拖起 {}（({}, {})）",
        god.name, tile.row, tile.col
    ));
    toast.show("拖到空格换位 / 有人的格子互换 / 商店出售");
}

/// 右键拖拽中：超过阈值才算一次"拖"，避免手抖把右键点击当成换位。
fn right_drag_move(
    event: On<PointerDrag>,
    state: Res<State<AppState>>,
    mut drag: ResMut<UnitDrag>,
) {
    if event.button != PointerButton::Secondary || *state.get() != AppState::Ready {
        return;
    }
    if drag.id.is_some() && event.distance.length() >= DRAG_SLOP {
        drag.moved = true;
    }
}

/// 落点判定要用的全部只读输入：阶段、棋盘几何、商店开关、两组 UI 矩形、相机。
///
/// 收成一份不是为了省参数，是让"出售区"的定义只有一处：
/// 商店按钮永远算，面板只在打开时算。拆散了写，改判定时很容易只改一半。
#[derive(SystemParam)]
pub(crate) struct DropZones<'w, 's> {
    state: Res<'w, State<AppState>>,
    shape: Res<'w, BoardShape>,
    shop: Res<'w, Shop>,
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform)>,
    buttons: Query<
        'w,
        's,
        (&'static ComputedNode, &'static UiGlobalTransform),
        With<crate::cards::ShopButton>,
    >,
    panels: Query<
        'w,
        's,
        (&'static ComputedNode, &'static UiGlobalTransform),
        With<crate::cards::ShopRoot>,
    >,
}

impl DropZones<'_, '_> {
    pub(crate) fn over_shop(&self, pos: Vec2) -> bool {
        let over_button = self
            .buttons
            .iter()
            .any(|(node, t)| in_rect(pos, t.translation, node.size));
        let over_panel = self.shop.open
            && self
                .panels
                .iter()
                .any(|(node, t)| in_rect(pos, t.translation, node.size));
        over_button || over_panel
    }

    /// 当前是否在整备期。装备交互只在这一阶段成立。
    pub(crate) fn in_ready(&self) -> bool {
        *self.state.get() == AppState::Ready
    }

    /// 屏幕坐标 → 己方格。
    ///
    /// 与右键换位、手牌放置共用同一份换算。谁另写一套，"高亮的格子"与
    /// "真正落下的格子"之间就会有一个像素级偏差——玩家只会觉得"这一格点不中"。
    pub(crate) fn cell_at(&self, pos: Vec2) -> Option<(u8, u8)> {
        let (camera, transform) = self.cameras.iter().next()?;
        crate::deploy::cell_at_screen(pos, camera, transform, &self.shape)
    }
}

/// 右键松开：按落点决定换位还是出售。
fn right_drag_end(
    event: On<PointerDragEnd>,
    zones: DropZones,
    mut drag: ResMut<UnitDrag>,
    mut moves: MessageWriter<MoveRequest>,
    mut sells: MessageWriter<SellRequest>,
    mut toast: ResMut<Toast>,
) {
    let Some(id) = drag.id.take() else {
        return;
    };
    if event.button != PointerButton::Secondary || *zones.state.get() != AppState::Ready {
        return;
    }
    if !drag.moved {
        drag.moved = false;
        return;
    }
    drag.moved = false;
    let pos = event.pointer.position;

    // 商店区域优先于棋盘：商店面板浮在棋盘上方，落在面板里必须是出售，
    // 不能被"这一格恰好在面板下面"偷换成换位。
    if zones.over_shop(pos) {
        trace(format!("右键出售：英雄 #{id} → 商店"));
        sells.write(SellRequest { id });
        return;
    }

    let Some((camera, cam_transform)) = zones.cameras.iter().next() else {
        return;
    };
    let Some((row, col)) = cell_at_screen(pos, camera, cam_transform, &zones.shape) else {
        toast.warn("没落在己方格子上，站位不变");
        return;
    };
    trace(format!("右键换位：英雄 #{id} → ({row},{col})"));
    moves.write(MoveRequest { id, to: (row, col) });
}

/// 屏幕坐标是否落在以 `center` 为中心、`size` 为尺寸的矩形内。
fn in_rect(pos: Vec2, center: Vec2, size: Vec2) -> bool {
    let half = size * 0.5;
    (pos.x - center.x).abs() <= half.x && (pos.y - center.y).abs() <= half.y
}

/// `S`：出售当前选中的上阵英雄。
///
/// "选中"以属性面板钉住的目标为准（点英雄即钉住），没有钉住时退回
/// 数字键选中的那尊——两条入口都看得见"我选了谁"，不会误卖。
fn hotkey_sell(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    insp: Res<Inspector>,
    roster: Res<Roster>,
    mut sells: MessageWriter<SellRequest>,
    mut toast: ResMut<Toast>,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::KeyS) {
        return;
    }
    let id = insp
        .selected_target()
        .and_then(|t| match t {
            Target::God(id) => Some(id),
            _ => None,
        })
        .or_else(|| roster.gods.get(roster.selected).map(|g| g.id));
    let Some(id) = id else {
        toast.warn("先点一尊上阵英雄选中它，再按 S 出售");
        return;
    };
    sells.write(SellRequest { id });
}

/// 执行换位：改数据 + 把两尊模型搬到新阵位。
fn handle_moves(
    mut requests: MessageReader<MoveRequest>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    mut roster: ResMut<Roster>,
    mut roots: Query<(&GodRoot, &mut Transform)>,
    mut toast: ResMut<Toast>,
) {
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }
    for req in requests.read() {
        let outcome = move_unit(&mut roster, req.id, req.to);
        match outcome {
            MoveOutcome::Moved {
                id, to, swapped, ..
            } => {
                for (root, mut transform) in &mut roots {
                    if root.id == id {
                        let base = shape.seat(tog_core::combat::Side::Player, to.0, to.1);
                        transform.translation = base;
                    } else if Some(root.id) == swapped {
                        let Some(g) = roster.gods.iter().find(|g| g.id == root.id) else {
                            continue;
                        };
                        transform.translation =
                            shape.seat(tog_core::combat::Side::Player, g.row, g.col);
                    }
                }
                let name = roster
                    .gods
                    .iter()
                    .find(|g| g.id == id)
                    .map_or_else(String::new, |g| g.name.clone());
                toast.show(match swapped {
                    Some(_) => format!("{name} 与目标互换站位"),
                    None => format!("{name} 换位到新阵位"),
                });
            }
            MoveOutcome::NoSuchGod => toast.warn("这尊英雄已经不在场上了"),
            MoveOutcome::Idle => {}
        }
    }
}

/// 出售后的收尾：脱装、销毁模型、清面板、写提示。
///
/// 收成一份 `SystemParam` 是为了让"离场三件套"只有一个实现：
/// 觉醒回手在 `deploy::apply_outcome`，出售在这里，四处少抄一遍就少漏一件。
#[derive(SystemParam)]
struct SellCleanup<'w, 's> {
    gear: ResMut<'w, crate::gear::GearPool>,
    insp: ResMut<'w, Inspector>,
    commands: Commands<'w, 's>,
    roots: Query<'w, 's, (Entity, &'static GodRoot)>,
    toast: ResMut<'w, Toast>,
}

impl SellCleanup<'_, '_> {
    fn apply(&mut self, id: u32, name: &str, energy: u32) {
        let n = self.gear.unequip_departed(id);
        if let Some((entity, _)) = self.roots.iter().find(|(_, root)| root.id == id) {
            self.commands.entity(entity).despawn();
        }
        if self.insp.selected_target() == Some(Target::God(id)) {
            self.insp.clear_target();
        }
        println!("▶ 出售：{name} → 体力 +{energy} · 脱下 {n} 件装备 · 牌回牌组");
        // 装备脱回库存、牌回牌堆、体力 +1——三件事各说一半的话，
        // 玩家最容易怀疑的是"我卖掉的牌是不是永远消失了"。
        self.toast
            .show(format!("售出 {name}：体力 +{energy} · 装备已脱 · 牌回牌组"));
    }
}

/// 出售后把这张牌退回牌堆：本局持有数减一。返回是否真的减了。
///
/// # 为什么单独成函数
/// 这一行是"牌回牌组"这条需求的**全部实现**。埋在 `handle_sells` 里的话，
/// 它只能靠实机观察（"卖掉之后商店一整局不出它"）来验证，而那需要打完一局。
/// 抽成纯函数，`出售后同名卡重新可抽` 就能把它钉住。
///
/// # 为什么不减到负数
/// `held` 记的是"买过几张"。出售一张就是交还一张，减到 0 为止：
/// 继续往下减会让一尊**从没买过**的神凭空多出一次抽取机会——
/// 那是玩家看不见、但会改变商店分布的一类偏差。
pub(crate) fn return_to_pool(held: &mut std::collections::HashMap<String, u8>, name: &str) -> bool {
    match held.get_mut(name) {
        Some(h) if *h > 0 => {
            *h -= 1;
            true
        }
        _ => false,
    }
}

/// 执行出售：离场、脱装、返能量、清面板。
fn handle_sells(
    mut requests: MessageReader<SellRequest>,
    state: Res<State<AppState>>,
    mut roster: ResMut<Roster>,
    mut stamina: ResMut<Stamina>,
    mut shop: ResMut<crate::cards::Shop>,
    mut cleanup: SellCleanup,
) {
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }
    for req in requests.read() {
        let outcome = sell_unit(&mut roster, &mut stamina, req.id);
        if let SellOutcome::Sold { id, name, energy } = outcome {
            // 出售 = 把牌退回牌堆。语义与理由见 `return_to_pool`。
            return_to_pool(&mut shop.held, &name);
            cleanup.apply(id, &name, energy);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::PantheonView;
    use tog_config::combat::ProtoKeyCfg;

    fn god(id: u32, row: u8, col: u8) -> crate::board::GodEntry {
        crate::board::GodEntry {
            id,
            name: format!("神{id}"),
            pantheon: PantheonView {
                id: "Metal".to_string(),
                name: "儒".to_string(),
                color: Color::WHITE,
                is_neutral: false,
            },
            proto: ProtoKeyCfg::Warrior,
            level: 1,
            merges: 0,
            awake: false,
            rank: 1,
            art: tog_core::Art::Cleave,
            row,
            col,
            is_core: false,
        }
    }

    fn roster_two() -> Roster {
        let mut r = Roster::empty(4);
        assert!(r.deploy(god(1, 0, 1)).is_some());
        assert!(r.deploy(god(2, 2, 3)).is_some());
        r
    }

    fn stamina(current: u32, max: u32) -> Stamina {
        Stamina {
            current,
            max,
            per_turn: 1,
            reroll_cost: 1,
        }
    }

    #[test]
    fn 拖到空格就移动() {
        let mut r = roster_two();
        let (a, b) = (r.gods[0].id, r.gods[1].id);
        assert_eq!(
            move_unit(&mut r, a, (3, 4)),
            MoveOutcome::Moved {
                id: a,
                from: (0, 1),
                to: (3, 4),
                swapped: None
            }
        );
        assert_eq!(r.occupant(0, 1), None);
        assert_eq!(r.occupant(3, 4).map(|g| g.id), Some(a));
        assert_eq!(r.occupant(2, 3).map(|g| g.id), Some(b), "另一尊不该动");
    }

    #[test]
    fn 拖到有人的格子两尊互换() {
        let mut r = roster_two();
        let (a, b) = (r.gods[0].id, r.gods[1].id);
        assert_eq!(
            move_unit(&mut r, a, (2, 3)),
            MoveOutcome::Moved {
                id: a,
                from: (0, 1),
                to: (2, 3),
                swapped: Some(b)
            }
        );
        assert_eq!(r.occupant(2, 3).map(|g| g.id), Some(a));
        assert_eq!(r.occupant(0, 1).map(|g| g.id), Some(b));
        assert_eq!(r.gods.len(), 2, "交换绝不能把谁挤出阵容");
    }

    #[test]
    fn 原地松手与不存在的英雄都不改阵容() {
        let mut r = roster_two();
        let a = r.gods[0].id;
        assert_eq!(move_unit(&mut r, a, (0, 1)), MoveOutcome::Idle);
        assert_eq!(move_unit(&mut r, 9999, (3, 3)), MoveOutcome::NoSuchGod);
        assert_eq!(r.occupant(0, 1).map(|g| g.id), Some(a));
        assert_eq!(r.gods.len(), 2);
    }

    #[test]
    fn 出售返一点能量并受上限约束() {
        let mut r = roster_two();
        let a = r.gods[0].id;
        let mut s = stamina(2, 10);
        assert_eq!(
            sell_unit(&mut r, &mut s, a),
            SellOutcome::Sold {
                id: a,
                name: "神1".to_string(),
                energy: 1
            }
        );
        assert_eq!(s.current, 3, "固定返 1 点，不随等级/阶位浮动");
        assert_eq!(r.gods.len(), 1);
        assert_eq!(r.find(a), None);

        // 满体力时也能卖（腾位置是目的），只是那 1 点被上限吃掉。
        let b = r.gods[0].id;
        let mut full = stamina(10, 10);
        let out = sell_unit(&mut r, &mut full, b);
        assert!(matches!(out, SellOutcome::Sold { energy: 1, .. }));
        assert_eq!(full.current, 10);
        assert!(r.gods.is_empty());
    }

    #[test]
    fn 出售不存在的英雄不返能量() {
        let mut r = roster_two();
        let mut s = stamina(2, 10);
        assert_eq!(sell_unit(&mut r, &mut s, 9999), SellOutcome::NoSuchGod);
        assert_eq!(s.current, 2);
        assert_eq!(r.gods.len(), 2);
    }

    #[test]
    fn 出售后同名卡重新可抽() {
        // 抽卡的过滤条件是 `held < cap`（`cards.rs::HeroSource`）。
        // 用上限 2 模拟"已经抽到顶"：卖掉一张，牌堆里必须重新有空位。
        const CAP: u8 = 2;
        let mut held = std::collections::HashMap::new();
        held.insert("武松".to_string(), CAP);
        assert!(held["武松"] >= CAP, "先确认起点是抽不出来的满额状态");

        assert!(return_to_pool(&mut held, "武松"));
        assert_eq!(held["武松"], CAP - 1);
        assert!(held["武松"] < CAP, "退一张之后，商店必须能再刷出这尊神");
    }

    #[test]
    fn 出售没买过的牌不减成负数() {
        // 从没买过的牌不该因为一次出售而"多出一次机会"：
        // 那是玩家看不见、但会改变商店分布的偏差。
        let mut held = std::collections::HashMap::new();
        held.insert("林冲".to_string(), 0u8);
        assert!(!return_to_pool(&mut held, "林冲"));
        assert_eq!(held["林冲"], 0);
        assert!(!return_to_pool(&mut held, "从没买过"));
        assert!(!held.contains_key("从没买过"), "不存在的条目不该被创建");
    }
}
