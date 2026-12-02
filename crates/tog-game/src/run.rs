//! 单局推进在游戏层的接线：把 [`tog_config::run::RunPlan`] 变成一个可玩的局。
//!
//! # 这一层负责什么、不负责什么
//! 推进的**判断**全在 `tog_core::run`（纯函数、可单测）；这里只做三件事：
//! 1. 启动时装配一次波次序列并建局（配置只在这一步被读）
//! 2. 在整备与结算两个时机，把"全队等级"这个派生量写回到每尊神身上
//! 3. 给 HUD 提供一句人话（"幕一 · 房 3/5 · 第 1/2 波"）
//!
//! # 等级为什么是派生量
//! 一局里，一尊神的等级 = **全队等级（香火折算）+ 同名卡转化来的额外等级**。
//! 它不独立存储，而是在每次结算后重算——否则"香火涨了但神没涨"和
//! "手改了等级但香火没动"这两种不一致会同时存在，而账面上都说得通。
//!
//! 这条口径还有个副作用：`=` / `Tab` 那两个调试键会被下一次结算覆盖回去。
//! 这正是想要的——调试键不该能污染真实的一局。

use bevy::prelude::*;
use tog_config::Config;
use tog_config::run::RunPlan;
use tog_core::run::{Outcome, WaveSpec};
use tog_core::{Run, rules::Rules};

use crate::board::Roster;
use crate::data::GameData;

/// 当前这一局。
#[derive(Resource)]
pub struct Session {
    /// 规则层的一局进度。
    pub run: Run,
    /// 装配好的波次序列。保留它是因为重开一局要重新建 `Run`，
    /// 而重建只该复用同一份序列——重新装配会让"重开"变成"换一局"。
    pub plan: RunPlan,
    /// 同名卡每次转化给的等级（`shop.ron` 的 `pools.same_name_levels`）。
    pub merge_levels: u16,
    /// 同名卡本局最多叠几次（`pools.same_name_max_stacks`）。叠满即觉醒。
    pub merge_max: u8,
    /// 觉醒后的面板乘区（`pools.awake_pv_mult`）。
    pub awake_mult: f32,
    /// 本局是否已经用过"背水"（首次失败补满体力）。
    ///
    /// 存在 `Session` 而不是 `Run`：这是**表现层的补偿**，不是推进规则。
    /// 放进 `Run` 会让规则层多一个只影响 UI 的字段，而规则层的每个字段
    /// 都得在单测里被证明"改了会怎样"。
    pub rallied: bool,
}

impl Session {
    /// 打出同名卡时需要的几个数。
    #[must_use]
    pub fn deploy_ctx(&self) -> crate::deploy::DeployCtx {
        crate::deploy::DeployCtx {
            level: self.run.level(),
            merge_levels: self.merge_levels,
            merge_max: self.merge_max,
            awake_mult: self.awake_mult,
        }
    }

    /// 当前该打的那一波。已结束时为 `None`。
    #[must_use]
    pub fn wave(&self) -> Option<&WaveSpec> {
        self.run.current()
    }

    /// 一句话描述当前进度：`幕一 · 房 1/5 · 第 2/3 波`。
    ///
    /// 幕由房号反推（1–5 / 6–10 / 11–15），不额外存一份 act：
    /// 房号是唯一真相，再存一个 act 就有了第二个会漂移的来源。
    #[must_use]
    pub fn progress_label(&self) -> String {
        let Some(w) = self.wave() else {
            return match self.run.outcome() {
                Outcome::Cleared => "已通关".to_string(),
                Outcome::Defeated => format!(
                    "止步 房 {} · 第 {} 波",
                    self.last_room(),
                    self.run.cleared_waves()
                ),
                Outcome::Playing => "—".to_string(),
            };
        };
        let act = act_name(w.room);
        let slot = (w.room.saturating_sub(1)) % 5 + 1;
        format!("{act} · 房 {slot}/5 · 第 {}/{} 波", w.index, w.total)
    }

    /// 已结束的局里，最后打到哪一房。
    fn last_room(&self) -> u8 {
        self.plan
            .waves
            .get(self.run.cleared_waves().saturating_sub(1))
            .map_or(1, |w| w.room)
    }

