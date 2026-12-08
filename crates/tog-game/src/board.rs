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
use crate::gear::WornGearVisual;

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

/// 演示阵容取哪一行。
///
/// 【S1】从"三系各取 Core + Support（3+3）"改成**整行 6 尊**（金）。
/// 理由是这一版的骨架要展示的东西变了：
///   · 五行羁绊有三档（3/5/7），而 3 个不同行各 2 尊**永远凑不出第一档**；
///   · 金行恰好六原型各一，演示阵就能同时展示"六种形状"与"羁绊 5 人档"。
/// 代价是看不到别的行——那属于 S2（108 入池）之后再做混编演示。
const ROSTER_PANTHEONS: [&str; 1] = ["Metal"];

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
    /// 是否中立（「江湖客」）。派生自配置的 `PantheonCfg::is_neutral`。
    ///
    /// **必须一起派生**：`PantheonView` 是 `RosterGod` 上携带的唯一"行身份"，
    /// 若它丢了这一位，游戏层就只能靠 `id == "Neutral"` 去猜，
    /// 而猜法在改名册时会静默失效——症状是中立卡忽然开始凑羁绊。
    pub is_neutral: bool,
}

impl PantheonView {
    /// 从配置构造。
    #[must_use]
    pub fn new(cfg: &PantheonCfg) -> Self {
        Self {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            color: pantheon_color(&cfg.id),
            is_neutral: cfg.is_neutral,
        }
    }
}

/// 五行配色。未知 id 回落为中性灰——宁可难看，也不要 panic。
///
/// 取的是传统五色的中间调（不取纯色）：金 = 赭白、木 = 青、水 = 玄、
/// 火 = 赤、土 = 黄。战场上六尊同色系单位要能互相分辨，所以明度拉开。
pub(crate) fn pantheon_color(id: &str) -> Color {
    match id {
        "Metal" => Color::srgb(0.78, 0.74, 0.62),
        "Wood" => Color::srgb(0.32, 0.68, 0.44),
        "Water" => Color::srgb(0.30, 0.52, 0.80),
        "Fire" => Color::srgb(0.82, 0.30, 0.24),
        "Earth" => Color::srgb(0.80, 0.64, 0.30),
        // 中立「江湖客」：墨灰。刻意**不在五行色环上**——
        // 卡面色带是玩家判断"这张属于哪一行"的第一眼依据，
        // 让它借用一个五行色（比如给个土黄）会直接导致误判。
        "Neutral" => Color::srgb(0.46, 0.47, 0.50),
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
    ///
    /// **这是派生量，不是独立状态**：它等于「香火折算的全队等级 + 同名卡加成」，
    /// 由 `run::apply_levels` 在每次结算后重算。直接写它只在两种情况下合法：
    /// 构造初始阵容，以及调试键（后者会被下一次结算覆盖回去，这是有意的）。
    pub level: u16,
    /// 同名卡已经转化的次数（本局）。
    ///
    /// 它才是"等级为什么比别人高"的**存储**，等级只是它的表现。
    /// 上限来自 `shop.ron` 的 `same_name_max_stacks`，叠满的那一张同时触发觉醒。
    ///
    /// **存储的正确位置是 [`MergeBook`]，不是这里**。这一份是镜像：撤下再上阵时
    /// 从账本读回。之所以不在 `GodEntry` 里单独维护，是因为"合成进度属于英雄，
    /// 不属于阵位"——单位会被撤下、换位、重上，进度不能跟着蒸发。
    /// 唯一合法的两个写入点是 `deploy::play_card`（合成）与上阵时从账本读回。
    pub merges: u8,
    /// 是否已觉醒（金身）。
    ///
    /// 与 [`GodEntry::merges`] 同源镜像，同样以 [`MergeBook`] 为准。
    /// 觉醒**只改面板**（开战时乘 `awake_pv_mult`），不改等级——等级是另一条成长线。
    pub awake: bool,
    /// 商店阶位 1..=6，与卡面上的阶位同源。
    ///
    /// 存在的理由不是显示，而是**合成的材料判定**：万象棋要求"名字 + 稀有度 + 形态"
    /// 三项全一致才能合。本作当前每尊神只有一种形态，两项校验恒真——但它是
    /// 为了将来加"同英雄不同形态/皮肤"时**当场拒绝**，而不是静默串味。
    pub rank: u8,
    /// 战技：这尊神"什么时候来一下"（`tog_core::Art`）。
    ///
    /// 与 `proto` 一样是**进战斗的第三样东西**：`proto` 决定属性怎么摊成形状，
    /// 战技决定这份属性按什么节拍花出去。没有它，同阶同原型的两位神
    /// （例如同为坦克的呼延灼与孟康）在战斗里逐位可互换——卡面是两个名字，打起来是同一个人。
    ///
    /// 从卡带进来，不从配置反查：`GodEntry` 是"上阵那一刻的镜像"，
    /// 反查要带 `CardPool`（一个 `Res`）进战斗装配，而那条路每多一个依赖，
    /// 装配函数就多一个可能为 `None` 的参数。
    pub art: tog_core::Art,
    /// 阵位行（**相对行**，0 = 己方最前排）。
    pub row: u8,
    /// 阵位列。
    pub col: u8,
    /// 是不是本行的「核心」（`factions.ron` 里 `role: Core` 的那一尊）。
    ///
    /// # 为什么要存成字段，而不是每次去配置里查
    ///
    /// 薪火的产出按"场上有没有核心"加成（`rooms.ron` 的 `ember_core_bonus`），
    /// 而它在整备时被问、也可能被每帧运行的自动路径问。去 `Vec<GodCfg>`
    /// （108 条）里按名字找一遍，是把一次字符串扫描塞进每帧的循环里。
    ///
    /// 更要紧的是：`GodEntry` 是"上阵那一刻的镜像"，卡上写的是"核心"，
    /// 而 `role` 在 `Card` 里已经被转成了中文（"核心"）。在构造时判一次、
    /// 存成 bool，就别有第二处需要知道 `"Core"` 这个字符串。
    pub is_core: bool,
}

/// 一次合成的身份指纹：**名字 + 阶位 + 原型**。
///
/// 对应万象棋材料判定的三要素（名字一致 / 稀有度一致 / 形态一致）。
/// 用结构体而不是拼字符串：拼串时漏一个字段不会报错，只会让两种不同的卡
/// 悄悄共用同一份进度——而症状是"我明明没合过这尊，它却自己觉醒了"。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MergeKey {
    /// 神名。
    pub name: String,
    /// 阶位（"稀有度"）。
    pub rank: u8,
    /// 属性原型（"形态"）。
    pub proto: ProtoKeyCfg,
}

