//! 敌方阵容情报：整备期可见，且与实战共用同一份数据。
//!
//! [`EnemyPreview`] 是纯数据——整备期生成给玩家看，开战时战斗单位直接读它，
//! 不再各算一遍（两处各算一次迟早会变成“面板写着弓手、打起来是基准向量”）。
//!
//! 生成它的系统在 `systems::enemy_preview`，画模型在 `ui::enemy_view`，
//! 组件在 `components::enemy`。

use bevy::prelude::*;
use tog_config::combat::ProtoKeyCfg;
use tog_core::combat::{Stats, Unit};

/// 一尊敌人的完整情报。
#[derive(Clone, Debug)]
pub(crate) struct EnemyUnit {
    /// 战斗单位 id。与玩家的 `1..=6` 不重叠。
    pub id: u32,
    pub name: String,
    pub rank: u8,
    /// 三条定位轴的展示串，例如 `远程·物理·主将`。
    pub proto_label: String,
    /// 属性原型。战斗里据此决定**弹道形态**（弓手抛射 / 枪手直射 / 法师曲线）。
    ///
    /// 与 `range` / `kind` 同源，不是另算一份：三者都来自这张敌将牌。
    pub proto: ProtoKeyCfg,
    /// 站位（前排 / 中排 / 后排）。
    ///
    /// 单列一个字段而不是让界面按 `row` 现算：布阵规则改了之后，
    /// "为什么这个弓手在后排"必须能从面板上直接读到；两个各自算一遍
    /// 的界面迟早会一个说前排、一个说后排。
    pub line: &'static str,
    /// 词条名（多个用「·」连），空串表示白板。
    pub tag: String,
    /// 五行名（`金`/`木`…），无五行时为空串。
    pub pantheon: String,
    pub art: tog_core::Art,
    pub element: Option<tog_core::Element>,
    /// 面板与战斗共用的最终属性。
    pub stats: Stats,
    /// 这张牌的伤害腿（含真伤覆盖）。
    pub kind: tog_core::combat::DamageKind,
    /// 功能定位（战斗里改选靶）。
    pub func: Option<tog_core::Func>,
    /// 词条（战斗里参与连携）。
    pub tags: Vec<tog_core::TagSlot>,
    /// 由 PV 反查的展示等级。
    ///
    /// 合成会把它往上顶（同名卡 = +`same_name_levels` 级），与玩家侧
    /// 「同名卡打出去 = 该神 +N 级」是同一条规则、同一份配置。
    pub level: u16,
    /// 是否金身。两个来源：本房 BOSS，或同名卡合成到满。
    ///
    /// # 两种金身不是一回事
    ///
    /// BOSS 的 ★ 是**标识**，不参与属性乘区（敌人属性一律按本波战力摊分，
    /// 多给一个 ×1.20 就是偷偷改平衡，而这件事在面板上根本看不出来）。
    /// 合成来的 ★ 是**成长**：与玩家觉醒同一条规则，真的乘 `awake_mult`。
    /// 所以下面还留一个 `awake_from_merge`——面板必须能分开说这两句话。
    pub awake: bool,
    /// 这张牌是否已经**合成觉醒**（区别于 BOSS 标识）。
    pub awake_from_merge: bool,
    /// 这张牌已合成几次（0..=`same_name_max_stacks`）。
    pub merges: u8,
    /// 编成里的牌 id。合成按它累计（跨房同名才算同一张牌）。
    pub card_id: String,
    /// 这一尊分到的战力。
    pub pv: f32,
    pub row: u8,
    pub col: u8,
    /// 攻击距离（格）。来自该牌的原型，与玩家同一份来源。
    pub range: u8,
    /// 设定说明（面板最后一行）。
    pub note: String,
    /// 敌方棋手给这一尊兑现的装备 / 天赋 / 锦囊。
    pub ai: crate::enemy_ai::EnemyBuff,
}