    /// 整备阶段能看到的"下一波敌情"。
    ///
    /// 已结束或没有下一波时返回 `None`。
    #[must_use]
    pub fn enemy_preview(
        &self,
        roster: &Roster,
        rules: &Rules,
        config: &Config,
    ) -> Option<EnemyPreview> {
        let wave = self.wave()?;
        // 与 `begin_battle` 同源：重打时这里显示的是折后的敌人。
        let enemy = self.run.enemy_pv().unwrap_or(wave.enemy_pv) as f32;
        let mine = team_pv(roster, rules, config);
        Some(EnemyPreview {
            enemy_pv: enemy,
            team_pv: mine,
            verdict: Verdict::of(mine, enemy),
            resonance: resonance_label(roster, config),
        })
    }
}

/// 整备阶段展示的敌情。
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyPreview {
    /// 下一波敌人总战力。
    pub enemy_pv: f32,
    /// 我方当前布阵的总战力（含装备、觉醒乘区、阵营共鸣）。
    pub team_pv: f32,
    /// 三档判定。
    pub verdict: Verdict,
    /// 生效中的阵营共鸣，形如 `共鸣 儒×2 +10%`。没有时为空串。
    pub resonance: String,
}

impl EnemyPreview {
    /// 给 HUD 的一行字。空阵容时我方 PV 是 0，判定必然"劣势"——
    /// 那是对的：空阵容上去就是输，没必要说得好听。
    #[must_use]
    pub fn label(&self) -> String {
        format!("敌 {:.0} · 我 {:.0}", self.enemy_pv, self.team_pv)
    }
}

/// 敌我战力比的三档判定。
///
/// 阈值来自 `tools/sim` 的九波实测（我方 PV ÷ 敌 PV → 战后血线），
/// 不是拍出来的：≥1.15 对应 75–82% 血线、0.85–1.15 对应 57–60%、
/// <0.85 一路掉到全灭。所以这三档说的是"**大概会打成什么样**"，
/// 而不是"你会不会输"——`enemies.ron` 的 `need` 本来偏保守，
/// 实测里幕一 BOSS 218/301 仍以 52% 血线通关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 明显优势。
    Edge,
    /// 势均力敌。
    Even,
    /// 劣势。
    Thin,
}

impl Verdict {
    /// 按战力比判档。
    #[must_use]
    pub fn of(mine: f32, enemy: f32) -> Self {
        // 敌人为 0 时按"没有敌人"处理，给优势——除零会得到 NaN，
        // 而 NaN 在两次比较里都是 false，会静默落到 `Thin` 上。
        if enemy <= 0.0 {
            return Self::Edge;
        }
        let ratio = mine / enemy;
        if ratio >= 1.15 {
            Self::Edge
        } else if ratio >= 0.85 {
            Self::Even
        } else {
            Self::Thin
        }
    }

    /// 面板上的两个字。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Edge => "优势",
            Self::Even => "苦战",
            Self::Thin => "劣势",
        }
    }
}

/// 同阵营尊数：`(阵营 id, 尊数)`，按 id 排序。
///
/// 共鸣判定只看"这个阵营场上有几尊"。**同名合并出来的那几张不算**——
/// 两张孔子合成一尊仍然是 1 尊，否则起手那对同名卡就自动满足共鸣，
/// "凑同阵营"这个决策在开局就被白送了。
#[must_use]
pub fn resonance_counts(roster: &Roster) -> Vec<(&str, usize)> {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for god in &roster.gods {
        *counts.entry(god.pantheon.id.as_str()).or_default() += 1;
    }
    counts.into_iter().collect()
}

/// 每位上阵神的战力（PV），**含阵营共鸣**。
///
/// 返回逐人的值而不是只返回总和：`begin_battle` 要按这个数分摊属性，
/// 敌情面板要显示总和。两处各算一遍的后果不是报错，是"面板说优势、打起来是劣势"。
///
/// # 为什么要除以人数
///
/// 团队战力是 `基准 × 平均倍率 × 余量`，**不随人数增长**——6 尊神与 3 尊神
/// 总战力相同，人多的那一队每人更弱。这是"人口扩张是摊薄而不是加总"的口径，
/// 也是"少一个人不是少一份战力，而是同样的战力摊得更薄"那句话的实现。
///
/// # 余量为什么读配置
///
/// 这个 `1.15` 原本在代码里写死，而 `enemies.ron` 的 `curve.player_headroom`
/// 是同一个数（那边用它算 `need` 列）。两个 1.15 相等纯属当时手抄对了——
/// 一边改一边不改，症状是"难度曲线与面板战力同时动了，但没人说得清是谁动的"。
/// 改成读配置之后，这个数只有一个来源。
#[must_use]
pub fn god_pv(roster: &Roster, rules: &Rules, config: &Config) -> Vec<f32> {
    if roster.gods.is_empty() {
        return Vec::new();
    }
    let n = roster.gods.len() as f32;
    let counts = resonance_counts(roster);
    let res = config.factions.resonance;
    let margin = config.enemies.curve.player_headroom as f32;
    roster
        .gods
        .iter()
        .map(|god| {
            let count = counts
                .iter()
                .find(|(id, _)| *id == god.pantheon.id)
                .map_or(0, |(_, c)| *c);
            let mult = tog_core::resonance_mult(count, res.threshold, res.pct);
            rules.base_stats.atk * margin * rules.level.mult(god.level) * mult / n
        })
        .collect()
}