impl MergeKey {
    /// 从名字 + 阶位 + 原型构造。
    #[must_use]
    pub fn of(name: &str, rank: u8, proto: ProtoKeyCfg) -> Self {
        Self {
            name: name.to_string(),
            rank,
            proto,
        }
    }
}

/// 一尊英雄的合成进度。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeState {
    /// 本局累计打出的同名卡张数。**第 1 张是本体，之后每一张都是一次合成。**
    ///
    /// 记"张数"而不是"合成次数"，是因为两者差一。只记合成次数的话，
    /// "撤下英雄、再打一张同名牌"这一步在账本里看起来和"第一次上阵"一模一样，
    /// 那张牌就白费了——而玩家没有理由认为换个位置要交一张牌。
    pub copies: u8,
    /// 是否已觉醒。
    pub awake: bool,
}

impl MergeState {
    /// 已完成几次合成（= 张数 − 1，第 1 张是本体）。
    #[must_use]
    pub fn merges(&self) -> u8 {
        self.copies.saturating_sub(1)
    }
}

/// 本局每尊英雄的合成进度账本。
///
/// # 为什么进度不挂在单位上
/// 阵位是可变的：撤下、换位、重上，一个单位能死好几次。而万象棋的规则要求
/// 材料卡**可分布在不同回合陆续打出**——进度必须跟着"这尊英雄"走，不是跟着
/// 它此刻站的那一格走。挂在单位上的话，玩家凑到 2/3 想换个前排位置，
/// 撤下再放回，进度归零，而画面上没有任何东西告诉他发生了这件事。
///
/// 这个缺陷在只有 2 次上限时还能忍（最多亏 8 级），到觉醒就必须修：
/// 三次合成白费等于一整条成长线被"换位"吃掉。
///
/// # 为什么放在 [`Roster`] 里而不是一个独立资源
/// 它和上阵名单是**同一份状态的两面**：名单回答"现在谁站在哪"，
/// 账本回答"这些神本局攒了多少"。放进独立资源，`play_card` 与
/// `apply_levels` 就都要多收一个参数，而其中一个忘了传不会有任何编译期提示。
/// 合在一起，`&mut Roster` 既改得出阵容，也读得到进度。
#[derive(Debug, Default)]
pub struct MergeBook {
    entries: HashMap<MergeKey, MergeState>,
    /// 距上一张锦囊已经累计了几次合成（0..`pact_need`）。
    ///
    /// # 为什么记在账本里
    ///
    /// 它和 `entries` 是同一件事的两个读数：一个是"这尊神合到第几级"，
    /// 一个是"这一局一共合了几次"。分成两个资源之后，
    /// `play_card` 里那三行（记进度、加计数、换锦囊）就会跨两个 `ResMut`，
    /// 而回滚路径只记得退第一个——症状是"牌没打出去，锦囊计数却涨了"。
    pact: u8,
}

impl MergeBook {
    /// 累计了几次合成（0..`pact_need`）。
    #[must_use]
    pub fn pact(&self) -> u8 {
        self.pact
    }

    /// 本局一共发生过几次合成。**不受 `pact` 清账影响**。
    ///
    /// # 为什么不能拿 `pact()` 当这个数
    ///
    /// `pact` 在换到锦囊时就扣掉了 `need`，所以它是"距离下一张锦囊还差几次"，
    /// 不是"这一局合过几次"。拿它判"玩家学会合成了没有"会得到一个荒谬的结论：
    /// 换到第一张锦囊的那一刻，玩家从"会合成"变回"没合过"，
    /// 教学货架于是在第 3 波又给他一张——而他已经合了三次。
    ///
    /// 教学货架（[`crate::cards::tutor_card`]）是它唯一的读者。
    #[must_use]
    pub fn merged_total(&self) -> u32 {
        self.entries.values().map(|s| u32::from(s.merges())).sum()
    }

    /// 记一次合成。
    ///
    /// **由调用方在"真的合成了"时调**，不在 [`Self::record_copy`] 内部自增：
    /// `record_copy` 也会被"打出本体"（第一张）调用，那不是合成。
    /// 让 `record_copy` 自己判断"这一张算不算合成"意味着它要知道
    /// 之前有几张——而那个数它已经算出来了，却没有地方返回。
    /// 调用方手里正好有前后两个 `merges()`，比较一次比多一个返回值清楚。
    pub fn bump_pact(&mut self) {
        self.pact = self.pact.saturating_add(1);
    }

    /// 够 `need` 次就扣掉并发一张锦囊，返回 `true`。
    ///
    /// # 为什么扣在"发牌那一刻"
    ///
    /// 满 `need` 时立刻在计数里清零、由调用方发牌，是同一件事拆成两处：
    /// 一旦调用方因为手牌满而没发出牌，计数已经清了，那一次合成白费。
    /// 扣在发牌成功的那一刻，最坏情况是"计数停在 need"等下一张合成，
    /// 而它下一条合成就会兑现。
    pub fn take_pact(&mut self, need: u8) -> bool {
        if need == 0 || self.pact < need {
            return false;
        }
        self.pact -= need;
        true
    }

    /// 查某尊英雄的进度。没记录过就是零。
    #[must_use]
    pub fn state(&self, key: &MergeKey) -> MergeState {
        self.entries.get(key).copied().unwrap_or_default()
    }

    /// 记录**打出了一张**同名卡。返回这一张之后的状态。
    ///
    /// `max` 是叠加上限（`same_name_max_stacks`）：合成次数达到它的那一次
    /// 同时点亮觉醒。`copies` 最多夹到 `max + 1`（本体 + 全部合成），
    /// 再打就只是"已满"，不 panic——一次数据异常不该让整局崩掉。
    pub fn record_copy(&mut self, key: MergeKey, max: u8) -> MergeState {
        let entry = self.entries.entry(key).or_default();
        entry.copies = entry.copies.saturating_add(1).min(max.saturating_add(1));
        if max > 0 && entry.merges() >= max {
            entry.awake = true;
        }
        *entry
    }

    /// 撤销一次 [`MergeBook::record_copy`]（上阵失败时用）。
    ///
    /// 不撤的话会出现"这张牌没打出去，却已经算过一次合成"——
    /// 玩家会把牌重试一次，然后发现进度凭空跳了两格。
    pub fn rollback_copy(&mut self, key: &MergeKey, max: u8) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        entry.copies = entry.copies.saturating_sub(1);
        // 觉醒是由次数推出来的，次数退回去了，标记也必须跟着退——
        // 否则会出现"人没上阵，金冠已经扣上"。
        entry.awake = max > 0 && entry.merges() >= max;
        let emptied = entry.copies == 0;
        if emptied {
            self.entries.remove(key);
        }
    }

    /// 已觉醒的尊数。战报与测试用。
    #[must_use]
    pub fn awake_count(&self) -> usize {
        self.entries.values().filter(|s| s.awake).count()
    }

    /// 重开一局时清空：进度属于"这一局的神有多强"，不是跨局遗产。
    pub fn clear(&mut self) {
        self.entries.clear();
        // 计数属于"这一局合了几次"，不是跨局遗产。漏了这一行，
        // 第二局开局就会带着上一局的 2/3，而玩家只会觉得"这局锦囊来得莫名地早"。
        self.pact = 0;
    }
}