impl EnemyUnit {
    /// 转成战斗单位。    ///
    /// 属性、等级、五行、射程、功能定位、词条全部直接搬过去，不重算——
    /// 这是「看的和打的是同一份」的落点。
    #[must_use]
    pub(crate) fn to_battle_unit(&self) -> Unit {
        Unit::new(
            self.id,
            tog_core::combat::Side::Enemy,
            self.level,
            self.stats,
            tog_core::combat::BoardPos::new(self.row, self.col),
        )
        .with_damage_kind(self.kind)
        .with_element(self.element)
        .with_range(self.range)
        .with_func(self.func)
        .with_tags(self.tags.clone())
        // 敌方装备与玩家走同一条触发执行路径：只加白值不挂触发器，
        // 卡面写着"每 4 击"却永远不发生，玩家读到的就是一句谎话。
        .with_gear(self.ai.triggers.clone())
    }
}

/// 整备期与战斗期共享的敌方阵容。空 `units` 表示当前没有可打的波次。
#[derive(Resource, Default)]
pub(crate) struct EnemyPreview {
    /// 这一份预览对应的房号（日志与面板的"房 N"）。
    ///
    /// 曾经还有一个 `PreviewKey` 装着 (房, 波, 战力) 用来判断"这一波有没有变"。
    /// 它被 `PreviewLog` 取代了：重打折扣会让同一个房的战力在两次弹跳里
    /// 给出两个数，key 每帧都在变，判据形同虚设（见 `prepare_enemy_preview`）。
    pub room: u8,
    pub units: Vec<EnemyUnit>,
    pub total_pv: f32,
    pub act_name: String,
    pub act_desc: String,
    pub boss_name: Option<String>,
    pub boss_mechanic: Option<String>,
    /// 这一级相对波次基准 PV 的加成百分点，面板与战报都要报出来。
    pub ai_power_pct: i16,
    /// AI 应对的玩家画像。
    pub ai_situation: tog_core::AiSituation,
    /// AI 实际打出的牌名（装备 / 天赋 / 锦囊），按顺序显示。
    pub ai_cards: Vec<String>,
    /// 敌方棋手的账本摘要：`Lv4 · 3/13 · 已买 12 体力 · 觉醒 1 尊`。
    ///
    /// 由 [`crate::enemy_pilot::EnemyPilot::summary`] 现算后存进来，
    /// 不让 HUD 自己去拼：面板写"Lv4"而账本算的是另一级，是这类
    /// 双份展示最容易出的错，而它看起来只是"数字有点怪"。
    pub ai_summary: String,
    /// 这一波谁靠合成长了多少（`步兵 合1 → Lv9`）。空表示没人长。
    ///
    /// 存下来而不是在构建时直接打印：这个函数一次切换会被调两遍
    /// （整备 + 开战各一次），直接打印会让同一行在日志里重复出现，
    /// 而"日志重复"看起来像是个循环 bug，实机已经误伤过一次。
    pub grown: Vec<String>,
}

impl EnemyPreview {
    /// 按战斗 id 找敌人。属性面板与受击特效都按 id 反查。
    #[must_use]
    pub(crate) fn find(&self, id: u32) -> Option<&EnemyUnit> {
        self.units.iter().find(|u| u.id == id)
    }
}

/// 布阵排序只看三样：射程、物防、血量。
///
/// # 为什么**不**看攻击
///
/// "谁该站前面"问的是"谁挨打时更扛得住"。把伤害放进排序会让输出最高的
/// 先挨打，与"坦克顶前面、法师缩后排"正好相反——而那种排法在面板上
/// 看不出错了，只会表现成"这队敌人怎么这么好打"。
///
/// # 为什么射程是第一优先
///
/// 射程是**能不能打到**的问题，防与血只是**能扛多久**。一个射程 3 的弓手
/// 站在前排，第一轮就被贴脸，射程优势等于没有；反过来一尊坦克站后排也只是
/// 白挨两轮打。所以先按射程分层，层内再按抗击打分。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FormationShape {
    /// 攻击距离（纵深格）。`0` = 不设限（旧口径），按近战处理。
    pub range: u8,
    /// 物防。
    pub def: f32,
    /// 满血。
    pub max_hp: f32,
}