/// 我方布阵的总战力：逐人之和。
///
/// 与 `begin_battle` 用的是**同一个函数**，所以抽到这里：
/// 整备阶段给玩家看的"我 301"，必须就是开战后真正上场的那个数。
/// 两处各写一遍的后果不是报错，而是"面板说优势、打起来是劣势"——
/// 那种错误玩家只会归因成"这游戏数值乱"。
#[must_use]
pub fn team_pv(roster: &Roster, rules: &Rules, config: &Config) -> f32 {
    god_pv(roster, rules, config).iter().sum()
}

/// 当前生效的阵营共鸣，给 HUD 的一行字：`共鸣 儒×2 +10%`。
///
/// 空串表示没有共鸣——**不写"无共鸣"**：一块常驻面板上写着"无"，
/// 玩家会以为那是一个坏掉的开关。没有就不占地方。
#[must_use]
pub fn resonance_label(roster: &Roster, config: &Config) -> String {
    let res = config.factions.resonance;
    let hits: Vec<String> = resonance_counts(roster)
        .into_iter()
        .filter(|(_, c)| *c >= usize::from(res.threshold))
        .map(|(id, c)| {
            let name = config
                .factions
                .pantheons
                .iter()
                .find(|p| p.id == id)
                .map_or(id, |p| p.name.as_str());
            format!("{name}×{c}")
        })
        .collect();
    if hits.is_empty() {
        return String::new();
    }
    format!(
        "共鸣 {} +{:.0}%",
        hits.join(" "),
        f64::from(res.pct) * 100.0
    )
}

/// 房号 → 幕名。
fn act_name(room: u8) -> &'static str {
    match room.saturating_sub(1) / 5 {
        0 => "幕一",
        1 => "幕二",
        _ => "幕三",
    }
}

/// 单局插件。
pub struct RunPlugin;

impl Plugin for RunPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, init_session)
            .add_systems(OnExit(crate::state::AppState::Reward), sync_levels);
    }
}

/// 启动：装配波次序列并建局。
///
/// 只装配**幕一**。理由见 `docs/18 §6.7`：`enemies.ron` 的完整 15 房曲线
/// 在幕间是一次 1.5 倍跳变，而玩家侧唯一的成长是香火买等级——
/// 按现有数值复算，全队拿满一局香火也追不上第 10 房的需求。
/// 幕一（100 → 301）恰好是唯一能配平的一段，也是"一个完整小局"的最小单位。
fn init_session(mut commands: Commands, data: Res<GameData>, mut roster: ResMut<Roster>) {
    let plan = data
        .config
        .run_plan(1)
        .unwrap_or_else(|e| panic!("幕一波次装配失败（检查 rooms.ron / enemies.ron）：{e}"));
    let run = build_run(&plan, &data.rules);
    let pools = &data.config.shop.pools;
    let session = Session {
        run,
        plan,
        merge_levels: pools.same_name_levels,
        merge_max: pools.same_name_max_stacks,
        awake_mult: pools.awake_pv_mult,
        rallied: false,
    };
    // 建局之后**当场**把等级写进阵容。
    //
    // 少了这一步，第一场战斗用的是 `Roster::from_config` 给的起步等级（Lv1），
    // 而 HUD 顶上写着"全队 Lv47"——玩家看到的是 47 级，打出来的是 1 级的战力，
    // 且这个错位只发生在**第一场**（第一场结算之后 `apply_levels` 就会追平），
    // 是最难被怀疑到的一类偏差：后面每一场都对得上。
    apply_levels(&mut roster, &session, &data.rules);
    println!(
        "▶ 一局开始：幕一 {} 波 · 起手香火 {} · 全队 Lv{}",
        session.plan.len(),
        session.plan.start_faith,
        session.run.level()
    );
    commands.insert_resource(session);
}

