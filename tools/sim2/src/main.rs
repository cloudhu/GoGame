// tools/sim2/src/main.rs
// 八流派成型率模拟（v2 · 只测抽卡层，不测战斗层）
//
// 为什么要单独写一个，而不是改 tools/sim：
//   tools/sim 测的是"战斗通关率"，需要敌人曲线、香火、装备、触发链。
//   但"词条池从 6 扩到 10 后成型率会掉多少"是纯组合概率问题，
//   把战斗拖进来只会让结论被别的变量污染。这里只保留抽卡层。
//
// 输出一张 9×8 矩阵：行 = 玩家锁定的主神系（含不锁定），列 = 想走的流派。
//   对角线 = "锁对了"的最优情况；非对角线 = "锁错了"的真实情况。
//   两次读数分别回答两个问题：
//     1. 对角线是否够高（流派在本阵营能否成立）
//     2. 非对角线是否接近 0（锁定是否把 8 流派变成了 8 个互斥的单阵营流派）
//
// 编译：rustc -O src/main.rs -o sim2.exe

const N_RUNS: u32 = 2000;
/// 单局词条掉落次数（对齐 tools/sim 的 12 次口径）
const DROPS: usize = 12;
/// 四选一
const DRAFT_SIZE: usize = 4;

// ══ 词条 ══════════════════════════════════════════════════

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
}

// ══ 阵营 ══════════════════════════════════════════════════

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pantheon {
    Confucian,
    Buddhist,
    Daoist,
    Aesir,
    Vanir,
    Jotunn,
    Vedic,
    NewWorld,
}

const PAN_ALL: [Pantheon; 8] = [
    Pantheon::Confucian,
    Pantheon::Buddhist,
    Pantheon::Daoist,
    Pantheon::Aesir,
    Pantheon::Vanir,
    Pantheon::Jotunn,
    Pantheon::Vedic,
    Pantheon::NewWorld,
];

impl Pantheon {
    fn name(self) -> &'static str {
        match self {
            Pantheon::Confucian => "儒",
            Pantheon::Buddhist => "释",
            Pantheon::Daoist => "道",
            Pantheon::Aesir => "阿萨",
            Pantheon::Vanir => "华纳",
            Pantheon::Jotunn => "霜巨",
            Pantheon::Vedic => "印度",
            Pantheon::NewWorld => "新大陆",
        }
    }

    /// 该阵营的"本命词条"列表。
    /// 华纳是唯一的例外：它没有专属词条（机制是阵营被动），
    /// 这里借用 供奉/备战 作为它的可抽范围，否则锁定华纳等于自我封锁。
    /// 这是模拟暴露出的一个设计缺口，见输出末尾的提示。
    fn native_tags(self) -> &'static [Tag] {
        match self {
            Pantheon::Confucian => &[Tag::Offering, Tag::Rite],
            Pantheon::Buddhist => &[Tag::Reincarnation],
            Pantheon::Daoist => &[Tag::Preparation, Tag::Alchemy],
            Pantheon::Aesir => &[Tag::Sacrifice],
            Pantheon::Vanir => &[Tag::Growth],
            Pantheon::Jotunn => &[Tag::Frostbite],
            Pantheon::Vedic => &[Tag::Epiphany],
            Pantheon::NewWorld => &[Tag::Sermon, Tag::DivineWar],
        }
    }
}

// ══ 掉落权重（对齐 config/factions.ron 的 drop_weights）═════

#[derive(Clone, Copy)]
enum RoomKind {
    Battle,
    Elite,
    Event,
    Shop,
}

fn base_weights(room: RoomKind) -> [f64; 11] {
    // 顺序：epi, of, dw, sac, re, prep, rite, alch, frost, serm, grow
    match room {
        RoomKind::Battle => [13.0, 11.0, 13.0, 7.0, 6.0, 9.0, 11.0, 8.0, 9.0, 6.0, 7.0],
        RoomKind::Elite => [9.0, 9.0, 9.0, 13.0, 11.0, 9.0, 9.0, 9.0, 7.0, 6.0, 9.0],
        RoomKind::Event => [9.0, 9.0, 9.0, 9.0, 7.0, 11.0, 9.0, 9.0, 9.0, 9.0, 10.0],
        RoomKind::Shop => [9.0, 11.0, 9.0, 7.0, 7.0, 11.0, 11.0, 11.0, 7.0, 7.0, 10.0],
    }
}

