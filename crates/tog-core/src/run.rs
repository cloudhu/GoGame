//! 单局推进：房 → 波 → 香火 → 等级。
//!
//! # 为什么这一层必须在规则层
//! 在这之前，"一局"只是同一场战斗重复播放：敌人按 `team_pv` 挑最接近的房间，
//! 而玩家没有任何变强的途径——`=` / `Tab` 是调试键，香火在核心层零命中。
//! 于是"再打一场"和"刚才那场"完全一样，**没有推进，就没有局**。
//!
//! 这一层把三件事变成纯函数：
//! 1. **当前该打哪一波**（由一份预先排好的 [`WaveSpec`] 序列回答）
//! 2. **赢了之后队伍到几级**（香火累积 → [`XpCurve`] → 等级）
//! 3. **什么时候算结束**（最后一波赢 = 通关，任何一波输 = 止步）
//!
//! # 香火买的是"全队等级"，不是"某个神的等级"
//! 这是个刻意的口径决定，理由在数值上是硬的：战斗层的团队战力用
//! `100 × 平均倍率 × 余量`，若香火只升一个人，平均倍率几乎不动——
//! 六人队里把主 C 从 1 级推到 300 级，团队倍率只从 1.00 到 1.57，
//! 而敌人从 100 涨到 830。**集中投资在平均口径下天然无效**，
//! 留着它只会制造一个"看起来能选、实际没有收益"的假选择。
//! 全队共享等级让 `58,305 香火 = 全队 300 级`，与 `docs/06` 的
//! 「纯香火上限 300 级」是同一个数，两处终于对得上。
//!
//! # 为什么不在这里读配置
//! 本 crate 零外部依赖，也不认识 `Config`。波次序列由调用方装配好传进来，
//! 于是单测可以直接构造三波、五波的序列，不必拉起一个 8 个 `.ron` 的配置树。

use crate::level::{LevelCurve, XpCurve};

/// 房间类型。只保留 Demo 需要的三种，`shop` / `event` 这类非战斗房
/// 不会进 [`WaveSpec`] 序列——它们没有战斗，也就没有"这一波"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomKind {
    /// 普通战斗房。
    Battle,
    /// 精英房：个体更强、波数更少。
    Elite,
    /// BOSS 房。
    Boss,
}

impl RoomKind {
    /// 战报里用的中文名。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Battle => "战斗",
            Self::Elite => "精英",
            Self::Boss => "BOSS",
        }
    }
}

/// 一局里的一个战斗波次。
///
/// 这是 `rooms.ron`（几房几波）、`enemies.ron`（每房敌人战力）、
/// `economy.ron`（每波香火）三张表在**装配后**的产物。
/// 装配完之后，推进逻辑不再需要配置：一局就是一条定长的序列。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveSpec {
    /// 房号，1 起。
    pub room: u8,
    /// 房型。
    pub kind: RoomKind,
    /// 本房内第几波，1 起。
    pub index: u8,
    /// 本房共几波。
    pub total: u8,
    /// 本波敌人总战力。
    pub enemy_pv: u32,
    /// 打赢这一波给的香火。
    pub faith: u32,
}

/// 一局的结局。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Outcome {
    /// 还在打。
    #[default]
    Playing,
    /// 最后一波打赢了。
    Cleared,
    /// 某一波输了。
    Defeated,
}

/// 一次结算的结果。给表现层用，规则层不关心它被怎么显示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// 本波给的香火。
    pub faith_gained: u64,
    /// 结算前的全队等级。
    pub level_before: u16,
    /// 结算后的全队等级。
    pub level_after: u16,
    /// 结算后剩下的棋手血量。
    ///
    /// 血量的**扣减**不在这里做：挨多少伤是战斗结果（敌方剩多少血）的函数，
    /// 而 `Run` 看不见 `Battle`。调用方先 [`Run::hurt`] 再 `settle`，
    /// 这里只把结果读出来给界面。分成两步会多一个"忘了扣"的机会，
    /// 所以结算单上那行伤害由 [`Step::damage`] 记着——两边对得上才发得出去。
    pub life_left: u32,
    /// 这一波扣掉了多少血（赢了恒为 0）。
    pub damage: u32,
    /// 如果这一波打完了整房，返回那间的房号。
    ///
    /// **只在换房的那一刻为 `Some`**：表现层拿它决定"要不要弹一次房通关"，
    /// 而不用自己记"上一波是不是最后一波"——那种记忆迟早与实际推进错位一帧。
    pub room_cleared: Option<u8>,
    /// 结算后的结局。
    pub outcome: Outcome,
    /// 结算后的剩余神火。
    pub flame_left: u8,
    /// 这一波是"输了但有神火，退回本房第一波重打"。
    ///
    /// 表现层要靠它分流：同样是 `Outcome::Playing`，
    /// 赢了该进结算页（有香火可看），输了该回整备页（没有战果可结算）。
    /// 让表现层自己比 `faith_gained == 0 && level_before == level_after` 去猜，
    /// 会在"赢了但这一波刚好不给香火"时猜错。
    pub retried: bool,
}

/// 添薪的结果。
///
/// 三种去向各自带够调用方说一句话的数：`Flame` 要报"3/5"，
/// `Faith` 要报"换了多少香火、现在几级"，`NotEnough` 要报"3/5 还差 2"。
/// 让调用方自己回去读 `run.flame()` 再拼，就会出现"报的是添薪前的值"
/// 这种只在成功那一帧错一格的问题。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ignite {
    /// 神火 +1。
    Flame {
        /// 添薪后的剩余神火。
        left: u8,
        /// 上限。
        cap: u8,
    },
    /// 神火已满，薪火折成了香火。
    Faith {
        /// 换到的香火。
        gained: u32,
        /// 重算后的全队等级。
        level: u16,
    },
    /// 薪火不够，或本局已经结束。
    NotEnough {
        /// 现有薪火。
        have: u8,
        /// 一次添薪要多少。
        need: u8,
    },
}

/// 烧薪的结果（助燃）。
///
/// # 为什么不复用 [`Ignite`]
///
/// 两者都是"薪火的出口"，但出去的东西不同：添薪换的是**神火**（防守），
/// 助燃换的是**一次整备动作**（进攻）。把两者塞进同一个枚举，
/// 调用方就得在 `Flame { .. }` 里再判断"这一支到底是火还是件装备"——
/// 那是用一个 `bool` 重新发明类型。
///
/// `Closed` 与 `NotEnough` 分开，是因为它们的**下一步**不同：
/// 前者是"这一局换不出东西了"（已结束，或这局根本没开神火），
/// 后者是"再铸一件就够"。混在一起，界面会对着一个已经结束的局
/// 提示"还差 2 点薪火"——玩家会继续铸，而那不会改变任何事。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmberSpend {
    /// 烧成功，返回剩余薪火。
    Spent {
        /// 烧完还剩多少。
        left: u8,
    },
    /// 薪火不够。
    NotEnough {
        /// 现有薪火。
        have: u8,
        /// 这一下要多少。
        need: u8,
    },
    /// 这一局换不出东西：已经结束，或者根本没收薪火。
    Closed {
        /// 现有薪火（可能还有很多，但已经没用了）。
        have: u8,
        /// 这一下要多少。
        need: u8,
    },
}

impl Step {
    /// 没推进时的空结果。用于"已经结束了还来结算"的幂等路径。
    fn idle(level: u16, outcome: Outcome, flame_left: u8, life_left: u32) -> Self {
        Self {
            faith_gained: 0,
            level_before: level,
            level_after: level,
            life_left,
            damage: 0,
            room_cleared: None,
            outcome,
            flame_left,
            retried: false,
        }
    }

    /// 这一波是否让队伍升了级。
    #[must_use]
    pub fn leveled_up(&self) -> bool {
        self.level_after > self.level_before
    }
}

/// 构造 [`Run`] 时的错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    /// 一波都没有：一局必须是至少一波的战斗序列。
    EmptyPlan,
    /// 等级区间非法（`min == 0` 或 `max < min`）。
    InvalidLevelRange,
}

impl core::fmt::Display for RunError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::EmptyPlan => write!(f, "单局波次序列为空：装配阶段应当至少产生一波"),
            Self::InvalidLevelRange => {
                write!(
                    f,
                    "等级区间非法：需要 0 < min <= max（来自 LevelCurve::range）"
                )
            }
        }
    }
}

impl core::error::Error for RunError {}

