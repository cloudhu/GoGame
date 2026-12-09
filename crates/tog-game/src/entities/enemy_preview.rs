//! 敌方阵容情报：整备期可见，且与实战共用同一份数据。
//!
//! # 为什么单独成模块
//!
//! 敌人原来是「开战那一帧按房间 PV 摊出来的一坨数值」，整备期不存在、
//! 战斗结束即销毁。玩家想据此布阵时只能看一个「敌 722」的总数——
//! 那是**结果**，不是**情报**。
//!
//! 现在把「这一波敌人是谁、多少战力、什么五行、怎么打」抽成一份纯数据
//! [`EnemyPreview`]：整备期生成给玩家看，开战时战斗单位**直接读它**。
//! 关键是后者不再自己算一遍——两处各算一次，迟早会变成
//! 「面板写着弓手、打起来是基准向量」这种查不动的偏差。
//!
//! # 敌将牌（2026-12-07）
//!
//! 身份不再从英雄卡池里抽，而是读 `config/enemy_cards.ron`：
//! 每个房有固定编成（县衙弓手 / 押纲军汉 / 老都管 / 杨志 …），
//! 每张牌自带五行、原型（→ 射程与伤害腿）、功能定位、词条。
//!
//! 属性仍按本波 PV 摊分，而且**形状也走基准向量**，不取该牌的原型。
//! 理由与上一版相同、也是被实测咬过一次的：原型的攻血分布会改胜负。
//! 同样 PV 下，三个"步兵（坦克原型）"的存活时间是三个基准向量的两倍，
//! 而面板上只写着同一个"敌 115"——那不是"敌人更有性格"，是偷偷改了曲线。
//!
//! 所以敌将牌改的是**怎么打**（射程、选靶、词条、五行），不是**多能打**。
//! 要让"高防兵"真的更耐打，改的是 `enemies.ron` 的曲线，不是这张牌。
//!
//! # 随机性
//!
//! 零随机。房号决定编成，座位决定取第几张牌（不够时循环）。
//! 玩家在整备期看到的敌人，重打时还是同一批——相克与站位应该是可规划的。

use bevy::prelude::*;
use tog_config::combat::ProtoKeyCfg;
use tog_core::combat::{Stats, Unit};

use crate::data::GameData;
use crate::run::Session;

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

/// 两尊敌人谁该更靠前。
///
/// 纯函数 + `Ordering` 而不是一个分数：分数要挑权重，而"射程差 1 等于
/// 多少点防"是一个永远调不准的问题。字典序不需要权重，也不会因为
/// 某个属性整体膨胀而悄悄改变另一条规则的地位。
#[must_use]
fn front_order(a: &FormationShape, b: &FormationShape) -> std::cmp::Ordering {
    a.range
        .cmp(&b.range)
        // 防、血都是"越大越靠前"，所以比较时反过来。
        // `total_cmp` 而不是 `partial_cmp().unwrap()`：NaN 在配置写错时
        // 是可能出现的，而 `unwrap` 会在战斗装配里 panic。
        .then_with(|| b.def.total_cmp(&a.def))
        .then_with(|| b.max_hp.total_cmp(&a.max_hp))
}

