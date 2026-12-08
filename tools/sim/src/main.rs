// tools/sim/src/main.rs
// 水浒108 · 八流派千局模拟器（v2 · 战斗层）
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
// 依赖与全局数据
// ─────────────────────────────────────────────────────────────

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use tog_config::Config;
use tog_config::enemies::LayoutCfg;
use tog_config::party::{PartyFile, UnitSnap};
use tog_core::PowerModel;
use tog_core::Rules;
use tog_core::combat::{Battle, BattleRules, BoardPos, Side, Unit};
use tog_core::pilot::PilotProgress;

static CONFIG: OnceLock<Config> = OnceLock::new();
static RULES: OnceLock<Rules> = OnceLock::new();

/// 配置在 main 里一次性加载：模拟器的每一处公式都从这里取数，
/// 不再保留"本地抄一份"的公式副本。
fn init_config() -> Result<(), String> {
    let dir = Config::default_dir();
    let cfg = Config::load_dir(&dir).map_err(|e| format!("{}：{e}", dir.display()))?;
    cfg.validate()
        .map_err(|e| format!("{}：{e}", dir.display()))?;
    let rules = cfg.rules().map_err(|e| format!("{}：{e}", dir.display()))?;
    let _ = RULES.set(rules);
    let _ = CONFIG.set(cfg);
    Ok(())
}

fn config() -> &'static Config {
    CONFIG
        .get()
        .expect("配置未初始化：main 开头要先 init_config()")
}

fn rules() -> &'static Rules {
    RULES
        .get()
        .expect("规则未初始化：main 开头要先 init_config()")
}

// ─────────────────────────────────────────────────────────────
// 基础公式（全部转发到 tog-core / config，本文件不再持有数值）
// ─────────────────────────────────────────────────────────────

/// 等级倍率。与 grades.ron 的 slope_segments 完全一致。
/// 锚点：Lv100=1.61  Lv300=4.42  Lv500=9.43  Lv999=27.39
fn level_mult(lv: u16) -> f64 {
    f64::from(rules().level.mult(lv))
}

/// 升到下一级所需 XP：15 + 1.2L
fn xp_need(lv: u16) -> f64 {
    rules().xp.to_next(lv) as f64
}

/// 单件装备的战力当量
fn gear_pv(tier: u8) -> f64 {
    f64::from(config().equipment.pv_by_tier.get(tier))
}