/// 一局的完整状态。
///
/// 推进是**双向**的：赢了 `cursor` 前进，输了**退到本房第一波**（消耗一点神火）。
/// 神火用尽才真的结束。`outcome` 一旦离开 `Playing` 就不再回来。
/// 重开一局靠构造一个新的 `Run`，而不是把旧的重置——后者迟早会漏掉某个字段。
#[derive(Debug, Clone)]
pub struct Run {
    waves: Vec<WaveSpec>,
    cursor: usize,
    outcome: Outcome,
    faith: u64,
    /// 香火折算出的**等级加成**（从 0 起算），不是绝对等级。
    ///
    /// 每个英雄的最终等级 = 个人等级（阶位 + 合成） + 这个值。
    /// 旧实现把它当绝对等级直接写进所有英雄，导致新买的英雄白拿 19 级，
    /// 合成 24 级反而被三个散人压过去。拆分见 `Run::faith_tier`。
    level: u16,
    xp: XpCurve,
    min_level: u16,
    max_level: u16,
    /// 剩余神火：输了还能重打几次。
    flame: u8,
    /// 神火上限。
    ///
    /// **不等于起手值。** 起手是 `rooms.ron` 的 `flame.initial`（3），
    /// 而整备时「添薪」能把神火推到这个上限（5）。
    /// 两者曾经是同一个字段，那样一来"神火能涨"在结构上就写不出来——
    /// 涨一格就超过了上限，而 `flame_max` 又同时被 HUD 用来画圈。
    flame_max: u8,
    /// 薪火：整备时铸件、升阶攒下的柴。
    ///
    /// 它是神火**唯一的来源**。在此之前神火只减不增，整局是一个倒计时，
    /// 玩家对它没有任何决策，只能"省着用"——那不是资源，是寿命。
    /// 添薪（[`Run::ignite`]）把"整备动作"变成"未来的容错"，
    /// 于是"这一房多升一阶"与"下一房能多试一次"进了同一个预算。
    ember: u8,
    /// 本局一共点了几次薪（调试与战报用）。
    ignited: u32,
    /// 每波额外香火（天赋「什一税」这类）。
    ///
    /// 挂在 `Run` 上而不是在结算之后由界面补一笔：`faith` 同时是
    /// **神威等级的输入**（`level_for`）。补在 `settle` 之后，等级就会按
    /// 旧香火算一级，而玩家看到的是新香火——"香火够了但等级没跟上"，
    /// 这类偏差不会报错，只会让配平表慢慢失真。
    faith_bonus_per_wave: u32,
    /// 本房已经重打了几次。
    ///
    /// 它决定"神火庇佑"的力度：每重打一次，这一波敌人少 15%。
    /// **没有这一条，神火就等于三次死刑**——重打时阵容通常没变，
    /// 同一套阵容打同一个敌人只会得到同一个结果。`docs/09 §R4` 量过这件事，
    /// 结论是"敌人 −15%"才让神火真的成为容错资源。
    retry_stacks: u8,
    /// 棋手血量（单局的命）。
    ///
    /// # 它与神火的分工
    ///
    /// 神火回答"重打这一波时敌人弱多少"，血量回答"这一局还能挨几下"。
    /// 两者都归零才叫结束的旧口径（`life_max == 0`）仍然保留：
    /// 那时神火归零即止步，与血量落地之前一字不差——量具与旧夹具靠这一条
    /// 保持基线可比。开了血量的局（`life_max > 0`）里**只有血量能结束本局**，
    /// 神火归零只是"再没有折扣重打了"，玩家可以硬着头皮再挨一次。
    ///
    /// 这不是两套规则，是同一句话的两种边界条件：**生命耗尽即止**。
    /// 没开血量的局里，"生命"就是那几点神火。
    life: u32,
    /// 血量上限。0 = 这一局没开棋手血量（旧口径）。
    life_max: u32,
    /// 上一次 [`Run::hurt`] 扣了多少，等结算单读走。
    ///
    /// # 为什么需要一个"待读"字段
    ///
    /// 伤害不是血量的函数（`life_max - life` 是**累计**伤，不是这一下）。
    /// 结算单要报的是"这一波受创 32"，而那一波受创多少只有调用方知道。
    /// 让 `hurt` 顺手记下、`settle` 取走，比让表现层自己算第二遍可靠：
    /// 表现层算的那一遍迟早会和实际扣减差一两点（钳到 0 那一支）。
    pending_damage: u32,
    /// 波次序列是否**还会继续延长**。
    ///
    /// # 为什么需要这个标记
    ///
    /// 地图选择落地之后，一局的波次不再在开跑时一次装完：玩家在分叉口选了
    /// 哪条路，下一段的波次才被追加进来（[`Run::append`]）。
    /// 于是"游标走到了序列末尾"不再等于"通关"——它只表示**这一段打完了**。
    /// 没有这个标记，每打完一房都会被判成通关，而画面上会立刻弹结算。
    ///
    /// 默认 `false`：`full_run()` 装配出来的整局序列、以及所有旧夹具，
    /// 走到底就是真的到底。
    open: bool,
}

/// 每次重打让敌人少几个百分点（"神火庇佑"）。
const RETRY_DISCOUNT: u32 = 15;

/// 折扣下限：重打再多，敌人也不低于原值的这个百分比。
///
/// 不设下限的话，`retry_stacks` 一多（外挂、调试、或将来加"神火上限 5"）
/// 会把敌人打到 0，那时候"打赢"不再意味着任何事。
const RETRY_FLOOR: u32 = 50;

impl Run {
    /// 用一份装配好的波次序列开一局。
    ///
    /// `start_faith` 是起手香火（`docs/05 §8` 的「起香 +2,000」就是它）。
    /// 起手香火会立刻折算成等级，所以 Demo 不必从 1 级开始硬啃前两房。
    ///
    /// # Errors
    /// 序列为空或等级区间非法时返回 [`RunError`]。
    pub fn new(
        waves: Vec<WaveSpec>,
        xp: XpCurve,
        curve: &LevelCurve,
        start_faith: u64,
    ) -> Result<Self, RunError> {
        if waves.is_empty() {
            return Err(RunError::EmptyPlan);
        }
        let mut me = Self::blank(xp, curve, start_faith)?;
        me.waves = waves;
        Ok(me)
    }

    /// 开一条**空路线**：一波都没有，等地图逐位追加（[`Run::append`]）。
    ///
    /// 地图落地之前，"一局"总是从一条完整的波次序列开始，于是"没有波次"
    /// 只能是配置错误（[`RunError::EmptyPlan`]）。地图之后这成了一个
    /// **合法开局**：玩家还没选第一站。两者分开成两个构造器，
    /// 是为了让"空序列"在旧路径上仍然是错误——否则装配失败会静默变成
    /// "一局零波、第一帧就通关"。
    ///
    /// # Errors
    /// 等级区间非法时返回 [`RunError::InvalidLevelRange`]。
    pub fn blank(xp: XpCurve, curve: &LevelCurve, start_faith: u64) -> Result<Self, RunError> {
        let range = curve.range();
        if range.min == 0 || range.max < range.min {
            return Err(RunError::InvalidLevelRange);
        }
        let level = bonus_for(&xp, start_faith, range.min, range.max);
        Ok(Self {
            waves: Vec::new(),
            cursor: 0,
            outcome: Outcome::Playing,
            faith: start_faith,
            level,
            xp,
            min_level: range.min,
            max_level: range.max,
            flame: 0,
            flame_max: 0,
            ember: 0,
            ignited: 0,
            faith_bonus_per_wave: 0,
            retry_stacks: 0,
            life: 0,
            life_max: 0,
            pending_damage: 0,
            open: false,
        })
    }

    /// 设定每波额外香火（天赋给的）。
    ///
    /// 用 setter 而不是构造参数：天赋是在**局中**抽到的，构造时还不知道。
    /// 每次已拿天赋变化时都应重设一次（游戏层由 `sync_talent_effects` 负责），
    /// 传 0 即撤销——所以它必须能减，否则洗点或改配置后会一直带着旧加成。
    pub fn set_faith_bonus_per_wave(&mut self, amount: u32) {
        self.faith_bonus_per_wave = amount;
    }

    /// 当前设定的每波额外香火。界面写"香火 +300/波"用。
    ///
    /// 没有这个读法，`set_` 就成了单向写入：写错了、写重了都看不出来，
    /// 只有"香火怎么涨得这么快"这一种模糊症状。
    #[must_use]
    pub fn faith_bonus_per_wave(&self) -> u32 {
        self.faith_bonus_per_wave
    }

    /// 给这一局配上神火（局内容错次数）。
    ///
    /// 默认 0 而不是"从配置读"：`Run` 是规则层，看不见 `rooms.ron`。
    /// 0 的含义是"输了就结束"，与神火落地之前的行为完全一致——
    /// 于是所有既有的夹具与量具都不用改，也就不用重算它们的基线。
    ///
    /// 它同时把上限设成同一个数。要让神火能"添薪涨上去"，再调一次
    /// [`Run::with_flame_cap`]——分成两个 setter 而不是一个带两个参数的，
    /// 是因为绝大多数调用方（夹具、量具的旧用例）只关心起手值，
    /// 而"上限比起手多几点"只有真正接了薪火的实机才需要回答。
    #[must_use]
    pub fn with_flame(mut self, flame: u8) -> Self {
        self.flame = flame;
        self.flame_max = flame;
        self
    }

    /// 设定神火上限（≥ 起手值）。
    ///
    /// 传进来的值比当前神火还小的时候**夹到当前值**：上限的作用是
    /// "不许涨过这里"，它不该反过来把玩家已经握着的火收走——
    /// 那是一次配置改动造成的数据丢失，而且症状是"读档后少了一点火"。
    #[must_use]
    pub fn with_flame_cap(mut self, cap: u8) -> Self {
        self.flame_max = cap.max(self.flame);
        self
    }

