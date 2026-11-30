// tools/sim/src/main.rs
// 万神黄昏 · 八流派千局模拟器（v2 · 战斗层）
//
// 用途：回答一个只有战斗层能回答的问题——
//   「成型最难的流派，通关率是不是也最低？」
//   若成立（负相关）→ 成型率方差是纯惩罚，必须拉平（docs/11 §6 方案 B）
//   若不成立（零/正相关）→ 方差是风险回报，可以接受（方案 A）
//
// 无外部依赖，`rustc -O` 直接编译。
//
// 设计约束：
//   1. 公式与 config/*.ron 一致（等级倍率、XP 曲线、敌人曲线、掉落权重 v2.1）
//   2. 战斗判定完全确定性（PV 比较），与 docs/02 的零随机约束一致
//   3. 随机只出现在"内容生成"：词条掉落、触发目标
//   4. 八流派各有独立的战力引擎，不是同一引擎换数值——
//      否则测出来的差异只是大小，不是结构（这是 v1 的根本缺陷）

// ─────────────────────────────────────────────────────────────
// 基础公式
// ─────────────────────────────────────────────────────────────

/// 等级倍率。与 grades.ron 的 slope_segments 完全一致。
/// 锚点：Lv100=1.61  Lv300=4.42  Lv500=9.43  Lv999=27.39
fn level_mult(lv: u16) -> f64 {
    let l = lv as f64;
    let mut m = 1.0;
    if l > 1.0 {
        m += 0.006 * ((l.min(99.0)) - 1.0);
    }
    m += 0.014 * (l - 99.0).clamp(0.0, 200.0);
    m += 0.025 * (l - 299.0).clamp(0.0, 200.0);
    m += 0.036 * (l - 499.0).clamp(0.0, 499.0);
    m
}

/// 升到下一级所需 XP：15 + 1.2L
fn xp_need(lv: u16) -> f64 {
    15.0 + 1.2 * lv as f64
}

/// 单件装备的战力当量
fn gear_pv(tier: u8) -> f64 {
    match tier {
        1 => 50.0,
        2 => 65.0,
        3 => 88.0,
        4 => 120.0,
        5 => 170.0,
        _ => 0.0,
    }
}

/// 升到该阶的累计淬炼石消耗
fn tier_cumulative_cost(tier: u8) -> u32 {
    match tier {
        1 => 0,
        2 => 50,
        3 => 200,
        4 => 600,
        5 => 1500,
        _ => 0,
    }
}

// ─────────────────────────────────────────────────────────────
// 房间表（与 enemies.ron 一致）
// ─────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RoomType {
    Battle,
    Elite,
    Boss,
    NonCombat,
}

impl RoomType {
    fn coeff(self) -> f64 {
        match self {
            RoomType::Battle => 1.0,
            RoomType::Elite => 1.4,
            RoomType::Boss => 1.5,
            RoomType::NonCombat => 0.0,
        }
    }
    fn waves(self) -> u8 {
        match self {
            RoomType::Battle => 3,
            RoomType::Elite => 2,
            RoomType::Boss => 1,
            RoomType::NonCombat => 0,
        }
    }
    fn label(self) -> &'static str {
        match self {
            RoomType::Battle => "战斗",
            RoomType::Elite => "精英",
            RoomType::Boss => "BOSS",
            RoomType::NonCombat => "非战斗",
        }
    }
}

struct RoomDef {
    id: u8,
    act: u8,
    slot: u8,
    ty: RoomType,
    base: f64,
}

fn room_table(enemy_exp: f64) -> Vec<RoomDef> {
    let acts: [(u8, f64, [RoomType; 5]); 3] = [
        (
            1,
            100.0,
            [
                RoomType::Battle,
                RoomType::Battle,
                RoomType::Elite,
                RoomType::NonCombat,
                RoomType::Boss,
            ],
        ),
        (
            2,
            240.0,
            [
                RoomType::Battle,
                RoomType::Battle,
                RoomType::Elite,
                RoomType::NonCombat,
                RoomType::Boss,
            ],
        ),
        (
            3,
            560.0,
            [
                RoomType::Battle,
                RoomType::Battle,
                RoomType::Elite,
                RoomType::NonCombat,
                RoomType::Boss,
            ],
        ),
    ];
    let mut out = Vec::with_capacity(15);
    let mut id = 1u8;
    for (act, base, slots) in acts {
        for (i, ty) in slots.iter().enumerate() {
            let slot = (i + 1) as u8;
            let b = base * enemy_exp.powi(slot as i32 - 1);
            out.push(RoomDef {
                id,
                act,
                slot,
                ty: *ty,
                base: b,
            });
            id += 1;
        }
    }
    out
}

impl RoomDef {
    fn enemy_pv(&self) -> f64 {
        self.base * self.ty.coeff()
    }
    fn player_need(&self) -> f64 {
        self.enemy_pv() * 1.15
    }
}

// ─────────────────────────────────────────────────────────────
// 词条（v2.1：11 条，与 config/factions.ron 同序）
// ─────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Tag {
    Epiphany,
    Offering,
    DivineWar,
    Sacrifice,
    Reincarnation,
    Preparation,
    Rite,
    Alchemy,
    Frostbite,
    Sermon,
    Growth,
}

const TAG_ALL: [Tag; 11] = [
    Tag::Epiphany,
    Tag::Offering,
    Tag::DivineWar,
    Tag::Sacrifice,
    Tag::Reincarnation,
    Tag::Preparation,
    Tag::Rite,
    Tag::Alchemy,
    Tag::Frostbite,
    Tag::Sermon,
    Tag::Growth,
];

/// 通用词条：任何神系都要烧香、都要淬炼。
/// docs/11 的教训——把这两个压到 ×0.4 会打死跨阵营流派。
fn is_common(t: Tag) -> bool {
    matches!(t, Tag::Offering | Tag::Preparation)
}

impl Tag {
    fn idx(self) -> usize {
        match self {
            Tag::Epiphany => 0,
            Tag::Offering => 1,
            Tag::DivineWar => 2,
            Tag::Sacrifice => 3,
            Tag::Reincarnation => 4,
            Tag::Preparation => 5,
            Tag::Rite => 6,
            Tag::Alchemy => 7,
            Tag::Frostbite => 8,
            Tag::Sermon => 9,
            Tag::Growth => 10,
        }
    }
    #[allow(dead_code)]
    fn name(self) -> &'static str {
        match self {
            Tag::Epiphany => "显圣",
            Tag::Offering => "供奉",
            Tag::DivineWar => "神战",
            Tag::Sacrifice => "献祭",
            Tag::Reincarnation => "轮转",
            Tag::Preparation => "备战",
            Tag::Rite => "礼序",
            Tag::Alchemy => "丹成",
            Tag::Frostbite => "霜蚀",
            Tag::Sermon => "布道",
            Tag::Growth => "丰饶",
        }
    }
}