/// 把牌排到座位上：返回 `order[座位下标] = 牌下标`。
///
/// # 为什么座位要先自己排一遍
///
/// `ENEMY_SEATS` 是人手写的常量，它的顺序**不保证**由前到后
/// （当前是 `(0,2) (0,5) (1,3)`：两个前排夹一个后排，字面顺序前后交错）。
/// 若直接拿它的下标当"第几前"，第一尊坦克会被塞到第二个座位，
/// 而两个前排之间看不出区别——症状是"布阵规则明明改了，画面没变"。
///
/// 座位按 `front_of(Enemy, row)` 升序、同层按 `col` 升序排，得到一条
/// 从己方河岸往后走的轴；同层按列是从左到右，只是为了结果确定。
#[must_use]
pub(crate) fn formation_order(shapes: &[FormationShape], seats: &[(u8, u8)]) -> Vec<usize> {
    // 稳定排序（`sort_by` 而非 `sort_unstable_by`）：同分时保持编成顺序，
    // 于是"这一波敌人是谁"仍然可复现——零随机是这个模块的既有承诺。
    let mut by_front: Vec<usize> = (0..shapes.len()).collect();
    by_front.sort_by(|&a, &b| front_order(&shapes[a], &shapes[b]));

    let mut seat_axis: Vec<usize> = (0..seats.len()).collect();
    seat_axis.sort_by_key(|&i| {
        (
            tog_core::combat::Unit::front_of(tog_core::combat::Side::Enemy, seats[i].0),
            seats[i].1,
        )
    });

    let mut order = vec![0usize; seats.len()];
    for (rank, &seat_idx) in seat_axis.iter().enumerate() {
        // 牌可能比座位少（`seats.len()` 才是单位数，调用方按它取牌，
        // 所以这里两者恒等）；`min` 只是不让越界变成 panic。
        let card = by_front[rank.min(by_front.len().saturating_sub(1))];
        order[seat_idx] = card;
    }
    order
}

/// 纵深排号 → 站位名。**相对本波实际用到的最深一排**，不是绝对排号。
///
/// # 为什么不能按绝对排号写死
///
/// 棋盘单边有 4 排，但 `ENEMY_SEATS` 只用前两排。按绝对排号写的表会把
/// `row 1` 叫成"中排"——于是敌方唯一那排远程兵在面板上显示"中排"，
/// 而玩家看得见后面还空着两排，只会以为布阵漏人了。
///
/// 按相对位置说的才是玩家要的那句话："这一波里，它是最靠后的一批"。
/// 敌方 `row 0` 贴河（`front == 1`），所以是前排；我方 `row 0` 才是
/// 己方前排——同一个数字在两侧是两片地。
#[must_use]
fn line_label(row: u8, deepest: u8) -> &'static str {
    if row == 0 {
        "前排"
    } else if row >= deepest {
        "后排"
    } else {
        "中排"
    }
}

