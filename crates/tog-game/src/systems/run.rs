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
use tog_core::run::WaveSpec;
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
    ///
    /// # 2026-12-07 之后它不再是"实况"
    ///
    /// 地图上线后一局的形状由玩家选出来（[`crate::route`]），`plan` 退化成
    /// **默认路线**的整局序列：重启一局不重新装配，量具拿它做基线。
    /// 任何"这一局走到哪、装了几波"的问题都读 `run`，不读它。
    pub plan: RunPlan,
    /// 商店阶位每阶给的个人等级（`shop.ron` 的 `pools.rank_levels`）。
    pub rank_levels: u16,
    /// 同名卡每次转化给的等级（`shop.ron` 的 `pools.same_name_levels`）。
    pub merge_levels: u16,
    /// 同名卡本局最多叠几次（`pools.same_name_max_stacks`）。叠满即觉醒。
    pub merge_max: u8,
    /// 觉醒后的面板乘区（`pools.awake_pv_mult`）。
    pub awake_mult: f32,
    /// 累计几次合成换一张锦囊（`pools.pact_need`）。
    pub pact_need: u8,
    /// 本局是否已经用过"背水"（首次失败补满体力）。
    ///
    /// 存在 `Session` 而不是 `Run`：这是**表现层的补偿**，不是推进规则。
    /// 放进 `Run` 会让规则层多一个只影响 UI 的字段，而规则层的每个字段
    /// 都得在单测里被证明"改了会怎样"。
    pub rallied: bool,
    /// 刚打完的那一波推进到的**回合号**（1 起）。`None` = 还没打过 / 正在重打。
    ///
    /// # 为什么要存一份，而不是到用的时候再算
    ///
    /// 发自然经验的地方在 `OnExit(Reward)`，那时战斗会话（`BattleSession`）
    /// 已经被 `cleanup_battle` 删掉了，而 `Run::wave_no()` 在"房已清空、
    /// 下一房还没装进来"的那一刻会**钳在最后一波**上（`min(len)`）——
    /// 于是过地图的那一回合会静默丢掉一次经验，而症状只是"等级比表慢"。
    ///
    /// 所以回合号在**结算那一刻**（战斗会话还在、游标刚推进）记下来，
    /// 存在这里。这是"开战那一刻记死"那条原则的延续：真源取一次，
    /// 之后所有消费者读同一个数。
    pub round_no: Option<u8>,
    /// 已经发过自然经验的**最高回合号**（0 = 还没发过）。
    ///
    /// # 为什么需要它
    ///
    /// 输一波会退回本房第一波重打（`Run::settle_loss`）。重打那一场本身不发经验
    /// （`RoundOpen::Retry`），但**重打赢了之后**会照常结算下一回合——
    /// 于是"输 → 重打 → 再赢"可以让同一回合的经验发两次。
    ///
    /// 这跟"故意输换体力"是同一类漏洞：输的代价（神火、血）有限，
    /// 而收益是白拿经验。加一道"回合号只增不减"的闸之后，
    /// 重打期间经验不再增长，推进过上一次的最远点才恢复。
    pub xp_round: u8,
}

impl Session {
    /// 打出同名卡时需要的几个数。
    #[must_use]
    pub fn deploy_ctx(&self) -> crate::deploy::DeployCtx {
        crate::deploy::DeployCtx {
            faith_bonus: self.run.level(),
            rank_levels: self.rank_levels,
            merge_levels: self.merge_levels,
            merge_max: self.merge_max,
            awake_mult: self.awake_mult,
            pact_need: self.pact_need,
        }
    }

    /// 当前该打的那一波。已结束时为 `None`。
    #[must_use]
    pub fn wave(&self) -> Option<&WaveSpec> {
        self.run.current()
    }

    /// 认领这一回合的自然经验：只有**推进过上一次最远点**才发。
    ///
    /// # 为什么不是"有回合号就发"
    ///
    /// 输一波会退回本房第一波重打。重打那一场本身不发（`RoundOpen::Retry`），
    /// 但重打赢了之后会照常结算下一回合——于是"输 → 重打 → 再赢"能把同一回合的
    /// 经验领两次。这跟"故意输换体力"是同一类漏洞：代价有限，收益白拿。
    ///
    /// 抽成方法而不是写在系统里，是因为它是**规则**，而系统里那一份没法单测
    /// （`grant_stamina` 要整套 Bevy 资源）。规则错在这里的症状是"某些局升级特别快"，
    /// 归因不到任何一处。
    pub fn claim_round(&mut self) -> Option<u8> {
        let round = self.round_no.filter(|&r| r > self.xp_round)?;
        self.xp_round = round;
        Some(round)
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
        // 敌方五行与 `begin_battle` 同一个来源（`enemies.ron` 按房打标签）。
        // 面板与实战各查一次是安全的：它们是同一次纯函数查询，
        // 不像"面板按公式算、实战按另一条公式算"那样会分叉。
        let enemy_element = config.enemies.room_element(wave.room);
        Some(EnemyPreview {
            enemy_pv: enemy,
            team_pv: mine,
            verdict: Verdict::of(mine, enemy),
            resonance: resonance_label(roster, config),
            element: enemy_element,
            counter: counter_label(roster, enemy_element, config, rules),
        })
    }
}

