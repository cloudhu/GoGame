//! 敌方棋手 AI 的装配层：把纯规则选出的牌，兑现成敌方单位身上的属性。
//!
//! # 分层
//! - 选哪几张、几级、什么强度 → [`tog_core::enemy_ai`]（零随机、零依赖）
//! - 牌的内容（白值、触发、天赋数值、锦囊数值）→ 三份既有配置
//! - 本文件只做**兑现**：id → 配置条目 → 属性 / 触发器 / 词条
//!
//! # 为什么敌人也要真的挂装备触发器
//! 只把装备的白值乘上去，看起来一样，但"每 4 击 ×2.25"这类效果永远不发生。
//! 玩家会读到一件写着触发条件的敌方装备，实战却完全没有那一下——
//! 这与玩家侧装备白吃一次折算同一类错误。所以 `GearCfg::triggers()` 直接挂到
//! `Unit` 上，敌方与玩家共用 `GearState` 的执行路径。
//!
//! # 绝对不使用玩家英雄牌
//! 目录由装备 / 天赋 / 效果三份配置生成，英雄卡池根本不在入参里。

use tog_config::Config;
use tog_config::pilot::{TalentBonus, TalentEffect, TalentStatus};
use tog_core::AiCard;
use tog_core::AiCardKind;
use tog_core::AiRole;
use tog_core::AiSituation;
use tog_core::GearStat;
use tog_core::enemy_ai as ai;

use crate::board::Roster;
use crate::data::GameData;
use crate::enemy_preview::EnemyUnit;

/// AI 这一波真正兑现的牌。挂在每尊敌人身上，供属性面板与战报反查。
#[derive(Clone, Debug, Default)]
pub(crate) struct EnemyBuff {
    pub gear: Vec<String>,
    pub talents: Vec<String>,
    pub tricks: Vec<String>,
    pub triggers: Vec<tog_core::GearTrigger>,
}

/// 装备属于哪一型：白值里进攻项与防守项谁的份额更大。
///
/// 同分时归进攻，是刻意选的：一件"攻击 +35% / 生命 +35%"的装备
/// 在 AI 眼里是**输出件**，因为它给的是出手方式；纯堆血另有防御件。
/// 判据集中在这里，不让每个调用点自己比一串 pct。
fn gear_role(standing: &[tog_core::Standing]) -> AiRole {
    let sum = |stat: GearStat| -> f32 {
        standing
            .iter()
            .filter(|s| s.stat == stat)
            .map(|s| s.pct)
            .sum()
    };
    let offense =
        sum(GearStat::Atk) + sum(GearStat::Mag) + sum(GearStat::CritRate) + sum(GearStat::CritDmg);
    let defense = sum(GearStat::Hp) + sum(GearStat::Def) + sum(GearStat::Res);
    let tempo = sum(GearStat::AtkSpeed);
    if offense >= defense && offense >= tempo {
        AiRole::Offense
    } else if defense >= tempo {
        AiRole::Defense
    } else {
        AiRole::Tempo
    }
}

/// 天赋属于哪一型。只收有落点的数值型天赋：
/// 标注 Pending 的条目选了也不会生效，放进目录等于给 AI 发空牌。
fn talent_role(effect: TalentEffect) -> Option<AiRole> {
    if !effect.is_live() {
        return None;
    }
    match effect {
        TalentEffect::Stats { stat, .. } => match stat {
            tog_config::pilot::StatKind::Atk | tog_config::pilot::StatKind::Mag => {
                Some(AiRole::Offense)
            }
            tog_config::pilot::StatKind::Hp
            | tog_config::pilot::StatKind::Def
            | tog_config::pilot::StatKind::Res => Some(AiRole::Defense),
            tog_config::pilot::StatKind::AtkSpeed => Some(AiRole::Tempo),
        },
        TalentEffect::CritRateFlat { .. } => Some(AiRole::Offense),
        _ => None,
    }
}