/// 升到该阶的累计淬炼石消耗。
///
/// 只用于显示"这局一共能攒多少石"；真正的扣费走
/// `equipment.upgrade_cost`，与实机同一份实现——见 `apply_upgrades`。
#[allow(dead_code)]
fn tier_cumulative_cost(tier: u8) -> u32 {
    config()
        .equipment
        .tiers
        .iter()
        .find(|t| t.tier == tier)
        .map(|t| t.cumulative)
        .unwrap_or(0)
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
    /// 与 `enemies.ron` / `rooms.ron` 一致的房型 id。
    fn id(self) -> &'static str {
        match self {
            RoomType::Battle => "battle",
            RoomType::Elite => "elite",
            RoomType::Boss => "boss",
            RoomType::NonCombat => "none",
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
    ty: RoomType,
    /// 该房总战力，直接取 `enemies.ron` 的预计算表。
    pv: f64,
    /// 玩家过关所需战力（`pv × player_headroom`）。
    need: f64,
}

fn room_table() -> Vec<RoomDef> {
    config()
        .enemies
        .rooms
        .iter()
        .map(|r| RoomDef {
            id: r.room,
            act: r.act,
            ty: match r.kind.as_str() {
                "elite" => RoomType::Elite,
                "boss" => RoomType::Boss,
                "none" => RoomType::NonCombat,
                _ => RoomType::Battle,
            },
            pv: f64::from(r.pv),
            need: f64::from(r.need),
        })
        .collect()
}

impl RoomDef {
    fn enemy_pv(&self) -> f64 {
        self.pv
    }
    fn player_need(&self) -> f64 {
        self.need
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
    // 顺序必须与 `Tag::idx()` 一致：权重表按 entries() 的固定顺序读。
    let key = match room {
        RoomType::Battle => "battle",
        RoomType::Elite => "elite",
        RoomType::NonCombat => "event",
        // BOSS 不掉词条（模拟器与 docs/01 一致：BOSS 只给香火与装备）
        RoomType::Boss => return [0.0; 11],
    };
    let table = config().factions.drop_weights.get(key);
    let mut out = [0.0f64; 11];
    for (i, (_, w)) in table.entries().iter().enumerate() {
        out[i] = f64::from(*w);
    }
    out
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
    /// 单局淬炼石预算。
    ///
    /// 目前只在「香火与升级」的逐房结算里按房型 += 固定值，没有做单局总量限制，
    /// 所以这个字段暂时不参与计算；保留是为了在 ⑩ 段做「预算封顶」实验时
    /// 不必再改一遍结构体。
    #[allow(dead_code)]
    stones_total: u32,
    /// 备战每回合提供的额外淬炼进度（折算成淬炼石）
    prep_stone_per_wave: u32,
    /// 香火投放倍率
    faith_mult: f64,
    /// 每次掉落的候选数量（3 = 三选一）
    draft_size: u8,
    /// 单核权重：eff = avg + dev_w × (max − avg)。
    ///
    /// 默认已置 0：血量维度上线后，「单核」不再需要这个折算系数——
    /// 强者的高等级本来就会在战斗里多打几下、多扛几下。
    /// 留字段是为了能回放旧模型做对照。
    dev_w: f64,
    /// 主 C 满级后，溢出等级是否流向最低级队友（docs/09 提出的修法）
    redirect_overflow: bool,

    /// **等级差上限**（I8 候选 C 的测量旋钮）：`主C 有效等级 ≤ k × 全队均级`。
    ///
    /// `f64::INFINITY` 表示不限，此时折算恒等，全部历史数字可原样复现。
    ///
    /// # 为什么卡在「折算」而不是「发级」
    /// 如果在上游（发级/分香火）就拦截，超出的等级会被**作废**——总等级下降，
    /// 于是「集中度变低」和「总量变低」两个效应混在一起，测出来的差值无法归因。
    /// 卡在 PV 折算这一层，等级经济完全不动，只改「同样的等级能换多少战力」，
    /// 这正是 C′ 这条规则的语义：超出均级 k 倍的部分不计入战力。
    ///
    /// 折算同时作用于战斗属性分摊与碾压判定（都读「有效等级」），
    /// 因为两者都是「等级→战力」的同一条换算，拆开会让规则半生不熟。
    ///
    /// # 为什么均级用原始等级算
    /// 用有效等级算均级会自指：压下来的均级更低，上限更低，再压低……收敛到一个
    /// 与初值无关的退化点。用原始等级做基准只有一次求值，结果确定、可复现。
    level_gap: f64,

    // ── 掉落节奏 ──
    drops_battle: u8,
    drops_elite: u8,
    drops_noncombat: u8,

    /// 战力探针：把队伍 PV 整体乘以该系数。
    ///
    /// 只服务「阶跃检查」——同一批局跑不同倍率，看胜率曲线是阶跃还是斜坡。
    pv_probe: f64,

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
            // ⓪ 段求解器产出：让八流派「终局 PV/需求」= 1.10（血量维度口径，docs/14 §2）
            //
            // 与旧布尔模型的两组值完全不同，原因不是引擎改了数值，而是标定的**被测量**改了：
            // 旧模型测的是「PV ≥ 需求」，新模型测的是「真实扣血打完之后」的比值。
            // 集中度高的流派（单核 1.41、化身 1.57）拿到更大的系数，是因为它们的等级
            // 堆在主 C 身上，在血量维度里反而更容易被逐波磨死——标定要先把这块亏欠补平。
            calib: [
                1.0998, 1.4084, 1.2136, 1.1803, 0.9585, 1.5714, 0.7714, 1.3124,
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
            convert_rate: 0.02,
            convert_max: 12.0,
            convert_per_wave: 2.0,

            synergy: 1.15,
            fail_retry_discount: 0.15,
            stones_total: 1800,
            prep_stone_per_wave: 0,
            faith_mult: 2.5,
            draft_size: 3,
            dev_w: 0.0,
            redirect_overflow: true,

            // 默认不限：候选 C 尚未裁决，测量旋钮的默认值必须是「关」
            level_gap: f64::INFINITY,

            drops_battle: 1,
            drops_elite: 2,
            drops_noncombat: 1,

            pv_probe: 1.0,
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
    /// 折算后的主 C 等级与全队均级，两者分开存。
    ///
    /// 存分量而不是存比值，是为了与 `主C/均` 那一列用**同一个估计量**（比值之和），
    /// 否则 `k = ∞` 时两列会差 0.01，读表的人会以为规则开了却看不出差异。
    final_eff_main: f64,
    final_eff_avg: f64,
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
    /// 打过的波数
    waves: u32,
    /// 旧模型（PV ≥ 需求）判胜的波数
    old_wins: u32,
    /// 新模型（真实战斗）判胜的波数
    new_wins: u32,
}

// ─────────────────────────────────────────────────────────────
// 战力
// ─────────────────────────────────────────────────────────────

/// 有效等级：超出 `gap × 全队均级` 的部分不计。
///
/// `gap = ∞`（默认）时恒等返回原始等级，一分不差——所以这个旋钮关掉时，
/// 所有历史数字仍然可比。
///
/// 均级取**原始等级**的均值（理由见 [`Params::level_gap`]）。
fn effective_levels(gods: &[GodState; 6], gap: f64) -> [u16; 6] {
    let mut out = [1u16; 6];
    for (i, g) in gods.iter().enumerate() {
        out[i] = g.lv;
    }
    if !gap.is_finite() {
        return out;
    }
    let mean = gods.iter().map(|g| f64::from(g.lv)).sum::<f64>() / 6.0;
    let cap = (gap * mean).floor().max(1.0);
    for slot in &mut out {
        if f64::from(*slot) > cap {
            *slot = cap as u16;
        }
    }
    out
}

fn team_pv(gods: &[GodState; 6], gear: &[u8; 3], synergy: f64, dev_w: f64, gap: f64) -> f64 {
    //   avg  = 全员平均倍率（所有人都参与战斗，弱者会被先清掉）
    //   max  = 最强单位（单核流的核心：强者可以补弱者的输出空缺）
    //   eff  = avg + dev_w × (max − avg)
    // dev_w 是本模型最不可靠的假设，真实值只能靠实机校准（见 docs/09 §4）
    //
    // 等级差上限作用在**取倍率之前**：有效等级一路走到这里才开始换算战力，
    // 上游一切（香火、赠级、溢出）都不受影响。
    let eff_lv = effective_levels(gods, gap);
    let mults: Vec<f64> = eff_lv.iter().map(|&lv| level_mult(lv)).collect();
    let avg = mults.iter().sum::<f64>() / 6.0;
    let hi = mults.iter().cloned().fold(0.0f64, f64::max);
    let eff = avg + dev_w * (hi - avg);
    let gpv: f64 = gear.iter().map(|&t| gear_pv(t)).sum();
    100.0 * eff * synergy + gpv
}

// ─────────────────────────────────────────────────────────────
// 战力 → 真实战斗（v3：血量维度）
// ─────────────────────────────────────────────────────────────

/// 模拟用的战斗粒度。
///
/// 实机是 60Hz（dt = 1/60s）；模拟用 0.5s 换取 30× 吞吐。
/// 两者跑同一套公式，差异只来自行动条切分粒度——它影响"某一刻谁先出手"，
/// 不影响"胜率随战力比是否连续"这个模拟要回答的问题。
const SIM_DT: f32 = 0.5;

/// 玩家阵位：前排 3 + 后排 3（与 `board.rs` 的上阵名单同构）。
///
/// 【2026-12-02 扩到 10 席】前 6 项**一字不动**——`units` / `gap` / `probe_battle`
/// 以及 docs/09、12、14 的全部历史数字都建立在这六项上，动一项就全部失去可比性。
/// 后 4 项是人口表达式的产物：基础 6 + 天赋树 3 + 符文 1 = 峰值 10（docs/19 §12）。
///
/// 排序不是随手排的：**先补满前排，再补后排**。第 7–9 尊落在 row 1（仍是前排，
/// 因为本方 4 行里 row 0–1 是前排），第 10 尊才落到 row 3。若按"前排 3 / 后排 3"
/// 轮流补，第 7 尊会被塞进后排——那会让"第 7 个人值不值"掺进一个阵位效应，
/// 而这里要量的是人口本身。
const PLAYER_POS: [(u8, u8); 10] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (2, 0),
    (2, 1),
    (2, 2),
    (1, 0),
    (1, 1),
    (1, 2),
    (3, 0),
];

/// 本方前排的行数（row 0–1）。与 `board.rs` 里 `rows_per_side() / 2` 同一个数。
///
/// 写死而不是从配置推，是因为量具只装配 4 行的盘面；哪天真改成 5 行，
/// 这个常量会在"天赋前后排"上出错，而错法是静默的——所以下面用断言把它钉住。
const PLAYER_FRONT_ROWS: u8 = 2;

/// 一次战斗的双方输入。
struct Combatants {
    /// 每尊神的个人 PV（总量按等级倍率分摊，保留「单核集中」）
    player_pv: [f64; 6],
    /// 每尊神的等级（碾压判定用）
    player_level: [u16; 6],
    /// 敌方各单位 PV
    enemy_pv: Vec<f64>,
}

#[derive(Debug, Clone, Copy)]
struct BattleOutcome {
    won: bool,
    player_hp: f32,
}

/// 碾压倍率的运行时覆盖（0 = 不覆盖，直接用 `grades.ron` 的值）。
///
/// 为什么用原子量而不是给 `BattleRules` 加参数：碾压倍率是**配置**的一部分，
/// 而 `battle_rules()` 被几十万次战斗调用，不该为了一次敏感度扫描把参数
/// 一路透传下去。存 `f32` 的位模式而不是 `Ordering` 的 `AtomicF32`，
/// 是因为 std 至今没有原子浮点。
static CRUSH_MULT: AtomicU32 = AtomicU32::new(0);

fn set_crush_mult(v: Option<f32>) {
    let bits = v.map_or(0, f32::to_bits);
    CRUSH_MULT.store(bits, Ordering::Relaxed);
}

fn battle_rules() -> BattleRules {
    let mut r = rules().battle;
    // 模拟器不读战报：几十万场战斗，日志分配是纯浪费。
    r.capture_log = false;
    let bits = CRUSH_MULT.load(Ordering::Relaxed);
    if bits != 0 {
        r.crushing.damage_mult = f32::from_bits(bits);
    }
    r
}

/// 敌方阵位：从最前排开始填，列优先用完再换行。
fn enemy_pos(i: usize) -> (u8, u8) {
    let row = u8::try_from(i / 3).unwrap_or(2);
    let col = u8::try_from(i % 3).unwrap_or(2);
    (row.min(2), col)
}

/// 按 `enemies.ron` 的构成把敌方总战力摊到各单位。
fn enemy_split(kind: RoomType, act: u8, total: f64) -> Vec<f64> {
    if kind == RoomType::NonCombat || total <= 0.0 {
        return Vec::new();
    }
    let comp = config()
        .enemies
        .composition
        .iter()
        .find(|c| c.kind == kind.id() && c.act == act)
        .or_else(|| {
            config()
                .enemies
                .composition
                .iter()
                .find(|c| c.kind == kind.id())
        });
    let Some(comp) = comp else {
        return vec![total];
    };
    let n = usize::from(comp.units).max(1);
    match comp.layout {
        LayoutCfg::Even => vec![total / n as f64; n],
        LayoutCfg::EliteLed {
            pct_main,
            pct_escort,
        } => {
            let mut v = vec![total * pct_main];
            v.extend(std::iter::repeat_n(total * pct_escort, n.saturating_sub(1)));
            v
        }
        LayoutCfg::BossLed {
            pct_boss,
            pct_guard,
        } => {
            let mut v = vec![total * pct_boss];
            v.extend(std::iter::repeat_n(total * pct_guard, n.saturating_sub(1)));
            v
        }
    }
}

/// 打一场真实战斗，返回胜负与战后血线。
fn resolve_battle(c: &Combatants) -> BattleOutcome {
    let model = PowerModel::from_rules(rules());
    let mut units = Vec::with_capacity(6 + c.enemy_pv.len());

    // # 量具**不**设射程（2026-12-07）
    //
    // 这里的单位全都共用 `base_stats` 一个向量——量具测的是"战力配平",
    // 与原型形状无关。射程是原型的属性，硬在这里发明一份"平均射程"
    // 会让读数带上一个它并不掌握的自由度。
    //
    // 代价写清楚：**量具的高估是真的**。近战在实机里要先走位，
    // 而这里一步不走。所以量具说"能过"时，实机要按原型的近战占比打折看；
    // 反过来量具说"过不了"，实机只会更差。这条差异是刻意留的，
    // 不是漏接——真正的判据是实机日志。
    for (i, pv) in c.player_pv.iter().enumerate() {
        let (row, col) = PLAYER_POS[i.min(PLAYER_POS.len() - 1)];
        units.push(Unit::new(
            u32::try_from(i).unwrap_or(0) + 1,
            Side::Player,
            c.player_level[i],
            model.stats(*pv as f32),
            BoardPos::new(row, col),
        ));
    }

    // 敌人等级由自身 PV 反查：这样「神威碾压」按等级判定，
    // 不需要再给敌人发明一个只有模拟器认得的强度字段。
    let atk_base = rules().base_stats.atk.max(1.0);
    for (j, pv) in c.enemy_pv.iter().enumerate() {
        let pv32 = *pv as f32;
        let level = rules().level.level_for_mult(pv32 / atk_base);
        let (row, col) = enemy_pos(j);
        units.push(Unit::new(
            u32::try_from(j).unwrap_or(0) + 100,
            Side::Enemy,
            level,
            model.stats(pv32),
            BoardPos::new(row, col),
        ));
    }

    let mut battle = Battle::new(units, battle_rules());
    // 不用 run_to_end：它按 1/tick_hz 推进。模拟器用 SIM_DT 粗粒度推进，
    // 同一套公式、同一套超时（引擎按累计秒数判），只是"帧"更粗。
    let max_steps = (rules().battle.timeout_secs / SIM_DT) as u32 + 4;
    while battle.result.is_none() && battle.tick < max_steps {
        battle.step(SIM_DT);
    }
    BattleOutcome {
        won: battle.player_won(),
        player_hp: battle.hp_ratio(Side::Player),
    }
}

/// 队伍 PV 按等级倍率分摊到个人——「单核流」在这里变成真的一个高等级单位，
/// 而不是一个折算系数。
fn build_combatants(
    gods: &[GodState; 6],
    team_pv: f64,
    enemy_total: f64,
    room: &RoomDef,
    gap: f64,
) -> Combatants {
    // 分摊与碾压都读「有效等级」：等级差上限是「等级→战力」的换算规则，
    // 不是战斗层的判定规则。若分摊压了、碾压不压，主 C 会既掉战力又保留 ×3，
    // 测出来的就不是这条规则的单独效应。
    let eff_lv = effective_levels(gods, gap);
    let mults: Vec<f64> = eff_lv.iter().map(|&lv| level_mult(lv)).collect();
    let sum: f64 = mults.iter().sum::<f64>().max(1e-9);
    let mut player_pv = [0.0f64; 6];
    let mut player_level = [1u16; 6];
    for i in 0..6 {
        player_pv[i] = team_pv * mults[i] / sum;
        player_level[i] = eff_lv[i];
    }
    Combatants {
        player_pv,
        player_level,
        enemy_pv: enemy_split(room.ty, room.act, enemy_total),
    }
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
            let dw = (cnt(Tag::DivineWar) * p.trigger_points as f64 * p.dw_gain * s * 0.5).round()
                as u32;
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
    let rooms = room_table();
    let mut gods = [GodState::new(); 6];
    let mut tags: Vec<Tag> = Vec::new();
    // 0 = 未拥有。与实机 `GearPool` 同口径：开局一件都没有，靠整房清空掉。
    let mut gear = [0u8; 3];
    let mut faith_pool = 0.0f64;
    let mut total_faith = 0.0f64;
    let mut stones = 0u32;
    let mut flame = 3u8;
    let mut wave_no = 0u32;
    let mut formed_room: Option<u8> = None;
    let needed: usize = lo.quota.iter().map(|&x| x as usize).sum();
    let failed_at: Option<u8>;
    let mut fs = FactionState::default();
    let mut last_ratio = 0.0f64;
    // 两种判定的逐波计数：旧模型（PV >= 需求）与新模型（真实战斗）。
    // 它们跑在同一批随机种子、同一批掉落上，差异只来自判定方式。
    let mut waves_tested = 0u32;
    let mut old_wins = 0u32;
    let mut new_wins = 0u32;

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
            for (i, god) in gods.iter_mut().enumerate() {
                god.add_xp(faith_pool * lo.faith_split[i]);
            }
            faith_pool = 0.0;
            // ③ 流派引擎
            apply_engine(&mut gods, &tags, lo, p, &mut fs, rng, room.act);
            // ④ 战斗判定（真实扣血，不再是 PV 与需求比大小）
            let pv_base = team_pv(&gods, &gear, p.synergy, p.dev_w, p.level_gap);
            let pv_mult = 1.0 + p.avatar_pv * fs.avatars as f64;
            let freeze = 1.0 - p.frost_pv * fs.frost as f64;
            // 失败重打折扣与霜蚀削的是**敌人**，所以乘在敌方而不是乘在"需求"上。
            let enemy_scale = (1.0 - p.fail_retry_discount.min(0.5)) * freeze;
            let need = room.player_need() * enemy_scale;
            let mut pv = pv_base * pv_mult * p.pv_probe;
            if fs.converts > 0.0 {
                pv += need * p.convert_rate * fs.converts;
            }
            last_ratio = if need > 0.0 { pv / need } else { 0.0 };
            let old_win = pv >= need;

            let combat =
                build_combatants(&gods, pv, room.enemy_pv() * enemy_scale, room, p.level_gap);
            let outcome = resolve_battle(&combat);
            waves_tested += 1;
            if old_win {
                old_wins += 1;
            }
            if outcome.won {
                new_wins += 1;
            }

            if p.trace {
                let avg = gods.iter().map(|g| g.lv as f64).sum::<f64>() / 6.0;
                let hi = gods.iter().map(|g| g.lv).max().unwrap();
                println!(
                    "  房{:>2} {:<4} 波{} | 香火 {:>8.0} | 全队LV {:>5.1} (最高 {:>3}) | 词条 {:>2} | 装 T{}T{}T{} | 化身{} 霜蚀{} 信众{:.0} 丹元{:.0} | PV {:>8.1} / 需求 {:>7.1} | 血线 {:>3.0}% | 旧{} 新{}",
                    room.id,
                    room.ty.label(),
                    w + 1,
                    total_faith,
                    avg,
                    hi,
                    tags.len(),
                    gear[0],
                    gear[1],
                    gear[2],
                    fs.avatars,
                    fs.frost,
                    fs.converts,
                    fs.stock,
                    pv,
                    need,
                    outcome.player_hp * 100.0,
                    if old_win { "胜" } else { "败" },
                    if outcome.won { "胜" } else { "败 <<<" }
                );
            }
            if !outcome.won {
                flame = flame.saturating_sub(1);
                if flame == 0 {
                    failed_at = Some(room.id);
                    return finish(
                        room,
                        false,
                        &gods,
                        &tags,
                        needed,
                        formed_room,
                        &gear,
                        failed_at,
                        &fs,
                        lo,
                        last_ratio,
                        (waves_tested, old_wins, new_wins),
                        p.level_gap,
                    );
                }
                room_failed = true;
                break;
            }
        }

        if room_failed {
            failed_at = Some(room.id);
            return finish(
                room,
                false,
                &gods,
                &tags,
                needed,
                formed_room,
                &gear,
                failed_at,
                &fs,
                lo,
                last_ratio,
                (waves_tested, old_wins, new_wins),
                p.level_gap,
            );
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
        // 基础件掉落：与实机 `forge::grant_room_drops` 同一份规则——
        // 整房清空给 1 件，BOSS 与商店/事件房不给（`rooms.ron` 的 `grants`）。
        //
        // 量具不区分"掉的是哪种材质"：它的装备只有阶位一个维度，
        // 二十件之间的差别（白值形状、条件）在 `team_pv` 这个抽象刻度上
        // 表达不出来。于是这里只回答"填了几个槽"。
        //
        // **2026-12-03 之前是开局三件 T1**：那等于白送 150 PV，
        // 而实机要打完第一房才有第一件。这个差在幕一就是 20% 的战力。
        if matches!(room.ty, RoomType::Battle | RoomType::Elite)
            && let Some(slot) = gear.iter_mut().find(|t| **t == 0)
        {
            *slot = 1;
        }
        if p.prep_stone_per_wave > 0 {
            stones += p.prep_stone_per_wave * room.ty.waves() as u32;
        }
        apply_upgrades(&mut gear, &mut stones);
        check_formed(&tags, lo, room.id, &mut formed_room);
    }

    finish(
        &rooms[14],
        true,
        &gods,
        &tags,
        needed,
        formed_room,
        &gear,
        None,
        &fs,
        lo,
        last_ratio,
        (waves_tested, old_wins, new_wins),
        p.level_gap,
    )
}

/// 把这一局的结果攒成一条记录。
///
/// 参数多是**因为这里就是那个记录本身**：每个入参对应 `RunResult` 的一个字段，
/// 收成结构体只是把字段名抄两遍（三个调用点各抄一遍）。这是量具里的收尾函数，
/// 没有第二个用途——`crates/` 里的系统则一律走 `SystemParam`（见 `tog-game/ctx.rs`）。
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
    tally: (u32, u32, u32),
    gap: f64,
) -> RunResult {
    let avg = gods.iter().map(|g| g.lv as f64).sum::<f64>() / 6.0;
    let eff_lv = effective_levels(gods, gap);
    let eff_avg = eff_lv.iter().map(|&lv| f64::from(lv)).sum::<f64>() / 6.0;
    let eff_main = f64::from(eff_lv[lo.main]);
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
        final_eff_main: eff_main,
        final_eff_avg: eff_avg,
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
        waves: tally.0,
        old_wins: tally.1,
        new_wins: tally.2,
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
        if best.is_none_or(|(_, g)| gap > g) {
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
    let full = TAG_ALL
        .iter()
        .enumerate()
        .all(|(i, &t)| tags.iter().filter(|&&x| x == t).count() as u8 >= lo.quota[i]);
    if full {
        *formed_room = Some(room);
    }
}

/// 装备升阶：优先铺 T3，再集中升第 1 件。
///
/// 费用走 `equipment.upgrade_cost`——与实机 `forge_hotkeys` 的 `T` 键
/// 同一份实现。原来这里用"两阶累计相减"，实机若用"直取 cost"，
/// 在当前配置下相等（`cost` 就是非累计值），但只要有人改语义，
/// 两边就会分叉，而症状只是"量具的曲线比实机穷一点"。
fn apply_upgrades(gear: &mut [u8; 3], stones: &mut u32) {
    let mut progress = true;
    while progress {
        progress = false;
        for i in 0..3 {
            // 0 阶是"还没铸出来"，不是"T0 装备"——它不参与升阶。
            if gear[i] == 0 || gear[i] >= 5 {
                continue;
            }
            let Some(cost) = config().equipment.upgrade_cost(gear[i]) else {
                continue;
            };
            if *stones >= cost {
                let priority = if gear[i] < 3 {
                    true
                } else {
                    gear[0] == 3 || gear[0] >= gear[i]
                };
                if priority {
                    *stones -= cost;
                    gear[i] += 1;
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
    /// 折算后的有效等级之和（主 C 与全队分开）
    eff_main_sum: f64,
    eff_avg_sum: f64,
    t5: u32,
    tags_sum: u64,
    essence_sum: u64,
    granted_sum: u64,
    wasted_sum: u64,
    avatars_sum: f64,
    frost_sum: f64,
    converts_sum: f64,
    pv_ratio_sum: f64,
    waves_sum: u64,
    old_win_sum: u64,
    new_win_sum: u64,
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
        self.eff_main_sum += r.final_eff_main;
        self.eff_avg_sum += r.final_eff_avg;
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
        self.waves_sum += u64::from(r.waves);
        self.old_win_sum += u64::from(r.old_wins);
        self.new_win_sum += u64::from(r.new_wins);
    }

    /// 旧模型（布尔判定）的逐波胜率
    fn old_win_rate(&self) -> f64 {
        if self.waves_sum == 0 {
            0.0
        } else {
            100.0 * self.old_win_sum as f64 / self.waves_sum as f64
        }
    }

    /// 新模型（真实战斗）的逐波胜率
    fn new_win_rate(&self) -> f64 {
        if self.waves_sum == 0 {
            0.0
        } else {
            100.0 * self.new_win_sum as f64 / self.waves_sum as f64
        }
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
/// 阶跃检查的每档局数（10 档 × 该值，总战斗数不大，可以给足样本）
const PROBE_RUNS: u32 = 120;
/// 全局难度总闸。
///
/// 旧布尔模型的定案值是 0.92。血量维度上线后由 ⑧ 段重扫，取 0.80：
/// 这是中位通关率第一次落进 docs/12 §5 要求的「中等难度」（44.5%）。
///
/// **但这个数不能直接当可交付基线**。同一条扫描里，0.80 的极差是 100pp——
/// 轮回 / 礼序 / 英灵 归零，单核 / 归化 仍是 100%。分布是双峰的，
/// 总闸只能整体平移，压不平双峰（docs/14 §4）。
/// 要变成可交付的配平，得先解决「集中度在血量维度是平方红利」这个结构问题，
/// 而不是继续拧这个旋钮。
const FINAL_SCALE: f64 = 0.80;

/// 标定口径：「八流派站在同一条起跑线」上，这条线定在哪里。
///
/// 旧布尔模型必须取 >1.0，因为判定是 `PV >= 需求` 的非黑即白；1.0 以下是必败区，
/// 标定线只能贴在断崖边。血量维度里 1.0 是"势均力敌"的真实中点，
/// 所以这个数由 ⓪a 段的实测裁决，而不是从旧模型继承。
///
/// **实测裁决结果：取 1.10**。八条线的通关率极差是
/// 1.10 → 14pp、1.05 → 22pp、1.00 → 36pp、0.97 → 100pp、0.94 → 100pp。
/// 越往难的一端走，极差越大——因为难度作用在"谁先死"上，而死的顺序由结构决定。
/// 所以标定线的职责是**拉平差距**（取极差最小处），难度交给 `FINAL_SCALE` 调。
/// 这个分工是模拟器存在的理由：一个旋钮管公平，另一个管难。
const CALIB_TARGET: f64 = 1.10;

/// 某流派在给定参数下的平均「终局 PV/需求」。
fn mean_ratio(p: &Params, li: usize, n: u32, seed: u64) -> f64 {
    let los = loadouts();
    let mut sum = 0.0;
    for i in 0..n {
        let mut rng = Rng::new(seed ^ ((i as u64) << 17) ^ (li as u64 * 7919));
        sum += simulate(p, &los[li], &mut rng).pv_ratio;
    }
    sum / n as f64
}

/// 二分求解标定系数，使该流派的「PV/需求」命中 `target_ratio`。
///
/// **为什么标定比值而不是通关率**：实测通关率对标定系数是阶跃的——
/// 旧模型里同一流派在 calib=0.902 时 70%、0.895 时 0%，因为"某一波被打死"是吸收态，
/// 一局的成败不随战力连续变化。用二阶量标定会得到随机的解。
/// 比值是连续、确定的一阶量：它保证八流派站在同一条"数值"起跑线上，
/// 而"同样的数值能不能赢"正是要测的结构差异，不能被标定抹平。
fn solve_calib_to_ratio(base: &Params, li: usize, target_ratio: f64, iters: u32, n: u32) -> f64 {
    let mut lo = 0.10f64;
    let mut hi = 8.0f64;
    for _ in 0..iters {
        let mid = (lo + hi) / 2.0;
        let mut p = *base;
        p.calib[li] = mid;
        let r = mean_ratio(&p, li, n, 0x0C0C);
        if r < target_ratio {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

/// 一次解出全部八个流派的标定系数（低精度版，供 ⓪a 的标定线扫描用）。
fn solve_all(base: &Params, target_ratio: f64, iters: u32, n: u32) -> [f64; 8] {
    let mut out = [1.0f64; 8];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = solve_calib_to_ratio(base, i, target_ratio, iters, n);
    }
    out
}

fn run_suite(p: &Params, seed0: u64) -> Vec<(Loadout, Stats)> {
    let los = loadouts();
    let mut out = Vec::new();
    for (li, lo) in los.into_iter().enumerate() {
        let mut st = Stats::default();
        for i in 0..N_RUNS {
            let mut rng =
                Rng::new(seed0 ^ ((i as u64) << 17) ^ (li as u64 * 7919) ^ (i as u64 * 31));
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
        "{:<12} {:>8} {:>9} {:>8} {:>7} {:>8} {:>8} {:>8} {:>9} {:>7} {:>8}",
        "流派",
        "幕一存活",
        "终局胜率",
        "成型率",
        "成型房",
        "成型后胜率",
        "全队LV",
        "PV/需求",
        "溢出浪费",
        "词条",
        "主C/均"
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
        // 集中度：主 C 等级 / 全队均级。这个比值决定「神威碾压」的触发面——
        // 敌人等级由自身 PV 反查，主 C 越突出，越容易对全场打出 ×3。
        let conc = if st.lv_avg_sum > 0.0 {
            st.lv_main_sum as f64 / st.lv_avg_sum
        } else {
            0.0
        };
        println!(
            "{:<12} {:>7.1}% {:>8.1}% {:>7.1}% {:>7.1} {:>7.1}% {:>8.0} {:>8.2} {:>8.1}% {:>7.2} {:>8.2}",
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
            conc
        );
        formed_rates.push(st.pct(st.formed));
        formed_wins.push(st.formed_win_rate());
    }

    // 卡关分布
    for (lo, st) in &suite {
        let mut top: Vec<(u8, u32)> = st.fail_hist.iter().map(|(&k, &v)| (k, v)).collect();
        top.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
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

// ─────────────────────────────────────────────────────────────
// I8 候选 C 的测量：等级差上限扫描
// ─────────────────────────────────────────────────────────────

/// 扫描档位。`∞` 必须留在第一位：它是「没有这条规则」的对照组，
/// 也是全部历史数字可复现的锚点。
///
/// 档位是照着**实测集中度**选的，不是照整数选的：八流派的主C/均 落在 1.22–2.49
/// （`docs/14 §3`），所以 2.5 以上等于没开、1.5 以下等于要求人人等值。
/// 真正有信息量的区间就是 1.5–2.5，中间取密一些。
const GAP_SCAN: [f64; 9] = [
    f64::INFINITY,
    2.40,
    2.20,
    2.00,
    1.90,
    1.80,
    1.70,
    1.60,
    1.50,
];

/// 每档每流派的局数。
///
/// 与 ⑩ 定案表**同局数、同种子**（见 `run_suite`）：`k = ∞` 这一档是把折算换成恒等，
/// 逐局结果与 ⑩ 逐字相同，于是「扫描的对照组 = 已发布基线」可以被机器验证，
/// 而不是靠"看着差不多"。配对样本同时把跨档比较的方差抵消掉，
/// 所以极差的差分是可信的，即使单档胜率还有 ±1pp 的抽样噪声。
const GAP_RUNS: u32 = N_RUNS;

/// 打印一行 8 流派的同一个指标。
fn gap_row(label: &str, vals: &[f64], extra: &str) {
    let mut nums = Vec::with_capacity(8);
    for v in vals.iter().take(8) {
        nums.push(format!("{:>7.1}", v));
    }
    if extra.is_empty() {
        println!("  {:>6} {}", label, nums.join(""));
    } else {
        println!("  {:>6} {} | {}", label, nums.join(""), extra);
    }
}

/// 打印一行 8 流派的 PV/需求。小数位比胜率多一位——
/// 这八个数的整体量级都在 0.7–1.1，一位小数会被压成同一排「0.9」。
fn gap_ratio_row(label: &str, vals: &[f64]) {
    let mut nums = Vec::with_capacity(8);
    for v in vals.iter().take(8) {
        nums.push(format!("{v:>8.2}"));
    }
    println!("  {:>6} {}", label, nums.join(""));
}

/// 候选 C 的扫描：只拧「等级差上限」这一个数，其余全部不动。
///
/// # 为什么不重解标定
/// 标定器看到「PV/需求」掉了，会加更多香火把集中型补回来——这正是
/// `docs/14 §4.3` 记录的偏差：补偿把问题解决了两次，也就把测量毁了。
/// 所以这里固定 1.10 线的解，让 k 成为唯一变量。
///
/// # 这个扫描能回答什么
/// - 若极差随 k 收紧而明显收窄 → 100pp 里**集中度贡献了多少**有数了
/// - 若收到 1.5 极差仍大 → 说明还有第二根轴，得看 A（选靶）而不是继续压等级
/// - 副作用读数：PV/需求 一起掉多少 → 这条规则吃掉多少「数值」而非「结构」
fn run_gap_scan(runs: u32) {
    // 定案基线：1.10 线 + 0.80 总闸（docs/14 §3）。
    //
    // 标定在这里**现解一次**，之后九档共用。不能每档重解（会把集中型用香火补回去，
    // 正是 §4.3 的偏差）；也不能直接用 `Params::default()` 里的常量——那是上一轮的解，
    // 与 ⑩ 现解的值差 1%（养猪 1.2136 vs 1.2256），对照行就会对不上定案表。
    // 现解一次约 3 秒，换「对照行 = 已发布基线」可以被逐格核对，值得。
    let mut base = Params::default();
    for i in 0..8 {
        base.calib[i] = solve_calib_to_ratio(&Params::default(), i, CALIB_TARGET, 16, 200);
    }
    base.engine_scale = FINAL_SCALE;
    let los = loadouts();

    println!("\n{}", "═".repeat(118));
    println!("⑨ 候选 C 扫描：等级差上限（有效等级 ≤ k × 全队均级）");
    println!(
        "  每档每流派 {} 局 · 与 ⑩ 定案表同种子 · 标定按 1.10 线现解一次后固定（不逐档重解）",
        runs
    );
    println!("  标定系数：{:?}", base.calib);
    println!("  判据：极差随 k 收窄多少，就是「集中度」在 100pp 里占多少");
    println!("{}", "═".repeat(118));
    println!(
        "  {:>6} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} | {:>7} {:>6} {:>8}",
        "k",
        "轮回",
        "单核",
        "养猪",
        "礼序",
        "英灵",
        "化身",
        "霜蚀",
        "归化",
        "中位",
        "极差",
        "有效集中"
    );

    let mut ratio_table: Vec<(String, Vec<f64>)> = Vec::new();
    let mut conc_table: Vec<(String, f64, f64)> = Vec::new();

    for &k in &GAP_SCAN {
        let mut p = base;
        p.level_gap = k;
        let mut rates = Vec::with_capacity(8);
        let mut ratios = Vec::with_capacity(8);
        let mut raw_conc = 0.0f64;
        let mut eff_conc = 0.0f64;
        for lo in &los {
            let mut st = Stats::default();
            for i in 0..runs {
                // 与 `run_suite` 完全相同的种子配方：k = ∞ 那一档必须逐局复现 ⑩ 定案表
                let mut rng = Rng::new(
                    0x5EED_1234 ^ ((i as u64) << 17) ^ (lo.idx as u64 * 7919) ^ ((i as u64) * 31),
                );
                st.add(&simulate(&p, lo, &mut rng));
            }
            rates.push(st.pct(st.cleared));
            ratios.push(st.pv_ratio_sum / st.runs.max(1) as f64);
            // 单核（idx 1）是这条规则的主要受力点，单独记它的集中度
            if lo.idx == 1 {
                raw_conc = if st.lv_avg_sum > 0.0 {
                    st.lv_main_sum as f64 / st.lv_avg_sum
                } else {
                    0.0
                };
                // 与 `主C/均` 同一估计量（比值之和），否则 k = ∞ 时两列会差 0.01
                eff_conc = if st.eff_avg_sum > 0.0 {
                    st.eff_main_sum / st.eff_avg_sum
                } else {
                    0.0
                };
            }
        }

        let mut sorted = rates.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med = (sorted[3] + sorted[4]) / 2.0;
        let lo_v = sorted.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi_v = sorted.iter().cloned().fold(0.0f64, f64::max);
        let label = if k.is_finite() {
            format!("{k:.2}")
        } else {
            "∞".to_string()
        };
        gap_row(
            &label,
            &rates,
            &format!("{:>7.1} {:>5.0}pp {:>8.2}", med, hi_v - lo_v, eff_conc),
        );
        ratio_table.push((label.clone(), ratios));
        conc_table.push((label, raw_conc, eff_conc));
    }

    println!("\n  PV/需求（同一批局。掉下去的部分 = 这条规则吃掉的「数值」，不是「结构」）");
    println!(
        "  {:>6} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "k", "轮回", "单核", "养猪", "礼序", "英灵", "化身", "霜蚀", "归化"
    );
    for (label, ratios) in &ratio_table {
        gap_ratio_row(label, ratios);
    }

    println!("\n  单核的集中度：原始 vs 折算后（差距 = 规则咬合的深度）");
    println!("  {:>6} {:>10} {:>10}", "k", "原始主C/均", "有效主C/均");
    for (label, raw, eff) in &conc_table {
        println!("  {label:>6} {raw:>10.2} {eff:>10.2}");
    }

    println!("\n  注：k = ∞ 那一行是 0.80 总闸下的定案基线，应与 ⑩ 表逐格相同——");
    println!(
        "      同局数、同种子、同标定，唯一的差别是折算恒等。若不一致，先查种子配方与 calib。"
    );
}

// ─────────────────────────────────────────────────────────────
// 棋手层：体力分配扫描（tog-sim pilot）
// ─────────────────────────────────────────────────────────────
//
// 这一节只回答一个问题：**一局体力够不够同时买牌与买经验**。
//
// 它不跑战斗，也不生成阵容——因为「棋手等级」的全部作用（商店阶位门控、
// 人口上限）都要等阵容/商店层才能生效。这里能测的是更窄的一件事：
// 三条策略下，棋手分别在第几波到达几级，以及体力被谁花掉了。
//
// 这个窄问题的价值在于：`docs/16 §1.2` 的「到达波次」表是**手算**的。
// 手算会漏掉溢出（升级后剩余经验）、漏掉体力上限（12）吃掉的攒钱，
// 也会在不同口径之间悄悄换假设。跑一遍才知道表里有几个数是估算。

/// 体力分配策略。
#[derive(Clone, Copy, PartialEq, Eq)]
enum PilotPolicy {
    /// 完全不投：体力全买牌（`docs/16 §1.2` 的「纯推进到达」列）。
    Rush,
    /// 适度投：Lv5 之前每波最多买 1 次经验，余钱买牌。
    XpFirst,
    /// 全投：能买就买经验，不设每波上限（理论上限，不是玩法建议）。
    Max,
}

impl PilotPolicy {
    const ALL: [Self; 3] = [Self::Rush, Self::XpFirst, Self::Max];

    fn label(self) -> &'static str {
        match self {
            Self::Rush => "纯推进",
            Self::XpFirst => "经验优先",
            Self::Max => "能买就买",
        }
    }
}

/// 一次模拟的读数。
struct PilotRun {
    /// `reached[lv]` = 第几波到达该级。0 表示开局即有（Lv1）。
    reached: [Option<u32>; 7],
    /// 买了几张牌。
    cards: u32,
    /// 买了几次经验（补齐制下"一次"= 一次升级）。
    buys: u32,
    /// 花在经验上的体力总额。
    spent_xp: i32,
    /// 结束时剩余体力。
    left: i32,
    /// 结束时等级。
    level: u8,
}

/// 跑一条策略。`waves` 是该局的总波数（18 / 22 / 27 三档来自 docs/16 §1）。
fn run_pilot(waves: u32, policy: PilotPolicy) -> PilotRun {
    let st = &config().economy.stamina;
    let pf = &config().pilot;
    let curve: Vec<u32> = pf.levels.iter().map(|l| l.xp_to_next).collect();

    let card_cost = i32::try_from(st.card_cost).unwrap_or(3);
    let rate = i32::try_from(st.xp_per_energy).unwrap_or(1).max(1);
    let per_turn = i32::try_from(st.per_turn).unwrap_or(3);
    let cap = i32::try_from(st.max).unwrap_or(12);

    let mut prog = PilotProgress::new();
    let mut reached: [Option<u32>; 7] = [None; 7];
    reached[1] = Some(0);
    let mut stamina = i32::try_from(st.start).unwrap_or(8);
    let (mut cards, mut buys) = (0u32, 0u32);
    let mut spent_xp = 0i32;

    for wave in 1..=waves {
        // ① 每回合理财：+per_turn，受上限约束（超出的部分是真的丢了，
        //    不是"存到上限后再存"——上限存在的意义就是让囤积有代价）。
        stamina = (stamina + per_turn).min(cap);

        // ② 自然经验：第 1 回合 0、拍卖回合只发 3（**不叠加**战斗的 1）、其余 1。
        //    口径全部来自 `pilot.ron` 的 `natural`，这里不写第二个加法点。
        let round = u8::try_from(wave).unwrap_or(u8::MAX);
        for u in prog.add_xp(pf.natural.for_round(round), &curve) {
            reached[usize::from(u.level)] = Some(wave);
        }

        // ③ 策略决定的经验投入。**补齐制**：一次付清本级缺口，没有"买 2 点"。
        //
        // 这一条把老模型整个改掉了：以前是"2 体力买 2 经验"，可以攒碎片；
        // 现在一次点击的价格就是 `缺口 × 汇率`，所以"还差 1 点"时那 1 点
        // 只值 1 体力，"还差 6 点"时值 6 点——自然经验白送的那几点，
        // 第一次有了真实的省体力价值。
        let buy_once = |prog: &mut PilotProgress,
                        stamina: &mut i32,
                        buys: &mut u32,
                        spent: &mut i32,
                        wave: u32,
                        reached: &mut [Option<u32>; 7]| {
            let Some(gap) = prog.remaining(&curve) else {
                return false;
            };
            let cost = i32::try_from(gap).unwrap_or(i32::MAX).saturating_mul(rate);
            if *stamina < cost {
                return false;
            }
            *stamina -= cost;
            *spent += cost;
            *buys += 1;
            for u in prog.add_xp(gap, &curve) {
                reached[usize::from(u.level)] = Some(wave);
            }
            true
        };
        match policy {
            PilotPolicy::Rush => {}
            PilotPolicy::XpFirst => {
                // 每波最多 1 次：这就是文档里「买满」列的隐含假设。
                let _ = buy_once(
                    &mut prog,
                    &mut stamina,
                    &mut buys,
                    &mut spent_xp,
                    wave,
                    &mut reached,
                );
            }
            PilotPolicy::Max => {
                // 连买到买不动或满级。
                while buy_once(
                    &mut prog,
                    &mut stamina,
                    &mut buys,
                    &mut spent_xp,
                    wave,
                    &mut reached,
                ) {}
            }
        }

        // ④ 剩下的钱买牌（每张 card_cost）
        while stamina >= card_cost {
            stamina -= card_cost;
            cards += 1;
        }
    }

    PilotRun {
        reached,
        cards,
        buys,
        spent_xp,
        left: stamina,
        level: prog.level(),
    }
}

/// 策划案附录 A 的手算表：`(等级, 纯自然经验达成回合, 买满回合)`。
///
/// 硬编码是刻意的。它是**外部对照**，不是从代码里推出来的——
/// 若改成从同一份配置算，那就成了"自己和自己对账"，永远一致，永远没用。
///
/// 附录 A 的前提是"拍卖回合 = 4/8/12，共三次"。本作配了 4/8/12/16/20 五次，
/// 所以在 R12 之后两套口径必然分开：多出来的两次拍卖各多给 2 点。
/// 因此**只有 R≤12 能达成的那两级（Lv2 R6、Lv3 R15 的 Lv2 部分）可以逐格比对**，
/// 其余只显示不判定——把它们判成红，等于在惩罚一条自己选择的口径。
const DOCS_ARRIVAL: [(usize, Option<u32>, Option<u32>); 5] = [
    (2, Some(6), Some(1)),
    (3, Some(15), Some(3)),
    (4, Some(32), Some(6)),
    (5, Some(55), Some(10)),
    (6, Some(82), Some(14)),
];

fn fmt_wave(v: Option<u32>) -> String {
    match v {
        Some(0) => "起".to_string(),
        Some(n) => n.to_string(),
        None => "—".to_string(),
    }
}

fn run_pilot_scan() {
    let st = &config().economy.stamina;
    let pf = &config().pilot;

    println!("\n{}", "═".repeat(96));
    println!("棋手层 · 体力分配扫描");
    println!(
        "  每波 +{} 体力（上限 {}）、自然经验 第1回合{} / 普通{} / 拍卖{}（第 {:?} 回合）；\
         买牌 {} 体力、买经验 1 体力 = {} 经验（补齐制）",
        st.per_turn,
        st.max,
        pf.natural.first_round,
        pf.natural.battle,
        pf.natural.auction,
        pf.natural.auction_rounds,
        st.card_cost,
        st.xp_per_energy
    );
    println!(
        "  起手 {} 体力。累计升级需求 {} 经验（策划案 §3.1 的基础曲线）",
        st.start,
        pf.xp_cumulative_to(pf.max_level())
    );
    println!("  注意：本模型不含刷新。docs/16 §1.3 的 8 次刷新从「余额」列里扣。");
    println!("{}", "═".repeat(96));

    // ── ① 三档波数 × 三条策略 ─────────────────────────────
    println!(
        "\n  {:<6} {:<10} {:>4} {:>4} {:>4} {:>4} {:>4} | {:>5} {:>6} {:>5} {:>5}",
        "波数", "策略", "Lv2", "Lv3", "Lv4", "Lv5", "Lv6", "买牌", "买经验", "余额", "终级"
    );
    let mut runs: Vec<(u32, PilotPolicy, PilotRun)> = Vec::new();
    for waves in [18u32, 22, 27] {
        for policy in PilotPolicy::ALL {
            let r = run_pilot(waves, policy);
            println!(
                "  {:<6} {:<10} {:>4} {:>4} {:>4} {:>4} {:>4} | {:>5} {:>6} {:>5} {:>5}",
                waves,
                policy.label(),
                fmt_wave(r.reached[2]),
                fmt_wave(r.reached[3]),
                fmt_wave(r.reached[4]),
                fmt_wave(r.reached[5]),
                fmt_wave(r.reached[6]),
                r.cards,
                r.buys,
                r.left,
                format!("Lv{}", r.level)
            );
            runs.push((waves, policy, r));
        }
        println!();
    }

    // ── ② 与策划案附录 A 的手算表对账 ──────────────────────
    //
    // 附录 A 的前提是"拍卖 4/8/12 三次"。本作配了 4/8/12/16/20 五次，
    // 两套口径在 R12 之后必然分开，所以只判 R≤12 就能达成的 Lv2 / Lv3，
    // 其余把差值报出来当资料看。
    println!("  与策划案附录 A 对账（纯自然经验，27 波上限局；附录按拍卖 4/8/12 三次算）");
    println!(
        "  {:<6} {:>10} {:>10} {:>10} {:>10}  判定",
        "等级", "附录·自然", "实测·自然", "附录·买满", "实测·投入"
    );
    let rush27 = &runs
        .iter()
        .find(|(w, p, _)| *w == 27 && *p == PilotPolicy::Rush)
        .map(|(_, _, r)| r)
        .unwrap();
    let xp22 = &runs
        .iter()
        .find(|(w, p, _)| *w == 22 && *p == PilotPolicy::XpFirst)
        .map(|(_, _, r)| r)
        .unwrap();
    let mut mismatch = 0u32;
    for (lv, doc_rush, doc_buy) in DOCS_ARRIVAL {
        let got_rush = rush27.reached[lv];
        let got_buy = xp22.reached[lv];
        // 只有"附录说 R≤12 就能到"的那几级可以逐格判：那一段两套拍卖口径相同。
        let comparable = doc_rush.is_some_and(|r| r <= 12);
        let ok = !comparable || got_rush == doc_rush;
        if !ok {
            mismatch += 1;
        }
        let drift = match (doc_buy, got_buy) {
            (Some(a), Some(b)) => format!("差 {} 波", i64::from(b) - i64::from(a)),
            (Some(_), None) => "到不了".to_string(),
            (None, Some(_)) => "附录说不可达".to_string(),
            (None, None) => String::new(),
        };
        println!(
            "  {:<6} {:>10} {:>10} {:>10} {:>10}  {}",
            format!("Lv{lv}"),
            fmt_wave(doc_rush),
            fmt_wave(got_rush),
            fmt_wave(doc_buy),
            fmt_wave(got_buy),
            if ok {
                if comparable {
                    format!("✔ {drift}")
                } else {
                    format!("— 超出 27 波，不判（{drift}）")
                }
            } else {
                "✖ 纯自然不符".to_string()
            }
        );
    }
    if mismatch == 0 {
        println!("\n  ✔ 可判的两格一致：曲线 7/13/17/23/27 与自然经验 +1/+3 的口径没漂。");
        println!("    Lv4 起附录按三次拍卖算，本作五次，实测必然更早——那是口径差，不是 bug。");
    } else {
        println!("\n  ✖ 有 {mismatch} 格与附录不符——配置或规则至少一处该改。");
    }

    // ── ③ 「买满」的两个口径 ──────────────────────────────
    //
    // 这是本轮扫描真正发现的东西：文档里"买满到达 Lv6 = 第 14 波"隐含了
    // 「每回合最多买一次经验」这个从未写明的假设。若允许连买，同一个
    // 22 波局能在第 10 波前后就满级——差 4 波，而 4 波 = 12 体力。
    let max22 = &runs
        .iter()
        .find(|(w, p, _)| *w == 22 && *p == PilotPolicy::Max)
        .map(|(_, _, r)| r)
        .unwrap();
    println!("\n  「买满」有两个口径，差在「一回合能买几次经验」：");
    println!(
        "    · 每回合最多 1 次 → Lv6 在第 {} 波（体力还买得起 {} 张牌）",
        fmt_wave(xp22.reached[6]),
        xp22.cards
    );
    println!(
        "    · 能买就买       → Lv6 在第 {} 波（只买得起 {} 张牌）",
        fmt_wave(max22.reached[6]),
        max22.cards
    );
    println!("    两条路的体力账不同，但都受同一个上限 {} 约束。", st.max);

    // ── ④ 体力账：74 是不是真的够 ─────────────────────────
    let budget =
        i32::try_from(st.start).unwrap_or(8) + i32::try_from(st.per_turn).unwrap_or(3) * 22;
    let spend_cards =
        i32::try_from(xp22.cards).unwrap_or(0) * i32::try_from(st.card_cost).unwrap_or(3);
    let spend_xp = xp22.spent_xp;
    println!("\n  体力账（22 波中位局，经验优先策略）：");
    println!(
        "    入账  {budget:>3}  = 起手 {} + {} × 22",
        st.start, st.per_turn
    );
    println!(
        "    买牌  {spend_cards:>3}  = {} 张 × {}",
        xp22.cards, st.card_cost
    );
    println!(
        "    经验  {spend_xp:>3}  = {} 次升级（补齐制，1 体力 = {} 经验）",
        xp22.buys, st.xp_per_energy
    );
    let after_reroll = xp22.left - 8;
    println!(
        "    余额  {:>3}  → 扣掉 8 次刷新（docs/16 §1.3 的经验值）后剩 {after_reroll}{}",
        xp22.left,
        if after_reroll < 0 {
            "：这档把体力吃干了，没有刷新余地——想刷新就得少买牌"
        } else {
            ""
        }
    );
    println!(
        "    合计  {} / {budget}（{}）",
        spend_cards + spend_xp + xp22.left,
        if spend_cards + spend_xp + xp22.left == budget {
            "闭合"
        } else {
            "不闭合——体力的去向有遗漏"
        }
    );

    // ── ⑤ 人口上限：等级给的上限对 6 格究竟意味着什么 ─────
    println!("\n  人口上限随等级（棋盘固定 6 格）：");
    print!("    ");
    for lv in &pf.levels {
        print!("Lv{}={}  ", lv.level, lv.deploy_cap);
    }
    println!();
    println!("    含义：起手只能上 3 尊，Lv6 才铺满 6 格。");
    println!("    即「多上一个人」这件事本身要花体力——这是铺开的成本，也是 I8 的另一半。");

    // ── ⑥ 天赋池：现在有多少条真的会生效 ──────────────────
    println!("\n  天赋池实装状态：");
    for tier in tog_config::pilot::TalentTier::ALL {
        let total = pf.pool_size(tier);
        let live = pf
            .talents
            .items
            .iter()
            .filter(|t| t.tier == tier && t.status == tog_config::pilot::TalentStatus::Live)
            .count();
        let pick = pf.tier_rule(tier).map_or(0, |r| r.picks);
        println!(
            "    {}档：{total} 条（{live} 条已生效 / {} 条待实装），每次三选一抽 {} 张",
            tier.name(),
            total - live,
            pick
        );
    }
    let pending = pf.pending_talents();
    if !pending.is_empty() {
        println!("\n  待实装清单（抽到等于空过，界面必须显示）：");
        for t in pending {
            println!(
                "    · {:<16} {} —— 等：{}",
                t.id,
                t.name,
                t.needs.as_deref().unwrap_or("（未标注）")
            );
        }
    }
    println!("\n{}", "═".repeat(96));
}

// ═══════════════════════════════════════════════════════════════════════════
//  商店：阶位 × 类别的实际出现率（docs/16 §4.6）
// ═══════════════════════════════════════════════════════════════════════════

/// `docs/16 §4.6` 的五个关键格：`(等级, 阶位, 文档单张命中%, 文档三选一%)`。
///
/// 硬编码是刻意的：这是**外部对照**，不从配置推出来。
/// 若改成从 `rank_table × category_table` 现算，就成了自己和自己对账——
/// 永远一致，永远发现不了文档与配置的偏离。
const DOCS_HIT: [(u8, u8, f64, f64); 5] = [
    (6, 6, 4.40, 12.6),
    (6, 4, 16.5, 41.8),
    (4, 4, 11.7, 31.2),
    (4, 2, 19.5, 47.8),
    (2, 3, 12.8, 33.6),
];

/// 只在"测量概率表"时用的内容源。
///
/// 英雄按真实阶位分桶；装备与效果给 1 个占位候选，只为让非空格子存在——
/// 本轮还没有装备牌与效果牌的卡面，若让它们返回 0，
/// 抽取器会把权重重新归一到英雄上，测出来的就不是概率表了。
struct MeasureSource {
    /// 每阶的神下标。
    by_rank: [Vec<usize>; 6],
}

impl MeasureSource {
    fn from_config(c: &Config) -> Self {
        let mut by_rank: [Vec<usize>; 6] = Default::default();
        let mut idx = 0usize;
        // 只取五行：中立「江湖客」的战斗规则与五行卡不同（不吃相克、借势），
        // 把它塞进"每阶取一尊做代表"的样本池，量出来的数就不再是五行的数，
        // 而这种漂移只会在报告里表现为"某个阶位的基线变了"，看不出原因。
        for p in c.factions.elemental() {
            for g in &p.gods {
                let r = usize::from(g.rank).saturating_sub(1);
                if let Some(slot) = by_rank.get_mut(r) {
                    slot.push(idx);
                }
                idx += 1;
            }
        }
        Self { by_rank }
    }
}

impl tog_core::shop::Source for MeasureSource {
    fn size(&self, kind: tog_core::CardKind, rank: u8) -> usize {
        match kind {
            tog_core::CardKind::Hero => self
                .by_rank
                .get(usize::from(rank).saturating_sub(1))
                .map_or(0, Vec::len),
            // 占位候选数要接近真实库存，否则"同刷不重复"会把抽过的格子排除，
            // 后续位置被推向英雄，测出来的三选一偏高——那是量具的错，不是表的错。
            // 真实库存：装备 20 件成装 / 6 种基础件，效果每种 2–3 张（docs/16 §5）。
            tog_core::CardKind::Gear => 20,
            tog_core::CardKind::Effect => 6,
            tog_core::CardKind::Talent => 0,
        }
    }

    fn available(&self, _kind: tog_core::CardKind, _rank: u8, _idx: usize) -> bool {
        true
    }

    fn key(&self, kind: tog_core::CardKind, rank: u8, idx: usize) -> Option<u64> {
        Some((u64::from(kind.index() as u8) << 40) | (u64::from(rank) << 24) | idx as u64)
    }
}

/// 类别 → 中文。规则层用英文枚举，报表里不该出现英文。
fn kind_cn(kind: tog_core::CardKind) -> &'static str {
    match kind {
        tog_core::CardKind::Hero => "英雄",
        tog_core::CardKind::Gear => "装备",
        tog_core::CardKind::Effect => "效果",
        tog_core::CardKind::Talent => "天赋",
    }
}

/// 终端显示宽度：CJK 记 2 列。
///
/// `format!("{:<5}", "等级")` 只补 3 个空格（字符数），但屏幕上"等级"占 4 列，
/// 于是表头比数据行宽一列、整张表错位。报表是给人读的，列不齐就等于没对齐。
fn disp_width(s: &str) -> usize {
    s.chars()
        .map(|c| if u32::from(c) > 0x2E80 { 2 } else { 1 })
        .sum()
}

/// 左对齐补到 `w` 显示列。
fn pad_r(s: &str, w: usize) -> String {
    let mut out = s.to_string();
    out.push_str(&" ".repeat(w.saturating_sub(disp_width(s))));
    out
}

/// 右对齐补到 `w` 显示列。
fn pad_l(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(disp_width(s))))
}

fn run_shop_scan(runs: u32) {
    let cfg = CONFIG.get().expect("配置已初始化");
    let rank_pct: Vec<[u32; 6]> = cfg
        .shop
        .rank_table
        .iter()
        .map(|r| {
            let mut row = [0u32; 6];
            for (i, v) in r.ranks.iter().take(6).enumerate() {
                row[i] = *v;
            }
            row
        })
        .collect();
    let cat_pct: Vec<[u32; 4]> = cfg
        .shop
        .category_table
        .iter()
        .map(|r| [r.hero, r.gear, r.effect, r.talent])
        .collect();
    let table = tog_core::ShopTable::new(&rank_pct, &cat_pct)
        .unwrap_or_else(|e| panic!("shop.ron 的概率表非法：{e}"));
    let src = MeasureSource::from_config(cfg);

    println!("\n{}", "═".repeat(104));
    println!("  商店出现率：阶位表 × 类别表");
    println!(
        "  每级 {} 次刷新（每次 3 张）· 内容源用占位，只为测概率表本身",
        runs
    );
    println!("{}", "═".repeat(104));

    // ── ① 解析值（表直接相乘，无采样误差）───────────────────
    let analytic = |lv: u8, rank: u8| -> f64 {
        let r = f64::from(
            cfg.shop
                .rank_row(lv)
                .map_or(0, |x| x.ranks[usize::from(rank) - 1]),
        );
        let h = f64::from(cfg.shop.category_row(lv).map_or(0, |x| x.hero));
        r / 100.0 * h / 100.0
    };

    // ── ② 实测值 ───────────────────────────────────────────
    //
    // 两个口径必须分开量，否则判断不出口径差异还是表错了：
    //   单张   —— 每次刷新只抽 1 张，等于"有放回独立抽样"，对应文档的 p
    //   三选一 —— 每次刷新抽 3 张，**同刷不重复**（docs/16 §6.4 第三条）
    // 后者不是 1−(1−p)³：抽走一张之后该格少一个候选，比例会变。
    // 文档那个 1−(1−p)³ 是独立近似，这里正好量出近似误差有多大。
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut roll = move |upper: u32| -> u32 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        if upper == 0 {
            0
        } else {
            (seed % u64::from(upper)) as u32
        }
    };
    // `[等级-1][类别][阶位-1]`，单抽
    let mut single = [[[0u64; 6]; 4]; 6];
    // 3 抽刷新里"至少一张命中"的次数，`[等级-1][阶位-1]`
    let mut refresh_hit = [[0u64; 6]; 6];
    for lv in 1..=6u8 {
        for _ in 0..runs {
            for p in tog_core::shop::draw(
                &table,
                &tog_core::Request {
                    level: lv,
                    count: 1,
                    prefer: None,
                },
                &src,
                &mut roll,
            ) {
                single[usize::from(lv) - 1][p.kind.index()][usize::from(p.rank) - 1] += 1;
            }

            let picked = tog_core::shop::draw(
                &table,
                &tog_core::Request {
                    level: lv,
                    count: 3,
                    prefer: None,
                },
                &src,
                &mut roll,
            );
            for rank in 1..=6u8 {
                if picked
                    .iter()
                    .any(|p| p.kind == tog_core::CardKind::Hero && p.rank == rank)
                {
                    refresh_hit[usize::from(lv) - 1][usize::from(rank) - 1] += 1;
                }
            }
        }
    }

    // ── ③ 对账表 ───────────────────────────────────────────
    let head = format!(
        "\n  {} {}  {} {}   {} {}   判定",
        pad_r("等级", 5),
        pad_r("阶位", 5),
        pad_l("文档·单张", 9),
        pad_l("实测·单张", 9),
        pad_l("文档·三选一", 10),
        pad_l("实测·三选一", 10)
    );
    println!("{head}");
    let mut bad = 0;
    for (lv, rank, doc_hit, doc_ge1) in DOCS_HIT {
        let a = analytic(lv, rank) * 100.0;
        let got = single[usize::from(lv) - 1][tog_core::CardKind::Hero.index()]
            [usize::from(rank) - 1] as f64
            / runs as f64
            * 100.0;
        let ge1 =
            refresh_hit[usize::from(lv) - 1][usize::from(rank) - 1] as f64 / runs as f64 * 100.0;
        // 单张要贴文档（容差含采样噪声）；三选一只要求与文档同量级（差 < 2pp），
        // 因为两者口径本来就不同。
        // 文档的值取到一位小数，所以解析值容差留半个单位；
        // 实测值再留采样噪声（2 万抽时 σ ≈ 0.25pp，取 2.5σ）；
        // 三选一是另一个口径，只要求差 < 2pp。
        let ok =
            (a - doc_hit).abs() <= 0.06 && (got - a).abs() < 0.65 && (ge1 - doc_ge1).abs() < 2.0;
        if !ok {
            bad += 1;
        }
        println!(
            "  {} {}  {} {}   {} {}   {}",
            pad_r(&format!("Lv{lv}"), 5),
            pad_r(&format!("{rank} 阶"), 5),
            pad_l(&format!("{doc_hit:.2}%"), 9),
            pad_l(&format!("{got:.2}%"), 9),
            pad_l(&format!("{doc_ge1:.1}%"), 10),
            pad_l(&format!("{ge1:.1}%"), 10),
            if ok { "✔" } else { "✖ 不符" }
        );
    }
    if bad == 0 {
        println!("\n  ✔ 五格全对：表 × 表 = 文档；抽取器的单张分布 = 表。");
        println!("    三选一与 1−(1−p)³ 的差就是「同刷不重复」的影响，量级见上表。");
    } else {
        println!("\n  ✖ 有 {bad} 格不符——文档、配置、抽取器至少一处该改。");
    }

    // ── ④ 六阶是惊喜还是标配 ───────────────────────────────
    let p6 = analytic(6, 6);
    let miss1 = (1.0 - p6).powi(24);
    // 实测：24 张（8 次刷新 × 3）一张都没有的比例
    let mut miss_real = 0u64;
    let trips = 20_000u32;
    for _ in 0..trips {
        let mut seen = false;
        for _ in 0..8 {
            for p in tog_core::shop::draw(
                &table,
                &tog_core::Request {
                    level: 6,
                    count: 3,
                    prefer: None,
                },
                &src,
                &mut roll,
            ) {
                if p.kind == tog_core::CardKind::Hero && p.rank == 6 {
                    seen = true;
                }
            }
        }
        if !seen {
            miss_real += 1;
        }
    }
    let miss_real = miss_real as f64 / f64::from(trips) * 100.0;
    println!(
        "\n  6 阶英雄（Lv6）：单张 {:.2}% · 24 张（8 刷 × 3）里一张都见不到 = 独立近似 {:.1}% / 实测 {:.1}%",
        p6 * 100.0,
        miss1 * 100.0,
        miss_real
    );
    println!(
        "    {}",
        if (0.28..=0.40).contains(&(miss_real / 100.0)) {
            "✔ 落在设计意图内（约三分之一的对局遇不到）"
        } else {
            "✖ 偏离设计意图：6 阶要么成了标配，要么成了传说"
        }
    );

    // ── ⑤ 每级的实际分布 ───────────────────────────────────
    println!("\n  每级单抽分布（%），列 = 1..6 阶");
    println!(
        "  {:<5} {:<5} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "等级", "类别", "1 阶", "2 阶", "3 阶", "4 阶", "5 阶", "6 阶"
    );
    for lv in 1..=6u8 {
        for kind in tog_core::CardKind::ALL {
            let row = &single[usize::from(lv) - 1][kind.index()];
            if row.iter().all(|n| *n == 0) {
                continue;
            }
            print!("  {:<5} {:<5}", format!("Lv{lv}"), kind_cn(kind));
            for n in row {
                let pct = *n as f64 / runs as f64 * 100.0;
                print!(" {:>7.1}%", pct);
            }
            println!();
        }
    }

    // ── ⑥ 保底三条的存在性 ─────────────────────────────────
    let pity = cfg.shop.pity;
    println!(
        "\n  保底：本命阵营连续 {} 次未出 → 强制；最高阶连续 {} 波未出 → 强制；同刷不重复 = {}",
        pity.pantheon_misses, pity.rank_drought_waves, pity.no_dupe_within_refresh
    );
    println!("\n{}", "═".repeat(104));
}

// ─────────────────────────────────────────────────────────────
// 属性快照：六原型 × 等级 × 人数
// ─────────────────────────────────────────────────────────────

/// 一个原型在"这一级、这一队人数"下单兵的属性与派生量。
struct Snap {
    hp: f32,
    off: f32,
    def: f32,
    res: f32,
    mit_d: f32,
    mit_r: f32,
    ehp: f32,
    dps: f32,
}

/// 按与 `run::god_pv` **同一条口径**算单兵属性：
/// 单人 PV = 基准 × 余量 × 倍率 ÷ 人数。
fn snap_of(
    cfg: &Config,
    rules: &Rules,
    key: tog_config::combat::ProtoKeyCfg,
    level: u16,
    n: f32,
) -> Snap {
    let anchor = rules.base_stats.atk;
    let margin = cfg.enemies.curve.player_headroom as f32;
    let model = cfg
        .combat
        .prototype_model(key)
        .expect("combat.ron 的六原型不应缺")
        // 指数以 `rules`（也就是敌人那一路用的那个包）为准，而不是以配置文件为准：
        // `SIM_DEF_GROWTH` 改的是 `rules`，两处各读一份会让 A/B 静默失效——
        // 第一版就是这么做的，两次跑出来逐位相同。
        .with_def_growth(rules.battle.def_growth);
    let pv = anchor * margin * rules.level.mult(level) / n;
    let st = model.stats(pv);
    let mit_d = tog_core::combat::mitigation(st.def, st.pen, &rules.battle);
    let mit_r = tog_core::combat::mitigation(st.res, st.pen, &rules.battle);
    // 双防取几何平均：一局里既会被物理打也会被法术打（`power.rs` 同口径）。
    let ehp = st.max_hp / ((1.0 - mit_d) * (1.0 - mit_r)).sqrt();
    let off = if st.mag > st.atk { st.mag } else { st.atk };
    let dps = st.atk_speed * off * (1.0 + st.crit_rate / 100.0 * (st.crit_dmg - 1.0));
    Snap {
        hp: st.max_hp,
        off,
        def: st.def,
        res: st.res,
        mit_d,
        mit_r,
        ehp,
        dps,
    }
}

/// 属性快照量具。
///
/// # 它补的是什么
///
/// 对标参考表（`docs/王者万象棋英雄属性数值表.xlsx`）的「等级快照速查」页——
/// 那张表能回答"六档等级下每个定位长什么样"，我们此前只能靠 `tog-sim run`
/// 看**最终血线**这一个数。血线是结论，不是数值：它变了你也说不清是攻、是血、
/// 还是减伤变的。
///
/// 这个量具把中间量全部摊开：HP / 攻 / 防 / 减伤 / 有效血量 / DPS / TTK。
/// 三条验收项靠它判：
/// ① **人数守恒**：同一级、同一份总 PV 摊给 n 个人，总 EHP 与总 DPS 该不随 n 变；
/// ② **后期不触顶**：六原型的减伤率在 999 级仍要互不相同（不许全撞 `cap`）；
/// ③ **TTK 趋势**：等级升高时 TTK 的漂移幅度，决定"后期是不是每场都在超时判负"。
fn run_curve() {
    let cfg = config();
    let mut bag = rules().clone();
    // `SIM_DEF_GROWTH=x`：覆盖防御缩放指数，用来做 A/B。
    // 这个数只影响 `k != 1` 的局面，所以"改前改后各跑一次 run"看不出差别——
    // 必须在这里并排看 1 尊与 6 尊的 EHP 才认得出它到底改了什么。
    if let Ok(v) = std::env::var("SIM_DEF_GROWTH")
        && let Ok(v) = v.trim().parse::<f32>()
    {
        bag.battle.def_growth = v.clamp(0.0, 1.0);
    }
    let rules = &bag;
    let margin = cfg.enemies.curve.player_headroom as f32;
    use tog_config::combat::ProtoKeyCfg;

    println!();
    println!("════════════════════════════════════════════════════════════════════════════");
    println!("属性快照 · 六原型 × 等级 × 人数");
    println!(
        "  单人 PV = 基准 {:.0} × 余量 {margin:.2} × 等级倍率 ÷ 人数（与 run::god_pv 同源）",
        rules.base_stats.atk
    );
    println!(
        "  防御缩放指数 def_growth = {:.2}（0 = 绝对值；1 = 与生命/攻击同比例）",
        rules.battle.def_growth
    );
    println!("════════════════════════════════════════════════════════════════════════════");

    // 一局实际会经过的等级：1 起手、19/51/84 中段、108 终局；再加 200/999 看长线。
    for (level, n) in [
        (1u16, 3.0f32),
        (51, 3.0),
        (108, 3.0),
        (108, 6.0),
        (999, 6.0),
        // 999 级必须同时看 3 尊与 1 尊：`cap` 是按**单兵**DEF 判的，
        // 而单兵 DEF 含"÷人数"。只看 6 尊会得出"离上限还很远"的错误结论——
        // 6 尊时坦克 61.7%，1 尊时直接撞 75%（`DEF = 92×31.5 = 2898`）。
        (999, 3.0),
        (999, 1.0),
    ] {
        println!();
        println!("【Lv{level} · {n:.0} 尊 · 单兵】");
        println!(
            "  {:<6}{:>9}{:>9}{:>8}{:>8}{:>9}{:>9}{:>10}{:>8}",
            "原型", "HP", "攻/法", "物防", "抗性", "减伤", "EHP", "DPS", "TTK(s)"
        );
        for key in ProtoKeyCfg::ALL {
            let s = snap_of(cfg, rules, key, level, n);
            println!(
                "  {:<6}{:>9.0}{:>9.0}{:>8.0}{:>8.0}{:>9.1}{:>9.0}{:>10.1}{:>8.1}",
                key.name(),
                s.hp,
                s.off,
                s.def,
                s.res,
                s.mit_d * 100.0,
                s.ehp,
                s.dps,
                s.ehp / s.dps.max(1e-6)
            );
        }
        // 减伤率是否撞上硬上限：撞了就等于六原型在这一项上没有区别。
        //
        // 两条腿都要看。`cap` 是 `mitigation()` 的最后一步，物理与法术共用同一条
        // 上限；只查物防会漏掉"法师抗性先撞顶"那一半——而法师的 `res` 恰好是
        // 六原型里最高的，它才是先撞的那一个。
        let cap = rules.battle.mitigation.cap;
        let hit = |s: &Snap| (s.mit_d - cap).abs() < 1e-6 || (s.mit_r - cap).abs() < 1e-6;
        let capped = ProtoKeyCfg::ALL
            .iter()
            .filter(|k| hit(&snap_of(cfg, rules, **k, level, n)))
            .count();
        if capped > 0 {
            println!(
                "    ⚠ {capped} 个原型的减伤已撞上限 {:.0}%：这些原型在这一项上已经没有区别",
                cap * 100.0
            );
        }
    }

    // ── 人数守恒 ──
    //
    // 全队总 PV 恒等于 `基准 × 余量 × 倍率`，与人数无关。这是设计意图（摊薄），
    // 所以**总 EHP 与总 DPS 都该不随人数变**。若 EHP 随人数掉，上阵就是负收益。
    println!();
    println!("【人数守恒 · Lv108 · 同一份总 PV 摊给 n 尊】");
    println!(
        "  {:<4}{:>10}{:>11}{:>10}{:>12}{:>12}",
        "n", "单兵HP", "单兵减伤", "总HP", "总EHP", "总DPS"
    );
    let base_ehp = snap_of(cfg, rules, ProtoKeyCfg::Tank, 108, 1.0).ehp;
    let base_dps = snap_of(cfg, rules, ProtoKeyCfg::Tank, 108, 1.0).dps;
    for n in [1u32, 2, 3, 4, 6] {
        let s = snap_of(cfg, rules, ProtoKeyCfg::Tank, 108, n as f32);
        println!(
            "  {:<4}{:>10.0}{:>11.1}{:>10.0}{:>12.0}{:>12.1}",
            n,
            s.hp,
            s.mit_d * 100.0,
            s.hp * n as f32,
            s.ehp * n as f32,
            s.dps * n as f32
        );
        let drift = (s.ehp * n as f32 / base_ehp - 1.0) * 100.0;
        if n > 1 && drift.abs() > 2.0 {
            println!(
                "      ⚠ 总 EHP 相对 n=1 漂移 {drift:+.1}%：摊薄没有守恒，                 总 DPS 漂移 {:.1}%",
                (s.dps * n as f32 / base_dps - 1.0) * 100.0
            );
        }
    }
    println!("  · 读法：总 DPS 一列必须平；总 EHP 一列不平就说明「属性减半」");
    println!("    被凹函数放大成了「有效血量掉更多」——那时上阵就是负收益。");
    println!();
}

// ─────────────────────────────────────────────────────────────
// 对账重放：吃实机导出的单位
// ─────────────────────────────────────────────────────────────

/// `cargo run -p tog-sim -- party`（配 `SIM_PARTY=<对账文件>`）。
///
/// # 这个模式存在的唯一理由
///
/// 量具与实机各自装配一遍，就会得到「同一个总战力、不同的形状」。
/// 2026-12-02 实测就是这么一对数：量具 **3 尊 122 打 294 能过（血线 24%）**，
/// 实机 **5 尊 225 打 294 全灭**。总战力高 1.84 倍的那一方反而输——
/// 这不是"曲线太陡"，也不是"量具太乐观"，而是两边根本不是同一支队伍。
///
/// 这个模式把**装配那一段整个跳过**：读实机写下的最终属性，直接 `Battle::new`。
/// 于是剩下的差异只可能来自引擎本身，而引擎只有一处可调：推进粒度。
/// 所以下面两种步长各跑一遍——实机 60Hz，量具 0.5s。
/// 同一批单位在两种粒度下若胜负不同，那之前每一次"量具说能过"都得打问号；
/// 若两种粒度一致，那么分歧就只能出在装配上，且已经被这份文件排除掉了。
fn run_party_replay() {
    let path = match std::env::var("SIM_PARTY") {
        Ok(p) if !p.trim().is_empty() => p,
        _ => {
            eprintln!("✖ 需要 SIM_PARTY=<对账文件>（实机侧用 TOG_EXPORT_PARTY=<同一路径> 写出）");
            std::process::exit(1);
        }
    };
    let file = match PartyFile::load(std::path::Path::new(&path)) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("✖ {e}");
            std::process::exit(1);
        }
    };

    let (mine, theirs) = file.split();
    println!();
    println!("{}", "═".repeat(100));
    println!("实机对账重放 · {path}");
    println!(
        "  {} · 房 {}·{} 第 {}/{} 波 · 面板我方 {:.0} 对敌 {:.0} · 我方 {} 尊 / 敌方 {} 个单位",
        file.writer,
        file.room,
        file.kind,
        file.index,
        file.total,
        file.team_pv,
        file.enemy_pv,
        mine.len(),
        theirs.len()
    );
    println!("{}", "═".repeat(100));

    // 表里带三样"不进战力、但会改变胜负"的东西：五行、伤害类型、触发器数。
    // 相克是 ×1.15/×0.90 的乘区，战技与装备的触发器决定第 N 下多打多少——
    // 少了它们，"同样的属性为什么打出不同结果"就永远没有答案。
    println!(
        "{:<10}{:<6}{:>4}{:>9}{:>6}{:>6}{:>8}{:>8}{:>8}{:>7}{:>7}{:>6}{:>5}",
        "单位", "敌我", "Lv", "阵位", "五行", "伤害", "攻", "法强", "血", "防", "抗", "速", "触发"
    );
    for u in &file.units {
        println!(
            "{:<10}{:<6}{:>4}{:>9}{:>6}{:>6}{:>8.0}{:>8.0}{:>8.0}{:>7.0}{:>7.0}{:>6.2}{:>5}",
            u.label,
            side_label(u.side),
            u.level,
            format!("({},{})", u.pos.row, u.pos.col),
            u.element.map_or("—", |e| element_label(e)),
            match u.dmg_kind {
                tog_core::combat::DamageKind::Physical => "物理",
                tog_core::combat::DamageKind::Magical => "法术",
                tog_core::combat::DamageKind::True => "真实",
            },
            u.stats.atk,
            u.stats.mag,
            u.stats.max_hp,
            u.stats.def,
            u.stats.res,
            u.stats.atk_speed,
            u.triggers.len()
        );
    }

    // 两种粒度：实机 60Hz，量具 0.5s。
    let solid = replay_party(&file, 1.0 / 60.0);
    let coarse = replay_party(&file, SIM_DT);
    println!();
    println!("  同一批单位、两种推进粒度（只差一帧走多久）：");
    for (name, b) in [("实机 1/60 s", &solid), ("量具 0.5 s", &coarse)] {
        println!(
            "    {name:<12} {} · 血线 {:>5.1}% · {:>6} 帧",
            if b.player_won() { "胜" } else { "败" },
            b.hp_ratio(Side::Player) * 100.0,
            b.tick
        );
    }
    if solid.player_won() != coarse.player_won() {
        println!();
        println!("  ⚠ 两种粒度结论不同：**步长本身就能翻掉胜负**。");
        println!("    那么「量具说能过」必须注明步长，与实机 60Hz 的结论不能混着用。");
    }

    // 战后逐人血量。用来回答"是谁先死的"——它比一个血线百分比更能说明形状问题。
    println!();
    println!("  战后（实机粒度 1/60 s）：");
    for u in &solid.units {
        let label = file
            .units
            .iter()
            .find(|s| s.id == u.id && s.side == u.side)
            .map_or("?", |s| s.label.as_str());
        let pct = if u.stats.max_hp > 0.0 {
            u.hp / u.stats.max_hp * 100.0
        } else {
            0.0
        };
        println!(
            "    {label:<10} {:<4} 血量 {:>5.1}%{}",
            side_label(u.side),
            pct.max(0.0),
            if u.alive { "" } else { "（阵亡）" }
        );
    }
}

/// 用对账文件里的单位跑一场，返回打完的 [`Battle`]（取血线/存活用）。
fn replay_party(file: &PartyFile, dt: f32) -> Battle {
    let units: Vec<Unit> = file.units.iter().map(UnitSnap::rebuild).collect();
    // 规则仍走本进程的配置（以及 `SIM_CRUSH` 一类的覆盖）——对账文件不存规则，
    // 见 `tog_config::party` 的模块说明。
    let rules = battle_rules();
    let mut battle = Battle::new(units, rules);
    let max_steps = (rules.timeout_secs / dt) as u32 + 4;
    while battle.result.is_none() && battle.tick < max_steps {
        battle.step(dt);
    }
    battle
}

/// 敌我两个字，只是为了让表能读。
fn side_label(side: Side) -> &'static str {
    match side {
        Side::Player => "我方",
        Side::Enemy => "敌方",
    }
}

/// 五行名，与 `factions.ron` 的名字一致。
fn element_label(element: tog_core::combat::Element) -> &'static str {
    use tog_core::combat::Element;
    match element {
        Element::Metal => "金",
        Element::Wood => "木",
        Element::Water => "水",
        Element::Fire => "火",
        Element::Earth => "土",
    }
}

fn main() {
    if let Err(e) = init_config() {
        eprintln!("✖ 配置加载失败：{e}");
        std::process::exit(1);
    }
    // 子命令：只跑 I8 候选 C 的扫描，不跑整条 ⓪–⑧ 流水线。
    // 带数字参数（流派序号）的旧用法不受影响——"gap" 解析成数字会失败，走不进这里。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "gap" || arg == "scan-gap")
    {
        let runs = std::env::args()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(GAP_RUNS);
        run_gap_scan(runs);
        return;
    }
    // 商店层：只跑概率表与出现率，不跑战斗，也不跑 ⓪–⑧ 流水线。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "shop" || arg == "shop-sim")
    {
        let runs = std::env::args()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(20_000);
        run_shop_scan(runs);
        return;
    }
    // 条件定价：跑真实战斗，度量条件装备落在六原型上的价值差。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "gear-proc" || arg == "proc")
    {
        run_gear_proc();
        return;
    }
    // 装备层：只做对账，不跑战斗，也不跑 ⓪–⑧ 流水线。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "gear" || arg == "gear-scan")
    {
        run_gear_scan();
        return;
    }
    // 20 选 3 穷举：装备"各有其用"的验收量具。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "gear-pick" || arg == "pick")
    {
        run_gear_pick();
        return;
    }
    // 单局推进：幕一能不能玩，以及 k=1.0 是松是紧。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "run" || arg == "run-sim")
    {
        run_run();
        return;
    }
    // 对账重放：吃实机导出的单位（`TOG_EXPORT_PARTY`），只跑战斗。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "party" || arg == "replay")
    {
        run_party_replay();
        return;
    }
    // 属性快照：六原型 × 等级 × 人数的中间量，对标参考表「等级快照速查」。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "curve" || arg == "snapshot")
    {
        run_curve();
        return;
    }
    // 人数解剖：把「少上一个人更强」拆到属性层 / 几何层。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "units" || arg == "party")
    {
        run_units();
        return;
    }
    // 棋手层：只跑体力分配，不跑战斗，也不跑 ⓪–⑧ 流水线。
    if let Some(arg) = std::env::args().nth(1)
        && (arg == "pilot" || arg == "pilot-sim")
    {
        run_pilot_scan();
        return;
    }
    println!(
        "╔══════════════════════════════════════════════════════════════════════════════════════════════════════════╗"
    );
    println!(
        "║  水浒108 · 八流派千局模拟（战斗层 v2）                                                                   ║"
    );
    println!(
        "║  每流派 {} 局 · 11 词条 / 8 引擎 · 数值来自 config/*.ron，战斗调用 tog-core::Battle                     ║",
        N_RUNS
    );
    println!(
        "╚══════════════════════════════════════════════════════════════════════════════════════════════════════════╝"
    );

    // ⓪ 标定：先让八流派站在同一条战力起跑线上
    println!("\n{}", "═".repeat(126));
    println!(
        "⓪ 引擎标定（求解每流派系数，使「PV/需求」= {:.2}，标定线由 ⓪a 裁决）",
        CALIB_TARGET
    );
    println!("  目的：把「数值大小」这个干扰项消掉，剩下的差异才是「结构差异」");
    println!("  注意：标定只拉平「数值」，不拉平「结果」。同样一条标定线上，");
    println!(
        "        真实战斗打出来的通关率会因结构（集中度/节奏/上限）而不同——那正是要测的东西。"
    );
    println!("{}", "═".repeat(126));
    let raw = Params::default();
    let los_solve = loadouts();

    // ⓪a 标定线本身怎么定
    //
    // 这一步是这一版最重要的方法修正。旧布尔模型里，「标定线」只能取 >1.0，
    // 因为判定是 `PV >= 需求` 的非黑即白，1.0 以下一律败北——标定线就是断崖边，
    // 取 1.05 纯粹是为了不站在悬崖上。
    // 血量维度里 1.0 意味着"势均力敌"，是一个有意义的中点，不是悬崖。
    // 所以"标定到 1.05"这个从旧模型继承来的口径必须重新裁决，
    // 判据是：哪条线上的八流派分布最接近"中等难度 + 可配平"。
    println!("\n{}", "═".repeat(126));
    println!("⓪a 标定线裁决（八流派站在「PV/需求 = 多少」这条线上）");
    println!("  判据：中位通关率越接近 45%、极差越小，这条线就越适合当配平基线。");
    println!("{}", "═".repeat(126));
    println!(
        "  {:<10} {:>10} {:>14} {:>10}",
        "标定线", "中位通关率", "通关率分布", "极差"
    );
    for t in [1.10f64, 1.05, 1.00, 0.97, 0.94] {
        let cs = solve_all(&raw, t, 12, 160);
        let mut v = Vec::new();
        for (i, lo) in los_solve.iter().enumerate() {
            let mut pp = raw;
            pp.calib = cs;
            let mut st = Stats::default();
            for k in 0..200u32 {
                let mut rng = Rng::new(0x0C0C ^ ((k as u64) << 17) ^ (i as u64 * 7919));
                st.add(&simulate(&pp, lo, &mut rng));
            }
            v.push(st.pct(st.cleared));
        }
        let mut sorted = v.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = (sorted[3] + sorted[4]) / 2.0;
        let lo_v = sorted.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi_v = sorted.iter().cloned().fold(0.0f64, f64::max);
        println!(
            "  {:<10.2} {:>9.1}% {:>8.1}–{:>5.1}% {:>7.0}pp",
            t,
            med,
            lo_v,
            hi_v,
            hi_v - lo_v
        );
    }

    println!(
        "\n  {:<12} {:>10} {:>10} {:>12} {:>12}",
        "流派", "原始比值", "标定系数", "标定后比值", "标定线"
    );
    let mut calib = [1.0f64; 8];
    for (i, lo) in los_solve.iter().enumerate() {
        let before = mean_ratio(&raw, i, 200, 0x0C0C);
        // 求解与复测必须用同一个样本量：120 与 200 的 pv_ratio 方差不同，
        // 换样本量会让"求解结果"和"打印出来的比值"对不上（实测差 0.08）。
        let c = solve_calib_to_ratio(&raw, i, CALIB_TARGET, 16, 200);
        calib[i] = c;
        let mut pp = raw;
        pp.calib[i] = c;
        let after = mean_ratio(&pp, i, 200, 0x0C0C);
        println!(
            "  {:<12} {:>10.2} {:>10.3} {:>12.2} {:>12.2}",
            lo.name, before, c, after, CALIB_TARGET
        );
    }
    println!("\n  // 粘贴进 Params::default()：");
    println!("  calib: {:?},", calib);

    let base = Params {
        calib,
        ..Params::default()
    };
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
            "  → {} / 卡在房 {}（第 {} 幕） / 全队均级 {:.0} / 主C {} / 锻器 T{} / 词条 {}/{} / 引擎发放 {} 级 / 溢出浪费 {} 级",
            if r.cleared { "通关" } else { "陨落" },
            r.reached_room,
            r.reached_act,
            r.final_lv_avg,
            r.final_lv_main,
            r.max_tier,
            r.tags_collected,
            r.tags_needed,
            r.granted,
            r.wasted
        );
    }

    // ① 基准
    print_suite(
        "② 八流派基准（标定到 1.10 线 · engine_scale = 1.00 未加难度总闸 · 三选一 / 1-2-1 / 重定向 ON）",
        &base,
    );

    // ② 分离结构强度与成型概率
    println!("\n{}", "═".repeat(126));
    println!("③ 成型难度 vs 结构强度（回答 docs/11 §6 的 A/B 抉择）");
    println!("{}", "═".repeat(126));
    println!(
        "  {:<12} {:>9} {:>9} {:>10} {:>12}  判定",
        "流派", "成型率", "成型房", "成型后胜率", "期望胜率"
    );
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
            if st.formed_win_rate() >= 50.0 {
                "成型即强"
            } else {
                ""
            }
        );
        rows.push((
            lo.name.to_string(),
            st.pct(st.formed),
            st.avg_formed_room(),
            st.formed_win_rate(),
        ));
    }
    {
        let f: Vec<f64> = rows.iter().map(|r| r.1).collect();
        let w: Vec<f64> = rows.iter().map(|r| r.3).collect();
        let fr: Vec<f64> = rows.iter().map(|r| r.2).collect();
        println!("\n  成型率 ↔ 成型后胜率        r = {:+.3}", pearson(&f, &w));
        println!(
            "  成型房（越晚越难）↔ 成型后胜率  r = {:+.3}",
            pearson(&fr, &w)
        );
        println!(
            "  → r ≥ 0：成型越难，成型后越强 → 方差是风险回报，选方案 A（接受方差 + 风险补偿）"
        );
        println!("  → r < 0：成型越难，成型后还更弱 → 方差是纯惩罚，选方案 B（拉平词条种类数）");
    }

    // ④ 阶跃检查：同一批局，两种判定同时给出逐波胜率
    println!("\n{}", "═".repeat(126));
    println!("④ 阶跃检查（血量维度是否解决了 docs/12 §6 的阶跃）");
    println!(
        "  做法：把队伍 PV 整体乘以 0.50 … 1.10，同一批种子各跑 {} 局，",
        PROBE_RUNS
    );
    println!("        同时统计「旧布尔判定 PV≥需求」与「新真实战斗」的逐波胜率，外加通关率。");
    println!("  判读：逐波胜率若连续上升，说明单场战斗已可插值；");
    println!("        但通关率（一局 15 房）才是玩家的体验单位——看 Δ 列有没有悬崖。");
    println!("{}", "═".repeat(126));
    println!(
        "  {:<10} {:>11} {:>11} {:>11} {:>10}",
        "PV 倍率", "逐波旧", "逐波新", "通关率", "Δ通关"
    );
    let mut prev_clear = 0.0f64;
    for k in 0..=12 {
        let scale = 0.50 + 0.05 * f64::from(k);
        let mut p = base;
        p.pv_probe = scale;
        let mut st = Stats::default();
        for i in 0..PROBE_RUNS {
            let mut rng = Rng::new(0x51E9 ^ ((i as u64) << 17) ^ (trace_idx as u64 * 7919));
            st.add(&simulate(&p, &los_all[trace_idx], &mut rng));
        }
        let clear = st.pct(st.cleared);
        println!(
            "  {:<10.2} {:>10.1}% {:>10.1}% {:>10.1}% {:>+9.1}",
            scale,
            st.old_win_rate(),
            st.new_win_rate(),
            clear,
            clear - prev_clear
        );
        prev_clear = clear;
    }

    // ⑤ 溢出重定向
    println!("\n{}", "═".repeat(126));
    println!("⑤ 主 C 溢出重定向（docs/09 提出的修法：满级后多余触发流向最低级队友）");
    println!("{}", "═".repeat(126));
    println!(
        "  {:<12} {:>12} {:>12} {:>12} {:>12}",
        "流派", "OFF 胜率", "ON 胜率", "OFF 主C", "ON 主C"
    );
    for (lo, st_off) in run_suite(
        &{
            let mut p = final_p;
            p.redirect_overflow = false;
            p
        },
        0xAA01,
    )
    .iter()
    {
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

    // ⑥ 霜蚀 Boss 上限（证红）
    println!("\n{}", "═".repeat(126));
    println!("⑥ 霜蚀层上限（证红：上限 5 是不是必要的，还是过度设计）");
    println!("{}", "═".repeat(126));
    println!(
        "  {:<14} {:>10} {:>10} {:>14}",
        "霜蚀上限", "霜蚀流胜率", "全队均级", "全流派最高胜率"
    );
    for cap in [3u8, 5, 8, 15] {
        let mut p = final_p;
        p.frost_cap = cap;
        let s = run_suite(&p, 0xBB02);
        let f = s.iter().find(|(l, _)| l.key == "frost_inversion").unwrap();
        let best = s
            .iter()
            .map(|(_, st)| st.pct(st.cleared))
            .fold(0.0f64, f64::max);
        println!(
            "  {:<14} {:>9.1}% {:>10.0} {:>13.1}%",
            format!("{} 层", cap),
            f.1.pct(f.1.cleared),
            f.1.lv_avg_sum / f.1.runs as f64,
            best
        );
    }

    // ⑦ 神威碾压倍率（证红）
    println!("\n{}", "═".repeat(126));
    println!("⑦ 神威碾压倍率（证红：999 级的 ×3 是不是「两个流派恒 100%」的根因）");
    println!(
        "  背景：② 表里 单核 / 归化 恒 100%，且对 engine_scale 完全不敏感（⑧ 段八档都是 100%）。"
    );
    println!("        两者主C/均 分别为 1.79 / 2.36，是唯一两支主 C 摸到 999 的——");
    println!(
        "        碾压门槛是「目标等级 < 自身 50%」，999 级主 C 对全场敌人都成立，伤害直接 ×3。"
    );
    println!("  做法：只改这一个数，其余参数（含标定系数）全部不动，看通关率与极差怎么动。");
    println!("{}", "═".repeat(126));
    println!(
        "  {:<10} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>9} {:>8}",
        "碾压倍率",
        "轮回",
        "单核",
        "养猪",
        "礼序",
        "英灵",
        "化身",
        "霜蚀",
        "归化",
        "中位数",
        "极差"
    );
    for cm in [1.0f32, 1.5, 2.0, 2.5, 3.0] {
        set_crush_mult(Some(cm));
        let s = run_suite(&final_p, 0xCC03);
        let v: Vec<f64> = s.iter().map(|(_, st)| st.pct(st.cleared)).collect();
        let mut sorted = v.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = (sorted[3] + sorted[4]) / 2.0;
        print!("  {:<10.1}", cm);
        for x in &v {
            print!("{:>7.1}%", x);
        }
        println!("{:>8.1}%{:>7.0}pp", med, sorted[7] - sorted[0]);
    }
    set_crush_mult(None);

    // ⑧ 引擎倍率标定
    println!("\n{}", "═".repeat(126));
    println!("⑧ 引擎倍率标定（改 engine_scale 一个数，八流派同比缩放，看是否能把中位数推到 45%）");
    println!("{}", "═".repeat(126));
    print!("  {:<10}", "倍率");
    for (lo, _) in run_suite(&base, 1).iter() {
        print!("{:>9}", lo.name.chars().take(4).collect::<String>());
    }
    println!("{:>9}{:>8}", "中位数", "极差");
    for sc in [
        0.70, 0.75, 0.78, 0.80, 0.82, 0.83, 0.84, 0.85, 0.88, 0.92, 1.00,
    ] {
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

    // ⑨ dev_w 敏感度
    println!("\n{}", "═".repeat(126));
    println!("⑨ 单核权重 dev_w 敏感度（eff = avg + dev_w × (max − avg)）——本模型最不可靠的假设");
    println!("{}", "═".repeat(126));
    println!(
        "  {:<10} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}",
        "dev_w", "轮回", "单核", "养猪", "礼序", "英灵", "化身", "霜蚀", "归化"
    );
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

    // ⑩ 定案：把全局总闸调到中位数 ≈45%
    print_suite(
        &format!(
            "⑩ 定案参数（engine_scale = {:.2}）—— 这才是可交付的配平基线",
            FINAL_SCALE
        ),
        &final_p,
    );

    // ⑪ 掉落节奏：与 tools/sim2 的「11 次掉落」对齐
    println!("\n{}", "═".repeat(126));
    println!("⑪ 掉落节奏对成型率的影响（tools/sim2 定案 11 次掉落，本模拟器默认 15 次）");
    println!("{}", "═".repeat(126));
    println!(
        "  {:<14} {:>8} {:>10} {:>10} {:>12}",
        "节奏(战斗/精英/杂)", "总掉落", "成型率均值", "成型房均值", "终局胜率均值"
    );
    for (b, e, n) in [(1u8, 2u8, 1u8), (1, 1, 1), (1, 2, 0), (1, 1, 0)] {
        let mut p = final_p;
        p.drops_battle = b;
        p.drops_elite = e;
        p.drops_noncombat = n;
        let total = 6 * b + 3 * e + 3 * n;
        let s10 = run_suite(&p, 0xFF06);
        let fr: f64 = s10.iter().map(|(_, st)| st.pct(st.formed)).sum::<f64>() / 8.0;
        let fm: f64 = s10
            .iter()
            .filter(|(_, st)| st.formed_count > 0)
            .map(|(_, st)| st.avg_formed_room())
            .sum::<f64>()
            / s10.iter().filter(|(_, st)| st.formed_count > 0).count() as f64;
        let wr: f64 = s10.iter().map(|(_, st)| st.pct(st.cleared)).sum::<f64>() / 8.0;
        println!(
            "  {:<14} {:>8} {:>9.1}% {:>10.1} {:>11.1}%",
            format!("{}-{}-{}", b, e, n),
            total,
            fr,
            fm,
            wr
        );
    }
    println!("  → 若 1-2-1（15 次）与 sim2 的 11 次差距 >10pp，两份报告必须统一口径才能对比。");

    println!("\n{}", "═".repeat(126));
    println!("判定标准由 docs/10 §9 与 docs/11 §6 共同定义。模型局限见 docs/12 §7。");
}

/// 装备对账：把 20 件 T1 逐件重算一遍，回答两个问题。
///
/// # 1. 声明与事实是否一致
/// `equipment.ron` 的 `pv_t1` 是一句声明。这里把 `mods` 加到目标原型上，
/// 用 `tog_core::power::combat_power` 反算 ΔPV，看它到底值多少。
/// **它是 `Config::check_equipment` 的第二实现**——两份实现同时挂掉的概率
/// 远低于一份实现悄悄漂移，这正是本仓库对 `tools/verify_config.py` 的一贯态度。
///
/// # 2. 同一件装备落到别的原型上还值多少
/// 这是 `pv_t1` 那句声明**没有说**的部分。绝对值加成天然"缺什么补什么"：
/// 谁那块底子越低，同样的 +N 越值钱。跨度量化了这件事有多严重——
/// 跨度大的那几件，正是 C 阶段（把强度搬到条件上）首先要处理的。
///
/// 用法：`cargo run --release -p tog-sim -- gear`
fn run_gear_scan() {
    use tog_config::combat::ProtoKeyCfg;
    use tog_core::gear::apply_standing;
    use tog_core::power::combat_power;

    let cfg = CONFIG.get().expect("配置已初始化");
    let battle = cfg.rules().expect("规则包可构造").battle;

    println!();
    println!("{}", "═".repeat(112));
    println!("装备对账 · 20 件 T1 · 口径 = sqrt(EHP×DPS)，同属性百分比走加法池");
    println!("  ΔPV 以「裸装该原型 = 100 PV」为基准；cargo run --release -p tog-sim -- gear");
    println!("{}", "═".repeat(112));
    println!(
        "{}  {}  {}  {}  {}  {}  {}  {}",
        pad_r("装备", 8),
        pad_r("原型", 6),
        pad_l("声明", 5),
        pad_l("实算", 7),
        pad_l("偏差", 7),
        pad_r("条件", 26),
        pad_l("同腿跨度", 9),
        pad_l("含跨腿", 7)
    );
    println!("{}", "─".repeat(112));

    let mut same_all: Vec<f64> = Vec::new();
    let mut cross_all: Vec<f64> = Vec::new();
    let mut sum_gap = 0.0f64;

    for g in &cfg.equipment.gear {
        let Some(proto) = cfg.combat.prototype(g.target_proto) else {
            continue;
        };
        let kind = proto.damage.to_kind();
        let pool = g.standing_pool(kind).expect("check_equipment 已验过可定价");
        let base = proto.to_stats();
        let p0 = combat_power(&base, kind, &battle).max(f32::EPSILON);

        let got = (combat_power(&apply_standing(base, &pool), kind, &battle) / p0 - 1.0) * 100.0;
        let want = f32::from(u16::try_from(g.pv_t1).unwrap_or(0));
        sum_gap += f64::from((got - want).abs());

        // 两个跨度口径：
        // 同腿 = 只比同伤害类型的原型。这是**可比**的那个——物理件给法师 0 收益
        //        是设计分工，不是缺陷，把它算进去跨度永远 60%+，指标就废了。
        // 含跨腿 = 六原型全算。留着是为了让"两条装备线互不通"这件事可见。
        let (mut slo, mut shi) = (f32::MAX, f32::MIN);
        let (mut alo, mut ahi) = (f32::MAX, f32::MIN);
        for key in ProtoKeyCfg::ALL {
            let Some(p) = cfg.combat.prototype(key) else {
                continue;
            };
            let b = p.to_stats();
            let k = p.damage.to_kind();
            let d = (combat_power(&apply_standing(b, &pool), k, &battle)
                / combat_power(&b, k, &battle).max(f32::EPSILON)
                - 1.0)
                * 100.0;
            alo = alo.min(d);
            ahi = ahi.max(d);
            if p.damage == proto.damage {
                slo = slo.min(d);
                shi = shi.max(d);
            }
        }
        let same = f64::from((shi - slo) / shi.max(1e-6)) * 100.0;
        let cross = f64::from((ahi - alo) / ahi.max(1e-6)) * 100.0;
        same_all.push(same);
        cross_all.push(cross);

        let cond = if g.cond.is_empty() {
            "—".to_string()
        } else {
            g.cond
                .iter()
                .map(|c| format!("{}→{}", c.when.describe(), c.burst.describe()))
                .collect::<Vec<_>>()
                .join(" / ")
        };

        println!(
            "{}  {}  {}  {}  {}  {}  {}  {}",
            pad_r(&g.name, 8),
            pad_r(g.target_proto.name(), 6),
            pad_l(&g.pv_t1.to_string(), 5),
            pad_l(&format!("{got:.1}"), 7),
            pad_l(&format!("{:+.1}", got - want), 7),
            pad_r(&cond, 26),
            pad_l(&format!("{same:.0}%"), 9),
            pad_l(&format!("{cross:.0}%"), 7)
        );
    }

    let n = same_all.len().max(1);
    same_all.sort_by(f64::total_cmp);
    cross_all.sort_by(f64::total_cmp);
    println!("{}", "─".repeat(112));
    println!(
        "  声明与实算平均偏差 {:.2} pp（容差 ±15%）· {} 件",
        sum_gap / n as f64,
        n
    );
    println!(
        "  同腿跨度   中位 {:>3.0}%   最大 {:>3.0}%",
        same_all[n / 2],
        same_all[n - 1]
    );
    println!(
        "  含跨腿     中位 {:>3.0}%   最大 {:>3.0}%",
        cross_all[n / 2],
        cross_all[n - 1]
    );
    println!();
    println!("  「同腿」是唯一可比的口径，「含跨腿」不是缺陷是分工：");
    println!("  · 物理件落到法师身上收益 0，因为法师的 atk 是 0、伤害走 mag。");
    println!("    这是两条装备线互不通的**设计意图**，把它计入跨度，指标永远 ≥60%。");
    println!("  · B 阶段（绝对值白值）同腿跨度中位 34%；C 阶段（百分比）实测 0–2%。");
    println!("  · 差别的来源只有一个：绝对值「缺什么补什么」，百分比不会。");
    println!();
    println!("  20 件的条件分布（这才是 C 阶段真正的产出，跨度只是及格线）：");
    let mut kinds: std::collections::BTreeMap<&str, u32> = std::collections::BTreeMap::new();
    for g in &cfg.equipment.gear {
        for c in &g.cond {
            let k = match c.when {
                tog_config::equipment::TriggerCfg::EveryNthHit(_) => "每N击",
                tog_config::equipment::TriggerCfg::EveryNthHurt(_) => "每N受击",
                tog_config::equipment::TriggerCfg::OnKill => "击杀",
                tog_config::equipment::TriggerCfg::OnHpBelow(_) => "残血",
            };
            *kinds.entry(k).or_default() += 1;
        }
    }
    let total: u32 = kinds.values().sum();
    let has_cond = cfg
        .equipment
        .gear
        .iter()
        .filter(|g| !g.cond.is_empty())
        .count();
    let has_draw = cfg
        .equipment
        .gear
        .iter()
        .filter(|g| !g.drawback.is_empty())
        .count();
    println!(
        "    {has_cond} 件带条件（共 {total} 条）· {has_draw} 件带代价 · 分布 {:?}",
        kinds
    );
    println!();
    println!("  下一道门槛不是跨度，是「20 件在一个阵容里是否各有其用」。");
    println!("  跨度证明它们不强弱失衡；条件种类证明它们不同质——但两者都不等于好玩。");
    println!(
        "  那要靠穷举三件组合（20 选 3 = 1140 种）看最优解的集中度，见 docs/18 §6.0b 的 C 行。"
    );
    println!("{}", "═".repeat(112));
}

/// 条件定价实验：同一件条件装备落在六个原型上，各值多少。
///
/// # 为什么必须跑真战斗
/// 白值可以用 `combat_power` 解析算出 ΔPV，因为它是一组静态属性。
/// 条件的价值取决于**一局里触发几次**，而这是战斗进程的函数——
/// 解析公式给不出"坦克比刺客多撑几秒"，只有真打一场才知道。
///
/// # 度量
/// 不比胜负（二值太粗，且六原型对同一批敌人的胜率本来就不同），
/// 比**战果差**：装备相对裸装，让玩家多打了多少伤害、少挨了多少伤害。
/// 这两个量连续、可加，能直接换算成"这件装备对这个原型值多少"。
///
/// # 场景
/// 1 个原型 vs 2 个 0.55 PV 的战士。同强会打成超时、战果对装备不敏感；
/// 略弱保证玩家一定赢，但会掉血——掉血量正是装备差异的载体。
fn run_gear_proc() {
    use tog_config::combat::ProtoKeyCfg;
    use tog_core::combat::{BattleEvent, DamageKind};
    use tog_core::gear::{Burst, GearStat, GearTrigger, Standing, Trigger, apply_standing};

    /// 一件待测装备。
    struct Probe {
        name: &'static str,
        standing: Vec<Standing>,
        triggers: Vec<GearTrigger>,
    }

    let cfg = CONFIG.get().expect("配置已初始化");
    let battle = rules().battle;

    let probes = [
        Probe {
            name: "裸装",
            standing: vec![],
            triggers: vec![],
        },
        // 计数族：每 4 次出手一次 ×1.5，等价 +12.5% 持续输出
        Probe {
            name: "每4击×1.5",
            standing: vec![],
            triggers: vec![GearTrigger::new(
                Trigger::EveryNthHit(4),
                Burst::HitMult(1.5),
            )],
        },
        // 计数族（受击侧）：每 4 次受击免一次，等价 -25% 承伤
        Probe {
            name: "每4受免伤",
            standing: vec![],
            triggers: vec![GearTrigger::new(Trigger::EveryNthHurt(4), Burst::Dodge)],
        },
        // 状态族：跌破 40% 血回 30%。只有"跌破时还活着"才触发
        Probe {
            name: "残血回30%",
            standing: vec![],
            triggers: vec![GearTrigger::new(
                Trigger::OnHpBelow(40),
                Burst::HealSelf(0.30),
            )],
        },
        // 对照：纯百分比白值（应当跨度≈0）
        Probe {
            name: "白值+30%",
            standing: vec![Standing::new(GearStat::Hp, 0.30)],
            triggers: vec![],
        },
    ];

    /// 一场的原始战果。
    #[derive(Clone, Copy)]
    struct Outcome {
        dealt: f32,
        taken: f32,
        fired: u32,
    }

    let fight = |key: ProtoKeyCfg, probe: &Probe, bag_atk: f32| -> Outcome {
        let Some(proto) = cfg.combat.prototype(key) else {
            return Outcome {
                dealt: 0.0,
                taken: 0.0,
                fired: 0,
            };
        };
        let kind = proto.damage.to_kind();
        let mut stats = apply_standing(proto.to_stats(), &probe.standing);
        stats.max_hp = stats.max_hp.max(1.0);

        let mut units = vec![{
            let (row, col) = PLAYER_POS[0];
            Unit::new(1, Side::Player, 100, stats, BoardPos::new(row, col))
                .with_damage_kind(kind)
                .with_gear(probe.triggers.clone())
        }];

        // 敌人是**沙包**，不是对手：4 倍血、3 折攻击。
        //
        // 第一版用「0.55 PV 的战士」，结果两个回合就被清空——`Δ造成` 六原型全为
        // 0.0pp，量具什么都量不到。这不是数值没调好，是**场景没有区分度**：
        // 敌人一旦死光，多打 30% 伤害就无从体现。沙包把战斗钉在 45 秒，
        // 让"打得更快"和"扛得更久"都有地方说话。
        let Some(war) = cfg.combat.prototype(ProtoKeyCfg::Warrior) else {
            unreachable!("战士原型必然存在")
        };
        let mut bag = war.to_stats();
        bag.atk *= bag_atk;
        bag.max_hp *= 4.0;
        for j in 0..2u32 {
            let (row, col) = enemy_pos(j as usize);
            units.push(
                Unit::new(j + 100, Side::Enemy, 100, bag, BoardPos::new(row, col))
                    .with_damage_kind(DamageKind::Physical),
            );
        }

        // 量具要知道"打了多少"，所以这一路必须开战报。
        // 用血量差反推会把"敌人打空了"和"打了一半"混成同一个数。
        let mut r = battle;
        r.capture_log = true;

        let mut b = Battle::new(units, r);
        let max_steps = (r.timeout_secs / SIM_DT) as u32 + 4;
        while b.result.is_none() && b.tick < max_steps {
            b.step(SIM_DT);
        }

        let mut dealt = 0.0f32;
        let mut taken = 0.0f32;
        for e in &b.log {
            if let BattleEvent::Attack {
                attacker,
                target,
                damage,
                ..
            } = e
            {
                if *attacker == 1 {
                    dealt += damage;
                }
                if *target == 1 {
                    taken += damage;
                }
            }
        }
        Outcome {
            dealt,
            taken,
            fired: b.units.iter().map(|u| u.gear.total_fired()).sum(),
        }
    };

    // 两个场景，因为一个场景测不全。
    //
    // 沙包局（敌人 15% 攻击）：没人会死，所以「打得更快」有区分度、
    // 「扛得更久」一律为零——生存类装备在安全局里本来就该是白板。
    // 杀手局（敌人 60% 攻击）：部分原型会死，这才测得出保命类装备的价值。
    // 只报一个场景的数字，就等于用「安全局」去给「保命装」定价。
    let scenarios = [
        ("沙包局（15% 攻击·打不满 45 秒）", 0.15f32),
        ("杀手局（60% 攻击·会死人）", 0.60),
    ];

    let keys = ProtoKeyCfg::ALL;
    for (sname, bag_atk) in scenarios {
        println!();
        println!("{}", "═".repeat(96));
        println!("条件定价 · 六原型 × 同一件装备 · 场景 = {sname}");
        println!("  战果口径：45 秒内累计造成伤害 / 累计承受伤害（真实战斗，零随机）");
        println!("{}", "═".repeat(96));
        for probe in &probes {
            let mut rows = Vec::new();
            for key in keys {
                let base = fight(key, &probes[0], bag_atk);
                let now = if std::ptr::eq(probe, &probes[0]) {
                    base
                } else {
                    fight(key, probe, bag_atk)
                };
                rows.push((key, now, base));
            }

            println!();
            println!("【{}】", probe.name);
            if probe.name == "裸装" {
                println!(
                    "  {}{}{}",
                    pad_r("原型", 6),
                    pad_l("造成伤害", 10),
                    pad_l("承受伤害", 10)
                );
                for (key, now, _) in &rows {
                    println!(
                        "  {}{}{}",
                        pad_r(key.name(), 6),
                        pad_l(&format!("{:.0}", now.dealt), 10),
                        pad_l(&format!("{:.0}", now.taken), 10)
                    );
                }
                println!("  （绝对伤害值，45 秒内的累计）");
                continue;
            }

            println!(
                "  {}{}{}{}",
                pad_r("原型", 6),
                pad_l("Δ造成", 9),
                pad_l("Δ承受", 9),
                pad_l("触发", 6)
            );
            let mut vals = Vec::new();
            for (key, now, base) in &rows {
                // 相对裸装的提升率：绝对值跨原型不可比（战士 atk 105、坦克 68，
                // 同样的 +10% 打出完全不同的数字），比值才可比。
                let dd = (now.dealt / base.dealt.max(1e-6) - 1.0) * 100.0;
                let dt = (now.taken / base.taken.max(1e-6) - 1.0) * 100.0;
                // 战力增量：打出更多、挨得更少，都算正收益。两个百分比各占一半权重，
                // 与 PV 的 sqrt(EHP×DPS) 几何平均同源。
                let score = dd * 0.5 - dt * 0.5;
                vals.push(score);
                println!(
                    "  {}{}{}{}",
                    pad_r(key.name(), 6),
                    pad_l(&format!("{dd:+.1}pp"), 9),
                    pad_l(&format!("{dt:+.1}pp"), 9),
                    pad_l(&format!("{}", now.fired), 6)
                );
            }
            let lo = vals.iter().copied().fold(f32::MAX, f32::min);
            let hi = vals.iter().copied().fold(f32::MIN, f32::max);
            println!("  → 价值 {lo:+.1} ~ {hi:+.1}，跨原型极差 {:.1}pp", hi - lo);
        }
    }

    println!();
    println!("{}", "─".repeat(96));
    println!("  读法：");
    println!("  · 计数族的极差应显著小于状态族——它数的是「第几次」，与攻速、血量厚度无关");
    println!("  · 状态族的极差是它的真实代价：同一件装备在坦克和刺客身上覆盖的时段不同");
    println!("  · 纯百分比白值（白值+30%）的极差应最小，这是 B 阶段跨原型跨度的解药");
    println!("{}", "═".repeat(96));
}

/// 20 选 3 穷举：`docs/18 §6.0b` C 行的验收量具。
///
/// # 这条验收线原来是什么、为什么不能用
/// B 阶段把验收写成"跨度 ≤40%"，C 阶段发现那个口径是错的（见 `docs/18 §6.5` 第 2 条），
/// 改成"穷举 20 选 3，最优解集中度 < 50%"。
///
/// 但"集中度"这三个字落到代码上是什么，之前没人定义过。定义它的时候会遇到一个
/// 反直觉的陷阱：**如果 20 件强度完全一样，所有组合的得分也会完全一样，
/// 那时"前 3 名占总优势的比例"会退化成浮点噪声，看起来极低——一个坏指标会
/// 长得像好消息。** 所以这里必须同时报"区分度"（最优与最差的差）：
/// 没有区分度的"分散"不是多解，是没得选。
///
/// # 场景
/// - 阵容：六原型各一尊，同一 PV。**必须是六原型**：20 件装备分属六条腿，
///   只用三系默认阵容（`Roster::from_config` 只有 Support/Tank/Mage）的话，
///   7 件物理件找不到落点，量出来的"集中度"里有一半是"阵容没这个人"。
/// - 落位：每件装备穿给 `target_proto` 对应的那尊神。这不是"玩家最优分配"，
///   是**卡面写谁就穿给谁**——玩家的自然行为。测的是"按卡面穿，20 件是否各有其用"。
/// - 敌人：三个战士，系数自动标定到"裸装 ≈ −30 分"。
///   标定不能手调：换一次配置就得重调，量具就不可复现了。
///
/// # 得分
/// `玩家剩余血% − 敌方剩余血%`，范围 −100..+100。
/// 不用胜负（二值太粗，绝大多数组合都赢），也不只看自己剩多少
/// （"打得更快"和"扛得更久"都是装备的功劳，只看自己会漏掉输出件）。
fn run_gear_pick() {
    use tog_config::combat::ProtoKeyCfg;
    use tog_core::combat::{DamageKind, Stats};
    use tog_core::gear::{Standing, apply_standing};

    /// 每尊神的 PV。与 `docs/04 §4.4` 的「Lv 300」一档对齐。
    const PV: f32 = 320.0;
    /// 等级。只影响碾压判定，六尊同等级，不构成差异。
    const LEVEL: u16 = 300;
    /// 裸装的标定目标：输得比较明显但没全灭，装备才有发挥空间。
    const BARE_TARGET: f32 = -30.0;

    let cfg = CONFIG.get().expect("配置已初始化");
    let battle = rules().battle;
    let gear = &cfg.equipment.gear;
    let keys = ProtoKeyCfg::ALL;

    // 装备的等效加成，按**装备自己的腿**定价——与 `tog-game::gear` 同一条口径。
    // 若按穿戴者的腿定价，物理件给法师会把"每 4 击 ×2.25"折成法强，
    // 于是破军成了法师毕业装（见 `crates/tog-game/src/gear.rs` 文档第二条）。
    let pools: Vec<Vec<Standing>> = gear
        .iter()
        .map(|g| {
            let kind = cfg
                .combat
                .prototype(g.target_proto)
                .expect("原型存在")
                .damage
                .to_kind();
            g.standing_pool(kind).expect("check_equipment 已验过可定价")
        })
        .collect();

    let bases: Vec<(Stats, DamageKind)> = keys
        .iter()
        .map(|&k| {
            // `prototype_model` 而不是 `prototype`：前者是规则侧的模型，
            // 能把 PV 换成属性向量（同一 PV、不同形状），后者只是配置原文。
            let p = cfg.combat.prototype_model(k).expect("原型存在");
            (p.stats(PV), p.kind())
        })
        .collect();

    let slot_of = |p: ProtoKeyCfg| keys.iter().position(|&k| k == p);

    // 一场战斗的得分。`combo` 是装备下标，`k` 是敌人系数。
    let fight = |combo: &[usize], k: f32, n_foe: usize, foe: ProtoKeyCfg| -> f32 {
        let mut per_god: Vec<Vec<Standing>> = vec![Vec::new(); keys.len()];
        for &g in combo {
            if let Some(i) = slot_of(gear[g].target_proto) {
                per_god[i].extend_from_slice(&pools[g]);
            }
        }

        let mut units = Vec::with_capacity(keys.len() + n_foe);
        for (i, (base, kind)) in bases.iter().enumerate() {
            let stats = apply_standing(*base, &per_god[i]);
            let (row, col) = PLAYER_POS[i.min(PLAYER_POS.len() - 1)];
            units.push(
                Unit::new(
                    u32::try_from(i).unwrap_or(0) + 1,
                    Side::Player,
                    LEVEL,
                    stats,
                    BoardPos::new(row, col),
                )
                .with_damage_kind(*kind),
            );
        }
        // 敌人 PV 与玩家同级再乘系数 k。**乘在 PV 上**而不是事后改 atk/hp：
        // `stats(pv)` 里攻击和生命是同一个 PV 的两条腿，单独放大 atk 会破坏
        // 原型的形状，量出来的就不是"更强的战士"。
        let model = cfg.combat.prototype_model(foe).expect("敌方原型存在");
        let st = model.stats(PV * k);
        for j in 0..n_foe {
            let (row, col) = enemy_pos(j);
            units.push(
                Unit::new(
                    u32::try_from(j).unwrap_or(0) + 100,
                    Side::Enemy,
                    LEVEL,
                    st,
                    BoardPos::new(row, col),
                )
                .with_damage_kind(model.kind()),
            );
        }

        let mut b = Battle::new(units, battle);
        b.run_to_end();
        b.hp_ratio(Side::Player) * 100.0 - b.hp_ratio(Side::Enemy) * 100.0
    };

    // 三个场景，不是一个。
    //
    // `run_gear_proc` 已经交过一次学费：沙包局里"扛得更久"一律为零，
    // 拿它给保命装定价只量到零。这里是同一个病的另一个形状——
    // 六打三的时候每个人挨的伤害被摊薄，生存件的收益天然被稀释，
    // 只报这一个场景就等于宣布"10 件生存装都是废件"。
    //
    // 三个场景的分工：
    //   三战士 —— 真实游戏的阵容（六打三），快节奏，输出为王
    //   六战士 —— 压迫局，每个人都在挨打，生存才有位置
    //   三法师 —— 打 res 而不是 def，考验抗性腿与法系防御件
    //   三坦克 —— **打不完**：血厚、出手慢，45 秒到点判血量比。
    //             这一场景存在的理由只有一个：它是 EHP 真正成为胜负开关的地方。
    //             如果生存件在这里都翻不了正，那"加血没人要"就不是场景偏置，是定论。
    let scenarios: [(&str, usize, ProtoKeyCfg); 4] = [
        ("三战士（六打三·真实阵容）", 3, ProtoKeyCfg::Warrior),
        ("六战士（压迫局·人人挨打）", 6, ProtoKeyCfg::Warrior),
        ("三法师（法术腿·打 res）", 3, ProtoKeyCfg::Mage),
        ("三坦克（打不完·判血量比）", 3, ProtoKeyCfg::Tank),
    ];

    let n = gear.len();
    println!();
    println!("{}", "═".repeat(108));
    println!(
        "装备选择 · 20 选 3 穷举（{} 种组合）· 六原型阵容各一尊，PV {PV:.0}",
        n * (n - 1) * (n - 2) / 6
    );
    println!("  得分 = 玩家剩余血% − 敌方剩余血%（−100 全灭，+100 全歼）");
    println!("  落位 = 按卡面的 `target_proto` 穿给对应原型（玩家的自然行为，不是最优分配）");
    println!("{}", "═".repeat(108));

    for (sname, n_foe, foe) in scenarios {
        // 标定敌人系数：每个场景各自标，因为敌人数量与原型都不同。
        // 标定不能手调——换一次配置就得重调，量具就不可复现了。
        let mut k_best = 1.0f32;
        let mut gap_best = f32::MAX;
        let mut k = 0.4f32;
        while k <= 8.0 {
            let d = (fight(&[], k, n_foe, foe) - BARE_TARGET).abs();
            if d < gap_best {
                gap_best = d;
                k_best = k;
            }
            k += 0.05;
        }
        let bare = fight(&[], k_best, n_foe, foe);

        let mut rows: Vec<(f32, [usize; 3])> = Vec::new();
        for a in 0..n {
            for b in (a + 1)..n {
                for c in (b + 1)..n {
                    rows.push((fight(&[a, b, c], k_best, n_foe, foe), [a, b, c]));
                }
            }
        }
        rows.sort_by(|x, y| y.0.total_cmp(&x.0));

        let best = rows[0].0;
        let worst = rows[rows.len() - 1].0;
        let median = rows[rows.len() / 2].0;

        println!();
        println!("【{sname}】敌人系数 k = {k_best:.2}（裸装 {bare:+.1}）");
        println!(
            "  最优 {:+.1} · 中位 {:+.1} · 最差 {:+.1} · 区分度 {:.1}pp",
            best,
            median,
            worst,
            best - worst
        );

        // ── 单件边际贡献 ──
        // 这是"这件有用吗"最稳的一个数：含它的 171 种组合平均分，减去不含它的 969 种。
        // 直接看"哪件出现次数多"会被组合之间的相关性骗到（三件往往在同一批里）。
        let mut marg: Vec<(usize, f32)> = Vec::new();
        for j in 0..n {
            let (mut in_sum, mut in_n) = (0.0f64, 0u32);
            let (mut out_sum, mut out_n) = (0.0f64, 0u32);
            for (s, combo) in &rows {
                if combo.contains(&j) {
                    in_sum += f64::from(*s);
                    in_n += 1;
                } else {
                    out_sum += f64::from(*s);
                    out_n += 1;
                }
            }
            let m = in_sum / f64::from(in_n.max(1)) - out_sum / f64::from(out_n.max(1));
            marg.push((j, m as f32));
        }
        let mut ranked = marg;
        ranked.sort_by(|x, y| y.1.total_cmp(&x.1));
        let top: Vec<String> = ranked
            .iter()
            .take(3)
            .map(|(j, m)| format!("{}({m:+.1})", gear[*j].name))
            .collect();
        let bot: Vec<String> = ranked
            .iter()
            .rev()
            .take(3)
            .map(|(j, m)| format!("{}({m:+.1})", gear[*j].name))
            .collect();
        let spread = ranked[0].1 - ranked[ranked.len() - 1].1;
        println!("  边际最强 {}", top.join("  "));
        println!("  边际最弱 {}", bot.join("  "));
        println!("  边际极差 {spread:.1}pp");

        // ── A 档：得分在最优 3pp 之内的组合 ──
        // 3pp 血线大约是"一格血"的量级：小于它的差别玩家感知不到，
        // 大于它的才是真差距。所以"能不能进 A 档"比"排第几名"更接近体感。
        let band = 3.0f32;
        let a: Vec<&[usize; 3]> = rows
            .iter()
            .filter(|(s, _)| best - s <= band)
            .map(|(_, c)| c)
            .collect();
        let mut use_count = vec![0u32; n];
        for combo in &a {
            for &j in combo.iter() {
                use_count[j] += 1;
            }
        }
        let rate: Vec<f32> = (0..n)
            .map(|j| (f64::from(use_count[j]) / (a.len().max(1) as f64) * 100.0) as f32)
            .collect();
        let must = rate.iter().filter(|&&r| r >= 80.0).count();
        let useful = rate.iter().filter(|&&r| r >= 20.0).count();
        let dead: Vec<&str> = (0..n)
            .filter(|&j| rate[j] < 5.0)
            .map(|j| gear[j].name.as_str())
            .collect();
        println!(
            "  A 档 {} 种（最优 {band:.0}pp 内）· 必穿 {must} 件 · 有用 {useful}/20 件",
            a.len()
        );
        println!(
            "  废件 {} 件：{}",
            dead.len(),
            if dead.is_empty() {
                "—".to_string()
            } else {
                dead.join(" ")
            }
        );

        let names = |c: &[usize; 3]| -> String {
            c.iter()
                .map(|&j| gear[j].name.as_str())
                .collect::<Vec<_>>()
                .join(" + ")
        };
        println!("  前三  {}", names(&rows[0].1));
        if rows.len() > 1 {
            println!("        {}", names(&rows[1].1));
        }
        println!("  最差  {}", names(&rows[rows.len() - 1].1));

        // ── 集中度（保留，但明确它单独不能当验收线）──
        let adv: Vec<f32> = rows.iter().map(|(s, _)| (s - bare).max(0.0)).collect();
        let total: f32 = adv.iter().sum();
        let head3 = if total <= 0.0 {
            0.0
        } else {
            adv.iter().take(3).sum::<f32>() / total * 100.0
        };
        println!("  前 3 名占正优势 {head3:.1}%（1140 种里前 3 只占 0.26%，天然就低）");
    }

    println!();
    println!("{}", "─".repeat(108));
    println!("  读法：");
    println!("  · 「集中度」不能单独当验收线：1140 种组合里前 3 名只占 0.26%，这个数天生就低。");
    println!("    它低只说明「优势分散」，不说明「20 件各有其用」——必须与区分度、废件数一起读。");
    println!("  · 「区分度」小 = 选什么都一样，那是没得选，不是多解。");
    println!("  · 「废件」比「必穿件」更值得看：一件装备在三个场景里都进不了 A 档，");
    println!("    它连陪跑都不是，而卡面上它写着 50 PV。");
    println!("  · 三个场景要横向看：只在某一个场景里为负的件，是场景偏置；");
    println!("    三个场景都为负，才是真的没人要。");
    println!("{}", "═".repeat(108));
}

/// 单局推进量具：幕一到底"能不能玩"。
///
/// # 它回答的问题
/// 上一轮把装备接进游戏层之后，`docs/18 §6.6` 留下一条结论：**"20 件各有其用"是假的**。
/// 那次的教训是不是"数值写错了"，而是"量的是单场、不是一局"。单场里
/// 谁能在一波之内把对方打光，谁就是最强；一局里还要回答另一个问题——
/// **你的成长追不追得上敌人的曲线**。
///
/// 所以这个量具不量"哪件装备好"，它量一条线：
/// 起手 Lv47（2,000 香火）打到幕一 BOSS，中间的等级、香火、双方战力、
/// 每一波的血线。曲线在哪一波开始恶化，就是配平真正要动的地方。
///
/// # 为什么要扫难度系数 k
/// 跑一次 k=1.0 只能得到一个点。而"这一局太难/太简单"是**相对**判断：
/// 玩家血线 80% 通关，说明 k=1.0 太松，但松多少要扫出来。
/// k 是敌人 PV 的乘数，扫 0.8–2.0 就能看到"从哪一档开始崩"，
/// 那个拐点才是应该瞄准的难度。
///
/// # 已知近似
/// 阵容取 `shop.ron` 的起手牌（同名折叠），但不含局内抽卡、
/// 不含人口扩张、不含装备。所以它量出来的是**下界**：真实玩家只会更强。
/// 结论只能用来判断"会不会太简单"，不能用来判断"会不会打不过"。
/// 量具里的一尊上场单位：参战所需的最小身份。
///
/// 比 `GodEntry` 少得多（没有 id / 阵位 / 合成进度），但**该有的一样不少**：
/// 行决定羁绊，战技决定节奏。少一样，量具就答不了"那条补丁动了多少"。
struct Starter {
    /// 行 id（羁绊判定的输入）。
    pantheon: String,
    /// 神名（只用于打印与断言）。
    name: String,
    /// 原型。
    proto: tog_config::combat::ProtoKeyCfg,
    /// 战技。
    art: tog_core::Art,
    /// 商店阶位：个人等级底子（阶位 × `pools.rank_levels`）。
    ///
    /// 与游戏层的 `GodEntry::rank` 同源。少了它，量具只按香火加成算 PV，
    /// 而实机每一尊都带阶位底子——"量的和玩的是两个游戏"。
    rank: u8,
    /// 功能定位（主将/坦克/法师/辅助/召唤）。
    ///
    /// 2026-12-07 起进战斗：它改选靶（主将收割、法师打最密列），
    /// 量具不带上它，量的就是"没有定位的战斗"。
    func: tog_config::factions::FuncCfg,
    /// 伤害腿覆盖（`None` = 用原型的腿）。真伤只在那四个人身上。
    damage: Option<tog_config::combat::DamageKindCfg>,
    /// 词条候选（本命 → 相生）。第二槽在 Lv100 生效，由单位构造时按等级取。
    tags: Vec<String>,
}

/// 一尊神可能带的词条 id：本命 + 相生（与 `run::god_tags` 同一口径）。
///
/// 返回**候选**而不是结果：第二槽要 Lv100 才生效，而等级是逐波变的。
/// 在这里先算死，会让"第 25 波升到 100 级"这件事在词条上永远不生效。
fn tag_ids_of(cfg: &Config, pantheon_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(p) = cfg.factions.pantheons.iter().find(|p| p.id == pantheon_id) else {
        return out;
    };
    let Some(primary) = cfg.factions.native_tag(p) else {
        return out;
    };
    out.push(primary.id.clone());
    if let Some(next) = cfg.factions.generates(pantheon_id)
        && let Some(partner) = cfg.factions.pantheons.iter().find(|p| p.id == next)
        && let Some(second) = cfg.factions.native_tag(partner)
        && second.id != primary.id
    {
        out.push(second.id.clone());
    }
    out
}

/// 按等级把候选词条折成槽位（槽数上限来自 `grades.ron`）。
fn slots_of(cfg: &Config, rules: &Rules, ids: &[String], level: u16) -> Vec<tog_core::TagSlot> {
    let slots = usize::from(rules.grades.tag_slots(level));
    let mut out = Vec::new();
    for id in ids.iter().take(slots) {
        let Some(tag) = tog_config::factions::tag_of(id) else {
            continue;
        };
        let Some(tcfg) = cfg.factions.tag(id) else {
            continue;
        };
        if let Some(slot) = rules.synergy.slot(tag, tcfg.max_stack) {
            out.push(slot);
        }
    }
    out
}

fn run_run() {
    use tog_config::combat::ProtoKeyCfg;
    use tog_core::gear::{Standing, apply_standing};
    use tog_core::run::{Outcome, Run};

    let cfg = CONFIG.get().expect("配置已初始化");
    let rules = rules();
    // 装配哪一段：默认幕一（Demo 的范围），`run full` 装三幕。
    //
    // 为什么需要 `full`：**"为什么只做幕一"这句话必须能被量出来**，
    // 否则它就只是一句工期解释。装出完整 15 房跑一遍，止步在第几房
    // 就是这条判断的证据——而不是靠一次手算。
    let full = std::env::args()
        .nth(2)
        .is_some_and(|a| a == "full" || a == "15");
    let plan = if full {
        cfg.full_run()
            .expect("三幕应当能装配（见 config/rooms.ron）")
    } else {
        cfg.run_plan(1)
            .expect("幕一应当能装配（见 config/rooms.ron）")
    };
    let scope = if full {
        format!("整局 {} 房 {} 波", plan.rooms().len(), plan.len())
    } else {
        format!("幕一（{} 房 {} 波）", plan.rooms().len(), plan.len())
    };

    // 起手阵容：直接照 `config/shop.ron` 的 `start_deck` 摊开。
    //
    // 量具另编一套阵容，量出来的就不是那个游戏了——所以这里不写死名字，
    // 而是**从配置反查**：`start_deck` 说什么就上什么。
    //
    // 2026-12-02：阵容从 `(名字, 原型)` 扩成 [`Starter`]，多带**阵营**与**战技**。
    // 行是羁绊判定的输入，战技是"30 尊神只有 6 种打法"那个补丁的输入——
    // 量具不认识这两样，就没法回答"这两条补丁到底动了多少"。
    //
    // # S1（水浒108 骨架）之后这里换过口径
    //
    // 旧起手是"三系 Core 各一尊"（儒/释/道），S1 之后是**同一行三张**
    // （金 Core ×2 + 金 Support ×1），同名的两张合成一尊，场上只剩 2 尊。
    //
    // # U9 之后又换了一次：三张 → 四张
    //
    // 四张是：金 Core ×2 + 金 Support（2 阶，朱仝）+ 金 Tactic（1 阶战士，石秀）。
    // 合成折掉一张，**场上 3 尊不同名**——羁绊一档（3 尊）在开局那一回合就成立。
    // 这不是量具自己放的福利，是 `shop.ron` 的真实起手：
    // 量具若不跟着改，它量的就是一个玩家不存在的开局（少一尊、少 6%）。
    //
    // 所以本文件的历史基线（2 尊）与新基线（3 尊）**不能直接比血线**：
    // 少一个人不是"少一份战力"，是"同样的战力摊得更薄"。
    // 想和旧数对照，用 `SIM_SHAPE=Metal:Core,Metal:Support` 凑回 2 尊。
    //
    // 量具**不模拟合成**（合成是玩家在手里的操作，属于界面行为），
    // 于是这里按"同名只取一次"折叠——这正是玩家第一场真实会看到的阵容。
    let mut starters: Vec<Starter> = {
        let mut out: Vec<Starter> = Vec::new();
        for item in &cfg.shop.start_deck {
            let p = cfg
                .factions
                .pantheons
                .iter()
                .find(|p| p.id == item.pantheon)
                .unwrap_or_else(|| panic!("start_deck 指向了不存在的行 {}", item.pantheon));
            // 与 `check_shop` / `fill_start_deck` 共用同一个定位函数。
            // 各写一遍 filter 的后果是"量具量的那一尊"与"玩家拿到的那一尊"不同，
            // 而两边的数字都自洽——查起来要翻三个文件。
            let hits = item.candidates(p);
            let [g] = hits.as_slice() else {
                panic!(
                    "start_deck 定位不是恰好一尊：{} 匹配到 {} 尊",
                    item.locator(),
                    hits.len()
                );
            };
            // 同名折叠：同一个神上两次阵就是同一尊（游戏里走合成）。
            if out.iter().any(|s| s.name == g.name) {
                continue;
            }
            out.push(Starter {
                pantheon: p.id.clone(),
                name: g.name.clone(),
                proto: g.proto,
                art: g.art.to_art(),
                rank: g.rank,
                func: g.func,
                damage: g.damage,
                tags: tag_ids_of(cfg, &p.id),
            });
        }
        out
    };
    // 2026-12-03：开局不再发英雄牌（`shop.ron` 的 `start_deck` 清空、改成 `start_gear: 3`），
    // 英雄得在货架上用体力买。所以"起手阵容"这件事**配置已经回答不了了**——
    // 它取决于玩家先买哪两张，而那是一个决定，不是一个参数。
    //
    // 量具不替玩家做决定：这条断言只守住旧夹具（`start_deck` 非空时仍是"四张折三尊"），
    // 新开局下必须由调用者显式给阵容。宁可在这里响亮地停下，也不要用一套
    // 自编的参考阵容量出一条没人会走到的血线——那正是"量的和玩的是两个游戏"。
    if !cfg.shop.start_deck.is_empty() {
        assert_eq!(starters.len(), 3, "起手四张应折成三尊（同名合成）");
    }
    // `SIM_UNITS=n`：量「只带 n 尊上场」的后果。
    // 起手空盘时玩家可能只布了 2 尊就开战，而团队 PV 是固定的——
    // 少一个人不是"少一份战力"，是"同样的战力摊得更薄"，必须量出来。
    //
    // 【2026-12-02 更正：这个开关量的是"换阵容"，不是"换人数"】
    // 它是**截断**起手阵容。S1 之前的起手是三系 Core，分别是辅助 / 坦克 / 法师
    // （儒·孔子 / 释·地藏 / 道·老子——这三个名字在 S1 名册里已不存在）。
    // 截到 2 尊时同时发生了两件事：人数 3→2，以及构成（辅+坦+法）→（辅+坦）。
    // 三个原型的"每 100 PV 换多少血"不同（辅助 934 / 坦克 1560 / 法师 787），
    // 所以第二件事会让总血量从 2156 涨到 2458（+14%）、总 DPS 从 152 掉到 129。
    // 想单独量人数，用 `tog-sim units`（同原型 × n 扫）；这里只保留它原本的用途：
    // "只布了 n 尊就开战"这个**局面**会怎样。
    let mut units_note = String::new();
    if let Ok(n) = std::env::var("SIM_UNITS")
        && let Ok(n) = n.trim().parse::<usize>()
    {
        starters.truncate(n.clamp(1, starters.len()));
        units_note = format!(
            " · 只带 {} 尊（截断，含构成变化：见 tog-sim units）",
            starters.len()
        );
    }
    // `SIM_SHAPE=Metal:Core,Metal:Support,Metal:Tactic`：换一套阵容形状。
    //
    // 用来量**五行羁绊**：默认的金行两张是"2"，够不到第一档（3），
    // 于是"+6% 到底值不值"在默认量具里量不出来。
    // 写成 `行:角色位` 而不是写神名：改名、换阵容时它不会静默失效。
    // `SIM_GODS=guansheng,linchong,...`：按**神 id** 直接组阵容。
    //
    // 为什么已有的 `SIM_SHAPE` 不够：它只认「行:角色位」，而 `god_by_role`
    // 每行每个角色位只返回**第一尊**。金行的 Tactic 位实际有林冲 / 秦明 / 花荣三尊，
    // 想凑"同阵营 7 尊吃三档"时 `SIM_SHAPE` 凑不出来——它会给你同一尊神七八次
    // （然后被同名折叠吞掉）。这不是疏忽，是这个开关当初只服务于
    // "三系 Core 各一尊"那个问题；人口变成表达式之后，第 7、第 8 尊是谁本身是变量。
    //
    // 两个开关同时给是**口径矛盾**，直接 panic 而不是让后一个静默覆盖前一个：
    // 那种覆盖不会报错，只会让下一次读表的人不知道自己量的是哪套阵容。
    assert!(
        !(std::env::var("SIM_GODS").is_ok() && std::env::var("SIM_SHAPE").is_ok()),
        "SIM_GODS 与 SIM_SHAPE 不能同时给：两套阵容口径会互相覆盖，结论无法归因"
    );
    let shape_note = if let Ok(list) = std::env::var("SIM_GODS") {
        let mut out: Vec<Starter> = Vec::new();
        for id in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (p, g) = cfg
                .factions
                .pantheons
                .iter()
                .find_map(|p| p.gods.iter().find(|g| g.id == id).map(|g| (p, g)))
                .unwrap_or_else(|| panic!("SIM_GODS 引用了不存在的 id {id}"));
            // 同名折叠与起手牌同一条规则：同一个神上两次阵就是同一尊（走合成）。
            if out.iter().any(|s| s.name == g.name) {
                continue;
            }
            out.push(Starter {
                pantheon: p.id.clone(),
                name: g.name.clone(),
                proto: g.proto,
                art: g.art.to_art(),
                rank: g.rank,
                func: g.func,
                damage: g.damage,
                tags: tag_ids_of(cfg, &p.id),
            });
        }
        starters = out;
        format!("阵容来自 SIM_GODS（{} 尊）", starters.len())
    } else if let Ok(shape) = std::env::var("SIM_SHAPE") {
        let mut out = Vec::new();
        for part in shape.split(',') {
            let (pid, role) = part
                .split_once(':')
                .unwrap_or_else(|| panic!("SIM_SHAPE 的每一项应写成 阵营:角色位，收到 {part}"));
            let p = cfg
                .factions
                .pantheons
                .iter()
                .find(|p| p.id == pid)
                .unwrap_or_else(|| panic!("SIM_SHAPE 引用了不存在的阵营 {pid}"));
            let g = p
                .god_by_role(role)
                .unwrap_or_else(|| panic!("{pid} 没有角色位 {role}"));
            out.push(Starter {
                pantheon: p.id.clone(),
                name: g.name.clone(),
                proto: g.proto,
                art: g.art.to_art(),
                rank: g.rank,
                func: g.func,
                damage: g.damage,
                tags: tag_ids_of(cfg, &p.id),
            });
        }
        starters = out;
        format!("阵容形状来自 SIM_SHAPE（{} 尊）", starters.len())
    } else if cfg.shop.start_deck.is_empty() {
        format!("阵容来自 SIM_GODS / SIM_SHAPE（起手不再发英雄牌）{units_note}")
    } else {
        format!("阵容 = 起手牌摊开（shop.ron 的 start_deck，同名折叠）{units_note}")
    };

    // 空阵容不能往下跑：它量出来的是"每一波都全灭"，而那个数字看起来
    // 和"曲线太陡"一模一样，会被当成配平问题去调敌人表。
    assert!(
        !starters.is_empty(),
        "起手阵容为空：`shop.ron` 的 `start_deck` 已清空、开局只发 {} 张装备牌（`start_gear`），\
         英雄要在货架上用体力买——买哪两张是玩家的决定，量具不替你做。\n\
         请显式给阵容：SIM_GODS=<id>,<id>（最直接）或 SIM_SHAPE=<行>:<角色位>,...\
         （基线用的阵容与读数见 docs/22 §8.1 与 docs/21 §6.3）。",
        cfg.shop.start_gear
    );

    // 第 11 尊会静默落在第 10 席上，量出来是"10 个人干活、11 份战力摊薄"，
    // 而不是报错。这类错不掉、只让数字悄悄偏一点，必须在这里挡住。
    assert!(
        starters.len() <= PLAYER_POS.len(),
        "阵容 {} 尊超过量具的 {} 个阵位：人口峰值 10，先扩 PLAYER_POS",
        starters.len(),
        PLAYER_POS.len()
    );

    // `SIM_TALENT=silver_forge,silver_edge,...`：本局已拿的天赋。
    //
    // sim 一直没有棋手等级路径，所以它的血线是"**一张天赋都没拿**"的口径
    // （docs/19 §14.6 记过这个缺口）。人口与天赋接线之后，这个口径已经不代表玩家：
    // 满状态玩家带着 9 尊、三档羁绊、5 张天赋上场，而五道乘区的最后一道
    // 在量具里根本不存在。拿这个数去标定曲线，会把"玩家变强"误读成"曲线太松"。
    //
    // 这里**不猜玩家会拿什么**——排他性设计意味着不存在"默认 build"。
    // 量具只回答"给我这组 id，血线是多少"：聚合走 `PilotFile::talent_bonus`，
    // 落账走 `TalentBonus::apply`，与 `state.rs::layered_stats` 是同一份代码。
    // 想量区间就换 id 跑两遍，想量单条就拿一条——结论由调用者负责，量具不代劳。
    let talent_ids: Vec<String> = std::env::var("SIM_TALENT")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let talent_refs: Vec<&str> = talent_ids.iter().map(String::as_str).collect();
    let talent = cfg.pilot.talent_bonus(&talent_refs);
    // 香火类天赋（「什一税」）只在结算时兑现，必须写进 `Run`——
    // 光算属性表会让它变成一条卡面上有、量具里没有的规则。
    let talent_faith = u32::try_from(talent.faith_per_wave.max(0)).unwrap_or(0);
    let talent_note = if talent_ids.is_empty() {
        "天赋 0 张（未给 SIM_TALENT）".to_string()
    } else {
        format!("天赋 {} 张：{}", talent_ids.len(), talent_ids.join("+"))
    };

    // 装备：**分配规则不在这个文件里**。
    //
    // 2026-12-03 的对账查出三处口径差，全都长在"两边各写了一遍"上：
    // 实机"全队 n 件"、量具"每神 n 件"；实机一尊一件、量具把一尊填满；
    // 实机既吃条件折算又执行触发器、量具只吃折算。同一个 `=3`，
    // 一边是三件，另一边是九件，而两份代码各自看着都合理。
    //
    // 现在两边都调 `tog_config::equipment::next_auto_equip`，
    // 白值都用 `GearCfg::base_pool`（条件交给真触发器）——
    // 量具不再拥有"自己对装备的理解"。
    let no_gear = std::env::var("SIM_NO_GEAR").is_ok();
    let gear_protos: Vec<ProtoKeyCfg> = cfg.equipment.gear.iter().map(|g| g.target_proto).collect();
    let gear_white: Vec<Vec<Standing>> = cfg
        .equipment
        .gear
        .iter()
        .map(|g| g.base_pool().expect("check_equipment 已验白值可定价"))
        .collect();
    let gear_triggers: Vec<Vec<tog_core::gear::GearTrigger>> =
        cfg.equipment.gear.iter().map(|g| g.triggers()).collect();

    // `SIM_GEAR=n`：全队最多穿 n 件（量具旋钮，用来量"少穿几件"）。
    //
    // 2026-12-04：`slots.per_team` 退役，**默认不再有全队上限**——
    // 上限变成每神三槽（`next_auto_equip` 读 `per_god`）。
    // 所以默认是 `None`（不额外设限），要压总量才显式给 `SIM_GEAR=1`。
    let team_cap = std::env::var("SIM_GEAR")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok());
    // 日志里的一句话：默认按每神槽数描述，给了 `SIM_GEAR` 才说全队总量。
    let gear_cap_note = team_cap.map_or_else(
        || format!("每神至多 {} 件", cfg.equipment.slots.per_god),
        |n| format!("全队至多 {n} 件（SIM_GEAR）"),
    );
    // 每尊神分到的装备：`(装备下标, 阶位)`。`SIM_NO_GEAR=1` 时全空（量"最原始起手"用）。
    //
    // # 2026-12-03：从"开局三件 T1"改成"逐房获得 + 可升阶"
    //
    // 原来这里一上来就跑 `next_auto_equip` 把三件穿满，且没有阶位概念。
    // 而实机（同一天接通）是：开局 0 件，整房清空掉一件基础件，
    // 玩家按 F 定向铸造、按 T 花淬炼石升阶。
    //
    // 两边的差别在幕一就是 20% 的战力（三件 T1 = 150 PV，而第一房打完才有第一件），
    // 更别说量具永远不会升阶、而实机会。**量具量的必须和玩家玩的是同一个游戏**——
    // 这条是 `docs/18 §6.3` 反复出现的那句话。
    //
    // 量具不做"选铸造方向"（那是玩家操作），它用 `next_auto_equip` 直接分配，
    // 与 `TOG_GEAR_ALL` 路径下的实机行为同构。
    //
    // 状态（`owned` / `stones` / `granted_rooms`）在 `sim` 闭包里**每局重建**：
    // 放在这里会让闭包捕获 `&mut`，而它要被 k 扫描调用十几次。

    /// 一件装备在某阶的 `(属性倍率, 特效倍率)`。
    fn tier_mults(t: u8) -> (f32, f32) {
        config()
            .equipment
            .tier_cfg(t)
            .map_or((1.0, 1.0), |c| (c.stat_mult, c.effect_mult))
    }

    /// 给队伍补一件基础件（量具里直接铸成 T1 并穿给最缺的那尊）。
    ///
    /// 返回"这一下真的铸成了没有"：薪火按**成功次数**记，
    /// 而不是按"调了几次"——`next_auto_equip` 返回 `None` 时什么都没发生，
    /// 记一笔就等于量具白拿薪火。
    fn grant_one(
        owned: &mut [Vec<(usize, u8)>],
        god_protos: &[ProtoKeyCfg],
        gear_protos: &[ProtoKeyCfg],
        slots: &tog_config::equipment::GearSlotsCfg,
        stack_limits: &[u8],
        team_cap: Option<usize>,
    ) -> bool {
        let worn_total: usize = owned.iter().map(Vec::len).sum();
        if team_cap.is_some_and(|cap| worn_total >= cap) {
            return false;
        }
        // 每件还剩几份可分配：`stack_limit` 减去已经被穿走的份数。
        // 2026-12-04 之前这里是 `Vec<bool>`——一个布尔答不了"还能叠几份"，
        // 于是同名第二件会被当成没货，叠加在量具里整个失效。
        let free: Vec<u8> = (0..gear_protos.len())
            .map(|i| {
                let worn = owned.iter().flatten().filter(|(g, _)| *g == i).count();
                let worn = u8::try_from(worn).unwrap_or(u8::MAX);
                stack_limits
                    .get(i)
                    .copied()
                    .unwrap_or(1)
                    .saturating_sub(worn)
            })
            .collect();
        let god_worn: Vec<u8> = owned
            .iter()
            .map(|v| u8::try_from(v.len()).unwrap_or(u8::MAX))
            .collect();
        if let Some((gear, god)) =
            tog_config::equipment::next_auto_equip(god_protos, &god_worn, gear_protos, &free, slots)
        {
            owned[god].push((gear, 1));
            true
        } else {
            false
        }
    }

    /// 花淬炼石升阶：先把每件铺到 T3，再往上升。
    ///
    /// 返回这一趟一共升了几阶——薪火按阶数记（`ember_on_tier_up`）。
    /// 让它返回数字而不是让调用方自己数，是因为 `while progress` 一次可能
    /// 升好几阶，而"调了一次 `raise`"与"升了一阶"完全是两个数。
    ///
    /// 顺序不是随手定的：`docs/04 §4.3` 的预算表里"均衡三件 3×T3 = 600 石"
    /// 与"集中单件 T5"是同一笔钱的两种花法，而 T3 是性价比拐点
    /// （`stat_mult` 从 1.30 跳到 1.75）。先铺底盘再集中，
    /// 正是那张表里"主副搭配"那一行的做法。
    ///
    /// 费用走 `equipment.upgrade_cost`，与实机 `forge_hotkeys` 同一份实现。
    fn raise(owned: &mut [Vec<(usize, u8)>], stones: &mut u32) -> u8 {
        let max = config().equipment.max_tier();
        let mut progress = true;
        let mut steps = 0u8;
        while progress {
            progress = false;
            // 借用要分开：`floor_done` 在 `iter_mut` 之前算完，
            // 否则同一份 `owned` 会同时被只读与可变借用。
            let floor_done = owned.iter().flatten().all(|(_, t)| *t >= 3);
            for v in owned.iter_mut() {
                for slot in v.iter_mut() {
                    let t = slot.1;
                    if t >= max || (t >= 3 && !floor_done) {
                        continue;
                    }
                    let Some(cost) = config().equipment.upgrade_cost(t) else {
                        continue;
                    };
                    if *stones >= cost {
                        *stones -= cost;
                        slot.1 = t + 1;
                        steps = steps.saturating_add(1);
                        progress = true;
                    }
                }
            }
        }
        steps
    }

    /// 一波的记录。
    struct Row {
        room: u8,
        index: u8,
        total: u8,
        level: u16,
        faith: u64,
        mine: f32,
        foe: f32,
        won: bool,
        hp: f32,
        /// 这一波里**每位己方单位**的战技触发次数（下标 0 的触发器）。
        ///
        /// 单独记它而不读战报：战报在模拟器里是关掉的（几十万场，`Vec<BattleEvent>`
        /// 纯浪费），而"每门战技一局至少触发 1 次"是个必须能量出来的验收项——
        /// 触发不了的战技等于卡面上写着一条不存在的规则。
        procs: Vec<u32>,
    }

    // 量具开关：量「最原始起手」时要能剥掉装备。
    //
    // 不剥的话，Lv1 起手也能靠三件装备撑过第一波，量出来的
    // 「裸装能不能打」是假的——这条与 `docs/18 §6.3` 的「先怀疑量具」同源。
    /// 胜场里的最低血线，返回 `(血线, 行号)`；一场没赢时返回 `(0.0, 0)`。
    ///
    /// 败仗的血线恒为 -0%（己方全灭），把它算进"最低血线"会让
    /// "通关"那一行长成"通关 · 最低血线 -0%"，读起来像自相矛盾。
    fn lowest_win(rows: &[&Row]) -> (f32, usize) {
        let wins: Vec<(usize, &Row)> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.won)
            .map(|(i, r)| (i, *r))
            .collect();
        if wins.is_empty() {
            return (0.0, 0);
        }
        let lo = wins.iter().map(|(_, r)| r.hp).fold(f32::MAX, f32::min);
        // 行号是"这一局里的第几行"，与表里的 波 列一致。
        let at = wins
            .iter()
            .find(|(_, r)| r.hp == lo)
            .map_or(0, |(i, _)| i + 1);
        (lo, at)
    }

    // `SIM_NO_ARTS=1`：把战技整个关掉（不切出、不挂触发器）。
    //
    // 存在的唯一理由是**A/B**：战技的账面 PV 是零（切出量由 `Art::carve` 反算），
    // 但实战里有 floor 效应——"每 4 击 ×1.8"在一场只打 6 下的战斗里只兑现一次。
    // 那份差额只能量，不能算。没有这个开关，量出来的永远是"基线 + 战技"的混合值，
    // 而混合值无法归因（`docs/18 §6.11` 的教训：先分开量，再合并说）。
    let no_arts = std::env::var("SIM_NO_ARTS").is_ok();

    // `SIM_RESONANCE=pct`：覆盖五行羁绊的档位加成（0 = 关掉）。名字沿用旧词，
    // 是为了不打断已有的跑法脚本——它对应 `factions.ron` 的 `resonance` 字段。
    // 与 `SIM_NO_ARTS` 同一个用途：把一条补丁单独拎出来量。
    // 【S1】羁绊从"单档 2 人"换成"3/5/7 三档"。量具跟着改，
    // 否则它会继续按一条已经不存在的规则算数——而结果看起来完全正常。
    //
    // `SIM_RESONANCE=pct` 的语义保持"把加成改成 pct"：三档的人数门槛不变，
    // 三个幅度一起被覆盖。`SIM_RESONANCE=0` 仍然是"关掉羁绊"这个开关。
    let res_tiers: Vec<(u8, f32)> = {
        let over = std::env::var("SIM_RESONANCE")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok());
        cfg.factions
            .resonance
            .tiers
            .iter()
            .map(|t| (t.count, over.unwrap_or(t.pct)))
            .collect()
    };
    // "这套阵容凑不凑得出羁绊"用的是第一档门槛：凑不出第一档 = 完全没效果。
    let res_threshold = res_tiers.first().map_or(0, |(c, _)| *c);
    // 打印用：第一档的幅度（"凑够 3 人给多少"）。
    let res_pct = res_tiers.first().map_or(0.0, |(_, p)| *p);
    // `SIM_ART_CARVE=f`：覆盖战技的兑现率补偿，用来反解这个数本身。
    // 反解口径：扫 f，取"加战技那一行的最低血线回到基线 ±5pp"的那一档。
    let carve_ratio = std::env::var("SIM_ART_CARVE")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(cfg.factions.arts.carve_ratio);
    // 与游戏层同一个余量来源（`enemies.ron` 的 `player_headroom`），不再手抄 1.15。
    let margin = cfg.enemies.curve.player_headroom as f32;

    // `SIM_EXPORT_PARTY=<path>`：把量具自己装配的单位也写成对账文件。
    //
    // 只在**扫描循环之外**的第一次跑里用得上（扫描会重复覆盖很多次），
    // 所以它跟着 `sim` 闭包走，由调用方决定要不要给。
    let export_path: Option<String> = std::env::var("SIM_EXPORT_PARTY")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let export_done = std::cell::Cell::new(false);
    // `SIM_FLAME=n`：量「容错几次」的影响。默认走配置原值（`rooms.ron` 的
    // `flame.initial`）。设 0 就回到"输了即止步"的旧口径，用于和旧基线对账。
    let flame = std::env::var("SIM_FLAME")
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .unwrap_or(plan.flame);
    // 上限跟着起手值走：`SIM_FLAME=n` 是"把这一局的容错改成 n"的开关，
    // 若上限仍按配置的 5 走，`SIM_FLAME=0` 就不再是"输了即止步"，
    // 而会在第一次失败后靠薪火爬起来——那条基线就再也对不上了。
    let flame_cap = if std::env::var("SIM_FLAME").is_ok() {
        flame
    } else {
        plan.flame_cap
    };
    let flame_cfg = &config().rooms.flame;

    // 跑一整局，返回逐波记录。`k` 是敌人 PV 的整体乘数。
    let sim = |k: f32, start: u64, arts: bool, res: bool| -> (Vec<Row>, Outcome, u32) {
        // 只导出**第一趟**（k 扫描会把这个闭包再调十几次，留着它就会把文件
        // 覆盖成某次扫描的最后一波——那时文件的阵容与表格对不上，比不导还糟）。
        let first_call = !export_done.get();
        let mut run = Run::new(plan.waves.clone(), rules.xp, &rules.level, start)
            .expect("波次非空")
            // 神火也进量具：不然"输了会重打"这条规则在量具里等于不存在，
            // 而它恰恰会改变止步波——一个不重打的量具会把"第 9 波止步"
            // 报成一个比真实更难的结论。
            .with_flame(flame)
            .with_flame_cap(flame_cap);
        // 天赋的每波香火与波次香火在 `settle` 里同一行入账——量具若漏掉这一句，
        // 「什一税」这类天赋就只在卡面上存在。每局重开一次，计数器不跨局累积。
        run.set_faith_bonus_per_wave(talent_faith);
        let mut rows = Vec::new();
        let mut retries = 0u32;
        // 这一局的装备线：开局按 `start_gear` 张铺开（见下），整房清空再发 1 件，
        // 淬炼石按房型入账。`no_gear` 时三者都不动，等价于 `SIM_GEAR=0`。
        let mut owned: Vec<Vec<(usize, u8)>> = vec![Vec::new(); starters.len()];
        let mut stones: u32 = 0;
        // 本房整备攒下的薪火，换房时交进 `Run` 并清零。
        //
        // 与实机同一个粒度：`add_ember` 每次动作调用一次，攒够就点。
        // 在量具里累加到"整房结束"再一次性交账，是为了让"这一房产了几点"
        // 在日志上是一个数，而不是散在十几次调用里。
        let mut ember: u8 = 0;
        let mut granted_rooms: Vec<u8> = Vec::new();
        let god_protos: Vec<ProtoKeyCfg> = starters.iter().map(|s| s.proto).collect();
        // 起手一件基础件——与实机 `Forge::starting_counts` 同一条理由：
        // 零起手时第 1 波血线 23%，那已经不是"教学波"了。
        //
        // 张数从配置读（`shop.start_gear`），不写死。
        // 2026-12-04：配置从 3 改回 1——文档（docs/04 §4.3、docs/22）一直写的是
        // "起手一件基础件、其余靠掉落与铸造"，3 是实机与量具一起走偏的那一版。
        let stack_limits: Vec<u8> = config()
            .equipment
            .gear
            .iter()
            .map(|g| g.stack_limit)
            .collect();
        if !no_gear {
            let want = usize::from(config().shop.start_gear);
            for _ in 0..want {
                grant_one(
                    &mut owned,
                    &god_protos,
                    &gear_protos,
                    &config().equipment.slots,
                    &stack_limits,
                    team_cap,
                );
            }
        }
        while let Some(w) = run.current().copied() {
            // 每波按**当前**拥有情况重算一次白值与触发器：装备会在房与房之间变化，
            // 在循环外算一次等于"整局都穿开局那三件"——那正是改掉的那个口径。
            let worn: Vec<Vec<Standing>> = owned
                .iter()
                .map(|v| {
                    v.iter()
                        .flat_map(|&(g, t)| {
                            let (sm, _) = tier_mults(t);
                            tog_core::gear::scale_standing(&gear_white[g], sm)
                        })
                        .collect()
                })
                .collect();
            let gear_trig: Vec<Vec<tog_core::gear::GearTrigger>> = owned
                .iter()
                .map(|v| {
                    v.iter()
                        .flat_map(|&(g, t)| {
                            let (_, em) = tier_mults(t);
                            tog_core::gear::scale_triggers(&gear_triggers[g], em)
                        })
                        .collect()
                })
                .collect();
            // 与游戏层同一条口径：每尊等级 = 香火全队加成 + 自身阶位个人等级。
            // 旧实现拿加成直接查倍率会得到 2 级对应的 1.01，而实机每尊是十几级。
            let faith_bonus = run.level();
            let rank_levels = cfg.shop.pools.rank_levels;
            let merge_levels = cfg.shop.pools.same_name_levels;
            let lv_own: Vec<u16> = starters
                .iter()
                .map(|st| {
                    faith_bonus.saturating_add(tog_core::personal_level(
                        st.rank,
                        0,
                        rank_levels,
                        merge_levels,
                    ))
                })
                .collect();
            let lv = lv_own.first().copied().unwrap_or(faith_bonus);
            let n = starters.len();
            // 与 `state.rs::begin_battle` 同一条口径（`run::god_pv`）：
            // 逐人 PV = `基准 × 余量 × 倍率 × 羁绊 / 人数`，团队 PV 是逐人之和。
            //
            // 羁绊在这里**必须**与游戏层同一个函数（`tog_core::resonance_mult`），
            // 否则"面板 +10%、实战 +7%"这种漂移会永远只出现在一处。
            let counts: Vec<(&str, usize)> = {
                let mut v: Vec<(&str, usize)> = Vec::new();
                for st in &starters {
                    match v.iter_mut().find(|(id, _)| *id == st.pantheon) {
                        Some((_, c)) => *c += 1,
                        None => v.push((st.pantheon.as_str(), 1)),
                    }
                }
                v
            };
            let pvs: Vec<f32> = starters
                .iter()
                .enumerate()
                .map(|(i, st)| {
                    let c = counts
                        .iter()
                        .find(|(id, _)| *id == st.pantheon)
                        .map_or(0, |(_, c)| *c);
                    let mult = rules.level.mult(lv_own[i]);
                    rules.base_stats.atk
                        * margin
                        * mult
                        * tog_core::resonance_mult(c, if res { &res_tiers } else { &[] })
                        / n as f32
                })
                .collect();
            let team_pv: f32 = pvs.iter().sum();

            let mut units = Vec::with_capacity(n + 3);
            for (i, st) in starters.iter().enumerate() {
                let m = cfg.combat.prototype_model(st.proto).expect("原型存在");
                let (row, col) = PLAYER_POS[i.min(PLAYER_POS.len() - 1)];
                // 装备一次性写进属性，与 `begin_battle` 同一条口径：
                // 整场不变的东西不进战斗循环。
                // `SIM_NO_GEAR=1`：量「最原始起手」（裸装）用。
                // 默认仍穿装备，因为那才对标游戏里的 `TOG_AUTO_EQUIP=3`。
                //
                // 战技与装备**刻意不对称**：装备在这里是"定价后的整场加成"
                // （`standing_pool` 已经把条件折成等效属性），战技则切出真的一份、
                // 挂上真触发器。理由是这个量具要量的正是战技的**兑现率**——
                // 把它的收益也折成 standing，等于把要量的问题假设成答案。
                let stats = m.stats(pvs[i]);
                let stats = if !arts {
                    stats
                } else {
                    match st.art.carve(m.kind(), carve_ratio) {
                        Some(cut) => cut.apply(stats),
                        None => panic!("{} 的战技不可定价（check_factions 应已拦住）", st.name),
                    }
                };
                let stats = if no_gear {
                    stats
                } else {
                    apply_standing(stats, &worn[i])
                };
                // 天赋是第五道乘区，排在装备**之后**——与 `layered_stats` 同序。
                // 顺序不是风格问题：天赋的语义是"把你现在这套东西整体抬高 x%"，
                // 若放在原型那一层，+10% 会随装备一起被稀释，最先拿到的银档
                // 反而最不值。前后排由阵位决定（本方 row 0–1 是前排）。
                let stats = if talent.is_empty() {
                    stats
                } else {
                    let mut s = stats;
                    talent.apply(&mut s, row < PLAYER_FRONT_ROWS);
                    s
                };
                let level = lv_own[i.min(lv_own.len().saturating_sub(1))];
                let kind = st.damage.map_or_else(|| m.kind(), |d| d.to_kind());
                let unit = Unit::new(
                    u32::try_from(i).unwrap_or(0) + 1,
                    Side::Player,
                    level,
                    stats,
                    BoardPos::new(row, col),
                )
                .with_damage_kind(kind)
                // 五行与射程：与实机 `state.rs::begin_battle` 同源
                // （`with_element(element_of(pantheon))` + `with_range(原型射程)`）。
                //
                // 五行这一项曾经漏了半年，症状不是"面板少写一行"，而是**相克整条轴
                // 在量具里恒等于 1.0**——`element_mult` 要求双方都有五行，
                // 玩家侧为 `None` 时敌人写什么五行都不生效。于是"让玩家按克制
                // 布局"这句话根本量不出来，只会量到一个没有五行的游戏。
                //
                // 射程同理：量具不设射程会让近战"永远贴脸"，是一条已知高估；
                // 更隐蔽的代价是**功能定位会被射程静默关掉**（见 `func_preferred`
                // 里那段注释），于是"主将/法师"在量具里从未生效过。
                .with_element(cfg.factions.element_of(&st.pantheon))
                .with_range(cfg.combat.prototype(st.proto).expect("原型存在").range)
                // 定位与词条：与实机同一口径（`begin_battle` 的 with_func/with_tags）。
                .with_func(Some(st.func.to_func()))
                .with_tags(slots_of(cfg, rules, &st.tags, level));
                // 战技的触发器下标恒为 0（见 `state.rs::begin_battle` 的同款注释），
                // 装备的从 1 起。装备触发器是**真触发器**，不是定价折算——
                // 与实机同一条路：白值进属性，条件进战斗。
                let unit = if arts {
                    let mut t = vec![st.art.trigger()];
                    t.extend(gear_trig[i].iter().copied());
                    unit.with_gear(t)
                } else {
                    unit.with_gear(gear_trig[i].clone())
                };
                units.push(unit);
            }

            // 与游戏层同源：重打时敌人打折（神火庇佑）。
            // 量具若仍用 `WaveSpec::enemy_pv`，就永远量不出"重打能不能赢"。
            let foe_total = run.enemy_pv().unwrap_or(w.enemy_pv) as f32 * k;
            let foe_each = foe_total / 3.0;
            // 敌将牌：与实机共用 `config/enemy_cards.ron` 的编成。
            //
            // 形状取自该牌的原型（同 PV 不同形状），所以"弓手隔排射、步兵贴脸"
            // 在量具里也成立——否则量的仍是"没有身份的基准向量敌人"。
            // 量具的站位是 `enemy_pos`（列 0/1/2），与实机三个座位不同，
            // 那条差异是历史口径，不在这一次改动里（见 `docs/18 §6.3`）。
            let room_element = cfg.enemies.room_element(w.room);
            // 敌人**必须**用基准向量，不能用某个原型。
            //
            // 这是这个量具的第一版犯过的错：拿 `Warrior` 造敌人，量出来
            // k=1.0 第 7 波就全灭；而同一个 k 在游戏里是血线 68% 通关。
            // 原因很实在——战士原型的血厚防高、出手慢，同样 PV 下比基准向量
            // 耐打得多。`state.rs::begin_battle` 用的是
            // `PowerModel::new(rules.base_stats)`，因为"敌人没有原型这个概念，
            // 给它套原型等于凭空给它性格"。
            //
            // 教训与 `docs/18 §6.3` 同一条：**偏差全部同向、幅度稳定时，先怀疑量具。**
            let model = PowerModel::from_rules(rules);
            let foe_lv = rules
                .level
                .level_for_mult(foe_each / rules.base_stats.atk.max(1.0));
            for j in 0..3usize {
                let (row, col) = enemy_pos(j);
                let card = cfg.enemy_cards.card_at(w.room, j).unwrap_or_else(|| {
                    panic!("房 {} 没有敌将牌编成（check_enemy_cards 应已拦住）", w.room)
                });
                let proto = cfg
                    .combat
                    .prototype(card.proto)
                    .unwrap_or_else(|| panic!("敌将牌 {} 的原型不存在", card.name));
                // 敌将牌只改"怎么打"（射程/选靶/词条/五行），不改"多能打"：
                // 属性形状恒为基准向量（`PowerModel::from_rules`）。
                // 用原型形状会让"三个步兵"的存活时间翻倍，而面板只写同一个敌 PV。
                // 伤害腿：基准向量两条腿同值，取物理；牌显式写了覆盖才改。
                let ekind = card
                    .damage
                    .map_or_else(|| tog_core::combat::DamageKind::Physical, |d| d.to_kind());
                let element = card.element.map(|e| e.to_element()).or(room_element);
                let mut etags = Vec::new();
                for id in &card.tags {
                    if let (Some(t), Some(tc)) =
                        (tog_config::factions::tag_of(id), cfg.factions.tag(id))
                        && let Some(slot) = rules.synergy.slot(t, tc.max_stack)
                    {
                        etags.push(slot);
                    }
                }
                let e = Unit::new(
                    u32::try_from(j).unwrap_or(0) + 100,
                    Side::Enemy,
                    foe_lv,
                    model.stats(foe_each),
                    BoardPos::new(row, col),
                )
                .with_damage_kind(ekind)
                // 以下四项与实机 `enemy_preview::to_battle_unit` 逐项对齐。
                // 少一项，量具量的就是"一个没有身份的敌人"——
                // 2026-12-07 实测：漏掉词条会让同一份配置从 Lv55 掉到 Lv28。
                .with_element(element)
                .with_range(proto.range)
                .with_func(Some(card.func.to_func()))
                .with_tags(etags);
                units.push(e);
            }

            // `SIM_EXPORT_PARTY=<path>`：把这一波量具**自己装配**的单位写下来。
            //
            // 与实机的 `TOG_EXPORT_PARTY` 是同一份格式，于是两个文件可以直接 diff：
            // 同一支阵容、同一个总战力，差在哪个字段一眼就能看出来。
            // 这正是 2026-12-03 那次「量具 24% 过、实机全灭」的查法——
            // 在那之前，只能靠猜"大概是装备/阵位/等级"，而三样都猜错了。
            if let Some(path) = export_path.as_deref().filter(|_| first_call) {
                let file = PartyFile {
                    writer: "tog-sim".to_string(),
                    room: w.room,
                    kind: w.kind.name().to_string(),
                    index: w.index,
                    total: w.total,
                    team_pv,
                    enemy_pv: foe_total,
                    units: units
                        .iter()
                        .enumerate()
                        .map(|(i, u)| {
                            let label = if u.side == Side::Player {
                                starters
                                    .get(i)
                                    .map_or_else(|| format!("#{}", u.id), |s| s.name.clone())
                            } else {
                                format!("敌兵{}", u.id.saturating_sub(100))
                            };
                            UnitSnap::capture(label, u)
                        })
                        .collect(),
                };
                if let Err(e) = file.save(std::path::Path::new(path)) {
                    eprintln!("✖ 导出量具阵容失败：{e}");
                }
            }

            // 与实机同一条入口：开战连携必须结算，否则量具量的是"没有词条的游戏"。
            //
            // `SIM_NO_SYNERGY=1` 是**归因用的对照**，不是可选的玩法口径：
            // 它回答"这 27 级是连携带来的，还是别的东西"。基线永远取默认档。
            let mut battle = if std::env::var("SIM_NO_SYNERGY").is_ok() {
                Battle::new(units, rules.battle)
            } else {
                tog_core::synergy::open_battle(units, rules.battle, &rules.synergy)
            };
            battle.run_to_end();
            let won = battle.player_won();
            let hp = battle.hp_ratio(Side::Player) * 100.0;
            // 己方单位的 id 是 1..=n，敌方从 100 起（见上面的构造）。
            //
            // 关掉战技时下标 0 是**装备**触发器：那时再读 `fired(0)` 会把
            // "破军打了几下"当成"战技触发了几次"，两个数都变得不可信。
            let procs: Vec<u32> = battle
                .units
                .iter()
                .filter(|u| u.id < 100)
                .map(|u| if arts { u.gear.fired(0) } else { 0 })
                .collect();
            rows.push(Row {
                room: w.room,
                index: w.index,
                total: w.total,
                level: lv,
                faith: run.faith(),
                mine: team_pv,
                foe: foe_total,
                won,
                hp,
                procs,
            });
            let step = run.settle(won);
            if !won {
                if step.retried {
                    // 还有神火：退回本房第一波重打。`continue` 而不是 `break`——
                    // 这一条正是"神火让一局多活一次"在量具里的样子。
                    //
                    // 这里**不打印**：`sim` 会被扫描循环调用十几次，
                    // 中途 println 会把攒起来的表格冲散，读起来像输出错乱。
                    // 次数随返回值上报，由调用方在表格那一行里说明。
                    retries += 1;
                    continue;
                }
                break;
            }

            // 整房清空：发基础件 + 入淬炼石 + 试着升阶。
            //
            // 与实机 `settle_battle` 里 `step.room_cleared` 那一支是同一个时机。
            // `granted_rooms` 挡重打：输了退回房首再打赢时 `room_cleared` 会
            // 再报一次，不记账就等于"烧神火刷装备"。
            if let Some(room) = step.room_cleared
                && !granted_rooms.contains(&room)
            {
                granted_rooms.push(room);
                let kind = cfg
                    .enemies
                    .rooms
                    .iter()
                    .find(|r| r.room == room)
                    .map_or("", |r| r.kind.as_str());
                stones += match kind {
                    "elite" => cfg.economy.forge_stone.room_rewards.elite,
                    "boss" => cfg.economy.forge_stone.room_rewards.boss,
                    _ => 0,
                };
                if !no_gear
                    && matches!(kind, "battle" | "elite")
                    && grant_one(
                        &mut owned,
                        &god_protos,
                        &gear_protos,
                        &config().equipment.slots,
                        &stack_limits,
                        team_cap,
                    )
                {
                    ember += flame_cfg.ember_on_forge;
                }
                if !no_gear {
                    let steps = raise(&mut owned, &mut stones);
                    ember = ember.saturating_add(flame_cfg.ember_on_tier_up.saturating_mul(steps));
                }
                // 整备结束就"添薪"——实机 `TOG_AUTO_FORGE` 也是够就点。
                //
                // 量具**不给核心加成**：它的阵容是按原型摊的，没有 `is_core`
                // 这个概念。于是这条曲线的薪火略少于实机（每次整备少 1 点），
                // 也就是**略难一点**。宁可偏保守，也不要让量具比玩家更宽裕——
                // 那会让"幕三止步"这个结论变成一个乐观数。
                run.add_ember(ember);
                ember = 0;
                // 助燃：火满时把薪火烧成一件成装（实机按 `J`）。
                //
                // 三条门槛与实机同源：火满、薪火够、一房一次（这一段本来就在
                // "整房清空"里，天然一房一次）。量具只在这里**有空位能穿**时才算——
                // 它不模拟换装（`TOG_AUTO_EQUIP=3` 也只穿不换），所以这是保守一档：
                // 宁可让量具少算一次装备，也不要让它比玩家更宽裕。
                //
                // `flame_max > 0` 那条不能省：`SIM_FLAME=0` 时 `flame >= flame_max`
                // 是 `0 >= 0`，看起来"火满"，但那档局的意义正是"一分不差地对上"，
                // 而 `spend_ember` 会拒绝——先 grant 再拒绝就是白送一件装备。
                if flame_cfg.ember_per_burn > 0
                    && run.flame_max() > 0
                    && run.flame() >= run.flame_max()
                    && run.ember() >= flame_cfg.ember_per_burn
                    && !no_gear
                    && grant_one(
                        &mut owned,
                        &god_protos,
                        &gear_protos,
                        &config().equipment.slots,
                        &stack_limits,
                        team_cap,
                    )
                {
                    let _ = run.spend_ember(flame_cfg.ember_per_burn);
                }
                while run.ember() >= flame_cfg.ember_per_ignite {
                    run.ignite(flame_cfg.ember_per_ignite, flame_cfg.ember_to_faith);
                }
            }
        }
        export_done.set(true);
        (rows, run.outcome(), retries)
    };

    println!();
    println!("{}", "═".repeat(96));
    // 这行字的上一版是硬编码的「每神 1 件装备（对标 TOG_AUTO_EQUIP=3）」，
    // 而它是**假的**：实机的 `TOG_AUTO_EQUIP=n` 是**全队** n 件。
    // 现在两边调同一个 `next_auto_equip`，这里直接打真实上限。
    //
    // 2026-12-04：`slots.per_team` 退役，上限改成每神三槽。
    // `gear_cap_note` 因此有两种写法：默认印每神槽数，给了 `SIM_GEAR` 才印全队总量。
    //
    // "至多"两个字是装备线接通之后补的：这里是**上限**，不是开局持有量。
    // 起手张数读 `shop.start_gear`（2026-12-04 起是 1 张），其余靠房间掉落 + 淬炼升阶。
    println!(
        "单局推进 · {scope} · {shape_note} + {gear_cap_note}，\
         起手 {} 件 = shop.start_gear（其余来自房间掉落与升阶）",
        config().shop.start_gear
    );
    println!(
        "  起手香火 {}（economy.ron 的 faith.start_faith）· 敌人曲线来自 enemies.ron",
        plan.start_faith
    );
    println!("{}", "═".repeat(96));

    // `SIM_START_FAITH=n`：从指定香火起手，用来量「起手香火到底值不值得」
    // 以及「0 香火（全队 Lv1）能不能打过第 1 波」。默认走配置原值。
    let start_faith = std::env::var("SIM_START_FAITH")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(plan.start_faith);
    println!(
        "  量具开关：起手香火 {} · 神火 {flame} · 装备 {} · 战技 {} · 羁绊 +{:.0}%",
        start_faith,
        if no_gear {
            "全卸（裸装）".to_string()
        } else {
            gear_cap_note.clone()
        },
        if no_arts { "全关" } else { "开" },
        f64::from(res_pct) * 100.0
    );
    // 天赋这一行必须单独印：它是唯一一个"血线高低取决于调用者给了什么"的量具开关。
    // 与人口、羁绊不同——那两样由阵容决定，阵容写在上面那一行里。
    println!(
        "  {talent_note}{}",
        if talent_faith > 0 {
            format!(" · 每波香火 +{talent_faith}")
        } else {
            String::new()
        }
    );

    // ── ① 逐波明细（k = 1.0，配置原值）──
    let (base, outcome, retries) = sim(1.0, start_faith, !no_arts, true);
    println!();
    println!("【k = 1.00 · 配置原值】");
    println!(
        "  {:>2}  {:<8}{:>5}{:>7}{:>7}{:>7}{:>7}",
        "波", "房/波", "Lv", "香火", "我PV", "敌PV", "血线"
    );
    for (i, r) in base.iter().enumerate() {
        println!(
            "  {:>2}  {:<8}{:>5}{:>7}{:>7}{:>7}{:>7}",
            i + 1,
            format!("{}-{}/{}", r.room, r.index, r.total),
            r.level,
            r.faith,
            format!("{:.0}", r.mine),
            format!("{:.0}", r.foe),
            format!("{}{:.0}%", if r.won { "" } else { "败 " }, r.hp)
        );
    }
    // 最低血线只统计**赢的那些波**。
    //
    // 输掉的那一次血线必然是 -0%（己方全灭），把它算进来会让"通关"这一行
    // 长成"通关 · 最低血线 -0%"，读起来像自相矛盾。败仗本身由"重打 n 次"说明，
    // 它要说的是"有一次没打过"，不是"有一次打到 -0%"。
    let (lowest, lowest_at) = lowest_win(&base.iter().collect::<Vec<_>>());
    println!(
        "  → {} · 最低血线 {:.0}%（第 {} 波）· 终局 Lv{} · 香火 {}{}",
        match outcome {
            Outcome::Cleared => "通关",
            _ => "止步",
        },
        lowest,
        lowest_at,
        base.last().map_or(0, |r| r.level),
        base.last().map_or(0, |r| r.faith),
        // 重打次数必须进这一行：表里同样的"败 -0%"重复三行，
        // 不标注的话读起来像量具把同一个波记了三次。
        // 只说"重打了几次"。不写"神火用尽"：那是猜的——
        // 通关的那一局往往只用掉 1 次，而止步的那一局才刚好用尽。
        if retries > 0 {
            format!(" · 重打 {retries} 次")
        } else {
            String::new()
        }
    );

    // ── ② 难度扫描 ──
    println!();
    println!("【难度扫描】k = 敌人 PV 的整体乘数");
    println!(
        "  {:>5}  {:<10}{:>5}{:>14}{:>8}{:>6}",
        "k", "结果", "波数", "最低血线", "终局Lv", "重打"
    );
    let mut first_fail: Option<f32> = None;
    // 首次"必须烧神火"的档位。这是比血线更稳的标定点：
    // 血线是连续量，会被量具缺装备这类系统性偏差整体推移；
    // "跨没跨过重打门槛"是布尔量，偏差要被读到才能翻转它。
    let mut first_retry: Option<f32> = None;
    let mut sweet: Vec<f32> = Vec::new();
    let mut k = 0.8f32;
    while k <= 2.001 {
        let (rows, out, retried) = sim(k, plan.start_faith, !no_arts, true);
        // 只统计胜场：败仗的血线恒为 -0%，混进来会让"通关"那一格长出 -0%。
        let (low, at) = lowest_win(&rows.iter().collect::<Vec<_>>());
        let won = out == Outcome::Cleared;
        if !won && first_fail.is_none() {
            first_fail = Some(k);
        }
        if retried > 0 && first_retry.is_none() {
            first_retry = Some(k);
        }
        // "好难度"的判据：**打得完，但有一波血线掉到 60% 以下**。
        // 全程 80% 通关说明玩家没感到压力；早早全灭说明曲线断了。
        if won && low < 60.0 {
            sweet.push(k);
        }
        let verdict = if won {
            "通关".to_string()
        } else if retried > 0 {
            format!("止步·重{retried}")
        } else {
            "止步".to_string()
        };
        println!(
            "  {:>5}  {:<10}{:>5}{:>14}{:>8}{:>6}",
            format!("{k:.2}"),
            verdict,
            rows.len(),
            format!("{low:.0}%（第 {at} 波）"),
            rows.last().map_or(0, |r| r.level),
            if retried > 0 {
                retried.to_string()
            } else {
                "—".to_string()
            }
        );
        k += 0.05;
    }
    println!();
    println!("  读法：");
    // 三档分开说。原来只有"通关 ⇒ 偏松"一档，而神火落地之后
    // "通关"不再等于"轻松"——烧掉 2 点神火通关的一局，难度其实正好。
    match (outcome, retries) {
        (Outcome::Cleared, 0) => {
            println!("  · k=1.0 一次没输就通关（最低血线 {lowest:.0}%）⇒ **配置原值偏松**：");
            println!("    起手两尊裸装也能过 BOSS，幕一这一段没有咬合力。");
        }
        (Outcome::Cleared, n) => {
            println!(
                "  · k=1.0 通关，但烧了 {n} 点神火（最低血线 {lowest:.0}%）⇒ **曲线咬住了**："
            );
            println!("    容错刚好够用，再来一次未必过——这是这个版本想要的难度。");
        }
        (_, n) => {
            println!("  · k=1.0 止步（重打 {n} 次仍打不过）⇒ **配置原值偏紧**：");
            println!("    神火用完都没翻盘，说明这一段的差距超出了容错预算。");
        }
    }
    match (sweet.first(), sweet.last()) {
        (Some(a), Some(b)) => {
            println!("  · 有压力的区间：k ∈ [{a:.1}, {b:.1}]（通关但有一波低于 60%）")
        }
        _ => println!("  · **没有找到有压力的区间**：要么全程轻松，要么一崩到底，中间没有过渡"),
    }
    if let Some(k) = first_retry {
        // 这一行是标定的落点。上面那条"有压力的区间"跨了十来档，
        // 宽到无法用来定一个数；而"从哪一档开始要烧神火"只有一个答案。
        println!("  · 首次需要烧神火的档位（标定落点）：k = {k:.2}");
    }
    if let Some(k) = first_fail {
        println!("  · 首次打出 GG 的档位：k = {k:.2}");
    }

    // ── ③ 起手香火扫描 ──
    //
    // 这是**唯一不动 `enemies.ron` 的调参旋钮**：改敌人曲线会动 `docs/14` 的
    // 八流派基线，而起手香火只影响这一局的起点。上面那张表暴露的问题是
    // "前 6 波没压力、BOSS 是硬墙"，那多半是起点太高把前半段跳过去了。
    // 扫一遍就能知道降到多少才让第 3–6 波也有咬合。
    // ── ③ P0 三件套的实测量 ──
    //
    // 一次只放一个变量：基线 → 加战技 → 再加羁绊。三条补丁里
    // "2 阶补厚"不动战力（只改可达性），所以这里不出现它。
    //
    // 账面 PV 上战技是零收益（`Art::carve` 反算切出量），羁绊在第一档是 +6%。
    // 但**账面不是实战**：战技的收益靠"打够节拍"兑现，一场只打 5 下的战斗里
    // "每 4 击 ×1.8"只兑现一次、而切出是按无限场算的。
    // 那个差额就是这张表要量的东西。
    println!();
    println!("【P0 三件套的实测量】k = 1.0 · 同一套阵容，一次放一个变量");
    println!(
        "  {:<20}{:<8}{:>5}{:>18}{:>10}",
        "组别", "结局", "波数", "最低血线", "战技触发"
    );
    let groups: [(&str, bool, bool); 3] = [
        ("基线（无战技/无羁绊）", false, false),
        ("+ 战技", true, false),
        ("+ 战技 + 羁绊", true, true),
    ];
    let mut arts_rows: Option<Vec<Row>> = None;
    for (label, arts, res) in groups {
        let (rows, out, retried) = sim(1.0, start_faith, arts, res);
        let (low, at) = lowest_win(&rows.iter().collect::<Vec<_>>());
        let hits: u32 = rows.iter().flat_map(|r| r.procs.iter().copied()).sum();
        let verdict = if out == Outcome::Cleared {
            if retried > 0 {
                format!("通关·重{retried}")
            } else {
                "通关".to_string()
            }
        } else if retried > 0 {
            format!("止步·重{retried}")
        } else {
            "止步".to_string()
        };
        println!(
            "  {:<20}{:<8}{:>5}{:>18}{:>10}",
            label,
            verdict,
            rows.len(),
            format!("{low:.0}%（第 {at} 波）"),
            if arts {
                hits.to_string()
            } else {
                "—".to_string()
            }
        );
        if arts && arts_rows.is_none() {
            arts_rows = Some(rows);
        }
    }
    // 逐人触发计数：一局里"每门战技至少触发 1 次"是验收项，
    // 触发不了的战技等于卡面上写着一条不存在的规则。
    if let Some(rows) = &arts_rows {
        let mut parts: Vec<String> = Vec::new();
        for (i, st) in starters.iter().enumerate() {
            let n: u32 = rows
                .iter()
                .map(|r| r.procs.get(i).copied().unwrap_or(0))
                .sum();
            parts.push(format!("{}({}) {n} 次", st.name, st.art.name()));
        }
        println!("  · 逐人触发（战技那一组）：{}", parts.join(" · "));
    }
    let stacked: Vec<&str> = {
        let mut v: Vec<(&str, usize)> = Vec::new();
        for st in &starters {
            match v.iter_mut().find(|(id, _)| *id == st.pantheon) {
                Some((_, c)) => *c += 1,
                None => v.push((st.pantheon.as_str(), 1)),
            }
        }
        v.into_iter()
            .filter(|(_, c)| *c >= usize::from(res_threshold))
            .map(|(id, _)| id)
            .collect()
    };
    println!(
        "  · 羁绊：{}",
        if stacked.is_empty() {
            format!(
                "这套阵容凑不出（需要同属一行 ≥{res_threshold} 尊），第三行与第二行只差一个开关"
            )
        } else {
            format!(
                "{} +{:.0}%（该行每尊将战力）· 门槛 {} 尊起",
                stacked.join(" "),
                f64::from(res_pct) * 100.0,
                res_threshold
            )
        }
    );
    println!("  · 读法：战技那两行的差额是**兑现率**（账面零收益，实战有正有负）；");
    println!("    第二行与第三行的差额才是羁绊本身。两个数不要混着说。");

    println!();
    println!("【起手香火扫描】k = 1.0 固定");
    // 表头与数据行**共用同一个格式串**。
    //
    // 原来两处各写一份 `{:>10}{:>5}{:>5}{:>14}{:>8}`，列之间没有分隔符：
    // 波数是两位数、血线也是两位数时，两组数字会直接粘起来——
    // 输出里出现过 `2825%（第 15 波）`，读起来像"血线 2825%"。
    // 一份格式串写两遍，等于下一次加列时必然只改到其中一处。
    //
    // 写成宏而不是 `const &str`：`println!` 的格式参数必须是**字面量**，
    // 宏展开后正好是字面量，而 `const` 会在编译期被拒。
    macro_rules! fire_scan_fmt {
        () => {
            "  {:>10}  {:>5}  {:>6}   {}  {:>8}"
        };
    }
    println!(
        fire_scan_fmt!(),
        "起手香火", "起点", "波数", "最低血线（除 BOSS）", "终局Lv"
    );
    for start in [0u64, 500, 1000, 1500, 2000, 3000] {
        let (rows, out, retried) = sim(1.0, start, !no_arts, true);
        // 单独看 BOSS 以外的最低血线：整局最低永远是 BOSS，
        // 混在一起就看不见"前半段到底有没有压力"。
        let picked: Vec<&Row> = rows.iter().filter(|r| r.room % 5 != 0).collect();
        let (non_boss, at) = lowest_win(&picked);
        // 先拼好再传：`println!` 的格式参数里嵌 `format!` 会被 clippy 拦
        // （一层是一次分配，嵌在参数里等于在格式化过程中再格式化）。
        let verdict = format!(
            "{:.0}%（第 {at} 波）{}",
            non_boss,
            if out == Outcome::Cleared {
                " 通关".to_string()
            } else if retried > 0 {
                format!(" 止步·重{retried}")
            } else {
                " 止步".to_string()
            }
        );
        println!(
            fire_scan_fmt!(),
            start,
            rows.first().map_or(0, |r| r.level),
            rows.len(),
            verdict,
            rows.last().map_or(0, |r| r.level)
        );
    }
    println!("  · 「最低血线（除 BOSS）」才是前半段的压力。全篇最低永远是 BOSS，");
    println!("    把它算进去，前 6 波是 85% 还是 50% 在表上看不出区别。");
    println!("  · 量具已穿装备但**不含同名卡与人口扩张**：真实玩家只会更强，所以这是下界。");
    println!("{}", "═".repeat(96));
}