/// 队伍状态。整备阶段唯一的可变输入。
///
/// # 容量为什么在 Roster 上
/// `rooms.board` 给的是几何（有没有格子），"还能不能再上一尊"这个判定
/// 属于阵容自己的不变量。放在资源里，测试可以构造一个容量 2 的 Roster 直接验证拒绝路径，
/// 不必拉起一个 App 读配置。
#[derive(Resource)]
pub struct Roster {
    /// 上阵神祇。
    pub gods: Vec<GodEntry>,
    /// 本局每尊英雄的合成进度。**比 `GodEntry::merges` 权威**。
    pub book: MergeBook,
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

    /// 某尊神的合成身份指纹（名字 + 阶位 + 原型）。
    #[must_use]
    pub fn merge_key(god: &GodEntry) -> MergeKey {
        MergeKey::of(&god.name, god.rank, god.proto)
    }

    /// 某尊神账本里的进度。**权威值**，`GodEntry::merges` 只是它的镜像。
    #[must_use]
    pub fn state_of(&self, god: &GodEntry) -> MergeState {
        self.book.state(&Self::merge_key(god))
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

    /// 改容量：**只改上限，不动在场单位**。
    ///
    /// 这是"人口可以被负修正减少"的落点。规则只有一条但很关键：
    /// 缩容量时**不踢人**——已经在场的单位不动，`has_room()` 自然为假，
    /// 玩家撤到不超编之前无法再上阵。
    ///
    /// 为什么不是"缩小时随机踢掉多出来的"：那会让玩家在某一帧里凭空少一个人，
    /// 而且找不到原因（`sync_roster_capacity` 的旧注释正是怕这个，
    /// 于是选择了"永不缩"，结果所有负修正静默失效）。
    pub fn set_capacity(&mut self, capacity: usize) {
        self.capacity = capacity;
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
    /// # 为什么开局是空棋盘
    /// 试玩版的第一分钟必须是玩家自己的决定：手里三张牌、棋盘空着、人口 3——
    /// "先上谁、站哪儿"是他要回答的第一个问题。原来的做法是系统先摆好三尊
    /// （`START_SEATS`），开局即满员，玩家能做的只剩"双击同名卡"：
    /// 布阵这一步被系统替他做完了，而他连"这里本来可以摆"都不知道。
    ///
    /// 卡不放进 `Roster`：起手卡组归手牌（`cards::init_cards`），
    /// 阵容只管"已经站在场上的"。两处各放一份就有两份真相，
    /// 而"手牌少了一张却没人说明"这类问题最难查。
    ///
    /// `TOG_DEMO_LEVELS` 下仍铺满六个阵位：那套开关的用途是
    /// "一张截图对比全部质变档位"，空棋盘会让它什么都拍不到。
    /// 这是唯一一处演示路径与试玩路径分叉的地方。
    ///
    /// # Panics
    /// 演示态下配置缺少三系阵营之一时 panic。这是启动期不变量：
    /// `Config::validate` 已保证 8 个阵营且各有 Core，走到这里缺失只可能是
    /// 有人改了 `ROSTER_PANTHEONS` 而没改配置。
    ///
    /// # 为什么棋手要从外面传进来
    /// 本函数以前自己 `Pilot::from_config(config)` 造一个**用完即弃**的棋手，
    /// 只为读一次 `deploy_cap`。那时 `Pilot` 资源在 `PreStartup` 由
    /// `init_cards` 插入，与 `build_roster` 同处一个调度、**没有先后约束**，
    /// 于是造第二个是最省事的写法。代价是同一帧里可能存在两个棋手：
    /// 一个给了容量、一个是之后真正的那个，而它们各自读过环境变量。
    /// 现在 `Pilot` 由 `main` 在构建 App 时插入（早于一切系统），
    /// 这里只借它一次。
    #[must_use]
    pub fn from_config(config: &Config, pilot: &crate::pilot::Pilot) -> Self {
        let demo = std::env::var("TOG_DEMO_LEVELS").is_ok();

        // 人口上限 = `Pilot::deploy_cap`——**唯一真源**。
        //
        // 以前这里自己算一遍（`min(等级表, max_deployed)`），于是"容量"有两个实现：
        // 装配时一份、升级时另一份，而两份都不认识天赋与铭文的修正。
        // 现在两边都调同一个函数，修正加进去之后不会出现"升级时涨了、重开又没了"。
        //
        // 演示态放开到几何上限：要给各质变档位各摆一尊。
        let capacity = if demo {
            usize::from(config.rooms.board.geometric_capacity())
        } else {
            usize::from(pilot.deploy_cap(config))
        };

        let mut roster = Self {
            gods: Vec::new(),
            book: MergeBook::default(),
            selected: 0,
            capacity,
            next_id: 0,
        };
        if demo {
            for ((name, pantheon, proto, rank, art), (row, col)) in
                demo_picks(config).into_iter().zip(ROSTER_SEATS)
            {
                // `demo_picks` 每行的第一尊就是 `god_by_role("Core")` 挑出来的，
                // 但这里仍按名字查一次配置：让"谁是核心"只有 `role` 一个真源，
                // 而不是"第一尊"这种只在这一个循环里成立的约定。
                let cfg = config
                    .factions
                    .pantheons
                    .iter()
                    .flat_map(|p| p.gods.iter())
                    .find(|g| g.name == name);
                let is_core = cfg.is_some_and(|g| g.role == "Core");
                roster.deploy(GodEntry {
                    id: 0,
                    name,
                    pantheon,
                    proto,
                    level: 1,
                    merges: 0,
                    awake: false,
                    rank,
                    art,
                    row,
                    col,
                    is_core,
                });
            }
        }
        roster
    }
}

/// 演示态的六尊：本行 Core + 其余五个原型各取一尊，按 `ROSTER_SEATS` 的楔形排开。
///
/// 阶位一起带上：合成的材料判定要看它（`MergeKey` 的三要素之一），
/// 而这张表已经是"这套阵容的身份表"，再单开一份映射迟早会漂。
///
/// # 为什么不再是"整行全上"
///
/// S1 那一行恰好 6 尊，`for god in &pantheon.gods` 与 6 个座位正好对齐。
/// S2 起一行 21 尊，同一个循环会产出 21 条，再与 `ROSTER_SEATS` 做 `zip`
/// ——`zip` 是**静默截断**的，多出来的 15 尊不会报错，只会没人知道它们被丢了。
/// 而"演示阵是不是六种形状"这件事，从此没有任何东西在保证。
///
/// 现在的取法把那个保证写回代码：Core 先占一席，剩下五席按
/// [`ProtoKeyCfg::ALL`] 逐原型取**本行最低阶**的一尊。
/// 取最低阶而不是最高阶，是因为演示阵代表的是开局那几回合的真实样子，
/// 而不是满级后的样子——拿五阶开局会让第一次看见这个界面的人误判节奏。
fn demo_picks(config: &Config) -> Vec<(String, PantheonView, ProtoKeyCfg, u8, tog_core::Art)> {
    let mut picks: Vec<(String, PantheonView, ProtoKeyCfg, u8, tog_core::Art)> = Vec::new();
    for id in ROSTER_PANTHEONS {
        let pantheon = config
            .factions
            .pantheons
            .iter()
            .find(|p| p.id == id)
            .unwrap_or_else(|| panic!("配置缺少行 {id}（检查 ROSTER_PANTHEONS 与 factions.ron）"));
        let core = pantheon
            .god_by_role("Core")
            .unwrap_or_else(|| panic!("行 {id} 没有 Core（check_factions 已验）"));
        picks.push((
            core.name.clone(),
            PantheonView::new(pantheon),
            core.proto,
            core.rank,
            core.art.to_art(),
        ));
        for proto in ProtoKeyCfg::ALL {
            if proto == core.proto {
                continue;
            }
            let Some(god) = pantheon
                .gods
                .iter()
                .filter(|g| g.proto == proto)
                .min_by_key(|g| g.rank)
            else {
                continue; // check_factions 已保证每行六原型各有一尊
            };
            picks.push((
                god.name.clone(),
                PantheonView::new(pantheon),
                god.proto,
                god.rank,
                god.art.to_art(),
            ));
        }
    }
    assert!(
        picks.len() <= ROSTER_SEATS.len(),
        "演示阵产出 {} 尊，超过 {} 个座位——zip 会静默丢掉多出来的",
        picks.len(),
        ROSTER_SEATS.len()
    );
    picks
}
#[cfg(test)]
impl Roster {
    /// 空阵容，供布阵逻辑的单测直接构造。生产路径只走 [`Roster::from_config`]。
    pub(crate) fn empty(capacity: usize) -> Self {
        Self {
            gods: Vec::new(),
            book: MergeBook::default(),
            selected: 0,
            capacity,
            next_id: 0,
        }
    }
}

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

    /// **规则层纵深 → 世界坐标**。这是"画面上站在哪"的唯一换算。
    ///
    /// # 为什么统一成 `per_side − front`（2026-12-07）
    ///
    /// `front` 是两根轴拼起来的一根连续轴：我方前排 0、敌方前排 1、敌方后排 3。
    /// 世界行号恰好也是连续的一根（0 = 远端底线 … rows−1 = 近端底线），
    /// 而两者的换算对**两方是同一个公式**：
    ///
    /// ```text
    /// 我方 row 2（front −2） → per_side + 2   （更靠后）
    /// 我方 row 0（front  0） → per_side       （贴河）
    /// 敌方 row 0（front  1） → per_side − 1   （贴河，另一侧）
    /// 敌方 row 2（front  3） → per_side − 3   （更远）
    /// ```
    ///
    /// 所以"近战冲过河"不需要任何特判：`front` 涨到 1 以上，世界行号自然
    /// 落进敌方半场。上一版在表现层模拟"向河推一格"（`march_target`），
    /// 那条路必然会与规则层各说各话——现在位置只有一个来源。
    ///
    /// 参数里没有 `side`：**换算对两方是同一个公式**（见上）。
    /// 留着它会让读者以为两侧有分支，而那个分支在这里不存在。
    pub fn front_seat(&self, front: i16, col: u8) -> Vec3 {
        let per_side = i16::from(self.rows_per_side());
        let last = i16::from(self.rows.saturating_sub(1));
        let world = (per_side - front).clamp(0, last);
        self.cell_center(world as u8, col.min(self.cols.saturating_sub(1)))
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
            // 身上画着哪几件装备。默认空，`sync_gear_visuals` 会在第一帧
            // 按 `GearPool` 补齐——上阵时已经穿着装备的那一尊不会裸着出现。
            WornGearVisual::default(),
            // 初始就按基准缩放：`apply_level_visuals` 只在 `Roster` 变化时跑，
            // 第一帧之前若不设，会闪一下"人跟格子一样高"的原尺寸。
            Transform::from_translation(base).with_scale(Vec3::splat(GOD_BASE_SCALE)),
            Visibility::default(),
        ))
        .id();

