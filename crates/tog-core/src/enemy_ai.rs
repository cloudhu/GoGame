//! 敌方棋手 AI：**读局面、选牌、定强度**的纯规则。
//!
//! # 为什么它必须在规则层
//!
//! 敌方棋手不是一段"按波次乘个系数"的曲线。它会看玩家摆了什么阵，
//! 然后从**非英雄牌**（装备 / 天赋 / 锦囊）里挑应对方案。这件事一旦写进
//! Bevy 系统，就没有办法在无界面模拟里复现同一局的同一个对手——
//! 而"同样的输入为什么打出来不一样"是自走棋最难查的一类 bug。
//!
//! # 三条约束
//!
//! 1. **零随机**：同局面、同配置必得同一套牌；同分时按 id 字典序裁决。
//! 2. **三型选牌**：进攻 / 防守 / 节奏。权重从配置读，本文件不含数值。
//! 3. **等级由经验决定，不由波次决定**（2026-12-08 改）。
//!    在此之前这里有一张 `min_wave → level` 的曲线，它和玩家那张经验表
//!    是**两套时钟**：玩家买经验的时候，对面永远照表走。现在敌方棋手
//!    和玩家共用 `pilot.ron` 的曲线与发放规则，本文件只回答
//!    "这一级值多少强度、能拿几张牌"。
//!
//! # 它不做什么
//!
//! 它不碰玩家英雄牌、不生成属性、不读 RON、不记账经验。
//! 经验怎么攒是 `tog-game::enemy_pilot` 的事；把配置的 id 变成实际属性是
//! `tog-game::enemy_ai` 的事。这里只回答"拿哪几张牌、按什么强度"。

/// 一张 AI 可用牌的性质。与具体的属性数值无关——那是配置的事。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiRole {
    /// 进攻：加输出、破前排。
    Offense,
    /// 防守：加承伤、抗法术。
    Defense,
    /// 节奏：加级、加词条、抢先手。
    Tempo,
}

impl AiRole {
    /// 全部三型，顺序固定（界面与校验都按它遍历）。
    pub const ALL: [Self; 3] = [Self::Offense, Self::Defense, Self::Tempo];

    /// 中文名（战报里写"敌方棋手按 XX 型应对"）。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Offense => "进攻",
            Self::Defense => "防守",
            Self::Tempo => "节奏",
        }
    }
}

/// 玩家阵容的画像。AI 只认这五种，多一种就要多写一条应对。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AiSituation {
    /// 看不出倾向。
    #[default]
    Even,
    /// 玩家前排堆得厚。
    FrontHeavy,
    /// 玩家后排堆得厚。
    BackHeavy,
    /// 玩家法术伤害过半。
    MagicHeavy,
    /// 玩家铺得开（不同英雄多）。
    Spread,
}

impl AiSituation {
    /// 全部画像。
    pub const ALL: [Self; 5] = [
        Self::Even,
        Self::FrontHeavy,
        Self::BackHeavy,
        Self::MagicHeavy,
        Self::Spread,
    ];
}

/// 一张 AI 牌。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiCard {
    /// 配置里的 id（装备 / 天赋 / 效果牌共用命名空间外各自唯一）。
    pub id: String,
    /// 这一张属于哪一型。
    pub role: AiRole,
    /// 牌类。只用于分组与展示，不参与评分。
    pub kind: AiCardKind,
}

/// AI 用的三类牌。**英雄牌不在其中**，这是硬边界。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiCardKind {
    Gear,
    Talent,
    Trick,
}

/// 某一型在某种局面下的权重。数字全部来自配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiWeights {
    pub offense: i16,
    pub defense: i16,
    pub tempo: i16,
}

impl AiWeights {
    /// 取某一型的权重。穷举而不是按数组下标：加一型时编译期就会报错。
    #[must_use]
    pub fn of(self, role: AiRole) -> i16 {
        match role {
            AiRole::Offense => self.offense,
            AiRole::Defense => self.defense,
            AiRole::Tempo => self.tempo,
        }
    }
}

/// 一条"局面 → 三型权重"的规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiTactic {
    pub situation: AiSituation,
    pub weights: AiWeights,
}

/// 敌方棋手的一级。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiLevel {
    /// 1..=6。
    pub level: u8,
    /// 这一级相对本波基准 PV 的加成百分点。
    pub power_pct: i16,
    pub gear_slots: usize,
    pub talent_slots: usize,
    pub trick_slots: usize,
}