/// 15 房的掉落房序列（前 12 个与 tools/sim 口径一致，后 3 个补足全量）
const DROP_ROOMS: [RoomKind; 15] = [
    RoomKind::Battle,
    RoomKind::Battle,
    RoomKind::Elite,
    RoomKind::Shop,
    RoomKind::Battle,
    RoomKind::Battle,
    RoomKind::Elite,
    RoomKind::Event,
    RoomKind::Battle,
    RoomKind::Battle,
    RoomKind::Elite,
    RoomKind::Event,
    RoomKind::Battle,
    RoomKind::Shop,
    RoomKind::Elite,
];

/// 通用词条：只有供奉与备战。它们是"操作"（烧香、淬炼），任何神系都要做。
/// 神战不在其中——它的本命是新大陆，算通用会让"单核破顶"在锁定任意阵营时都能凑齐。
fn is_common(t: Tag) -> bool {
    matches!(t, Tag::Offering | Tag::Preparation)
}

#[derive(Clone, Copy)]
struct Cfg {
    drops: usize,
    draft: usize,
    w_primary: f64,
    /// 通用词条是否也受锁定影响（false = 永不压制）
    lock_common: bool,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            drops: DROPS,
            draft: DRAFT_SIZE,
            w_primary: 3.0,
            lock_common: true,
        }
    }
}

// ══ 阵营锁定 ══════════════════════════════════════════════

#[derive(Clone, Copy)]
struct Lock {
    primary: Option<Pantheon>,
    ally: Option<Pantheon>,
    w_primary: f64,
    w_ally: f64,
    w_other: f64,
    lock_common: bool,
}

impl Lock {
    fn none() -> Self {
        Lock {
            primary: None,
            ally: None,
            w_primary: 1.0,
            w_ally: 1.0,
            w_other: 1.0,
            lock_common: true,
        }
    }

    fn of(primary: Pantheon, ally: Option<Pantheon>, cfg: &Cfg) -> Self {
        Lock {
            primary: Some(primary),
            ally,
            w_primary: cfg.w_primary,
            w_ally: 1.5,
            w_other: 0.4,
            lock_common: cfg.lock_common,
        }
    }

    fn mult(&self, tag: Tag) -> f64 {
        let p = match self.primary {
            Some(p) => p,
            None => return 1.0,
        };
        // 通用词条不受锁定影响：它们不是信仰，是操作
        if !self.lock_common && is_common(tag) {
            return 1.0;
        }
        if p.native_tags().contains(&tag) {
            return self.w_primary;
        }
        if let Some(a) = self.ally {
            if a.native_tags().contains(&tag) {
                return self.w_ally;
            }
        }
        self.w_other
    }
}

// ══ 流派 ══════════════════════════════════════════════════

struct Loadout {
    name: &'static str,
    primary: Pantheon,
    ally: Option<Pantheon>,
    /// (词条, 需求张数)
    quota: Vec<(Tag, u8)>,
}

