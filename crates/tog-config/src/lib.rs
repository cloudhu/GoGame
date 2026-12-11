//! 水浒108 · 数据层。
//!
//! 职责只有两件：把 `config/*.ron` 读成强类型，把强类型转成 `tog-core` 的规则参数。
//! 它不解释玩法，也不做平衡——那些在 `docs/` 与配置文件的注释里。
//!
//! # 为什么单独一个 crate
//! 规则层（`tog-core`）默认零依赖，连 `serde` 都不引入：一旦它认识 RON，
//! 单测就得带一个文件系统，模拟器和游戏也会各自找路径。
//! 把"读文件"这件事收进独立 crate 之后：
//! - `tog-core` 依旧可以用纯夹具秒级单测
//! - 游戏层与 `tools/sim` 拿到的是同一个 [`Config`]，不存在两套数值
//! - 只有这里依赖 `serde` / `ron` / `thiserror`，依赖面最小
//!
//! （2026-12-03 补一个例外：`tog-core` 有一个**默认关闭**的 `serde` feature，
//! 只服务于 [`party`] 那份对账快照——快照里的 `Stats` / `Element` / `GearTrigger`
//! 都是规则层类型。手写一遍映射等价于把同一个枚举抄两遍，漏一处就是静默丢字段。）
//!
//! # 加载哪些文件
//! 16 个：`grades` / `combat` / `enemies` / `enemy_cards` / `enemy_ai` /
//! `rooms` / `economy` / `equipment` / `factions` / `meta` / `pilot` /
//! `shop` / `audio` / `narrative` / `ui` / `reversal`。
//! `tags.ron` 是 v1 归档（`factions.ron` 头部已声明以 v2 为准），仍然不加载。
//!
//! `meta.ron` 原本也不加载，理由曾是"局外系统，不装的配置不会有人误以为它生效了"。
//! 2026-12-01 改成加载，因为这句话漏了另一半：**装不进来的配置也无法被检查**。
//! 那段时间里它攒下三处错误（符文池解锁 14 个而符文只有 10 枚、
//! `pantheon: Norse` 不是八个阵营之一、32 个节点价格无人对账），详见 [`meta`]。

#![forbid(unsafe_code)]

pub mod audio;
pub mod combat;
pub mod economy;
pub mod enemies;
pub mod enemy_ai;
pub mod enemy_cards;
pub mod equipment;
pub mod factions;
pub mod grades;
pub mod meta;
pub mod narrative;
pub mod party;
pub mod pilot;
pub mod reversal;
pub mod rooms;
pub mod run;
pub mod shop;
pub mod ui;

use crate::combat::ProtoKeyCfg;
use crate::factions::ElementCfg;
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};
use tog_core::combat::{BattleRules, Crushing};
use tog_core::level::{LevelCurve, LevelRange, LevelSegment, XpCurve};
use tog_core::rules::RulesError;
use tog_core::{CurveError, Rules};

/// 全部配置。
#[derive(Debug, Clone)]
pub struct Config {
    /// 等级曲线与质变节点。
    pub grades: grades::GradesFile,
    /// 战斗公式常数与基准属性。
    pub combat: combat::CombatFile,
    /// 敌人曲线。
    pub enemies: enemies::EnemiesFile,
    /// 敌将牌与逐房编成。
    pub enemy_cards: enemy_cards::EnemyCardsFile,
    /// 敌方棋手的等级曲线与应对策略。
    pub enemy_ai: enemy_ai::EnemyAiFile,
    /// 房间与推进图。
    pub rooms: rooms::RoomsFile,
    /// 经济。
    pub economy: economy::EconomyFile,
    /// 装备。
    pub equipment: equipment::EquipmentFile,
    /// 阵营、词条、流派、掉落。
    pub factions: factions::FactionsFile,
    /// 局外：天赋树、符文、棋手铭文。
    pub meta: meta::MetaFile,
    /// 棋手：1–6 级、天赋三选一、四个主动技。
    pub pilot: pilot::PilotFile,
    /// 商店：阶位概率、类别权重、牌池、保底、效果牌。
    pub shop: shop::ShopFile,
    /// 音效：音量、开关、节流窗口。
    pub audio: audio::AudioFile,
    /// 序章逐字字幕：文案与节奏。
    pub narrative: narrative::NarrativeFile,
    /// 界面节奏：提示行的停留时长。
    pub ui: ui::UiFile,
    /// 倒转链：整备阶段滚等级的角色绑定与数值。
    pub reversal: reversal::ReversalFile,
}

