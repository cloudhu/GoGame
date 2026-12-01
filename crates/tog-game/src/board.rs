//! 棋盘插件：双半场棋盘、河界、神祇组装体、等级视觉、选择交互。
//!
//! # 为什么规则状态不放在 ECS 组件里
//! 战斗是确定性的（`docs/02 §1`），而 Bevy 的系统调度是多线程并行的，
//! 顺序只靠显式约束保证。把 ATB 累加、触发链这类逻辑拆进多个系统，
//! 确定性就从"编译期可见"退化成"运行时靠约束维持"。
//!
//! 因此分工是：
//! - `tog-core` 持有规则真值（等级、血量、战报）
//! - 本模块持有**表现状态**（网格坐标、材质句柄、选中态）
//! - 两边用 `GodEntry::index` 对齐，ECS 实体只是规则实体的视图
//!
//! # 数值从哪来
//! 棋盘尺寸、等级上限、质变档位名、上阵名单全部来自 [`GameData`]（`config/*.ron`）。
//! 本文件只剩**视觉常数**（世界单位、配色、发光强度、河宽），它们是表现参数，不是平衡数值。
//!
//! # 坐标系统（两套，别混）
//! - **世界行号**：`0` 是远端（蓝方底线），`rows-1` 是近端（红方底线）。
//!   只在本模块内部用于摆模型。
//! - **相对行号**：`0` 是**该方最前排**（贴着河），与 `tog_core::combat::BoardPos`
//!   完全一致。战斗层只用这一套，所以红蓝双方可以共用同一张选靶表。
//!
//! 两套的换算只有一处：[`BoardShape::world_row`]。谁需要摆模型就调它，
//! 不允许在别处再写一遍 `rows - 1 - row`——那种镜像公式写错方向不会报错，
//! 只会让敌我阵型同时上下颠倒，看起来"好像在对面"。

use bevy::prelude::*;
use std::collections::HashMap;
use tog_config::Config;
use tog_config::combat::ProtoKeyCfg;
use tog_config::factions::PantheonCfg;
use tog_core::Rules;
use tog_core::combat::Side;
use tog_core::level::Grades;

use crate::data::GameData;

use crate::state::AppState;

/// 单格世界单位。
///
/// 2.2 → 1.30：棋盘从九宫 3×3 扩到 8×8，格数涨到 7 倍，
/// 但**屏幕只有这么大**。格子必须缩到"一屏装得下 8×8"的量级，
/// 神像才不会被放大成贴图——角色高度仍是格宽的 0.45 倍，
/// 这个比例才是参考图里那个"人比格小一半"的手感，与格子的绝对值无关。
pub const CELL: f32 = 1.30;

/// 河界（楚河汉界）的宽度，世界单位。
///
/// 它不是一行格子，是两个半场之间的**间隙**——所以 `rooms.ron` 的 `rows` 必须是偶数，
/// 河宽也进不了配置：它不是平衡数值，是构图参数。
pub const RIVER: f32 = 0.70;

/// 神像的基准缩放（**表现参数**）。
///
/// 0.45：角色高 1.3 × 0.45 = 0.585 世界单位，约等于 0.45 个格宽。
/// 再大前后排就会互相遮挡，站位读不出来；再小则看不清等级带来的放大。
pub const GOD_BASE_SCALE: f32 = 0.45;

/// 上阵名单的三系（其余 5 个阵营待阵营选择系统落地后开放）。
const ROSTER_PANTHEONS: [&str; 3] = ["Confucian", "Buddhist", "Daoist"];

/// 神系（阵营）的表现信息。
///
/// 名字来自配置，颜色来自本文件的调色表——颜色是表现参数，
/// 让策划在 RON 里调十六进制色值只会增加沟通成本。
#[derive(Debug, Clone, PartialEq)]
pub struct PantheonView {
    /// 阵营 id（与配置一致）。
    pub id: String,
    /// 单字名（儒 / 释 / 道 …）。
    pub name: String,
    /// 主色。
    pub color: Color,
}

impl PantheonView {
    /// 从配置构造。
    #[must_use]
    pub fn new(cfg: &PantheonCfg) -> Self {
        Self {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            color: pantheon_color(&cfg.id),
        }
    }
}

/// 8 阵营配色。未知 id 回落为中性灰——宁可难看，也不要 panic。
pub(crate) fn pantheon_color(id: &str) -> Color {
    match id {
        "Confucian" => Color::srgb(0.78, 0.26, 0.22),
        "Buddhist" => Color::srgb(0.24, 0.50, 0.72),
        "Daoist" => Color::srgb(0.82, 0.66, 0.26),
        "Aesir" => Color::srgb(0.35, 0.62, 0.88),
        "Vanir" => Color::srgb(0.32, 0.72, 0.46),
        "Jotunn" => Color::srgb(0.62, 0.78, 0.92),
        "Vedic" => Color::srgb(0.86, 0.55, 0.20),
        "NewWorld" => Color::srgb(0.52, 0.56, 0.62),
        _ => Color::srgb(0.55, 0.55, 0.58),
    }
}

/// 一名神祇的完整状态。规则层的镜像，不参与战斗结算。
#[derive(Debug, Clone, PartialEq)]
pub struct GodEntry {
    /// 稳定标识。
    ///
    /// **不要用 `Vec` 下标当身份**：上阵/下阵会改变顺序，`GodRoot` 里存下标的话，
    /// 撤掉前排一个，后面所有模型的索引全部错位——症状是"点这个、亮那个"，
    /// 而且只在增删之后复现。id 只增不减，增删多少次都不会撞。
    pub id: u32,
    /// 中文名（来自配置）。
    pub name: String,
    /// 所属阵营。
    pub pantheon: PantheonView,
    /// 属性原型（战士/法师/坦克/刺客/游侠/辅助）。
    ///
    /// 存**键**而不是解析好的属性：原型向量是配置，改一次 `combat.ron`
    /// 应该立刻反映到所有单位上；存快照就要同步几十个实体。
    pub proto: ProtoKeyCfg,
    /// 等级。
    pub level: u16,
    /// 阵位行（**相对行**，0 = 己方最前排）。
    pub row: u8,
    /// 阵位列。
    pub col: u8,
}