// ─────────────────────────────────────────────────────────────
// 人数解剖：把「少上一个人更强」拆到层
// ─────────────────────────────────────────────────────────────

/// 一场战斗的解剖结果。
///
/// # 为什么不只看血线
/// `docs/18 §6.13` 的 ② 留了一句"`SIM_UNITS=2` 比 `=3` 稳一点"，并顺手给了
/// 一个解释（集火与减员后的 DPS 衰减）。**那个解释是猜的**——血线只说"结果不同"，
/// 说不出是站位、溢出、减员时序还是判定方式造成的。这个结构把这几样摊开：
/// 溢出多少、谁先死、打到全灭还是拖到 45 秒按血量比判。
///
/// # 溢出为什么能精确算
/// 本量具**关战技、关装备**（见 [`run_units`]），所以战场上没有任何治疗源，
/// 目标血量单调下降，`hp_before` 就是上一次命中后的血量，逐击相减即精确。
/// 实机开着战技时这条会偏高：战报里的 `target_hp_left` 是**触发之前**取的，
/// 事后回血看不见。
struct Dissect {
    /// 玩家是否获胜。
    won: bool,
    /// 是否拖到 45 秒按血量比例判（而不是一方被打空）。
    timed_out: bool,
    /// 战斗实际时长（秒）。
    elapsed: f32,
    /// 我方血线（%）。
    hp: f32,
    /// 敌方血线（%）。
    foe_hp: f32,
    /// 我方打出的总伤害。
    dealt: f32,
    /// 其中"目标血不够吃"的那部分（溢出）。
    wasted: f32,
    /// 我方出手次数。
    hits: u32,
    /// 我方首次减员的时刻（秒）。
    first_death: Option<f32>,
    /// 敌方首个阵亡的时刻（秒）。
    ///
    /// 它是"集火"的直接读数：三尊集火同一个目标，首杀应该快 3 倍；
    /// 三尊各打一列，首杀会被拖到最后（三个目标同时见底）。
    foe_first_death: Option<f32>,
    /// 我方阵亡人数。
    lost: usize,
    /// 我方击杀数。
    killed: usize,
}

