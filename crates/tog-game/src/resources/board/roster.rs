//! 队伍状态：现在谁站在哪、还能不能再上一尊。
//!
//! 这是**唯一**能改 [`Roster::gods`] 的地方（`deploy` / `undeploy`），
//! 也是容量判定的唯一真源（[`Roster::capacity_for`]）。
//!
//! 它不认识演示态：`pinned` 那个位是装配时**写进来**的，不是它去读的。
//! 两处各读一次环境变量的写法迟早会有一处漏改，症状是面板写着「全队 6/3」
//! 而撤下那条路早就没了。

use bevy::prelude::*;
use tog_config::Config;

use super::{GodEntry, MergeBook, MergeKey, MergeState};

/// 上阵六尊的阵位，`(相对行, 列)`。
///
/// 形状是**楔形**：前排两人夹住中轴（列 3、4），中排向两翼张开（列 2、5），
/// 后排再收回中轴。为什么不用"前排三连"：
/// 8 列宽的棋盘上，三尊并排必然偏半格（中轴落在列 3 与 4 之间），
/// 整支队伍会在视觉上向左或向右歪，玩家会读成"我摆歪了"。
/// 两人一组天然对称，八个格子怎么摆都不会偏。
pub(crate) const ROSTER_SEATS: [(u8, u8); 6] = [(0, 3), (0, 4), (1, 2), (1, 5), (2, 3), (2, 4)];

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
    /// 容量是否被**演示阵容**钉住。
    ///
    /// # 为什么容量需要一个"钉住"位
    ///
    /// 演示态（`TOG_DEMO_LEVELS`）要在开局铺满六尊，好让一张截图同时拍到
    /// 六个质变档位；试玩态开局是空棋盘、容量 3。于是"容量是多少"有两条来路，
    /// 而 `sync_roster_capacity` 每帧都会按棋手等级重算一次——它不知道演示态，
    /// 第一帧就把 6 压回 3，面板写着「全队 6/3」、日志写着「撤到 3 以内前无法
    /// 再上阵」，而撤下这条路早在"上阵是承诺"那次改动里就没了。
    ///
    /// 所以演示态的容量不是"算出来的"，是"钉住的"：装配时定下来，之后不动。
    /// 这个位是**唯一的**演示态判据，`sync_roster_capacity` 读它而不是自己
    /// 再读一次环境变量——两处读环境变量的写法迟早会有一处漏改。
    pinned: bool,
    /// 下一个可用 id。
    next_id: u32,
}

impl Roster {
    /// 空名单加给定上限。**唯一的构造入口**，其余（`from_config` / `empty`）都走它。
    ///
    /// `pinned` 由调用方决定：装配演示阵容时是 `true`，试玩时是 `false`。
    /// 之所以不收 `Config` 而收算好的容量，是为了让容量只在一个地方算出来
    /// ——[`Self::capacity_for`]。
    pub(super) fn new(capacity: usize, pinned: bool) -> Self {
        Self {
            gods: Vec::new(),
            book: MergeBook::default(),
            selected: 0,
            capacity,
            pinned,
            next_id: 0,
        }
    }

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

    /// 容量是否被演示阵容钉住。钉住时 `sync_roster_capacity` 不许改它。
    #[must_use]
    pub fn pinned_capacity(&self) -> bool {
        self.pinned
    }

    /// 这一局的人口上限。**唯一真源**：装配（`Roster::from_config`）与每帧
    /// 同步（`sync_roster_capacity`）都调它。
    ///
    /// # 为什么必须收成一个函数
    ///
    /// 两处各算一遍的代价不是"算得不一样"，而是**只有一处知道演示态**：
    /// 装配那边按几何上限铺了六尊，同步那边按棋手等级把上限压回 3，
    /// 于是面板自相矛盾（「全队 6/3」）。这类"同一个量有两个实现"的缺陷
    /// 在本仓库已经出过两次（`deploy_cap` 的 min(等级表, max_deployed)、
    /// 等级的两个口径），症状都是"某一处显示的数字和另一处对不上"。
    ///
    /// # 演示态为什么是阵位数而不是几何上限
    ///
    /// 演示阵容就是 [`ROSTER_SEATS`] 这几尊，容量跟着它走才是"刚好满编"。
    /// 用几何上限（`rows/2 × cols` = 32）会显示「全队 6/32」——数字不矛盾，
    /// 但它承诺了一个这套阵容永远填不满的上限，而截图要的是"满编的一队"。
    #[must_use]
    pub fn capacity_for(config: &Config, pilot: &crate::pilot::Pilot, pinned: bool) -> usize {
        if pinned {
            return ROSTER_SEATS.len();
        }
        usize::from(pilot.deploy_cap(config))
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

#[cfg(test)]
impl Roster {
    /// 空阵容，供布阵逻辑的单测直接构造。生产路径只走 `Roster::from_config`。
    pub(crate) fn empty(capacity: usize) -> Self {
        // 测试自己给的容量就是它想要的上限：不许被演示态或棋手等级改写。
        Self::new(capacity, true)
    }
}