/// 队伍状态。整备阶段唯一的可变输入。
///
/// # 容量为什么在 Roster 上
/// `rooms.board.max_deployed` 是平衡数值（配置），但"还能不能再上一尊"这个判定
/// 属于阵容自己的不变量。放在资源里，测试可以构造一个容量 2 的 Roster 直接验证拒绝路径，
/// 不必拉起一个 App 读配置。
#[derive(Resource)]
pub struct Roster {
    /// 上阵神祇。
    pub gods: Vec<GodEntry>,
    /// 当前选中下标。
    pub selected: usize,
    /// 上阵上限。
    pub capacity: usize,
    /// 下一个可用 id。
    next_id: u32,
}

impl Roster {
    /// 该格上站着谁。
    #[must_use]
    pub fn occupant(&self, row: u8, col: u8) -> Option<&GodEntry> {
        self.gods.iter().find(|g| g.row == row && g.col == col)
    }

    /// 按 id 找下标。
    ///
    /// 线性查找是刻意的：上阵上限是个位数，哈希表带来的分配与维护成本
    /// 远大于省下的几次比较。
    #[must_use]
    pub fn find(&self, id: u32) -> Option<usize> {
        self.gods.iter().position(|g| g.id == id)
    }

    /// 还能不能再上一尊。
    #[must_use]
    pub fn has_room(&self) -> bool {
        self.gods.len() < self.capacity
    }

    /// 上阵。返回新 id；位置被占或已满时返回 `None`。
    ///
    /// 这里同时挡掉"同格重复"与"超编"两种非法状态，调用方就不必先查一遍再插——
    /// 先查后插的写法在两个系统里各写一次时，迟早有一处忘了查。
    pub fn deploy(&mut self, mut god: GodEntry) -> Option<u32> {
        if !self.has_room() || self.occupant(god.row, god.col).is_some() {
            return None;
        }
        god.id = self.next_id;
        self.next_id += 1;
        let id = god.id;
        self.gods.push(god);
        Some(id)
    }

    /// 下阵。返回被撤下的那一尊。
    pub fn undeploy(&mut self, id: u32) -> Option<GodEntry> {
        let index = self.find(id)?;
        let god = self.gods.remove(index);
        // 删掉中间一个之后，选中下标可能越界或指到别人身上。
        // 夹到末尾是唯一不会让 UI 指空的处理方式。
        self.selected = self.selected.min(self.gods.len().saturating_sub(1));
        Some(god)
    }
}

impl Roster {
    /// 按配置生成初始阵容。
    ///
    /// # 起手为什么只有 3 尊
    /// 上阵上限是 6，如果开局就满员，"打出"这个动作永远没有落点——
    /// 玩家买了卡也放不上去，卡牌系统等于死路。起手 3 尊留出 3 个空位，
    /// 第一回合就有"把牌打上去"的空间。
    ///
    /// `TOG_DEMO_LEVELS` 下仍起手 6 尊：截图要一次对比全部质变档位，
    /// 少了三尊就少三个档。这是唯一一处演示路径与试玩路径分叉的地方。
    ///
    /// # Panics
    /// 配置缺少这三个阵营之一时 panic。这是启动期不变量：
    /// `Config::validate` 已保证 8 个阵营且各有 Core，走到这里缺失只可能是有人改了
    /// `ROSTER_PANTHEONS` 而没改配置。
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        let find = |id: &str| {
            config
                .factions
                .pantheons
                .iter()
                .find(|p| p.id == id)
                .unwrap_or_else(|| {
                    panic!("配置缺少阵营 {id}（检查 ROSTER_PANTHEONS 与 factions.ron）")
                })
        };

        let mut picks: Vec<(String, PantheonView, ProtoKeyCfg)> = Vec::new();
        // 前排：各系核心
        for id in ROSTER_PANTHEONS {
            let pantheon = find(id);
            let core = pantheon
                .god_by_role("Core")
                .unwrap_or_else(|| panic!("阵营 {id} 缺少 Core 神祇（Config::validate 本应拦住）"));
            picks.push((core.name.clone(), PantheonView::new(pantheon), core.proto));
        }
        // 后排：各系首个辅助
        for id in ROSTER_PANTHEONS {
            let pantheon = find(id);
            if let Some(support) = pantheon.god_by_role("Support") {
                picks.push((
                    support.name.clone(),
                    PantheonView::new(pantheon),
                    support.proto,
                ));
            }
        }

        let demo = std::env::var("TOG_DEMO_LEVELS").is_ok();
        if !demo {
            picks.truncate(START_SEATS.len());
        }
        let seats: Vec<(u8, u8)> = if demo {
            ROSTER_SEATS.to_vec()
        } else {
            START_SEATS.to_vec()
        };

        // 人口上限 = min(棋盘格数, 棋手等级给的）。
        //
        // Lv1 是 3，与 `START_SEATS` 的三尊正好相等：**起手就满员**。
        // 这不是巧合，是设计要的那个压力——想多上一尊，先花体力把棋手抬上去
        // （`docs/16 §1.2` 的人口列）。原来的写法直接取棋盘格数（6），
        // 等于说"开局就能上满"，棋手等级在游戏里无处落脚。
        //
        // 演示态（`TOG_DEMO_LEVELS`）放开到棋盘满格：那套开关是给截图用的，
        // 要一次看到六个质变档位，不能只有三尊。
        let pilot_lv = crate::pilot::demo_level().unwrap_or(1);
        let board_max = usize::from(config.rooms.board.max_deployed);
        let capacity = if demo {
            board_max
        } else {
            usize::from(config.pilot.level(pilot_lv).deploy_cap).min(board_max)
        };