/// 敌情日志的去重键。
///
/// # 为什么单独成一个资源，而不是系统的 `Local`
///
/// [`prepare_enemy_preview`] 挂在 `OnEnter(Ready)` 与 `OnEnter(Battle)`
/// **两处**，而 Bevy 给每个挂载点各建一个系统实例、各带一份 `Local`。
/// 于是"整备建一次、开战建一次"这句话是对的，日志却是同一行念两遍——
/// 实机就是这样，而且看起来像"某个系统在空转"。
///
/// 资源是全局唯一的一份，两次挂载读到的是同一个键。
#[derive(Resource, Default)]
pub(crate) struct PreviewLog {
    /// 上一次打印出去的敌情正文。
    pub(crate) enemy: String,
    /// 上一次打印出去的敌棋手一行。
    pub(crate) pilot: String,
    /// 上一次打印出去的成长行（与战力无关，单独去重）。
    pub(crate) grown: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    // 生成与排序在 `systems::enemy_preview`：它们是"每帧推进"，
    // 而本文件只持有生成出来的结果。测试横跨两边，所以两条路径都引。
    use crate::data::GameData;
    use crate::run::Session;
    use crate::systems::enemy_preview::{build_enemy_preview, formation_order, line_label};

    fn unit() -> EnemyUnit {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let model = data
            .config
            .combat
            .prototype_model(tog_config::combat::ProtoKeyCfg::Ranger)
            .expect("游侠原型");
        EnemyUnit {
            id: crate::state::ENEMY_ID_BASE,
            name: "县衙弓手".to_string(),
            rank: 1,
            proto_label: "远程·物理·主将".to_string(),
            proto: ProtoKeyCfg::Ranger,
            line: "前排",
            tag: "霜蚀".to_string(),
            pantheon: "木系".to_string(),
            art: tog_core::Art::Swift,
            element: Some(tog_core::Element::Wood),
            stats: model.stats(100.0),
            kind: tog_core::combat::DamageKind::Physical,
            func: Some(tog_core::Func::Carry),
            tags: vec![
                data.rules
                    .synergy
                    .slot(tog_core::Tag::Frostbite, 3)
                    .expect("霜蚀在配置里"),
            ],
            level: 12,
            awake: true,
            awake_from_merge: false,
            merges: 0,
            card_id: "xian_ya_gong_shou".to_string(),
            pv: 38.0,
            row: 0,
            col: 2,
            range: 3,
            note: "测试敌".to_string(),
            ai: crate::enemy_ai::EnemyBuff::default(),
        }
    }

    #[test]
    fn 战斗单位直接搬预览不重算() {
        let u = unit();
        let battle = u.to_battle_unit();
        assert_eq!(battle.id, u.id);
        assert_eq!(battle.level, u.level);
        assert_eq!(
            battle.stats.max_hp, u.stats.max_hp,
            "看的和打的必须是同一组属性"
        );
        assert_eq!(battle.element, u.element);
        assert_eq!(battle.range, u.range, "射程也是「看的和打的是同一份」");
        assert_eq!(battle.func, u.func, "功能定位也必须是同一份");
        assert_eq!(battle.tags.len(), u.tags.len(), "词条也必须是同一份");
    }

    #[test]
    fn 按战斗id找敌人不会串人() {
        let mut preview = EnemyPreview::default();
        preview.units.push(unit());
        assert_eq!(preview.find(100).map(|u| u.name.as_str()), Some("县衙弓手"));
        assert!(preview.find(999).is_none());
    }

    #[test]
    fn 空预览表示当前没有可打的波次() {
        let p = EnemyPreview::default();
        assert!(p.units.is_empty());
        assert!(p.find(100).is_none());
    }

    // ── 敌方合成 → 编成（需求③的接线判据）──────────────────────

    /// 起手那一站的 `Session`。只填预览需要的几项，其余取配置原值。
    fn session() -> Session {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let plan = data.config.run_plan(1).expect("幕一应能装配");
        let pools = &data.config.shop.pools;
        Session {
            run: crate::run::build_run(&plan, &data.rules),
            plan,
            rank_levels: pools.rank_levels,
            merge_levels: pools.same_name_levels,
            merge_max: pools.same_name_max_stacks,
            awake_mult: pools.awake_pv_mult,
            pact_need: pools.pact_need,
            rallied: false,
            round_no: None,
            xp_round: 0,
            reversal_levels: 0,
            reversal_done: None,
        }
    }