/// 由当前波次生成敌方阵容。无波次时返回 `None`。
///
/// # 为什么编成缺失时返回 `None` 而不是"用基准向量凑一队"
///
/// 凑一队会让"配置漏了一个房"表现成"这一波敌人没有名字、没有五行、
/// 属性还正常"——一个看起来像 bug、其实像正常的状态。返回 `None`
/// 会让整备面板直接空掉，而 `Config::check_enemy_cards` 在加载期就会拦住。
#[must_use]
pub(crate) fn build_enemy_preview(
    session: &Session,
    data: &GameData,
    player_roster: &crate::board::Roster,
    enemy: &crate::enemy_pilot::EnemyPilot,
) -> Option<EnemyPreview> {
    let wave = session.wave()?;
    let enemy_pv = session.run.enemy_pv().unwrap_or(wave.enemy_pv) as f32;
    let seats = crate::state::ENEMY_SEATS;
    if seats.is_empty() {
        return None;
    }
    let per = enemy_pv / seats.len() as f32;
    // 等级与玩家**同一把尺子**：整队战力 → 等价棋手等级。
    //
    // 这里曾经是 `per / base_stats.atk`（单兵战力 ÷ 基准攻击）。它漏了
    // 玩家侧的两处除法（摊到 n 尊、以及 `player_headroom` 余量），
    // 于是整队 110 的敌人被夹成 Lv1，而 Lv18 的玩家打不过它——
    // 实机日志里就是「县衙弓手 Lv1」对「侯健 Lv18」，两边各说各话。
    // 换算只留一个出口（`run::level_of_team_pv`），面板、头顶牌、日志
    // 三处都读它，才不会有第二个口径。
    let level = crate::run::level_of_team_pv(enemy_pv, &data.rules, &data.config);
    let room_element = data.config.enemies.room_element(wave.room);
    // 房号 1..=15 → 幕 1..=3。房号是唯一真相，不另存一份 act。
    let act = (wave.room.saturating_sub(1) / 5) + 1;
    let modifier = data
        .config
        .enemies
        .act_modifiers
        .iter()
        .find(|m| m.act == act);
    let boss = data
        .config
        .enemies
        .bosses
        .iter()
        .find(|b| b.room == wave.room);

    let synth = &data.rules.synergy;
    let model = tog_core::PowerModel::from_rules(&data.rules);

    // ① 先把这一波要上场的牌取满。
    //
    // 取牌口径与 `card_at` 完全一致（按编成顺序循环取模），只是**不再**
    // 顺手把第 j 张塞进第 j 个座位——座位是"站哪儿"，牌是"谁"，
    // 两者本来就该由布阵规则连起来，而不是由数组下标连起来。
    let roster = data.config.enemy_cards.roster(wave.room)?;
    if roster.is_empty() {
        return None;
    }
    let mut picks = Vec::with_capacity(seats.len());
    for j in 0..seats.len() {
        let id = &roster[j % roster.len()];
        let card = data.config.enemy_cards.card(id)?;
        let proto = data.config.combat.prototype(card.proto)?;
        picks.push((card, proto, model.stats(per)));
    }

    // ② 排座位：射程近的、防高的、血厚的往前坐。
    let shapes: Vec<FormationShape> = picks
        .iter()
        .map(|(_, proto, stats)| FormationShape {
            range: proto.range,
            def: stats.def,
            max_hp: stats.max_hp,
        })
        .collect();
    let order = formation_order(&shapes, &seats);
    // 这一波实际用到的最后一排：站位名按它说"前/后"，不按绝对排号。
    let deepest = seats.iter().map(|s| s.0).max().unwrap_or(0);
    // 首领牌（编成第一位）走 `awake` 金身：它跟**牌**走，不跟座位走。
    // 跟座位走的话，一个射程 3 的首领被排到后排就不再是金身，
    // 而"BOSS 在不在场"是这一房的身份，不该由站位决定。
    let boss_card = roster.first().map(String::as_str);

    let mut units = Vec::with_capacity(seats.len());
    for (seat_idx, &(row, col)) in seats.iter().enumerate() {
        let (card, proto, stats) = &picks[order[seat_idx]];
        // 属性形状恒为基准向量（见文件头）。原型只借出"怎么打"的三项：
        // 射程、伤害腿（可被牌覆盖）、以及面板上的定位串。
        let element = card.element.map(|e| e.to_element()).or(room_element);
        let kind = card
            .damage
            .map_or_else(|| proto.damage.to_kind(), |d| d.to_kind());
        let func = card.func.to_func();
        // 词条：id → 规则 → 槽位（次数上限来自词条自己的 `max_stack`）。
        let mut tags = Vec::new();
        for id in &card.tags {
            if let (Some(cfg), Some(tag)) = (
                data.config.factions.tag(id),
                tog_config::factions::tag_of(id),
            ) && let Some(slot) = synth.slot(tag, cfg.max_stack)
            {
                tags.push(slot);
            }
        }
        let tag_label = tags
            .iter()
            .map(|t| t.rule.tag.name())
            .collect::<Vec<_>>()
            .join("·");
        units.push(EnemyUnit {
            // id 绑**座位**而不是牌：`id` 是"第几个站在那里的敌人"，
            // 面板、受击特效、战报都按它反查；绑牌的话同一张牌循环两次
            // 就会撞 id。
            id: crate::state::ENEMY_ID_BASE + seat_idx as u32,
            name: card.name.clone(),
            rank: card.rank,
            proto_label: tog_core::BattleRole::of(proto.range, kind, func).label(),
            proto: proto.key,
            line: line_label(row, deepest),
            tag: tag_label,
            pantheon: element.map_or_else(String::new, |e| format!("{}系", e.name())),
            art: card.art.to_art(),
            element,
            // 属性按本波 PV 摊分，形状走基准向量：牌只改"怎么打"。
            stats: *stats,
            kind,
            func: Some(func),
            tags,
            level,
            awake: boss_card == Some(card.id.as_str()) && boss.is_some(),
            // 合成成长由下面的 `apply_growth` 统一兑现：它要读账本、
            // 还要按等级表把属性抬一遍，塞进这个字面量会让两处各算一遍。
            awake_from_merge: false,
            merges: 0,
            card_id: card.id.clone(),
            pv: per,
            row,
            col,
            range: proto.range,
            note: card.note.clone(),
            ai: crate::enemy_ai::EnemyBuff::default(),
        });
    }

    // ── 敌方棋手落子 ──
    //
    // 放在编成之后、封装预览之前：AI 只改动属性与词条，不改站位与身份。
    // "谁站哪儿"仍由 `formation_order` 决定，"他是谁"仍由敌将牌决定。
    //
    // 先结算**成长**（同名卡合成 → 等级 → 觉醒），再兑现**这一回合打的牌**：
    // 前者是这尊敌人自己攒出来的，后者是棋手这一手打出去的。顺序反过来
    // 不会算出不同的数（都在同一组线性属性上做乘法），但 `apply` 结尾那句
    // "PV 按兑现后的属性反算"会漏掉成长那一份，面板就会报一个小了的"敌 N"。
    let growth = crate::enemy_ai::apply_growth(&mut units, data, enemy);
    let situation = crate::enemy_ai::read_situation(player_roster, data);
    let plan = tog_core::enemy_ai::plan(
        &data.config.enemy_ai.levels(),
        &data.config.enemy_ai.tactics(),
        &crate::enemy_ai::catalog(&data.config),
        enemy.level(),
        situation,
    );
    // 只取"加成了多少"与"打了哪几张"。等级不在这里带出去：面板与日志都读
    // `enemy.summary()`（账本现算），两处各存一份 Lv 迟早会写出两个数。
    // `p.level` 与 `enemy.level()` 恒等——前者就是后者查表得来的。
    let (ai_power_pct, situation, ai_cards) = match plan {
        Some(p) => {
            let cards = crate::enemy_ai::apply(&p, data, &mut units);
            (p.power_pct, p.situation, cards)
        }
        // 账本等级必在表内（表覆盖 1..=MAX_LEVEL），走不到这里。
        // 真走到了也宁可"没有加成"而不是"按 1 级给一整套牌"。
        None => (0, situation, Vec::new()),
    };
    // 面板上的"敌 N"必须是兑现后的实际战力：AI 加了装备与等级以后
    // 还沿用曲线原值，会让玩家按一个假数字做布阵决定。
    let total_pv = units.iter().map(|u| u.pv).sum();

    // 等级**最后才算**，而且按兑现后的战力反查。
    //
    // # 为什么不能沿用建队时那个数
    //
    // 建队时算的是"这一波的设计战力"，而成长（同名卡）与棋手打出的装备牌
    // 会把某一尊抬得比设计值高得多。实机就是这样：房 1 的设计战力 110，
    // 兑现之后整队 162，而卡面还写着 Lv1——玩家看到的是
    // 「Lv1 弓手打赢我 Lv18」，输赢与数字完全反向。
    //
    // 所以等级是**结果的标签，不是输入**：所有加成落定之后，
    // 每一尊按自己的战力反查一次。反查用 `u.pv × 队数`，
    // 因为玩家的等级是按整队 PV 定的（`god_pv` 会把整队摊到 n 尊），
    // 单兵战力必须先还原成整队口径，两侧才是同一把尺子。
    let units_n = units.len().max(1) as f32;
    for u in &mut units {
        u.level = crate::run::level_of_team_pv(u.pv * units_n, &data.rules, &data.config);
    }

    Some(EnemyPreview {
        room: wave.room,
        units,
        total_pv,
        act_name: modifier.map_or_else(String::new, |m| m.name.clone()),
        act_desc: modifier.map_or_else(String::new, |m| m.desc.clone()),
        boss_name: boss.map(|b| b.name.clone()),
        boss_mechanic: boss.map(|b| b.mechanic.clone()),
        ai_power_pct,
        ai_situation: situation,
        ai_cards,
        ai_summary: enemy.summary(&data.config),
        grown: growth,
    })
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
    enemy: String,
    /// 上一次打印出去的敌棋手一行。
    pilot: String,
    /// 上一次打印出去的成长行（与战力无关，单独去重）。
    grown: String,
}