        let mut roster = Self {
            gods: Vec::new(),
            selected: 0,
            capacity,
            next_id: 0,
        };
        for ((name, pantheon, proto), (row, col)) in picks.into_iter().zip(seats) {
            roster.deploy(GodEntry {
                id: 0,
                name,
                pantheon,
                proto,
                level: 1,
                row,
                col,
            });
        }
        roster
    }
}

#[cfg(test)]
impl Roster {
    /// 空阵容，供布阵逻辑的单测直接构造。生产路径只走 [`Roster::from_config`]。
    pub(crate) fn empty(capacity: usize) -> Self {
        Self {
            gods: Vec::new(),
            selected: 0,
            capacity,
            next_id: 0,
        }
    }
}

/// 起手三尊的阵位，`(相对行, 列)`。
///
/// **两翼前排 + 中轴后排**的正三角形。8 列的中轴落在 3 与 4 之间，
/// 三尊并排必然偏半格，只有"2 / 5 夹角 + 中轴"这种排法是对称的——
/// 队伍看起来是"摆出来的"，而不是"摆歪了"。
const START_SEATS: [(u8, u8); 3] = [(0, 2), (0, 5), (1, 3)];

/// 上阵六尊的阵位，`(相对行, 列)`。
///
/// 形状是**楔形**：前排两人夹住中轴（列 3、4），中排向两翼张开（列 2、5），
/// 后排再收回中轴。为什么不用"前排三连"：
/// 8 列宽的棋盘上，三尊并排必然偏半格（中轴落在列 3 与 4 之间），
/// 整支队伍会在视觉上向左或向右歪，玩家会读成"我摆歪了"。
/// 两人一组天然对称，八个格子怎么摆都不会偏。
const ROSTER_SEATS: [(u8, u8); 6] = [(0, 3), (0, 4), (1, 2), (1, 5), (2, 3), (2, 4)];

/// 棋盘形状（来自 `rooms.ron` 的 `board` 段）。
#[derive(Resource, Clone, Copy)]
pub struct BoardShape {
    /// 行数（**含双方**，河界夹在中间，不算一行）。
    pub rows: u8,
    /// 列数。
    pub cols: u8,
}

impl BoardShape {
    fn from_config(config: &Config) -> Self {
        Self {
            rows: config.rooms.board.rows,
            cols: config.rooms.board.cols,
        }
    }

    /// 单边行数。`rows` 是奇数时向下取整，多出来的那一行算远端。
    pub fn rows_per_side(&self) -> u8 {
        (self.rows / 2).max(1)
    }

    /// 棋盘总宽（世界单位）。
    pub fn width(&self) -> f32 {
        f32::from(self.cols) * CELL
    }

    /// 棋盘总深：两条边线之间含河界的距离。
    pub fn depth(&self) -> f32 {
        f32::from(self.rows) * CELL + RIVER
    }

    /// 世界行号的格心。`world_row` 0 = 远端（蓝方底线），`rows-1` = 近端。
    ///
    /// 上下半场各按自己的边线往里推 `(r + 0.5)` 格，中间自然是河界那条缝，
    /// 不需要把河宽摊进每一行——摊进去之后行距就不再等于 `CELL`，
    /// 摆模型和画格子会用两套加法，迟早对不上。
    pub fn cell_center(&self, world_row: u8, col: u8) -> Vec3 {
        let per_side = self.rows_per_side();
        let half_depth = self.depth() * 0.5;
        let world_row = world_row.min(self.rows.saturating_sub(1));
        let z = if world_row < per_side {
            -half_depth + (f32::from(world_row) + 0.5) * CELL
        } else {
            half_depth - (f32::from(self.rows - 1 - world_row) + 0.5) * CELL
        };
        let half_col = (f32::from(self.cols) - 1.0) * 0.5;
        Vec3::new((f32::from(col) - half_col) * CELL, 0.0, z)
    }

    /// 相对行号（0 = 该方最前排）→ 世界行号。
    ///
    /// 红方在下半场（z 为正，靠近相机），蓝方在上半场，两边都以"贴着河"为第 0 行。
    pub fn world_row(&self, side: Side, row: u8) -> u8 {
        let per_side = self.rows_per_side();
        let row = row.min(per_side.saturating_sub(1));
        match side {
            Side::Player => (per_side + row).min(self.rows.saturating_sub(1)),
            Side::Enemy => per_side.saturating_sub(1).saturating_sub(row),
        }
    }

    /// 站位（整备时）。`row` 是相对行号，与 `BoardPos` 同一套。
    pub fn seat(&self, side: Side, row: u8, col: u8) -> Vec3 {
        self.cell_center(
            self.world_row(side, row),
            col.min(self.cols.saturating_sub(1)),
        )
    }