fn loadouts() -> Vec<Loadout> {
    vec![
        Loadout {
            name: "轮回倒转",
            primary: Pantheon::Buddhist,
            ally: Some(Pantheon::Vedic),
            quota: vec![
                (Tag::Epiphany, 3),
                (Tag::Reincarnation, 2),
                (Tag::Offering, 1),
                (Tag::Preparation, 1),
            ],
        },
        Loadout {
            name: "单核破顶",
            primary: Pantheon::NewWorld,
            ally: Some(Pantheon::Aesir),
            quota: vec![
                (Tag::DivineWar, 3),
                (Tag::Offering, 2),
                (Tag::Sacrifice, 1),
                (Tag::Preparation, 1),
            ],
        },
        Loadout {
            name: "养猪延时",
            primary: Pantheon::Daoist,
            ally: None,
            quota: vec![(Tag::Alchemy, 3), (Tag::Offering, 2)],
        },
        Loadout {
            name: "礼序大同",
            primary: Pantheon::Confucian,
            ally: None,
            quota: vec![(Tag::Rite, 3), (Tag::Offering, 2), (Tag::Epiphany, 1)],
        },
        Loadout {
            name: "英灵不灭",
            primary: Pantheon::Aesir,
            ally: Some(Pantheon::Jotunn),
            quota: vec![
                (Tag::Sacrifice, 3),
                (Tag::DivineWar, 1),
                (Tag::Preparation, 2),
            ],
        },
        Loadout {
            name: "化身千相",
            primary: Pantheon::Vedic,
            ally: None,
            quota: vec![
                (Tag::Epiphany, 3),
                (Tag::Offering, 2),
                (Tag::Reincarnation, 1),
            ],
        },
        Loadout {
            name: "霜蚀逆流",
            primary: Pantheon::Jotunn,
            ally: None,
            quota: vec![
                (Tag::Frostbite, 3),
                (Tag::DivineWar, 1),
                (Tag::Preparation, 1),
            ],
        },
        Loadout {
            name: "归化布道",
            primary: Pantheon::NewWorld,
            ally: None,
            quota: vec![
                (Tag::Sermon, 2),
                (Tag::DivineWar, 2),
                (Tag::Offering, 1),
            ],
        },
    ]
}

impl Loadout {
    fn total(&self) -> u8 {
        self.quota.iter().map(|&(_, n)| n).sum()
    }
}

// ══ RNG ═══════════════════════════════════════════════════

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

// ══ 单局 ══════════════════════════════════════════════════

struct Outcome {
    formed_at: Option<usize>,
    missing: u8,
}

fn simulate(lock: Lock, lo: &Loadout, cfg: &Cfg, rng: &mut Rng) -> Outcome {
    let mut have = [0u8; 11];

    for drop_i in 0..cfg.drops.min(DROP_ROOMS.len()) {
        let room = DROP_ROOMS[drop_i];
        let base = base_weights(room);
        let w: Vec<f64> = TAG_ALL
            .iter()
            .enumerate()
            .map(|(i, &t)| base[i] * lock.mult(t))
            .collect();
        let total: f64 = w.iter().sum();

        // N 选一，玩家挑"缺口最大"的那张
        let mut best: Option<(Tag, i32)> = None;
        for _ in 0..cfg.draft.max(1) {
            let mut r = rng.next_f64() * total;
            let mut picked = Tag::Epiphany;
            for (i, &wi) in w.iter().enumerate() {
                if r < wi {
                    picked = TAG_ALL[i];
                    break;
                }
                r -= wi;
            }
            let want = lo
                .quota
                .iter()
                .find(|(t, _)| *t == picked)
                .map(|(_, n)| *n as i32)
                .unwrap_or(0);
            let have_n = have[picked.idx()] as i32;
            let gap = want - have_n;
            if gap <= 0 {
                continue;
            }
            if best.map_or(true, |(_, g)| gap > g) {
                best = Some((picked, gap));
            }
        }
        if let Some((t, _)) = best {
            have[t.idx()] += 1;
        }

        let full = lo.quota.iter().all(|(t, n)| have[t.idx()] >= *n);
        if full {
            return Outcome {
                formed_at: Some(drop_i + 1),
                missing: 0,
            };
        }
    }

    let missing: u8 = lo
        .quota
        .iter()
        .map(|(t, n)| n.saturating_sub(have[t.idx()]))
        .sum();
    Outcome {
        formed_at: None,
        missing,
    }
}

struct Row {
    formed: f64,
    median_drop: f64,
    avg_missing: f64,
}