/// 相克提示：我方哪几行在吃加成 / 吃亏。
///
/// # 为什么必须显示出来
///
/// 相克是 ±15% 的乘区，作用在每一次出手上，但它在战斗里**没有单独的提示**——
/// 玩家看到的是血条掉得快一点或慢一点，而那个差别要跨好几场才能察觉。
/// 面板上不写这一行，相克就退化成一个"配了但玩家学不会"的机制，
/// 而"配了没人读"正是这一版被反复咬的那类洞。
///
/// 只列**已上阵**的行：手里没有木行牌的时候写"木 +15%"是在教玩家
/// 去打一场他打不了的仗。没有相克关系（同属性、或敌人无五行）时返回空串，
/// 调用方整行不显示——常驻面板上写"无相克"会让人以为那是个坏掉的开关。
///
/// 数值用 `rules.battle.elements`，与 `combat::element_mult` 同源：
/// 这里写死 15% 而配置改成 20% 的话，面板会长期撒谎而测试不会红。
fn counter_label(
    roster: &Roster,
    enemy: Option<tog_core::Element>,
    config: &Config,
    rules: &Rules,
) -> String {
    let Some(enemy) = enemy else {
        return String::new();
    };
    let el = &rules.battle.elements;
    let mut seen: Vec<&str> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    for god in &roster.gods {
        let id = god.pantheon.id.as_str();
        // 同一行站三尊只写一次：面板要回答"我这套阵容克不克他"，
        // 不是"我有几个单位在克他"——后者是战力面板的事。
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let Some(mine) = config.factions.element_of(id) else {
            continue;
        };
        let name = config
            .factions
            .pantheons
            .iter()
            .find(|p| p.id == id)
            .map_or(id, |p| p.name.as_str());
        if mine.beats() == enemy {
            parts.push(format!("{name}+{:.0}%", (el.advantage - 1.0) * 100.0));
        } else if enemy.beats() == mine {
            parts.push(format!("{name}-{:.0}%", (1.0 - el.disadvantage) * 100.0));
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    format!("相克 {}", parts.join(" "))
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
    /// 生效中的五行羁绊，形如 `羁绊 金×3 +6%`。没有时为空串。
    pub resonance: String,
    /// 敌方五行。`None` = 这一房没有敌人（或没打标签）。
    pub element: Option<tog_core::Element>,
    /// 相克提示，形如 `相克 木+15% 水-10%`（**我方伤害**的增减）。
    ///
    /// 只列已上阵的行；没有相克关系时为空串，调用方整行不显示。
    pub counter: String,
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
/// 两张关胜合成一尊仍然是 1 尊，否则起手那对同名卡就自动满足共鸣，
/// "凑同阵营"这个决策在开局就被白送了。
#[must_use]
pub fn resonance_counts(roster: &Roster) -> Vec<(&str, usize)> {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for god in &roster.gods {
        // 【S2】中立「江湖客」不计数。它若计入，会有两个后果，
        // 而且都不会报错：
        //   ① 场上 3 尊江湖客会凑出一个叫 "Neutral" 的"行"，
        //      `resonance_label` 查不到对应的行名，HUD 上出现 `Neutral×3 +6%`；
        //   ② 更强的一条：玩家可以拿 8 张中立凑满羁绊，五行的"凑同行"
        //      被完全绕开——骨架塌掉，但进度条照涨。
        // 过滤放在这里而不是在 `god_pv` 里，是因为**计数**是唯一的真相源：
        // 面板、战斗、相克提示都读它。在消费端各过滤一次，迟早漏一处。
        if god.pantheon.is_neutral {
            continue;
        }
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
    let tiers = resonance_tiers(config);
    let margin = config.enemies.curve.player_headroom as f32;
    roster
        .gods
        .iter()
        .map(|god| {
            // 【S2】中立「江湖客」：借势。
            //
            // 取**全场最高一行**的尊数去查羁绊表，而不是 0、也不是自己的尊数
            // （它自己根本不进 `counts`）。这样它在任何阵容里的表现都等于
            // "换成一张同阶同行卡，但不推进档位"：
            //   · 场上最高一行 3 尊（+6%）→ 它也 +6%，此时与同行卡完全等价；
            //   · 场上最高一行 5 尊（+12%）→ 它也 +12%，仍不落后；
            //   · 场上一行都凑不够 3 尊 → 它 +0%，纯白板。
            //
            // 第三条是它的代价，也是"江湖客必须投靠山寨"的机制形态：
            // 全中立阵容会集体退化成白板，所以它永远不能自成一派。
            //
            // 为什么不是"取自己的 0 档 + 固定补偿数值"：那会变成一张
            // 与阵容无关的万能卡，买它就对了，没有决策；而"借势"让它的价值
            // **取决于你把五行阵容搭得多好**——阵容本身成了它的强度来源。
            let mult = if god.pantheon.is_neutral {
                let best = counts.iter().map(|(_, c)| *c).max().unwrap_or(0);
                tog_core::resonance_mult(best, &tiers)
            } else {
                let count = counts
                    .iter()
                    .find(|(id, _)| *id == god.pantheon.id)
                    .map_or(0, |(_, c)| *c);
                tog_core::resonance_mult(count, &tiers)
            };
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

/// 由「整队战力」反查等价的棋手等级。这是 [`team_pv`] 的逆函数。
///
/// ```text
/// team_pv = base.atk × margin × mult(Lv) × 共鸣
/// ⇒ mult  = pv / (base.atk × margin)
/// ⇒ Lv    = level_for_mult(mult)
/// ```
///
/// # 敌方等级为什么必须走这里（2026-12-08 用户报的 bug）
///
/// 敌方等级原来按「**单兵**战力 ÷ 基准攻击」反查，而玩家侧的等级是按
/// **整队**战力定的（`god_pv` 会把整队 PV 摊到 n 尊身上）。两个口径差一个 n：
/// 房 1 的敌人整队 110、单兵 37，反查出来 `0.37 < 1.0`，被夹成 **Lv1**；
/// 而玩家那尊写着 Lv18。玩家读到的是「Lv1 弓手打赢我 Lv18」——
/// 等级是玩家唯一能横向比较的数，两侧不是同一把尺子，它就只是一串噪声。
///
/// 换成整队口径之后，同一波敌人写 Lv3、玩家写 Lv3，输赢与数字同向。
///
/// # 为什么不含共鸣
/// 共鸣是玩家阵容挣来的加成（`resonance_mult`）。把它折进敌人的等级，
/// 会让同一个敌人随玩家的阵容换一个 Lv——那是第二个真源。
/// 敌人写的是「不考虑你凑了几行，这一队的战力相当于几级」。
#[must_use]
pub fn level_of_team_pv(pv: f32, rules: &Rules, config: &Config) -> u16 {
    let margin = config.enemies.curve.player_headroom as f32;
    let anchor = (rules.base_stats.atk * margin).max(f32::EPSILON);
    rules.level.level_for_mult((pv / anchor).max(0.0))
}

/// 一尊神带进战斗的词条。
///
/// # 两条来源
///
/// 1. **本命词条**：所属五行的本命（`FactionsFile::native_tag`）。
///    这是"你是哪一行的人"，与卡面上「词条 X」那一行同源。
/// 2. **相生词条**：Lv100 解锁第二槽（`Grades::tag_slots`），
///    取**你所生那一行**的本命词条（金→水、水→木…，见 `generates`）。
///
/// 第二条是 2026-12-07 新增的：`dual_resonance` 表原本只有卡面显示、
/// 没有战斗结算（`factions.ron` 里那五条"未接线"的说明）。把"相生"
/// 落成"多一条词条"，它第一次有了可玩的手感——而且是**乘法**：
/// 两行的链能接在一起，单行阵容接不上。
///
/// # 为什么在这里折，而不是存在 `God` 上
///
/// 词条槽数取决于等级（Lv100 解锁第二槽），而等级是**派生量**
/// （`rgod.rs` 的口径：全队等级随香火变）。把结果存进 `God` 就得在
/// 每次等级变化后重算一遍，而漏算一处的症状是"升到 100 级了但没有第二词条"，
/// 不会报错。现算只花几次查表。
#[must_use]
pub fn god_def<'a>(config: &'a Config, name: &str) -> Option<&'a tog_config::factions::GodCfg> {
    config
        .factions
        .pantheons
        .iter()
        .flat_map(|p| p.gods.iter())
        .find(|g| g.name == name)
}

/// 一尊神带进战斗的词条。
///
/// 见上面的长注释。`GodEntry` 只带"上阵那一刻的镜像"（名字/原型/等级/阵位），
/// 定位与词条这类**配置身份**按名字回查一次——名字在 108 名册里唯一，
/// 而给 `GodEntry` 加字段会逼着十几处测试夹具一起改，
/// 那些夹具与本机制毫无关系。
#[must_use]
pub fn god_tags(
    god: &crate::board::GodEntry,
    rules: &Rules,
    config: &Config,
) -> Vec<tog_core::TagSlot> {
    let mut out = Vec::new();
    let factions = &config.factions;
    // `GodEntry` 带的是 `PantheonView`（id/名/色/中立），而 `native_tag`
    // 要的是配置里的 `PantheonCfg`。按 id 回查一次：id 是稳定标识，
    // 名字在改名册时可能变。
    let Some(pantheon) = factions.pantheons.iter().find(|p| p.id == god.pantheon.id) else {
        return out;
    };
    let Some(primary) = factions.native_tag(pantheon) else {
        return out;
    };
    push_tag(&mut out, &primary.id, rules, config);
    if rules.grades.tag_slots(god.level) >= 2
        && let Some(next) = factions.generates(&god.pantheon.id)
        && let Some(partner) = factions.pantheons.iter().find(|p| p.id == next)
        && let Some(second) = factions.native_tag(partner)
        && second.id != primary.id
    {
        push_tag(&mut out, &second.id, rules, config);
    }
    out
}

/// 把一条词条折成槽位。查不到（id 拼错、规则缺失）时**静默丢弃**：
/// 配置校验已经在加载期拦过一遍，这里再 panic 只会把"少一条词条"
/// 升级成"开战时闪退"，而归因信息只剩一行 backtrace。
fn push_tag(out: &mut Vec<tog_core::TagSlot>, id: &str, rules: &Rules, config: &Config) {
    let Some(cfg) = config.factions.tag(id) else {
        return;
    };
    let Some(tag) = tog_config::factions::tag_of(id) else {
        return;
    };
    if let Some(slot) = rules.synergy.slot(tag, cfg.max_stack) {
        out.push(slot);
    }
}

/// 五行羁绊的档位表，折成规则层要的 `(人数, 加成)`。
///
/// 每次都现折而不是缓存：5 个元组的折算是纳秒级，而"缓存一份、配置改了忘更新"
/// 会让面板与战斗用两套数——那种错不会报错，只会让 HUD 的数字对不上实际血量。
#[must_use]
fn resonance_tiers(config: &Config) -> Vec<(u8, f32)> {
    config
        .factions
        .resonance
        .tiers
        .iter()
        .map(|t| (t.count, t.pct))
        .collect()
}

/// 当前生效的五行羁绊，给 HUD 的一行字：`羁绊 金×3 +6%`。
///
/// 【S1】从"单档"改成"三档"，所以一行字里可能出现多行并列：
/// `羁绊 金×3 +6% 水×5 +12%`。每一行显示**它自己达成的那一档**，
/// 而不是全队统一一个百分比——三档之后"全队一个数"已经是错的。
///
/// 空串表示没有羁绊——**不写"无羁绊"**：一块常驻面板上写着"无"，
/// 玩家会以为那是一个坏掉的开关。没有就不占地方。
#[must_use]
pub fn resonance_label(roster: &Roster, config: &Config) -> String {
    let tiers = resonance_tiers(config);
    let hits: Vec<String> = resonance_counts(roster)
        .into_iter()
        .filter_map(|(id, c)| {
            // 未达第一档就整条不显示：显示"金×2 +0%"只会让人以为系统坏了。
            let mult = tog_core::resonance_mult(c, &tiers);
            if (mult - 1.0).abs() < 1e-6 {
                return None;
            }
            let name = config
                .factions
                .pantheons
                .iter()
                .find(|p| p.id == id)
                .map_or(id, |p| p.name.as_str());
            Some(format!("{name}×{c} +{:.0}%", (mult - 1.0) * 100.0))
        })
        .collect();
    if hits.is_empty() {
        return String::new();
    }
    format!("羁绊 {}", hits.join(" "))
}

/// 单局插件。
pub struct RunPlugin;

impl Plugin for RunPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, init_session)
            .add_systems(OnExit(crate::state::AppState::Reward), sync_levels);
    }
}

/// 启动：建一张地图、只装配第一站、建局。
///
/// # 2026-12-03：从「只装幕一」改成 `full_run()`，2026-12-07 再改成「只装第一站」
///
/// 第一次改的理由记在 `docs/18 §6.7`：`enemies.ron` 的完整 15 房曲线在幕间
/// 是一次跳变，而幕一（100 → 301）恰好是当时唯一能配平的一段。
/// 那个判断依赖"玩家侧只有香火一条成长线"，装备线接通后它不再成立，
/// 于是把三幕都装了进来。
///
/// 第二次改的理由不同：三幕装了，但**一局的形状在开跑那一刻就定死了**——
/// `full_run()` 把 27 波一次装完，玩家从来没有面对过一张图。
/// 现在 [`crate::route::blank_run`] 只建一个空气的局，
/// [`crate::route::resolve_first`] 装第一站，其余十一站由玩家在图上选。
///
/// # 为什么 `plan` 还留着
///
/// 它是**默认路线**的整局序列，两处还要用：重启一局时不能重新装配
/// （那会让"重开可能换一局"），以及量具拿它做基线。
/// 但产线的进度、波次、通关判定一律读 `run`——`plan` 不再被当成实况。
fn init_session(
    mut commands: Commands,
    data: Res<GameData>,
    pilot: Res<crate::pilot::Pilot>,
    mut roster: ResMut<Roster>,
    mut route: ResMut<crate::route::Route>,
) {
    let plan = data
        .config
        .full_run()
        .unwrap_or_else(|e| panic!("波次装配失败（检查 rooms.ron / enemies.ron）：{e}"));
    // 地图从第一幕第一位次起。**先定路线再建局**：`blank_run` 要读
    // `config.rooms.life.max`，而"第一条路装哪一段"由路线决定——
    // 反过来的话，建出来的局会是一张没有波次的空图。
    *route = crate::route::Route::start(&data.config);
    let mut run = crate::route::blank_run(&plan, &data.config, &data.rules);
    // 棋手对神火上限的修正（穿越者 +1）在建局之后落进去。
    //
    // 为什么不改 `plan.flame_cap`：`plan` 是**这一局的地图**，它回答"这局有多难"；
    // 棋手回答"谁在下"。把两者揉在一起，"同一张图换个人下"就再也测不出来了。
    //
    // 只在真的改了数时才打一行：其余四位棋手不碰神火，基线局的日志
    // 必须与本轮之前逐字一致，否则"读数没变"就不可证明了。
    let (f0, f1) = pilot.apply_flame_max(&mut run, &data.config);
    if f1 != f0 {
        println!("棋手·{}：神火上限 {f0} → {f1}", pilot.name(&data.config));
    }
    // 第一站装进来。三幕首位都是固定战斗房，所以开局**没有选择**可做——
    // 玩家第一步是布阵，不是选路。装完指针就停在第二位，那也是地图第一次出现的地方。
    let first = crate::route::resolve_first(&data.config, &mut run, &mut route);
    let pools = &data.config.shop.pools;
    let session = Session {
        run,
        plan,
        rank_levels: pools.rank_levels,
        merge_levels: pools.same_name_levels,
        merge_max: pools.same_name_max_stacks,
        awake_mult: pools.awake_pv_mult,
        pact_need: pools.pact_need,
        rallied: false,
        round_no: None,
        xp_round: 0,
    };
    // 建局之后**当场**把等级写进阵容。
    //
    // 少了这一步，第一场战斗用的是 `Roster::from_config` 给的起步等级（Lv1），
    // 而 HUD 顶上写着"全队 Lv47"——玩家看到的是 47 级，打出来的是 1 级的战力，
    // 且这个错位只发生在**第一场**（第一场结算之后 `apply_levels` 就会追平），
    // 是最难被怀疑到的一类偏差：后面每一场都对得上。
    apply_levels(&mut roster, &session, &data.rules);
    println!(
        "▶ 一局开始：第 1 站 {} 波 · 三幕共 {} 波（{} 房）· 起手香火 {} · 全队 +{} 级· 棋手血 {}",
        first,
        session.plan.len(),
        session.plan.rooms().len(),
        session.plan.start_faith,
        session.run.level(),
        session.run.life()
    );
    // 香火是自动进度（非钱包），原理不说玩家就只会盯着数字发呆：
    // 打赢波次会给香火、什一税每波 extras、香火牌一次性 +800、满火添薪折香火；
    // 香火每 /12 折算一级全队加成。个人等级靠买高阶牌与同名卡合成，那才是他能操作的。
    println!(
        "▶ 等级口径：英雄等级 = 个人（阶位×{} + 合成×{}）+ 香火全队加成；\
         香火 /{} 折一级，靠打赢波次、什一税、香火牌、满火添薪累积",
        session.rank_levels, session.merge_levels, data.config.grades.level.faith_bonus_divisor,
    );
    commands.insert_resource(session);
}

/// 用**默认路线**的整局序列建一个新的 [`Run`]。只给夹具用。
///
/// 产线不再走这里：一局的形状由玩家在地图上选出来（[`crate::route::blank_run`]），
/// 整局一次装完等于"路线在开跑那一刻就定死了"——而那正是地图要修的那件事。
/// 夹具还需要它：拿它当基线，才能钉住"逐位装配与整局装配一致"。
#[cfg(test)]
pub fn build_run(plan: &RunPlan, rules: &Rules) -> Run {
    Run::new(plan.waves.clone(), rules.xp, &rules.level, plan.start_faith)
        .unwrap_or_else(|e| panic!("建局失败：{e}"))
        .with_flame(plan.flame)
        // 上限单独设：`with_flame` 会把上限也设成起手值，
        // 而"神火能靠薪火涨上去"正是这一轮加的东西。
        .with_flame_cap(plan.flame_cap)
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
    // 香火加成是全队普涨的那一份；个人等级（阶位 + 合成）才是玩家挣来的。
    // 两者分开相加，合成的 24 级才不会被"新买的也白拿 19 级"稀释掉。
    let faith = session.run.level();
    let max = rules.level.range().max;
    // 先把账本读成快照，再写回 `gods`：同一时刻既要 `&roster.gods` 又要
    // `&mut roster.gods` 编译不过，而分两段就够——账本在这一步里不会变。
    let states: Vec<_> = roster.gods.iter().map(|g| roster.state_of(g)).collect();
    for (god, state) in roster.gods.iter_mut().zip(states) {
        // 镜像同步：账本是唯一真相，`GodEntry` 上的两个字段只是给它做缓存，
        // 让战斗组装与单位牌不必每次反查哈希表。
        god.merges = state.merges();
        god.awake = state.awake;
        let own = tog_core::personal_level(
            god.rank,
            god.merges,
            session.rank_levels,
            session.merge_levels,
        );
        god.level = faith.saturating_add(own).min(max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tog_config::Config;

    fn config() -> Config {
        Config::load_dir(&Config::default_dir()).expect("配置应能加载")
    }

    /// 造一个"刚开一局"的 [`Session`]，供只关心回合号/经验闸门的测试用。
    ///
    /// 不复用 `init_session`：它是 Bevy 系统，要 `Commands` 与整套资源。
    /// 这里只要一个结构体，装配细节（波次、地图第一站）都不影响被测的那两个字段。
    fn session_of(c: &Config) -> crate::run::Session {
        let plan = c.full_run().expect("波次装配应成功");
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let run = crate::route::blank_run(&plan, c, &rules);
        let pools = &c.shop.pools;
        crate::run::Session {
            run,
            plan,
            rank_levels: pools.rank_levels,
            merge_levels: pools.same_name_levels,
            merge_max: pools.same_name_max_stacks,
            awake_mult: pools.awake_pv_mult,
            pact_need: pools.pact_need,
            rallied: false,
            round_no: None,
            xp_round: 0,
        }
    }

    /// 同一回合只发一次经验：重打期间冻结，推进过最远点才恢复。
    ///
    /// 这条钉的是"输 → 重打 → 再赢"不能刷经验。它不是假想漏洞：
    /// 实机日志里出现过同一回合号连续两次 +1，才加的这道闸。
    #[test]
    fn 回合经验只发一次且重打期间冻结() {
        let c = config();
        let mut s = session_of(&c);

        // 还没打过任何一波：没有回合号可领。
        assert_eq!(s.claim_round(), None, "开局不该发经验");
        assert_eq!(s.xp_round, 0);

        // 打完第 1 波，推进到第 2 回合。
        s.round_no = Some(2);
        assert_eq!(s.claim_round(), Some(2), "第一次推进照常发");
        assert_eq!(s.claim_round(), None, "同一回合号不许领第二次");

        // 打完第 2 波推进到第 3 回合。
        s.round_no = Some(3);
        assert_eq!(s.claim_round(), Some(3));

        // 输掉第 3 波：`settle_battle` 写 `None`，不领。
        s.round_no = None;
        assert_eq!(s.claim_round(), None, "重打那一场不发");

        // 重打赢了，又回到第 4 回合？不——重打的是同一波，推进后仍是 4。
        // 这里造的是"赢回上一次已领过的回合号"，必须被挡住。
        s.round_no = Some(3);
        assert_eq!(s.claim_round(), None, "回头重打已领过的回合不许再发");

        // 真推进过最远点才恢复。
        s.round_no = Some(4);
        assert_eq!(s.claim_round(), Some(4), "推进过最远点之后恢复发放");
        assert_eq!(s.xp_round, 4);
    }

    /// 造一尊用于测试的单位。等级会在 `apply_levels` 里被覆盖，这里填 1 即可。
    fn god(name: &str, row: u8, col: u8) -> crate::board::GodEntry {
        let mut g = god_of(name, "Metal", row, col);
        g.id = 0;
        g
    }

    /// 同 [`god`]，但指定**行**——羁绊判的是行，夹具必须能造出"同一行三尊"。
    ///
    /// 颜色取 [`crate::board::pantheon_color`]，不在这里另抄一份：
    /// 抄一份的后果是相克/羁绊测试与卡面配色各说各话，而两边都不会报错。
    fn god_of(name: &str, element: &str, row: u8, col: u8) -> crate::board::GodEntry {
        let cn = match element {
            "Wood" => "木",
            "Water" => "水",
            "Fire" => "火",
            "Earth" => "土",
            _ => "金",
        };
        let color = crate::board::pantheon_color(element);
        crate::board::GodEntry {
            id: 0,
            name: name.to_string(),
            pantheon: crate::board::PantheonView {
                id: element.to_string(),
                name: cn.to_string(),
                color,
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
            is_core: false,
        }
    }

    /// 造一尊中立「江湖客」。
    ///
    /// 走的是**真配置的开关**（`pantheon.is_neutral = true`），
    /// 不是"随便给个 element 再假装它是中立"：
    /// 后者测不到 `element_of` 返回 `None` 那条路径，
    /// 而"中立不吃相克"恰恰完全依赖那一条。
    fn guest_of(name: &str, row: u8, col: u8) -> crate::board::GodEntry {
        let mut g = god_of(name, "Neutral", row, col);
        g.pantheon.is_neutral = true;
        g
    }

    /// 中立「江湖客」：不凑羁绊、不推进档位。
    ///
    /// # 这三条机制为什么必须分开测
    ///
    /// 设计上中立同时满足"不计入"与"吃最高档"，这两句听起来像同一件事，
    /// 实现却是两段代码（`resonance_counts` 过滤 / `god_pv` 取 max）。
    /// 只测其中一段，另一段可以整段删掉而不红——而删掉任意一段的后果都是
    /// 骨架塌掉：删过滤 → 8 张中立能凑满羁绊；删 max → 中立在中后期是白板。
    #[test]
    fn 中立不凑羁绊也不推进档位() {
        let c = config();
        let t1 = c.factions.resonance.tiers[0].pct;

        // ① 三尊中立：不该存在任何"行"。
        // 若 `resonance_counts` 没过滤，这里会得到一个 key 为 Neutral 的条目，
        // 而面板会写出 `Neutral×3 +6%`——一个玩家永远无法理解的行名。
        let mut all_guest = Roster::empty(6);
        all_guest.deploy(guest_of("晁盖", 0, 2));
        all_guest.deploy(guest_of("王伦", 0, 3));
        all_guest.deploy(guest_of("洪教头", 0, 4));
        assert!(
            resonance_counts(&all_guest).is_empty(),
            "三尊中立凑出了一个不存在的行：{:?}",
            resonance_counts(&all_guest)
        );
        assert_eq!(
            resonance_label(&all_guest, &c),
            "",
            "中立不该出现在羁绊行里"
        );

        // ② 三金 + 三中立：金仍是 ×3。
        // 这一条挡的是"中立计了数但面板没显示"的中间态：
        // 那会让金悄悄变成 6 尊（越过第二档门槛 5），而 HUD 写着 ×3。
        let mut mixed = Roster::empty(6);
        mixed.deploy(god_of("关胜", "Metal", 0, 2));
        mixed.deploy(god_of("秦明", "Metal", 0, 3));
        mixed.deploy(god_of("张清", "Metal", 1, 3));
        mixed.deploy(guest_of("晁盖", 0, 4));
        mixed.deploy(guest_of("王伦", 0, 5));
        mixed.deploy(guest_of("洪教头", 1, 5));
        assert_eq!(
            resonance_label(&mixed, &c),
            format!("羁绊 金×3 +{:.0}%", t1 * 100.0),
            "中立把金的尊数推高了——五行的『凑同行』被绕开"
        );
    }

    /// 中立「借势」：按**全场最高一行**吃加成，自己不计入。
    ///
    /// 三个档位各测一次，因为三段分支都要能被单独证红：
    ///   3 尊（第一档）→ 与金同酬；一行都不到 3 → 白板；5 尊（第二档）→ 跟到 12%。
    #[test]
    fn 中立借势吃全场最高一档() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");

        // ① 3 金 + 1 木（无羁绊的木，作对照）
        let mut a = Roster::empty(6);
        a.deploy(god_of("关胜", "Metal", 0, 2));
        a.deploy(god_of("秦明", "Metal", 0, 3));
        a.deploy(god_of("张清", "Metal", 1, 3));
        a.deploy(god_of("吴用", "Wood", 0, 4));
        let pv_a = god_pv(&a, &rules, &c);

        // ② 3 金 + 1 客：客应与金那三尊同酬
        let mut b = Roster::empty(6);
        b.deploy(god_of("关胜", "Metal", 0, 2));
        b.deploy(god_of("秦明", "Metal", 0, 3));
        b.deploy(god_of("张清", "Metal", 1, 3));
        b.deploy(guest_of("晁盖", 0, 4));
        let pv_b = god_pv(&b, &rules, &c);

        assert!(
            (pv_b[3] - pv_a[0]).abs() < 1e-3,
            "客没借到第一档：{:.2} vs 金行的 {:.2}",
            pv_b[3],
            pv_a[0]
        );
        // 证红用：若客完全不吃羁绊，它会与①里的木一样弱（pv_b[3] == pv_a[3]）。
        assert!(
            pv_b[3] > pv_a[3] + 1e-3,
            "借势没生效：客 {:.2} 与一个不相干的行 {:.2} 同酬",
            pv_b[3],
            pv_a[3]
        );

        // ③ 一行都不够 3 尊 → 客是白板（与不相干的行同酬）。
        // 这是它的代价，也是"江湖客必须投靠山寨"：全中立阵容集体退化成白板。
        let mut d = Roster::empty(6);
        d.deploy(god_of("关胜", "Metal", 0, 2));
        d.deploy(god_of("秦明", "Metal", 0, 3));
        d.deploy(god_of("宋江", "Water", 0, 4));
        d.deploy(guest_of("晁盖", 0, 5));
        let pv_d = god_pv(&d, &rules, &c);
        assert!(
            (pv_d[2] - pv_d[3]).abs() < 1e-3,
            "场上无羁绊时客应为白板：{:.2} vs 水行 {:.2}",
            pv_d[3],
            pv_d[2]
        );

        // ④ 5 金（第二档 +12%）→ 客也跟到 12%。
        // 只测第一档的话，"取 max"写成"恒定 3 档"或"恒定 0 档"都能过。
        let mut e = Roster::empty(6);
        e.deploy(god_of("关胜", "Metal", 0, 2));
        e.deploy(god_of("秦明", "Metal", 0, 3));
        e.deploy(god_of("张清", "Metal", 1, 3));
        e.deploy(god_of("徐宁", "Metal", 1, 4));
        e.deploy(god_of("董平", "Metal", 2, 4));
        e.deploy(guest_of("晁盖", 0, 5));
        let pv_e = god_pv(&e, &rules, &c);
        assert!(
            (pv_e[5] - pv_e[0]).abs() < 1e-3,
            "客没跟到第二档：{:.2} vs 金行的 {:.2}",
            pv_e[5],
            pv_e[0]
        );
    }

    /// 中立「不吃相克」：`element_of` 必须返回 `None`。
    ///
    /// 只测 `element_of` 还不够——它返回 `None` 之后，消费端有没有正确跳过
    /// 是另一件事。所以这里同时走一遍 `counter_label`：
    /// 一个全中立的阵容，面对任何敌人都不该出现相克提示。
    #[test]
    fn 中立不参与相克() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        assert_eq!(
            c.factions.element_of("Neutral"),
            None,
            "中立行不该有五行——有了就会同时吃 +15% 和 -10%"
        );

        let mut only_guest = Roster::empty(6);
        only_guest.deploy(guest_of("晁盖", 0, 2));
        only_guest.deploy(guest_of("史文恭", 0, 3));
        // 火克金：若中立被当成金（它的 `element` 占位就是 Metal），
        // 这里会写出「相克 金-10%」——于是玩家看到一条他无法归因的减益。
        assert_eq!(
            counter_label(&only_guest, Some(tog_core::Element::Fire), &c, &rules),
            "",
            "中立出现在了相克提示里"
        );
    }

    /// 上阵等级必须含上香火加成——否则"看到的"和"打出去的"不是同一个数。
    ///
    /// 这条守的是一个真的犯过的错：`init_session` 建完局没有把等级写进阵容，
    /// 于是那一场用的是 `Roster` 里的起步等级，而 HUD 写着香火折算的等级。
    /// 起手香火归零之后两者都是 0，但第 2 波会原样复现：
    /// 结算把加成抬到 +2，新上阵的人却还拿 0。
    #[test]
    fn 上阵等级等于香火折算的全队等级() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let plan = c.run_plan(1).expect("幕一应能装配");
        let mut run = build_run(&plan, &rules);
        let start = run.level();
        assert_eq!(start, 0, "起手香火为 0：加成从 0 起算");

        // 赢一波：香火进来，全队等级被抬起来——这是"起手不白送等级"之后
        // 唯一的成长来源，所以它必须真的动。
        run.settle(true);
        assert!(run.level() > start, "赢一波之后全队等级应当上涨");

        let session = Session {
            run,
            plan,
            rank_levels: c.shop.pools.rank_levels,
            merge_levels: c.shop.pools.same_name_levels,
            merge_max: c.shop.pools.same_name_max_stacks,
            awake_mult: c.shop.pools.awake_pv_mult,
            pact_need: 3,
            rallied: false,
            round_no: None,
            xp_round: 0,
        };
        let mut roster = Roster::empty(6);
        roster.deploy(god("关胜", 0, 2));
        roster.deploy(god("宋江", 0, 4));
        apply_levels(&mut roster, &session, &rules);
        let expect = session.run.level() + c.shop.pools.rank_levels;
        for g in &roster.gods {
            assert_eq!(g.level, expect, "{} 的等级没跟上香火加成加自身底子", g.name);
        }
        // 新上阵的人走的是 `deploy_ctx`：必须是**当前**全队等级，
        // 而不是建局那一刻的快照——那正是上面那个错的老形态。
        assert_eq!(
            session.deploy_ctx().faith_bonus,
            session.run.level(),
            "出牌用的是当前香火加成，个人底子由牌自己算"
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
            rank_levels: c.shop.pools.rank_levels,
            merge_levels: step,
            merge_max: c.shop.pools.same_name_max_stacks,
            awake_mult: c.shop.pools.awake_pv_mult,
            pact_need: 3,
            rallied: false,
            round_no: None,
            xp_round: 0,
        };
        let base = session.run.level();

        // 进度走账本：`GodEntry::merges` 只是镜像，`apply_levels` 会用账本覆盖它。
        // 直接写镜像的测试会假通过——它验证的是"我写进去的值还在"，不是规则。
        // 直接造三尊，不走 `from_config`：起手是空棋盘（那是有意的），
        // 而这条测的是"等级怎么算"，需要一个有多尊、可比的阵容。
        let mut roster = Roster::empty(6);
        roster.deploy(god("关胜", 0, 2));
        roster.deploy(god("宋江", 0, 4));
        roster.deploy(god("呼延灼", 1, 3));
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
        // 三尊都是 1 阶：个人底子相同，差距只来自合成
        let own = c.shop.pools.rank_levels;
        assert_eq!(roster.gods[0].level, base + own + step);
        assert_eq!(roster.gods[1].level, base + own + 3 * step);
        assert_eq!(roster.gods[2].level, base + own, "没叠卡的不该跟着涨");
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

    /// 同一行三尊 → 这三人各 +6%，总战力正好是"四行各一尊"的对应倍数。
    ///
    /// # 这条测试守的是"羁绊真的进了战力"
    ///
    /// 羁绊是这一版唯一一条**玩家看得见、但配置里只有三个数**的规则。
    /// 它有三个可能失效且都不报错的形态：
    /// ① 只写在 `factions.ron` 里，没人读（`flame` 那个洞的老形态）；
    /// ② 读了，但只进了面板 `team_pv`，开战装配没进——面板说 +6%，打起来没有；
    /// ③ 反过来：装配进了，面板没进。
    /// 这条断言同时钉住 ① 和 ②（它直接比 `god_pv` 的和），
    /// 面板与装配共用同一个函数则钉住 ③。
    ///
    /// # 与旧版（两尊成共鸣）的差别不只是数字
    ///
    /// 门槛从 2 抬到 3 之后，"两尊"不再有任何效果，而**六尊同行只有 +12%**——
    /// 第三档要 7 尊，人口上限是 6，够不到。这两件事都是设计，不是漏配，
    /// 所以下面各有一条断言把它们钉在代码里；哪天有人把第三档的门槛改成 6、
    /// 或者把人口上限改成 7，这里会红。
    #[test]
    fn 同一行三尊吃到羁绊() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let t1 = c.factions.resonance.tiers[0].pct;
        let t2 = c.factions.resonance.tiers[1].pct;
        let t3 = c.factions.resonance.tiers[2].pct;
        // 第三档的存在感只在这两行断言里——它在本轮**够不到**，所以没有别的地方
        // 会用到 `t3`。不写这两行的话，它就是一个"配置里有、代码里没人读"的数，
        // 而那正是 `flame` 那个洞的老形态。
        assert_eq!(
            c.factions.resonance.tiers[2].count, 7,
            "第三档门槛是 7 尊；人口上限 6，本轮结构性不可达（docs/19 §7 U6）"
        );
        assert!(t3 > t2 && t2 > t1, "三档必须严格递增");

        // 基线：四行各一尊，谁都不成羁绊。
        let mut mixed = Roster::empty(6);
        mixed.deploy(god_of("关胜", "Metal", 0, 2));
        mixed.deploy(god_of("吴用", "Wood", 0, 3));
        mixed.deploy(god_of("宋江", "Water", 0, 4));
        mixed.deploy(god_of("李逵", "Fire", 0, 5));
        let base = team_pv(&mixed, &rules, &c);
        assert_eq!(resonance_label(&mixed, &c), "", "四行各一尊不该有羁绊");

        // 两尊金：门槛是 3，所以**什么都不该发生**。
        // 这一条单独立出来，是因为旧版门槛是 2；门槛改了而测试没改，
        // 会表现为"明明没凑够却涨了"，而那比不涨更难发现。
        let mut pair = Roster::empty(6);
        pair.deploy(god_of("关胜", "Metal", 0, 2));
        pair.deploy(god_of("秦明", "Metal", 0, 3));
        pair.deploy(god_of("吴用", "Wood", 0, 4));
        assert_eq!(resonance_label(&pair, &c), "", "两尊金还没到第一档");

        // 三尊金 + 一尊木：金那三尊各 ×(1+t1)。
        let mut stacked = Roster::empty(6);
        stacked.deploy(god_of("关胜", "Metal", 0, 2));
        stacked.deploy(god_of("秦明", "Metal", 0, 3));
        stacked.deploy(god_of("张清", "Metal", 1, 3));
        stacked.deploy(god_of("吴用", "Wood", 0, 4));
        let pvs = god_pv(&stacked, &rules, &c);
        let expect = base / 4.0; // 四尊同级、同余量时每人一份
        for (i, pv) in pvs.iter().enumerate().take(3) {
            assert!(
                (pv - expect * (1.0 + t1)).abs() < 1e-3,
                "第 {i} 尊金没吃到第一档：{pv} vs {}",
                expect * (1.0 + t1)
            );
        }
        assert!((pvs[3] - expect).abs() < 1e-3, "不同行的那一尊不涨");
        // 总和 = 基线 × (3×(1+t1) + 1) / 4
        let ratio = (3.0 * (1.0 + t1) + 1.0) / 4.0;
        assert!(
            (team_pv(&stacked, &rules, &c) - base * ratio).abs() < 1e-2,
            "羁绊没有进战力：{:.1} vs {:.1}",
            team_pv(&stacked, &rules, &c),
            base * ratio
        );
        assert_eq!(
            resonance_label(&stacked, &c),
            format!("羁绊 金×3 +{:.0}%", t1 * 100.0)
        );

        // 五尊金：跳到第二档，且**不是**两档相加。
        // 相加在这里是最容易写出来的错（把 `count>=threshold` 的倍率全乘一遍），
        // 而且它只在"刚好跨两档"时露头，平时的三尊档完全看不出来。
        //
        // 基线换成**同样 6 人**的阵容：`god_pv` 按人数摊，5 尊和 6 尊的
        // 个人战力不是同一个基数，拿 4 人的 `expect` 直接比会得到一个
        // 看起来像"第二档没生效"的假红（0.747 倍）。
        let mut mixed6 = Roster::empty(6);
        mixed6.deploy(god_of("关胜", "Metal", 0, 2));
        mixed6.deploy(god_of("秦明", "Metal", 0, 3));
        mixed6.deploy(god_of("吴用", "Wood", 0, 4));
        mixed6.deploy(god_of("宋江", "Water", 1, 2));
        mixed6.deploy(god_of("李逵", "Fire", 1, 3));
        mixed6.deploy(god_of("呼延灼", "Earth", 1, 4));
        let per6 = team_pv(&mixed6, &rules, &c) / 6.0;
        // 两尊金还没到门槛，所以 6 人基线的每人份就是纯净的基数。
        assert_eq!(resonance_label(&mixed6, &c), "", "两尊金不该成羁绊");

        let mut five = Roster::empty(6);
        for (i, n) in ["关胜", "秦明", "张清", "朱仝", "鲁智深"]
            .iter()
            .enumerate()
        {
            five.deploy(god_of(n, "Metal", u8::try_from(i).unwrap_or(0), 2));
        }
        five.deploy(god_of("吴用", "Wood", 1, 4));
        let p5 = god_pv(&five, &rules, &c);
        assert!(
            (p5[0] - per6 * (1.0 + t2)).abs() < 1e-3,
            "五尊金应当只有第二档 +{:.0}%，实际 ×{:.3}",
            t2 * 100.0,
            p5[0] / per6
        );
        assert!(
            p5[0] < per6 * (1.0 + t1 + t2),
            "两档相乘了：第二档是绝对值，不是在第一档之上再加一档"
        );

        // 六尊金（人口上限）：仍然只有 +12%——第三档要 7 尊，够不到。
        //
        // 这条断言的作用不是"验数值"，是**把不可达写进代码**。
        // 不写的话，`tier3` 就是一个只有配置文件里存在、永远不生效的数，
        // 而"配置里有、实机没有"正是这一版被反复咬的那类洞。
        let mut six = Roster::empty(6);
        for (i, n) in ["关胜", "秦明", "张清", "朱仝", "鲁智深", "武松"]
            .iter()
            .enumerate()
        {
            six.deploy(god_of(n, "Metal", u8::try_from(i).unwrap_or(0), 2));
        }
        let p6 = god_pv(&six, &rules, &c);
        assert!(
            (p6[0] - per6 * (1.0 + t2)).abs() < 1e-3,
            "六尊金应当停在第二档 +{:.0}%，实际 ×{:.3}",
            t2 * 100.0,
            p6[0] / per6
        );
    }

    /// 相克提示只列已上阵的行，且方向不能反。
    ///
    /// # 为什么方向最容易写反
    ///
    /// 五行里有两条关系同时成立且**指向相反**：木克土（木打土 +15%）、
    /// 土克水（水打土 −10%）。同一条 `beats()` 一条边，
    /// 站在"我是木"和"我是水"两侧读出来的结论完全相反。
    /// 写反了不会 panic、不会报错，只会在面板上给玩家一个恰好错的建议——
    /// 这是最难被发现的一类错，因为面板本身"看起来是对的"。
    #[test]
    fn 相克提示按我方行分方向() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");

        // 第 5 房（幕一 BOSS）五行是土。
        let enemy = c.enemies.room_element(5).expect("第 5 房应有五行");
        assert_eq!(enemy, tog_core::Element::Earth);

        // 木克土 → 木行 +15%；土克水 → 水行 −10%；金与土互不相克 → 不出现。
        let mut roster = Roster::empty(6);
        roster.deploy(god_of("吴用", "Wood", 0, 2));
        roster.deploy(god_of("宋江", "Water", 0, 3));
        roster.deploy(god_of("关胜", "Metal", 0, 4));
        assert_eq!(
            counter_label(&roster, Some(enemy), &c, &rules),
            "相克 木+15% 水-10%"
        );

        // 整行只写一次：三尊金也只写"金"，不是"金金金"。
        let mut three = Roster::empty(6);
        for (i, n) in ["关胜", "秦明", "张清"].iter().enumerate() {
            three.deploy(god_of(n, "Metal", u8::try_from(i).unwrap_or(0), 2));
        }
        assert_eq!(
            counter_label(&three, Some(enemy), &c, &rules),
            "",
            "金与土互不相克：这一格必须是空串，让调用方整行不显示"
        );

        // 敌人无五行：整行不显示，而不是"相克 全部 0%"。
        assert_eq!(counter_label(&three, None, &c, &rules), "");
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

    /// 敌方等级必须跟着**整队战力**走，不能被夹成 Lv1。
    ///
    /// 这条钉的是 2026-12-08 用户报的「Lv1 弓手打赢我 Lv18」：
    /// 旧口径按「单兵战力 ÷ 基准攻击」反查，110 那一队算出 0.37，
    /// 低于 1.0 一律夹成 Lv1；而棋手打出一张装备牌之后整队涨到 162，
    /// 卡面还是 Lv1。输赢与数字完全反向，玩家只能判定"数值坏了"。
    #[test]
    fn 敌方等级跟着整队战力走而不是被夹成一级() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");

        assert_eq!(
            level_of_team_pv(110.0, &rules, &c),
            1,
            "110 就是起手那一队的水平，写 Lv1 是对的"
        );
        let grown = level_of_team_pv(162.0, &rules, &c);
        assert!(
            grown > 1,
            "162 比 110 强 47%，等级不能还是 Lv1（实得 Lv{grown}）"
        );

        // 单调：战力涨了，等级不能跌。
        let mut last = 0;
        for pv in [80.0f32, 110.0, 137.0, 162.0, 228.0, 347.0, 644.0, 1937.0] {
            let lv = level_of_team_pv(pv, &rules, &c);
            assert!(
                lv >= last,
                "战力涨了等级反而跌：{pv} → Lv{lv}，上一个 Lv{last}"
            );
            last = lv;
        }
    }

    /// 反查是 `team_pv` 的逆函数：按某个等级造出一队战力，反查必须回到那一级。
    #[test]
    fn 等级与整队战力互逆() {
        let c = config();
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let anchor = rules.base_stats.atk * c.enemies.curve.player_headroom as f32;
        for lv in [1u16, 2, 18, 100, 300, 999] {
            let pv = anchor * rules.level.mult(lv);
            let got = level_of_team_pv(pv, &rules, &c);
            // 允许差一级：`anchor × m / anchor` 在浮点下可能比 `m` 小一个 ulp，
            // 而 `level_for_mult` 取的是"第一个 ≥ mult 的格子"，一个 ulp 就掉一级。
            // 这里要钉的不是浮点精度，是"不要偏出几十级"——旧口径偏了 30 级。
            assert!(
                got <= lv && got + 1 >= lv,
                "Lv{lv} 的整队战力反查偏了：实得 Lv{got}"
            );
        }
    }
}