/// 配置错误。
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// 读文件失败。
    #[error("读取 {path} 失败：{source}")]
    Io {
        /// 文件路径。
        path: PathBuf,
        /// 底层 IO 错误。
        #[source]
        source: std::io::Error,
    },
    /// RON 解析失败。
    #[error("解析 {path} 失败：{source}")]
    Parse {
        /// 文件路径。
        path: PathBuf,
        /// RON 错误（含行列号，报错能直接定位到配置行）。
        /// 装箱是因为 `SpannedError` 体积较大，不装箱会让整个 `Result` 变胖。
        #[source]
        source: Box<ron::error::SpannedError>,
    },
    /// 等级曲线非法。
    #[error("等级曲线非法：{0}")]
    Curve(#[from] CurveError),
    /// 规则参数非法。
    #[error("规则参数非法：{0}")]
    Rules(#[from] RulesError),
    /// 跨文件一致性校验失败。
    #[error("配置校验失败：{0}")]
    Validation(String),
}

impl Config {
    /// 从目录加载全部配置文件。
    ///
    /// # Errors
    /// 任一文件缺失、语法错误时返回 [`ConfigError`]。
    pub fn load_dir(dir: &Path) -> Result<Self, ConfigError> {
        Ok(Self {
            grades: read_ron(dir, "grades.ron")?,
            combat: read_ron(dir, "combat.ron")?,
            enemies: read_ron(dir, "enemies.ron")?,
            enemy_cards: read_ron(dir, "enemy_cards.ron")?,
            enemy_ai: read_ron(dir, "enemy_ai.ron")?,
            rooms: read_ron(dir, "rooms.ron")?,
            economy: read_ron(dir, "economy.ron")?,
            equipment: read_ron(dir, "equipment.ron")?,
            factions: read_ron(dir, "factions.ron")?,
            meta: read_ron(dir, "meta.ron")?,
            pilot: read_ron(dir, "pilot.ron")?,
            shop: read_ron(dir, "shop.ron")?,
            audio: read_ron(dir, "audio.ron")?,
            narrative: read_ron(dir, "narrative.ron")?,
            ui: read_ron(dir, "ui.ron")?,
            reversal: read_ron(dir, "reversal.ron")?,
        })
    }

    /// 默认配置目录。
    ///
    /// 顺序：`TOG_CONFIG_DIR` → 编译期 crate 路径旁的 `config/` → 工作目录下的 `config/`。
    /// 前两者服务开发与测试，最后一个服务"把 exe 和 config 放一起"的分发形态。
    #[must_use]
    pub fn default_dir() -> PathBuf {
        if let Some(dir) = std::env::var_os("TOG_CONFIG_DIR") {
            return PathBuf::from(dir);
        }
        let beside_crate = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config");
        if beside_crate.is_dir() {
            return beside_crate;
        }
        PathBuf::from("config")
    }

    /// 转成规则层参数包。
    ///
    /// # Errors
    /// 曲线非法、战斗参数越界、或缺少碾压节点时返回 [`ConfigError`]。
    pub fn rules(&self) -> Result<Rules, ConfigError> {
        let range = LevelRange::new(self.grades.level.min, self.grades.level.max);
        let segments: Vec<LevelSegment> = self
            .grades
            .slope_segments
            .iter()
            .map(|s| LevelSegment {
                from: s.from,
                to: s.to,
                per_level: s.per_level,
            })
            .collect();
        let level = LevelCurve::new(range, &segments)?;
        let grade_table = grades::to_grades(&self.grades);
        let xp = XpCurve {
            base: self.grades.level.xp_base,
            per_level: self.grades.level.xp_per_level,
            bonus_divisor: self.grades.level.faith_bonus_divisor,
        };

        // 碾压的解锁等级必须来自质变节点表，而不是另抄一个数字：
        // 抄一遍就等于允许两处不一致，而它们迟早会不一致。
        let crushing_min = grade_table.crushing_tier_level().ok_or_else(|| {
            ConfigError::Validation("grades.ron 没有任何节点授予 Crushing".to_string())
        })?;

        let battle = BattleRules {
            tick_hz: self.combat.tick_hz,
            timeout_secs: self.enemies.timeout.seconds,
            mitigation: self.combat.mitigation.to_mitigation(),
            def_growth: self.combat.def_growth,
            elements: self.combat.elements.to_elements(),
            reactions: self.combat.reactions.to_reactions(),
            crushing: Crushing {
                min_level: crushing_min,
                level_ratio: self.grades.crushing.level_threshold,
                damage_mult: self.grades.crushing.damage_mult,
            },
            capture_log: self.combat.capture_log,
            advance_cost: self.combat.advance.cost,
            true_mult: self.combat.true_damage.mult,
        };

        let rules = Rules {
            level,
            grades: grade_table,
            xp,
            battle,
            base_stats: self.combat.base_stats.to_stats(),
            synergy: self.factions.synergy_rules().ok_or_else(|| {
                ConfigError::Validation(
                    "factions.ron 的 axis_resolve_order 与 tags 键集不一致".to_string(),
                )
            })?,
        };
        rules.validate()?;
        Ok(rules)
    }

    /// 跨文件一致性校验。
    ///
    /// 这些断言原先散落在 `tools/verify_config.py` 里，靠人记得去跑。
    /// 放进 `cargo test` 之后，它们随每次提交执行。
    ///
    /// # Errors
    /// 任一算式对不上时返回 [`ConfigError::Validation`]。
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.check_enemy_curve()?;
        self.check_equipment()?;
        self.check_rooms()?;
        self.check_prototypes()?;
        self.check_factions()?;
        self.check_enemy_cards()?;
        self.check_enemy_ai()?;
        self.check_economy()?;
        self.check_meta()?;
        self.check_pilot()?;
        self.check_shop()?;
        self.check_audio()?;
        self.check_narrative()?;
        self.check_ui()?;
        self.check_reversal()?;
        Ok(())
    }

    /// 棋手自检。
    ///
    /// 三段分开，是因为它们回答三个不同的问题：
    /// 等级表（门槛合不合逻辑）、棋手改写（四条 trade 成不成对）、
    /// 天赋池（三档的条数与数值上界对不对）。
    fn check_pilot(&self) -> Result<(), ConfigError> {
        self.check_pilot_levels()?;
        self.check_pilot_trades()?;
        self.check_pilot_talents()
    }

    /// 等级表：六级连续、需求递增、累计 50、两个上限单调。
    ///
    /// 累计 50 不是随便定的：它是「25 波纯推进」的另一种写法。
    /// 若某个数被改动，`docs/16 §1.2` 那张"到达波次"表就整体失效，
    /// 而那张表是"Lv6 纯推进不可达"这条设计的全部证据。
    fn check_pilot_levels(&self) -> Result<(), ConfigError> {
        use crate::pilot::TalentTier;
        use std::collections::HashSet;

        let p = &self.pilot;
        if p.levels.len() != 6 {
            return Err(ConfigError::Validation(format!(
                "棋手应有 6 级，实际 {}",
                p.levels.len()
            )));
        }
        // ── 自然经验的三条规则必须在加载期站得住 ──
        //
        // 这几条以前没有，因为 `xp_per_wave` 只是一个数，坏不到哪去。
        // 换成 `natural` 之后它变成四个数 + 一张时点表，能坏的方式多了三种：
        // 拍卖表为空（等于没有拍卖）、表里写着第 1 回合（开局就发经验）、
        // 拍卖回合数小于战斗（"拍卖"反而更亏）。三种都不会崩，只会让
        // 整条节奏与策划案对不上，而日志里看不出任何异常。
        if p.natural.first_round != 0 {
            return Err(ConfigError::Validation(format!(
                "第 1 回合的自然经验应为 0，实际 {}——开局必须是 Lv1 / 0 经验，\
                 否则「第一回合初始等级为 1」这句话下一回合就不成立了",
                p.natural.first_round
            )));
        }
        if p.natural.battle == 0 {
            return Err(ConfigError::Validation(
                "普通回合的自然经验为 0：纯推进永远到不了任何等级".to_string(),
            ));
        }
        if p.natural.auction_rounds.is_empty() {
            return Err(ConfigError::Validation(
                "拍卖回合表为空：等于本局没有一次阶段结算，规则 A（互斥）无处生效".to_string(),
            ));
        }
        if p.natural.auction <= p.natural.battle {
            return Err(ConfigError::Validation(format!(
                "拍卖回合 {} 不大于普通回合 {}：\"拍卖前别乱升级\"这条运营节奏就不存在了",
                p.natural.auction, p.natural.battle
            )));
        }
        // 时点表：严格递增、不重复、不落在第 1 回合。
        // 顺序写错不会报错，只会让"第 4 波"那一次的判定永远为假。
        let mut prev: Option<u8> = None;
        for &r in &p.natural.auction_rounds {
            if r <= 1 {
                return Err(ConfigError::Validation(format!(
                    "拍卖回合写在第 {r} 回合：开局那一回合不发经验，规则上不可能"
                )));
            }
            if let Some(last) = prev
                && r <= last
            {
                return Err(ConfigError::Validation(format!(
                    "拍卖回合表未严格递增：{last} 之后又写了 {r}"
                )));
            }
            prev = Some(r);
        }

        let mut seen_tiers: HashSet<TalentTier> = HashSet::new();
        for (i, lv) in p.levels.iter().enumerate() {
            let expect = u8::try_from(i + 1).unwrap_or(0);
            if lv.level != expect {
                return Err(ConfigError::Validation(format!(
                    "等级表第 {} 项写的是 Lv{}，应为 Lv{expect}：等级必须从 1 连续排到 6",
                    i + 1,
                    lv.level
                )));
            }
            // 非满级必须给需求，且严格递增；满级必须为 0。
            if lv.level < 6 {
                if lv.xp_to_next == 0 {
                    return Err(ConfigError::Validation(format!(
                        "Lv{} 的升级需求为 0：经验购买会变成无限循环",
                        lv.level
                    )));
                }
                if let Some(prev) = i.checked_sub(1).map(|j| &p.levels[j])
                    && lv.xp_to_next <= prev.xp_to_next
                {
                    return Err(ConfigError::Validation(format!(
                        "Lv{} 需求 {} 不大于 Lv{} 的 {}：后期升级该更贵",
                        lv.level, lv.xp_to_next, prev.level, prev.xp_to_next
                    )));
                }
            } else if lv.xp_to_next != 0 {
                return Err(ConfigError::Validation(format!(
                    "满级（Lv6）的升级需求应为 0，实际 {}",
                    lv.xp_to_next
                )));
            }
            // 上限必须单调不减：等级不能越升越差。
            if let Some(prev) = i.checked_sub(1).map(|j| &p.levels[j]) {
                if lv.deploy_cap < prev.deploy_cap {
                    return Err(ConfigError::Validation(format!(
                        "Lv{} 的人口上限 {} 低于 Lv{} 的 {}",
                        lv.level, lv.deploy_cap, prev.level, prev.deploy_cap
                    )));
                }
                if lv.rank_cap < prev.rank_cap {
                    return Err(ConfigError::Validation(format!(
                        "Lv{} 的阶位上限 {} 低于 Lv{} 的 {}",
                        lv.level, lv.rank_cap, prev.level, prev.rank_cap
                    )));
                }
            }
            // 【S2】原来这里卡 6，注释引用 `docs/01`「6 格棋盘是硬约束」——
            // 而 `docs/01` 里连"棋盘"两个字都没有，这个 6 没有出处。
            // 棋盘能回答的只有"放不放得下"，所以上界换成几何格数（单边 4×8 = 32）。
            // "设计上允不允许 9 个人"由修正项的配平负责，不由这里决定（docs/19 §12.5）。
            let geo = self.rooms.board.geometric_capacity();
            if lv.deploy_cap > geo {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的人口基础上限 {} 超过棋盘几何容量 {geo}（单边 rows/2 × cols）",
                    lv.level, lv.deploy_cap
                )));
            }
            if lv.rank_cap > 5 {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的阶位上限 {} 超过 5 阶（S1 已从 6 阶收敛）",
                    lv.level, lv.rank_cap
                )));
            }
            if let Some(t) = lv.talent_tier {
                seen_tiers.insert(t);
            }
        }

        let total = p.xp_cumulative_to(p.max_level());
        if total != 87 {
            return Err(ConfigError::Validation(format!(
                "Lv1→Lv6 累计需求 {total}，应为 87（策划案 §3.1 的基础曲线 7/13/17/23/27）；\
                 改这个数会让\"自然经验只占 20%~29%、其余必须靠体力\"这条设计整体失效"
            )));
        }
        // 起手一端仍然写死 3：它是"开局只能上三尊"的锚，动它会整体前移节奏。
        // 满级一端不再写死 6 —— 基础到 6，修正再往上加（天赋树 B2/B5/B7 各 +1 → 9）。
        // 把它写成 6 等于宣布"人口是常数"，而它本来就是可以被投资改的变量（docs/19 §12.5）。
        let first = &p.levels[0];
        let last = &p.levels[p.levels.len() - 1];
        if first.deploy_cap != 3 {
            return Err(ConfigError::Validation(format!(
                "Lv1 的人口基础应为 3，实际 {}——起手三尊是节奏锚，不是可调项",
                first.deploy_cap
            )));
        }
        if last.deploy_cap < 5 {
            return Err(ConfigError::Validation(format!(
                "满级的人口基础只有 {}，应 ≥ 5——低于这个数，中期凑三人羁绊就没有余量",
                last.deploy_cap
            )));
        }
        // 每条棋手线的有效容量都要落在 [1, geo]。
        //
        // 放在加载期而不是只靠运行时 clamp：clamp 会把配置错误**静默吞掉**，
        // 玩家只看到"人口不对"，看不到是哪条配置写坏了。
        let geo = i32::from(self.rooms.board.geometric_capacity());
        let base_max = i32::from(last.deploy_cap);
        for pilot in &p.pilots {
            let mods: Vec<i32> = pilot
                .deploy_mods()
                .into_iter()
                .map(|(_, d)| i32::from(d))
                .collect();
            let up: i32 = base_max + mods.iter().filter(|d| **d > 0).sum::<i32>();
            let down: i32 = base_max + mods.iter().filter(|d| **d < 0).sum::<i32>();
            if up > geo {
                return Err(ConfigError::Validation(format!(
                    "棋手「{}」满级人口 {up} 超过棋盘几何容量 {geo}——多出来的格子放不下",
                    pilot.name
                )));
            }
            if down < 1 {
                return Err(ConfigError::Validation(format!(
                    "棋手「{}」的负修正把人压到 {down}，人口必须 ≥ 1，否则一张牌都放不下",
                    pilot.name
                )));
            }
        }
        if first.rank_cap != 2 || last.rank_cap != 5 {
            return Err(ConfigError::Validation(format!(
                "阶位上限应从 2 到 5，实际 {} → {}（Lv1 只出 1–2 阶，见 docs/16 §4.3）",
                first.rank_cap, last.rank_cap
            )));
        }
        // 6 个棋手等级、阶位上限从 2 到 5 只有 **4 个取值**，所以平台期不是
        // 选择题而是算术：6 − 4 = 2 级。这条断言钉的不是"必须 2 级"，而是
        // "别出现第 3 级平台期"——那说明有一级连涨都没涨，
        // 而多出来的平台期会让"升级"在某一段连续两级毫无反馈。
        // 真正的设计选择是**它们落在哪两级**：当前落在 Lv3→4 与 Lv5→6，
        // 即 4 阶（主力池）与 5 阶（顶端）各多留一级。放顶端不是浪费——
        // 5 阶要"像惊喜不像标配"，多一级 4% 到 10% 的爬坡正是为此。
        let plateaus = p
            .levels
            .windows(2)
            .filter(|w| w[1].rank_cap == w[0].rank_cap)
            .count();
        if plateaus != 2 {
            return Err(ConfigError::Validation(format!(
                "6 个棋手等级配 2–5 四个阶位上限，应有 2 级平台期，实际 {plateaus} 级"
            )));
        }

        // 等级表给的档位与天赋表定义的档位必须一一对上：
        // 一边有、一边没有，就等于"升到那级给一次三选一，但没有池子"。
        let defined: HashSet<TalentTier> = p.talents.tiers.iter().map(|t| t.tier).collect();
        if seen_tiers != defined {
            return Err(ConfigError::Validation(format!(
                "等级表给的档位 {seen_tiers:?} 与天赋表定义的 {defined:?} 不一致"
            )));
        }
        Ok(())
    }

    /// 棋手改写：四位齐、代价全负、收益全正、两侧不碰同一维度。
    ///
    /// 「不碰同一维度」是这条校验里最容易忽略的一半：
    /// 一手砍香火、另一手又加香火，读起来是 trade，实际上只是把同一个数改小了一点，
    /// 玩家感觉不到"换了什么"。
    fn check_pilot_trades(&self) -> Result<(), ConfigError> {
        use crate::pilot::PilotId;
        use std::collections::HashSet;

        let p = &self.pilot;
        if p.pilots.len() != PilotId::ALL.len() {
            return Err(ConfigError::Validation(format!(
                "应有 {} 位棋手，实际 {}",
                PilotId::ALL.len(),
                p.pilots.len()
            )));
        }
        for id in PilotId::ALL {
            let pilot = p.pilot(id).ok_or_else(|| {
                ConfigError::Validation(format!("缺少棋手 {id:?}（铭文与技能都挂在它身上）"))
            })?;
            if pilot.cost.is_empty() || pilot.gain.is_empty() {
                return Err(ConfigError::Validation(format!(
                    "棋手 {} 的改写不成对：只有代价 = 难度选项，只有收益 = 更强",
                    pilot.name
                )));
            }
            let mut cost_axes = HashSet::new();
            for e in &pilot.cost {
                if e.sign() >= 0 {
                    return Err(ConfigError::Validation(format!(
                        "棋手 {} 的代价里有非负项 {e:?}：代价必须为负",
                        pilot.name
                    )));
                }
                cost_axes.insert(e.axis());
            }
            let mut gain_axes = HashSet::new();
            for e in &pilot.gain {
                if e.sign() <= 0 {
                    return Err(ConfigError::Validation(format!(
                        "棋手 {} 的收益里有非正项 {e:?}：收益必须为正",
                        pilot.name
                    )));
                }
                gain_axes.insert(e.axis());
            }
            if let Some(dup) = cost_axes.intersection(&gain_axes).next() {
                return Err(ConfigError::Validation(format!(
                    "棋手 {} 的代价与收益同时碰 {dup:?}：这不是 trade，是同一个数改小了一点",
                    pilot.name
                )));
            }

            // 两侧必须**同时实装，或同时没实装**。
            //
            // 上面那条只审"维度撞不撞"，这一条审"接没接"——它们回答的是
            // 两个不同的问题，而后者是 2026-12-03 才被问出来的：
            // 在此之前八条改写里只有 `DeployCap` 有消费者，四位棋手
            // 三位"只有收益没代价"。那种状态不报错、不影响读数，
            // 只在玩家算账时显得"这个棋手好像没代价"。
            //
            // 为什么不允许"接一半"：接一半的棋手既不是做完了也不是没做，
            // 它是一张**单边兑付的合同**。只接代价，玩家白扣香火换一个
            // 谁也看不见的数；只接收益，棋手变成免费强化。
            // 两种都比"完全没接"更难发现，因为游戏跑得通。
            let (live_cost, live_gain) = pilot.live_axes();
            let fully = live_cost.len() == pilot.cost.len() && live_gain.len() == pilot.gain.len();
            let none = live_cost.is_empty() && live_gain.is_empty();
            if !fully && !none {
                return Err(ConfigError::Validation(format!(
                    "棋手 {} 的改写只接了一半（代价 {}/{}、收益 {}/{} 已实装）：\
                     要么两侧都接，要么两侧都留 Pending——单边兑付比没接更难发现",
                    pilot.name,
                    live_cost.len(),
                    pilot.cost.len(),
                    live_gain.len(),
                    pilot.gain.len()
                )));
            }
        }

        // 四个技能：每位棋手一个，且次数不能为 0。
        if p.skills.len() != PilotId::ALL.len() {
            return Err(ConfigError::Validation(format!(
                "应有 {} 个主动技，实际 {}",
                PilotId::ALL.len(),
                p.skills.len()
            )));
        }
        for id in PilotId::ALL {
            let skill_id = id.skill();
            let skill = p.skill(skill_id).ok_or_else(|| {
                ConfigError::Validation(format!("棋手 {id:?} 的主动技 {skill_id:?} 未定义"))
            })?;
            if skill.charges.count() == 0 {
                return Err(ConfigError::Validation(format!(
                    "主动技 {} 的次数为 0：它永远按不下去",
                    skill.name
                )));
            }
        }
        Ok(())
    }

    /// 天赋池：三档条数、ID 唯一、数值上界、status 与效果是否自洽。
    ///
    /// 条数写死（11/9/5）是刻意的：这三个数与 `docs/16 §2.3–§2.5` 的表逐行对应，
    /// 改设计时该同时改文档并在这里显式更新一次，而不是让池子悄悄变胖变瘦。
    /// 银档在 2026-12-08 从 10 条变 11 条（新增「勤学」，见 `docs/29 §7`）。
    fn check_pilot_talents(&self) -> Result<(), ConfigError> {
        use crate::pilot::{TalentStatus, TalentTier};
        use std::collections::HashSet;

        let t = &self.pilot.talents;
        let expected = [
            (TalentTier::Silver, 11usize),
            (TalentTier::Gold, 9),
            (TalentTier::Prism, 5),
        ];
        for (tier, want) in expected {
            let got = self.pilot.pool_size(tier);
            if got != want {
                return Err(ConfigError::Validation(format!(
                    "{}档天赋应有 {want} 条，实际 {got}",
                    tier.name()
                )));
            }
            if self.pilot.tier_rule(tier).is_none() {
                return Err(ConfigError::Validation(format!(
                    "{}档缺少抽取规则（候选数 / 数值上界）",
                    tier.name()
                )));
            }
            let rule = self.pilot.tier_rule(tier).unwrap_or_else(|| unreachable!());
            if rule.picks == 0 {
                return Err(ConfigError::Validation(format!(
                    "{}档的候选数为 0：升级时无牌可选",
                    tier.name()
                )));
            }
            if rule.picks as usize > got {
                return Err(ConfigError::Validation(format!(
                    "{}档要抽 {} 张候选，但池子只有 {got} 条：同档不重复抽不满",
                    tier.name(),
                    rule.picks
                )));
            }
        }

        let mut ids: HashSet<&str> = HashSet::new();
        for item in &t.items {
            if !ids.insert(item.id.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "天赋 id 重复：{}",
                    item.id
                )));
            }
            let rule = self.pilot.tier_rule(item.tier);
            let limit = rule.and_then(|r| r.max_pct);
            match (item.effect.numeric_pct(), limit) {
                (Some(pct), Some(cap)) => {
                    if pct.abs() > cap {
                        return Err(ConfigError::Validation(format!(
                            "天赋 {} 的数值 {pct}% 超过{}档上限 {cap}%：\
                             超过就会盖过「等级 × 装备」两条主轴",
                            item.name,
                            item.tier.name()
                        )));
                    }
                }
                (Some(pct), None) => {
                    return Err(ConfigError::Validation(format!(
                        "天赋 {} 属于{}档，却写了数值 {pct}%：彩档靠改规则取胜，不写数值",
                        item.name,
                        item.tier.name()
                    )));
                }
                (None, Some(_)) => {}
                (None, None) => {}
            }
            // status 与效果必须自洽：不能把 Stats 标成 Pending 逃避实装，
            // 也不能把 SkillCdr 标成 Live 冒充已生效。
            match (item.status, item.effect.is_live()) {
                (TalentStatus::Live, false) => {
                    return Err(ConfigError::Validation(format!(
                        "天赋 {} 标了 Live，但效果 {:?} 还没有消费者：界面会让玩家以为它生效了",
                        item.name, item.effect
                    )));
                }
                (TalentStatus::Pending, true) => {
                    return Err(ConfigError::Validation(format!(
                        "天赋 {} 标了 Pending，但效果 {:?} 现在就能读：空标的清单不会有人维护",
                        item.name, item.effect
                    )));
                }
                _ => {}
            }
            if item.status == TalentStatus::Pending
                && item.needs.as_deref().is_none_or(str::is_empty)
            {
                return Err(ConfigError::Validation(format!(
                    "天赋 {} 是 Pending，但没写 needs：读者无法知道它在等什么",
                    item.name
                )));
            }
        }
        Ok(())
    }

    /// 六原型自检。
    ///
    /// 每条断言都对应一个**会静默发生**的错误，而不是"防御性编程"：
    ///
    /// 1. **PV 落在 92–108**：原型只该定形状，不定强弱。写成 130 PV 的坦克，
    ///    等于给"选坦克"凭空发 30% 战力，而卡面上看不出来。
    /// 2. **反向腿必须为 0**：物理原型带 `mag`、法术原型带 `atk`，就是给属性表
    ///    加回一项"写了没人读"的装饰——这正是本次要修的毛病本身。
    /// 3. **至少一个法术原型**：否则分流是空转，`mag`/`res` 仍然是装饰。
    /// 4. **穿透一律为 0**：穿透是装备的性格，不是种族的性格。
    fn check_prototypes(&self) -> Result<(), ConfigError> {
        use crate::combat::{DamageKindCfg, ProtoKeyCfg};
        use std::collections::HashSet;
        use tog_core::combat::DamageKind;
        use tog_core::power::combat_power;

        let protos = &self.combat.prototypes;
        if protos.len() != ProtoKeyCfg::ALL.len() {
            return Err(ConfigError::Validation(format!(
                "应有 {} 个原型，实际 {}",
                ProtoKeyCfg::ALL.len(),
                protos.len()
            )));
        }
        let mut seen: HashSet<ProtoKeyCfg> = HashSet::new();
        for p in protos {
            if !seen.insert(p.key) {
                return Err(ConfigError::Validation(format!(
                    "原型 {} 重复定义",
                    p.key.name()
                )));
            }
        }
        for key in ProtoKeyCfg::ALL {
            if !seen.contains(&key) {
                return Err(ConfigError::Validation(format!("缺少原型 {}", key.name())));
            }
        }
        if !protos.iter().any(|p| p.damage == DamageKindCfg::Magical) {
            return Err(ConfigError::Validation(
                "六原型里没有一个走法术：mag/res 会重新变成装饰属性".to_string(),
            ));
        }
        if !protos.iter().any(|p| p.damage == DamageKindCfg::Physical) {
            return Err(ConfigError::Validation(
                "六原型里没有一个走物理：atk/def 会重新变成装饰属性".to_string(),
            ));
        }

        // 射程：0 是"不设限"的哨兵，配置里**不许**用它。
        // 允许写 0 就等于允许某一行悄悄退回"永远够得着"，
        // 而那一行在战斗里只会表现为"比别人多打了几下"——没人会去查配置。
        for p in protos {
            if p.range == 0 {
                return Err(ConfigError::Validation(format!(
                    "原型 {} 的 range 不能为 0（0 是「不设限」哨兵，只留给未接入射程的旧夹具）",
                    p.key.name()
                )));
            }
            if p.range > 6 {
                return Err(ConfigError::Validation(format!(
                    "原型 {} 的 range = {} 超出战场纵深：棋盘单边最多 6 格，\
                     写更大的数只会让这一行永远原地不动却看不出来",
                    p.key.name(),
                    p.range
                )));
            }
        }
        // 至少要有一个近战（range 1）和一个远程（range ≥ 2）：
        // 全是近战等于没有射程系统，全是远程等于没有走位——
        // 两种都能让这一整套机制静默失效。
        if !protos.iter().any(|p| p.range == 1) {
            return Err(ConfigError::Validation(
                "没有任何原型是近战（range 1）：所有人都隔排开打，走位机制不会发生".to_string(),
            ));
        }
        if !protos.iter().any(|p| p.range >= 2) {
            return Err(ConfigError::Validation(
                "没有任何原型是远程（range ≥ 2）：射程永远够得着，走位机制不会发生".to_string(),
            ));
        }

        // 有效战力：EHP 取两条腿的几何平均，DPS 取输出腿。
        // 公式本身在 `tog_core::power::combat_power` 里，这里只做比较——
        // 与 `docs/17 §3` 的配平公式逐项相同，两处若不一致，配平表就是谎言。
        let battle = self.rules()?.battle;
        let knee = combat_power(
            &self.combat.base_stats.to_stats(),
            DamageKind::Physical,
            &battle,
        );

        for p in protos {
            let name = p.key.name();
            if p.offense() <= 0.0 {
                return Err(ConfigError::Validation(format!(
                    "原型 {name} 的输出腿为 0：它的伤害类型是 {:?}，但那一项没给数值",
                    p.damage
                )));
            }
            // 原型不许是真伤：真伤是**个人身份**（拳脚/内伤，见 `factions.ron`
            // 的 `damage` 覆盖），把它写在原型上会让整行二十多尊一起变真伤。
            if p.damage == DamageKindCfg::True {
                return Err(ConfigError::Validation(format!(
                    "原型 {name} 写着真实伤害：真伤是逐人的身份，不是原型的形状——                     原型只有物理/法术两条腿"
                )));
            }
            let (idle, idle_name) = match p.damage {
                DamageKindCfg::Physical => (p.mag, "mag"),
                DamageKindCfg::Magical => (p.atk, "atk"),
                DamageKindCfg::True => (0.0, "atk"),
            };
            if idle != 0.0 {
                return Err(ConfigError::Validation(format!(
                    "原型 {name} 走 {:?}，却给了 {idle_name}={idle}：\
                     这是一项没有任何消费者的装饰属性，会写进卡面骗玩家",
                    p.damage
                )));
            }
            if p.pen != 0.0 {
                return Err(ConfigError::Validation(format!(
                    "原型 {name} 给了穿透 {}：穿透是装备的性格，不是种族的性格",
                    p.pen
                )));
            }
            let ratio = combat_power(&p.to_stats(), p.damage.to_kind(), &battle) / knee * 100.0;
            if !(92.0..=108.0).contains(&ratio) {
                return Err(ConfigError::Validation(format!(
                    "原型 {name} 的有效战力 {ratio:.1} 超出 92–108：原型只该定形状，不该定强弱"
                )));
            }
        }
        Ok(())
    }

    fn check_enemy_curve(&self) -> Result<(), ConfigError> {
        let curve = &self.enemies.curve;
        if self.enemies.rooms.len() != 15 {
            return Err(ConfigError::Validation(format!(
                "enemies.rooms 应为 15 个房间，实际 {}",
                self.enemies.rooms.len()
            )));
        }
        for room in &self.enemies.rooms {
            // pv = base × coeff；need = pv × headroom。允许取整误差。
            let expect_pv = (f64::from(room.base) * room.coeff).round();
            if (f64::from(room.pv) - expect_pv).abs() > 1.0 {
                return Err(ConfigError::Validation(format!(
                    "第 {} 房 pv={} 与 base×coeff={expect_pv} 不符",
                    room.room, room.pv
                )));
            }
            if room.pv > 0 {
                let expect_need = (f64::from(room.pv) * curve.player_headroom).round();
                if (f64::from(room.need) - expect_need).abs() > 1.0 {
                    return Err(ConfigError::Validation(format!(
                        "第 {} 房 need={} 与 pv×headroom={expect_need} 不符",
                        room.room, room.need
                    )));
                }
            }
        }

        // 幕内 base 必须按 growth 递增（非战斗位不参与）
        for act in 1..=self.acts_count() {
            let mut prev: Option<(u8, f64)> = None;
            for room in self
                .enemies
                .rooms
                .iter()
                .filter(|r| r.act == act && r.kind != "none")
            {
                if let Some((prev_slot, prev_base)) = prev
                    && room.slot == prev_slot + 1
                {
                    let expect = prev_base * curve.growth;
                    if (f64::from(room.base) - expect).abs() > 1.5 {
                        return Err(ConfigError::Validation(format!(
                            "第 {} 房 base={} 与上一房×growth={expect:.1} 不符",
                            room.room, room.base
                        )));
                    }
                }
                prev = Some((room.slot, f64::from(room.base)));
            }
        }

        // ── 敌人五行：战斗位必须有、歇脚位必须无、五行都得露面 ──
        //
        // 这三条合起来回答的是同一个问题："五行的相克能不能真的被玩家用上？"
        // 只加字段不校验的后果是——某天有人给歇脚位填了个 `Some(Fire)`，
        // 或者把 12 个战斗位全填成同一个元素，配置照样加载成功，
        // 而相克在实机里从"战术"退化成"要么全程 ×1.15、要么全程 ×0.90"。
        let mut counts = [0u8; 5];
        let idx = |el: ElementCfg| match el {
            ElementCfg::Metal => 0,
            ElementCfg::Wood => 1,
            ElementCfg::Water => 2,
            ElementCfg::Fire => 3,
            ElementCfg::Earth => 4,
        };
        for room in &self.enemies.rooms {
            let fighting = room.kind != "none";
            match (fighting, room.element) {
                (true, None) => {
                    return Err(ConfigError::Validation(format!(
                        "第 {} 房是 {}，但没有五行标签：相克在这房恒为 1.0",
                        room.room, room.kind
                    )));
                }
                (false, Some(_)) => {
                    return Err(ConfigError::Validation(format!(
                        "第 {} 房是歇脚位，不该有五行标签",
                        room.room
                    )));
                }
                (true, Some(el)) => {
                    counts[idx(el)] += 1;
                }
                (false, None) => {}
            }
        }
        // 每行至少两房。为什么是 2 而不是 1：一局 15 房里同一行只出现一次，
        // 玩家没机会"换个行再打同一房"来比较相克收益，等于没学会这个机制。
        // 2 是"能对照一次"的最小数量，不是审美选择。
        for el in [
            ElementCfg::Metal,
            ElementCfg::Wood,
            ElementCfg::Water,
            ElementCfg::Fire,
            ElementCfg::Earth,
        ] {
            let n = counts[idx(el)];
            if n < 2 {
                return Err(ConfigError::Validation(format!(
                    "五行 {el:?} 只占 {n} 个战斗房，至少要 2 个：否则一整局里玩家没机会对照同行的两次相克"
                )));
            }
        }

        Ok(())
    }

    fn acts_count(&self) -> u8 {
        u8::try_from(self.rooms.acts.len()).unwrap_or(0)
    }

    /// 装备自检：阶梯闭合 + **逐件对账**。
    ///
    /// 前半段（阶梯累计、T 阶战力当量）是原样保留的。
    /// 后半段是 2026-12-01 新增的，它修的是 `docs/18` 第 6 条：
    /// `equipment.ron` 的 `pv_t1` 曾是一张**没有任何程序能验的声明**——
    /// 破军 75 ATK 实际只值 37 PV、冰心 50 DEF 只值 7 PV，
    /// 于是"20 件装备看着平级、实强弱差 5 倍"，玩家会自发收敛到 2–3 件。
    ///
    /// 现在每件都必须过四关：
    ///
    /// 1. **不许写不可定价属性**（`pen` / `cdr`）：穿透的价值取决于目标 DEF，
    ///    给不出单一 PV；`cdr` 至今没有消费者。写了就是装饰。
    /// 2. **反向腿必须为 0**：物理原型穿 `mag` 件、法术原型穿 `atk` 件，
    ///    引擎一分伤害都不会多打（`combat_power` 按 `kind` 取腿，不用 `max`）。
    /// 3. **速率类不超单件上限**（`docs/17 §2.2`）：攻速 +30%、暴击 +25pp、
    ///    暴伤 +0.6。超了出手间隔跌破 1 秒，ATB 观感崩坏。
    /// 4. **实算 = 声明**：把 `mods` 加到目标原型上，用
    ///    `tog_core::power::combat_power` 反算 ΔPV，必须落在 `pv_t1 ± 15%`。
    ///    这一关是重点：它让"改一个属性值而不改 pv_t1"在加载期就炸。
    ///
    /// 顺手补两条引用完整性：`material` 必须在 `materials` 里、
    /// `pantheon` 必须是 `factions.ron` 里的行之一——原来这两项没人查。
    /// 装备：阶梯、引用、白值口径、条件可定价、逐件 ΔPV、同腿跨度。
    ///
    /// # 为什么分两段
    /// 白值段回答"这件的静态强度对不对"，条件段回答"这件的动态强度能不能定价"。
    /// 两段都能独立失败，报错时才看得清是哪一半坏了——合成一段的话，
    /// "条件不可定价"会被误读成"数值写错"。
    ///
    /// # 2026-12-03：`check_rooms` 是与它配套的另一半
    /// 这一段只回答"20 件本身对不对"，不回答"它们怎么到玩家手里"。
    /// 后者是 [`Self::check_rooms`]——装备的获取入口在那一边。
    fn check_equipment(&self) -> Result<(), ConfigError> {
        use crate::combat::DamageKindCfg;
        use crate::equipment::GearStatCfg;
        use std::collections::HashSet;
        use tog_core::power::combat_power;
        let mut cumulative = 0u32;
        for tier in &self.equipment.tiers {
            if tier.tier == 1 {
                if tier.cost != 0 || tier.cumulative != 0 {
                    return Err(ConfigError::Validation("T1 的消耗必须为 0".to_string()));
                }
                continue;
            }
            cumulative += tier.cost;
            if cumulative != tier.cumulative {
                return Err(ConfigError::Validation(format!(
                    "T{} 累计消耗应为 {cumulative}，配置写 {}",
                    tier.tier, tier.cumulative
                )));
            }
            let expect_pv = (50.0 * f64::from(tier.stat_mult)).round();
            let actual = f64::from(self.equipment.pv_by_tier.get(tier.tier));
            if (actual - expect_pv).abs() > 1.0 {
                return Err(ConfigError::Validation(format!(
                    "T{} 战力当量 {actual} 与 50×stat_mult={expect_pv} 不符",
                    tier.tier
                )));
            }
        }
        if self.equipment.slots.per_god == 0 {
            return Err(ConfigError::Validation(
                "每个神祇至少要有 1 个装备槽".to_string(),
            ));
        }
        // 同名叠加上限：1 = 唯一件，3 = 可叠三件。上限不能超过槽数——
        // 写了 4 的世界里"叠四件"和"四槽"是同一个限制，玩家分不出哪个先挡住他，
        // 而 `stack_limit > per_god` 只是把一个写法错误变成一个永不触发的分支。
        let per_god = self.equipment.slots.per_god;
        for g in &self.equipment.gear {
            if g.stack_limit == 0 || g.stack_limit > per_god {
                return Err(ConfigError::Validation(format!(
                    "装备「{}」的 stack_limit = {} 越界：应在 1..={per_god}（每神槽数）之间。\
                     写 0 等于这件装备永远穿不上，写超过槽数等于这条限制永不生效",
                    g.name, g.stack_limit
                )));
            }
        }

        let battle = self.rules()?.battle;
        let t1_base = self.equipment.pv_by_tier.t1 as f32;
        let material_ids: HashSet<&str> = self
            .equipment
            .materials
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        // 只用**五行行**：这个集合喂给两处校验——
        //   ① 装备的 `pantheon` 适配：中立行没有相性装备，装备写 Neutral 等于永远吃不到加成；
        //   ② 同系共鸣 `equipment.resonance` 的键：中立凑三件同系不该有回报。
        // 若不排除中立，第 ② 条会要求为中立再写一条共鸣——而那条共鸣永远不会触发。
        let pantheon_ids: HashSet<&str> =
            self.factions.elemental().map(|p| p.id.as_str()).collect();
        let mut gear_ids: HashSet<&str> = HashSet::new();
        // 同腿跨度超过这条线就报错。20 件实测 0–2%，留 20 倍余量正是因为
        // 这条线拦的不是"数字难看"，而是**百分比被改回绝对值**这类退化。
        const MAX_SAME_LEG_SPREAD: f32 = 20.0;

        for g in &self.equipment.gear {
            if !gear_ids.insert(g.id.as_str()) {
                return Err(ConfigError::Validation(format!("装备 id 重复：{}", g.id)));
            }
            if !material_ids.contains(g.material.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "{} 的材质 {} 不在 materials 里：它永远铸造不出来",
                    g.name, g.material
                )));
            }
            if !pantheon_ids.contains(g.pantheon.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "{} 的神系 {} 不是 factions.ron 里的行之一：适配加成永远吃不到",
                    g.name, g.pantheon
                )));
            }
            if g.standing.is_empty() {
                return Err(ConfigError::Validation(format!(
                    "{} 没有任何白值：它是一件空装备",
                    g.name
                )));
            }

            // ① 白值只收五个线性属性
            for m in &g.standing {
                if !m.stat.is_white_stat() {
                    return Err(ConfigError::Validation(format!(
                        "{} 的白值写了{}：速率类的上限是绝对量（攻速 +30% / 暴击 +25pp /\
                         暴伤 +0.6），按百分比给会让「暴击 ×1.25」在刺客身上是 +3.75pp、\
                         在战士身上是 0——同一句话两个意思，给不出一个 PV。\
                         穿透看目标 DEF、冷却没有消费者，同样进不了白值。\
                         这四项只能写进 `cond` 的 Gain",
                        g.name,
                        m.stat.name()
                    )));
                }
                if m.pct.abs() < 1e-6 {
                    return Err(ConfigError::Validation(format!(
                        "{} 的白值里 {} 写了 0%：它是一件空装备的一半",
                        g.name,
                        m.stat.name()
                    )));
                }
            }

            // ② 代价必须全为负，且不能把白值吃光
            let mut draw_sum = 0.0f32;
            for m in &g.drawback {
                if m.pct >= 0.0 {
                    return Err(ConfigError::Validation(format!(
                        "{} 的 drawback 写了 {} {:+.2}：代价必须是负数，\
                         正数该写进 standing",
                        g.name,
                        m.stat.name(),
                        m.pct
                    )));
                }
                if !m.stat.is_white_stat() {
                    return Err(ConfigError::Validation(format!(
                        "{} 的 drawback 写了{}：它不在白值口径里，扣它也表达不了代价",
                        g.name,
                        m.stat.name()
                    )));
                }
                draw_sum += -m.pct;
            }
            let white_sum: f32 = g.standing.iter().map(|m| m.pct).sum();
            if draw_sum >= white_sum {
                return Err(ConfigError::Validation(format!(
                    "{} 的代价合计 {:.0}% 不小于白值合计 {:.0}%：\
                     这不再是取舍，是一件净负装备",
                    g.name,
                    draw_sum * 100.0,
                    white_sum * 100.0
                )));
            }

            let proto = self.combat.prototype(g.target_proto).ok_or_else(|| {
                ConfigError::Validation(format!(
                    "{} 的目标原型 {:?} 不存在",
                    g.name, g.target_proto
                ))
            })?;
            let kind = proto.damage.to_kind();

            // ③ 反向腿：白值和代价都不许碰它
            // 真伤两条腿都读（取 max），没有"反向腿"，故为 `None`。
            let idle: Option<(GearStatCfg, &str)> = match proto.damage {
                DamageKindCfg::Physical => Some((GearStatCfg::Mag, "mag")),
                DamageKindCfg::Magical => Some((GearStatCfg::Atk, "atk")),
                DamageKindCfg::True => None,
            };
            if let Some((idle_stat, _)) = idle
                && let Some(m) = g
                    .standing
                    .iter()
                    .chain(g.drawback.iter())
                    .find(|m| m.stat == idle_stat)
            {
                return Err(ConfigError::Validation(format!(
                    "{} 装在{}身上却给了{} {:+.0}%：{} 只读{}，这一项一分伤害都不会多打",
                    g.name,
                    g.target_proto.name(),
                    idle_stat.name(),
                    m.pct * 100.0,
                    g.target_proto.name(),
                    match proto.damage {
                        DamageKindCfg::Physical => "atk",
                        DamageKindCfg::Magical => "mag",
                        DamageKindCfg::True => "atk/mag",
                    }
                )));
            }

            // ④ 条件必须可定价，否则整件装备不可验
            let Some(pool) = g.standing_pool(kind) else {
                let bad = g
                    .cond
                    .first()
                    .map(|c| format!("{} → {}", c.when.describe(), c.burst.describe()))
                    .unwrap_or_default();
                return Err(ConfigError::Validation(format!(
                    "{} 的条件「{bad}」给不出单一 PV：收益取决于一局打了几次/杀了几个，\
                     而局长是变量。可定价的只有「每 N 击 ×m」「每 N 受击免一次」\
                     「跌破 X% 回 p」（见 tog_core::gear::price）",
                    g.name
                )));
            };
            for c in &g.cond {
                if let crate::equipment::TriggerCfg::EveryNthHit(0)
                | crate::equipment::TriggerCfg::EveryNthHurt(0) = c.when
                {
                    return Err(ConfigError::Validation(format!(
                        "{} 的条件周期是 0：它永远不会触发",
                        g.name
                    )));
                }
            }

            // ⑤ 实算 = 声明
            let base = proto.to_stats();
            let p0 = combat_power(&base, kind, &battle).max(f32::EPSILON);
            let p1 = combat_power(&tog_core::gear::apply_standing(base, &pool), kind, &battle);
            let got = (p1 / p0 - 1.0) * 100.0;
            let want = g.pv_t1 as f32;
            if want <= 0.0 || want > t1_base {
                return Err(ConfigError::Validation(format!(
                    "{} 的 pv_t1={} 越界：它必须在 1..={t1_base}（T1 基准当量）之间",
                    g.name, g.pv_t1
                )));
            }
            if (got - want).abs() > want * 0.15 {
                return Err(ConfigError::Validation(format!(
                    "{} 声明 {} PV，实算 {got:.1} PV（偏差 {:+.1}）：\
                     改白值或改条件都必须同步改 pv_t1，否则这张表又变回不可验的声明",
                    g.name,
                    g.pv_t1,
                    got - want
                )));
            }

            // ⑥ 同腿跨度：同一套百分比落到同伤害类型的其他原型上，收益该几乎一致。
            //
            // **只算同腿。** 物理件落到法师身上收益为 0，那不是缺陷，是分工——
            // 把跨腿也计入，跨度会永远在 60% 以上，这个指标就失去意义
            // （B 阶段报的"中位 74%"正是含跨腿口径，详见 docs/04 §3.7）。
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for key in crate::combat::ProtoKeyCfg::ALL {
                let Some(p) = self.combat.prototype(key) else {
                    continue;
                };
                if p.damage != proto.damage {
                    continue;
                }
                let b = p.to_stats();
                let q0 = combat_power(&b, kind, &battle).max(f32::EPSILON);
                let q1 = combat_power(&tog_core::gear::apply_standing(b, &pool), kind, &battle);
                let d = (q1 / q0 - 1.0) * 100.0;
                lo = lo.min(d);
                hi = hi.max(d);
            }
            let spread = (hi - lo) / hi.max(1e-6) * 100.0;
            if spread > MAX_SAME_LEG_SPREAD {
                return Err(ConfigError::Validation(format!(
                    "{} 的同腿跨度 {spread:.0}% 超过 {MAX_SAME_LEG_SPREAD:.0}%：\
                     同一件装备对同伤害类型的原型收益差这么多，\
                     说明白值被写回了绝对值（绝对值「缺什么补什么」）",
                    g.name
                )));
            }
        }

        if self.equipment.gear.len() != 20 {
            return Err(ConfigError::Validation(format!(
                "应有 20 件成装，实际 {}（docs/04 §3）",
                self.equipment.gear.len()
            )));
        }

        // ── 同系共鸣：key 必须正好是五行各行 ──────────────
        //
        // 少一个 → 该阵营凑满三件同系装备也没有回报，玩家会觉得"这条没做"；
        // 多一个 → 那条永远不会被触发。两种都是静默失效。
        let res = &self.equipment.resonance;
        if res.len() != pantheon_ids.len() {
            return Err(ConfigError::Validation(format!(
                "同系共鸣有 {} 条，五行有 {} 行：每一行都该有一条",
                res.len(),
                pantheon_ids.len()
            )));
        }
        for key in res.keys() {
            if !pantheon_ids.contains(key.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "同系共鸣的 {key} 不是 factions.ron 里的行之一：这条共鸣永远不会被触发"
                )));
            }
        }
        Ok(())
    }

    /// 房型产出与装备获取入口。
    ///
    /// # 这一节存在的理由
    ///
    /// `docs/18` 第 13 条债务是"装备铸造 / 淬炼：`equipment.ron` 有 6 基础件 +
    /// 20 成装，无铸造代码"。查到底，根因不是"没写铸造"，
    /// 是**两处声明从来没被读过**：
    ///
    /// - `equipment.ron` 的 `materials[].drops`（哪种房掉哪种基础件）
    /// - `rooms.ron` 的 `room_types[].grants`（这种房给什么）
    ///
    /// 两者都在 RON 里，都不在 Rust 结构里，于是 serde 静默忽略。
    /// 补了结构之后，这一节负责回答"补得对不对"——它验五件事：
    ///
    /// 1. 房型 id 唯一
    /// 2. `materials[].drops` 里的每个 id 都真实存在（写错 = 那种材质永远不掉）
    /// 3. `forge_dirs` 等于该材质下的成装数（写多 = 有一个方向是空的）
    /// 4. 声明了 `Faith` / `ForgeStones` 的房型，`reward` 必须与 `economy.ron` 一致
    /// 5. 声明了 `BasicGearForge` 的房型，必须真的有材质会在那里掉
    ///
    /// 第 4 条抓的是"两个字段都在、只有一个被读"。BOSS 房的
    /// `reward.forge_stones` 原来是 0 而 `economy.forge_stone.room_rewards.boss`
    /// 是 150——两处差了整整一整档，而两份配置都没错，只是有一份没人看。
    fn check_rooms(&self) -> Result<(), ConfigError> {
        use crate::rooms::GrantCfg;
        use std::collections::HashSet;

        let mut ids: HashSet<&str> = HashSet::new();
        for r in &self.rooms.room_types {
            if !ids.insert(r.id.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "房型 id 重复：{}（`materials[].drops` 按 id 引用它，重复后无法定位）",
                    r.id
                )));
            }
        }

        // ② + ③ 基础件的掉落与铸造方向
        for m in &self.equipment.materials {
            for d in &m.drops {
                if !ids.contains(d.as_str()) {
                    return Err(ConfigError::Validation(format!(
                        "{} 的 drops 里有 `{d}`，而 rooms.ron 没有这个房型：\
                         这种基础件在那类房里永远不会掉，且不会有任何报错",
                        m.name
                    )));
                }
            }
            let dirs = self.equipment.forge_targets(&m.id);
            if dirs.is_empty() {
                return Err(ConfigError::Validation(format!(
                    "{} 没有任何成装可铸：拿到它等于拿到一块废铁",
                    m.name
                )));
            }
            if usize::from(m.forge_dirs) != dirs.len() {
                return Err(ConfigError::Validation(format!(
                    "{} 的 forge_dirs 写 {}，而该材质下有 {} 件成装：\
                     多出来的方向是空的（玩家看得到选项、铸不出东西），\
                     少写则有一件永远铸不出来",
                    m.name,
                    m.forge_dirs,
                    dirs.len()
                )));
            }
        }

        // ④ 房型奖励与 economy.ron 一致
        for r in &self.rooms.room_types {
            if r.grants.contains(&GrantCfg::Faith)
                && let Some(expect) = self.expected_room_faith(&r.id)
                && r.reward.faith != expect
            {
                return Err(ConfigError::Validation(format!(
                    "{} 的 reward.faith = {}，而 economy.faith.room_rewards 是 {expect}：\
                     两个字段都在，只有一个会被读",
                    r.name, r.reward.faith
                )));
            }
            if r.grants.contains(&GrantCfg::ForgeStones)
                && let Some(expect) = self.expected_room_stones(&r.id)
                && r.reward.forge_stones != expect
            {
                return Err(ConfigError::Validation(format!(
                    "{} 的 reward.forge_stones = {}，而 economy.forge_stone.room_rewards 是 {expect}",
                    r.name, r.reward.forge_stones
                )));
            }
        }

        // ⑤ "给基础件"必须真的接得上掉落表
        for r in &self.rooms.room_types {
            if r.grants.contains(&GrantCfg::BasicGearForge)
                && self.equipment.materials_dropping(&r.id).is_empty()
            {
                return Err(ConfigError::Validation(format!(
                    "{} 声明了 BasicGearForge，而 equipment.ron 里没有任何材质的 drops \
                     含 `{}`：这个房型说它给基础件，实际什么都不会掉",
                    r.name, r.id
                )));
            }
        }

        // ⑥ 薪火 → 神火这条链上的每个数都得能用
        //
        // 这一节的存在理由是神火已经改成**双向**（能烧能添）。在此之前
        // `max_extra` / `ember_per_ignite` 这类字段不存在，也就没有"配错了"
        // 这回事；现在它们任何一个为 0，症状都是"添薪永远点不着"或者
        // "点火不要钱"，而配置读进来不会报错。
        let flame = &self.rooms.flame;
        if flame.ember_per_ignite == 0 {
            return Err(ConfigError::Validation(
                "flame.ember_per_ignite = 0：添薪门槛为 0 意味着每攒 1 点柴就能点火，\
                 神火会退化成无限重打"
                    .into(),
            ));
        }
        if flame.max_extra > 4 {
            return Err(ConfigError::Validation(format!(
                "flame.max_extra = {}：上限最多比起手多 4 点。每多 1 点就是一次\
                 「敌 −15% 重打」，`docs/22 §8` 的地图长度是按 3 + 2 反推的，\
                 再高就等于取消失败",
                flame.max_extra
            )));
        }
        if flame.ember_on_forge == 0 && flame.ember_on_tier_up == 0 {
            return Err(ConfigError::Validation(
                "flame 的两种薪火来源都是 0：神火将永远只有起手那几点，\
                 而玩家看不到任何理由——这正是接薪火之前的状态"
                    .into(),
            ));
        }
        // 助燃是薪火的第二个出口。它为 0 时那个按钮永远点不着，
        // 而界面上仍会写"J 助燃"——一个永远失败的提示比没有提示更伤。
        if flame.ember_per_burn == 0 {
            return Err(ConfigError::Validation(
                "flame.ember_per_burn = 0：助燃门槛为 0 意味着每次整备都能白拿一件成装，\
                 装备线会从'掉落 + 淬炼石'退化成'薪火免费商店'"
                    .into(),
            ));
        }
        // 装备是永久的、容错是一次性的。战力比保险便宜时，添薪永远不是选项，
        // 两个出口死掉一个——而它看起来仍然像"有选择"。
        if flame.ember_per_burn < flame.ember_per_ignite {
            return Err(ConfigError::Validation(format!(
                "flame.ember_per_burn = {} 低于 ember_per_ignite = {}：\
                 胜利品（永久装备）不该比保险（一次重打）便宜，否则没人会存火",
                flame.ember_per_burn, flame.ember_per_ignite
            )));
        }
        // 一次添薪换的香火不能超过一波 BOSS 的量级：否则"火满之后"
        // 添薪会变成比打怪更划算的香火来源，而它是不需要战斗的。
        let boss_faith = self.economy.faith.room_rewards.boss;
        if flame.ember_to_faith > boss_faith {
            return Err(ConfigError::Validation(format!(
                "flame.ember_to_faith = {}，超过 BOSS 房一波的香火（{boss_faith}）：\
                 火满之后添薪会比打 BOSS 更划算，而它不需要战斗",
                flame.ember_to_faith
            )));
        }
        if flame.cap() > 9 {
            return Err(ConfigError::Validation(format!(
                "神火上限 {} 超过 9：HUD 按点数画圈（●○），超过 9 个就读不清了。\
                 真要更长的容错，改成按数值显示，别悄悄把上限调高",
                flame.cap()
            )));
        }

        // ⑦ 棋手血量：它是这一局真正的命，配错了就是"一局活不过两败"
        let life = &self.rooms.life;
        if life.max == 0 {
            return Err(ConfigError::Validation(
                "life.max = 0：血量是单局的命，为 0 等于开局即死".into(),
            ));
        }
        if life.loss_base == 0 {
            return Err(ConfigError::Validation(
                "life.loss_base = 0：输一波不掉血，血量就成了一个永远满着的装饰".into(),
            ));
        }
        // 满伤一击不能直接把人打死：那会让"最大伤害"退化成"秒杀"，
        // 而"差一口气"这条最有价值的失败体验就永远读不出来了。
        let worst = life.loss_base.saturating_add(life.loss_per_foe_hp);
        if worst * 2 > life.max {
            return Err(ConfigError::Validation(format!(
                "最重一击 {worst} 是血量上限 {} 的一半以上：把把都是两下死，\
                 血量就退化成'再来两次'，而不是一条能读出'输得多惨'的曲线",
                life.max
            )));
        }

        Ok(())
    }

    /// 某房型按 `economy.ron` 该给多少香火。没有对应项时返回 `None`。
    fn expected_room_faith(&self, room: &str) -> Option<u32> {
        let r = &self.economy.faith.room_rewards;
        match room {
            "battle" => Some(r.battle),
            "elite" => Some(r.elite),
            "boss" => Some(r.boss),
            _ => None,
        }
    }

    /// 某房型按 `economy.ron` 该给多少淬炼石。没有对应项时返回 `None`。
    ///
    /// 非战斗房（商店/献祭/神谕）在 economy 里没有淬炼石投放，所以是 `None`——
    /// `None` 不是"给 0"，是"这一项没有权威来源，不在这条校验里"。
    fn expected_room_stones(&self, room: &str) -> Option<u32> {
        let r = &self.economy.forge_stone.room_rewards;
        match room {
            "elite" => Some(r.elite),
            "boss" => Some(r.boss),
            "event" => Some(r.event_option),
            _ => None,
        }
    }

    /// 当前**声明了但还没有消费者**的 `grants` 种类，按枚举声明顺序去重。
    ///
    /// 这不是"统计信息"，是 `docs/18` 债务表的可执行版本：
    /// `未接线产出清单与债务表对得上` 断言它的内容，于是"实现了一条却没更新
    /// 债务表"会红——而"实现了却仍被列为未实现"同样会红。
    ///
    /// 顺序按 [`GrantCfg::ALL`]，不按房型遍历顺序：后者会让
    /// "删掉一个房型"也把这条断言弄红，而那次删除与"哪个产出没接线"无关。
    #[must_use]
    pub fn unwired_grants(&self) -> Vec<crate::rooms::GrantCfg> {
        use crate::rooms::GrantCfg;
        GrantCfg::ALL
            .iter()
            .copied()
            .filter(|g| !g.is_wired() && self.rooms.room_types.iter().any(|r| r.grants.contains(g)))
            .collect()
    }

    fn check_factions(&self) -> Result<(), ConfigError> {
        let pantheons = &self.factions.pantheons;
        // ══ 5 行 + 0~1 个中立行 ═════════════════════════════
        //
        // 5 行对应五行。行数是**骨架**，不是内容量——它决定羁绊档位
        // （3/5/7 人档要凑得出同系）与相克环（5 条边正好成环）。
        //
        // 【S2 为什么允许第 6 个行】
        // 设计案的公共牌池是 116 = 108 将 + 8 张中立「江湖客」。
        // 中立卡要能进商店、要能上棋盘、要有一张卡面，就得有一个
        // `PantheonCfg` 兜住它（`Card.pantheon_id`、`PantheonView` 都要求这个壳）。
        // 所以它不是"第六行"，而是**一个被布尔标记排除在五行之外的容器**：
        //   - 五行各一的计数只看 `!is_neutral`（否则中立的占位 element 会撞车）；
        //   - 108 名册、每行 21..=22、六原型各一，全部只对五行行生效；
        //   - 中立的 8 尊单独校验（张数 / 阶位分布 / 机制签名）。
        // 把中立写进 `pantheons` 而不是另开一个顶层数组，是因为
        // `cards.rs::hero_pool` 遍历 `pantheons` 建卡——另开数组就得在那里
        // 再写一次"合并"，而合并处漏一次就是"中立卡配置里有、商店里永远刷不到"。
        let elemental: Vec<&_> = pantheons.iter().filter(|p| !p.is_neutral).collect();
        let neutrals: Vec<&_> = pantheons.iter().filter(|p| p.is_neutral).collect();
        if elemental.len() != 5 {
            return Err(ConfigError::Validation(format!(
                "应定义 5 个五行行（金木水火土），实际 {}",
                elemental.len()
            )));
        }
        if neutrals.len() > 1 {
            return Err(ConfigError::Validation(format!(
                "有 {} 个中立行，应至多 1 个——FactionsFile::neutral() 返回单数",
                neutrals.len()
            )));
        }
        // 只收五行：下面用它校验 `loadouts[].pantheons` 的引用。
        // 流派是"一行一套"（5 套），中立不构成流派——放进来会让
        // "为江湖客写一套 loadout"变成合法配置，而那套流派的机制无处可落。
        let ids: Vec<&str> = elemental.iter().map(|p| p.id.as_str()).collect();
        // 五行必须各出现一次：两行同属一个 element 会让相克环少一条边，
        // 而症状只是"某个方向永远不克制"，不会报错。
        for want in [
            tog_core::Element::Metal,
            tog_core::Element::Wood,
            tog_core::Element::Water,
            tog_core::Element::Fire,
            tog_core::Element::Earth,
        ] {
            let n = elemental
                .iter()
                .filter(|p| p.element.to_element() == want)
                .count();
            if n != 1 {
                return Err(ConfigError::Validation(format!(
                    "五行 {} 有 {n} 个行归属，应恰好 1 个——相克是五行成环，重复会让环断开",
                    want.name()
                )));
            }
        }

        // ══ 108 张全量名册的可测性 ══════════════════════════
        //
        // S1 的口径（每行 6 尊、六原型各一、(原型,战技) 全表唯一）在 30 张时成立，
        // 到 108 就**必须换**——108 > 6×5，逐位唯一在算术上不可能。
        // 硬留着那条断言只有两种下场：要么配置永远加载不了，
        // 要么有人把它删掉，然后"机制重复率"这句话再没人验。
        //
        // 换成的口径分三层，每层都对应一种"配错了但不报错"的形态：
        //   ① 行内覆盖：某行只有 1 个原型 → 该行凑不出某种形状的三人队，
        //      而"看关卡配阵容"正是相克机制的前提；
        //   ② 全局覆盖：(原型,战技) 的 30 种组合有缺 → 某类打法根本不存在，
        //      S2 验收① 的"可区分组合数 ≥30"当场不成立；
        //   ③ 单组上限：某一组堆到 7 张 → 那 7 张进战斗后逐位可互换，
        //      正是设计案担心的"退化成数值大小排序"。
        let mut art_pairs: std::collections::HashMap<(String, tog_core::Art), usize> =
            std::collections::HashMap::new();
        let mut total_gods = 0usize;
        let mut rank1 = 0usize;
        let mut seen_ids: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
        let mut earth_r5 = 0usize;

        for pantheon in &elemental {
            total_gods += pantheon.gods.len();
            // 21~22 是设计案给的分布（108 除不尽 5）。放宽到 25 会让
            // "每行六原型各 1 尊"变得廉价的容易，收紧到 21 则一改名册就炸。
            if !(21..=22).contains(&pantheon.gods.len()) {
                return Err(ConfigError::Validation(format!(
                    "行 {} 有 {} 尊将，应在 21..=22（108 尊按五行分摊，设计案：金22 木22 水21 火22 土21）",
                    pantheon.id,
                    pantheon.gods.len()
                )));
            }
            let cores = pantheon
                .gods
                .iter()
                .filter(|g| g.role.eq_ignore_ascii_case("Core"))
                .count();
            if cores != 1 {
                return Err(ConfigError::Validation(format!(
                    "行 {} 有 {cores} 个 Core，应恰好 1 个——一行只有一个招牌位；\
                     而且 `demo_picks`（`board.rs`）按 `god_by_role(\"Core\")` 取人，\
                     两个 Core 就成了抽签（查到哪个由配置顺序决定）",
                    pantheon.id
                )));
            }
            let mut ranks: Vec<u8> = Vec::new();
            for god in &pantheon.gods {
                if !(1..=5).contains(&god.rank) {
                    return Err(ConfigError::Validation(format!(
                        "{} 的阶位是 {}，应在 1..=5（S1 已从 6 阶收敛到 5 阶）",
                        god.name, god.rank
                    )));
                }
                ranks.push(god.rank);
                if god.rank == 1 {
                    rank1 += 1;
                }
                if pantheon.element.to_element() == tog_core::Element::Earth && god.rank == 5 {
                    earth_r5 += 1;
                }
                // id 唯一性：id 进的是存档与卡面标识，重了会静默覆盖
                if let Some(other) = seen_ids.insert(god.id.as_str(), god.name.as_str()) {
                    return Err(ConfigError::Validation(format!(
                        "{} 与 {} 的 id 都是「{}」——id 进存档与卡面标识，重了会静默覆盖",
                        god.name, other, god.id
                    )));
                }
                *art_pairs
                    .entry((format!("{:?}", god.proto), god.art.to_art()))
                    .or_insert(0) += 1;
            }
            // 六原型各至少一尊：不用 sort + dedup，是因为 `ProtoKeyCfg`
            // 没有 Ord；按 ALL 逐个数反而更直白，报错也能说出**缺哪一个**。
            for proto in ProtoKeyCfg::ALL {
                if !pantheon.gods.iter().any(|g| g.proto == proto) {
                    return Err(ConfigError::Validation(format!(
                        "行 {} 没有 {:?} 原型——该行凑不出这种形状的三人队，\
                         \"看关卡配阵容\"在这一行内失效",
                        pantheon.id, proto
                    )));
                }
            }
            // 1 阶与 5 阶都必须在场：1 阶决定 Lv1 能不能凑出三人羁绊，
            // 5 阶决定这一行有没有"改变规则"级核心。
            if !ranks.contains(&1) || !ranks.contains(&5) {
                return Err(ConfigError::Validation(format!(
                    "行 {} 的阶位缺 1 阶或 5 阶（实际最小 {:?} 最大 {:?}）——\
                     早期凑不出队，或后期没有核心",
                    pantheon.id,
                    ranks.iter().min(),
                    ranks.iter().max()
                )));
            }
        }

        // ══ 中立「江湖客」：8 尊，不属五行 ═══════════════════
        //
        // 设计案只说"108 将 + 8 张中立江湖客"，没有给这 8 张任何机制定义。
        // 机制是这一轮定的，写在 `config/factions.ron` 的中立行注释里，要点三条：
        //   ① 不入五行 → 不吃相克、也不被相克（`element_of` 返回 None）
        //   ② 不计羁绊 → 不给羁绊，也不占某一行的尊数
        //   ③ 借势     → 自身按**全场最高一行**的羁绊档位吃加成
        //
        // 第 ③ 条是这套卡能成立的关键：若中立卡完全不吃羁绊，它在中后期
        // 就是废牌（同行卡吃 12%~20% 时它是白板）；若它自己也能凑羁绊，
        // 五行的"凑同行"就被绕开了，骨架当场塌掉。
        // "吃最高档但不计入"是唯一同时满足两者的解——它永远不落后于场上
        // 最强者，但永远推进不了档位。玩家因此会把中立当"过渡格"，
        // 而不是"更优解"。
        if let Some(neutral) = neutrals.first() {
            if neutral.gods.len() != 8 {
                return Err(ConfigError::Validation(format!(
                    "中立行有 {} 尊，应为 8（设计案：116 = 108 将 + 8 张江湖客）",
                    neutral.gods.len()
                )));
            }
            // 阶位分布 [0, 2, 3, 2, 1] = 8。
            //
            // **一阶刻意给 0 张**：Lv1 商店只出 1–2 阶，一阶中立卡会占掉
            // "同行第二尊"的位置，而中立卡不计数——起手凑三人羁绊的方差
            // 会被它放大。中立的价值在"缺一格时补位"，而缺一格发生在
            // 第 3 席之后，那时玩家已经在 Lv2 以上。
            //
            // 5 阶只给 1 张（晁盖）：5 阶是"改变规则"级核心位，
            // 而 `check_shop` 钉死了五行 5 阶共 11 尊。中立若多给，
            // 五行玩家抽到**本行**核心的概率会被稀释——那不是平衡问题，
            // 是"G1 断言（土行 ≥2 尊 5 阶）想保证的事被绕过了"。
            let mut nrank = [0u32; 5];
            for god in &neutral.gods {
                if !(1..=5).contains(&god.rank) {
                    return Err(ConfigError::Validation(format!(
                        "中立 {} 的阶位是 {}，应在 1..=5",
                        god.name, god.rank
                    )));
                }
                nrank[usize::from(god.rank) - 1] += 1;
                if let Some(other) = seen_ids.insert(god.id.as_str(), god.name.as_str()) {
                    return Err(ConfigError::Validation(format!(
                        "中立 {} 与 {} 的 id 都是「{}」——id 进存档，重了会静默覆盖",
                        god.name, other, god.id
                    )));
                }
                // 机制签名**必须**纳入同一张表：中立卡同样进战斗，
                // 若把它们排除在统计外，某组就可能从 6 张涨到 7 张
                // 而没有任何东西报警——那正是"退化成数值排序"的形态。
                *art_pairs
                    .entry((format!("{:?}", god.proto), god.art.to_art()))
                    .or_insert(0) += 1;
            }
            for (i, want) in [0u32, 2, 3, 2, 1].into_iter().enumerate() {
                if nrank[i] != want {
                    return Err(ConfigError::Validation(format!(
                        "中立 {} 阶有 {} 尊，应为 {want} 尊（合计 8）",
                        i + 1,
                        nrank[i]
                    )));
                }
            }
            // 八张必须覆盖 ≥3 个原型：全 Warrior 的"中立"等于给所有阵容
            // 多发一张战士，补位就成了单向的。
            let protos: usize = ProtoKeyCfg::ALL
                .iter()
                .filter(|p| neutral.gods.iter().any(|g| g.proto == **p))
                .count();
            if protos < 3 {
                return Err(ConfigError::Validation(format!(
                    "中立 8 尊只覆盖了 {protos} 个原型，应 ≥3——补位要能补不同的形状"
                )));
            }
        }

        if total_gods != 108 {
            return Err(ConfigError::Validation(format!(
                "五行应有 108 尊将（设计案名册，另有 8 张中立不在其中），实际 {total_gods}"
            )));
        }
        // 30 种组合全覆盖：6 原型 × 5 战技，少一种就是"这类打法不存在"。
        // 这条同时是 S2 验收① 的代码形态——它不测"重复率"，测**可区分度**。
        for proto in ProtoKeyCfg::ALL {
            for art in [
                tog_core::Art::Swift,
                tog_core::Art::Cleave,
                tog_core::Art::Charge,
                tog_core::Art::Bulwark,
                tog_core::Art::LastStand,
            ] {
                if !art_pairs.contains_key(&(format!("{proto:?}"), art)) {
                    return Err(ConfigError::Validation(format!(
                        "缺少 ({proto:?}, 「{}」) 这组机制签名——这类打法在 108 尊里一张都没有",
                        art.name()
                    )));
                }
            }
        }
        // 单组上限 6：108/30 = 3.6，均匀时每组 3~4 张。堆到 7 就说明
        // 某类原型被过度使用，而那 7 张进战斗后逐位可互换。
        for (key, n) in &art_pairs {
            if *n > 6 {
                return Err(ConfigError::Validation(format!(
                    "({}, 「{}」) 有 {n} 张——同原型同战技的牌进战斗后逐位可互换，\
                     单组上限是 6（108/30 = 3.6，堆到这里说明原型分配失衡）",
                    key.0,
                    key.1.name()
                )));
            }
        }
        // G2：一阶占比。一阶太多会让 Lv1 商店刷出一堆后期没人要的牌，
        // 也让"升阶"这件事失去意义。28% 是设计案给的口径（34/108 = 31.5% 不合格）。
        let pct1 = rank1 as f64 / total_gods as f64;
        if pct1 > 0.28 {
            return Err(ConfigError::Validation(format!(
                "一阶占 {rank1}/{total_gods} = {:.1}%，应 ≤28%（G2）",
                pct1 * 100.0
            )));
        }
        // G1：土行必须有 2 尊 5 阶。S1 之前土行 5 阶是 0，
        // 而 5 阶是"改变规则"级核心——土行玩家打到终局没有核心可抽。
        if earth_r5 < 2 {
            return Err(ConfigError::Validation(format!(
                "土行只有 {earth_r5} 尊 5 阶，应 ≥2（G1）——否则土行终局没有核心可抽"
            )));
        }

        let tag_ids: Vec<&str> = self.factions.tags.iter().map(|t| t.id.as_str()).collect();
        if tag_ids.len() != 11 {
            return Err(ConfigError::Validation(format!(
                "应有 11 个词条，实际 {}",
                tag_ids.len()
            )));
        }
        for loadout in &self.factions.loadouts {
            for tag in &loadout.tags {
                if !tag_ids.contains(&tag.as_str()) {
                    return Err(ConfigError::Validation(format!(
                        "流派 {} 引用了不存在的词条 {tag}",
                        loadout.id
                    )));
                }
            }
            for pantheon in &loadout.pantheons {
                if !ids.contains(&pantheon.as_str()) {
                    return Err(ConfigError::Validation(format!(
                        "流派 {} 引用了不存在的阵营 {pantheon}",
                        loadout.id
                    )));
                }
            }
        }

        // 每张掉落权重表合计必须为 100，否则"权重"失去可比性
        for (room, weights) in [
            ("battle", self.factions.drop_weights.battle),
            ("elite", self.factions.drop_weights.elite),
            ("event", self.factions.drop_weights.event),
            ("shop", self.factions.drop_weights.shop),
        ] {
            let sum: u32 = weights.entries().iter().map(|(_, w)| *w).sum();
            if sum != 100 {
                return Err(ConfigError::Validation(format!(
                    "{room} 掉落权重合计 {sum}，应为 100"
                )));
            }
        }

        self.check_arts()?;

        // ── 五行羁绊的三档 ────────────────────────────────
        //
        // 三条，每条都对应一个"配错了但不会报错"的形态：
        // - 第一档 < 2 等于给全队白送战力（一个人也算羁绊）；
        // - 档位不递增会让"凑 5 个反而比 3 个弱"，玩家只会以为系统坏了；
        // - 加成越界（≤0 或 >25%）不是"凑一凑"而是"不凑就别玩"。
        let tiers = &self.factions.resonance.tiers;
        if tiers.is_empty() {
            return Err(ConfigError::Validation(
                "五行羁绊没有任何档位：那等于这条规则不存在".to_string(),
            ));
        }
        if tiers[0].count < 2 {
            return Err(ConfigError::Validation(format!(
                "五行羁绊的第一档门槛是 {}，必须 ≥ 2——写 1 等于给全队一份白送的战力",
                tiers[0].count
            )));
        }
        let mut prev = 0u8;
        for t in tiers {
            if t.count <= prev {
                return Err(ConfigError::Validation(format!(
                    "五行羁绊的档位门槛必须严格递增，{} 出现在 {} 之后",
                    t.count, prev
                )));
            }
            prev = t.count;
            if !(0.0..=0.25).contains(&t.pct) || t.pct <= 0.0 {
                return Err(ConfigError::Validation(format!(
                    "五行羁绊 {} 人档的加成是 {:.3}，应在 (0, 0.25] 内——\
                     超过 25% 就不是「凑一凑」，而是「不凑就别玩」",
                    t.count, t.pct
                )));
            }
        }
        // ══ 战斗定位（2026-12-07）═══════════════════════════
        //
        // 三条，每条对应一种"配了但不起作用"的形态：
        //   ① 功能定位缺失：卡面写"主将"，打起来按坦克选靶；
        //   ② 五个功能里有没人用的：那条定位只是配置里的词，不是设计里的角色；
        //   ③ 真伤占比失控：全员真伤等于取消"物理/法术/真实"三分。
        let mut funcs: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for pantheon in pantheons {
            for god in &pantheon.gods {
                *funcs.entry(format!("{:?}", god.func)).or_insert(0) += 1;
            }
        }
        for func in crate::factions::FuncCfg::ALL {
            let key = format!("{func:?}");
            let n = funcs.get(&key).copied().unwrap_or(0);
            if n == 0 {
                return Err(ConfigError::Validation(format!(
                    "功能定位「{key}」没有任何英雄使用——它在设计里是一个角色，                     不是配置里一个可选的词"
                )));
            }
        }
        // 主将/坦克/法师/辅助是骨架，每种至少 5 尊；召唤是特色位，至少 1 尊即可。
        for (key, floor) in [("Carry", 5usize), ("Guard", 5), ("Mage", 5), ("Support", 5)] {
            let n = funcs.get(key).copied().unwrap_or(0);
            if n < floor {
                return Err(ConfigError::Validation(format!(
                    "功能定位「{key}」只有 {n} 尊，应 ≥{floor}——                     少于这个数，该位置在多数阵容里都凑不出可换的人"
                )));
            }
        }
        // 真伤是有代价的第三腿（`true_damage.mult` < 1）。超过 8 尊（108 的 7%）
        // 就不再是"拳脚高手的性格"，而是"一整套更优的伤害类型"。
        let true_gods = pantheons
            .iter()
            .flat_map(|p| p.gods.iter())
            .filter(|g| g.damage == Some(crate::combat::DamageKindCfg::True))
            .count();
        if true_gods > 8 {
            return Err(ConfigError::Validation(format!(
                "有 {true_gods} 尊带真实伤害，应 ≤8——真伤无视减免，                 超过这个数就变成「更优的伤害类型」而不是少数人的性格"
            )));
        }

        // ══ 词条的战斗面（连携）════════════════════════════
        //
        // 顺序表必须与词条键集**完全一致**：多一个 id 是错字，少一个 id
        // 等于那条词条永远不被结算——而两种情况都不会在战斗里报错。
        let order = &self.factions.axis_resolve_order;
        if order.len() != self.factions.tags.len() {
            return Err(ConfigError::Validation(format!(
                "axis_resolve_order 有 {} 项，词条有 {} 条——顺序表漏一条，\
                 那条词条就永远不会被点亮",
                order.len(),
                self.factions.tags.len()
            )));
        }
        let mut order_seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for id in order {
            if !order_seen.insert(id.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "axis_resolve_order 里「{id}」出现了两次"
                )));
            }
            if !tag_ids.contains(&id.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "axis_resolve_order 引用了不存在的词条「{id}」"
                )));
            }
        }
        for tag in &self.factions.tags {
            let b = &tag.battle;
            if !b.pct.is_finite() || b.pct <= 0.0 || b.pct > 50.0 {
                return Err(ConfigError::Validation(format!(
                    "词条「{}」的战斗加成 {:.1}% 越界：应在 (0, 50]——\
                     单条词条一次就加一半以上，链一接起来就没法查是谁加的",
                    tag.name, b.pct
                )));
            }
            if b.chain > 3 {
                return Err(ConfigError::Validation(format!(
                    "词条「{}」一次传播 {} 跳，应 ≤3——三跳已经能点满半支队伍",
                    tag.name, b.chain
                )));
            }
        }
        if !self
            .factions
            .tags
            .iter()
            .any(|t| t.battle.when == crate::factions::TagWhenCfg::BattleStart)
        {
            return Err(ConfigError::Validation(
                "没有任何词条在开战时机结算：连携链没有起点".to_string(),
            ));
        }
        // 相生对必须覆盖五行成环（5 对）：第二词条槽与双子共鸣都读它。
        let pairs = &self.factions.dual_resonance;
        if pairs.len() != 5 {
            return Err(ConfigError::Validation(format!(
                "相生对应有 5 对（金水木火土成环），实际 {}",
                pairs.len()
            )));
        }
        self.factions.synergy_rules().ok_or_else(|| {
            ConfigError::Validation("词条无法折成规则层连携表（见 axis_resolve_order）".to_string())
        })?;
        self.factions
            .synergy_rules()
            .ok_or_else(|| ConfigError::Validation("连携表缺失".to_string()))?
            .validate()
            .map_err(|e| ConfigError::Validation(e.to_string()))?;

        Ok(())
    }

    /// 敌将牌自检（`docs/23 §4`）。
    ///
    /// 七条，按"配错了会怎样"排序：
    /// 1. 牌 id 重复 → 存档与面板反查会串人；
    /// 2. 引用不存在的牌 → 该房少一个人，而排位仍然按座位循环；
    /// 3. 五行与 `enemies.ron` 不一致 → 面板说土、打起来半队火，相克失效；
    /// 4. BOSS 房的第一位不是首领 → 玩家打"BOSS 房"却看不到 BOSS；
    /// 5. 词条引用不存在 → 连携链上出现一个永远点不亮的节点；
    /// 6. 原型不存在 → 射程与伤害腿无处可查；
    /// 7. 非预备役的牌没有任何房使用 → 配置里攒下一批永远不会出现的敌人。
    fn check_enemy_cards(&self) -> Result<(), ConfigError> {
        use crate::enemy_cards::EnemyKindCfg;
        let file = &self.enemy_cards;
        let mut ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for card in &file.cards {
            if !ids.insert(card.id.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "敌将牌 id「{}」重复",
                    card.id
                )));
            }
            if card.name.trim().is_empty() || card.note.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "敌将牌「{}」缺名字或设定说明——面板上会留两行空白",
                    card.id
                )));
            }
            if !(1..=5).contains(&card.rank) {
                return Err(ConfigError::Validation(format!(
                    "敌将牌「{}」的阶位是 {}，应在 1..=5",
                    card.name, card.rank
                )));
            }
            if self.combat.prototype(card.proto).is_none() {
                return Err(ConfigError::Validation(format!(
                    "敌将牌「{}」引用了不存在的原型 {:?}",
                    card.name, card.proto
                )));
            }
            for tag in &card.tags {
                if self.factions.tag(tag).is_none() {
                    return Err(ConfigError::Validation(format!(
                        "敌将牌「{}」引用了不存在的词条「{tag}」",
                        card.name
                    )));
                }
            }
        }

        // 逐房：每个**有战斗波的房**都必须有编成。
        //
        // 非战斗房（`type: "none"`，商店/事件）不生成敌情预览，
        // 要求它们也配一套牌只会让配置里多三行永远不会被读到的数据。
        for room in &self.enemies.rooms {
            if room.kind != "none" && file.roster(room.room).is_none() {
                return Err(ConfigError::Validation(format!(
                    "房 {}（{}）没有敌将牌编成——整备期会读到一个空的敌情面板",
                    room.room, room.kind
                )));
            }
        }
        let mut used: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for room in &file.rooms {
            if !(1..=15).contains(&room.room) {
                return Err(ConfigError::Validation(format!(
                    "敌将牌房号 {} 越界，应在 1..=15",
                    room.room
                )));
            }
            if room.cards.is_empty() {
                return Err(ConfigError::Validation(format!(
                    "房 {} 的敌将牌编成为空",
                    room.room
                )));
            }
            let want = self.enemies.room_element(room.room);
            for id in &room.cards {
                let card = file.card(id).ok_or_else(|| {
                    ConfigError::Validation(format!(
                        "房 {} 引用了不存在的敌将牌「{id}」",
                        room.room
                    ))
                })?;
                used.insert(card.id.as_str());
                if let (Some(card_el), Some(room_el)) = (card.element, want)
                    && card_el.to_element() != room_el
                {
                    return Err(ConfigError::Validation(format!(
                        "敌将牌「{}」是 {:?}，而房 {} 在 enemies.ron 里是 {:?}——面板上的五行与本房不一致，相克判断会失效",
                        card.name,
                        card_el.to_element(),
                        room.room,
                        room_el
                    )));
                }
            }
            // BOSS 房：第一位必须是首领。
            let is_boss_room = self
                .enemies
                .rooms
                .iter()
                .any(|r| r.room == room.room && r.kind == "boss");
            if is_boss_room {
                let first = file.card(&room.cards[0]).expect("上面已校验存在");
                if first.kind != EnemyKindCfg::Boss {
                    return Err(ConfigError::Validation(format!(
                        "房 {} 是 BOSS 房，但第一位「{}」是 {:?}——                         玩家会打一整波都看不到首领",
                        room.room, first.name, first.kind
                    )));
                }
            }
        }
        for card in &file.cards {
            if !card.reserve && !used.contains(card.id.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "敌将牌「{}」不在任何房里，也不是预备役——                     它永远打不出来；要么排进编成，要么标 `reserve: true`",
                    card.name
                )));
            }
        }
        Ok(())
    }

    /// 战技自检（`docs/18 §6.12`）。
    ///
    /// 三条，每条都对应一个**不报错但会让设计作废**的错误：
    ///
    /// - 同一 (阶位, 原型, 战技) 里有 **3 尊以上** → 那三尊进战斗后完全一样，
    ///   卡面写三个名字没有意义。这正是这个补丁要修的那个洞。
    ///
    ///   ⚠️ 这条在 S1 是"同 (阶位, 原型) 组内不得共用战技"（更严），
    ///   S2 扩到 108 后**算术上不可能**：一阶刺客有 9 尊，而战技只有 5 门。
    ///   硬留着只有两种下场——配置永远加载不了，或有人把它删掉。
    ///   所以口径改成"最多 2 张"：5 门 × 2 = 10 ≥ 9，最挤的那一组也放得下，
    ///   而"两尊完全相同的替身"仍然是"一尊 + 一个换皮"，代价可控。
    ///   全局那一层（同一 (原型, 战技) ≤6 张）在 `check_factions` 里。
    /// - 某门战技没有任何神使用 → 配置里有一条永远看不见的死档，
    ///   而卡面上的"五门战技"会变成四门。
    /// - 某门战技在它所属原型的伤害腿上**切不出**属性（`price` 返回 `None`）→
    ///   战技收益没有任何东西可切，等于白送。枚举保证可定价，但这条断言的
    ///   真正作用是"将来加第六门时，忘了定价会当场炸"。
    fn check_arts(&self) -> Result<(), ConfigError> {
        use std::collections::HashMap;

        let mut used: HashMap<tog_core::Art, u32> = HashMap::new();
        // 键是 (阶位, 原型, 战技)：这三个量合起来才决定"进战斗后是不是同一尊"。
        // 值保留前两尊的名字，好在报错时点名（第三尊才炸）。
        let mut triple: HashMap<(u8, String, tog_core::Art), Vec<String>> = HashMap::new();

        for pantheon in &self.factions.pantheons {
            for god in &pantheon.gods {
                let art = god.art.to_art();
                *used.entry(art).or_insert(0) += 1;

                let key = (god.rank, format!("{:?}", god.proto), art);
                let names = triple.entry(key).or_default();
                names.push(god.name.clone());
                if names.len() > 2 {
                    return Err(ConfigError::Validation(format!(
                        "{}、{}、{} 同为 {} 阶 {:?} + 「{}」——\
                         这三尊进战斗后完全一样，卡面写三个名字没有意义\
                         （同 (阶位,原型,战技) 最多 2 张）",
                        names[0],
                        names[1],
                        names[2],
                        god.rank,
                        god.proto,
                        art.name()
                    )));
                }

                // 切出量必须算得出来，且必须落在非零的那条腿上。
                let kind = self
                    .combat
                    .prototype(god.proto)
                    .map_or(tog_core::DamageKind::Physical, |p| p.damage.to_kind());
                // 校验用 `ratio = 1.0`：这里只问"能不能定价"，不问切多少。
                let cut = art.carve(kind, 1.0).ok_or_else(|| {
                    ConfigError::Validation(format!(
                        "{} 的战技「{}」在 {kind:?} 上不可定价——收益没有东西可切，等于白送",
                        god.name,
                        art.name()
                    ))
                })?;
                if cut.pct >= 0.0 {
                    return Err(ConfigError::Validation(format!(
                        "{} 的战技「{}」切出量是 {:.3}，必须是负数",
                        god.name,
                        art.name(),
                        cut.pct
                    )));
                }
            }
        }

        // 兑现率补偿：区间之外就是"暗税"或"白送"。
        let ratio = self.factions.arts.carve_ratio;
        if !(0.4..=1.0).contains(&ratio) {
            return Err(ConfigError::Validation(format!(
                "战技兑现率补偿 carve_ratio = {ratio:.2}，应在 [0.4, 1.0] 内——\
                 低于 0.4 是白送战力，高于 1.0 是给每张牌上暗税（账面 PV 会骗人）"
            )));
        }

        // 五门都要有人用。缺一门就是配置里的一条死档。
        for art in tog_core::Art::ALL {
            if !used.contains_key(&art) {
                return Err(ConfigError::Validation(format!(
                    "战技「{}」没有任何神使用",
                    art.name()
                )));
            }
        }
        Ok(())
    }

    /// 商店自检。
    ///
    /// 分四段：两张概率表、阶位归属、牌池、效果牌。
    /// 每一条都对应一个**会静默发生**的错误：
    ///
    /// - 行和不是 100：`rand(100)` 落在表外，`.unwrap_or(0)` 会把那些格子
    ///   静默变成"永远不出 6 阶"，而界面上一切正常。
    /// - 阶位上限与概率表不符：`pilot.ron` 说 Lv3 能出 4 阶，概率表却给 0%——
    ///   等级升了但牌不变好，玩家会认为升级没用。
    /// - 某阵营阶位跨度 < 3：锁定该阵营后，低等级时凑不齐四尊。
    /// - 某格 (类别, 阶位) 空：掷中了却无牌可出，只能回退——
    ///   而回退规则一旦存在，就会有人问"为什么这次刷新出了 1 阶"。
    ///   这里直接把空指针变成加载期错误，回退逻辑就不必存在。
    ///
    /// 音频自检：音量必须在 0..=1、节流窗口不能为负。
    ///
    /// 越界不会立刻听出问题（`clamp` 会兜住），但"配置写 1.5 实际听 1.0"
    /// 会让下一次调音量的人以为自己没改上——这类"改了没反应"最难查。
    /// 序章自检：卡表不能空、节奏参数不能为 0 或负。
    ///
    /// 空卡表在没有加载期断言时会变成"黑屏等按键"——玩家以为游戏卡住，
    /// 而日志里什么都不会写。这类失效比崩溃更难查，所以挡在加载期。
    /// 敌方 AI 自检。
    ///
    /// 七条，按"配错了会怎样"排序：
    /// 1. 等级缺级 / 波次倒挂 → 高波次突然变回弱敌，而日志没有任何提示；
    /// 2. 追赶上限过大 → 玩家升级变成给对手加难度；
    /// 3. 画像权重缺失 → 某种局面下 AI 空手，玩家以为它坏了；
    /// 4. 牌槽超过可用牌数 → 同级重复挑同一张，面板出现两件一样的装备；
    /// 5. 锦囊 id 不存在 → 选出来的牌在兑现时查无此物，等于没打；
    /// 6. 词条 id 不存在 → 通感给首领补了一个空词条；
    /// 7. schema 版本不符 → 旧文件按新结构读会静默错位。
    fn check_enemy_ai(&self) -> Result<(), ConfigError> {
        use crate::enemy_ai::AiSituationCfg;
        let ai = &self.enemy_ai;
        let bad = |msg: String| ConfigError::Validation(format!("enemy_ai.ron {msg}"));
        if ai.schema_version != 2 {
            return Err(bad(format!(
                "schema_version 应为 2（等级改由经验决定），实际 {}",
                ai.schema_version
            )));
        }
        // 0 会让敌方棋手只靠自然经验，满级要 87 回合——那是"对手缺席"，
        // 正是这张表存在的理由。上限 6 是玩家每回合的体力总量（`economy.ron`）：
        // 敌方买经验的钱不该超过玩家全部收入，否则它的等级与"玩家攒了多少"
        // 彻底无关，玩家买等级就只是在给自己加难度。
        if ai.energy_per_round == 0 || ai.energy_per_round > 6 {
            return Err(bad(format!(
                "energy_per_round={} 应在 1..=6（玩家每回合体力总量）",
                ai.energy_per_round
            )));
        }
        if ai.levels.len() != 6 {
            return Err(bad(format!("应有 6 级，实际 {}", ai.levels.len())));
        }
        let mut prev_slots = (0usize, 0usize, 0usize);
        for (i, lv) in ai.levels.iter().enumerate() {
            let expect = u8::try_from(i + 1).unwrap_or(0);
            if lv.level != expect {
                return Err(bad(format!(
                    "第 {} 行应为 Lv{}，实际 Lv{}",
                    i + 1,
                    expect,
                    lv.level
                )));
            }
            if lv.power_pct < 0 {
                return Err(bad(format!("Lv{} 的 power_pct 不能为负", lv.level)));
            }
            let slots = (lv.gear_slots, lv.talent_slots, lv.trick_slots);
            if slots.0 < prev_slots.0 || slots.1 < prev_slots.1 || slots.2 < prev_slots.2 {
                return Err(bad(format!("Lv{} 的牌槽少于上一级", lv.level)));
            }
            prev_slots = slots;
        }

        let mut seen = std::collections::HashSet::new();
        for t in &ai.tactics {
            if !seen.insert(t.situation) {
                return Err(bad(format!("局面 {:?} 的权重写了两遍", t.situation)));
            }
            if [t.offense, t.defense, t.tempo].iter().any(|w| *w < 0) {
                return Err(bad(format!("局面 {:?} 的权重不能为负", t.situation)));
            }
        }
        for s in AiSituationCfg::ALL {
            if !seen.contains(&s) {
                return Err(bad(format!("缺少局面 {:?} 的应对策略", s)));
            }
        }

        // 目录容量：AI 只能用既有三类牌，槽位多于牌数会挑出重复项。
        let gears = self.equipment.gear.len();
        let talents = self
            .pilot
            .talents
            .items
            .iter()
            .filter(|t| {
                t.status == crate::pilot::TalentStatus::Live
                    && t.effect.is_live()
                    && matches!(
                        t.effect,
                        crate::pilot::TalentEffect::Stats { .. }
                            | crate::pilot::TalentEffect::CritRateFlat { .. }
                    )
            })
            .count();
        let tricks = ["party_buff", "grade_up", "tag_slot"]
            .iter()
            .filter(|id| self.shop.effects.iter().any(|e| e.id == **id))
            .count();
        let max = (
            ai.levels.iter().map(|l| l.gear_slots).max().unwrap_or(0),
            ai.levels.iter().map(|l| l.talent_slots).max().unwrap_or(0),
            ai.levels.iter().map(|l| l.trick_slots).max().unwrap_or(0),
        );
        if max.0 > gears || max.1 > talents || max.2 > tricks {
            return Err(bad(format!(
                "最大牌槽 {:?} 超过可用牌数（装备 {gears} / 天赋 {talents} / 锦囊 {tricks}）",
                max
            )));
        }
        for id in ["party_buff", "grade_up", "tag_slot"] {
            if !self.shop.effects.iter().any(|e| e.id == id) {
                return Err(bad(format!("锦囊「{id}」在 shop.ron 里不存在")));
            }
        }
        for tag in &ai.tricks.extra_tags {
            if self.factions.tag(tag).is_none() {
                return Err(bad(format!(
                    "「通感」引用的词条「{tag}」在 factions.ron 里不存在"
                )));
            }
        }
        Ok(())
    }

    fn check_narrative(&self) -> Result<(), ConfigError> {
        if !self.narrative.is_valid() {
            return Err(ConfigError::Validation(format!(
                "narrative.ron 非法：需要 schema_version=1、char_interval>0、\
                 card_hold/end_hold≥0、至少一张非空卡（当前 {} 张，间隔 {}）",
                self.narrative.cards.len(),
                self.narrative.char_interval
            )));
        }
        Ok(())
    }

    fn check_audio(&self) -> Result<(), ConfigError> {
        if !self.audio.is_valid() {
            return Err(ConfigError::Validation(format!(
                "audio.ron 越界：master_volume/ui/battle/reactions 必须在 0..=1，\
                 min_gap 必须 ≥ 0（当前 {}/{}/{}/{}，gap {}）",
                self.audio.master_volume,
                self.audio.ui,
                self.audio.battle,
                self.audio.reactions,
                self.audio.min_gap
            )));
        }
        Ok(())
    }

    /// 提示时长自检。
    ///
    /// 只管"这个数是不是打错了"，不管三个数的**顺序**——顺序是设计声明，
    /// 由 `config_contract.rs` 守着。把顺序也写进来，会让"策划想让拒绝
    /// 停得比觉醒更久"变成一件必须改代码的事，而那是一次正当的调整。
    fn check_ui(&self) -> Result<(), ConfigError> {
        let t = &self.ui.toast;
        if !self.ui.is_valid() {
            return Err(ConfigError::Validation(format!(
                "ui.ron 越界：toast 的三个时长必须在 0.2..=12 秒\
                 （当前 info {} / refused {} / awake {}）",
                t.info, t.refused, t.awake
            )));
        }
        Ok(())
    }

    /// 倒转链自检。
    ///
    /// # 三道，最后一道最重要
    ///
    /// 1. 文件内自洽：四个 id 互不相同、数值闸不互相矛盾（[`ReversalFile::is_valid`]）。
    /// 2. 四个 id 都真的在 `factions.ron` 的 `tags` 里。
    /// 3. **引擎 / 登场 / 观察者三条必须是某一行的本命词条**。
    ///
    /// 第三道是这次踩出来的：`offering`（供奉）与 `reincarnation`（轮转）
    /// 名字最贴这套机制，但它们**永远不会被任何将带上**——
    /// `native_tag` 按 `mult_axis` 命中，土行取 `rite`、木行取 `growth`，
    /// 于是那两条只活在掉落与流派的经济面里。
    /// 绑到它们身上的症状是"凑齐三行却一级都不涨"，而且不会报错。
    ///
    /// 这一条只有配置层能查：`native_tag` 要整份 `factions`，而
    /// `ReversalFile::is_valid` 只认识自己。
    fn check_reversal(&self) -> Result<(), ConfigError> {
        let r = &self.reversal;
        if !r.is_valid() {
            return Err(ConfigError::Validation(format!(
                "reversal.ron 非法：四个角色 id 必须非空且互不相同\
                 （engine {} / epiphany {} / amplifier {} / detonator {}），\
                 数值闸也要自洽（engine_count ≥1、epiphany_levels ≥1、max_levels ≥ epiphany_levels）",
                r.roles.engine, r.roles.epiphany, r.roles.amplifier, r.roles.detonator
            )));
        }
        for id in r.role_ids() {
            if self.factions.tag(id).is_none() {
                return Err(ConfigError::Validation(format!(
                    "reversal.ron 绑定了不存在的词条「{id}」——\
                     它必须出现在 factions.ron 的 tags 里，否则这条链永远接不上"
                )));
            }
        }
        // 只有"本命词条"会出现在将身上（`run::god_tags` 的第一条）。
        // 相生槽要 Lv100，且取的是**别行**的本命——指望它凑链等于要求全员 100 级。
        let natives: Vec<&str> = self
            .factions
            .pantheons
            .iter()
            .filter_map(|p| self.factions.native_tag(p))
            .map(|t| t.id.as_str())
            .collect();
        for (role, id) in [
            ("引擎", &r.roles.engine),
            ("登场", &r.roles.epiphany),
            ("观察者", &r.roles.amplifier),
            ("引爆", &r.roles.detonator),
        ] {
            if !natives.contains(&id.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "reversal.ron 的{role}绑定了「{id}」，但它不是任何一行的本命词条——\
                     将身上不会出现它，这条链永远接不上。五行本命是：{natives:?}"
                )));
            }
        }
        Ok(())
    }

    fn check_shop(&self) -> Result<(), ConfigError> {
        use crate::shop::{CardKindCfg, GearSourceCfg};
        use std::collections::HashSet;

        let s = &self.shop;

        // ── ① 两张表的形状与行和 ─────────────────────────
        if s.rank_table.len() != 6 {
            return Err(ConfigError::Validation(format!(
                "shop.ron 的 rank_table 应有 6 行（棋手 1–6 级），实际 {}",
                s.rank_table.len()
            )));
        }
        if s.category_table.len() != 6 {
            return Err(ConfigError::Validation(format!(
                "shop.ron 的 category_table 应有 6 行，实际 {}",
                s.category_table.len()
            )));
        }
        for (i, row) in s.rank_table.iter().enumerate() {
            let expect = u8::try_from(i + 1).unwrap_or(0);
            if row.level != expect {
                return Err(ConfigError::Validation(format!(
                    "rank_table 第 {} 行的等级是 {}，应为 {expect}（必须 1–6 连续）",
                    i + 1,
                    row.level
                )));
            }
            if row.ranks.len() != 5 {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的 rank_table 应有 5 列（1–5 阶，S1 已从 6 阶收敛），实际 {}",
                    row.level,
                    row.ranks.len()
                )));
            }
            if row.sum() != 100 {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的阶位概率合计 {}，应为 100",
                    row.level,
                    row.sum()
                )));
            }
        }
        for (i, row) in s.category_table.iter().enumerate() {
            let expect = u8::try_from(i + 1).unwrap_or(0);
            if row.level != expect {
                return Err(ConfigError::Validation(format!(
                    "category_table 第 {} 行的等级是 {}，应为 {expect}",
                    i + 1,
                    row.level
                )));
            }
            if row.sum() != 100 {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的类别权重合计 {}，应为 100",
                    row.level,
                    row.sum()
                )));
            }
        }

        // ── ② 阶位上限：两张表必须互相印证 ────────────────
        //
        // 这是本文件里最重要的一条断言。`pilot.rank_cap` 是单一数字，
        // `rank_table` 是整行分布，只有它们对得上，"升到 Lv4 就能刷 5 阶"
        // 才是一句有事实支撑的话，而不是两个文件里恰好都写了 5。
        for row in &s.rank_table {
            let cap = self
                .pilot
                .levels
                .iter()
                .find(|l| l.level == row.level)
                .map_or(0, |l| l.rank_cap);
            let hi = row.max_rank();
            if hi != cap {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的阶位表最高非零列是 {hi}，但 pilot.ron 的 rank_cap 是 {cap}——\
                     两个文件必须一致，否则'升级能刷到更好的牌'不成立",
                    row.level
                )));
            }
        }

        // ── ③ 类别表的语义 ───────────────────────────────
        for row in &s.category_table {
            // 天赋不走商店。这一列恒为 0 是设计（docs/16 §4.4），不是遗漏。
            if row.talent != 0 {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的天赋权重是 {}，但天赋只走升级三选一，不走商店。\
                     要开天赋牌请同时改 docs/16 §4.4 与本断言",
                    row.level, row.talent
                )));
            }
            // Lv1 只出英雄：起手 3 体力只够 1 张牌，给装备等于第一回合无事可做。
            if row.level == 1 && (row.gear != 0 || row.effect != 0) {
                return Err(ConfigError::Validation(format!(
                    "Lv1 出了装备 {}% / 效果 {}%：起手第一回合会拿到用不上的牌",
                    row.gear, row.effect
                )));
            }
            // 英雄占比 ≥ 55%：否则玩家会刷一堆效果牌而阵容没长，那是空转。
            if row.level >= 2 && row.hero < 55 {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的英雄权重只有 {}%，低于 55% 下限——阵容会停止成长",
                    row.level, row.hero
                )));
            }
        }
        // 英雄权重随等级单调不增：它的份额让给装备与效果，但不该回升。
        for pair in s.category_table.windows(2) {
            if pair[1].hero > pair[0].hero {
                return Err(ConfigError::Validation(format!(
                    "Lv{} 的英雄权重 {}% 高于 Lv{} 的 {}%——份额只该让给装备/效果，不该回升",
                    pair[1].level, pair[1].hero, pair[0].level, pair[0].hero
                )));
            }
        }

        // ── ③b 起手：必须真的有牌 ────────────────────────────
        //
        // 【2026-12-03】判据从「必须凑得出一对同名」放宽成「必须有牌」。
        // 原因不是放宽标准，是**起手的职责变了**：起手不再负责演示合成
        // （现在由「每累计 3 次合成得一张锦囊」引导），只负责让第一波打得响。
        // 所以这里唯一不能破的是"开局手里有东西"。
        //
        // 「有一对同名」那条没有删，它被移到了下面，条件挂在
        // `start_deck` 非空上——有人把英雄牌放回起手时它仍然会生效。
        if s.start_deck.is_empty() && s.start_gear == 0 {
            return Err(ConfigError::Validation(
                "起手既没有英雄牌也没有装备牌：玩家开局无牌可打".to_string(),
            ));
        }
        let mut deck_total = 0u32;
        for item in &s.start_deck {
            if item.count == 0 {
                return Err(ConfigError::Validation(format!(
                    "起手卡组里 {} 的 {} 张数是 0——这一项没有任何作用",
                    item.pantheon, item.role
                )));
            }
            let pantheon = self
                .factions
                .pantheons
                .iter()
                .find(|p| p.id == item.pantheon)
                .ok_or_else(|| {
                    ConfigError::Validation(format!("起手卡组引用了不存在的阵营 {}", item.pantheon))
                })?;
            let hits = item.candidates(pantheon);
            // 【U9】定位必须**恰好**落在一尊神上。
            //
            // 原来的写法是 `god_by_role(...).is_none()` —— 它只拦"一个人都没有"，
            // 对"有好几个"完全沉默，行为是取配置顺序里的第一个。而立绘按阶位降序排，
            // 于是 `role: "Tactic"` 悄悄变成了 5 阶的卢俊义：策划写的是"一阶前排"，
            // 玩家拿到的是 5 阶，两边都没报错。
            //
            // 拆成两种错而不是一句"匹配失败"：0 与 >1 的修法完全不同
            // （前者是角色位写错，后者是条件不够窄），报同一句话策划得自己猜。
            match hits.len() {
                1 => {}
                0 => {
                    return Err(ConfigError::Validation(format!(
                        "起手卡组定位不到人：{}（该行没有同时满足角色位/阶位/原型的神）",
                        item.locator()
                    )));
                }
                n => {
                    let names: Vec<&str> = hits.iter().map(|g| g.name.as_str()).collect();
                    return Err(ConfigError::Validation(format!(
                        "起手卡组定位不唯一：{} 匹配到 {n} 尊（{}）——加阶位或原型收窄",
                        item.locator(),
                        names.join(" / ")
                    )));
                }
            }
            deck_total += u32::from(item.count);
        }
        // 起手总张数 = 装备牌 + 英雄牌。两者都算占手牌格：
        // 装备牌是真的躺在手牌栏里的（打出才算到手），所以要一起计入。
        let start_total = deck_total + u32::from(s.start_gear);
        if start_total > u32::from(self.economy.stamina.hand_slots) {
            return Err(ConfigError::Validation(format!(
                "起手共 {start_total} 张（装备 {} + 英雄 {}），超过手牌格数 {}——多出来的牌开局就无处安放",
                s.start_gear, deck_total, self.economy.stamina.hand_slots
            )));
        }
        // 「起手必须有一对同名」只在**有起手英雄牌**时成立。
        //
        // 2026-12-03 起默认起手只有装备牌，这条前提不存在了。但仍要守：
        // 一旦有人往 `start_deck` 里塞了英雄牌，就说明他想让第一局看见合成，
        // 那就必须给一对同名——否则那条教学又要靠随机去撞（Lv1 商店出 1–2 阶，
        // 而原来那尊是 5 阶，永远撞不到）。
        if !s.start_deck.is_empty() && !s.start_deck.iter().any(|item| item.count >= 2) {
            return Err(ConfigError::Validation(
                "起手卡组有英雄牌但没有一对同名：第一局里看不到合成".to_string(),
            ));
        }

        // ── ④ 阶位归属：每阵营跨度 ≥ 3、每阶神数对得上 ──────
        //
        // 【S2】这里统计的是**公共牌池**，不是名册：116 = 108 将 + 8 张中立。
        // 两者必须一起算，否则 `per_rank` 会与 `rank_table` 的列对不上——
        // Lv1 只出 1–2 阶，而商店抽哪个阶位是由这张表决定的。
        //
        // 跨度检查（≥3）只对五行行生效：中立的阶位分布是 [0,2,3,2,1]，
        // 跨度恰好 3 只是巧合。中立不需要"从 1 阶到 5 阶都有人"——
        // 它本来就是补位件，要求它覆盖全阶位等于要求它成为主流。
        let mut per_rank = [0u32; 5];
        let mut total = 0u32;
        for pantheon in &self.factions.pantheons {
            let mut lo = u8::MAX;
            let mut hi = 0u8;
            for god in &pantheon.gods {
                if !(1..=5).contains(&god.rank) {
                    return Err(ConfigError::Validation(format!(
                        "{} 的阶位是 {}，必须在 1–5 之间",
                        god.name, god.rank
                    )));
                }
                per_rank[usize::from(god.rank) - 1] += 1;
                lo = lo.min(god.rank);
                hi = hi.max(god.rank);
                total += 1;
            }
            if pantheon.is_neutral {
                continue;
            }
            if hi - lo < 3 {
                return Err(ConfigError::Validation(format!(
                    "行 {} 的阶位跨度只有 {}（{}–{}），应 ≥ 3——\
                     否则低等级锁定该行时凑不齐三人队",
                    pantheon.id,
                    hi - lo,
                    lo,
                    hi
                )));
            }
        }
        if total != 116 {
            return Err(ConfigError::Validation(format!(
                "公共牌池应有 116 尊（108 将 + 8 中立江湖客），实际 {total}"
            )));
        }
        // 每阶将数是设计表里的硬数字（docs/16 §4.2）。写死是刻意的：
        // 它决定"哪一阶是主力池"，改了就是改玩法，那就该同时改文档并显式更新一次。
        //
        // 2026-12-02 显式更新：把 4 尊 3 阶辅助（白胜/燕顺/郁保四/朱仝）降到 2 阶。
        // 3 → 2 的不是"调平衡"，是**让 Lv1 的池子够宽**：升到 Lv1 的可抽池
        // 从 8 尊变成 12 尊，三选一里"同原型 ≥2"的概率随之下降，
        // 玩家在起手那几刷里才真的在做选择，而不是被同一张牌反复砸中。
        // Lv2 以上总池不变（这些神本来就在 Lv2 的阶位上限内）。
        // 2026-12-02 S1：6 阶 → 5 阶，白盒分布改为 10/5/5/5/5。
        // 2026-12-02 S2：全量名册，分布改为 30/28/21/18/11（= 108）。
        //
        // 这四个数字不是"设计案写了就抄"——名册按 xlsx 明细合成后是
        // 34/24/21/19/10，其中 34/108 = 31.5% 超过 G2 的 28% 上限，
        // 而土行 5 阶是 0（G1）。四处调派（详见 `tools/gen_roster.py` 的
        // `RANK` 表：魏定国 4→5，邹渊/邹润/蔡福/蔡庆 1→2）把这两条修到
        // 30/108 = 27.8% 与土行 2 尊 5 阶。
        //
        // 2026-12-02 S2 后半段：+8 张中立江湖客 → 30/30/24/20/12（= 116）。
        // 增量的 8 张是 [0,2,3,2,1]，一阶给 0 张是刻意的：
        // 一阶中立会占掉 Lv1 商店里"同行第二尊"的位置，而它不计数，
        // 起手凑三人羁绊的方差会被放大。
        //
        // 一阶 30 尊仍然是全表最大的一档，这是刻意的：Lv1 的 rank_cap 是 2，
        // 起手只有 1–2 阶可抽，一阶池不够宽就凑不出同行三人羁绊（S1 验收②）。
        for (i, want) in [30u32, 30, 24, 20, 12].into_iter().enumerate() {
            if per_rank[i] != want {
                return Err(ConfigError::Validation(format!(
                    "{} 阶有 {} 尊将，设计表是 {want} 尊",
                    i + 1,
                    per_rank[i]
                )));
            }
        }

        // ── ⑤ 每格 (等级, 类别, 可达阶位) 都必须有牌可出 ────
        for cate in s.category_table.iter() {
            let rank_row = s.rank_row(cate.level).ok_or_else(|| {
                ConfigError::Validation(format!("Lv{} 缺 rank_table 行", cate.level))
            })?;
            for kind in CardKindCfg::ALL {
                if cate.weight(kind) == 0 {
                    continue;
                }
                for (idx, pct) in rank_row.ranks.iter().enumerate() {
                    if *pct == 0 {
                        continue;
                    }
                    let rank = u8::try_from(idx + 1).unwrap_or(0);
                    let ok = match kind {
                        CardKindCfg::Hero => per_rank[idx] > 0,
                        CardKindCfg::Gear => match s.pools.gear_source(rank) {
                            Some(GearSourceCfg::Material) => !self.equipment.materials.is_empty(),
                            Some(GearSourceCfg::T2 | GearSourceCfg::T4) => {
                                !self.equipment.gear.is_empty()
                            }
                            None => false,
                        },
                        CardKindCfg::Effect => s
                            .effects
                            .iter()
                            .any(|e| rank >= e.rank_range().0 && rank <= e.rank_range().1),
                        CardKindCfg::Talent => false,
                    };
                    if !ok {
                        return Err(ConfigError::Validation(format!(
                            "Lv{} 会以 {pct}% 掷出「{} 阶 · {}」，但那一格没有牌可出——\
                             要么补内容，要么把该格概率改成 0",
                            cate.level,
                            rank,
                            kind.name()
                        )));
                    }
                }
            }
        }

        // ── ⑥ 牌池 ───────────────────────────────────────
        let p = &s.pools;
        if p.hero_hold_cap < 2 {
            return Err(ConfigError::Validation(
                "英雄持有上限 < 2：同名卡机制永远不会触发".to_string(),
            ));
        }
        // 叠满 `max_stacks` 次之后那几张必须"打出无效"，
        // 所以持有上限恰好等于「1 张上阵 + max_stacks 张可叠」。
        // 叠满的**最后一张**触发觉醒（不是"无效"）：它仍然消耗一张牌、
        // 仍然 +N 级，额外把该神变成金身。所以这条等式一个字都不用改。
        if p.same_name_max_stacks + 1 != p.hero_hold_cap {
            return Err(ConfigError::Validation(format!(
                "同名卡最多叠 {} 次 + 1 张上阵 = {}，与持有上限 {} 不符——\
                 多出来的那张打出既不能上阵也不能叠级，玩家只会看到'已满'",
                p.same_name_max_stacks,
                p.same_name_max_stacks + 1,
                p.hero_hold_cap
            )));
        }
        if p.same_name_levels == 0 {
            return Err(ConfigError::Validation(
                "同名卡 +0 级：三张牌换零收益".to_string(),
            ));
        }
        // 觉醒乘区的上下界都有意义，不是洁癖：
        // ≤ 1.0 等于"觉醒什么都没发生"，玩家凑齐 4 张只看到一句提示；
        // > 2.0 则单尊战力翻倍以上，四张牌的定点加成会盖过整幕香火（§4.5.3 的锚点）。
        if p.awake_pv_mult <= 1.0 || p.awake_pv_mult > 2.0 {
            return Err(ConfigError::Validation(format!(
                "觉醒面板乘区 {} 越界：必须落在 (1.0, 2.0]——\
                 等于 1 时觉醒没有收益，大于 2 会盖过香火主轴",
                p.awake_pv_mult
            )));
        }
        // S1：6 阶 → 5 阶，这一项随之从 6 项变成 5 项。
        // 写成 `rank_table` 的列数而不是字面量 5：阶位上限变了、这里忘了改，
        // 症状会是"5 阶抽到 6 阶的装备映射"或数组越界，两者都不好查。
        let rank_cols = s.rank_table.first().map_or(0, |r| r.ranks.len());
        if p.gear_by_rank.len() != rank_cols {
            return Err(ConfigError::Validation(format!(
                "gear_by_rank 应有 {rank_cols} 项（与 rank_table 的列数一致），实际 {}",
                p.gear_by_rank.len()
            )));
        }
        for (i, stock) in [p.material_stock, p.t2_gear_stock, p.t4_gear_stock]
            .into_iter()
            .enumerate()
        {
            if stock == 0 {
                return Err(ConfigError::Validation(format!(
                    "装备库存第 {} 项为 0：那一阶永远刷不出装备",
                    i + 1
                )));
            }
        }
        if p.effect_stock.len() != 3 || p.effect_stock.contains(&0) {
            return Err(ConfigError::Validation(format!(
                "effect_stock 应是三个正数（三档各一种几张），实际 {p:?}"
            )));
        }

        // 锦囊的计数门槛。0 等于把"每 3 次合成发一张"静默关掉——
        // 配置里留一个 0，读的人会以为机制还在，而玩家永远见不到锦囊。
        if s.pools.pact_need == 0 {
            return Err(ConfigError::Validation(
                "pools.pact_need 为 0：合成换锦囊的机制会被静默关掉".to_string(),
            ));
        }

        // ── ⑦ 效果牌 ─────────────────────────────────────
        let mut ids: HashSet<&str> = HashSet::new();
        for e in &s.effects {
            if !ids.insert(e.id.as_str()) {
                return Err(ConfigError::Validation(format!("效果牌 id 重复：{}", e.id)));
            }
            if !(1..=3).contains(&e.bracket) {
                return Err(ConfigError::Validation(format!(
                    "效果牌 {} 的档位是 {}，必须是 1–3",
                    e.name, e.bracket
                )));
            }
            if e.desc.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "效果牌 {} 没有说明：卡面上会是一片空白",
                    e.name
                )));
            }
        }
        for bracket in 1..=3u8 {
            let n = s.effects_of(bracket).count();
            if n != 6 {
                return Err(ConfigError::Validation(format!(
                    "效果牌第 {bracket} 档有 {n} 种，应为 6 种（docs/16 §5.3）"
                )));
            }
        }
        // 每档至少一张**会真的发生**的牌。
        //
        // 锦囊按玩家等级开对应档位（1–2 阶 / 3–4 阶 / 5–6 阶）。某一档
        // 全是"待接线"时，开出来是**一张卡面写着效果、实际什么都不做的牌**，
        // 而且只有升到 Lv5 才会撞见它——前四级的锦囊永远正常，最难查的那一类。
        for bracket in 1..=3u8 {
            if s.live_effects_of(bracket).count() == 0 {
                return Err(ConfigError::Validation(format!(
                    "效果牌第 {bracket} 档没有任何一张带 effect：这一档的锦囊会开出空牌"
                )));
            }
        }

        // ── ⑧ 保底 ───────────────────────────────────────
        //
        // 三条保底各防一个具体死局（docs/16 §6.4）。0 是"关闭"，
        // 但本作的阵营锁定是硬前提，关掉第一条等于允许死局。
        if s.pity.pantheon_misses == 0 {
            return Err(ConfigError::Validation(
                "保底 pantheon_misses 为 0：连续抽不到本命阵营时会成死局".to_string(),
            ));
        }
        if s.pity.rank_drought_waves == 0 {
            return Err(ConfigError::Validation(
                "保底 rank_drought_waves 为 0：会卡在'一直出低阶'而无补偿".to_string(),
            ));
        }
        if !s.pity.no_dupe_within_refresh {
            return Err(ConfigError::Validation(
                "关闭同刷不重复：三张同名是纯浪费，玩家会认为系统坏了".to_string(),
            ));
        }

        Ok(())
    }

    fn check_economy(&self) -> Result<(), ConfigError> {
        // 香火总量必须锚在"一人 300 级"的累计 XP 上（docs/06 的核心不等式）
        let xp = XpCurve {
            base: self.grades.level.xp_base,
            per_level: self.grades.level.xp_per_level,
            bonus_divisor: self.grades.level.faith_bonus_divisor,
        };
        let lv300 = xp.cumulative(300);
        let run_total = u64::from(self.economy.faith.run_total);
        let diff = run_total.abs_diff(lv300);
        if diff > 3000 {
            return Err(ConfigError::Validation(format!(
                "香火单局总量 {run_total} 与 300 级累计 XP {lv300} 相差 {diff}，超出 3000 容差"
            )));
        }

        // 淬炼石阶梯必须与装备表一致，否则两处各说一套
        let economy_costs = &self.economy.forge_stone.sink.tier_up;
        let gear_costs: Vec<u32> = self
            .equipment
            .tiers
            .iter()
            .filter(|t| t.tier > 1)
            .map(|t| t.cost)
            .collect();
        if gear_costs.len() != economy_costs.len() {
            return Err(ConfigError::Validation(format!(
                "装备阶梯有 {} 档，经济表有 {} 档",
                gear_costs.len(),
                economy_costs.len()
            )));
        }
        for (i, (a, b)) in gear_costs.iter().zip(economy_costs.iter()).enumerate() {
            if a != b {
                return Err(ConfigError::Validation(format!(
                    "第 {i} 档淬炼消耗：equipment.ron={a}，economy.ron={b}"
                )));
            }
        }

        // 三种货币的作用域必须互斥：只有神格是跨局的
        let meta_count = self
            .economy
            .currencies
            .iter()
            .filter(|c| matches!(c.scope, economy::CurrencyScopeCfg::Meta))
            .count();
        if meta_count != 1 {
            return Err(ConfigError::Validation(format!(
                "跨局货币应恰好 1 种，实际 {meta_count}"
            )));
        }

        // 体力自检。这几条不是为了"防手滑"，而是三条会静默失效的语义：
        // - start > max：上限形同虚设，UI 会显示"9/8"
        // - per_turn == 0：回合推进后玩家永远动不了，但没有任何报错
        // - max < start + per_turn：第一次恢复就被截断，"下回合 +N" 是假的
        let st = &self.economy.stamina;
        if st.start > st.max {
            return Err(ConfigError::Validation(format!(
                "体力起手 {} 超过上限 {}",
                st.start, st.max
            )));
        }
        if st.per_turn == 0 {
            return Err(ConfigError::Validation(
                "体力每回合恢复不能为 0（回合推进后会卡死）".to_string(),
            ));
        }
        if st.max < st.start + st.per_turn {
            return Err(ConfigError::Validation(format!(
                "体力上限 {} 小于起手{} + 每回合{}，第一次恢复会被截断",
                st.max, st.start, st.per_turn
            )));
        }
        if st.card_cost == 0 || st.hand_slots == 0 {
            return Err(ConfigError::Validation(
                "体力卡牌费用与卡牌栏格数都必须大于 0".to_string(),
            ));
        }
        Ok(())
    }

    /// 局外表自检。
    ///
    /// 这张表在 2026-12-01 之前从未被解析，因此攒下的错误全靠这里一次补上。
    /// 每条断言都对应一个**真的曾经错过的**问题，不是"防御性编程"。
    fn check_meta(&self) -> Result<(), ConfigError> {
        use meta::{InscriptionLayer, MetaEffect};
        use pilot::PilotId;
        use std::collections::HashSet;

        let m = &self.meta;

        if m.branches.len() != 4 {
            return Err(ConfigError::Validation(format!(
                "天赋树应有 4 支，实际 {}",
                m.branches.len()
            )));
        }
        let mut ids: HashSet<&str> = HashSet::new();
        for branch in &m.branches {
            if branch.nodes.len() != 8 {
                return Err(ConfigError::Validation(format!(
                    "天赋支 {} 应有 8 个节点，实际 {}",
                    branch.id,
                    branch.nodes.len()
                )));
            }
            for node in &branch.nodes {
                if !ids.insert(node.id.as_str()) {
                    return Err(ConfigError::Validation(format!(
                        "天赋节点 id 重复：{}",
                        node.id
                    )));
                }
            }
        }

        // 满解锁总价必须与节奏表对得上——这曾是纸面数字，没人核过
        let total = m.node_cost_total();
        if total != m.pacing.total_cost {
            return Err(ConfigError::Validation(format!(
                "天赋节点价格合计 {total} 与 pacing.total_cost {} 不符",
                m.pacing.total_cost
            )));
        }

        // 符文池解锁总数必须等于符文枚数。原配置 4+4+6=14 > 10，
        // 等于 D7 的 600 神格买不到任何东西。
        let unlocked = m.unlocked_rune_total();
        let runes = u32::try_from(m.rune_count()).unwrap_or(0);
        if unlocked != runes {
            return Err(ConfigError::Validation(format!(
                "符文池解锁 {unlocked} 个，但只定义了 {runes} 枚符文"
            )));
        }

        self.check_inscriptions()?;

        // 跨文件：局外消费清单的条数必须等于实际条目数，
        // 否则"12 枚铭文"与"铭文 12 条"这两个数会各自漂移。
        let sink_count = |id: &str| -> Option<u32> {
            self.economy
                .essence
                .sink
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.count)
        };
        let insc = u32::try_from(m.inscriptions.len()).unwrap_or(0);
        if let Some(n) = sink_count("inscription")
            && n != insc
        {
            return Err(ConfigError::Validation(format!(
                "economy.sink 里铭文 {n} 条，meta.ron 里 {insc} 枚"
            )));
        }
        // 4 位棋手里 1 位默认解锁，其余 3 位要买
        if let Some(n) = sink_count("unlock_pilot")
            && n != u32::try_from(PilotId::ALL.len() - 1).unwrap_or(0)
        {
            return Err(ConfigError::Validation(format!(
                "economy.sink 里待解锁棋手 {n} 位，应为 {}",
                PilotId::ALL.len() - 1
            )));
        }

        // 每位棋手的三层都要齐，且第三层只能改自己的技能
        for pilot in PilotId::ALL {
            let mine: Vec<&meta::InscriptionCfg> =
                m.inscriptions.iter().filter(|i| i.pilot == pilot).collect();
            if mine.len() != 3 {
                return Err(ConfigError::Validation(format!(
                    "棋手 {pilot:?} 应有 3 枚铭文，实际 {}",
                    mine.len()
                )));
            }
            for layer in [
                InscriptionLayer::Deepen,
                InscriptionLayer::Redirect,
                InscriptionLayer::Signature,
            ] {
                if !mine.iter().any(|i| i.layer == layer) {
                    return Err(ConfigError::Validation(format!(
                        "棋手 {pilot:?} 缺少 {layer:?} 层铭文"
                    )));
                }
            }
            let sig = mine
                .iter()
                .find(|i| i.layer == InscriptionLayer::Signature)
                .ok_or_else(|| ConfigError::Validation(format!("棋手 {pilot:?} 没有技能铭")))?;
            match sig.effect {
                MetaEffect::AlterSkill { skill, .. } if skill == pilot.skill() => {}
                MetaEffect::AlterSkill { skill, .. } => {
                    return Err(ConfigError::Validation(format!(
                        "棋手 {pilot:?} 的技能铭改写了 {:?}，应为 {:?}",
                        skill,
                        pilot.skill()
                    )));
                }
                _ => {
                    return Err(ConfigError::Validation(format!(
                        "棋手 {pilot:?} 的 {} 不是 AlterSkill",
                        sig.id
                    )));
                }
            }
        }
        Ok(())
    }

    /// 铭文表自检：条数、id、专用变体、说明必须写出代价。
    fn check_inscriptions(&self) -> Result<(), ConfigError> {
        use pilot::PilotId;
        use std::collections::HashSet;

        let list = &self.meta.inscriptions;
        let expect = PilotId::ALL.len() * 3;
        if list.len() != expect {
            return Err(ConfigError::Validation(format!(
                "铭文应有 {expect} 枚（4 棋手 × 3），实际 {}",
                list.len()
            )));
        }
        let mut ids: HashSet<&str> = HashSet::new();
        for i in list {
            if !ids.insert(i.id.as_str()) {
                return Err(ConfigError::Validation(format!("铭文 id 重复：{}", i.id)));
            }
            if !i.effect.is_inscription_only() {
                return Err(ConfigError::Validation(format!(
                    "铭文 {} 用了天赋树的效果 {:?}：铭文只许用成对 trade 或改写技能，\
                     否则 150 神格就能买到一份净增益",
                    i.id, i.effect
                )));
            }
            // 说明里必须出现"→"，把代价与收益摆在一起。
            // 这不是格式洁癖：只写收益的铭文，读者会当成纯升级。
            if !i.desc.contains('→') {
                return Err(ConfigError::Validation(format!(
                    "铭文 {} 的 desc 没写出代价与收益（缺 `→`）：{}",
                    i.id, i.desc
                )));
            }
        }
        Ok(())
    }
}

fn read_ron<T: DeserializeOwned>(dir: &Path, name: &str) -> Result<T, ConfigError> {
    let path = dir.join(name);
    let text = std::fs::read_to_string(&path).map_err(|source| ConfigError::Io {
        path: path.clone(),
        source,
    })?;
    ron::from_str(&text).map_err(|source| ConfigError::Parse {
        path,
        source: Box::new(source),
    })
}