    /// 剩余神火。
    #[must_use]
    pub fn flame(&self) -> u8 {
        self.flame
    }

    /// 神火上限。HUD 用它决定画几个圈。
    ///
    /// 注意它**不是**起手值：`flame.initial = 3`、上限 5 时，
    /// 开局画的是 `●●●○○`——那两个空心圈就是"还能再添两点"，
    /// 而玩家在看到它们的第一次就明白了"火是可以涨的"。
    /// 画成 3 个圈的话，添薪成功那一刻会凭空多出两个圈，
    /// 看起来像 bug 而不像奖励。
    #[must_use]
    pub fn flame_max(&self) -> u8 {
        self.flame_max
    }

    /// 当前薪火。
    #[must_use]
    pub fn ember(&self) -> u8 {
        self.ember
    }

    /// 本局一共点了几次薪。
    #[must_use]
    pub fn ignited(&self) -> u32 {
        self.ignited
    }

    /// 添一把柴。
    ///
    /// 饱和而不是回绕：`u8` 回绕会让攒满 256 点变成 0，而"薪火突然清零"
    /// 会被读成"游戏把我的资源吃了"。上限在配置侧就该被定住
    /// （`check_rooms` 断言 `ember_per_ignite` 有界），这里只负责不崩。
    pub fn add_ember(&mut self, amount: u8) -> u8 {
        self.ember = self.ember.saturating_add(amount);
        self.ember
    }

    /// 添薪：把攒够的薪火换成神火，或（火已满时）换成香火。
    ///
    /// # 为什么"火满了换香火"不是赠品
    ///
    /// 没有这个出口，薪火在神火满额之后就是一堆废数：玩家每次升阶
    /// 都在看一个不再变化的进度条，而"我这些柴白攒了"是这类机制
    /// 最常见的抱怨。给一个**明确贬值**的出口（240 香火 ≈ 1.4 级）
    /// 比"什么都不给"好，也比"火满还能继续涨"好——后者等于取消上限。
    ///
    /// # 香火要在这里重算等级
    ///
    /// `faith` 是 `level_for` 的输入。只加香火不重算等级，玩家会看到
    /// "香火涨了、等级没动"，而下一次结算才补上——那时候玩家已经在
    /// 用旧等级算了半局战力。`settle` 里那条注释说的是同一件事。
    pub fn ignite(&mut self, per_ignite: u8, to_faith: u32) -> Ignite {
        // `flame_max == 0` = 这一局根本没开神火（旧口径 / 量具的 `SIM_FLAME=0`）。
        // 那种局里薪火既不该换火也不该换香火：它换香火会让"神火 0"这条基线
        // 悄悄多出一笔收入，而这条基线的全部意义就是"和加神火之前对得上"。
        if per_ignite == 0 || self.ember < per_ignite || self.flame_max == 0 {
            return Ignite::NotEnough {
                have: self.ember,
                need: per_ignite,
            };
        }
        if self.outcome != Outcome::Playing {
            return Ignite::NotEnough {
                have: self.ember,
                need: per_ignite,
            };
        }
        self.ember -= per_ignite;
        self.ignited = self.ignited.saturating_add(1);
        if self.flame < self.flame_max {
            self.flame += 1;
            return Ignite::Flame {
                left: self.flame,
                cap: self.flame_max,
            };
        }
        self.faith = self.faith.saturating_add(u64::from(to_faith));
        self.level = bonus_for(&self.xp, self.faith, self.min_level, self.max_level);
        Ignite::Faith {
            gained: to_faith,
            level: self.level,
        }
    }

    /// 助燃：把薪火烧成一次整备动作（游戏层用它换一件成装）。
    ///
    /// # 为什么这个原语在规则层
    ///
    /// "一次是多少、够不够、什么时候不能再烧"这三件事全是规则，
    /// 而"烧出来是什么"是表现层的事。把 `run.ember -= n` 写在 `forge.rs` 里，
    /// 量具就没有办法用同一条价格去测——它会自己写一遍 `-=`，
    /// 然后两边在"薪火刚够 / 差一点"的边界上各错各的。
    ///
    /// # 与 [`Run::ignite`] 共享的那两条护栏
    ///
    /// `flame_max == 0` 的局（`SIM_FLAME=0`）**什么都不许换**。
    /// 助燃不碰神火，看起来不受这条约束，但它是同一条基线的另一半：
    /// 那一档的全部意义是"和加神火之前一分不差地对上"，
    /// 而薪火在那档局里照样从铸件里攒（`add_ember` 不看神火）。
    /// 少一条护栏，量具就能在那条基线上白拿装备，而读数不会报错。
    pub fn spend_ember(&mut self, amount: u8) -> EmberSpend {
        if amount == 0 || self.flame_max == 0 || self.outcome != Outcome::Playing {
            return EmberSpend::Closed {
                have: self.ember,
                need: amount,
            };
        }
        if self.ember < amount {
            return EmberSpend::NotEnough {
                have: self.ember,
                need: amount,
            };
        }
        self.ember -= amount;
        EmberSpend::Spent { left: self.ember }
    }

    /// 赊账：本局神火**上限**永久降 `n`，并收走超出新上限的那部分火。
    ///
    /// 返回被收走的火数。上限本来就不够高时返回 0（没东西可收，但上限照降）——
    /// 这两个数分开返回，是因为界面上要说清"你失去了 2 点火，上限从 5 降到 3"，
    /// 而只报一个数时，玩家会以为是"上限降了但火还在"，下一次输才发现火没了。
    ///
    /// # 为什么是"降上限"而不是"扣当前火"
    ///
    /// 扣当前火会撞上一个结构性的死角：火只剩 1 点时这张牌就**不能用**，
    /// 而它恰恰是给"火烧光了、还差一口气"的局准备的。降上限永远可用：
    /// 上限是这一局剩余容错的**总量**，玩家拿它换现在，代价在后面每一波兑现。
    pub fn shrink_flame_max(&mut self, n: u8) -> u8 {
        let new_max = self.flame_max.saturating_sub(n);
        let lost = self.flame.saturating_sub(new_max);
        self.flame_max = new_max;
        self.flame = self.flame.min(new_max);
        lost
    }

    /// 棋手的开局改写：本局神火**上限**加 `n`（当前火不动）。
    ///
    /// 返回加完之后的上限。
    ///
    /// # 为什么 `flame_max == 0` 时什么都不做
    ///
    /// `0` 在这个结构里是一个**哨兵**，不是"上限为零"：它表示"这一局根本没开神火"
    /// （旧口径、以及量具的 `SIM_FLAME=0` 那一档）。`spend_ember` 与 `ignite`
    /// 都拿它当拒绝条件，`HUD` 也不敢给 0 上限画圈。
    ///
    /// 所以这里不把 0 推到 1：那会让"没开神火的局"凭空长出一点火，
    /// 而量具正是靠"没有火"来测纯推进曲线的。多出来的那点火不会报错，
    /// 只会让 `SIM_FLAME=0` 的读数与上一轮不可比。
    pub fn grow_flame_max(&mut self, n: u8) -> u8 {
        if self.flame_max > 0 {
            self.flame_max = self.flame_max.saturating_add(n);
        }
        self.flame_max
    }

    /// 本房已经重打了几次。
    #[must_use]
    pub fn retry_stacks(&self) -> u8 {
        self.retry_stacks
    }

    /// 给这一局配上棋手血量（单局的命），满血起手。
    ///
    /// `max == 0` 是**哨兵**，不是"血量为零"：它表示"这一局没开血量"，
    /// 与 [`Run::with_flame`] 的 0 同一条约定——旧夹具与量具不必改一个字，
    /// 行为也与血量落地之前完全一致。
    #[must_use]
    pub fn with_life(mut self, max: u32) -> Self {
        self.life_max = max;
        self.life = max;
        self
    }

    /// 剩余棋手血量。
    #[must_use]
    pub fn life(&self) -> u32 {
        self.life
    }

    /// 血量上限。0 = 这一局没开血量。
    #[must_use]
    pub fn life_max(&self) -> u32 {
        self.life_max
    }

    /// 挨一下：扣血并返回**实际**扣掉的量。
    ///
    /// # 为什么只扣血、不判结局
    ///
    /// 结局只有一个所有者：[`Run::settle`]。让 `hurt` 也写 `outcome` 的话，
    /// "血尽"这件事会有两个写入点，而它们之间隔着一帧——界面可能先看到
    /// `Defeated` 再看到 `retried`，或者反过来。
    ///
    /// 没开血量的局里它是恒等（返回 0）：否则一次误调用就能把一局
    /// 打成"0/0 血"的怪状态。
    pub fn hurt(&mut self, damage: u32) -> u32 {
        if self.life_max == 0 || damage == 0 {
            return 0;
        }
        let lost = damage.min(self.life);
        self.life -= lost;
        self.pending_damage = self.pending_damage.saturating_add(lost);
        lost
    }