    // 躯干
    //
    // 三个部件的 `Pickable::IGNORE` 不是省事：网格拾取默认**所有网格都可拾取且遮挡**，
    // 于是站在格子上的神会把脚下的格子挡掉——点他身上什么都收不到，
    // 而"点单位 = 查看属性"这条规则就永远触发不了。让射线穿过去、落到格子上，
    // 点击语义就统一成"点格子"：左键放置/查看，右键拖拽换位/出售。
    commands.spawn((
        Mesh3d(assets.body.clone()),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.7,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.65, 0.0),
        GodPart::Body,
        Pickable::IGNORE,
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
        Pickable::IGNORE,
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
        Pickable::IGNORE,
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
                    // 选神用数字键 1–6，与三选一共用按键；它读的是 `Roster`，
                    // 而 `sync_roster_capacity` 写容量——两者必须在同一个集合里排队，
                    // 否则"按了没反应 / 按了选错人"只会以概率出现。
                    handle_input.in_set(crate::state::SimSet::Input),
                    apply_level_visuals,
                    update_selection_ring,
                    march,
                    // 阵亡倒下 → 化掉 → 下一波原位重生。与 `march` 同改
                    // `Transform`（一个转、一个平移），调度器会串行，
                    // 不存在"一边倒下一边被拉回阵位"的竞争。
                    animate_deaths,
                ),
            )
            // 收兵即回位。**没有**配套的"开战过界"：过界现在由规则层推进，
            // 表现层读 `Advance` 战报。挂在 OnExit 上而不是"每帧比较当前状态"，
            // 是为了让手动布阵（拖动）不被系统悄悄拉回去。
            .add_systems(OnExit(AppState::Battle), march_home);
    }
}