    /// 账本里觉醒的那一尊，必须真的带着 ★ 与更高的属性出现在编成里。
    ///
    /// # 为什么这条必须从 `build_enemy_preview` 进
    ///
    /// `apply_growth` 自己算对只是一半，另一半是"它有没有被调用"。
    /// 前两批已经两次栽在同一处：单测全绿、实机没接线。所以这里读的是
    /// 最终那份 [`EnemyPreview`]——面板与战斗都只认它。
    #[test]
    fn 合成过的敌人在编成里带星且更强() {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let session = session();
        let roster = crate::board::Roster::empty(6);
        let max = data.config.shop.pools.same_name_max_stacks;

        // 房 1 的编成里有「步兵」（`bu_bing`）。把账本推到它觉醒。
        let mut led = crate::enemy_pilot::EnemyPilot::default();
        let pool = vec!["bu_bing".to_string()];
        for round in 1..=max + 1 {
            led.advance(Some(round), &pool, &data.config);
        }
        assert!(
            led.is_awake("bu_bing"),
            "先证明账本觉醒了，否则下面什么也没测"
        );

        let blank = crate::enemy_pilot::EnemyPilot::default();
        let before = build_enemy_preview(&session, &data, &roster, &blank).expect("房 1 应有敌情");
        let after = build_enemy_preview(&session, &data, &roster, &led).expect("房 1 应有敌情");

        let pick = |p: &EnemyPreview, id: &str| -> EnemyUnit {
            p.units
                .iter()
                .find(|u| u.card_id == id)
                .unwrap_or_else(|| panic!("房 1 的编成里应当有 {id}"))
                .clone()
        };
        let (a, b) = (pick(&before, "bu_bing"), pick(&after, "bu_bing"));
        assert_eq!(b.merges, max, "合成次数要落到编成里那一尊身上");
        assert!(b.awake_from_merge, "★ 只标合成觉醒，不标 BOSS");
        assert!(b.awake, "面板的星标读的是 `awake`");
        assert!(b.level > a.level, "等级要涨：Lv{} → Lv{}", a.level, b.level);
        assert!(
            b.stats.max_hp > a.stats.max_hp,
            "属性要跟着涨，否则面板写着觉醒、打起来是裸的"
        );
        assert!(
            after.total_pv > before.total_pv,
            "面板的「敌 N」必须跟着涨：{:.0} → {:.0}",
            before.total_pv,
            after.total_pv
        );

        // 同一份预览里比"合过的"与"没合过的"：两者共享同一套全局乘区
        // （等级预算、装备、天赋），所以这个比值只反映合成那一份。
        // 跨预览比绝对值是不行的——账本觉醒时对面也升了级，全局乘区跟着变。
        let ratio = |p: &EnemyPreview| {
            let hp = |id: &str| {
                p.units
                    .iter()
                    .find(|u| u.card_id == id)
                    .map_or(0.0, |u| u.stats.max_hp)
            };
            hp("bu_bing") / hp("du_tou").max(1e-6)
        };
        assert!(
            ratio(&after) > ratio(&before) * 1.05,
            "合过的那尊必须比同场的没合过的那尊更硬：{:.3} → {:.3}",
            ratio(&before),
            ratio(&after)
        );
    }