    /// 世界坐标（XZ 平面）→ 格子。返回**世界行号**与列号。
    ///
    /// 这是 `cell_center` 的逆运算，也是布阵点击的唯一入口。
    /// 两个半场各用一套反算公式：河界是**间隙**而不是格子，用一条直线公式
    /// 统一映射的话，河带附近会算出一行"不存在的格子"，
    /// 点河面就意外上阵一尊——这种错不会 panic，只会让人觉得"点歪了也认"。
    ///
    /// 判定用 `round` 后回验：落在格子边缘 0.5 格内算命中，出界或落在河带返回 `None`。
    #[must_use]
    pub fn cell_at(&self, x: f32, z: f32) -> Option<(u8, u8)> {
        let col_f = x / CELL + (f32::from(self.cols) - 1.0) * 0.5;
        let col = col_f.round();
        if col < 0.0 || col > f32::from(self.cols.saturating_sub(1)) {
            return None;
        }
        if (col_f - col).abs() > 0.5 {
            return None;
        }

        let half_depth = self.depth() * 0.5;
        let per_side = self.rows_per_side();
        let last_row = f32::from(self.rows.saturating_sub(1));

        // 上半场（蓝方，z 为负）：从远端边线往里推 (r + 0.5) 格
        let up = (z + half_depth) / CELL - 0.5;
        let up_r = up.round();
        if up_r >= 0.0 && up_r <= f32::from(per_side.saturating_sub(1)) && (up - up_r).abs() <= 0.5
        {
            return Some((up_r as u8, col as u8));
        }

        // 下半场（红方，z 为正）：从近端边线往里推 (rows-1-r + 0.5) 格
        let down = last_row - ((half_depth - z) / CELL - 0.5);
        let down_r = down.round();
        if down_r >= f32::from(per_side) && down_r <= last_row && (down - down_r).abs() <= 0.5 {
            return Some((down_r as u8, col as u8));
        }

        None
    }

    /// 世界坐标 → **己方**相对行。敌方半场、河带、棋盘外一律 `None`。
    ///
    /// 布阵只能落在自己这半边（`docs/02 §7.1.2` 的整备约束）。
    /// 把"是不是己方"收进这里，点击处理就不必再记一次行号换算。
    #[must_use]
    pub fn player_cell_at(&self, x: f32, z: f32) -> Option<(u8, u8)> {
        let (world, col) = self.cell_at(x, z)?;
        let per_side = self.rows_per_side();
        if world < per_side {
            None
        } else {
            // `world_row` 是 `per_side + row`，所以减回去就是相对行
            Some((world - per_side, col))
        }
    }

    /// 行军目标：向河界推进一步，最多推进到自家河岸。
    ///
    /// "只在战斗时过界"的落地方式：整备阶段所有人站在 `seat()`；
    /// 开战时每人朝对面走一格，走到河岸为止——于是前沿两排会站到河上，
    /// 后排依次前压，整条阵线整体越过原来的分界线。
    /// 为什么不做逐次寻路：战斗是确定性的 ATB 结算，真正的位置推进
    /// 属于规则层（`docs/02 §7`），在表现层自己模拟位移只会造出第二套真相。
    pub fn march_target(&self, side: Side, row: u8, col: u8) -> Vec3 {
        let world = self.world_row(side, row);
        let next = match side {
            Side::Player => world.saturating_sub(1),
            Side::Enemy => (world + 1).min(self.rows.saturating_sub(1)),
        };
        let mut pos = self.cell_center(next, col.min(self.cols.saturating_sub(1)));
        // 停在自家河岸，不抢河心：两边都推进到河心会叠在同一个 z 上，
        // 俯视读起来像穿模，而不是"两军对峙"。
        let bank = RIVER * 0.35;
        pos.z = match side {
            Side::Player => pos.z.max(bank),
            Side::Enemy => pos.z.min(-bank),
        };
        pos
    }
}

/// 神祇根实体。部件通过 `ChildOf` 挂在它下面。
#[derive(Component)]
pub struct GodRoot {
    /// 对应 `GodEntry::id`。**不是 `Vec` 下标**——增删会让下标失效。
    pub id: u32,
}

/// 神祇部件。`Crown` 会随等级改变发光。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum GodPart {
    /// 躯干。
    Body,
    /// 头。
    Head,
    /// 冠：质变的视觉锚点。
    Crown,
}

/// 神祇三个部件的网格句柄。
///
/// 之前每次 `setup_board` 现算一份就够了；现在"打出"会在运行期随时生成模型，
/// 每上阵一尊都 `meshes.add` 一遍，`Assets<Mesh>` 里会累积一串没人引用的网格。
#[derive(Resource, Clone)]
pub(crate) struct GodAssets {
    pub(crate) body: Handle<Mesh>,
    pub(crate) head: Handle<Mesh>,
    pub(crate) crown: Handle<Mesh>,
}

/// 生成一尊神祇的表现体，返回根实体。
///
/// 起手阵容与"打出上阵"共用这一个函数。分开写两份的后果不是多几行代码，
/// 而是有一处加了新部件、另一处没加——玩家会看到两种长得不一样的神，
/// 而且只有其中一种会随等级发光。
pub(crate) fn spawn_god(
    commands: &mut Commands,
    assets: &GodAssets,
    materials: &mut Assets<StandardMaterial>,
    shape: &BoardShape,
    god: &GodEntry,
) -> Entity {
    let base = shape.seat(Side::Player, god.row, god.col);
    let color = god.pantheon.color;

    let root = commands
        .spawn((
            GodRoot { id: god.id },
            // 初始就按基准缩放：`apply_level_visuals` 只在 `Roster` 变化时跑，
            // 第一帧之前若不设，会闪一下"人跟格子一样高"的原尺寸。
            Transform::from_translation(base).with_scale(Vec3::splat(GOD_BASE_SCALE)),
            Visibility::default(),
        ))
        .id();

    // 躯干
    commands.spawn((
        Mesh3d(assets.body.clone()),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.7,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.65, 0.0),
        GodPart::Body,
        ChildOf(root),
    ));

    // 头
    commands.spawn((
        Mesh3d(assets.head.clone()),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.90, 0.82, 0.68),
            perceptual_roughness: 0.8,
            ..default()
        })),
        Transform::from_xyz(0.0, 1.58, 0.0),
        GodPart::Head,
        ChildOf(root),
    ));

    // 冠：唯一随等级发光的部件，作为"变强"的视觉锚点
    commands.spawn((
        Mesh3d(assets.crown.clone()),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.95, 0.84, 0.45),
            emissive: LinearRgba::rgb(0.0, 0.0, 0.0),
            perceptual_roughness: 0.3,
            ..default()
        })),
        Transform::from_xyz(0.0, 2.02, 0.0),
        GodPart::Crown,
        ChildOf(root),
    ));

    root
}