fn build_roster(mut commands: Commands, data: Res<GameData>, pilot: Res<crate::pilot::Pilot>) {
    let roster = Roster::from_config(&data.config, &pilot);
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

// 2026-12-07：`march_out`（开战时全场朝河推一格）已删除。
//
// 它原本是表现层对"位置推进"的**模拟**，而规则层一直没有位置概念。
// 射程上线后规则层有了 `Unit::front`，推进由 `Battle::step` 写入战报
//（`BattleEvent::Advance`），表现层照着播即可。
// 保留两个来源的后果不是报错，而是"画面上已经冲到河岸、规则上还在后排"——
// 两者各自都说得通，只有玩家看出来的那一下才露馅。
/// 躺下 / 站起的角速度（每秒插值比例）。
///
/// 7.0 是"0.15 秒倒下去"的手感：比一次出手（约 1 秒）短得多，
/// 但长到能看见过程——瞬间归位的话，玩家会分不清"倒下了"和"掉帧了"。
const DOWN_SPEED: f32 = 7.0;

/// 倒下用多久（秒）。与 [`DOWN_SPEED`] 同一个量级，但它是**阶段时长**：
/// 倒完才开始化掉，两段不能共用一个插值进度，否则模型会在还没躺平的时候
/// 就开始缩小，读起来像"被打飞了"而不是"倒下"。
const FALL_SECS: f32 = 0.22;

/// 倒完之后"化掉"用多久（秒）。
///
/// 与敌人的 `Dissolve`（0.45s）同量级，但**不共用实现**：那边是 despawn，
/// 这边只是把模型缩到零再隐藏。理由见 [`DeadGod`] 的注释。
const GONE_SECS: f32 = 0.34;

/// 化掉时向下沉多少（世界单位）。只缩不沉像"原地变小"，
/// 加一点下沉才读成"倒下、沉进地里"。
const SINK_DEPTH: f32 = 0.45;

/// 己方一尊神的阵亡表现。
///
/// # 三个动作，一条时间线
///
/// `0 → FALL_SECS` 倒下（绕 Z 轴 90°）；`FALL_SECS → +GONE_SECS` 缩小并下沉；
/// 之后 `Visibility::Hidden`，即玩家眼里的"销毁"。下一波开战前
/// （`BattleSession` 消失的那一帧）由 [`revive_gods`] 扶正、放回阵位、恢复可见。
///
/// # 为什么是隐藏而不是 despawn
///
/// `GodRoot` 是**局内实体**，不是每波重建的。装备外观、等级缩放、头顶牌
/// 三条链路都靠它当句柄；`despawn` 之后没有任何系统负责重建它——
/// 2026-12-08 上午那次事故（战死英雄从棋盘上永久消失）就是这么来的，
/// 规则层明明每波满血复活，画面上却少一个人。
/// 所以"销毁"只做到可见性这一层：玩家看到的东西一样没了，
/// 但句柄还在，复活不需要重建任何东西。
///
/// # 为什么记 `age` 和 `base`，不用 `Timer`
///
/// `age` 让这条动画能脱开 Bevy 单测（同 [`tilt`] 收 `dt` 的理由）；
/// `base` 是倒下瞬间的位置与缩放——每帧从 `Transform` 现算的话，
/// 下沉与缩小会**逐帧累积**，最后模型沉到棋盘外面去。
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct DeadGod {
    /// 进入阵亡表现后过了多久（秒）。
    age: f32,
    /// 倒下瞬间的位置。化掉阶段以它为基准，不读当前 `Transform`。
    base: Vec3,
    /// 倒下瞬间的缩放（含等级放大）。恢复时按等级重算，不用它。
    base_scale: f32,
}

/// 把模型放倒或扶正。用 `slerp` 而不是按欧拉角插值：后者在 ±π 附近会绕一圈，
/// 模型原地转一整圈才站起，看起来像卡住了。
///
/// `dt` 而不是 `&Time`：把"过了多久"变成入参，这条动画就能脱开 Bevy 单测——
/// 而"倒下必须恰好 90°"是一个可以直接断言的事实，不该只能靠截图认。
fn tilt(t: &mut Transform, down: bool, dt: f32) {
    let target = if down {
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
    } else {
        Quat::IDENTITY
    };
    let step = (dt * DOWN_SPEED).clamp(0.0, 1.0);
    t.rotation = t.rotation.slerp(target, step);
}

/// 阵亡表现第 `age` 秒的姿态：`(位置, 缩放, 是否已消失)`。
///
/// 抽成纯函数是为了让"到点必须消失"能被直接断言。这条动画只活
/// `FALL_SECS + GONE_SECS`（0.56 秒），截图撞不到，而"死了不消失"、
/// "尸体沉到棋盘外"这两个症状都只在实机上半秒内可见——
/// 与前 [`tilt`] 收 `dt` 是同一条理由：能脱开 Bevy 的规则才测得动。
///
/// `base` 是倒下瞬间的位置与缩放。**不读 `Transform` 的当前值**：
/// 每帧按当前值再插一次会逐帧累积，最后模型沉到棋盘外面去。
#[must_use]
fn death_pose(age: f32, base: Vec3, base_scale: f32) -> (Vec3, Vec3, bool) {
    if age <= FALL_SECS {
        return (base, Vec3::splat(base_scale), false);
    }
    let p = ((age - FALL_SECS) / GONE_SECS).clamp(0.0, 1.0);
    (
        base - Vec3::Y * (SINK_DEPTH * p),
        Vec3::splat(base_scale * (1.0 - p)),
        p >= 1.0,
    )
}

/// 阵亡 → 化掉 → 下一波原位重生。
///
/// # 为什么表现层要单独做这件事
///
/// 规则层每波都从 `Roster` 重建单位（等级、觉醒、装备、词条全部保留），
/// 所以"死亡"在数据上只属于一场战斗——下一波就是满血重生。
/// 但如果画面上什么都不发生，玩家读到的信息是"我的人明明还站着，
/// 却打不出伤害"，那会被归因成数值 bug，而不是"这一波打输了"。
/// **倒下 + 消失 + 复活是这个机制唯一的可观测面**。
///
/// # 死亡瞬间先掐掉动作
///
/// `March`（开战行军）与 `Lunge`（出手前冲）都会每帧直接写 `Transform`。
/// 不掐的话，一个死在半路上的单位会继续朝对面走——画面上就是
/// "尸体还在往前冲"，玩家会以为死亡判定没生效。规则层早在
/// `Battle::step` 里把死者从选靶与出手里剔掉了（`alive` 过滤），
/// 所以这里要做的只是**让表现跟上规则**。
///
/// # 为什么不改缩放以外的任何东西
/// `apply_level_visuals` 按 `roster.is_changed()` 管缩放（等级越高越大）。
/// 这里只在化掉阶段动 `scale`，复活时按等级重算一次再交还给它——
/// 两个系统同时改同一个字段，症状是"人一会儿大一会儿小"。
// 参数多、查询类型复杂，都是 Bevy 系统的常态：`Without` 用来断开
// "神祇根"与"敌方模型"两个查询的组件重叠，让调度器能证明它们可以并行。
// 抽成 `SystemParam` 反而会藏掉这一点，与 `vfx::play_events` 同一处理。
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn animate_deaths(
    session: Option<Res<crate::state::BattleSession>>,
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    data: Res<GameData>,
    time: Res<Time>,
    mut commands: Commands,
    mut gods: Query<
        (
            Entity,
            &GodRoot,
            &mut Transform,
            &mut Visibility,
            Option<&mut DeadGod>,
        ),
        Without<crate::enemy_preview::EnemyMarker>,
    >,
    mut enemies: Query<
        (&crate::enemy_preview::EnemyMarker, &mut Transform),
        (Without<GodRoot>, Without<DeadGod>),
    >,
) {
    let dt = time.delta_secs();
    let max_level = f32::from(data.rules.level.range().max).max(1.0);

    // 阵位下标 → 本波的单位 id → 它是否还活着。三跳都由 `BattleSession`
    // 的显式映射回答：`GodEntry::id` 是稳定身份，`player_ids` 是"第几尊"，
    // 拿任何一个去反推另一个都会在换位后出错。
    //
    // 没有战斗会话（整备期）时一律算活着——那是"还没开打"的诚实状态。
    let down_of = |id: u32| -> bool {
        session.as_ref().is_some_and(|s| {
            roster
                .find(id)
                .and_then(|i| s.player_ids.get(i).copied())
                .and_then(|uid| s.battle.units.iter().find(|u| u.id == uid))
                .is_some_and(|u| !u.alive)
        })
    };

    for (entity, root, mut t, mut vis, dead) in &mut gods {
        if down_of(root.id) {
            let (age, base, base_scale) = match dead {
                Some(mut d) => {
                    d.age += dt;
                    (d.age, d.base, d.base_scale)
                }
                None => {
                    // 第一次发现阵亡：掐掉行军与前冲，从当前站姿开始倒。
                    // `base` 记的是**这一刻**的位置——之后所有插值都以它为锚。
                    crate::vfx::cancel_motion(&mut commands, entity);
                    commands.entity(entity).remove::<March>();
                    let base = t.translation;
                    let base_scale = t.scale.x;
                    commands.entity(entity).insert(DeadGod {
                        age: 0.0,
                        base,
                        base_scale,
                    });
                    // 这一行是**验收面**：倒下的动画只有 0.5 秒，截图撞不到，
                    // 而"死了还站着"正是这一轮用户报的症状。日志能 grep。
                    println!(
                        "▶ 阵亡：{} 倒下 · {:.2}s 后消失 · 下一波原位复活",
                        god_name(&roster, root.id),
                        FALL_SECS + GONE_SECS
                    );
                    (0.0, base, base_scale)
                }
            };

            // ① 倒下：`tilt` 自己收敛到 90°，不需要按进度手算角度。
            tilt(&mut t, true, dt);

            // ② 化掉：缩小 + 下沉。姿态由 `death_pose` 这个纯函数给出，
            //    以 `base` 为锚而不是读当前值——否则每帧再乘一次 (1-p)，
            //    模型会指数级塌陷，最后一帧直接从棋盘上"弹"没。
            let (at, scale, gone) = death_pose(age, base, base_scale);
            t.translation = at;
            t.scale = scale;
            if gone {
                // 化完了：这一帧起"销毁"。实体留着（见 `DeadGod` 的注释），
                // 但不可见、不占屏幕。
                *vis = Visibility::Hidden;
            }
            continue;
        }

        // ── 活着（或整备期）──
        if dead.is_some() {
            // 复活：**下一波开战前**回到阵位、站直、按等级重新定尺寸。
            //
            // 位置不读"死在哪"，读布阵表（`home_seat`）——战斗里推进到哪、
            // 前冲到哪，都是这一场的事，跨回合不该继承。
            commands.entity(entity).remove::<DeadGod>();
            if let Some(home) = home_seat(&roster, &shape, root.id) {
                t.translation = home;
            }
            t.rotation = Quat::IDENTITY;
            let level = roster
                .find(root.id)
                .and_then(|i| roster.gods.get(i))
                .map_or(1.0, |g| f32::from(g.level));
            t.scale = Vec3::splat(GOD_BASE_SCALE * (1.0 + level / max_level * 0.35));
            println!(
                "▶ 复活：{} 站回阵位（Lv{:.0} · 满血）",
                god_name(&roster, root.id),
                level
            );
        } else {
            // 没死过也不该歪：收兵、复活、换阵容都走这一条，
            // 保证"只有 `DeadGod` 才允许躺着"。
            tilt(&mut t, false, dt);
        }
        *vis = Visibility::Visible;
    }

    // 敌方模型每场重新生成（`spawn_ready_enemies`），死亡由 `vfx` 的
    // `Dissolve` 收尾；这里只管"倒下"，不管销毁。
    let is_down = |uid: u32| {
        session.as_ref().is_some_and(|s| {
            s.battle
                .units
                .iter()
                .find(|u| u.id == uid)
                .is_some_and(|u| !u.alive)
        })
    };
    for (mark, mut t) in &mut enemies {
        tilt(&mut t, is_down(mark.0), dt);
    }
}

/// 一尊神在布阵表里的家。**收兵时唯一的位置来源**。
///
/// 不读战斗单位的位置：规则层允许它为了够不着目标往前推，那是这一场的事；
/// 布阵表里的 `row/col` 才是玩家亲手摆出来的阵型，跨回合不该被战斗改写。
#[must_use]
pub(crate) fn home_seat(roster: &Roster, shape: &BoardShape, id: u32) -> Option<Vec3> {
    let god = roster.find(id).and_then(|i| roster.gods.get(i))?;
    Some(shape.seat(Side::Player, god.row, god.col))
}

/// 神祇的显示名。查不到就报编号。
///
/// 日志里宁可见一个 `#7`，也不要因为少一个名字而整行不打印——
/// "阵亡/复活"这两行是这一轮唯一的验收面。
fn god_name(roster: &Roster, id: u32) -> String {
    roster
        .find(id)
        .and_then(|i| roster.gods.get(i))
        .map_or_else(|| format!("#{id}"), |g| g.name.clone())
}

/// 收兵：全部**立即**退回布阵时的阵位。
///
/// # 为什么是瞬移，不是走回去
///
/// 旧版只插一个 `March` 让模型慢慢走，结果有两处会把它带偏：
/// 尚未播完的 `Lunge` 每帧直接写 `Transform`，结束后还会插回过期的
/// `March(home)`；多个攻击交错时，"回家"与"探身"最终停在哪取决于时序。
/// 收兵是**状态切换**而不是战斗动作，落点必须一步到位：
/// 先掐掉动画，再把位置钉在 `home_seat`，并清空残留行军令。
fn march_home(
    roster: Res<Roster>,
    shape: Res<BoardShape>,
    mut roots: Query<(Entity, &GodRoot, &mut Transform)>,
    mut commands: Commands,
) {
    for (entity, root, mut transform) in &mut roots {
        let Some(home) = home_seat(&roster, &shape, root.id) else {
            continue;
        };
        crate::vfx::cancel_motion(&mut commands, entity);
        commands.entity(entity).remove::<March>();
        transform.translation = home;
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
fn handle_input(
    keys: Res<ButtonInput<KeyCode>>,
    mut roster: ResMut<Roster>,
    data: Res<GameData>,
    pilot: Res<crate::pilot::Pilot>,
) {
    // 天赋三选一占用着 1/2/3，而这里用 1–6 选神——必须让路。
    if crate::pilot::talent_locked(&pilot) {
        return;
    }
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
            if god.awake {
                // 金身：冠一律点亮成金色，压过等级档位的配色。
                //
                // 为什么不叠加到 `grade_visual` 上：觉醒是**另一条成长线**，
                // 不该被等级的颜色吃掉。两套信号抢同一块像素时，
                // 玩家只会看到"这个金冠好像比刚才亮了一点"，而不是"它觉醒了"。
                material.base_color = Color::srgb(1.00, 0.88, 0.52);
                material.emissive = LinearRgba::rgb(1.00, 0.76, 0.26);
            } else {
                material.base_color = Color::srgb(0.95, 0.84, 0.45);
                material.emissive = LinearRgba::rgb(r * glow, g * glow, b * glow);
            }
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
    use tog_core::combat::Unit;

    /// 起手必须是空棋盘，人口取棋手等级给的那个数。
    ///
    /// 这条钉的是试玩版的核心承诺：第一分钟的三步（布阵 → 合成 → 开战）
    /// 里，第一步是**玩家**做的。系统先摆好三尊的话，"布阵"就退化成了
    /// "双击手牌看它去哪"——而玩家连这里本来可以摆都不知道。
    ///
    /// 人口单独断言，是因为"空棋盘 + 容量 0"也能让上面那句通过，
    /// 而那样的开局是一张牌都打不出去。
    #[test]
    fn 起手是空棋盘且人口等于棋手等级() {
        let c =
            tog_config::Config::load_dir(&tog_config::Config::default_dir()).expect("配置应能加载");
        let roster = Roster::from_config(&c, &crate::pilot::Pilot::from_config(&c));
        assert!(
            roster.gods.is_empty(),
            "起手应当空棋盘，实际站着 {} 尊",
            roster.gods.len()
        );
        assert_eq!(
            roster.capacity,
            usize::from(c.pilot.level(1).deploy_cap),
            "起手人口应取棋手 Lv1 的 deploy_cap"
        );
        assert!(roster.capacity > 0, "容量为 0：一张牌都打不出去");
    }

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

    /// **规则位置的起点必须是座位本身**。
    ///
    /// 这条是"画面与规则只有一套位置"的守门测试：`front` 由 `row` 推出，
    /// 再换回世界坐标必须正好落回 `seat`。差一点点都不会报错，
    /// 只会让每个单位在开战瞬间"抖一下"或"站错半格"。
    #[test]
    fn 纵深起点与座位重合() {
        let s = shape();
        for row in 0..s.rows_per_side() {
            for col in 0..s.cols {
                let p = s.front_seat(Unit::front_of(Side::Player, row), col);
                let e = s.front_seat(Unit::front_of(Side::Enemy, row), col);
                assert!(
                    p.distance(s.seat(Side::Player, row, col)) < 1e-4,
                    "红方 row {row} col {col}"
                );
                assert!(
                    e.distance(s.seat(Side::Enemy, row, col)) < 1e-4,
                    "蓝方 row {row} col {col}"
                );
            }
        }
    }

    /// 推进一格 = 世界坐标正好走一格，方向朝对面。
    #[test]
    fn 推进一格正好一格深() {
        let s = shape();
        for row in 0..s.rows_per_side() {
            let seat = s.seat(Side::Player, row, 3);
            let front = Unit::front_of(Side::Player, row);
            let next = s.front_seat(front + Side::Player.forward(), 3);
            assert!(next.z < seat.z, "红方应朝 z 减小的方向推进");
            // 跨河的那一步是 `CELL + RIVER`：河界是格与格之间的**间隙**，
            // 不是一格（见 `cell_center` 的注释）。这不是误差，是地形。
            let step = seat.z - next.z;
            let cross = front == 0;
            let want = if cross { CELL + RIVER } else { CELL };
            assert!(
                (step - want).abs() < 1e-4,
                "row {row} 推进一格实际差 {step}，应为 {want}（跨河多一个河宽）"
            );
        }
    }

    /// 纵深极端值必须被钳在棋盘内：宁可站错一排，也不能把单位画到棋盘外面。
    #[test]
    fn 纵深极端值不出棋盘() {
        let s = shape();
        let far = s.front_seat(i16::from(s.rows) + 3, 3);
        assert!(
            (far.z - s.cell_center(0, 3).z).abs() < 1e-4,
            "推得太深应钳到远端底线（实际 z = {}）",
            far.z
        );
        let back = s.front_seat(-99, 3);
        assert!(
            (back.z - s.cell_center(s.rows - 1, 3).z).abs() < 1e-4,
            "退得太远应钳到近端底线（实际 z = {}）",
            back.z
        );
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

    fn god_at(id: u32, row: u8, col: u8) -> GodEntry {
        GodEntry {
            id,
            name: format!("试{id}"),
            pantheon: PantheonView {
                id: "Metal".to_string(),
                name: "金".to_string(),
                color: Color::WHITE,
                is_neutral: false,
            },
            proto: tog_config::combat::ProtoKeyCfg::Warrior,
            level: 1,
            merges: 0,
            awake: false,
            rank: 1,
            art: tog_core::Art::Cleave,
            row,
            col,
            // 夹具默认不是核心：薪火的核心加成是**可选**的一层，
            // 让它默认关掉，测试里要验它时各自显式打开。
            is_core: false,
        }
    }

    /// **缩上限不踢人**：容量可以因为棋手/铭文的负修正变小，但已在场的单位不动。
    ///
    /// `sync_roster_capacity` 原来只放大，理由是"不能凭空少一个人"。担心是对的，
    /// 结论错了：只放大等于让所有负修正静默失效（`docs/19 §12.6`）。
    /// 正确的行为是——改上限、不动人、超编时禁止继续上阵。
    #[test]
    fn 容量缩小时不踢人但禁止再上阵() {
        let mut roster = Roster::empty(3);
        for (i, (row, col)) in [(0, 3), (0, 4), (1, 2)].into_iter().enumerate() {
            let id = u32::try_from(i).unwrap();
            assert!(roster.deploy(god_at(id, row, col)).is_some());
        }
        assert!(!roster.has_room(), "三尊上满后不该还有空位");

        roster.set_capacity(2);
        assert_eq!(roster.gods.len(), 3, "缩容量不得把单位踢下去");
        assert!(!roster.has_room(), "超编时应禁止继续上阵，而不是允许再上");
    }

    /// 容量能到 9，而棋盘只有 8 列——**同列重叠从"选择"变成"算术"**。
    ///
    /// 这是人口超过列数后唯一新增的战术层：9 尊里必有两尊共列，
    /// 而 `pick_target` 是按列选目标的，所以"集火"从此不可避免。
    /// 这条测试钉的是这个前提本身（8 列 < 9 尊），不是散列算法。
    #[test]
    fn 九尊在八列上必有一列两人() {
        let s = shape();
        assert_eq!(s.cols, 8);
        let mut roster = Roster::empty(9);
        // 前排铺满 8 列，再在最后一列叠一尊。
        for col in 0..8u8 {
            let id = u32::from(col);
            assert!(roster.deploy(god_at(id, 0, col)).is_some());
        }
        assert!(
            roster.deploy(god_at(99, 1, 7)).is_some(),
            "容量 9 时第九尊必须放得下"
        );
        let stacked = roster.gods.iter().filter(|g| g.col == 7).count();
        assert_eq!(
            stacked, 2,
            "9 尊在 8 列上必然有一列两人——同列集火从此不可避免"
        );
    }

    /// 合成契约：攒 3 次换 1 张，不够时不扣。
    ///
    /// 两个方向都要钉住：
    ///   · 不够就扣 → 玩家白丢两次合成，而手里没有锦囊；
    ///   · 够了不扣 → 一次合成换出很多张，锦囊变成流水。
    #[test]
    fn 合成三次换一张锦囊且不够时不扣() {
        let mut book = MergeBook::default();
        assert_eq!(book.pact(), 0, "开局计数应当是 0");

        book.bump_pact();
        book.bump_pact();
        assert!(!book.take_pact(3), "两次合成不够");
        assert_eq!(book.pact(), 2, "不够的时候不许扣");

        book.bump_pact();
        assert!(book.take_pact(3), "第三次够了");
        assert_eq!(book.pact(), 0, "扣掉 3 次之后清零");

        // 清账本要连计数一起清：漏了这一行，第二局开局会带着上一局的 2/3。
        book.bump_pact();
        book.clear();
        assert_eq!(book.pact(), 0, "重开一局要清零");
    }

    /// 倒下恰好 90°，站起回到原来的朝向。
    ///
    /// 钉两件事：① 角度不是"差不多躺下"，而是绕 Z 轴 π/2；
    /// ② 扶正之后 `rotation` 必须精确回到单位四元数——留一点残余角的话，
    /// 每打一场就多歪一点，十场之后英雄会斜着站在棋盘上。
    #[test]
    fn 倒下九十度且能站直() {
        let mut t = Transform::IDENTITY;
        // dt 给足（10 秒），`slerp` 的步长被 clamp 到 1，一步到位。
        tilt(&mut t, true, 10.0);
        let angle = t.rotation.to_euler(EulerRot::XYZ).2.abs();
        assert!(
            (angle - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "倒下应当是 90°，实际 {angle}"
        );

        tilt(&mut t, false, 10.0);
        assert!(
            t.rotation.angle_between(Quat::IDENTITY) < 1e-4,
            "站起必须回到原朝向，不能留下残余角"
        );
    }

    /// 同一帧连调两次不会越转越多：`slerp` 的目标是绝对朝向，不是增量。
    #[test]
    fn 重复倒下不会转过头() {
        let mut t = Transform::IDENTITY;
        for _ in 0..5 {
            tilt(&mut t, true, 10.0);
        }
        let angle = t.rotation.to_euler(EulerRot::XYZ).2.abs();
        assert!((angle - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    }

    /// 阵亡姿态三段：先倒（位置不动）→ 再沉（缩放到 0）→ 到点消失。
    ///
    /// 这条动画只活 0.56 秒，截图撞不到；而用户报的症状恰恰是
    /// "死了还站着、还在挨打"。把姿态抽成纯函数之后，"到点必须消失"
    /// 才是一个可以直接断言的事实。
    #[test]
    fn 阵亡姿态先倒再沉最后消失() {
        let base = Vec3::new(1.0, 0.0, 2.0);
        let s = 0.45;

        let (at, scale, gone) = death_pose(0.0, base, s);
        assert_eq!(at, base, "刚倒下时位置不该动");
        assert!(!gone, "刚倒下不能立刻消失");
        assert!((scale.x - s).abs() < 1e-6, "还没开始缩");

        let (at, scale, gone) = death_pose(FALL_SECS + GONE_SECS * 0.5, base, s);
        assert!(at.y < base.y, "后半段要往下沉");
        assert!(
            (scale.x - s * 0.5).abs() < 1e-3,
            "半程应当缩到一半，实得 {}",
            scale.x
        );
        assert!(!gone, "半程不能消失");

        let (at, scale, gone) = death_pose(FALL_SECS + GONE_SECS, base, s);
        assert!(gone, "到点必须消失");
        assert!(scale.x.abs() < 1e-6, "消失前要缩到 0");
        assert!(
            (at.y - (base.y - SINK_DEPTH)).abs() < 1e-6,
            "下沉是有限的一小段，不是每帧累加"
        );

        // 超时之后再问一次：姿态必须钉在终点，不能继续往下沉。
        let (late, late_scale, late_gone) = death_pose(FALL_SECS + GONE_SECS * 5.0, base, s);
        assert!(late_gone);
        assert!((late.y - at.y).abs() < 1e-6, "超时后位置必须钉住");
        assert!(late_scale.x.abs() < 1e-6);
    }

    /// 收兵落点只认布阵表：战斗里推进到哪、攻击前冲到哪，都不参与。
    #[test]
    fn 收兵落点是布阵时的阵位而不是战斗位置() {
        let s = shape();
        let mut roster = Roster::empty(3);
        let first = roster.deploy(god_at(1, 0, 3)).expect("第一尊上阵");
        let second = roster.deploy(god_at(2, 1, 5)).expect("第二尊上阵");
        assert_eq!(
            home_seat(&roster, &s, first),
            Some(s.seat(Side::Player, 0, 3))
        );
        assert_eq!(
            home_seat(&roster, &s, second),
            Some(s.seat(Side::Player, 1, 5))
        );
        assert_eq!(home_seat(&roster, &s, 999), None, "没有这个 id 就不动");
    }
}