/// 掉落权重 v2.1（factions.ron 的 drop_weights，每行合计 100）
fn drop_weights(room: RoomType) -> [f64; 11] {
    //            epi   of   dw  sac   re  prep rite alch froz serm grow
    match room {
        RoomType::Battle => [13.0, 11.0, 13.0, 7.0, 6.0, 9.0, 11.0, 8.0, 9.0, 6.0, 7.0],
        RoomType::Elite => [9.0, 9.0, 9.0, 13.0, 11.0, 9.0, 9.0, 9.0, 7.0, 6.0, 9.0],
        RoomType::NonCombat => [9.0, 9.0, 9.0, 9.0, 7.0, 11.0, 9.0, 9.0, 9.0, 9.0, 10.0],
        RoomType::Boss => [0.0; 11],
    }
}

// ─────────────────────────────────────────────────────────────
// RNG（xorshift64*，无外部依赖）
// ─────────────────────────────────────────────────────────────

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

// ─────────────────────────────────────────────────────────────
// 八流派（与 config/factions.ron 的 loadouts 一一对应）
// ─────────────────────────────────────────────────────────────

/// 战力引擎类型。八套各不相同——这是本次扩展的核心。
#[derive(Clone, Copy, PartialEq, Debug)]
enum Engine {
    /// 链式：显圣 × 轮转成环，随机分散到全队（乘法在"触发次数"）
    Chain,
    /// 星型：全部触发灌给主 C（乘法在"集中度"，由 dev_w 折算）
    Star,
    /// 延时：丹元累积到阈值一次引爆（乘法在"存量"）
    Delay,
    /// 位次：德望阶梯，全队均匀上升（乘法在"阵型完整度"）
    Rite,
    /// 复用：英灵位反复阵亡，每次给全队（乘法在"死亡次数"）
    Reuse,
    /// 分裂：化身增加单位数（乘法在"单位数量"）
    Split,
    /// 反制：霜蚀削弱敌人需求（乘法长在敌人身上）
    Inversion,
    /// 转化：击杀归化为战力（乘法长在敌人身上）
    Sermon,
}

struct Loadout {
    idx: usize,
    key: &'static str,
    name: &'static str,
    kind: Engine,
    /// 11 词条的目标数量（顺序同 TAG_ALL）
    quota: [u8; 11],
    /// 六个神祇的香火分配比例（和为 1.0）
    faith_split: [f64; 6],
    /// 主 C 的索引
    main: usize,
    /// 本命词条（锁定 ×3.0）
    native: &'static [Tag],
}

fn loadouts() -> Vec<Loadout> {
    vec![
        Loadout {
            idx: 0,
            key: "reincarnation_loop",
            name: "轮回倒转",
            kind: Engine::Chain,
            // 显圣×3 供奉×1 轮转×2 备战×1
            quota: [3, 1, 0, 0, 2, 1, 0, 0, 0, 0, 0],
            faith_split: [0.25, 0.15, 0.15, 0.15, 0.15, 0.15],
            main: 0,
            native: &[Tag::Epiphany, Tag::Reincarnation],
        },
        Loadout {
            idx: 1,
            key: "single_core",
            name: "单核破顶",
            kind: Engine::Star,
            // 神战×3 供奉×2 献祭×1 备战×1
            quota: [0, 2, 3, 1, 0, 1, 0, 0, 0, 0, 0],
            faith_split: [0.70, 0.06, 0.06, 0.06, 0.06, 0.06],
            main: 0,
            native: &[Tag::DivineWar, Tag::Sacrifice, Tag::Sermon],
        },
        Loadout {
            idx: 2,
            key: "delay_ignite",
            name: "养猪延时",
            kind: Engine::Delay,
            // 丹成×3 供奉×2
            quota: [0, 2, 0, 0, 0, 0, 0, 3, 0, 0, 0],
            faith_split: [0.50, 0.10, 0.10, 0.10, 0.10, 0.10],
            main: 0,
            native: &[Tag::Alchemy, Tag::Preparation],
        },
        Loadout {
            idx: 3,
            key: "rite_great_harmony",
            name: "礼序大同",
            kind: Engine::Rite,
            // 礼序×3 供奉×2 显圣×1
            quota: [1, 2, 0, 0, 0, 0, 3, 0, 0, 0, 0],
            faith_split: [0.20, 0.16, 0.16, 0.16, 0.16, 0.16],
            main: 0,
            native: &[Tag::Rite, Tag::Offering],
        },
        Loadout {
            idx: 4,
            key: "einherjar_eternal",
            name: "英灵不灭",
            kind: Engine::Reuse,
            // 献祭×3 神战×1 备战×2
            quota: [0, 0, 1, 3, 0, 2, 0, 0, 0, 0, 0],
            faith_split: [0.20, 0.16, 0.16, 0.16, 0.16, 0.16],
            main: 0,
            native: &[Tag::Sacrifice, Tag::Frostbite],
        },
        Loadout {
            idx: 5,
            key: "avatar_myriad",
            name: "化身千相",
            kind: Engine::Split,
            // 显圣×3 供奉×2 轮转×1
            quota: [3, 2, 0, 0, 1, 0, 0, 0, 0, 0, 0],
            faith_split: [0.25, 0.15, 0.15, 0.15, 0.15, 0.15],
            main: 0,
            native: &[Tag::Epiphany, Tag::Reincarnation],
        },
        Loadout {
            idx: 6,
            key: "frost_inversion",
            name: "霜蚀逆流",
            kind: Engine::Inversion,
            // 霜蚀×3 神战×1 备战×1
            quota: [0, 0, 1, 0, 0, 1, 0, 0, 3, 0, 0],
            faith_split: [0.30, 0.14, 0.14, 0.14, 0.14, 0.14],
            main: 0,
            native: &[Tag::Frostbite],
        },
        Loadout {
            idx: 7,
            key: "sermon_conversion",
            name: "归化布道",
            kind: Engine::Sermon,
            // 布道×2 神战×2 供奉×1
            quota: [0, 1, 2, 0, 0, 0, 0, 0, 0, 2, 0],
            faith_split: [0.25, 0.15, 0.15, 0.15, 0.15, 0.15],
            main: 0,
            native: &[Tag::Sermon, Tag::DivineWar],
        },
    ]
}