    /// 重打折扣把整队压到锚点以下时，**觉醒的那尊不许显示 Lv1**。
    ///
    /// # 这条钉的是实机看到的面板自相矛盾
    ///
    /// 「背水」每重打一次让敌人少 15% 战力（下限 50%）。房 1 的 110 PV 打到
    /// 最低只剩 55，任何一尊按战力反查都会被等级下限夹成 Lv1——包括**已经
    /// 合成觉醒**的那尊。于是头顶牌写成「步兵 ★ Lv1」：★ 说它长了，
    /// Lv 说它没长，而两者是同一块牌上的两个数。
    ///
    /// # 断言为什么钉「设计等级」而不是「> Lv1」
    ///
    /// 第一版断言写的是"觉醒那尊 > Lv1"，它**抓不住这条 bug**：折扣触底时
    /// 成长已经把属性抬了约 1.9 倍，按战力反查仍有 Lv9——把修复②（等级取
    /// 两个口径的大值）整段删掉，那条断言照样绿。真正的合同是
    /// 「Lv 不低于成长写下的那个数」，所以这里现算一遍设计等级
    /// （`基准 Lv + 合数 × 每级`）去比。
    ///
    /// 同时断言同场**没觉醒**的那尊确实是 Lv1：折扣真的把这一波压到了
    /// 锚点以下，否则"基准 Lv1"这个前提本身就不成立，比出来的数没有意义。
    #[test]
    fn 折扣压到锚点以下时觉醒的敌人不会显示一级() {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let roster = crate::board::Roster::empty(6);
        let max = data.config.shop.pools.same_name_max_stacks;

        // 账本推到「步兵」觉醒。
        let mut led = crate::enemy_pilot::EnemyPilot::default();
        let pool = vec!["bu_bing".to_string()];
        for round in 1..=max + 1 {
            led.advance(Some(round), &pool, &data.config);
        }
        assert!(led.is_awake("bu_bing"), "先证明账本觉醒了");

        // 打满三次背水：折扣触底（50%），房 1 的整队只剩 55 PV。
        let mut s = session();
        for _ in 0..3 {
            s.run.hurt(40);
            let step = s.run.settle(false);
            assert!(step.retried, "还有命就该能重打");
        }
        // 115 × 55% ≈ 63：整队已经压到锚点（115）的一半以下。
        let budget = s.run.enemy_pv().unwrap_or(0);
        assert!(
            budget <= 70,
            "折扣要真的压到底，否则这条测试什么也没测：{budget}"
        );

        let preview = build_enemy_preview(&s, &data, &roster, &led).expect("房 1 应有敌情");
        let pick = |id: &str| -> EnemyUnit {
            preview
                .units
                .iter()
                .find(|u| u.card_id == id)
                .unwrap_or_else(|| panic!("房 1 的编成里应当有 {id}"))
                .clone()
        };
        let awake = pick("bu_bing");
        let plain = pick("du_tou");
        assert!(awake.awake, "★ 要挂上");
        assert_eq!(plain.level, 1, "没觉醒的那尊被折扣压成了 Lv1");

        // 成长写下的那个数：折扣触底时整队基准是 Lv1，觉醒那尊的设计等级
        // 是 `基准 + 合数 × same_name_levels`（`apply_growth` 就是这么写的）。
        let pools = &data.config.shop.pools;
        let merges = led.merges_of("bu_bing", max.max(1));
        let base = crate::run::level_of_team_pv(budget as f32, &data.rules, &data.config);
        let design = base.saturating_add(u16::from(merges).saturating_mul(pools.same_name_levels));
        assert!(
            merges > 0,
            "账本要记着合过，否则设计等级等于基准，这条测试空转"
        );
        assert!(
            awake.level >= design,
            "觉醒的那尊显示 Lv{}，低于成长写下的 Lv{design}（基准 Lv{base} + 合 {merges} × {}）：\
             ★ 说它长了、Lv 说它没长",
            awake.level,
            pools.same_name_levels
        );
        // 玩家看得见的那半句：同一块牌上不许同时出现 ★ 与 Lv1。
        assert!(
            awake.level > 1,
            "觉醒的那尊显示 Lv{}——★ 与 Lv1 同时出现就是面板自相矛盾",
            awake.level
        );
    }

    // ── 布阵规则 ──────────────────────────────────────────────

    /// 三张牌，形状各不同：近战坦克 / 近战刺客 / 远程弓手。
    fn shapes() -> Vec<FormationShape> {
        vec![
            // 0 号：坦克，射程 1、防高血厚
            FormationShape {
                range: 1,
                def: 92.0,
                max_hp: 1560.0,
            },
            // 1 号：刺客，射程 1、脆
            FormationShape {
                range: 1,
                def: 38.0,
                max_hp: 698.0,
            },
            // 2 号：弓手，射程 3
            FormationShape {
                range: 3,
                def: 42.0,
                max_hp: 765.0,
            },
        ]
    }

