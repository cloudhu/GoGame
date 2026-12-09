//! 棋盘域的运行期状态：谁在场上、棋盘多大、模型句柄。
//!
//! # 这个文件里没有“实体”
//!
//! ECS 的实体是 `Entity(u64)`，它自己不携带任何字段——区分两尊神的不是
//! 不同的结构体，而是挂在它们身上的**组件组合**（见 `components::god`）。
//! 所以原来那个叫 `entities` 的文件夹没有了：名字说“实体”，装的却全是
//! `#[derive(Resource)]` 和值对象，只会让人以为“实体是这里的结构体”。
//!
//! # 数据所有权
//!
//! - `tog-core` 持有规则真值（等级、血量、战报）；
//! - 本模块持有**表现状态**（格坐标、选中态、模型句柄）；
//! - 两边用 [`GodEntry::id`] 对齐，World 里的 `GodRoot` 只是它的视图。
//!
//! 每帧推进不在这里，见 `systems::board` / `systems::lifecycle`。

use bevy::prelude::*;
use std::collections::HashMap;
use tog_config::Config;
use tog_config::combat::ProtoKeyCfg;
use tog_config::factions::PantheonCfg;
use tog_core::combat::Side;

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

    /// 这一局是不是**演示阵容**（`TOG_DEMO_LEVELS`）。
    ///
    /// 只有两处需要问它：装配（决定铺不铺满、容量钉不钉住）与启动横幅
    /// （决定"人口上限"报哪个数）。两者都往下走 [`Self::capacity_for`]，
    /// 所以判据本身仍然只有一份。
    #[must_use]
    pub fn demo_pinned() -> bool {
        std::env::var("TOG_DEMO_LEVELS").is_ok()
    }

    /// 这一局的人口上限。**唯一真源**：装配（[`Self::from_config`]）与每帧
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
        let demo = Self::demo_pinned();

        // 人口上限 = `Roster::capacity_for`——**唯一真源**。
        //
        // 以前这里自己算一遍（`min(等级表, max_deployed)`），于是"容量"有两个实现：
        // 装配时一份、升级时另一份，而两份都不认识天赋与铭文的修正。
        // 现在两边都调同一个函数，修正加进去之后不会出现"升级时涨了、重开又没了"。
        //
        // 演示态**钉住**：装配时按阵位数定下来，之后 `sync_roster_capacity`
        // 不再动它。曾经这里给的是几何上限（32），而同步那边按棋手等级压回 3，
        // 于是开局第一帧面板就写着「全队 6/3」（2026-12-09 用户报的"超过人口限制"）。
        let capacity = Self::capacity_for(config, pilot, demo);

        let mut roster = Self {
            gods: Vec::new(),
            book: MergeBook::default(),
            selected: 0,
            capacity,
            pinned: demo,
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
            // 测试自己给的容量就是它想要的上限：不许被演示态或棋手等级改写。
            pinned: true,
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
    pub(crate) fn from_config(config: &Config) -> Self {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systems::lifecycle::home_seat;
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

    /// 演示阵容的容量必须等于它自己的人数。
    ///
    /// # 这条钉的是「全队 6/3」
    ///
    /// 装配那边按阵位数铺满六尊（演示态要给每个质变档位各摆一尊），
    /// `sync_roster_capacity` 那边按棋手等级把上限压回 3——同一个量两个实现，
    /// 开局第一帧面板就自相矛盾，日志还写着"撤到 3 以内前无法再上阵"，
    /// 而"撤下"这条路在"上阵是承诺"那次改动之后已经不存在了。
    ///
    /// 顺带钉住试玩态的口径没被演示分支带偏：不钉住时仍然读棋手等级。
    #[test]
    fn 演示阵容的容量等于阵位数() {
        let data = crate::data::GameData::load().expect("测试要能读到 config 目录");
        let pilot = crate::pilot::Pilot::from_config(&data.config);
        assert_eq!(
            Roster::capacity_for(&data.config, &pilot, true),
            ROSTER_SEATS.len(),
            "演示态容量必须等于它自己铺的阵位数，否则 n/cap 会出现 n > cap"
        );
        assert_eq!(
            Roster::capacity_for(&data.config, &pilot, false),
            usize::from(pilot.deploy_cap(&data.config)),
            "试玩态的容量仍由棋手等级（含天赋与铭文修正）决定"
        );
        // 测试夹具给多少就是多少：`empty` 必须钉住，否则它会跟着棋手等级漂。
        assert!(Roster::empty(3).pinned_capacity());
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