/// 己方格子。挂 `Pickable`，点击时由 `deploy.rs` 的 observer 接手。
///
/// 存的是**相对行**（0 = 贴河那一排），与 `BoardPos` 同一套，
/// 布阵逻辑不需要再减一次 `rows_per_side`。
#[derive(Component, Clone, Copy)]
pub struct CellTile {
    /// 相对行。
    pub row: u8,
    /// 列。
    pub col: u8,
}

/// 选中环。移动它表示当前选中的神祇。
#[derive(Component)]
pub struct SelectionRing;

/// 行军目标。挂上即表示"正在往这个坐标走"，走到了也不会自动摘——
/// 留着它反而有用：`march` 系统每帧只是在做一次"靠近"，无需状态机。
#[derive(Component)]
pub struct March(pub Vec3);

/// 行军速度（世界单位/秒）。一格 1.3 单位，约 0.4 秒一格——
/// 足够让玩家看清"他们冲出去了"，又不至于等它走完才开打。
const MARCH_SPEED: f32 = 3.2;

/// 棋盘插件。
pub struct BoardPlugin;

impl Plugin for BoardPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreStartup, (build_roster, build_shape))
            .add_systems(Startup, (apply_demo_levels, setup_board).chain())
            .add_systems(
                Update,
                (
                    handle_input,
                    apply_level_visuals,
                    update_selection_ring,
                    march,
                ),
            )
            // 开战才过界，收兵即回位。两条都挂在状态切换上，
            // 而不是"每帧比较当前状态"——后者在切状态那一帧之外也成立，
            // 会让手动拖动（以后的布阵功能）被系统悄悄拉回去。
            .add_systems(OnEnter(AppState::Battle), march_out)
            .add_systems(OnExit(AppState::Battle), march_home);
    }
}

fn build_roster(mut commands: Commands, data: Res<GameData>) {
    let roster = Roster::from_config(&data.config);
    println!(
        "上阵 {} 尊：{}",
        roster.gods.len(),
        roster
            .gods
            .iter()
            .map(|g| format!("{}({})", g.name, g.pantheon.id))
            .collect::<Vec<_>>()
            .join(" / ")
    );
    commands.insert_resource(roster);
}

fn build_shape(mut commands: Commands, data: Res<GameData>) {
    commands.insert_resource(BoardShape::from_config(&data.config));
}

/// 视觉验证入口：设 `TOG_DEMO_LEVELS=1` 时把每尊神依次摆到各质变节点
/// （1 / 100 / 200 / 300 / 500 / 999），一张截图即可对比全部档位。
///
/// 这不是调试残留——它是"质变是否可感知"这条验收标准的唯一可复现证据。
fn apply_demo_levels(mut roster: ResMut<Roster>, data: Res<GameData>) {
    if std::env::var("TOG_DEMO_LEVELS").is_err() {
        return;
    }
    let levels = demo_levels(&data.rules);
    for (i, god) in roster.gods.iter_mut().enumerate() {
        if let Some(level) = levels.get(i) {
            god.level = *level;
        }
    }
    println!("▶ 已应用 demo 等级：{levels:?}");
}

/// 依次取「基础档 + 每个质变节点的等级」，够摆满棋盘时截断。
fn demo_levels(rules: &Rules) -> Vec<u16> {
    let mut levels = vec![rules.level.range().min];
    levels.extend(rules.grades.tiers().iter().map(|t| t.level));
    levels
}