    /// `state::ENEMY_SEATS` 的真实形状：两个前排夹一个后排，字面顺序前后交错。
    const SEATS: [(u8, u8); 3] = [(0, 2), (0, 5), (1, 3)];

    /// 远射站后排、近战站前排——需求的第一条，也是唯一一条不能错的。
    #[test]
    fn 射程远的排到后排() {
        let order = formation_order(&shapes(), &SEATS);
        // 弓手（2 号）必须落在纵深最靠后的那个座位（`(1,3)`，下标 2）。
        assert_eq!(
            order[2], 2,
            "射程 3 的弓手被排到了前排：近战会先贴脸，射程优势等于没有"
        );
        // 两个近战占掉剩下两个座位。
        let mut front_two = [order[0], order[1]];
        front_two.sort_unstable();
        assert_eq!(front_two, [0, 1], "前排两个座位应当都是射程 1 的");
    }

    /// 同射程时，防高、血厚的更靠前。
    ///
    /// 两者都是射程 1，坦克（防 92 / 血 1560）必须排在刺客（防 38 / 血 698）前面。
    #[test]
    fn 同射程防高血厚的靠前() {
        let order = formation_order(&shapes(), &SEATS);
        // 座位按纵深排好后，第一个座位（`(0,2)`）是最前排。
        assert_eq!(
            order[0], 0,
            "最前排应当是坦克而不是刺客——否则开局先掉的是脆皮"
        );
        assert_eq!(order[1], 1);
    }

    /// 同分时保持编成顺序（稳定排序）。
    ///
    /// 这条钉的是"零随机"：同样的编成重打，站位必须一模一样，
    /// 否则玩家在整备期看到的敌人和重打时看到的不是同一批。
    #[test]
    fn 形状完全相同时保持编成顺序() {
        let same = vec![
            FormationShape {
                range: 2,
                def: 50.0,
                max_hp: 900.0,
            },
            FormationShape {
                range: 2,
                def: 50.0,
                max_hp: 900.0,
            },
            FormationShape {
                range: 2,
                def: 50.0,
                max_hp: 900.0,
            },
        ];
        let order = formation_order(&same, &SEATS);
        assert_eq!(order, vec![0, 1, 2], "同分必须按编成顺序落座");
    }

    /// 座位表本身乱序也不影响结果：席位是按纵深重新排过的。
    ///
    /// 若直接用 `seats` 的下标当"第几前"，`(0,2) (0,5) (1,3)` 会让
    /// 第二尊坦克坐到第二个座位，而两个前排之间看不出区别——
    /// 症状是"布阵规则改了，画面却没变"。
    #[test]
    fn 座位乱序不影响落座结果() {
        let shuffled = [(1u8, 3u8), (0, 5), (0, 2)];
        let order = formation_order(&shapes(), &shuffled);
        // 最靠后的座位是下标 0（`(1,3)`），所以弓手（2 号）落在这里。
        assert_eq!(order[0], 2);
        // 最前排 `(0,2)` 是下标 2，应当是坦克。
        assert_eq!(order[2], 0);
    }

    /// 站位名按**这一波实际用到的最深一排**算，不是按绝对排号。
    ///
    /// 只用了两排时（当前 `ENEMY_SEATS` 就是这样），`row 1` 必须叫"后排"——
    /// 叫"中排"会让玩家以为后面还有一排没站人。
    #[test]
    fn 站位名相对本波最深处() {
        assert_eq!(line_label(0, 2), "前排", "贴河那排永远是前排");
        assert_eq!(line_label(1, 2), "中排");
        assert_eq!(line_label(2, 2), "后排");
        assert_eq!(line_label(1, 1), "后排", "只站两排时，第二排就是后排");
        assert_eq!(line_label(0, 0), "前排", "只站一排时没有前后之分");
    }
}