impl Dissect {
    /// 溢出占我方总输出的比例。
    fn waste_pct(&self) -> f32 {
        if self.dealt <= 0.0 {
            0.0
        } else {
            self.wasted / self.dealt * 100.0
        }
    }

    /// 每击平均伤害。它是溢出的直接驱动量——`n` 越大单兵越薄，每击越小。
    fn avg_hit(&self) -> f32 {
        if self.hits == 0 {
            0.0
        } else {
            self.dealt / self.hits as f32
        }
    }

    /// 一行结局：`胜 54%` / `败 0%` / `超时胜 61%`。
    fn verdict(&self) -> String {
        let tag = if self.timed_out { "超时" } else { "" };
        format!(
            "{}{} {:.0}%",
            tag,
            if self.won { "胜" } else { "败" },
            self.hp
        )
    }
}

/// 打一场并解剖。
fn dissect(units: Vec<Unit>, rules: BattleRules) -> Dissect {
    // 初始血量上限需要在移动进 `Battle` 之前抄下来：`Battle::new` 会排序并接管所有权。
    let mut hp_of: std::collections::HashMap<u32, f32> =
        units.iter().map(|u| (u.id, u.stats.max_hp)).collect();
    let mut battle = Battle::new(units, rules);
    battle.run_to_end();
    let tz = battle.rules().tick_hz.max(1.0);

    let mut dealt = 0.0f32;
    let mut wasted = 0.0f32;
    let mut hits = 0u32;
    let mut first_death: Option<f32> = None;
    let mut foe_first_death: Option<f32> = None;
    let mut lost = 0usize;
    let mut killed = 0usize;
    for ev in &battle.log {
        match ev {
            tog_core::combat::BattleEvent::Attack {
                tick,
                attacker,
                target,
                damage,
                target_hp_left,
                ..
            } => {
                let hp_before = hp_of.get(target).copied().unwrap_or(0.0);
                // 只统计己方输出（敌方 id 从 100 起，见 `probe_battle`）。
                if *attacker < 100 {
                    dealt += *damage;
                    hits += 1;
                    if *damage > hp_before {
                        wasted += *damage - hp_before;
                    }
                }
                hp_of.insert(*target, *target_hp_left);
                let _ = tick;
            }
            tog_core::combat::BattleEvent::Death { tick, side, .. } => match side {
                Side::Player => {
                    lost += 1;
                    if first_death.is_none() {
                        first_death = Some(*tick as f32 / tz);
                    }
                }
                Side::Enemy => {
                    killed += 1;
                    if foe_first_death.is_none() {
                        foe_first_death = Some(*tick as f32 / tz);
                    }
                }
            },
            // 走位不影响这一份统计（它是"打了多少"而不是"走到哪"），
            // 但**必须**显式列出而不是写 `_`：以后再加事件时，
            // 编译器会在这里提醒"这个新事件要不要算进输出"。
            tog_core::combat::BattleEvent::Advance { .. } => {}
            // 连携不改伤害，只改属性；它的效果已经体现在后续 Attack 的 damage 里。
            tog_core::combat::BattleEvent::Synergy { .. } => {}
            // 元素反应：爆发的 `amount` 是一段**独立**伤害，必须计进输出，
            // 否则"伤害总量"会比实际少一截，而 Attack 事件里看不出来
            // （它的 `damage` 不含爆发）。蒸发的收益已经折进 Attack 的
            // `damage`（走 `supp` 乘区），滋生是回血、不算输出。
            tog_core::combat::BattleEvent::Reaction {
                attacker,
                kind,
                amount,
                ..
            } => {
                if *attacker < 100 && *kind == tog_core::combat::ReactionKind::Burst {
                    dealt += *amount;
                }
            }
            tog_core::combat::BattleEvent::Timeout { .. } => {}
        }
    }

    Dissect {
        won: battle.player_won(),
        timed_out: matches!(
            battle.result,
            Some(tog_core::combat::BattleResult::Timeout(_))
        ),
        elapsed: battle.elapsed,
        hp: battle.hp_ratio(Side::Player) * 100.0,
        foe_hp: battle.hp_ratio(Side::Enemy) * 100.0,
        dealt,
        wasted,
        hits,
        first_death,
        foe_first_death,
        lost,
        killed,
    }
}