/// AI 可用牌目录。英雄牌没有入口。
#[must_use]
pub(crate) fn catalog(config: &Config) -> Vec<AiCard> {
    let mut out = Vec::new();
    for g in &config.equipment.gear {
        if let Some(pool) = g.base_pool() {
            out.push(AiCard {
                id: g.id.clone(),
                role: gear_role(&pool),
                kind: AiCardKind::Gear,
            });
        }
    }
    for t in &config.pilot.talents.items {
        if t.status != TalentStatus::Live {
            continue;
        }
        if let Some(role) = talent_role(t.effect) {
            out.push(AiCard {
                id: t.id.clone(),
                role,
                kind: AiCardKind::Talent,
            });
        }
    }
    // 三张锦囊的 id 必须来自 shop.ron（加载期 check_enemy_ai 已证明它们在），
    // 不给 AI 另建一套牌名。这里只能存 id：`apply` 按 id 反查效果数值，
    // 存显示名会让 HUD 写着「借势」、实战却一张也没打出去。
    for (id, role) in [
        ("party_buff", AiRole::Defense),
        ("grade_up", AiRole::Tempo),
        ("tag_slot", AiRole::Tempo),
    ] {
        debug_assert!(
            config.shop.effects.iter().any(|e| e.id == id),
            "加载期校验应保证 AI 锦囊 id 存在：{id}"
        );
        out.push(AiCard {
            id: id.to_string(),
            role,
            kind: AiCardKind::Trick,
        });
    }
    out
}

/// 局面的中文名。战报与 HUD 共用，避免两处各写一遍 match 后漏掉新变体。
#[must_use]
pub(crate) fn situation_name(s: AiSituation) -> &'static str {
    match s {
        AiSituation::Even => "均势",
        AiSituation::FrontHeavy => "前排厚",
        AiSituation::BackHeavy => "后排厚",
        AiSituation::MagicHeavy => "法术多",
        AiSituation::Spread => "铺得开",
    }
}

/// 玩家阵容 → AI 看到的局面。
///
/// `front` / `back` 用**相对行**的前一半划分，与玩家侧天赋的 `StatScope::Front`
/// 判据同源，不让"前排"在敌我两侧各有一个定义。
#[must_use]
pub(crate) fn read_situation(roster: &Roster, data: &GameData) -> AiSituation {
    let half = usize::from(data.config.rooms.board.rows / 2) / 2;
    let mut front = 0usize;
    let mut back = 0usize;
    let mut magic = 0usize;
    let mut distinct = std::collections::HashSet::new();
    for g in roster.gods() {
        if usize::from(g.row) < half {
            front += 1;
        } else {
            back += 1;
        }
        distinct.insert(g.name.as_str());
        if let Some(p) = data.config.combat.prototype(g.proto)
            && p.damage.to_kind() == tog_core::DamageKind::Magical
        {
            magic += 1;
        }
    }
    let total = roster.gods().len();
    let share = if total == 0 {
        0.0
    } else {
        magic as f32 / total as f32
    };
    ai::read_situation(front, back, share, distinct.len())
}

/// 按五项线性属性等比放大，不给速率类偷加百分比。
fn scale_core(stats: &mut tog_core::Stats, pct: f32) {
    for stat in [
        GearStat::Atk,
        GearStat::Mag,
        GearStat::Hp,
        GearStat::Def,
        GearStat::Res,
    ] {
        *stats = stat.scale(*stats, pct);
    }
}

/// 一张天赋兑现成属性。只处理目录里那几种有落点的效果。
fn apply_talent(effect: TalentEffect, stats: &mut tog_core::Stats, is_front: bool) {
    let mut bonus = TalentBonus::default();
    bonus.add(effect);
    bonus.apply(stats, is_front);
}