    /// 这一局是否**还会延长**波次序列（地图还没走完）。
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 声明"序列还会延长"：游标走到末尾时不再判通关。
    ///
    /// 与 [`Run::append`] 一起构成地图路线那一侧的全部接口。分开写而不是
    /// 由 `append` 顺手置位：先声明、后追加的顺序才能让"打完最后一波但还没
    /// 选下一站"的那一帧不被误判成通关。
    #[must_use]
    pub fn with_open(mut self) -> Self {
        self.open = true;
        self
    }

    /// 把下一段波次接到序列尾部。返回追加了几波。
    ///
    /// # 为什么只许往后接
    ///
    /// 已打过的波次是**历史**：`cleared_waves()` 是它的计数，战报与等级都建在
    /// 它上面。允许改写历史（`insert` / `truncate`）就等于允许"已得的香火
    /// 与已打的波次对不上"，而那种不一致不会报错。地图只决定**未来**。
    ///
    /// 局已结束时追加无效：那是一局结束后还在地图上点了一下，
    /// 而它不该复活一局。
    pub fn append(&mut self, waves: Vec<WaveSpec>) -> usize {
        if self.outcome != Outcome::Playing {
            return 0;
        }
        let n = waves.len();
        self.waves.extend(waves);
        n
    }

    /// 由表现层封盘：路线走完了，这一局到此为止。
    ///
    /// # 为什么需要这个人手写的出口
    ///
    /// 可延长的局（[`Run::with_open`]）里，`settle` 永远不会自己判通关——
    /// 它没法知道"后面还有没有路"。判定权归地图：地图知道三幕十五位次
    /// 走完了没有。把这件事留在这里，是为了让"通关"仍然只有一条写路径。
    ///
    /// 已经结束的局改不了结局（`settle` 之后的幂等同一口径）。
    pub fn close(&mut self, outcome: Outcome) {
        if self.outcome != Outcome::Playing {
            return;
        }
        self.outcome = outcome;
    }

    /// 当前这一波**实际**的敌人战力（已按"神火庇佑"打折）。
    ///
    /// 表现层与战斗装配都该用这个数，而不是 `WaveSpec::enemy_pv`：
    /// 后者是"设计强度"，前者才是"这一场真的要面对多少"。
    /// 两处各取一个的话，整备面板会写着原值、打起来却是折后的——
    /// 那种不一致玩家只会读成"这个数没用"。
    #[must_use]
    pub fn enemy_pv(&self) -> Option<u32> {
        let wave = self.current()?;
        let pct = 100u32
            .saturating_sub(RETRY_DISCOUNT * u32::from(self.retry_stacks))
            .max(RETRY_FLOOR);
        Some(wave.enemy_pv * pct / 100)
    }

    /// 当前该打的那一波。已结束时为 `None`。
    #[must_use]
    pub fn current(&self) -> Option<&WaveSpec> {
        if self.outcome != Outcome::Playing {
            return None;
        }
        self.waves.get(self.cursor)
    }

    /// 当前波次在整局里的序号（1 起）。已结束时返回总波数。
    #[must_use]
    pub fn wave_no(&self) -> usize {
        (self.cursor + 1).min(self.waves.len())
    }

    /// 一局总波数。
    #[must_use]
    pub fn total_waves(&self) -> usize {
        self.waves.len()
    }

    /// 按整局序号（1 起）取某一波，**不受游标影响**。
    ///
    /// # 为什么需要一个绕过游标的访问器
    ///
    /// 敌方棋手要在结算之后知道"刚打完的那一波属于哪个房"，以便从该房的
    /// 编成里抽一张牌（合成要按牌 id 累计）。而结算那一刻游标已经推进，
    /// `current()` 指向的是下一波；过地图时它甚至为空（下一房还没装进来）。
    /// 用 `current()` 会让"抽牌"在换房那一回合静默跳过。
    ///
    /// 越界返回 `None`：一局打完时问"第 N+1 波"是正常询问，不是错误。
    #[must_use]
    pub fn wave_at(&self, no: usize) -> Option<&WaveSpec> {
        no.checked_sub(1).and_then(|i| self.waves.get(i))
    }

    /// 香火折算出的**全队等级加成**（从 0 起算）。
    ///
    /// 这是要加到每个英雄个人等级上的数，不是英雄的最终等级。
    /// `docs/03` 的"全队 LvX"若指配平锚点，请改用 [`Self::faith_tier`]。
    #[must_use]
    pub fn level(&self) -> u16 {
        self.level
    }

    /// 香火按原始 XP 曲线折算出的档位（1..=999）。
    ///
    /// # 为什么与 `level()` 分开
    ///
    /// 敌人 PV 是按这条曲线反查出来的（`LevelCurve::level_for_mult`），
    /// `grades.ron` 的 `xp_anchors` 也锚在它上面。**它是配平量，不是玩家等级**：
    /// 玩家真正顶在头上的是 `level()` 那份加成 + 自己的个人成长。
    /// 把两者合成一个数，就会出现"改玩家成长顺手改了敌人强度"的隐形耦合。
    #[must_use]
    pub fn faith_tier(&self) -> u16 {
        level_for(&self.xp, self.faith, self.min_level, self.max_level)
    }

    /// 当前香火总量。
    #[must_use]
    pub fn faith(&self) -> u64 {
        self.faith
    }

    /// 直接给这一局加香火。效果牌「香火」的唯一入口。
    ///
    /// # 为什么必须有护栏
    ///
    /// 香火是**累计值**，它唯一的作用是把 `level` 往上推（`level_for`）。
    /// 局已经结束时再加，改的是"最终等级"——而玩家在结算界面上已经看到
    /// 那句"本局结束 Lv120"了。症状是**结算数字和战报对不上**，
    /// 没有报错，只有一个人对着两处数发呆。
    ///
    /// 与 `ignite` / `spend_ember` 同源：`amount == 0` 与"局已结束"都直接忽略。
    /// 不返回失败原因，因为调用方（效果牌结算）已经 toast 过一句说明，
    /// 再返回一个错误只会多出一条走不到的分支。
    pub fn add_faith(&mut self, amount: u64) {
        if amount == 0 || self.outcome != Outcome::Playing {
            return;
        }
        self.faith = self.faith.saturating_add(amount);
        self.level = bonus_for(&self.xp, self.faith, self.min_level, self.max_level);
    }

    /// 结局。
    #[must_use]
    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    /// 已经打过的波数。
    #[must_use]
    pub fn cleared_waves(&self) -> usize {
        self.cursor
    }

    /// 结算一波。
    ///
    /// # 输了会怎样
    ///
    /// 分两层，两层都只在"还在打"的局里成立：
    ///
    /// 1. **命**（开了棋手血量时）：血量为 0 即止步。这不是在这里扣的——
    ///    挨多少伤取决于敌方剩多少血，调用方先 [`Run::hurt`] 再结算。
    /// 2. **容错**（神火）：有火就烧 1 点，退回本房第一波重打，敌人按
    ///    [`Run::enemy_pv`] 的庇佑打折。**没火也能重打，只是没有折扣**——
    ///    这时候玩家是拿血去换"再试一次"，而死不死由第 1 层回答。
    ///
    /// 没开血量的局（`life_max == 0`）走旧口径：神火归零即止步。
    /// 两种口径是同一句话的两个边界——"生命耗尽即止"，只是没开血量时
    /// 生命就是那几点神火。量具与历史夹具全靠这一支保持基线可比。
    ///
    /// # 为什么退回**本房第一波**而不是本波
    ///
    /// 一间房是一条难度曲线，重打最后一波等于"跳过了前三波"；而且重打时
    /// 玩家多半已经补了牌，从房首重来才看得出"我这几分钟的准备有没有用"。
    ///
    /// 已结束的局再结算返回空结果，不会把结局改回去。
    pub fn settle(&mut self, won: bool) -> Step {
        let before = self.level;
        // 待读伤害先取出来：赢了那一场不该把上一场的伤贴到结算单上。
        let damage = core::mem::take(&mut self.pending_damage);
        if self.outcome != Outcome::Playing {
            return Step::idle(before, self.outcome, self.flame, self.life);
        }
        let Some(wave) = self.waves.get(self.cursor).copied() else {
            // 序列见底。可延长的局（地图还没走完）里这里什么都不该发生：
            // 结局由 `close` 写，不由"走到末尾"写。
            if !self.open {
                self.outcome = Outcome::Cleared;
            }
            return Step::idle(before, self.outcome, self.flame, self.life);
        };
        if !won {
            return self.settle_loss(before, damage);
        }

        // 赢了就恢复原难度：庇佑是"这一波打不过"的补偿，
        // 不该跟着玩家走进下一波——否则重打一次，整房都变简单了。
        self.retry_stacks = 0;
        // 天赋加成与波次香火在**同一行**入账。分成两次加会让 `faith_gained`
        // （战报与 HUD 读的那个数）少报一截，而香火是玩家唯一能对账的资源。
        let gained = u64::from(wave.faith) + u64::from(self.faith_bonus_per_wave);
        self.faith += gained;
        self.level = bonus_for(&self.xp, self.faith, self.min_level, self.max_level);
        self.cursor += 1;

        let room_cleared = match self.waves.get(self.cursor) {
            // 可延长的局：这一段打完了，但地图后面还有位次。
            // 不判通关——那要等地走到最后一位（`Run::close`）。
            None if self.open => Some(wave.room),
            // 最后一波：整局通关。
            None => {
                self.outcome = Outcome::Cleared;
                Some(wave.room)
            }
            // 换房：本房打完。
            Some(next) if next.room != wave.room => Some(wave.room),
            // 同房还有下一波。
            Some(_) => None,
        };

        Step {
            faith_gained: gained,
            level_before: before,
            level_after: self.level,
            life_left: self.life,
            damage: 0,
            room_cleared,
            outcome: self.outcome,
            flame_left: self.flame,
            retried: false,
        }
    }