/// 按"每尊一个 (原型, PV)"造玩家队，按"三个基础向量单位"造敌人，打一场。
///
/// 敌人恒为 3 尊基础向量——这不是为了公平，是**游戏里就是这样**
/// （`state.rs::begin_battle` 用 `PowerModel::from_rules`，敌人没有原型的性格）。
/// 量具若把敌人也改成随人数分，量的就不是这个游戏了。
fn probe_battle(
    party: &[(tog_config::combat::ProtoKeyCfg, f32)],
    seats: &[(u8, u8)],
    foe_total: f32,
    level: u16,
) -> Dissect {
    let cfg = config();
    let rules = rules();
    let mut units = Vec::with_capacity(party.len() + 3);
    for (i, (proto, pv)) in party.iter().enumerate() {
        let m = cfg.combat.prototype_model(*proto).expect("原型存在");
        let (row, col) = seats[i];
        units.push(
            Unit::new(
                u32::try_from(i).unwrap_or(0) + 1,
                Side::Player,
                level,
                m.stats(*pv),
                BoardPos::new(row, col),
            )
            .with_damage_kind(m.kind()),
        );
    }
    let foe_each = foe_total / 3.0;
    let model = PowerModel::from_rules(rules);
    let foe_lv = rules
        .level
        .level_for_mult(foe_each / rules.base_stats.atk.max(1.0));
    for j in 0..3usize {
        let (row, col) = enemy_pos(j);
        units.push(Unit::new(
            u32::try_from(j).unwrap_or(0) + 100,
            Side::Enemy,
            foe_lv,
            model.stats(foe_each),
            BoardPos::new(row, col),
        ));
    }
    let mut br = rules.battle;
    // 解剖要读战报；模拟器默认关掉它是因为几十万场不读，这里只打几十场。
    br.capture_log = true;
    dissect(units, br)
}