/// 兑现整份决策。返回按类别排好的牌名，供 HUD 与战报显示。
///
/// # 顺序为什么固定
/// 等级预算 → 装备 → 天赋 → 锦囊。天赋文档写明"排在装备之后乘"，
/// 这里照同一顺序执行；调换之后面板仍是对的，数值却会与玩家侧口径漂移。
pub(crate) fn apply(plan: &ai::AiPlan, data: &GameData, units: &mut [EnemyUnit]) -> Vec<String> {
    let cfg = &data.config;
    let mut display = Vec::new();

    if plan.power_pct != 0 {
        let pct = f32::from(plan.power_pct) / 100.0;
        for u in units.iter_mut() {
            scale_core(&mut u.stats, pct);
        }
    }

    for id in &plan.gear {
        let Some(g) = cfg.equipment.gear.iter().find(|g| g.id == *id) else {
            continue;
        };
        // `base_pool` 是白值 + 代价；条件走真触发器，不走定价折算。
        // 两处都吃会让同一条件生效两遍（docs/04 的旧坑）。
        if let Some(pool) = g.base_pool() {
            let standing: Vec<tog_core::Standing> = pool.to_vec();
            for u in units.iter_mut() {
                u.stats = tog_core::gear::apply_standing(u.stats, &standing);
            }
        }
        let triggers = g.triggers();
        for u in units.iter_mut() {
            u.ai.triggers.extend(triggers.iter().copied());
            u.ai.gear.push(g.name.clone());
        }
        display.push(g.name.clone());
    }

    for id in &plan.talents {
        let Some(t) = cfg.pilot.talents.items.iter().find(|t| t.id == *id) else {
            continue;
        };
        for u in units.iter_mut() {
            // 敌方 row 0 贴河，与玩家侧 `StatScope::Front` 同一判据。
            apply_talent(t.effect, &mut u.stats, u.row == 0);
            u.ai.talents.push(t.name.clone());
        }
        display.push(t.name.clone());
    }

    for id in &plan.tricks {
        let Some(e) = cfg.shop.effects.iter().find(|e| e.id == *id) else {
            continue;
        };
        match id.as_str() {
            "party_buff" => {
                let pct = f32::from(cfg.enemy_ai.tricks.party_buff_pct) / 100.0;
                for u in units.iter_mut() {
                    scale_core(&mut u.stats, pct);
                    u.ai.tricks.push(e.name.clone());
                }
            }
            "grade_up" => {
                let levels = cfg.enemy_ai.tricks.grade_levels;
                let lo = data.rules.level.range().min;
                let hi = data.rules.level.range().max;
                for u in units.iter_mut() {
                    let before = u.level.clamp(lo, hi);
                    let after = before.saturating_add(levels).min(hi);
                    let ratio =
                        data.rules.level.mult(after) / data.rules.level.mult(before).max(1e-6);
                    scale_core(&mut u.stats, ratio - 1.0);
                    u.level = after;
                    u.ai.tricks.push(e.name.clone());
                }
            }
            "tag_slot" => {
                if let Some(tag_id) = cfg.enemy_ai.tricks.extra_tags.first()
                    && let Some(tag_cfg) = cfg.factions.tag(tag_id)
                    && let Some(tag) = tog_config::factions::tag_of(tag_id)
                {
                    // 只给首领补：给全队都补等于把"敌方棋手会下锦囊"
                    // 变成一次性全民加成，而阵容里看不到谁吃了那张牌。
                    if let Some(boss) = units.first_mut()
                        && let Some(slot) = data.rules.synergy.slot(tag, tag_cfg.max_stack)
                    {
                        boss.tags.push(slot);
                        boss.ai.tricks.push(e.name.clone());
                    }
                }
            }
            _ => {}
        }
        display.push(e.name.clone());
    }

    // PV 的返算**不在这里**：它要读"这尊自己的原型"，而本函数只拿得到
    // `units`。原先这里用**战士**原型当锚，`with_kind(Magical)` 之后分母是
    // `战士.mag == 0`，被 `max(EPSILON)` 兜成 1e-6——法术单位的 PV 因此
    // 炸到 **3.0e10**（实机「敌 73953968128」、老都管 Lv999）。
    // 现在由 `build_enemy_preview` 在全部加成落定之后按各自原型统一返算。
    display
}

