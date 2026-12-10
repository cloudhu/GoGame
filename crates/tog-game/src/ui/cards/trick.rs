//! trick —— 锦囊牌的消费者：开一张，得一张效果牌。
//!
//! # 它不认识别的牌
//!
//! 这里没有 `match card`，也没有 `match kind`。锦囊的请求只有
//! [`OpenTrick`] 一种来源，而发请求的前提是那张牌带着 `TrickFace`
//! （`PlayKind::Open`）。装备与效果牌各有自己的消费者。
//!
//! # 它与效果牌分成两条系统的理由
//!
//! 它只读配置、棋手等级、随机源三项，写手牌一处。而效果牌要动
//! 单局进度、铸造台、体力、装备池、棋手经验五份账本。合成一条
//! 就是让"开一张锦囊"也要对那五份账本取写权限——它本来一件都不改，
//! 却要为此与所有读写它们的系统串行。

use super::*;

/// 效果牌档位 → 玩家等级（1–2 阶 / 3–4 阶 / 5–6 阶，见 `EffectCardCfg::rank_range`）。
///
/// 单独一个函数而不是在开奖处内联：档位边界一变，这里与配置的
/// `bracket` 语义必须同时改，写在一起才有机会被下一个人看见。
fn bracket(level: u8) -> u8 {
    if level <= 2 {
        1
    } else if level <= 4 {
        2
    } else {
        3
    }
}

/// 结算锦囊：同格换成一张效果牌。
///
/// # 为什么档位取"打开这一刻"的等级
///
/// 攒到 Lv5 才开的锦囊不该退化成一张 Lv1 的牌——"攒着不开"本来就是
/// 策略，不该被惩罚。
///
/// # 为什么是同格替换，而不是"开完腾出一格"
///
/// 换成腾空的话，玩家会看到手牌栏抖一下，而他要的东西没有出现在原处。
///
/// # 为什么只写 `Hand` 不管实体
///
/// 卡面实体的死活归 `sync_hand_entities`（`SimSet::Project`，同帧、
/// 排在本系统之后）。它看到这一格的内容变了就换掉那张卡面。
pub(crate) fn resolve_open_trick(
    mut requests: MessageReader<OpenTrick>,
    state: Res<State<AppState>>,
    data: Res<GameData>,
    pilot: Res<Pilot>,
    mut hand: ResMut<Hand>,
    mut rng: ResMut<Rng>,
    mut toast: ResMut<Toast>,
) {
    // 不在整备阶段就把队列读空：留着的话，下一轮整备会突然开一张牌，
    // 玩家看到的是"我什么都没点，怎么多了件装备"。
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }

    for req in requests.read() {
        // 只认锦囊：槽位可能已经被别处换掉了。
        if !matches!(
            hand.slots.get(req.slot).and_then(Option::as_ref),
            Some(HandCard::Trick)
        ) {
            continue;
        }
        let picks: Vec<_> = data
            .config
            .shop
            .live_effects_of(bracket(pilot.level()))
            .collect();
        let Some(cfg) = (if picks.is_empty() {
            None
        } else {
            picks.get(rng.below(picks.len())).copied()
        }) else {
            // `check_shop` 保证每档至少一张，走到这里说明校验被绕过了。
            // 锦囊留在原处：烧掉它等于"这张牌神秘消失"。
            toast.warn("这一档没有可用的效果牌（check_shop 本应拦住）");
            continue;
        };
        let Some(kind) = cfg.effect else {
            toast.warn("这张效果牌还没有落点");
            continue;
        };
        toast.show(format!("锦囊开出一张：{}（{}）", cfg.name, cfg.desc));
        hand.slots[req.slot] = Some(HandCard::Effect(EffectCard {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            desc: cfg.desc.clone(),
            kind,
        }));
    }
}