fn run(lock: Lock, lo: &Loadout, cfg: &Cfg, seed: u64) -> Row {
    let mut formed = 0u32;
    let mut drops: Vec<usize> = Vec::new();
    let mut missing_sum = 0u32;
    for i in 0..N_RUNS {
        let mut rng = Rng::new(seed ^ ((i as u64) << 17) ^ (i as u64 * 2654435761));
        let o = simulate(lock, lo, cfg, &mut rng);
        if let Some(d) = o.formed_at {
            formed += 1;
            drops.push(d);
        }
        missing_sum += o.missing as u32;
    }
    drops.sort_unstable();
    let median = if drops.is_empty() {
        0.0
    } else {
        drops[drops.len() / 2] as f64
    };
    Row {
        formed: 100.0 * formed as f64 / N_RUNS as f64,
        median_drop: median,
        avg_missing: missing_sum as f64 / N_RUNS as f64,
    }
}

// ══ 输出 ══════════════════════════════════════════════════

fn bar(pct: f64) -> String {
    let n = ((pct / 5.0).round() as usize).min(20);
    let mut s = String::new();
    for _ in 0..n {
        s.push('#');
    }
    while s.chars().count() < 20 {
        s.push('.');
    }
    s
}

fn print_matrix(title: &str, los: &[Loadout], cfg: &Cfg) {
    println!("\n{}", "=".repeat(112));
    println!("{}", title);
    println!("{}", "=".repeat(112));
    print!("  {:<8}", "锁定\\流派");
    for lo in los {
        print!("{:>12}", lo.name);
    }
    println!();

    let mut worst_diag = f64::MAX;
    let mut best_offdiag = 0.0f64;

    for (ri, &p) in PAN_ALL.iter().enumerate() {
        print!("  {:<10}", p.name());
        for (ci, lo) in los.iter().enumerate() {
            let ally = if lo.primary == p { lo.ally } else { None };
            let lock = Lock::of(p, ally, cfg);
            let row = run(lock, lo, cfg, 0x5EED + (ri as u64) * 31 + ci as u64);
            let mark = if lo.primary == p {
                worst_diag = worst_diag.min(row.formed);
                " *"
            } else {
                best_offdiag = best_offdiag.max(row.formed);
                "  "
            };
            print!("{:>10.1}%{}", row.formed, mark);
        }
        println!();
    }

    println!("\n  * = 对角线（锁对了阵营）");
    println!(
        "  对角线最低 {:.1}%   非对角线最高 {:.1}%",
        worst_diag, best_offdiag
    );
    if best_offdiag > worst_diag {
        println!("  !!! 非对角线高于对角线：锁错阵营也能成型，说明锁定没有真实后果");
    }
}

/// 对角线与非对角线的汇总：用于扫描配平参数
struct Spread {
    diag_min: f64,
    diag_mean: f64,
    diag_max: f64,
    off_max: f64,
}

fn spread(los: &[Loadout], cfg: &Cfg) -> Spread {
    let mut dmin = f64::MAX;
    let mut dmax = 0.0f64;
    let mut dsum = 0.0f64;
    let mut off = 0.0f64;
    for (ri, &p) in PAN_ALL.iter().enumerate() {
        for (ci, lo) in los.iter().enumerate() {
            let ally = if lo.primary == p { lo.ally } else { None };
            let lock = Lock::of(p, ally, cfg);
            let v = run(lock, lo, cfg, 0xABCD ^ ((ri as u64) << 8) ^ ci as u64).formed;
            if lo.primary == p {
                dmin = dmin.min(v);
                dmax = dmax.max(v);
                dsum += v;
            } else {
                off = off.max(v);
            }
        }
    }
    Spread {
        diag_min: dmin,
        diag_mean: dsum / los.len() as f64,
        diag_max: dmax,
        off_max: off,
    }
}