/// 一尊敌人**现在**值多少战力。纯函数，只读属性。
///
/// # 为什么锚必须是它**自己的**原型
///
/// `PowerModel::pv_of` 的分母是 `kind.offense(base)`——"这条腿在基准向量上
/// 有多强"。用战士原型当锚，法术腿的分母就是 `战士.mag`，而它是 0。
/// 于是任何法术单位都被 `EPSILON` 除出天文数字：面板写「敌 73953968128」、
/// 等级被夹成 Lv999，还会**真的触发碾压**（`Unit::level` 参与碾压判定）。
///
/// 自己的原型则保证分母非零：法师的 `mag` 是它的主腿，`pv_of` 因此在
/// `per` 附近自洽——"看的和打的是同一份"。
///
/// # 牌改了伤害腿怎么办
///
/// `card.damage` 允许把一张牌的伤害腿改成另一条（配置里目前没人这么写，
/// 但校验没禁止）。那时自己原型的基准向量可能正好缺这条腿——退回
/// [`DamageKind::True`]（取两条腿的较大者），宁可粗一档也不要除零。
#[must_use]
pub(crate) fn pv_of_unit(u: &EnemyUnit, data: &GameData) -> f32 {
    let Some(model) = data.config.combat.prototype_model(u.proto) else {
        return u.pv;
    };
    // 分母（这条腿在**自己**原型基准向量上有多强）为 0 时换真伤腿：
    // 真伤取 `max(atk, mag)`，两张牌里总有一条腿非零。
    let with = |kind| {
        let m = model.with_kind(kind);
        (m.kind().offense(&m.base()) > f32::EPSILON).then(|| m.pv_of(&u.stats))
    };
    with(u.kind)
        .or_else(|| with(tog_core::combat::DamageKind::True))
        .unwrap_or(u.pv)
}

/// 兑现敌方棋手的**合成成长**：同名卡叠出来的等级，与叠满之后的金身。
///
/// # 为什么单独一步、且排在打牌之前
///
/// 合成是"这尊敌人自己长出来的"，装备 / 天赋 / 锦囊是"棋手这一手打出去的"。
/// 玩家侧的乘区顺序是 装备 → 觉醒 → 天赋，两者都乘在**基础属性之上**；
/// 这里先结算成长，再让 [`apply`] 把牌兑现上去。
///
/// 顺序反了不会算出不同的数（都是同一组线性属性上的乘法），但会让
/// `apply` 结尾那句"PV 按兑现后的属性反算"漏掉成长那一份——面板会报一个
/// 小了的"敌 N"，而那正是玩家做布阵决定时唯一在看的数。
///
/// # 等级怎么涨
///
/// 与玩家侧同一条公式的敌方版：`等级 += 合成次数 × same_name_levels`，
/// 再按等级表把属性抬到对应倍率。**不**另写一个"敌方合成加成"常数——
/// 玩家合三张涨 24 级、对面合三张涨 20 级，玩家读到的就是"规则对我不一样"。
///
/// 返回值是给人看的成长摘要（`县衙弓手 Lv12→Lv20`），空表示这一波没人长。
pub(crate) fn apply_growth(
    units: &mut [EnemyUnit],
    data: &GameData,
    enemy: &crate::enemy_pilot::EnemyPilot,
) -> Vec<String> {
    let pools = &data.config.shop.pools;
    let max_merge = pools.same_name_max_stacks.max(1);
    let step = pools.same_name_levels;
    let lo = data.rules.level.range().min;
    let hi = data.rules.level.range().max;
    let mut grown = Vec::new();
    for u in units.iter_mut() {
        let merges = enemy.merges_of(&u.card_id, max_merge);
        if merges > 0 {
            let before = u.level.clamp(lo, hi);
            let after = before
                .saturating_add(u16::from(merges).saturating_mul(step))
                .min(hi);
            // 与 `grade_up` 锦囊同一个写法：抬等级就要抬属性，
            // 只改卡面数字会让"对面升级了"在战场上完全看不出来。
            let ratio = data.rules.level.mult(after) / data.rules.level.mult(before).max(1e-6);
            scale_core(&mut u.stats, ratio - 1.0);
            u.level = after;
            u.merges = merges;
            // 日志只报"合了几张"，不报等级：`level` 在这里只是算乘区用的
            // 中间量，真正的等级由调用方按**兑现后的战力**反查
            //（见 `build_enemy_preview` 末尾那段）。写在这里会印出一个
            // 与面板不一致的 Lv，而两个 Lv 并存比没有 Lv 更难解释。
            grown.push(format!("{} 合{merges}", u.name));
        }
        if enemy.is_awake(&u.card_id) {
            // 觉醒乘区与玩家同源（`shop.ron` 的 `awake_pv_mult`），
            // 且只放大五个线性属性——攻速、暴击率不在此列，理由见 `gear::awaken`。
            u.stats = tog_core::gear::awaken(u.stats, pools.awake_pv_mult);
            u.awake_from_merge = true;
            // `awake` 是"面板上要不要打 ★"，两个来源都要置位；
            // 想区分"BOSS 标识"与"合成成长"的调用方读 `awake_from_merge`。
            u.awake = true;
            grown.push(format!("{} ★觉醒", u.name));
        }
    }
    grown
}