/// 在切进整备 / 切进战斗时重建预览。
///
/// 两个入口都挂：整备期要给玩家看，战斗期要保证魔改 `TOG_AUTOBATTLE`
/// 跳过整备时也有数据。同一份逻辑跑两次比「只在整备期生成」更安全，
/// 代价是一次几十微秒的查表。
pub(crate) fn prepare_enemy_preview(
    session: Res<Session>,
    data: Res<GameData>,
    pilot: Res<crate::pilot::Pilot>,
    roster: Res<crate::board::Roster>,
    enemy: Res<crate::enemy_pilot::EnemyPilot>,
    mut preview: ResMut<EnemyPreview>,
    // 上一次真正打印出去的那几行。见 `PreviewLog`。
    mut log: ResMut<PreviewLog>,
) {
    match build_enemy_preview(&session, &data, &roster, &enemy) {
        Some(next) => {
            // 同一份敌情只打印一次。
            //
            // 这个函数挂在 `OnEnter(Ready)` 与 `OnEnter(Battle)` **两处**，
            // 而这两处之间存在来回切换的可能（阵容为空时 `begin_battle`
            // 会把状态推回 `Ready`，自动路径下一帧又推进来）。没有这道闸，
            // 一次抖动就变成每帧一行敌情——而它看起来只是"日志有点多"，
            // 真正的症状是那个循环本身。
            //
            // # 为什么判据是"打印出来的文本"（2026-12-08 实机）
            //
            // 原本靠一个 `PreviewKey`（房 + 波 + 战力）判断"这一波有没有变"。
            // 它被打穿了：重打折扣让同一个房在两次弹跳里给出 162 / 137 两个数，
            // key 每帧都在变，闸形同虚设，日志刷成两行交替。
            //
            // 现在直接比**要打印的文本**：文本没变就不打。这比给 key 再加字段稳，
            // 因为它不会漏掉将来新加进日志的任何一项。
            //
            // 日志按**座位顺序**打印，并带站位与射程：布阵规则改完之后，
            // "谁站前排"是唯一能在无人值守日志里核对的东西——
            // 只打名字的话，排序对错在日志上完全看不出来。
            //
            // 合成过的牌带 `★` 与次数：需求要的是"敌方会合成、会变强"，
            // 而单测只能证明账本算对了，实机上它到底有没有长到单位身上，
            // 只有这一行能答。玩家等级一并报出，两边的 `Lv` 才是可对照的。
            let names: Vec<String> = next
                .units
                .iter()
                .map(|u| {
                    let star = if u.awake_from_merge { "★" } else { "" };
                    let merge = if u.merges > 0 {
                        format!("·合{}", u.merges)
                    } else {
                        String::new()
                    };
                    format!(
                        "{}{star} Lv{}[{}/{}/射{}]{merge}",
                        u.name, u.level, u.line, u.proto_label, u.range
                    )
                })
                .collect();
            // 成长与打牌各记一笔：成长是"对面自己攒出来的"，
            // 出牌是"这一手打出去的"。混成一行之后，玩家分不清
            // 对面是靠积累还是靠这一波的运气。
            //
            // 三行各用各的去重键。共用一个键的后果是实机看到的：
            // "总战力"会随重打折扣在 162 / 137 之间抖，于是同一句
            // "步兵 合1 → Lv9"和同一行"敌棋手 Lv2 · 1/13"被反复重印，
            // 而它们其实一个字都没变。
            let grown = next.grown.join(" / ");
            if !grown.is_empty() && grown != log.grown {
                println!("▶ 敌将成长：{grown}");
                log.grown.clone_from(&grown);
            }
            let text = format!(
                "▶ 敌情：房 {} · {} 尊 · 总战力 {:.0} · 幕「{}」 · {}",
                next.room,
                next.units.len(),
                next.total_pv,
                next.act_name,
                names.join(" / ")
            );
            if text != log.enemy {
                println!("{text}");
                log.enemy.clone_from(&text);
            }
            let text = format!(
                "▶ 敌棋手：{} · 玩家 Lv{} · +{}% · 应对「{}」 · 牌 {}",
                next.ai_summary,
                pilot.level(),
                next.ai_power_pct,
                crate::enemy_ai::situation_name(next.ai_situation),
                if next.ai_cards.is_empty() {
                    "—".to_string()
                } else {
                    next.ai_cards.join(" / ")
                }
            );
            if text != log.pilot {
                println!("{text}");
                log.pilot.clone_from(&text);
            }
            *preview = next;
        }
        None => *preview = EnemyPreview::default(),
    }
}