    /// 失败分支：判命 → 烧火 → 退回房首。
    ///
    /// 拆成函数是因为它有**两个出口**（止步 / 重打），而两个出口的回答里
    /// 各自要带上血量与神火的最新值。写在 `settle` 里会让那个函数变成
    /// 三层的 `if`，而"哪一层判什么"正是这里唯一值得读清的东西。
    fn settle_loss(&mut self, before: u16, damage: u32) -> Step {
        // ① 命：开了血量的局，血尽即止。
        if self.life_max > 0 && self.life == 0 {
            self.outcome = Outcome::Defeated;
            return Step {
                faith_gained: 0,
                level_before: before,
                level_after: before,
                life_left: 0,
                damage,
                room_cleared: None,
                outcome: self.outcome,
                flame_left: self.flame,
                retried: false,
            };
        }
        // ② 旧口径：没开血量的局，神火归零即止步。
        if self.life_max == 0 && self.flame == 0 {
            self.outcome = Outcome::Defeated;
            return Step {
                faith_gained: 0,
                level_before: before,
                level_after: before,
                life_left: self.life,
                damage,
                room_cleared: None,
                outcome: self.outcome,
                flame_left: 0,
                retried: false,
            };
        }
        // ③ 还有命：烧一点火换庇佑（没火就不换，也就没有折扣），退回房首。
        if self.flame > 0 {
            self.flame -= 1;
            self.retry_stacks = self.retry_stacks.saturating_add(1);
        }
        self.cursor = self.room_start(self.cursor);
        Step {
            faith_gained: 0,
            level_before: before,
            level_after: before,
            life_left: self.life,
            damage,
            room_cleared: None,
            outcome: Outcome::Playing,
            flame_left: self.flame,
            retried: true,
        }
    }

    /// `cursor` 所在这一房的**第一波**下标。
    ///
    /// 波次序列是"同房连续"的（`RunPlan` 装配时保证），所以往回走到
    /// `room` 变号处再 +1 就是房首。不用先算房号再查表——
    /// 那样要在两次遍历之间维持一份映射，而它的失效方式是静默的。
    fn room_start(&self, cursor: usize) -> usize {
        let Some(wave) = self.waves.get(cursor) else {
            return cursor;
        };
        let room = wave.room;
        let mut i = cursor;
        while i > 0 && self.waves[i - 1].room == room {
            i -= 1;
        }
        i
    }
}