/// 测试夹具：造一尊最简敌人，用来验兑现顺序与目录边界。
#[cfg(test)]
pub(crate) fn test_unit(name: &str) -> EnemyUnit {
    let data = GameData::load().expect("测试要能读到 config 目录");
    let model = data
        .config
        .combat
        .prototype_model(tog_config::combat::ProtoKeyCfg::Warrior)
        .expect("战士原型");
    EnemyUnit {
        id: crate::state::ENEMY_ID_BASE,
        name: name.to_string(),
        rank: 1,
        proto_label: "近战·物理·主将".to_string(),
        proto: tog_config::combat::ProtoKeyCfg::Warrior,
        line: "前排",
        tag: String::new(),
        pantheon: String::new(),
        art: tog_core::Art::Cleave,
        element: None,
        stats: model.stats(100.0),
        kind: tog_core::DamageKind::Physical,
        func: Some(tog_core::Func::Carry),
        tags: Vec::new(),
        level: 1,
        awake: false,
        awake_from_merge: false,
        merges: 0,
        card_id: String::new(),
        pv: 100.0,
        row: 0,
        col: 2,
        range: 1,
        note: String::new(),
        ai: EnemyBuff::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 目录里没有玩家英雄牌() {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let cards = catalog(&data.config);
        assert!(cards.len() > 30, "装备天赋锦囊都应进目录");
        assert!(cards.iter().all(|c| matches!(
            c.kind,
            AiCardKind::Gear | AiCardKind::Talent | AiCardKind::Trick
        )));
        let hero = data.config.factions.pantheons[0]
            .gods
            .first()
            .expect("至少一尊神");
        assert!(
            cards.iter().all(|c| c.id != hero.name),
            "英雄名不得出现在 AI 目录里"
        );
    }

    #[test]
    fn 目录里的锦囊用效果id而不是显示名() {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let tricks: Vec<_> = catalog(&data.config)
            .into_iter()
            .filter(|c| c.kind == AiCardKind::Trick)
            .collect();
        assert_eq!(tricks.len(), 3);
        for c in tricks {
            assert!(
                data.config.shop.effects.iter().any(|e| e.id == c.id),
                "AI 锦囊必须按 shop.ron 的 id 入目录，否则 apply 查不到：{}",
                c.id
            );
        }
    }

    #[test]
    fn 从目录选出的锦囊真的在实战兑现() {
        let data = GameData::load().expect("测试要能读到 config 目录");
        // Lv4：牌槽 2/1/1，法术局面下防守权重 4 → 三锦囊里只挑「借势」。
        // 等级必须是表里**有的一行**——v2 之后等级由经验攒出来，
        // 表外的级数不折算、不插值（`level_row` 找不到就返回 `None`）。
        let plan = ai::plan(
            &data.config.enemy_ai.levels(),
            &data.config.enemy_ai.tactics(),
            &catalog(&data.config),
            4,
            AiSituation::MagicHeavy,
        )
        .expect("等级表里应有 Lv4 一行");
        // 法术多 → 防守权重 4，三锦囊里只有「借势」是防守型。
        assert_eq!(plan.tricks, ["party_buff"]);
        let mut u = test_unit("禁军教头");
        let display = apply(&plan, &data, std::slice::from_mut(&mut u));
        assert_eq!(u.ai.tricks, ["借势"], "选中的锦囊必须真挂到敌方单位上");
        assert!(display.iter().any(|n| n == "借势"));
    }

    #[test]
    fn 装备白值与触发器都真的落到敌方单位上() {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let gear = data
            .config
            .equipment
            .gear
            .iter()
            .find(|g| !g.triggers().is_empty())
            .expect("至少一件带触发的装备");
        let mut u = test_unit("禁军教头");
        let before = u.stats.atk;
        let plan = ai::AiPlan {
            level: 2,
            power_pct: 0,
            gear: vec![gear.id.clone()],
            talents: Vec::new(),
            tricks: Vec::new(),
            situation: AiSituation::Even,
        };
        apply(&plan, &data, std::slice::from_mut(&mut u));
        assert_eq!(u.ai.triggers.len(), gear.triggers().len());
        assert_eq!(u.ai.gear.as_slice(), std::slice::from_ref(&gear.name));
        assert!(
            u.stats.atk > before || u.stats.max_hp > 0.0,
            "兑现后的属性必须可读"
        );
    }

    #[test]
    fn 天赋与锦囊都真的改到敌方单位() {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let mut u = test_unit("禁军教头");
        let before = u.stats.atk;
        let plan = ai::AiPlan {
            level: 4,
            power_pct: 25,
            gear: Vec::new(),
            talents: vec!["silver_forge".to_string()],
            tricks: vec!["party_buff".to_string(), "tag_slot".to_string()],
            situation: AiSituation::FrontHeavy,
        };
        apply(&plan, &data, std::slice::from_mut(&mut u));
        // 等级预算 ×1.25、淬火 ×1.10、借势 ×1.10：三者都要兑现。
        let expected = before * 1.25 * 1.10 * 1.10;
        assert!(
            (u.stats.atk - expected).abs() < 1e-3,
            "面板乘区叠错：实际 {}，期望 {}",
            u.stats.atk,
            expected
        );
        assert_eq!(u.ai.talents, ["淬火"]);
        assert_eq!(u.tags.len(), 1, "通感给首领补的词条要真进战斗");
        assert_eq!(u.ai.tricks.len(), 2);
    }

    #[test]
    fn 传法同时抬等级与属性而不是只改卡面() {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let mut u = test_unit("县衙弓手");
        let before = u.stats.atk;
        let trick = data
            .config
            .shop
            .effects
            .iter()
            .find(|e| e.id == "grade_up")
            .unwrap();
        let plan = ai::AiPlan {
            level: 4,
            power_pct: 0,
            gear: Vec::new(),
            talents: Vec::new(),
            tricks: vec![trick.id.clone()],
            situation: AiSituation::Even,
        };
        apply(&plan, &data, std::slice::from_mut(&mut u));
        assert_eq!(
            u.level,
            1 + data.config.enemy_ai.tricks.grade_levels,
            "等级要真的涨"
        );
        assert!(u.stats.atk > before, "等级涨了属性也要跟着涨");
    }
}