// ─────────────────────────────────────────────────────────────
// 可调参数
// ─────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct Params {
    // ── 等级轴 ──
    /// 显圣每触发一次的赠级
    chain_gain: f64,
    /// 神战每触发一次给主神的赠级
    dw_gain: f64,
    /// 供奉每触发一次给主神的赠级
    of_gain: f64,
    /// 献祭每次触发给全队的赠级
    sac_gain: f64,
    /// 每波的触发结算点数量（战斗开始 / 中场 / 结束）
    trigger_points: u8,
    /// 全局引擎倍率（标定用：改这一个数，八流派同比缩放）
    engine_scale: f64,
    /// 每流派的引擎标定系数。目标：让八个流派的「终局 PV/需求」都落在 1.05，
    /// 这样测出来的差异才是结构差异（方差/时机/上限），而不是数值大小。
    /// 由 ⓪ 段的求解器产出，见 docs/12 §3。
    calib: [f64; 8],

    // ── 各流派专属引擎 ──
    /// 丹成：每张每波累积的丹元
    stock_per_wave: f64,
    /// 丹成：引爆阈值
    stock_threshold: f64,
    /// 丹成：引爆时 全队 += 丹元 × 此值
    ignite_mult: f64,
    /// 礼序：每张每波累积的德望
    dew_per_wave: f64,
    /// 礼序：德望升位阈值
    dew_threshold: f64,
    /// 礼序：每升一级 全队 += 阈值 × 此值
    rite_mult: f64,
    /// 化身：每个化身的 PV 倍率
    avatar_pv: f64,
    /// 化身：化身上限
    avatar_max: u8,
    /// 霜蚀：每层削弱的敌方需求
    frost_pv: f64,
    /// 霜蚀层上限（Boss 硬上限的核心开关）
    frost_cap: u8,
    /// 霜蚀：每层每波给全队的赠级（霜封汲取）。
    /// 设 0 则霜蚀是"纯零成长"打法——这是它当前只能活 12% 的原因
    frost_gain: f64,
    /// 敌人曲线的位次指数（enemies.ron 的 1.19）。这是"双稳态"的嫌疑根因
    enemy_exp: f64,
    /// 布道：每个信众的 PV 倍率
    convert_rate: f64,
    /// 布道：信众上限
    convert_max: f64,
    /// 布道：每张每波归化数
    convert_per_wave: f64,

    // ── 战斗与经济 ──
    /// 图腾 + 共鸣的合乘区
    synergy: f64,
    /// 失败重打时敌人战力的折扣
    fail_retry_discount: f64,
    /// 单局淬炼石预算
    stones_total: u32,
    /// 备战每回合提供的额外淬炼进度（折算成淬炼石）
    prep_stone_per_wave: u32,
    /// 香火投放倍率
    faith_mult: f64,
    /// 每次掉落的候选数量（3 = 三选一）
    draft_size: u8,
    /// 单核权重：eff = avg + dev_w × (max − avg)
    dev_w: f64,
    /// 主 C 满级后，溢出等级是否流向最低级队友（docs/09 提出的修法）
    redirect_overflow: bool,

    // ── 掉落节奏 ──
    drops_battle: u8,
    drops_elite: u8,
    drops_noncombat: u8,

    /// 单局诊断输出
    trace: bool,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            chain_gain: 5.0,
            dw_gain: 10.0,
            of_gain: 8.0,
            sac_gain: 4.0,
            trigger_points: 3,
            engine_scale: 1.0,
            // ⓪ 段求解器产出：让八流派「终局 PV/需求」= 1.05
            calib: [
                1.0625, 1.0056, 1.0156, 1.0139, // 轮回 单核 养猪 礼序
                0.8750, 1.2857, 0.6000, 0.5250,  // 英灵 化身 霜蚀 归化
            ],

            stock_per_wave: 2.0,
            stock_threshold: 30.0,
            ignite_mult: 3.2,
            dew_per_wave: 2.0,
            dew_threshold: 12.0,
            rite_mult: 3.0,
            avatar_pv: 0.06,
            avatar_max: 3,
            frost_pv: 0.05,
            frost_cap: 5,
            frost_gain: 3.5,
            enemy_exp: 1.19,
            convert_rate: 0.02,
            convert_max: 12.0,
            convert_per_wave: 2.0,

            synergy: 1.15,
            fail_retry_discount: 0.15,
            stones_total: 1800,
            prep_stone_per_wave: 0,
            faith_mult: 2.5,
            draft_size: 3,
            dev_w: 0.15,
            redirect_overflow: true,

            drops_battle: 1,
            drops_elite: 2,
            drops_noncombat: 1,

            trace: false,
        }
    }
}

// ─────────────────────────────────────────────────────────────
// 神祇状态
// ─────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct GodState {
    lv: u16,
    xp: f64,
}

impl GodState {
    fn new() -> Self {
        GodState { lv: 1, xp: 0.0 }
    }
    /// 香火投入：走 XP 曲线
    fn add_xp(&mut self, mut amount: f64) {
        while self.lv < 999 {
            let need = xp_need(self.lv);
            if amount + self.xp >= need {
                amount -= need - self.xp;
                self.xp = 0.0;
                self.lv += 1;
            } else {
                self.xp += amount;
                return;
            }
        }
    }
}

/// 触发赠级，处理 999 上限与溢出重定向。返回被浪费的等级数。
fn grant(gods: &mut [GodState; 6], target: usize, n: u32, redirect: bool) -> u32 {
    if n == 0 {
        return 0;
    }
    let n = n.min(u16::MAX as u32) as u16;
    let room_at = 999u16.saturating_sub(gods[target].lv);
    if room_at >= n {
        gods[target].lv += n;
        return 0;
    }
    gods[target].lv = 999;
    let over = n - room_at;
    if !redirect {
        return over as u32;
    }
    // 只走一跳，避免递归
    let mut lowest = target;
    for i in 0..6 {
        if gods[i].lv < gods[lowest].lv {
            lowest = i;
        }
    }
    if lowest == target {
        return over as u32;
    }
    let r2 = 999u16 - gods[lowest].lv;
    let put = over.min(r2);
    gods[lowest].lv += put;
    (over - put) as u32
}

// ─────────────────────────────────────────────────────────────
// 流派运行态
// ─────────────────────────────────────────────────────────────

#[derive(Default)]
struct FactionState {
    /// 丹元
    stock: f64,
    /// 德望
    dew: f64,
    /// 德望已升到的档位
    dew_tier: u32,
    /// 信众数
    converts: f64,
    /// 霜蚀层
    frost: u8,
    /// 化身数
    avatars: u8,
    /// 引爆次数
    ignites: u32,
    /// 复活次数
    revives: u32,
    /// 引擎累计发放的等级数
    granted: u64,
    /// 溢出浪费的等级数
    wasted: u64,
}

// ─────────────────────────────────────────────────────────────
// 单局结果
// ─────────────────────────────────────────────────────────────

#[derive(Clone)]
struct RunResult {
    reached_room: u8,
    reached_act: u8,
    cleared: bool,
    failed_at: Option<u8>,
    final_lv_avg: f64,
    final_lv_main: u16,
    tags_collected: usize,
    tags_needed: usize,
    formed: bool,
    formed_room: Option<u8>,
    max_tier: u8,
    t5_achieved: bool,
    essence: u32,
    granted: u64,
    wasted: u64,
    avatars: u8,
    frost: u8,
    converts: f64,
    /// 最后一波（无论胜负）的 PV / 需求。判"双稳态"的核心指标：
    /// 若八流派此值全在 0.4 以下或 1.6 以上，说明没有中间地带
    pv_ratio: f64,
}

// ─────────────────────────────────────────────────────────────
// 战力
// ─────────────────────────────────────────────────────────────

fn team_pv(gods: &[GodState; 6], gear: &[u8; 3], synergy: f64, dev_w: f64) -> f64 {
    //   avg  = 全员平均倍率（所有人都参与战斗，弱者会被先清掉）
    //   max  = 最强单位（单核流的核心：强者可以补弱者的输出空缺）
    //   eff  = avg + dev_w × (max − avg)
    // dev_w 是本模型最不可靠的假设，真实值只能靠实机校准（见 docs/09 §4）
    let mults: Vec<f64> = gods.iter().map(|g| level_mult(g.lv)).collect();
    let avg = mults.iter().sum::<f64>() / 6.0;
    let hi = mults.iter().cloned().fold(0.0f64, f64::max);
    let eff = avg + dev_w * (hi - avg);
    let gpv: f64 = gear.iter().map(|&t| gear_pv(t)).sum();
    100.0 * eff * synergy + gpv
}