/// 敌方棋手这一波的完整决策。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiPlan {
    pub level: u8,
    pub power_pct: i16,
    /// 按分数从高到低，同分按 id 字典序。
    pub gear: Vec<String>,
    pub talents: Vec<String>,
    pub tricks: Vec<String>,
    /// 对着哪种局面做的选择（战报里要写，否则玩家读不出 AI 的策略）。
    pub situation: AiSituation,
}

/// 按等级取那一级的强度与牌数。
///
/// # 为什么这里不再有"第几波到几级"
///
/// 敌方棋手的等级由它自己的经验决定（`tog-game::enemy_pilot`），和玩家
/// 走的是同一条曲线、同一套发放规则。把"什么时候到几级"也留在这里，
/// 就等于同一件事有两个答案：一个是它真的攒了多少经验，一个是波次表——
/// 而两者一旦不一致，界面上写着 Lv4、实际强度按 Lv2 发牌，且没有任何东西会报。
///
/// 找不到对应等级时返回 `None`：宁可这一波不出牌，也不要拿一个没有
/// 属性预算的等级去装配敌人。
#[must_use]
pub fn level_row(levels: &[AiLevel], level: u8) -> Option<AiLevel> {
    levels.iter().copied().find(|l| l.level == level)
}

/// 把玩家阵容压成一种画像。
///
/// `front` / `back` 按相对行分（0 是贴河的第一排），`magic_share` 是法术原型占比，
/// `distinct` 是不同英雄数。判据顺序即优先级：法术高压过站位，
/// 因为"对面全是法师"比"对面前排多"更需要立刻换抗法装。
#[must_use]
pub fn read_situation(front: usize, back: usize, magic_share: f32, distinct: usize) -> AiSituation {
    if magic_share >= 0.5 {
        return AiSituation::MagicHeavy;
    }
    if distinct >= 4 {
        return AiSituation::Spread;
    }
    if front >= 2 && front >= back * 2 {
        return AiSituation::FrontHeavy;
    }
    if back >= 2 && back >= front * 2 {
        return AiSituation::BackHeavy;
    }
    AiSituation::Even
}

/// 取某种局面下的三型权重。没配 rule 时三型等权（不偏不倚，而不是空手）。
#[must_use]
pub fn weights_for(tactics: &[AiTactic], situation: AiSituation) -> AiWeights {
    tactics.iter().find(|t| t.situation == situation).map_or(
        AiWeights {
            offense: 1,
            defense: 1,
            tempo: 1,
        },
        |t| t.weights,
    )
}

/// 从某一类牌里挑 `slots` 张。
///
/// 评分 = 权重，**同分按 id 升序**。第二把尺子不是排版偏好：没有它的话，
/// 同分牌的先后取决于配置文件的书写顺序，改一次配置顺序就换一套阵容，
/// 而玩家看到的是"什么都没改，对面突然不一样了"。
#[must_use]
pub fn choose(
    cards: &[AiCard],
    kind: AiCardKind,
    weights: AiWeights,
    slots: usize,
) -> Vec<&AiCard> {
    let mut pool: Vec<&AiCard> = cards.iter().filter(|c| c.kind == kind).collect();
    pool.sort_by(|a, b| {
        weights
            .of(b.role)
            .cmp(&weights.of(a.role))
            .then_with(|| a.id.cmp(&b.id))
    });
    pool.into_iter().take(slots).collect()
}