fn setup_board(
    mut commands: Commands,
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let width = shape.width();
    let depth = shape.depth();
    let per_side = shape.rows_per_side();

    // ① 底板：比棋盘大一圈，让"棋盘"有一块实体边界
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(width + 1.4, depth + 1.4))),
        MeshMaterial3d(materials.add(Color::srgb(0.045, 0.050, 0.070))),
        Transform::from_xyz(0.0, -0.03, 0.0),
    ));

    // ② 格子：一格一块薄板，板间留缝，缝隙本身就是格线。
    //
    // 为什么不用 gizmo / 细长立方体拼线：格子还要按阵营上色（红蓝双方），
    // 一块板同时解决"格线"和"阵营色"两件事，实体数还少一半。
    // 缝宽 8% 是下限：再窄，俯视 + 抗锯齿下格线会糊成一片，玩家数不清走了几格。
    let tile_mesh = meshes.add(Plane3d::default().mesh().size(CELL * 0.92, CELL * 0.92));
    let mut tile = |c: (f32, f32, f32)| {
        materials.add(StandardMaterial {
            base_color: Color::srgb(c.0, c.1, c.2),
            perceptual_roughness: 0.95,
            ..default()
        })
    };
    // 红 = 己方（近端），蓝 = 敌方（远端）。
    // 饱和度压得很低：棋盘是背景，抢了神像的颜色，玩家就更难靠颜色认阵营。
    let red_tile = tile((0.255, 0.115, 0.105));
    let blue_tile = tile((0.100, 0.135, 0.245));

    for row in 0..shape.rows {
        for col in 0..shape.cols {
            let pos = shape.cell_center(row, col);
            let mat = if row < per_side {
                blue_tile.clone()
            } else {
                red_tile.clone()
            };
            let tile = commands
                .spawn((
                    Mesh3d(tile_mesh.clone()),
                    MeshMaterial3d(mat),
                    Transform::from_xyz(pos.x, 0.0, pos.z),
                ))
                .id();
            // 只有己方格可拾取：敌方格能点但点了没语义，挂上去只会让
            // "为什么点敌人格子没反应"变成一个需要解释的问题。
            // 挂 `Pickable` 之后，UI 在上层会先吃掉点击，布阵不必自己判断"是不是点在面板上"。
            if row >= per_side {
                commands.entity(tile).insert((
                    CellTile {
                        row: row - per_side,
                        col,
                    },
                    Pickable::default(),
                ));
            }
        }
    }

    // ③ 河界：一条横贯棋盘的浅色带，两端各压一条岸线
    let river_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.26, 0.30),
        // 极轻的自发光：河面要比两侧的哑光格子"亮一档"，
        // 但别到 Bloom 的阈值——河发光会盖住站在河上的神像。
        emissive: LinearRgba::rgb(0.015, 0.035, 0.045),
        perceptual_roughness: 0.18,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(width + 1.4, RIVER))),
        MeshMaterial3d(river_mat),
        Transform::from_xyz(0.0, 0.002, 0.0),
    ));
    let bank_mat = materials.add(Color::srgb(0.58, 0.64, 0.70));
    for z in [-RIVER * 0.5, RIVER * 0.5] {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(width + 1.4, 0.02, 0.05))),
            MeshMaterial3d(bank_mat.clone()),
            Transform::from_xyz(0.0, 0.006, z),
        ));
    }

    // ④ 河心刻线：一排短横，等距横贯水面
    //
    // 为什么不写"楚河 / 汉界"四个字：`Text2d` 属于 sprite 的 2D 渲染路径，
    // 只由 Camera2d 的渲染图绘制，Camera3d 根本不画它（试过，画面上什么都不出现）。
    // 要在地面上写字得把字形烘成贴图做自定义材质，那是美术阶段的事。
    // 现在用一个等距刻线表达"这是一条界"，语义一样，成本差两个数量级。
    let dash_mesh = meshes.add(Cuboid::new(0.30, 0.01, 0.035));
    let dash_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.62, 0.72, 0.76),
        ..default()
    });
    let pitch = 0.52;
    let dashes = (width / pitch).floor() as i32;
    for i in 0..dashes {
        let x = (i as f32 - (dashes - 1) as f32 * 0.5) * pitch;
        commands.spawn((
            Mesh3d(dash_mesh.clone()),
            MeshMaterial3d(dash_mat.clone()),
            Transform::from_xyz(x, 0.010, 0.0),
        ));
    }

    // ⑤ 神祇。网格句柄缓存进资源：上阵时再用，不能每次都 `meshes.add`，
    //    否则买卖十几次之后 Assets 里堆着一串没人引用的网格。
    let assets = GodAssets {
        body: meshes.add(Cylinder::new(0.36, 1.3)),
        head: meshes.add(Sphere::new(0.28)),
        crown: meshes.add(Cone {
            radius: 0.24,
            height: 0.42,
        }),
    };
    for god in &roster.gods {
        spawn_god(&mut commands, &assets, &mut materials, &shape, god);
    }
    commands.insert_resource(assets);

    // ⑥ 选中环。Bevy 的 Torus 默认就平躺在 XZ 平面（轴沿 Y），
    // 不要再绕 X 轴转 90°——那样会把它立起来。
    commands.spawn((
        Mesh3d(meshes.add(Torus::new(0.32, 0.42))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.55, 0.85, 1.0),
            emissive: LinearRgba::rgb(0.35, 1.6, 2.6),
            ..default()
        })),
        Transform::from_translation(Vec3::new(0.0, 0.04, 0.0)),
        SelectionRing,
    ));

    println!(
        "棋盘就绪：{} 尊神祇，{}×{} = {} 格（每方 {}×{} = {} 格，中间一条河界）",
        roster.gods.len(),
        shape.rows,
        shape.cols,
        u16::from(shape.rows) * u16::from(shape.cols),
        per_side,
        shape.cols,
        u16::from(per_side) * u16::from(shape.cols)
    );
    println!(
        "操作：数字 1-{} 选择 / + - 调整等级 ±50 / Tab 跳到下一质变节点 / 空格 开战",
        roster.gods.len()
    );
}

/// 开战：全员向河界推进。敌方由 `state.rs` 生成时自带行军目标。
fn march_out(
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    roots: Query<(Entity, &GodRoot)>,
    mut commands: Commands,
) {
    for (entity, root) in &roots {
        if let Some(god) = roster.find(root.id).and_then(|i| roster.gods.get(i)) {
            commands.entity(entity).insert(March(shape.march_target(
                Side::Player,
                god.row,
                god.col,
            )));
        }
    }
}

/// 收兵：全部退回各自阵位。
fn march_home(
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    roots: Query<(Entity, &GodRoot)>,
    mut commands: Commands,
) {
    for (entity, root) in &roots {
        if let Some(god) = roster.find(root.id).and_then(|i| roster.gods.get(i)) {
            commands
                .entity(entity)
                .insert(March(shape.seat(Side::Player, god.row, god.col)));
        }
    }
}

/// 朝目标匀速靠近。用 `move_towards` 而不是 `lerp`：
/// 后者每帧按比例逼近，帧率一变速度就变，而且永远到不了终点。
fn march(time: Res<Time>, mut units: Query<(&March, &mut Transform)>) {
    let step = MARCH_SPEED * time.delta_secs();
    for (target, mut transform) in &mut units {
        transform.translation = transform.translation.move_towards(target.0, step);
    }
}