// ─────────────────────────────────────────────────────────────
// 八流派战力引擎
// ─────────────────────────────────────────────────────────────

fn apply_engine(
    gods: &mut [GodState; 6],
    tags: &[Tag],
    lo: &Loadout,
    p: &Params,
    fs: &mut FactionState,
    rng: &mut Rng,
    act: u8,
) {
    let cnt = |t: Tag| tags.iter().filter(|&&x| x == t).count() as f64;
    let s = p.engine_scale * p.calib[lo.idx];
    let rd = p.redirect_overflow;

    let grant_main = |gods: &mut [GodState; 6], n: u32, fs: &mut FactionState| {
        if n > 0 {
            fs.wasted += grant(gods, lo.main, n, rd) as u64;
            fs.granted += n as u64;
        }
    };

    match lo.kind {
        // 乘法在「触发次数」：显圣 × (1 + 轮转) × 结算点，随机分散到全队
        Engine::Chain => {
            let depth = (1.0 + cnt(Tag::Reincarnation)).min(8.0);
            let n = (cnt(Tag::Epiphany) * depth * p.trigger_points as f64).round() as u32;
            let g = (p.chain_gain * s).max(0.0).round() as u32;
            for _ in 0..n {
                let t = rng.range(6);
                fs.wasted += grant(gods, t, g, rd) as u64;
                fs.granted += g as u64;
            }
            let of = (cnt(Tag::Offering) * p.of_gain * s).round() as u32;
            grant_main(gods, of, fs);
        }
        // 乘法在「集中度」：全部灌给主 C，由 dev_w 折算成队伍战力
        Engine::Star => {
            let dw = (cnt(Tag::DivineWar) * p.trigger_points as f64 * p.dw_gain * s).round() as u32;
            let of = (cnt(Tag::Offering) * p.of_gain * s).round() as u32;
            let sac = (cnt(Tag::Sacrifice) * p.sac_gain * s * 2.0).round() as u32;
            grant_main(gods, dw, fs);
            grant_main(gods, of, fs);
            grant_main(gods, sac, fs);
        }
        // 乘法在「存量」：前期不涨，攒到阈值一次引爆
        Engine::Delay => {
            let al = cnt(Tag::Alchemy);
            if al > 0.0 {
                fs.stock += al * p.stock_per_wave;
                if fs.stock >= p.stock_threshold {
                    let burst = fs.stock;
                    fs.stock = 0.0;
                    fs.ignites += 1;
                    let per = (burst * p.ignite_mult * s).round() as u32;
                    for i in 0..6 {
                        fs.wasted += grant(gods, i, per, false) as u64;
                        fs.granted += per as u64;
                    }
                }
            }
            let of = (cnt(Tag::Offering) * p.of_gain * s).round() as u32;
            grant_main(gods, of, fs);
        }
        // 乘法在「阵型完整度」：德望阶梯，全队均匀上升（无随机、无方差）
        Engine::Rite => {
            let r = cnt(Tag::Rite);
            if r > 0.0 {
                fs.dew += r * p.dew_per_wave;
                let tier = (fs.dew / p.dew_threshold).floor() as u32;
                if tier > fs.dew_tier {
                    let steps = (tier - fs.dew_tier) as f64;
                    fs.dew_tier = tier;
                    let per = (p.dew_threshold * p.rite_mult * steps * s).round() as u32;
                    for i in 0..6 {
                        fs.wasted += grant(gods, i, per, false) as u64;
                        fs.granted += per as u64;
                    }
                }
            }
            let of = (cnt(Tag::Offering) * p.of_gain * s).round() as u32;
            grant_main(gods, of, fs);
        }
        // 乘法在「死亡次数」：英灵位让主力反复阵亡，每次给全队加级
        Engine::Reuse => {
            let sac = cnt(Tag::Sacrifice);
            if sac > 0.0 {
                let revivals = (1.0 + sac / 2.0).min(2.0) as u32;
                let per = (sac * p.sac_gain * s).round() as u32;
                for _ in 0..revivals {
                    for i in 0..6 {
                        fs.wasted += grant(gods, i, per, false) as u64;
                        fs.granted += per as u64;
                    }
                    fs.revives += 1;
                }
            }
            let dw = (cnt(Tag::DivineWar) * p.trigger_points as f64 * p.dw_gain * s * 0.5).round() as u32;
            grant_main(gods, dw, fs);
        }
        // 乘法在「单位数量」：化身增加参战单位，PV 乘区（等级略低）
        Engine::Split => {
            let depth = (1.0 + cnt(Tag::Reincarnation)).min(8.0);
            let n = (cnt(Tag::Epiphany) * depth * p.trigger_points as f64).round() as u32;
            let g = (p.chain_gain * 0.7 * s).round() as u32;
            for _ in 0..n {
                let t = rng.range(6);
                fs.wasted += grant(gods, t, g, rd) as u64;
                fs.granted += g as u64;
            }
            let ep = cnt(Tag::Epiphany) as u8;
            fs.avatars = ep.min(p.avatar_max);
            let of = (cnt(Tag::Offering) * p.of_gain * s).round() as u32;
            grant_main(gods, of, fs);
        }
        // 乘法长在「敌人身上」：不升自己，削敌人
        Engine::Inversion => {
            let fr = cnt(Tag::Frostbite);
            fs.frost = ((fr * 2.0) as u8).min(p.frost_cap);
            // 霜封汲取：被冰封的敌人成为养料。设 frost_gain=0 即"纯零成长"对照组
            if p.frost_gain > 0.0 && fs.frost > 0 {
                let per = (fs.frost as f64 * p.frost_gain * s).round() as u32;
                for i in 0..6 {
                    fs.wasted += grant(gods, i, per, false) as u64;
                    fs.granted += per as u64;
                }
            }
            let dw = (cnt(Tag::DivineWar) * p.trigger_points as f64 * p.dw_gain * s).round() as u32;
            grant_main(gods, dw, fs);
        }
        // 乘法长在「敌人身上」：击杀归化为战力，敌人越强转化越多
        Engine::Sermon => {
            let se = cnt(Tag::Sermon);
            if se > 0.0 {
                // 敌人等级越高越难归化：幕三只剩 30%
                let act_rate = match act {
                    1 => 1.0,
                    2 => 0.6,
                    _ => 0.3,
                };
                fs.converts = (fs.converts + se * p.convert_per_wave * act_rate).min(p.convert_max);
            }
            let dw = (cnt(Tag::DivineWar) * p.trigger_points as f64 * p.dw_gain * s).round() as u32;
            grant_main(gods, dw, fs);
            let of = (cnt(Tag::Offering) * p.of_gain * s).round() as u32;
            grant_main(gods, of, fs);
        }
    }
}

// ─────────────────────────────────────────────────────────────
// 单局模拟
// ─────────────────────────────────────────────────────────────