/// 一次完整的决策。返回 `None` 表示配置里没有这一级。
///
/// `level` 来自敌方棋手的经验进度，不是波次——见 [`level_row`] 的说明。
#[must_use]
pub fn plan(
    levels: &[AiLevel],
    tactics: &[AiTactic],
    cards: &[AiCard],
    level: u8,
    situation: AiSituation,
) -> Option<AiPlan> {
    let lv = level_row(levels, level)?;
    let w = weights_for(tactics, situation);
    let pick = |kind, slots| {
        choose(cards, kind, w, slots)
            .into_iter()
            .map(|c| c.id.clone())
            .collect::<Vec<_>>()
    };
    Some(AiPlan {
        level: lv.level,
        power_pct: lv.power_pct,
        gear: pick(AiCardKind::Gear, lv.gear_slots),
        talents: pick(AiCardKind::Talent, lv.talent_slots),
        tricks: pick(AiCardKind::Trick, lv.trick_slots),
        situation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(level: u8, slots: usize) -> AiLevel {
        AiLevel {
            level,
            power_pct: i16::from(level) * 10,
            gear_slots: slots,
            talent_slots: slots,
            trick_slots: slots,
        }
    }

    fn levels() -> Vec<AiLevel> {
        vec![
            level(1, 0),
            level(2, 1),
            level(3, 1),
            level(4, 2),
            level(5, 2),
            level(6, 3),
        ]
    }

    fn card(id: &str, role: AiRole, kind: AiCardKind) -> AiCard {
        AiCard {
            id: id.to_string(),
            role,
            kind,
        }
    }

    /// 等级由经验决定之后，这里只剩"按等级查表"。
    ///
    /// 波次不再是输入：敌方棋手在第几波到几级，由它自己攒了多少经验算，
    /// 与玩家同一条曲线（`tog-game::enemy_pilot`）。
    #[test]
    fn 按等级查表不掺波次() {
        let ls = levels();
        assert_eq!(level_row(&ls, 1).unwrap().level, 1);
        assert_eq!(level_row(&ls, 6).unwrap().level, 6);
        assert_eq!(level_row(&ls, 6).unwrap().gear_slots, 3, "Lv6 三张装备牌");
        assert!(
            level_row(&ls, 7).is_none(),
            "配置里没有的等级要返回 None，而不是退回最近的一级"
        );
    }

    #[test]
    fn 画像判据有固定优先级() {
        assert_eq!(
            read_situation(6, 0, 0.6, 6),
            AiSituation::MagicHeavy,
            "法术过半压过人数与散布"
        );
        assert_eq!(read_situation(6, 0, 0.0, 6), AiSituation::Spread);
        assert_eq!(read_situation(6, 1, 0.0, 2), AiSituation::FrontHeavy);
        assert_eq!(read_situation(1, 6, 0.0, 2), AiSituation::BackHeavy);
        assert_eq!(read_situation(2, 2, 0.0, 2), AiSituation::Even);
    }

    #[test]
    fn 选牌按权重且同分按id不随配置顺序漂移() {
        let cards = [
            card("b_silver_ward", AiRole::Defense, AiCardKind::Talent),
            card("a_silver_forge", AiRole::Offense, AiCardKind::Talent),
            card("c_armor", AiRole::Defense, AiCardKind::Gear),
        ];
        let defensive = AiWeights {
            offense: 1,
            defense: 3,
            tempo: 2,
        };
        let picked = choose(&cards, AiCardKind::Talent, defensive, 2);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].id, "b_silver_ward", "防守权重应压过进攻");
        assert_eq!(picked[1].id, "a_silver_forge", "不足时仍按分数填满槽位");
        assert!(
            !picked.iter().any(|c| c.kind == AiCardKind::Gear),
            "选装备时不能混进天赋"
        );
    }

    #[test]
    fn 同分牌的先后与配置顺序无关() {
        let a = card("aa", AiRole::Offense, AiCardKind::Talent);
        let b = card("bb", AiRole::Defense, AiCardKind::Talent);
        let flat = AiWeights {
            offense: 1,
            defense: 1,
            tempo: 1,
        };
        let first = [a.clone(), b.clone()];
        let second = [b, a];
        let left = choose(&first, AiCardKind::Talent, flat, 1);
        let right = choose(&second, AiCardKind::Talent, flat, 1);
        assert_eq!(left[0].id, "aa");
        assert_eq!(right[0].id, "aa", "换书写顺序不该换决策");
    }

    #[test]
    fn 决策只从三类非英雄牌里取() {
        let tactics = [AiTactic {
            situation: AiSituation::Even,
            weights: AiWeights {
                offense: 3,
                defense: 1,
                tempo: 2,
            },
        }];
        // 目录由游戏层从装备 / 天赋 / 效果三份配置生成，英雄牌根本没有入口。
        let cards = [
            card("armor_frost", AiRole::Defense, AiCardKind::Gear),
            card("blade_pojun", AiRole::Offense, AiCardKind::Gear),
            card("silver_ward", AiRole::Defense, AiCardKind::Talent),
            card("party_buff", AiRole::Tempo, AiCardKind::Trick),
        ];
        let p = plan(&levels(), &tactics, &cards, 4, AiSituation::Even).unwrap();
        assert_eq!(p.level, 4);
        assert_eq!(p.gear.len(), 2, "Lv4 两个装备槽");
        assert_eq!(p.gear, ["blade_pojun", "armor_frost"], "进攻权重优先");
        assert_eq!(p.talents, ["silver_ward"]);
        assert_eq!(p.tricks, ["party_buff"]);
    }
}