/// 香火总量对应的等级：最大的 `L` 使 `累计XP(L) <= faith`。
///
/// 二分而不是解二次方程：`XpCurve` 是实现细节，将来若换成查表曲线，
/// 这里一行都不用改。区间只有几百级，20 次比较封顶。
fn level_for(xp: &XpCurve, faith: u64, min: u16, max: u16) -> u16 {
    let (mut lo, mut hi) = (min, max);

    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if xp.cumulative(mid) <= faith {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// 香火折算出的**等级加成**：原始档位减去等级下限，从 0 起算。
///
/// 除以 `bonus_divisor` 是为了把"白送给每个新英雄的福利"压成"分享给全队的小加成"：
/// 第一波 500 香火只给 +2 级（fold 到 41 香火），合成的 24 级才真正拉开差距。
/// 原始档位另由 [`Run::faith_tier`] 提供，专供敌人 PV 配平。
fn bonus_for(xp: &XpCurve, faith: u64, min: u16, max: u16) -> u16 {
    let scaled = faith / xp.bonus_divisor.max(1);
    level_for(xp, scaled, min, max).saturating_sub(min)
}

/// 五行羁绊：同阵营的人数落在哪一档，该阵营每尊战力就乘多少。
///
/// # 为什么共鸣是"战力倍率"，不是"某项属性 +10%"
///
/// 属性是**分腿**的，而每尊将只踩两条腿中的一条：
/// 法师的 `atk` 是 0（`combat.ron` 的 `Mage` 一行），加攻击等于什么都没干；
/// 战士的 `crit_rate` 是 0，按百分比加暴击率也等于零。
/// 五行各挑一条属性写进配置，必然有几尊将落在"乘 1.1 还是 0"的那一项上——
/// 而这种失效**不会报错**，只会让玩家觉得"这个羁绊好像没用"。
///
/// 战力倍率没有这个洞：它在 `PowerModel` 之前生效，再由六种原型各自换算成形状，
/// 所以同一句"金系 +6%"落在法师身上是法强，落在坦克身上是血与防。
///
/// 代价是共鸣不自带性格（"金 = 械印"那种）。性格留给行机制，
/// 共鸣只负责回答一个问题：**凑同属一行，到底值不值**。
///
/// `tiers` 是 `(人数门槛, 加成比例)`，**不要求有序**——但要求有序的话，
/// 调用方就得替配置排序，而配错顺序的症状是"凑了 5 个反而比 3 个弱"，
/// 不会报错。所以这里自己取最大值，不依赖入参顺序。
///
/// 返回已达成档位里**最高**的那一档，档位之间不叠加：
/// 阶梯的意义是"要不要为了下一档多上一个同类"的决策点，
/// 叠加会让"能凑就凑满"变成唯一解，等于取消决策。
///
/// # 为什么不是 `count × pct`
///
/// 线性增长没有决策点。8 个上阵位里堆满同系永远是唯一解，
/// 而设计案 §2.6 的三档（3/5/7）本身就是按"取舍"设计的。
#[must_use]
pub fn resonance_mult(count: usize, tiers: &[(u8, f32)]) -> f32 {
    let mut best: Option<f32> = None;
    for (need, pct) in tiers {
        // 门槛写 0 是配置错误，但不能变成"人人都加成"——那等于全局加战力。
        if *need == 0 || count < usize::from(*need) {
            continue;
        }
        best = Some(best.map_or(*pct, |b: f32| b.max(*pct)));
    }
    best.map_or(1.0, |p| 1.0 + p)
}

/// 已达成的是第几档（1 起，0 表示未达成）。战报与 HUD 用它显示"金 ×3 → 一档"。
#[must_use]
pub fn resonance_tier(count: usize, tiers: &[(u8, f32)]) -> usize {
    tiers
        .iter()
        .filter(|(need, _)| *need != 0 && count >= usize::from(*need))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::{LevelRange, LevelSegment};

    fn curve() -> LevelCurve {
        LevelCurve::new(
            LevelRange { min: 1, max: 999 },
            &[
                LevelSegment {
                    from: 1,
                    to: 99,
                    per_level: 0.0060,
                },
                LevelSegment {
                    from: 100,
                    to: 299,
                    per_level: 0.0140,
                },
                LevelSegment {
                    from: 300,
                    to: 499,
                    per_level: 0.0250,
                },
                LevelSegment {
                    from: 500,
                    to: 999,
                    per_level: 0.0360,
                },
            ],
        )
        .expect("夹具分段覆盖完整")
    }

    /// 与 `config/grades.ron` 的 `xp: (base: 15, per_level: 1.2)` 一致。
    fn xp() -> XpCurve {
        XpCurve {
            base: 15.0,
            per_level: 1.2,
            bonus_divisor: 12,
        }
    }

    fn wave(room: u8, index: u8, total: u8, faith: u32) -> WaveSpec {
        WaveSpec {
            room,
            kind: RoomKind::Battle,
            index,
            total,
            enemy_pv: 100 * u32::from(room),
            faith,
        }
    }

    /// 两房共三波：房 1 两波，房 2 一波。
    fn demo() -> Run {
        Run::new(
            vec![wave(1, 1, 2, 500), wave(1, 2, 2, 600), wave(2, 1, 1, 700)],
            xp(),
            &curve(),
            0,
        )
        .expect("序列非空")
    }

    /// 玩家报的那个漏洞：旧实现把香火档位（19）直接写进每个英雄，
    /// 于是买三个不同英雄 = 3×19 = 57 总等级，合成三次一个英雄 = 19+24 = 43，
    /// 主动合成反而吃亏。这条钉死新口径下合成**必须**优于散买。
    #[test]
    fn 第一波后合成一尊胜过散买三尊() {
        let rank_levels = 2u16;
        let merge_levels = 8u16;
        let mut run = demo();
        assert!(run.settle(true).faith_gained > 0, "先赢下第一波");
        let faith_bonus = run.level();

        // 香火加成对每尊都相同，差别只在个人等级：散买三张同名卡没合成，
        // 合成则是把三张喂给同一尊（1 本体 + 3 次 = 觉醒）。
        let scatter = (0..3)
            .map(|_| faith_bonus + personal_level_for_test(1, 0, rank_levels, merge_levels))
            .sum::<u16>();
        let focused = faith_bonus + personal_level_for_test(1, 3, rank_levels, merge_levels);
        assert!(
            focused > scatter,
            "合成 {focused} 必须压过散买 {scatter}：否则玩家永远不去合卡"
        );

        // 加成本身必须远小于旧口径的 19，否则上面这条不等式会被福利抹平。
        assert!(
            faith_bonus <= 5,
            "第一波香火加成 {faith_bonus} 过大，新买的英雄又会白拿福利"
        );
        assert_eq!(run.faith_tier(), 19, "配平档位仍是 19，敌人强度没被改");
    }

    fn personal_level_for_test(rank: u8, merges: u8, r: u16, m: u16) -> u16 {
        crate::personal_level(rank, merges, r, m)
    }

    #[test]
    fn 依次推进直到通关() {
        let mut run = demo();
        assert_eq!(run.total_waves(), 3);
        assert_eq!(run.current().map(|w| w.index), Some(1));

        let a = run.settle(true);
        assert_eq!(a.outcome, Outcome::Playing);
        assert_eq!(a.faith_gained, 500);
        assert_eq!(a.room_cleared, None, "房 1 还有第二波");

        let b = run.settle(true);
        assert_eq!(b.room_cleared, Some(1), "第二波打完，房 1 清空");
        assert_eq!(b.outcome, Outcome::Playing);

        let c = run.settle(true);
        assert_eq!(c.outcome, Outcome::Cleared);
        assert_eq!(c.room_cleared, Some(2));
        assert!(run.current().is_none());
    }

    #[test]
    fn 输一波就止步且不再前进() {
        let mut run = demo();
        run.settle(true);
        let lost = run.settle(false);
        assert_eq!(lost.outcome, Outcome::Defeated);
        assert_eq!(lost.faith_gained, 0, "输了不给香火");
        assert_eq!(run.cleared_waves(), 1);

        // 幂等：结束之后再结算，结局不会被改写回 Playing。
        let again = run.settle(true);
        assert_eq!(again.outcome, Outcome::Defeated);
        assert_eq!(again.faith_gained, 0);
        assert_eq!(run.cleared_waves(), 1, "已结束的局不能再推进");
    }

    #[test]
    fn 香火只增不减且等级单调() {
        let mut run = demo();
        let mut last = (0u64, run.level());
        for _ in 0..3 {
            let step = run.settle(true);
            assert!(step.faith_gained > 0);
            assert!(run.faith() > last.0, "香火必须严格递增");
            assert!(
                step.level_after >= step.level_before,
                "等级只能升不能降：{} -> {}",
                step.level_before,
                step.level_after
            );
            last = (run.faith(), run.level());
        }
    }

    #[test]
    fn 起手香火直接折算成加成() {
        // 7,425 是 100 级的累计需求（grades.ron 的 xp_anchors）——那是**配平档位**，
        // 玩家拿到的加成要除以 divisor（12）再减 1，两者不能再混为一谈。
        let run = Run::new(vec![wave(1, 1, 1, 0)], xp(), &curve(), 7_425).expect("序列非空");
        assert_eq!(run.faith_tier(), 100, "配平档位仍按原始曲线折算");
        assert!(
            run.level() > 0 && run.level() < 100,
            "加成必须远小于配平档位"
        );
        assert_eq!(run.faith(), 7_425);
    }

    #[test]
    fn 空序列与非法区间被拒绝() {
        assert_eq!(
            Run::new(Vec::new(), xp(), &curve(), 0).unwrap_err(),
            RunError::EmptyPlan
        );
        let bad = LevelCurve::new(
            LevelRange { min: 1, max: 10 },
            &[LevelSegment {
                from: 1,
                to: 10,
                per_level: 0.01,
            }],
        )
        .expect("单段合法");
        // 区间本身合法，所以这里验的是"构造不会 panic"，错误路径留给空序列。
        assert!(Run::new(vec![wave(1, 1, 1, 100)], xp(), &bad, 0).is_ok());
    }

    #[test]
    fn 等级不会越过区间上限() {
        let run = Run::new(vec![wave(1, 1, 1, 0)], xp(), &curve(), u64::MAX / 2).expect("序列非空");
        assert_eq!(run.faith_tier(), 999, "配平档位仍受等级上限约束");
        assert_eq!(run.level(), 998, "加成 = 档位 - 下限（min=1）");
    }

    #[test]
    fn 输了烧一点神火退回本房第一波() {
        let mut run = demo().with_flame(3);
        assert_eq!((run.flame(), run.flame_max()), (3, 3));
        // 打赢房 1 第二波后，走到房 2 的第一波。
        run.settle(true);
        run.settle(true);
        assert_eq!(run.wave_no(), 3);

        let lost = run.settle(false);
        assert_eq!(lost.outcome, Outcome::Playing, "还有神火就不能结束");
        assert!(lost.retried);
        assert_eq!(lost.flame_left, 2);
        assert_eq!(lost.faith_gained, 0, "输了这一波不给香火");
        assert_eq!(run.wave_no(), 3, "房 2 只有一波，房首就是它自己");

        // 房 1 有第二波：输了要退回房 1 的**第一波**，不是留在第二波。
        let mut run = demo().with_flame(3);
        run.settle(true);
        assert_eq!(run.wave_no(), 2);
        let (faith, level) = (run.faith(), run.level());
        run.settle(false);
        assert_eq!(run.wave_no(), 1, "退到房首，不是退一波");
        assert_eq!(run.faith(), faith, "重打不吞已得的香火");
        assert_eq!(run.level(), level, "重打不改等级");
    }

    /// 没开血量的局，`hurt` 是恒等：一次误调用不能把局打成 0/0 血。
    ///
    /// 这条守的是哨兵语义（`life_max == 0` = 没开血量）。若 `hurt` 照扣，
    /// 量具里那些不关心血量的旧夹具会突然多出一条 `0/0` 的读数，
    /// 而 `settle` 会按"血尽"判负——整条基线一夜之间全红。
    #[test]
    fn 没开血量的局挨打不扣血() {
        let mut run = demo().with_flame(3);
        assert_eq!(run.hurt(50), 0, "没开血量时挨打不该有损失");
        assert_eq!(run.life(), 0);
        assert_eq!(run.life_max(), 0);
        let lost = run.settle(false);
        assert!(lost.retried, "旧口径：有火就重打");
        assert_eq!(lost.damage, 0, "血量没开，结算单上不该出现伤害");
    }

    /// 棋手血量是开血量之后**唯一**的止步判据。
    ///
    /// # 这条钉的是"两个时钟"那个坑
    ///
    /// 神火与血量都归零才结束的写法，会让玩家在"还有 60 血、火光了"时
    /// 被一句"止步"赶出局——而界面上那管血还剩一大半。
    /// 反过来（火没光、血光了还继续）会让死亡永远不落地。
    /// 所以这里两边各打一次：血尽即止，火尽不止。
    #[test]
    fn 血尽是唯一止步判据() {
        let mut run = demo().with_flame(1).with_life(100);
        assert_eq!(run.life(), 100);

        // 第一下：还有火，重打，血掉到 60。
        run.hurt(40);
        let a = run.settle(false);
        assert!(a.retried);
        assert_eq!((a.life_left, a.damage), (60, 40));
        assert_eq!(run.flame(), 0, "神火照旧烧掉 1 点");

        // 第二下：没火了，但还有 60 血 —— **仍然能重打**，只是不再打折。
        run.hurt(40);
        let b = run.settle(false);
        assert!(b.retried, "神火归零不该结束一局：命还在");
        assert_eq!(b.life_left, 20);
        assert_eq!(run.retry_stacks(), 1, "没火就不再叠庇佑");
        assert_eq!(
            run.enemy_pv(),
            Some(85),
            "折扣停在最后一次烧火时的档位，不会自己往下掉"
        );

        // 第三下：血尽 —— 这时才止步，哪怕滴血不剩。
        run.hurt(40);
        let c = run.settle(false);
        assert!(!c.retried);
        assert_eq!(c.outcome, Outcome::Defeated);
        assert_eq!(
            c.damage, 20,
            "这一下只扣掉了剩下的 20：钳到 0 的那一支，结算单必须报实数"
        );
        assert_eq!(c.life_left, 0);
    }

    /// 伤害不能打出负数：血量 20 时挨 40 只该扣 20。
    ///
    /// `u32` 上回绕会让一管 20 点的血变成四十多亿，
    /// 而结算单上写着"受创 40"，两边一对就发现永远打不死。
    #[test]
    fn 挨打不会把血扣成负数() {
        let mut run = demo().with_life(100);
        run.hurt(80);
        assert_eq!(run.hurt(80), 20, "实际只扣掉剩下的 20");
        assert_eq!(run.life(), 0);
    }

    /// 可延长的局：一段打完不判通关，封盘才判。
    ///
    /// # 这条守的是地图接线最容易出的一处错
    ///
    /// 地图每一次选路只追加**一段**波次。没有 `open` 标记时，
    /// `settle` 在游标走到末尾的那一刻会判 `Cleared`——于是每打完一房
    /// 都会弹一次"通关"，而画面看起来像"这游戏只有一房"。
    #[test]
    fn 可延长的局一段打完不判通关() {
        let mut run = Run::new(
            vec![wave(1, 1, 2, 500), wave(1, 2, 2, 600)],
            xp(),
            &curve(),
            0,
        )
        .expect("序列非空")
        .with_open();
        assert!(run.is_open());

        let a = run.settle(true);
        assert_eq!(a.outcome, Outcome::Playing, "同房还有下一波");
        assert_eq!(a.room_cleared, None);

        // 这一段见底：房清空，但这一局没结束。
        let b = run.settle(true);
        assert_eq!(b.room_cleared, Some(1));
        assert_eq!(b.outcome, Outcome::Playing, "地图后面还有位次，不许判通关");
        assert!(run.current().is_none(), "游标已经走到这一段末尾");

        // 追加下一站：接着打，且游标从 0 开始数已清波数。
        assert_eq!(run.cleared_waves(), 2);
        run.append(vec![wave(2, 1, 1, 700)]);
        assert_eq!(run.current().map(|w| w.room), Some(2), "追加的波次接得上");
        let c = run.settle(true);
        assert_eq!(c.outcome, Outcome::Playing, "开着的局永远不自己判通关");
        assert_eq!(run.faith(), 500 + 600 + 700, "香火一路累加");

        // 封盘才是通关。
        run.close(Outcome::Cleared);
        assert_eq!(run.outcome(), Outcome::Cleared);
        assert!(run.current().is_none(), "结束的局没有当前波");
    }

    /// 结束的局不许再追加、也不许改结局。
    #[test]
    fn 结束的局不能被追加复活() {
        let mut run = demo(); // 没开神火：第一下就止步
        assert_eq!(run.settle(false).outcome, Outcome::Defeated);
        assert_eq!(run.append(vec![wave(9, 1, 1, 900)]), 0, "死掉的局接不上路");
        run.close(Outcome::Cleared);
        assert_eq!(run.outcome(), Outcome::Defeated, "结局只有一条写路径");
    }

    /// 神火耗尽才止步（旧口径：没开棋手血量时）。
    #[test]
    fn 神火耗尽才止步() {
        let mut run = demo().with_flame(2);
        assert!(run.settle(false).retried, "第一次：烧火重打");
        assert!(run.settle(false).retried, "第二次：烧火重打");
        let third = run.settle(false);
        assert!(!third.retried, "第三次：没火了");
        assert_eq!(third.outcome, Outcome::Defeated);
        assert_eq!(third.flame_left, 0);
        assert_eq!(run.flame(), 0);
    }

    /// 默认神火为 0，行为必须与"神火落地之前"完全一致。
    ///
    /// 这条是给既有量具与夹具的护栏：`tools/sim` 与一大批测试都靠
    /// `Run::new` 建局，只要它们不显式 `with_flame`，基线就不该动。
    #[test]
    fn 没有神火时输了立刻止步() {
        let mut run = demo();
        assert_eq!(run.flame_max(), 0);
        let lost = run.settle(false);
        assert!(!lost.retried);
        assert_eq!(lost.outcome, Outcome::Defeated);
        assert_eq!(run.flame(), 0, "0 减不出负数");
    }

    /// 神火庇佑：每次重打这一波敌人少 15%，打赢就恢复。
    ///
    /// 这条规则不是"手感调优"，是**神火有没有意义的全部**：
    /// 重打时阵容通常没变，同一套阵容打同一个敌人只会得到同一个结果，
    /// 所以"扣 1 神火重打"在不打折的世界里等于"3 次死刑"（`docs/09 §R4`）。
    #[test]
    fn 重打让敌人少一成半且打赢就恢复() {
        let mut run = demo().with_flame(3);
        assert_eq!(run.enemy_pv(), Some(100), "开打前不打折");

        run.settle(false);
        assert_eq!(run.retry_stacks(), 1);
        assert_eq!(run.enemy_pv(), Some(85), "第一次重打 ×85%");

        run.settle(false);
        assert_eq!(run.enemy_pv(), Some(70), "第二次 ×70%");

        let won = run.settle(true);
        assert_eq!(won.outcome, Outcome::Playing);
        assert_eq!(run.retry_stacks(), 0, "打赢就恢复原难度");
        assert_eq!(run.enemy_pv(), Some(100), "第 2 波回到原值");
    }

    /// 折扣有下限：重打再多也不低于原值的一半。
    ///
    /// 不设下限的话，"神火上限 5"这类后续调整会把敌人打到 0，
    /// 那时"打赢"不再意味着任何事，而改动的人不会收到任何报错。
    #[test]
    fn 庇佑折扣有下限() {
        let mut run = demo().with_flame(10);
        for _ in 0..4 {
            run.settle(false);
        }
        assert_eq!(run.retry_stacks(), 4);
        assert_eq!(run.enemy_pv(), Some(50), "40% 被抬到下限的 50%");
    }

    /// 共鸣：凑够阈值才有，且超过阈值不再叠加。
    #[test]
    fn 共鸣只在凑够阈值时生效() {
        // 三档：3/5/7。档位之间不叠加，取已达成的最高一档。
        let tiers = [(3u8, 0.06f32), (5, 0.12), (7, 0.20)];
        assert_eq!(resonance_mult(0, &tiers), 1.0);
        assert_eq!(resonance_mult(2, &tiers), 1.0, "两尊不成羁绊");
        assert!((resonance_mult(3, &tiers) - 1.06).abs() < 1e-6);
        assert!(
            (resonance_mult(4, &tiers) - 1.06).abs() < 1e-6,
            "四尊仍是一档"
        );
        assert!((resonance_mult(5, &tiers) - 1.12).abs() < 1e-6);
        assert!(
            (resonance_mult(6, &tiers) - 1.12).abs() < 1e-6,
            "六尊没到七人档，不该跳到 20%"
        );
        assert!((resonance_mult(7, &tiers) - 1.20).abs() < 1e-6);
        assert!(
            (resonance_mult(9, &tiers) - 1.20).abs() < 1e-6,
            "超过最高档不再叠加：堆满一系不该是唯一解"
        );
        // 门槛写 0 是配置错误，但不能变成"人人都加成"——那等于全局加战力。
        assert_eq!(resonance_mult(3, &[(0, 0.10)]), 1.0);
        // 乱序入参必须给同一个答案：配错顺序的症状是"凑 5 个反而比 3 个弱"，不会报错。
        let shuffled = [(7u8, 0.20f32), (3, 0.06), (5, 0.12)];
        assert!((resonance_mult(5, &shuffled) - 1.12).abs() < 1e-6);
        // 档位序号：HUD 与战报要显示"金 ×3 → 一档"。
        assert_eq!(resonance_tier(2, &tiers), 0);
        assert_eq!(resonance_tier(3, &tiers), 1);
        assert_eq!(resonance_tier(6, &tiers), 2);
        assert_eq!(resonance_tier(7, &tiers), 3);
    }

    /// 天赋的每波香火加成必须进**同一次**结算。
    ///
    /// 如果它在 `settle` 之后由界面补一笔，`faith_gained`（战报与 HUD 读的那个数）
    /// 会少报一截，而 `level_for` 也会按旧香火算一级——"香火够了但神威等级没跟上"。
    /// 这类偏差不报错，只让配平表慢慢失真。
    #[test]
    fn 天赋香火加成进同一次结算() {
        let mut run = Run::new(
            vec![wave(1, 1, 2, 500), wave(1, 2, 2, 600)],
            xp(),
            &curve(),
            0,
        )
        .expect("两波应能开");

        run.set_faith_bonus_per_wave(300);
        let step = run.settle(true);
        assert_eq!(step.faith_gained, 800, "500 + 300 应一起入账");
        assert_eq!(run.faith(), 800);

        // 加成必须**可撤**：洗点或改配置后传 0 就该归零，而不是一路累加。
        run.set_faith_bonus_per_wave(0);
        let step = run.settle(true);
        assert_eq!(step.faith_gained, 600, "撤掉加成后应只剩波次香火");
        assert_eq!(run.faith(), 1400);
    }

    /// 攒够薪火就能把神火推回上限。
    ///
    /// 这条测的是**整条链**：烧掉 1 点 → 攒 5 薪火 → 添薪 → 神火回到 3。
    /// 只断言 `ignite` 返回 `Flame` 是不够的，因为一个"返回成功但不真的加火"
    /// 的实现也能过——而它的症状是玩家点了添薪、界面闪一下、火还是 2 点。
    #[test]
    fn 添薪能把烧掉的神火补回来() {
        let mut run = demo().with_flame(3).with_flame_cap(5);
        assert_eq!(run.flame_max(), 5, "上限要独立于起手值");
        run.settle(false);
        assert_eq!(run.flame(), 2, "先烧掉一点");

        run.add_ember(4);
        assert_eq!(
            run.ignite(5, 240),
            Ignite::NotEnough { have: 4, need: 5 },
            "不够数时不能点火"
        );
        assert_eq!(run.flame(), 2, "失败不能动任何东西");

        run.add_ember(1);
        assert_eq!(
            run.ignite(5, 240),
            Ignite::Flame { left: 3, cap: 5 },
            "第 5 点薪火到位就该补回 1 点火"
        );
        assert_eq!(run.flame(), 3);
        assert_eq!(run.ember(), 0, "薪火按次消耗干净");
        assert_eq!(run.ignited(), 1);
    }

    /// 火满之后薪火折成香火，并且**等级必须当场重算**。
    ///
    /// 只断言"香火涨了"会漏掉最要紧的一半：香火是 `level_for` 的输入，
    /// 不重算等级的话玩家看到的是"香火涨了、等级没动"，
    /// 要等下一波结算才补上——而那时候战力已经按旧等级算过了。
    #[test]
    fn 火满之后添薪换香火并重算等级() {
        let mut run = demo().with_flame(3).with_flame_cap(3);
        let before = run.level();
        run.add_ember(5);
        let Ignite::Faith { gained, level } = run.ignite(5, 3000) else {
            panic!("火已满，该走香火那一支");
        };
        assert_eq!(gained, 3000);
        assert_eq!(run.flame(), 3, "火不该超过上限");
        assert_eq!(run.faith(), 3000);
        assert_eq!(level, run.level(), "返回的等级要与 Run 里的同一个");
        assert_ne!(level, before, "3000 香火够升好几级，等级必须真的动了");
    }

    /// 上限是硬的：添薪不能把火推过 `with_flame_cap`。
    #[test]
    fn 添薪不会突破上限() {
        let mut run = demo().with_flame(3).with_flame_cap(4);
        for _ in 0..3 {
            run.add_ember(5);
            run.ignite(5, 100);
        }
        assert_eq!(run.flame(), 4, "上限 4，点三次也只能到 4");
        assert_eq!(run.ignited(), 3, "三次都算点过薪（后两次换香火）");
        assert_eq!(run.faith(), 200, "后两次各换 100 香火");
    }

    /// 上限设得比起手值还低时，夹到当前值而不是收走已有的火。
    #[test]
    fn 上限低于当前神火时不会没收() {
        let run = demo().with_flame(3).with_flame_cap(2);
        assert_eq!(run.flame(), 3);
        assert_eq!(run.flame_max(), 3, "夹到当前值");
    }

    /// 薪火饱和：攒到 250 再加 10 不能回绕成 4。
    #[test]
    fn 薪火加到头也不回绕() {
        let mut run = demo().with_flame(3);
        assert_eq!(run.add_ember(250), 250);
        assert_eq!(run.add_ember(10), u8::MAX);
    }

    /// 局已经结束了就别再添薪：那时候香火和等级都不再有意义，
    /// 而"结算页上还能点添薪换香火"会让战报与最终状态对不上。
    #[test]
    fn 一局结束后添薪被拒() {
        // 用 1 点神火而不是 0：`flame_max == 0` 是另一种拒绝理由（见下一条测试），
        // 混在一起会让这条测试在"被正确拒绝但拒绝错了原因"时也是绿的。
        let mut run = demo().with_flame(1);
        assert_eq!(run.settle(false).outcome, Outcome::Playing, "烧掉最后一点");
        assert_eq!(run.settle(false).outcome, Outcome::Defeated);
        run.add_ember(5);
        assert_eq!(run.ignite(5, 100), Ignite::NotEnough { have: 5, need: 5 });
        assert_eq!(run.faith(), 0);
    }

    /// 没开神火机制的局，薪火什么也换不出来。
    ///
    /// `SIM_FLAME=0` 走的就是这条路：它是量具用来和"加神火之前"对账的基线。
    /// 如果薪火在那种局里还能换香火，那条基线会凭空多一笔收入，
    /// 而它的全部意义就是**一分不差地对上**。
    #[test]
    fn 神火上限为零时薪火换不出任何东西() {
        let mut run = demo().with_flame(0);
        run.add_ember(20);
        assert_eq!(run.ignite(5, 240), Ignite::NotEnough { have: 20, need: 5 });
        assert_eq!(run.faith(), 0, "不能偷偷换成香火");
        assert_eq!(run.ember(), 20, "也不能把柴烧掉");
    }

    /// 助燃：扣薪火、不碰神火，且同一套价格在"刚够"与"差一点"上各答对一次。
    ///
    /// 差一点那一次必须断言"什么都没动"：一个先扣后验的实现会留下
    /// `ember = 3 - 5` 的回绕（255），而玩家只看到"点数变成一串大数"。
    #[test]
    fn 助燃扣薪火且不碰神火() {
        let mut run = demo().with_flame(3).with_flame_cap(5);
        run.add_ember(7);
        assert_eq!(
            run.spend_ember(6),
            EmberSpend::Spent { left: 1 },
            "7 点柴烧 6 点，应剩 1"
        );
        assert_eq!(run.flame(), 3, "助燃烧的是薪火，不是神火");

        assert_eq!(
            run.spend_ember(6),
            EmberSpend::NotEnough { have: 1, need: 6 },
            "不够时不能烧"
        );
        assert_eq!(run.ember(), 1, "失败不能动薪火");
        assert_eq!(run.flame(), 3, "失败也不能动神火");
    }

    /// 助燃与添薪共享同一条护栏：没开神火的局，薪火什么都换不出来。
    ///
    /// 这条单独写，是因为助燃**不读** `flame`——它只读 `ember`。
    /// 只加 `ignite` 的护栏、不加这一条，量具 `SIM_FLAME=0` 那一档
    /// 会靠"助燃白拿装备"绕开基线，而两边都不会报错。
    #[test]
    fn 没开神火的局助燃也换不出东西() {
        let mut run = demo().with_flame(0);
        run.add_ember(20);
        assert_eq!(run.spend_ember(6), EmberSpend::Closed { have: 20, need: 6 });
        assert_eq!(run.ember(), 20);
    }

    /// 一局结束之后不能再烧：那时候再烧出来的装备没有任何意义，
    /// 而"结算页上还能点助燃"会让最终状态与战报对不上。
    #[test]
    fn 一局结束后助燃被拒() {
        let mut run = demo().with_flame(1);
        assert_eq!(run.settle(false).outcome, Outcome::Playing);
        assert_eq!(run.settle(false).outcome, Outcome::Defeated);
        run.add_ember(20);
        assert_eq!(run.spend_ember(6), EmberSpend::Closed { have: 20, need: 6 });
        assert_eq!(run.ember(), 20, "结束的局不该再消耗薪火");
    }

    /// 赊账：上限降了，**当前火必须跟着降到新上限**。
    ///
    /// 只降上限不收火，是这条最容易写出来的错：界面上写着"上限 3"，
    /// 而玩家手里还握着 5 点——下一次输掉时 `flame > 0` 仍然成立，
    /// 于是他会以为"赊账没扣到东西"，直到再输一次才发现不对劲。
    #[test]
    fn 赊账降上限并收走超出的火() {
        let mut run = demo().with_flame(5).with_flame_cap(5);
        assert_eq!(run.shrink_flame_max(2), 2, "5 → 3，收走 2 点");
        assert_eq!(run.flame(), 3);
        assert_eq!(run.flame_max(), 3);

        // 上限降低超过当前值：上限夹到 0，火全部收走。
        let mut low = demo().with_flame(1).with_flame_cap(1);
        assert_eq!(low.shrink_flame_max(2), 1, "1 → 0，那 1 点火被收走");
        assert_eq!(low.flame(), 0, "上限降到 0 时当前火也是 0");
        assert_eq!(low.flame_max(), 0);
        // 已经没火了还能再降：上限照降，但没有东西可收（返回 0 而不是回绕）。
        assert_eq!(low.shrink_flame_max(2), 0, "上限已是 0，收不到东西");
        // 收到 0 之后这一局换不出任何东西：与"没开神火"同一个状态。
        low.add_ember(10);
        assert_eq!(low.ignite(5, 240), Ignite::NotEnough { have: 10, need: 5 });
        assert_eq!(low.faith(), 0);
    }

    /// 棋手加神火上限：正常局 +1，**没开神火的局一点不加**。
    ///
    /// # 为什么第二条比第一条重要
    ///
    /// `flame_max == 0` 在这个结构里是"这一局根本没开神火"的哨兵
    /// （旧口径与量具的 `SIM_FLAME=0`）。若这里把 0 推到 1，
    /// `SIM_FLAME=0` 那一档会凭空长出一点火——量具靠"没有火"测纯推进曲线，
    /// 多的那点火不会让任何断言变红，只会让读数与上一轮不可比。
    /// 这类"读数的基准悄悄漂了"最难查，因为它看起来像数值配平问题。
    #[test]
    fn 加神火上限有界且不碰没开火的局() {
        let mut run = demo().with_flame(5).with_flame_cap(5);
        assert_eq!(run.grow_flame_max(1), 6, "上限 5 → 6");
        assert_eq!(run.flame(), 5, "加的是上限，当前火不动");
        assert_eq!(run.grow_flame_max(250), u8::MAX, "饱和不溢出");

        let mut closed = demo().with_flame(0);
        assert_eq!(closed.flame_max(), 0);
        assert_eq!(closed.grow_flame_max(1), 0, "没开神火的局，上限仍是 0");
    }
}