fn simulate(p: &Params, lo: &Loadout, rng: &mut Rng) -> RunResult {
    let rooms = room_table(p.enemy_exp);
    let mut gods = [GodState::new(); 6];
    let mut tags: Vec<Tag> = Vec::new();
    let mut gear = [1u8; 3];
    let mut faith_pool = 0.0f64;
    let mut total_faith = 0.0f64;
    let mut stones = 0u32;
    let mut flame = 3u8;
    let mut wave_no = 0u32;
    let mut formed_room: Option<u8> = None;
    let needed: usize = lo.quota.iter().map(|&x| x as usize).sum();
    let mut failed_at: Option<u8>;
    let mut fs = FactionState::default();
    let mut last_ratio = 0.0f64;

    for room in &rooms {
        if room.ty == RoomType::NonCombat {
            stones += 150;
            apply_upgrades(&mut gear, &mut stones);
            for _ in 0..p.drops_noncombat {
                draft_tag(&mut tags, lo, RoomType::NonCombat, p, rng);
            }
            check_formed(&tags, lo, room.id, &mut formed_room);
            continue;
        }

        let mut room_failed = false;
        for w in 0..room.ty.waves() {
            wave_no += 1;
            // ① 香火入账
            faith_pool += (500.0 + 100.0 * (wave_no - 1) as f64) * p.faith_mult;
            if w == 0 {
                faith_pool += match room.ty {
                    RoomType::Battle => 500.0,
                    RoomType::Elite => 800.0,
                    RoomType::Boss => 1500.0,
                    RoomType::NonCombat => 0.0,
                } * p.faith_mult;
            }
            // ② 分香火 → 等级
            total_faith += faith_pool;
            for i in 0..6 {
                let share = faith_pool * lo.faith_split[i];
                gods[i].add_xp(share);
            }
            faith_pool = 0.0;
            // ③ 流派引擎
            apply_engine(&mut gods, &tags, lo, p, &mut fs, rng, room.act);
            // ④ 战斗判定
            let pv_base = team_pv(&gods, &gear, p.synergy, p.dev_w);
            let pv_mult = 1.0 + p.avatar_pv * fs.avatars as f64;
            let freeze = 1.0 - p.frost_pv * fs.frost as f64;
            let need = room.player_need() * (1.0 - p.fail_retry_discount.min(0.5)) * freeze;
            let mut pv = pv_base * pv_mult;
            if fs.converts > 0.0 {
                pv += need * p.convert_rate * fs.converts;
            }
            last_ratio = if need > 0.0 { pv / need } else { 0.0 };
            if p.trace {
                let avg = gods.iter().map(|g| g.lv as f64).sum::<f64>() / 6.0;
                let hi = gods.iter().map(|g| g.lv).max().unwrap();
                println!(
                    "  房{:>2} {:<4} 波{} | 香火 {:>8.0} | 全队LV {:>5.1} (最高 {:>3}) | 词条 {:>2} | 装 T{}T{}T{} | 化身{} 霜蚀{} 信众{:.0} 丹元{:.0} | PV {:>8.1} / 需求 {:>7.1} {}",
                    room.id, room.ty.label(), w + 1,
                    total_faith, avg, hi, tags.len(),
                    gear[0], gear[1], gear[2],
                    fs.avatars, fs.frost, fs.converts, fs.stock,
                    pv, need,
                    if pv >= need { "胜" } else { "败 <<<" }
                );
            }
            if pv < need {
                flame = flame.saturating_sub(1);
                if flame == 0 {
                    failed_at = Some(room.id);
                    return finish(room, false, &gods, &tags, needed, formed_room, &gear, failed_at, &fs, lo, last_ratio);
                }
                room_failed = true;
                break;
            }
        }

        if room_failed {
            failed_at = Some(room.id);
            return finish(room, false, &gods, &tags, needed, formed_room, &gear, failed_at, &fs, lo, last_ratio);
        }

        // ⑤ 房间奖励
        let drops = match room.ty {
            RoomType::Battle => p.drops_battle,
            RoomType::Elite => {
                stones += 350;
                p.drops_elite
            }
            RoomType::Boss => {
                stones += 150;
                0
            }
            RoomType::NonCombat => 0,
        };
        for _ in 0..drops {
            draft_tag(&mut tags, lo, room.ty, p, rng);
        }
        if p.prep_stone_per_wave > 0 {
            stones += p.prep_stone_per_wave * room.ty.waves() as u32;
        }
        apply_upgrades(&mut gear, &mut stones);
        check_formed(&tags, lo, room.id, &mut formed_room);
    }

    finish(&rooms[14], true, &gods, &tags, needed, formed_room, &gear, None, &fs, lo, last_ratio)
}

#[allow(clippy::too_many_arguments)]
fn finish(
    room: &RoomDef,
    cleared: bool,
    gods: &[GodState; 6],
    tags: &[Tag],
    needed: usize,
    formed_room: Option<u8>,
    gear: &[u8; 3],
    failed_at: Option<u8>,
    fs: &FactionState,
    lo: &Loadout,
    pv_ratio: f64,
) -> RunResult {
    let avg = gods.iter().map(|g| g.lv as f64).sum::<f64>() / 6.0;
    let max_tier = *gear.iter().max().unwrap();
    let essence = if cleared {
        (room.id as u32) * 8 + 3 * 15 + 3 * 40 + 100
    } else {
        let r = failed_at.unwrap_or(1) as u32;
        r * 8
    };
    RunResult {
        reached_room: if cleared { 15 } else { failed_at.unwrap_or(1) },
        reached_act: room.act,
        cleared,
        failed_at,
        final_lv_avg: avg,
        final_lv_main: gods[lo.main].lv,
        tags_collected: tags.len(),
        tags_needed: needed,
        formed: formed_room.is_some(),
        formed_room,
        max_tier,
        t5_achieved: max_tier >= 5,
        essence,
        granted: fs.granted,
        wasted: fs.wasted,
        avatars: fs.avatars,
        frost: fs.frost,
        converts: fs.converts,
        pv_ratio,
    }
}

// ─────────────────────────────────────────────────────────────
// 掉落（阵营锁定 ×3.0 / 通用不压制 / 其他 ×0.4）
// ─────────────────────────────────────────────────────────────

const LOCK_PRIMARY: f64 = 3.0;
const LOCK_COMMON: f64 = 1.0;
const LOCK_OTHER: f64 = 0.4;

fn lock_mult(lo: &Loadout, t: Tag) -> f64 {
    if lo.native.contains(&t) {
        LOCK_PRIMARY
    } else if is_common(t) {
        LOCK_COMMON
    } else {
        LOCK_OTHER
    }
}

fn roll_tag(lo: &Loadout, room: RoomType, rng: &mut Rng) -> Tag {
    let base = drop_weights(room);
    let w: Vec<f64> = TAG_ALL
        .iter()
        .enumerate()
        .map(|(i, &t)| base[i] * lock_mult(lo, t))
        .collect();
    let total: f64 = w.iter().sum();
    if total <= 0.0 {
        return Tag::Epiphany;
    }
    let mut r = rng.next_f64() * total;
    for (i, &wi) in w.iter().enumerate() {
        if r < wi {
            return TAG_ALL[i];
        }
        r -= wi;
    }
    Tag::Epiphany
}

/// 掉落：生成 draft_size 个候选，玩家挑缺口最大的那个。
fn draft_tag(tags: &mut Vec<Tag>, lo: &Loadout, room: RoomType, p: &Params, rng: &mut Rng) {
    let mut best: Option<(Tag, i32)> = None;
    for _ in 0..p.draft_size.max(1) {
        let cand = roll_tag(lo, room, rng);
        let i = cand.idx();
        let quota = lo.quota[i] as i32;
        if quota == 0 {
            continue;
        }
        let have = tags.iter().filter(|&&t| t == cand).count() as i32;
        let gap = quota - have;
        if gap <= 0 {
            continue;
        }
        if best.map_or(true, |(_, g)| gap > g) {
            best = Some((cand, gap));
        }
    }
    if let Some((t, _)) = best {
        tags.push(t);
    }
}