fn main() {
    println!("╔══════════════════════════════════════════════════════════════════════════════════════════════╗");
    println!("║  水浒108 · 八流派成型率模拟（抽卡层）                                                        ║");
    println!("║  每格 2000 局 · N 选一 · 挑缺口最大 · 与 config/factions.ron 同口径                          ║");
    println!("╚══════════════════════════════════════════════════════════════════════════════════════════════╝");

    let los = loadouts();
    let base = Cfg::default();

    println!("\n{}", "=".repeat(112));
    println!("① 无阵营锁定（池子 10 条全开，12 次掉落，四选一）—— 用来量化池稀释");
    println!("{}", "=".repeat(112));
    println!(
        "  {:<12} {:>10} {:>14} {:>12}",
        "流派", "成型率", "成型所需掉落", "平均缺牌"
    );
    for (i, lo) in los.iter().enumerate() {
        let r = run(Lock::none(), lo, &base, 0x1111 + i as u64);
        println!(
            "  {:<12} {:>9.1}% {:>13.1} {:>12.1}   {}",
            lo.name,
            r.formed,
            r.median_drop,
            r.avg_missing,
            bar(r.formed)
        );
    }

    let mut c_all = base;
    c_all.w_primary = 3.0;
    c_all.lock_common = true;
    print_matrix(
        "② 锁定 ×3.0，通用词条也压制（factions.ron 的原始参数）",
        &los,
        &c_all,
    );

    let mut c_keep = base;
    c_keep.w_primary = 3.0;
    c_keep.lock_common = false;
    c_keep.drops = 11;
    c_keep.draft = 3;
    print_matrix(
        "③ 修正后推荐参数：11 次掉落 / 三选一 / 锁定 ×3.0 / 通用不压制",
        &los,
        &c_keep,
    );

    println!("\n{}", "=".repeat(112));
    println!("④ 参数扫描：掉落次数 × 每房候选数（通用不锁，锁定 ×3.0）");
    println!("  目标带：对角线 55–70%（能稳定成型但不必然），非对角线 <35%（锁错要付代价）");
    println!("{}", "=".repeat(112));
    println!(
        "  {:>6} {:>6} {:>10} {:>10} {:>10} {:>12} {:>8}",
        "掉落", "候选", "对角最低", "对角均值", "对角最高", "非对角最高", "判定"
    );
    for drops in [8usize, 10, 11, 12, 14] {
        for draft in [2usize, 3, 4] {
            let mut c = base;
            c.drops = drops;
            c.draft = draft;
            c.w_primary = 3.0;
            c.lock_common = false;
            let s = spread(&los, &c);
            let ok = s.diag_min >= 45.0 && s.diag_mean <= 78.0 && s.off_max < 35.0;
            let tight = s.diag_min >= 55.0 && s.diag_max <= 72.0 && s.off_max < 35.0;
            println!(
                "  {:>6} {:>6} {:>9.1}% {:>9.1}% {:>9.1}% {:>11.1}% {:>8}",
                drops,
                draft,
                s.diag_min,
                s.diag_mean,
                s.diag_max,
                s.off_max,
                if tight {
                    "目标带"
                } else if ok {
                    "可接受"
                } else {
                    "-"
                }
            );
        }
    }

    println!("\n{}", "=".repeat(112));
    println!("⑤ 需求张数 vs 成型率（无锁定 vs 锁定×3.0 通用不锁）");
    println!("{}", "=".repeat(112));
    println!(
        "  {:<12} {:>8} {:>10} {:>14}",
        "流派", "张数", "无锁定", "锁定×3（通用不锁）"
    );
    let mut sorted: Vec<&Loadout> = los.iter().collect();
    sorted.sort_by_key(|lo| lo.total());
    for lo in sorted {
        let none = run(Lock::none(), lo, &base, 0x2222);
        let locked = run(Lock::of(lo.primary, lo.ally, &c_keep), lo, &c_keep, 0x3333);
        println!(
            "  {:<12} {:>8} {:>9.1}% {:>13.1}%",
            lo.name,
            lo.total(),
            none.formed,
            locked.formed
        );
    }

    println!("\n{}", "=".repeat(112));
    println!("判读提示：");
    println!("  1. ① 若普遍 >70%，说明成型率过高——构筑不是决策，是必然。拨杆是掉落次数，不是权重。");
    println!("  2. ② vs ③ 的差，就是「锁定压错了对象」的代价：通用词条被压制会把跨阵营流派打死。");
    println!("  3. ④ 找目标带。找不到说明需求张数与掉落次数的关系本身有问题，要改配比。");
    println!("  4. 本模拟不回答战斗层问题（Boss 硬上限是否必要），需在 tools/sim 上扩展。");
}