/// 输入处理。整备阶段唯一的可变入口。
fn handle_input(keys: Res<ButtonInput<KeyCode>>, mut roster: ResMut<Roster>, data: Res<GameData>) {
    let digit_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
    ];
    for (i, key) in digit_keys.iter().enumerate() {
        if keys.just_pressed(*key) && i < roster.gods.len() {
            roster.selected = i;
            if let Some(g) = roster.gods.get(i) {
                println!(
                    "选中 {}（{}系）Lv {} {} ×{:.2}",
                    g.name,
                    g.pantheon.name,
                    g.level,
                    data.rules.grades.name(g.level),
                    data.rules.level.mult(g.level)
                );
            }
        }
    }

    let i = roster.selected;
    if i >= roster.gods.len() {
        return;
    }

    let max_level = data.rules.level.range().max;
    if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
        let g = &mut roster.gods[i];
        g.level = g.level.saturating_add(50).min(max_level);
        report(g, &data.rules);
    }
    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
        let g = &mut roster.gods[i];
        g.level = g.level.saturating_sub(50).max(data.rules.level.range().min);
        report(g, &data.rules);
    }

    // 跳到下一个质变节点——用来快速验证各档视觉差异。
    // 用 Tab 而不是空格：空格是"推进阶段"（开战/继续），归状态机管。
    if keys.just_pressed(KeyCode::Tab) {
        let next = data
            .rules
            .grades
            .tiers()
            .iter()
            .map(|t| t.level)
            .find(|&lv| lv > roster.gods[i].level)
            .unwrap_or(data.rules.level.range().min);
        roster.gods[i].level = next;
        report(&roster.gods[i], &data.rules);
    }
}

fn report(g: &GodEntry, rules: &Rules) {
    println!(
        "  → {} Lv {:<3} {:<5} 倍率 ×{:.2}  词条槽 {}  原型 {}",
        g.name,
        g.level,
        rules.grades.name(g.level),
        rules.level.mult(g.level),
        rules.grades.tag_slots(g.level),
        g.proto.name()
    );
}

/// 质变档位的视觉阶梯（**表现参数**，不是平衡数值）。
///
/// 早期版本只改亮度，100/200/300 在 Bloom 下饱和成一片，看不出阶跃（docs/13 P1）。
/// 现在同时改**色相**：暗金 → 金 → 亮金 → 白金 → 青白 → 炽白。
/// 亮度表达"量变"，色相表达"质变"——两条信号同时给，才不会读成渐变。
const GRADE_GLOW: [f32; 6] = [0.0, 0.8, 1.8, 3.2, 4.8, 7.0];
const GRADE_TINT: [(f32, f32, f32); 6] = [
    (0.55, 0.38, 0.12),
    (0.85, 0.60, 0.20),
    (1.00, 0.78, 0.30),
    (1.00, 0.90, 0.55),
    (0.85, 0.95, 1.00),
    (1.00, 1.00, 1.00),
];

fn grade_visual(grades: &Grades, level: u16) -> (f32, f32, f32, f32) {
    let tier = grades.tier_index(level).min(GRADE_GLOW.len() - 1);
    let glow = GRADE_GLOW[tier];
    let (r, g, b) = GRADE_TINT[tier];
    (glow, r, g, b)
}

/// 等级 → 视觉。只在 `Roster` 变化时重算，避免每帧遍历。
///
/// 视觉规则（`docs/07 §9`）：
/// - 整体缩放随等级线性增长 1.0 → 1.35（连续，表示"量变"）
/// - 冠的发光按质变节点**阶跃**（离散，表示"质变"）
///
/// 这两条必须分开：如果发光也线性增长，玩家就分辨不出 99 级和 100 级的区别，
/// 而"100 级神格初显"正是第一个爽点。
///
/// `Query` 类型复杂是 Bevy 的常态——用 `Without` 断开两个查询的组件重叠，
/// 让调度器能证明它们可以并行。抽成 type alias 反而会藏掉这个关键信息。
#[allow(clippy::type_complexity)]
fn apply_level_visuals(
    roster: Res<Roster>,
    data: Res<GameData>,
    mut roots: Query<(Entity, &GodRoot, &mut Transform), (With<GodRoot>, Without<GodPart>)>,
    mut parts: Query<
        (&GodPart, &ChildOf, &mut MeshMaterial3d<StandardMaterial>),
        (With<GodPart>, Without<GodRoot>),
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !roster.is_changed() {
        return;
    }
    let max_level = f32::from(data.rules.level.range().max).max(1.0);

    // ① 根实体缩放，同时建立 实体 → 神祇 id 的映射，供部件反查
    let mut id_by_entity: HashMap<Entity, u32> = HashMap::new();
    for (entity, root, mut transform) in roots.iter_mut() {
        let Some(god) = roster.find(root.id).and_then(|i| roster.gods.get(i)) else {
            continue;
        };
        let t = f32::from(god.level) / max_level;
        transform.scale = Vec3::splat(GOD_BASE_SCALE * (1.0 + t * 0.35));
        id_by_entity.insert(entity, root.id);
    }

    // ② 冠的发光：按质变档位阶跃
    for (part, child_of, material_handle) in parts.iter_mut() {
        if *part != GodPart::Crown {
            continue;
        }
        let Some(&id) = id_by_entity.get(&child_of.0) else {
            continue;
        };
        let Some(god) = roster.find(id).and_then(|i| roster.gods.get(i)) else {
            continue;
        };
        let (glow, r, g, b) = grade_visual(&data.rules.grades, god.level);
        if let Some(mut material) = materials.get_mut(&material_handle.0) {
            material.emissive = LinearRgba::rgb(r * glow, g * glow, b * glow);
        }
    }
}