fn check_formed(tags: &[Tag], lo: &Loadout, room: u8, formed_room: &mut Option<u8>) {
    if formed_room.is_some() {
        return;
    }
    let full = TAG_ALL.iter().enumerate().all(|(i, &t)| {
        tags.iter().filter(|&&x| x == t).count() as u8 >= lo.quota[i]
    });
    if full {
        *formed_room = Some(room);
    }
}

/// 装备升阶：优先铺 T3，再集中升第 1 件
fn apply_upgrades(gear: &mut [u8; 3], stones: &mut u32) {
    let mut progress = true;
    while progress {
        progress = false;
        for i in 0..3 {
            if gear[i] >= 5 {
                continue;
            }
            let next = gear[i] + 1;
            let cost = tier_cumulative_cost(next) - tier_cumulative_cost(gear[i]);
            if *stones >= cost {
                let priority = if gear[i] < 3 {
                    true
                } else {
                    gear[0] == 3 || gear[0] >= gear[i]
                };
                if priority {
                    *stones -= cost;
                    gear[i] = next;
                    progress = true;
                }
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────
// 统计
// ─────────────────────────────────────────────────────────────

#[derive(Default)]
struct Stats {
    runs: u32,
    cleared: u32,
    act1_alive: u32,
    act2_alive: u32,
    formed: u32,
    /// 已成型局中的通关数（分离"结构强度"与"成型概率"的关键指标）
    formed_win: u32,
    formed_room_sum: u64,
    formed_count: u32,
    lv_avg_sum: f64,
    lv_main_sum: u64,
    t5: u32,
    tags_sum: u64,
    essence_sum: u64,
    granted_sum: u64,
    wasted_sum: u64,
    avatars_sum: f64,
    frost_sum: f64,
    converts_sum: f64,
    pv_ratio_sum: f64,
    fail_hist: std::collections::BTreeMap<u8, u32>,
}

impl Stats {
    fn add(&mut self, r: &RunResult) {
        self.runs += 1;
        if r.cleared {
            self.cleared += 1;
            self.act1_alive += 1;
            self.act2_alive += 1;
        } else {
            if r.reached_room >= 6 {
                self.act1_alive += 1;
            }
            if r.reached_room >= 11 {
                self.act2_alive += 1;
            }
            if let Some(f) = r.failed_at {
                *self.fail_hist.entry(f).or_insert(0) += 1;
            }
        }
        if r.formed {
            self.formed += 1;
            self.formed_room_sum += r.formed_room.unwrap() as u64;
            self.formed_count += 1;
            if r.cleared {
                self.formed_win += 1;
            }
        }
        self.lv_avg_sum += r.final_lv_avg;
        self.lv_main_sum += r.final_lv_main as u64;
        if r.t5_achieved {
            self.t5 += 1;
        }
        self.tags_sum += r.tags_collected as u64;
        self.essence_sum += r.essence as u64;
        self.granted_sum += r.granted;
        self.wasted_sum += r.wasted;
        self.avatars_sum += r.avatars as f64;
        self.frost_sum += r.frost as f64;
        self.converts_sum += r.converts;
        self.pv_ratio_sum += r.pv_ratio;
    }

    fn pct(&self, n: u32) -> f64 {
        if self.runs == 0 {
            0.0
        } else {
            100.0 * n as f64 / self.runs as f64
        }
    }
    /// 已成型局的通关率
    fn formed_win_rate(&self) -> f64 {
        if self.formed == 0 {
            0.0
        } else {
            100.0 * self.formed_win as f64 / self.formed as f64
        }
    }
    fn avg_formed_room(&self) -> f64 {
        if self.formed_count == 0 {
            0.0
        } else {
            self.formed_room_sum as f64 / self.formed_count as f64
        }
    }
}

// ─────────────────────────────────────────────────────────────
// 主流程
// ─────────────────────────────────────────────────────────────

const N_RUNS: u32 = 1000;
/// 全局难度总闸的定案值（由 ⑥ 段扫描确定）
const FINAL_SCALE: f64 = 0.92;

/// 某流派在给定参数下的平均「终局 PV/需求」
fn mean_ratio(p: &Params, li: usize, n: u32, seed: u64) -> f64 {
    let los = loadouts();
    let mut sum = 0.0;
    for i in 0..n {
        let mut rng = Rng::new(seed ^ ((i as u64) << 17) ^ (li as u64 * 7919));
        sum += simulate(p, &los[li], &mut rng).pv_ratio;
    }
    sum / n as f64
}

/// 二分求解该流派的标定系数，使其 PV/需求 命中 target
fn solve_calib(base: &Params, li: usize, target: f64) -> f64 {
    let mut lo = 0.10f64;
    let mut hi = 8.0f64;
    for _ in 0..26 {
        let mid = (lo + hi) / 2.0;
        let mut p = *base;
        p.calib[li] = mid;
        let r = mean_ratio(&p, li, 400, 0x0C0C);
        if r < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

fn run_suite(p: &Params, seed0: u64) -> Vec<(Loadout, Stats)> {
    let los = loadouts();
    let mut out = Vec::new();
    for (li, lo) in los.into_iter().enumerate() {
        let mut st = Stats::default();
        for i in 0..N_RUNS {
            let mut rng = Rng::new(
                seed0 ^ ((i as u64) << 17) ^ (li as u64 * 7919) ^ (i as u64 * 31),
            );
            let r = simulate(p, &lo, &mut rng);
            st.add(&r);
        }
        out.push((lo, st));
    }
    out
}

fn print_suite(title: &str, p: &Params) {
    println!("\n{}", "─".repeat(126));
    println!("{}", title);
    println!("{}", "─".repeat(126));
    println!(
        "{:<12} {:>8} {:>9} {:>8} {:>7} {:>8} {:>8} {:>8} {:>9} {:>7}",
        "流派", "幕一存活", "终局胜率", "成型率", "成型房", "成型后胜率", "全队LV", "PV/需求", "溢出浪费", "词条"
    );
    let suite = run_suite(p, 0x5EED_1234);
    let mut formed_rates = Vec::new();
    let mut formed_wins = Vec::new();
    for (lo, st) in &suite {
        let over_pct = if st.granted_sum > 0 {
            100.0 * st.wasted_sum as f64 / st.granted_sum as f64
        } else {
            0.0
        };
        println!(
            "{:<12} {:>7.1}% {:>8.1}% {:>7.1}% {:>7.1} {:>7.1}% {:>8.0} {:>8.2} {:>8.1}% {:>7.2}",
            lo.name,
            st.pct(st.act1_alive),
            st.pct(st.cleared),
            st.pct(st.formed),
            st.avg_formed_room(),
            st.formed_win_rate(),
            st.lv_avg_sum / st.runs as f64,
            st.pv_ratio_sum / st.runs as f64,
            over_pct,
            st.tags_sum as f64 / st.runs as f64,
        );
        formed_rates.push(st.pct(st.formed));
        formed_wins.push(st.formed_win_rate());
    }

    // 卡关分布
    for (lo, st) in &suite {
        let mut top: Vec<(u8, u32)> = st.fail_hist.iter().map(|(&k, &v)| (k, v)).collect();
        top.sort_by(|a, b| b.1.cmp(&a.1));
        top.truncate(3);
        let s: Vec<String> = top.iter().map(|(r, c)| format!("房{} {}", r, c)).collect();
        println!("  {:<10} 卡关 Top3: {}", lo.name, s.join(" / "));
    }

    let r = pearson(&formed_rates, &formed_wins);
    println!(
        "\n  成型率 ↔ 成型后胜率 相关系数 r = {:+.3}  （负 = 越难成型越弱 = 方差是纯惩罚；零/正 = 风险回报）",
        r
    );
}

/// 皮尔逊相关系数
fn pearson(xs: &[f64], ys: &[f64]) -> f64 {
    let n = xs.len() as f64;
    if n < 2.0 {
        return 0.0;
    }
    let mx = xs.iter().sum::<f64>() / n;
    let my = ys.iter().sum::<f64>() / n;
    let mut num = 0.0;
    let mut dx2 = 0.0;
    let mut dy2 = 0.0;
    for i in 0..xs.len() {
        let dx = xs[i] - mx;
        let dy = ys[i] - my;
        num += dx * dy;
        dx2 += dx * dx;
        dy2 += dy * dy;
    }
    if dx2 <= 0.0 || dy2 <= 0.0 {
        return 0.0;
    }
    num / (dx2.sqrt() * dy2.sqrt())
}

fn main() {
    println!("╔══════════════════════════════════════════════════════════════════════════════════════════════════════════╗");
    println!("║  万神黄昏 · 八流派千局模拟（战斗层 v2）                                                                  ║");
    println!(
        "║  每流派 {} 局 · 11 词条 / 8 引擎 · 公式与 config/*.ron 同口径                                              ║",
        N_RUNS
    );
    println!("╚══════════════════════════════════════════════════════════════════════════════════════════════════════════╝");

    // ⓪ 标定：先让八流派站在同一条战力起跑线上
    println!("\n{}", "═".repeat(126));
    println!("⓪ 引擎标定（求解每流派的系数，使「终局 PV/需求」= 1.05）");
    println!("  目的：把「数值大小」这个干扰项消掉，剩下的差异才是「结构差异」");
    println!("{}", "═".repeat(126));
    let raw = Params::default();
    let los_solve = loadouts();
    println!(
        "  {:<12} {:>10} {:>10} {:>12} {:>12}",
        "流派", "原始比值", "标定系数", "标定后比值", "全队LV"
    );
    let mut calib = [1.0f64; 8];
    for (i, lo) in los_solve.iter().enumerate() {
        let before = mean_ratio(&raw, i, 400, 0x0C0C);
        let c = solve_calib(&raw, i, 1.05);
        calib[i] = c;
        let mut pp = raw;
        pp.calib[i] = c;
        let after = mean_ratio(&pp, i, 400, 0x0C0C);
        let mut st = Stats::default();
        for k in 0..400u32 {
            let mut rng = Rng::new(0x0C0C ^ ((k as u64) << 17) ^ (i as u64 * 7919));
            st.add(&simulate(&pp, &los_solve[i], &mut rng));
        }
        println!(
            "  {:<12} {:>10.2} {:>10.3} {:>12.2} {:>12.0}",
            lo.name,
            before,
            c,
            after,
            st.lv_avg_sum / st.runs as f64
        );
    }
    println!("\n  // 粘贴进 Params::default()：");
    println!("  calib: {:?},", calib);

    let mut base = Params::default();
    base.calib = calib;
    // 定案难度总闸：⑥ 段扫描显示 0.92 时中位数 ≈ 50%
    let final_p = {
        let mut p = base;
        p.engine_scale = FINAL_SCALE;
        p
    };

    // ① 单局诊断：默认追踪化身千相；命令行传流派序号可换（0..7）
    let trace_idx: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let los_all = loadouts();
    println!("\n{}", "═".repeat(126));
    println!(
        "① 单局诊断（{} · 逐波 PV vs 需求）",
        los_all[trace_idx].name
    );
    println!("{}", "═".repeat(126));
    {
        let mut p = base;
        p.trace = true;
        let mut rng = Rng::new(0xDEAD_BEEF);
        let r = simulate(&p, &los_all[trace_idx], &mut rng);
        println!(
            "  → {} / 卡在房 {} / 全队均级 {:.0} / 主C {} / 词条 {}/{} / 引擎发放 {} 级 / 溢出浪费 {} 级",
            if r.cleared { "通关" } else { "陨落" },
            r.reached_room,
            r.final_lv_avg,
            r.final_lv_main,
            r.tags_collected,
            r.tags_needed,
            r.granted,
            r.wasted
        );
    }

    // ① 基准
    print_suite("② 八流派基准（三选一 / 掉落节奏 1-2-1 / 溢出重定向 ON / 霜蚀层上限 5）", &base);

    // ② 分离结构强度与成型概率
    println!("\n{}", "═".repeat(126));
    println!("③ 成型难度 vs 结构强度（回答 docs/11 §6 的 A/B 抉择）");
    println!("{}", "═".repeat(126));
    println!("  {:<12} {:>9} {:>9} {:>10} {:>12}  判定", "流派", "成型率", "成型房", "成型后胜率", "期望胜率");
    let suite = run_suite(&final_p, 0x5EED_1234);
    let mut rows: Vec<(String, f64, f64, f64)> = Vec::new();
    for (lo, st) in &suite {
        let expect = st.pct(st.formed) / 100.0 * st.formed_win_rate();
        println!(
            "  {:<12} {:>8.1}% {:>9.1} {:>9.1}% {:>11.1}%  {}",
            lo.name,
            st.pct(st.formed),
            st.avg_formed_room(),
            st.formed_win_rate(),
            expect,
            if st.formed_win_rate() >= 50.0 { "成型即强" } else { "" }
        );
        rows.push((lo.name.to_string(), st.pct(st.formed), st.avg_formed_room(), st.formed_win_rate()));
    }
    {
        let f: Vec<f64> = rows.iter().map(|r| r.1).collect();
        let w: Vec<f64> = rows.iter().map(|r| r.3).collect();
        let fr: Vec<f64> = rows.iter().map(|r| r.2).collect();
        println!("\n  成型率 ↔ 成型后胜率        r = {:+.3}", pearson(&f, &w));
        println!("  成型房（越晚越难）↔ 成型后胜率  r = {:+.3}", pearson(&fr, &w));
        println!("  → r ≥ 0：成型越难，成型后越强 → 方差是风险回报，选方案 A（接受方差 + 风险补偿）");
        println!("  → r < 0：成型越难，成型后还更弱 → 方差是纯惩罚，选方案 B（拉平词条种类数）");
    }

    // ④ 溢出重定向
    println!("\n{}", "═".repeat(126));
    println!("④ 主 C 溢出重定向（docs/09 提出的修法：满级后多余触发流向最低级队友）");
    println!("{}", "═".repeat(126));
    println!("  {:<12} {:>12} {:>12} {:>12} {:>12}", "流派", "OFF 胜率", "ON 胜率", "OFF 主C", "ON 主C");
    for (lo, st_off) in run_suite(&{ let mut p = final_p; p.redirect_overflow = false; p }, 0xAA01).iter() {
        let mut p_on = final_p;
        p_on.redirect_overflow = true;
        let los = loadouts();
        let idx = los.iter().position(|x| x.key == lo.key).unwrap();
        let st_on = {
            let mut st = Stats::default();
            for i in 0..N_RUNS {
                let mut rng = Rng::new(0xAA01 ^ ((i as u64) << 17) ^ (idx as u64 * 7919));
                st.add(&simulate(&p_on, &los[idx], &mut rng));
            }
            st
        };
        println!(
            "  {:<12} {:>11.1}% {:>11.1}% {:>12} {:>12}",
            lo.name,
            st_off.pct(st_off.cleared),
            st_on.pct(st_on.cleared),
            st_off.lv_main_sum / st_off.runs as u64,
            st_on.lv_main_sum / st_on.runs as u64,
        );
    }

    // ⑤ 霜蚀 Boss 上限（证红）
    println!("\n{}", "═".repeat(126));
    println!("⑤ 霜蚀层上限（证红：上限 5 是不是必要的，还是过度设计）");
    println!("{}", "═".repeat(126));
    println!("  {:<14} {:>10} {:>10} {:>14}", "霜蚀上限", "霜蚀流胜率", "全队均级", "全流派最高胜率");
    for cap in [3u8, 5, 8, 15] {
        let mut p = final_p;
        p.frost_cap = cap;
        let s = run_suite(&p, 0xBB02);
        let f = s.iter().find(|(l, _)| l.key == "frost_inversion").unwrap();
        let best = s.iter().map(|(_, st)| st.pct(st.cleared)).fold(0.0f64, f64::max);
        println!(
            "  {:<14} {:>9.1}% {:>10.0} {:>13.1}%",
            format!("{} 层", cap),
            f.1.pct(f.1.cleared),
            f.1.lv_avg_sum / f.1.runs as f64,
            best
        );
    }

    // ⑧ 敌人曲线斜率：这是"双稳态"的嫌疑根因
    println!("\n{}", "═".repeat(126));
    println!("⑧ 敌人曲线位次指数（enemies.ron 的 1.19）—— 胜率分布是连续还是开关？");
    println!("{}", "═".repeat(126));
    println!("  {:<8} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>7}",
        "指数", "轮回", "单核", "养猪", "礼序", "英灵", "化身", "霜蚀", "归化", "极差");
    for exp in [1.19, 1.16, 1.13, 1.10, 1.07] {
        let mut p = final_p;
        p.enemy_exp = exp;
        let s8 = run_suite(&p, 0xEE05);
        let v: Vec<f64> = s8.iter().map(|(_, st)| st.pct(st.cleared)).collect();
        let spread = v.iter().cloned().fold(0.0f64, f64::max) - v.iter().cloned().fold(100.0f64, f64::min);
        print!("  {:<8.2}", exp);
        for x in &v { print!("{:>9.1}%", x); }
        println!("{:>7.0}pp", spread);
    }
    println!("  （极差小 = 八流派被拉平；极差大 = 斜率决定了谁生谁死，与流派无关）");

    // ⑥ 引擎倍率标定
    println!("\n{}", "═".repeat(126));
    println!("⑥ 引擎倍率标定（改 engine_scale 一个数，八流派同比缩放，看是否能把中位数推到 45%）");
    println!("{}", "═".repeat(126));
    print!("  {:<10}", "倍率");
    for (lo, _) in run_suite(&base, 1).iter() {
        print!("{:>9}", lo.name.chars().take(4).collect::<String>());
    }
    println!("{:>9}{:>8}", "中位数", "极差");
    for sc in [0.80, 0.85, 0.88, 0.90, 0.92, 0.95, 1.00, 1.10] {
        let mut p = final_p;
        p.engine_scale = sc;
        let s = run_suite(&p, 0xCC03);
        let v: Vec<f64> = s.iter().map(|(_, st)| st.pct(st.cleared)).collect();
        let mut sorted = v.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = (sorted[3] + sorted[4]) / 2.0;
        let spread = sorted[7] - sorted[0];
        print!("  {:<10.2}", sc);
        for x in &v {
            print!("{:>8.1}%", x);
        }
        println!("{:>8.1}%{:>7.0}pp", med, spread);
    }

    // ⑦ dev_w 敏感度
    println!("\n{}", "═".repeat(126));
    println!("⑦ 单核权重 dev_w 敏感度（eff = avg + dev_w × (max − avg)）——本模型最不可靠的假设");
    println!("{}", "═".repeat(126));
    println!("  {:<10} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}", "dev_w", "轮回", "单核", "养猪", "礼序", "英灵", "化身", "霜蚀", "归化");
    for dw in [0.00, 0.10, 0.15, 0.25, 0.40] {
        let mut p = final_p;
        p.dev_w = dw;
        let s = run_suite(&p, 0xDD04);
        print!("  {:<10.2}", dw);
        for (_, st) in s.iter() {
            print!("{:>8.1}%", st.pct(st.cleared));
        }
        println!();
    }

    // ⑨ 定案：把全局总闸调到中位数 ≈45%
    print_suite(
        &format!("⑨ 定案参数（engine_scale = {:.2}）—— 这才是可交付的配平基线", FINAL_SCALE),
        &final_p,
    );

    // ⑩ 掉落节奏：与 tools/sim2 的「11 次掉落」对齐
    println!("\n{}", "═".repeat(126));
    println!("⑩ 掉落节奏对成型率的影响（tools/sim2 定案 11 次掉落，本模拟器默认 15 次）");
    println!("{}", "═".repeat(126));
    println!("  {:<14} {:>8} {:>10} {:>10} {:>12}", "节奏(战斗/精英/杂)", "总掉落", "成型率均值", "成型房均值", "终局胜率均值");
    for (b, e, n) in [(1u8, 2u8, 1u8), (1, 1, 1), (1, 2, 0), (1, 1, 0)] {
        let mut p = final_p;
        p.drops_battle = b;
        p.drops_elite = e;
        p.drops_noncombat = n;
        let total = 6 * b + 3 * e + 3 * n;
        let s10 = run_suite(&p, 0xFF06);
        let fr: f64 = s10.iter().map(|(_, st)| st.pct(st.formed)).sum::<f64>() / 8.0;
        let fm: f64 = s10.iter().filter(|(_, st)| st.formed_count > 0)
            .map(|(_, st)| st.avg_formed_room()).sum::<f64>()
            / s10.iter().filter(|(_, st)| st.formed_count > 0).count() as f64;
        let wr: f64 = s10.iter().map(|(_, st)| st.pct(st.cleared)).sum::<f64>() / 8.0;
        println!("  {:<14} {:>8} {:>9.1}% {:>10.1} {:>11.1}%",
            format!("{}-{}-{}", b, e, n), total, fr, fm, wr);
    }
    println!("  → 若 1-2-1（15 次）与 sim2 的 11 次差距 >10pp，两份报告必须统一口径才能对比。");

    println!("\n{}", "═".repeat(126));
    println!("判定标准由 docs/10 §9 与 docs/11 §6 共同定义。模型局限见 docs/12 §7。");
}