/// 用同一份序列建一个新的 [`Run`]。
///
/// 神火**从 `plan` 里取**，不在这里另加参数：一局的起点规则
/// （起手香火、起手神火）都写在装配产物上，建局函数只负责照抄。
pub fn build_run(plan: &RunPlan, rules: &Rules) -> Run {
    Run::new(plan.waves.clone(), rules.xp, &rules.level, plan.start_faith)
        .unwrap_or_else(|e| panic!("建局失败：{e}"))
        .with_flame(plan.flame)
}

/// 把全队等级同步到"香火等级 + 同名卡加成"。
///
/// 挂在 `OnExit(Reward)`：结算完成后、下一次整备开始前。
/// 这个时机是刻意的——玩家在整备阶段看到的等级、与下一场战斗实际用的等级，
/// 必须是同一个数。写在 `OnEnter(Ready)` 也行，但那会让"刚打完那一帧"的 HUD
/// 显示旧等级，而玩家正是在那一刻看战报。
fn sync_levels(data: Res<GameData>, session: Option<Res<Session>>, mut roster: ResMut<Roster>) {
    let Some(session) = session else {
        return;
    };
    apply_levels(&mut roster, &session, &data.rules);
}

/// 把 `Session` 的等级写进阵容。重开一局时也走这一条。
///
/// **`TOG_DEMO_LEVELS` 生效时它什么都不做**。那个开关的用途是"把每尊神依次
/// 摆到各质变档位，一张截图对比全部档位"——一局的等级会把它整片覆盖掉，
/// 剩下六尊同级的神，那张截图就白拍了。
pub fn apply_levels(roster: &mut Roster, session: &Session, rules: &Rules) {
    if std::env::var("TOG_DEMO_LEVELS").is_ok() {
        return;
    }
    let base = session.run.level();
    let max = rules.level.range().max;
    // 先把账本读成快照，再写回 `gods`：同一时刻既要 `&roster.gods` 又要
    // `&mut roster.gods` 编译不过，而分两段就够——账本在这一步里不会变。
    let states: Vec<_> = roster.gods.iter().map(|g| roster.state_of(g)).collect();
    for (god, state) in roster.gods.iter_mut().zip(states) {
        // 镜像同步：账本是唯一真相，`GodEntry` 上的两个字段只是给它做缓存，
        // 让战斗组装与单位牌不必每次反查哈希表。
        god.merges = state.merges();
        god.awake = state.awake;
        let merged = u16::from(god.merges) * session.merge_levels;
        god.level = base.saturating_add(merged).min(max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tog_config::Config;

    fn config() -> Config {
        Config::load_dir(&Config::default_dir()).expect("配置应能加载")
    }

    /// 造一尊用于测试的单位。等级会在 `apply_levels` 里被覆盖，这里填 1 即可。
    fn god(name: &str, row: u8, col: u8) -> crate::board::GodEntry {
        let mut g = god_of(name, "Confucian", row, col);
        g.id = 0;
        g
    }

    /// 同 [`god`]，但指定阵营——共鸣判的是阵营，夹具必须能造出"两尊同阵营"。
    fn god_of(name: &str, pantheon: &str, row: u8, col: u8) -> crate::board::GodEntry {
        let (cn, color) = match pantheon {
            "Buddhist" => ("释", Color::srgb(0.24, 0.50, 0.72)),
            "Daoist" => ("道", Color::srgb(0.82, 0.66, 0.26)),
            _ => ("儒", Color::srgb(0.78, 0.26, 0.22)),
        };
        crate::board::GodEntry {
            id: 0,
            name: name.to_string(),
            pantheon: crate::board::PantheonView {
                id: pantheon.to_string(),
                name: cn.to_string(),
                color,
            },
            proto: tog_config::combat::ProtoKeyCfg::Warrior,
            level: 1,
            merges: 0,
            awake: false,
            rank: 1,
            art: tog_core::Art::Cleave,
            row,
            col,
        }
    }

    /// 上阵等级必须等于香火折算的全队等级——否则"看到的"和"打出去的"不是同一个数。
    ///
    /// 这条守的是一个真的犯过的错：`init_session` 建完局没有把等级写进阵容，
    /// 于是那一场用的是 `Roster` 里的起步等级，而 HUD 写着香火折算的等级。
    /// 起手香火归零之后它在第一帧看不出来（两者都是 1），但第 2 波会原样复现：
    /// 结算把全队抬到 Lv19，新上阵的人却还拿 1 级。
    #[test]
    fn 上阵等级等于香火折算的全队等级() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let plan = c.run_plan(1).expect("幕一应能装配");
        let mut run = build_run(&plan, &rules);
        let start = run.level();
        assert_eq!(
            start,
            rules.level.range().min,
            "起手香火为 0：等级应当就是下限"
        );

        // 赢一波：香火进来，全队等级被抬起来——这是"起手不白送等级"之后
        // 唯一的成长来源，所以它必须真的动。
        run.settle(true);
        assert!(run.level() > start, "赢一波之后全队等级应当上涨");

        let session = Session {
            run,
            plan,
            merge_levels: c.shop.pools.same_name_levels,
            merge_max: c.shop.pools.same_name_max_stacks,
            awake_mult: c.shop.pools.awake_pv_mult,
            rallied: false,
        };
        let mut roster = Roster::empty(6);
        roster.deploy(god("孔子", 0, 2));
        roster.deploy(god("地藏", 0, 4));
        apply_levels(&mut roster, &session, &rules);
        let expect = session.run.level();
        for g in &roster.gods {
            assert_eq!(g.level, expect, "{} 的等级没跟上全队等级", g.name);
        }
        // 新上阵的人走的是 `deploy_ctx`：必须是**当前**全队等级，
        // 而不是建局那一刻的快照——那正是上面那个错的老形态。
        assert_eq!(
            session.deploy_ctx().level,
            expect,
            "出牌用的等级必须是当前全队等级"
        );
    }

    /// 同名卡的额外等级叠在香火等级之上，且不越上限。
    #[test]
    fn 同名卡等级叠在香火等级之上() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let plan = c.run_plan(1).expect("幕一应能装配");
        let step = c.shop.pools.same_name_levels;
        let session = Session {
            run: build_run(&plan, &rules),
            plan,
            merge_levels: step,
            merge_max: c.shop.pools.same_name_max_stacks,
            awake_mult: c.shop.pools.awake_pv_mult,
            rallied: false,
        };
        let base = session.run.level();

        // 进度走账本：`GodEntry::merges` 只是镜像，`apply_levels` 会用账本覆盖它。
        // 直接写镜像的测试会假通过——它验证的是"我写进去的值还在"，不是规则。
        // 直接造三尊，不走 `from_config`：起手是空棋盘（那是有意的），
        // 而这条测的是"等级怎么算"，需要一个有多尊、可比的阵容。
        let mut roster = Roster::empty(6);
        roster.deploy(god("孔子", 0, 2));
        roster.deploy(god("地藏", 0, 4));
        roster.deploy(god("老子", 1, 3));
        let max = session.merge_max;
        for _ in 0..2 {
            roster
                .book
                .record_copy(Roster::merge_key(&roster.gods[0]), max);
        }
        // 4 张 = 1 本体 + 3 次合成 = 觉醒点。
        for _ in 0..4 {
            roster
                .book
                .record_copy(Roster::merge_key(&roster.gods[1]), max);
        }
        apply_levels(&mut roster, &session, &rules);
        assert_eq!(roster.gods[0].level, base + step);
        assert_eq!(roster.gods[1].level, base + 3 * step);
        assert_eq!(roster.gods[2].level, base, "没叠卡的不该跟着涨");
        assert!(!roster.gods[0].awake, "2 次合成还没到觉醒点");
        assert!(roster.gods[1].awake, "3 次合成应当觉醒");

        // 顶到等级上限时钳住，不溢出。
        roster.book.clear();
        roster.gods[0].level = rules.level.range().max;
        apply_levels(&mut roster, &session, &rules);
        assert!(roster.gods[0].level <= rules.level.range().max);
    }

    /// 三档判定的阈值必须与 `tools/sim` 的实测对齐。
    ///
    /// 这条测试的价值不在"再算一遍除法"，而在**把 1.15 / 0.85 这两个数
    /// 钉在代码里**：它们是从九波实测反推出来的，改一个就得重跑量具，
    /// 而不是"觉得太严了顺手调松"。
    #[test]
    fn 敌情三档的阈值与实测对齐() {
        assert_eq!(Verdict::of(300.0, 218.0), Verdict::Edge, "1.38 倍 = 优势");
        assert_eq!(
            Verdict::of(115.0, 100.0),
            Verdict::Edge,
            "1.15 是优势的下沿（含）"
        );
        assert_eq!(Verdict::of(114.0, 100.0), Verdict::Even);
        assert_eq!(Verdict::of(100.0, 100.0), Verdict::Even);
        assert_eq!(Verdict::of(85.0, 100.0), Verdict::Even, "0.85 倍是苦战下沿");
        assert_eq!(Verdict::of(84.0, 100.0), Verdict::Thin);
        // 敌人为 0 不能除以 0：NaN 在两次比较里都是 false，会静默落到"劣势"。
        assert_eq!(Verdict::of(100.0, 0.0), Verdict::Edge);
    }

    /// 同阵营两尊 → 这两人各 +10%，总战力正好是"三系各一尊"的 1.1 倍。
    ///
    /// # 这条测试守的是"共鸣真的进了战力"
    ///
    /// 共鸣是这一版唯一一条**玩家看得见、但配置里只有一个数**的规则。
    /// 它有三个可能失效且都不报错的形态：
    /// ① 只写在 `factions.ron` 里，没人读（`flame` 那个洞的老形态）；
    /// ② 读了，但只进了面板 `team_pv`，开战装配没进——面板说 +10%，打起来没有；
    /// ③ 反过来：装配进了，面板没进。
    /// 这条断言同时钉住 ① 和 ②（它直接比 `god_pv` 的和），
    /// 面板与装配共用同一个函数则钉住 ③。
    #[test]
    fn 同阵营两尊吃到共鸣() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let pct = c.factions.resonance.pct;

        // 基线：三系各一尊，谁都不成共鸣。
        let mut mixed = Roster::empty(6);
        mixed.deploy(god_of("孔子", "Confucian", 0, 2));
        mixed.deploy(god_of("地藏", "Buddhist", 0, 3));
        mixed.deploy(god_of("老子", "Daoist", 0, 4));
        let base = team_pv(&mixed, &rules, &c);
        assert_eq!(resonance_label(&mixed, &c), "", "三系各一尊不该有共鸣");

        // 两尊儒 + 一尊释：儒那两尊各 ×1.1。
        let mut stacked = Roster::empty(6);
        stacked.deploy(god_of("孔子", "Confucian", 0, 2));
        stacked.deploy(god_of("荀子", "Confucian", 1, 3));
        stacked.deploy(god_of("地藏", "Buddhist", 0, 4));
        let pvs = god_pv(&stacked, &rules, &c);
        let expect = base / 3.0; // 三尊同级、同余量时每人一份
        assert!((pvs[0] - expect * (1.0 + pct)).abs() < 1e-3);
        assert!((pvs[1] - expect * (1.0 + pct)).abs() < 1e-3);
        assert!((pvs[2] - expect).abs() < 1e-3, "不同阵营的那一尊不涨");
        // 总和 = 基线 × (2×1.1 + 1) / 3
        let ratio = (2.0 * (1.0 + pct) + 1.0) / 3.0;
        assert!(
            (team_pv(&stacked, &rules, &c) - base * ratio).abs() < 1e-2,
            "共鸣没有进战力：{:.1} vs {:.1}",
            team_pv(&stacked, &rules, &c),
            base * ratio
        );
        assert_eq!(
            resonance_label(&stacked, &c),
            format!("共鸣 儒×2 +{:.0}%", pct * 100.0)
        );

        // 多凑不再叠：三尊儒 = 两尊儒的倍率，不是 1.2/1.3。
        let mut tri = Roster::empty(6);
        tri.deploy(god_of("孔子", "Confucian", 0, 2));
        tri.deploy(god_of("荀子", "Confucian", 1, 3));
        tri.deploy(god_of("周公", "Confucian", 1, 4));
        let p3 = god_pv(&tri, &rules, &c);
        assert!(
            (p3[0] - expect * (1.0 + pct)).abs() < 1e-3,
            "第三尊不再加码"
        );
    }

    /// 空阵容的战力是 0，判定必须是劣势——空盘上去就是输，没必要说得好听。
    #[test]
    fn 空阵容的战力为零() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let roster = Roster::empty(3);
        assert_eq!(team_pv(&roster, &rules, &c), 0.0);
        assert_eq!(Verdict::of(0.0, 100.0), Verdict::Thin);
    }
}