/// 选中环跟随。
fn update_selection_ring(
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    mut ring: Query<&mut Transform, With<SelectionRing>>,
) {
    if !roster.is_changed() {
        return;
    }
    let Some(god) = roster.gods.get(roster.selected) else {
        return;
    };
    let pos = shape.seat(Side::Player, god.row, god.col);
    for mut t in ring.iter_mut() {
        t.translation = Vec3::new(pos.x, 0.03, pos.z);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape() -> BoardShape {
        BoardShape { rows: 8, cols: 8 }
    }

    #[test]
    fn 每方三十二格() {
        let s = shape();
        assert_eq!(s.rows_per_side(), 4);
        assert_eq!(s.rows_per_side() * s.cols, 32);
    }

    /// 河界只在两个半场交界处撑开一格，别处行距必须严格等于 `CELL`。
    /// 这条断言守的是"格心不能靠累加算"：一旦有人把行距写成
    /// `(depth - RIVER) / rows`，河界那一段就会被均摊成微小偏移，
    /// 摆模型和画格子会开始差几毫米——肉眼看不出来，但拾取会错格。
    #[test]
    fn 河界只在一处撑开() {
        let s = shape();
        for row in 0..s.rows - 1 {
            let dz = (s.cell_center(row + 1, 0).z - s.cell_center(row, 0).z).abs();
            let expect = if row + 1 == s.rows_per_side() {
                CELL + RIVER
            } else {
                CELL
            };
            assert!(
                (dz - expect).abs() < 1e-4,
                "第 {row} 与 {} 行的间距是 {dz}，应为 {expect}",
                row + 1
            );
        }
    }

    #[test]
    fn 红蓝关于河心对称() {
        let s = shape();
        for row in 0..s.rows_per_side() {
            for col in 0..s.cols {
                let player = s.seat(Side::Player, row, col);
                let enemy = s.seat(Side::Enemy, row, col);
                assert!((player.x - enemy.x).abs() < 1e-6, "同相对行应在同一列");
                assert!(
                    (player.z + enemy.z).abs() < 1e-6,
                    "同相对行应关于河心镜像：{player:?} vs {enemy:?}"
                );
            }
        }
    }

    /// 前排（相对行 0）的格子边缘正好压在河岸上。
    #[test]
    fn 双方前排贴着河岸() {
        let s = shape();
        let gap = RIVER * 0.5 + CELL * 0.5;
        assert!((s.seat(Side::Player, 0, 0).z - gap).abs() < 1e-4);
        assert!((s.seat(Side::Enemy, 0, 0).z + gap).abs() < 1e-4);
    }

    /// 行军不越河心：两边前沿都停在自家岸一侧，中间留一条空带。
    #[test]
    fn 行军不越河心() {
        let s = shape();
        let limit = RIVER * 0.35;
        for row in 0..s.rows_per_side() {
            let player = s.march_target(Side::Player, row, 3);
            let enemy = s.march_target(Side::Enemy, row, 3);
            assert!(player.z >= limit - 1e-4, "红方第 {row} 行推到 {}", player.z);
            assert!(enemy.z <= -limit + 1e-4, "蓝方第 {row} 行推到 {}", enemy.z);
        }
    }

    /// 拾取必须与摆模型同源：每个格心反算回来必须还是它自己。
    /// 一旦两边各写一套公式，症状是"点右边的格子，人站到左边"——
    /// 而且只在河界附近偏，越靠边越明显。
    #[test]
    fn 格心反算回自己() {
        let s = shape();
        for world in 0..s.rows {
            for col in 0..s.cols {
                let p = s.cell_center(world, col);
                assert_eq!(
                    s.cell_at(p.x, p.z),
                    Some((world, col)),
                    "世界行 {world} 列 {col} 反算失败（格心 {p:?}）"
                );
            }
        }
    }

    /// 布阵只认己方半场；敌方格子在画面上点得到，但不该能往上放人。
    #[test]
    fn 只有己方半场能被点中() {
        let s = shape();
        for row in 0..s.rows_per_side() {
            for col in 0..s.cols {
                let mine = s.cell_center(s.world_row(Side::Player, row), col);
                assert_eq!(
                    s.player_cell_at(mine.x, mine.z),
                    Some((row, col)),
                    "己方相对行 {row} 列 {col}"
                );
                let theirs = s.cell_center(s.world_row(Side::Enemy, row), col);
                assert_eq!(
                    s.player_cell_at(theirs.x, theirs.z),
                    None,
                    "敌方相对行 {row} 列 {col} 不该可放置"
                );
            }
        }
    }

    /// 河带不是格子。如果反算用一条直线覆盖整块棋盘，
    /// 河心会被算成"第 4 行"，点水面就凭空上阵一尊。
    #[test]
    fn 河带与棋盘外不落格() {
        let s = shape();
        for z in [-0.30, -0.15, 0.0, 0.15, 0.30] {
            assert_eq!(s.cell_at(0.0, z), None, "河带 z={z} 不该命中");
        }
        let mid = s.cell_center(4, 4);
        assert_eq!(s.cell_at(mid.x, -s.depth()), None, "远端之外");
        assert_eq!(s.cell_at(mid.x, s.depth()), None, "近端之外");
        assert_eq!(s.cell_at(s.width(), mid.z), None, "右侧之外");
        assert_eq!(s.cell_at(-s.width(), mid.z), None, "左侧之外");
    }

    /// 格内偏移（不到半格）仍归本格——拾取不能要求点得正中。
    #[test]
    fn 格内偏移仍归属本格() {
        let s = shape();
        let p = s.cell_center(6, 4);
        // CELL = 1.3，半格 0.65；±0.6 还在格内
        for dx in [-0.6f32, -0.2, 0.2, 0.6] {
            for dz in [-0.6f32, 0.2, 0.6] {
                assert_eq!(
                    s.cell_at(p.x + dx, p.z + dz),
                    Some((6, 4)),
                    "偏移 ({dx}, {dz}) 应仍属本格"
                );
            }
        }
    }

    /// 行军只前进一步，且方向朝河。
    #[test]
    fn 行军只前进一步() {
        let s = shape();
        for row in 0..s.rows_per_side() {
            let seat = s.seat(Side::Player, row, 3).z;
            let target = s.march_target(Side::Player, row, 3).z;
            assert!(target < seat, "红方应朝 z 减小的方向推进");
            assert!(seat - target <= CELL + RIVER, "一步不该超过一格加河宽");
        }
    }
}