/// 人数解剖量具。
///
/// # 它回答的问题
/// `docs/18 §6.13` 修完 `def_growth` 之后留了一句：**"2 尊仍比 3 尊稳一点"**，
/// 那是全轮唯一没收干净的东西。但 `SIM_UNITS=n` 那个开关**截断的是起手阵容**，
/// 而当时的三系 Core 分别是辅助 / 坦克 / 法师（儒·孔子 / 释·地藏 / 道·老子，
/// 这三个名字在 S1 名册里已不存在，此处保留是为了让这段对照读数仍然成立）——
/// 截到 2 尊，同时发生了两件事：
///
/// 1. 人数 3 → 2（同一份总 PV 摊给更少的人）
/// 2. 构成（辅助+坦克+法师）→（辅助+坦克），法师那份 PV 被分给了辅助与坦克
///
/// 而三个原型的「每 100 PV 换多少血」并不相同（辅助 934 / 坦克 1560 / 法师 787），
/// 所以第 2 件事会让**总血量**从 2155 涨到 2457（+14%），同时总 DPS 从 152 掉到 129。
/// 一句话：那个开关量的是"换阵容"，不是"换人数"。
///
/// 于是这个量具分成两张表：
/// - **A 表（纯几何）**：同一个原型 × n = 1..6，战技与装备全关。
///   总 PV 不变、构成不变、只有人数变。人数若真有代价，这张表会单调地掉。
/// - **B 表（复现残差）**：固定人数、换原型构成，直接看"把法师换成坦克"能不能
///   把 2 尊那一档的稳定性搬到 3 尊身上。
fn run_units() {
    use tog_config::combat::ProtoKeyCfg;
    let cfg = config();
    let rules = rules();
    let margin = cfg.enemies.curve.player_headroom as f32;
    let level = 108u16;
    let team_pv = rules.base_stats.atk * margin * rules.level.mult(level);
    // 敌人总 PV 相对我方的倍数。1.0 = 势均力敌；1.53 是幕一 BOSS 的实际比值
    // （301 / 197，见 `tog-sim run` 的第 9 波）。
    let foe_ratio = std::env::var("SIM_FOE")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(1.0);

    println!();
    println!("{}", "═".repeat(104));
    println!("人数解剖 · 同一份总 PV（{team_pv:.0}）摊给 n 尊 · Lv{level}");
    println!("  敌人恒为 3 尊基础向量，总 PV = 我方 × {foe_ratio:.2}（SIM_FOE 可改）");
    println!("  战技 / 装备全部关闭：这一层只回答「人数本身有没有代价」，不掺触发与固定加成");
    println!("{}", "═".repeat(104));

    // ── A 表：同原型 × 人数 ──
    //
    // 三个解析列（总HP / 总EHP / 总DPS）必须**平**，它们是"守恒"的直接读数；
    // 后四列才是战斗层的真实结果。解析列若不平，问题在属性层；
    // 解析列平而结果不平，问题一定在几何层（站位 / 溢出 / 减员时序 / 判定方式）。
    println!();
    println!("【A · 同原型 n 扫】人数是唯一变量");
    println!(
        "  {:<8}{:>3}{:>8}{:>9}{:>9}{:>13}{:>8}{:>7}{:>7}{:>6}",
        "原型", "n", "总HP", "总EHP", "总DPS", "结局", "溢出", "每击", "首减", "阵亡"
    );
    for key in ProtoKeyCfg::ALL {
        let m = cfg.combat.prototype_model(key).expect("原型存在");
        let hp_base = m.stats(100.0).max_hp;
        let dps_base = {
            let s = m.stats(100.0);
            let off = if s.mag > s.atk { s.mag } else { s.atk };
            s.atk_speed * off * (1.0 + s.crit_rate / 100.0 * (s.crit_dmg - 1.0))
        };
        for n in 1..=6usize {
            let each = team_pv / n as f32;
            let s = m.stats(each);
            let md = tog_core::combat::mitigation(s.def, s.pen, &rules.battle);
            let mr = tog_core::combat::mitigation(s.res, s.pen, &rules.battle);
            let ehp = s.max_hp / ((1.0 - md) * (1.0 - mr)).sqrt();
            let party: Vec<(ProtoKeyCfg, f32)> = (0..n).map(|_| (key, each)).collect();
            let d = probe_battle(&party, &PLAYER_POS, team_pv * foe_ratio, level);
            println!(
                "  {:<8}{:>3}{:>8.0}{:>9.0}{:>9.1}{:>13}{:>7.1}{:>7.0}{:>7}{:>6}",
                if n == 1 { key.name() } else { "" },
                n,
                s.max_hp * n as f32,
                ehp * n as f32,
                dps_base * each / 100.0 * n as f32,
                d.verdict(),
                d.waste_pct(),
                d.avg_hit(),
                d.first_death
                    .map_or_else(|| "—".to_string(), |t| format!("{t:.1}s")),
                format!("{}/{}", d.lost, n)
            );
        }
        let _ = hp_base;
        println!();
    }

    // ── B 表：固定人数、换构成 ──
    //
    // 这一张是给 `SIM_UNITS` 那个混淆做对照的。当时的起手是"辅助+坦克+法师"，
    // 如果把法师位换成第二个坦克，人数仍然是 3，但血量结构变了——
    // 两者一对照就能分清"2 尊更稳"到底是人数还是构成。
    let shapes: [(&str, Vec<ProtoKeyCfg>); 6] = [
        (
            "旧三系Core",
            vec![ProtoKeyCfg::Support, ProtoKeyCfg::Tank, ProtoKeyCfg::Mage],
        ),
        ("辅+坦", vec![ProtoKeyCfg::Support, ProtoKeyCfg::Tank]),
        (
            "辅+坦+坦",
            vec![ProtoKeyCfg::Support, ProtoKeyCfg::Tank, ProtoKeyCfg::Tank],
        ),
        (
            "坦×3",
            vec![ProtoKeyCfg::Tank, ProtoKeyCfg::Tank, ProtoKeyCfg::Tank],
        ),
        ("坦×2", vec![ProtoKeyCfg::Tank, ProtoKeyCfg::Tank]),
        ("坦×1", vec![ProtoKeyCfg::Tank]),
    ];
    println!("【B · 人数固定、换构成】看「把法师位换成坦克」能不能替代「少上一个人」");
    println!("  {:>10}{:>6}{:>8}", "阵容", "人数", "总HP");
    for ratio in [1.0f32, 1.2, 1.4, 1.53] {
        print!("{:>12}", format!("敌×{ratio:.2}"));
    }
    println!();
    for (name, protos) in &shapes {
        let each = team_pv / protos.len() as f32;
        let total_hp: f32 = protos
            .iter()
            .map(|k| {
                cfg.combat
                    .prototype_model(*k)
                    .expect("原型存在")
                    .stats(each)
                    .max_hp
            })
            .sum();
        print!("  {name:>10}{:>6}{:>8.0}", protos.len(), total_hp);
        for ratio in [1.0f32, 1.2, 1.4, 1.53] {
            let party: Vec<(ProtoKeyCfg, f32)> = protos.iter().map(|k| (*k, each)).collect();
            let d = probe_battle(&party, &PLAYER_POS, team_pv * ratio, level);
            print!("{:>12}", d.verdict());
        }
        println!();
    }

    // ── C 表：站位 ──
    //
    // A 表证明了解析列全平、结果却随人数掉。那说明问题不在属性层，在**几何层**。
    // 几何层只剩两个候选：溢出（已被 A 表的溢出列否掉：它随 n 变小）和
    // **伤害有没有落到同一个目标上**。这一张表把它单独拎出来：
    // 同一套人、同一份 PV、同一个敌人，只把阵位从"三列"改成"同列"。
    const SEATS_SPREAD: [(u8, u8); 3] = [(0, 0), (0, 1), (0, 2)];
    const SEATS_STACK: [(u8, u8); 3] = [(0, 0), (1, 0), (2, 0)];
    println!();
    println!("【C · 站位】同一套人、同一份 PV，只改站法（敌×{foe_ratio:.2}）");
    println!(
        "  {:<9}{:>4}{:>7}{:>11}{:>7}{:>9}{:>9}{:>7}{:>7}",
        "阵容", "站位", "总HP", "结局", "时长", "我方首减", "敌方首杀", "击杀", "敌血"
    );
    for (name, protos) in &shapes {
        let each = team_pv / protos.len() as f32;
        let party: Vec<(ProtoKeyCfg, f32)> = protos.iter().map(|k| (*k, each)).collect();
        let total_hp: f32 = protos
            .iter()
            .map(|k| {
                cfg.combat
                    .prototype_model(*k)
                    .expect("原型存在")
                    .stats(each)
                    .max_hp
            })
            .sum();
        for (label, seats) in [("三列", &SEATS_SPREAD), ("同列", &SEATS_STACK)] {
            let d = probe_battle(&party, &seats[..protos.len()], team_pv * foe_ratio, level);
            println!(
                "  {:<9}{:>4}{:>7.0}{:>11}{:>7}{:>9}{:>9}{:>7}{:>7}",
                if label == "三列" { name } else { "" },
                label,
                total_hp,
                d.verdict(),
                format!(
                    "{:.0}s{:.0}",
                    d.elapsed,
                    if d.timed_out { "超" } else { "" }
                ),
                d.first_death
                    .map_or_else(|| "—".to_string(), |t| format!("{t:.1}s")),
                d.foe_first_death
                    .map_or_else(|| "—".to_string(), |t| format!("{t:.1}s")),
                format!("{}/3", d.killed),
                format!("{:.0}%", d.foe_hp)
            );
        }
    }

    println!();
    println!("  读法：");
    println!("  · A 表三个解析列必须平——它们平了，说明「属性层守恒」这件事仍然成立；");
    println!("    此时结果若还随 n 变，原因只可能在几何层，不在数值层。");
    println!("  · 溢出 = 击杀时打在尸体上的那部分伤害。单兵越薄每击越小，溢出越少，");
    println!("    所以「人多」在溢出这一项上是**占便宜**的；它若同时更差，说明另有原因。");
    println!("  · 首减 = 我方第一个阵亡的时刻。它是「减员后 DPS 衰减」的那个时刻。");
    println!("  · B 表横行比：人数一样、构成不同的两行，差异全部来自构成；");
    println!("    竖列比：同一个阵容在四档敌人强度下的排序稳不稳。");
    println!("  · C 表只看「三列 → 同列」这一跳：敌方首杀若显著提前，说明人多的代价");
    println!("    不是「战力摊薄」，是「伤害被摊到不同目标上」——那支箭要往目标选择上射。");
    println!("{}", "═".repeat(104));
}