/// 敌方模型标记。离开战斗 / 换房时清掉，避免上一场的敌人留在棋盘上。
#[derive(Component)]
pub(crate) struct EnemyView;

/// 模型对应的敌方单位 id。受击特效与属性面板都按 id 反查，
/// 不靠「第几个实体」——实体顺序在 despawn 之后就不再可靠。
#[derive(Component)]
pub(crate) struct EnemyMarker(pub u32);

/// 生成敌方阵列。
///
/// `marching = false` 用于整备期（原地站着），`true` 用于开战（走向河岸）。
/// 两条路径共用这一个函数，否则「整备期看到的站位」和「开战时的起点」
/// 会各由一处代码决定，改了一处就对不上。
pub(crate) fn spawn_enemy_views(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    preview: &EnemyPreview,
    shape: &crate::board::BoardShape,
    marching: bool,
) {
    let body = meshes.add(Cylinder::new(0.36, 1.3));
    let head = meshes.add(Sphere::new(0.28));
    // 敌方配色：低饱和灰紫 + 暗红余烬。敌我识别的第一信号是**饱和度**，
    // 不是色相：亮酒红会和火行的饱和红在俯视下混成一片。
    let body_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.17, 0.15, 0.18),
        emissive: LinearRgba::rgb(0.07, 0.008, 0.015),
        perceptual_roughness: 0.85,
        ..default()
    });
    let head_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.30, 0.28, 0.30),
        perceptual_roughness: 0.90,
        ..default()
    });

    for unit in &preview.units {
        let base = shape.seat(tog_core::combat::Side::Enemy, unit.row, unit.col);
        let mut root = commands.spawn((
            EnemyView,
            EnemyMarker(unit.id),
            Transform::from_translation(base).with_scale(Vec3::splat(crate::board::GOD_BASE_SCALE)),
            Visibility::default(),
        ));
        if marching {
            // 位置取自**规则层**的纵深，不再本地推一格。
            // 开战瞬间两者是同一个点，所以这一步等于"别动"——但写成
            // `front_seat` 而不是删掉，是为了让"位置只有一个来源"在代码里看得见。
            root.insert(crate::board::March(shape.front_seat(
                tog_core::combat::Unit::front_of(tog_core::combat::Side::Enemy, unit.row),
                unit.col,
            )));
        }
        // 悬停预览 + 单击钉住，与手牌 / 头顶牌走同一条通路。
        crate::inspect::attach(&mut root, crate::inspect::Target::Enemy(unit.id));
        root.with_children(|r| {
            r.spawn((
                Mesh3d(body.clone()),
                MeshMaterial3d(body_mat.clone()),
                Transform::from_xyz(0.0, 0.65, 0.0),
            ));
            r.spawn((
                Mesh3d(head.clone()),
                MeshMaterial3d(head_mat.clone()),
                Transform::from_xyz(0.0, 1.58, 0.0),
            ));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
