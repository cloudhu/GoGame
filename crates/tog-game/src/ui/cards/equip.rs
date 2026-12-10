//! equip —— 装备牌的消费者：把一张装备牌穿到某尊身上。
//!
//! # 它不认识别的牌
//!
//! 这里没有 `match card`。装备牌的请求只有 [`EquipRequest`] 这一种来源，
//! 而发请求的前提是那张牌带着 `GearFace`（`PlayKind::Equip`）。
//! 锦囊与效果牌各有自己的消费者（[`super::trick`] / [`super::effect`]）——
//! 加一种新牌不会碰到这个文件（`docs/38 §2.3`）。
//!
//! # 它只管账本，不管实体
//!
//! 消耗手牌 = `hand.slots[slot] = None` 一句。**卡面实体的死活交给
//! `sync_hand_entities`**：那条系统是"实体存在与否"的唯一写者，
//! 它看到这一格空了就把实体删掉（同一帧，`SimSet::Project` 排在
//! 这条系统之后）。
//!
//! 以前这里还配一句 `drop_hand_entity`（自己开查询删实体），结果是
//! 两条路径都能删同一张牌——`OfferBg` 那个"同一实体 despawn 两次"
//! 的缺陷（`docs/38 §7.4`）就是这一类的下场。

use super::*;

/// 结算装备牌：**先判能不能穿，再落账**，失败不消耗手牌。
///
/// # 为什么不能先扣牌
///
/// `grant` 会把一份装备记进库存。若先 grant 再 `equip` 失败（该神三槽满了 /
/// 同名到上限 / 这件没货），那张牌就得回滚——回滚路径一旦漏掉，
/// 玩家看到的是"牌没了，装备也没穿上"。把判据放在前面，就没有回滚这回事；
/// 仍保留一次 `revoke` 兜底，因为 `equip` 还可能在 grant 之后失败。
pub(crate) fn resolve_equip_requests(
    mut requests: MessageReader<EquipRequest>,
    state: Res<State<AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    mut hand: ResMut<Hand>,
    mut gear: ResMut<GearPool>,
    mut toast: ResMut<Toast>,
) {
    // 与锦囊/效果牌同一条：不在整备阶段就把队列读空。
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }
    let slots = &data.config.equipment.slots;
    let tiers = &data.config.equipment.tiers;

    for req in requests.read() {
        let Some(HandCard::Gear(card)) = hand.slots.get(req.slot).and_then(Option::as_ref) else {
            continue;
        };
        let (idx, tier, name) = (card.idx, card.tier, card.name.clone());
        // 自动路径：挑穿得最少的一尊（同数按阵容顺序）。
        let god_id = req.god_id.or_else(|| {
            roster
                .gods()
                .iter()
                .min_by_key(|g| gear.worn_on(g.id).len())
                .map(|g| g.id)
        });
        let Some(god_id) = god_id else {
            toast.warn("阵中还没有英雄，装备无处可穿");
            continue;
        };
        let god_name = roster
            .gods()
            .iter()
            .find(|g| g.id == god_id)
            .map_or_else(|| "英雄".to_string(), |g| g.name.clone());
        // 手里这一份还没入库？可叠的件在 `copies < stack_limit` 时仍然算"新的一份"。
        let need_grant = gear.entries().get(idx).is_some_and(|e| e.can_grant());
        if need_grant && !gear.grant(idx, tier, tiers) {
            toast.warn(format!("{name} 已经到叠加上限，穿不上更多"));
            continue;
        }
        match gear.equip(idx, god_id, &roster, slots) {
            Ok(fit) => {
                // 穿上了才消耗手牌。顺序反过来的话，equip 失败时牌已经没了。
                hand.slots[req.slot] = None;
                // 打一行日志：装备牌这条路**必须能被日志回答**。
                // 自动局里没人按 G，若"装备牌到底上没上身"只写在 toast 里，
                // 跑完一局也判不出来——`docs/18 §6.26` 记的就是这个坑。
                println!(
                    "▶ 装备：{god_name} 穿上 {name}（{}/{} 槽 · {}）",
                    gear.worn_on(god_id).len(),
                    slots.per_god,
                    match fit {
                        crate::gear::Fit::Native => "适配",
                        crate::gear::Fit::OffProto => "跨原型，收益打折",
                    }
                );
                match fit {
                    crate::gear::Fit::Native => {
                        toast.show(format!("{god_name} 穿上 {name}（适配）"));
                    }
                    crate::gear::Fit::OffProto => {
                        let want = gear.entries()[idx].cfg.target_proto.name();
                        toast.show(format!("{god_name} 穿上 {name}（本是{want}件，收益打折）"));
                    }
                }
            }
            Err(err) => {
                // 这一份是刚 grant 的就撤回去：别留下一件"到手却没人穿"的孤儿。
                if need_grant {
                    gear.revoke(idx, tiers);
                }
                println!("▶ 装备：{name} 没穿上 —— {}", err.message());
                toast.warn(err.message());
            }
        }
    }
}