#[cfg(test)]
mod gap_tests {
    use super::*;

    /// 前 6 席是**历史口径**，一字都不许动。
    ///
    /// docs/09、12、14 的每一个数都建立在这 6 个坐标上：动一项，
    /// "同一套阵容为什么少上一个人更强"这类结论就失去可比性，
    /// 而输出看起来完全正常——这正是最该被断言挡住的那种错。
    #[test]
    fn 历史六席一字不动() {
        assert_eq!(
            &PLAYER_POS[..6],
            &[(0, 0), (0, 1), (0, 2), (2, 0), (2, 1), (2, 2)],
            "前 6 席是历史基线，改它等于让 docs/09、12、14 全部失效"
        );
    }

    /// 第 7–10 席必须**先补满前排再补后排**，且不许与前 6 席重合。
    ///
    /// 重合会让两尊神叠在一格上（`pick_target` 只认行/列，不看是谁），
    /// 而"第 10 个人"的边际收益会被算成"第 9 个人重复一次"。
    #[test]
    fn 后四席先补前排且不重叠() {
        for (i, a) in PLAYER_POS.iter().enumerate() {
            for b in &PLAYER_POS[i + 1..] {
                assert_ne!(a, b, "阵位 {a:?} 被两个单位共用：人口口径会算重");
            }
            assert!(a.0 < 4, "行号 {a:?} 超出本方 4 行");
            assert!(a.1 < 8, "列号 {a:?} 超出 8 列");
        }
        // 第 7–9 席（下标 6..9）落在 row 1，仍属前排；第 10 席才去后排。
        for pos in &PLAYER_POS[6..9] {
            assert!(
                pos.0 < PLAYER_FRONT_ROWS,
                "{pos:?} 是第 7–9 席，应当在补满前排之前不下后排"
            );
        }
        assert!(
            PLAYER_POS[9].0 >= PLAYER_FRONT_ROWS,
            "第 10 席应当已经落到后排"
        );
    }

    fn gods(lvs: [u16; 6]) -> [GodState; 6] {
        let mut out = [GodState { lv: 1, xp: 0.0 }; 6];
        for (slot, &lv) in out.iter_mut().zip(lvs.iter()) {
            slot.lv = lv;
        }
        out
    }

    /// 旋钮关掉时必须恒等——否则全部历史数字（docs/09、12、14）都失去可比性。
    #[test]
    fn 不限时与原始等级相同() {
        let g = gods([60, 8, 8, 8, 8, 8]);
        assert_eq!(effective_levels(&g, f64::INFINITY), [60, 8, 8, 8, 8, 8]);
    }

    /// 只压超出的那一个，其余不动。均级 60/6=10，1.5 倍即 15。
    #[test]
    fn 只压超出均级倍数的单位() {
        let g = gods([20, 8, 8, 8, 8, 8]);
        assert_eq!(effective_levels(&g, 1.5), [15, 8, 8, 8, 8, 8]);
    }

    /// 均级取**原始**等级：85/6×2 = 28.33 → 28。
    /// 若改用折算后的均级，函数会自指收敛，这条断言就是那个 bug 的探针。
    #[test]
    fn 均级按原始等级算() {
        let g = gods([60, 5, 5, 5, 5, 5]);
        assert_eq!(effective_levels(&g, 2.0)[0], 28);
    }

    /// 全员同等级时上限不该生效：人人 1 级、k=1.0 也不能把人压到 0 级。
    #[test]
    fn 全员同级时不上限也不归零() {
        let g = gods([1, 1, 1, 1, 1, 1]);
        assert_eq!(effective_levels(&g, 1.0), [1, 1, 1, 1, 1, 1]);
    }
}
