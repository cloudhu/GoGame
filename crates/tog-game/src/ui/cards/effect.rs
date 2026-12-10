//! effect —— 效果牌的消费者：把一张效果牌的载荷落进账本。
//!
//! # 它认识"效果"，不认识"牌"
//!
//! 这里没有 `match card`。进来的一定是效果牌（`PlayKind::Use`）。
//! 剩下的一次分派是 `match EffectKind`——那是**配置里的数据**，
//! 不是实体的种类；`docs/38 §2.3` 说的"消费者不该认识具体牌种"
//! 指的不是它。
//!
//! 每一种效果各有一个文件（`effects/`），每个文件只做一件事：
//! 把一种载荷落到一处账本上。加一种效果 = 加一个文件 + 一条 arm，
//! 已有七种一行都不用改。
//!
//! # 为什么它要一个参数包
//!
//! 一张效果牌能动到七处账本（香火 / 石料 / 体力 / 手牌格 / 装备池 /
//! 棋手经验 / 手牌），还要读配置、牌池、阵容。十一个依赖写成十一个参数，
//! 读者看到的是"一长串"，而不是"开一张效果牌要动这些"。收成
//! [`EffectTable`] 之后，签名上那句话就成立了。
//!
//! `params.rs` 里那条警告在这里同样成立：全是 `ResMut`，持有它的系统
//! 会整体独占这些资源。可以接受，因为**只有这一个消费者**——
//! 不存在"两个系统抢同一包"的并行损失。

use super::*;

/// 一张效果牌能到的地方。
///
/// 字段按"它是什么"排列：先是七处账本，再是只读的三份来源。
#[derive(SystemParam)]
pub(crate) struct EffectTable<'w> {
    /// 单局进度：香火、波次。
    pub(crate) session: ResMut<'w, Session>,
    /// 铸造台：淬炼石。
    pub(crate) forge: ResMut<'w, Forge>,
    /// 体力。
    pub(crate) stamina: ResMut<'w, Stamina>,
    /// 手牌栏：消耗这一张、加格子、塞新征募的英雄。
    pub(crate) hand: ResMut<'w, Hand>,
    /// 装备池：到手一件、顺手穿上。
    pub(crate) gear: ResMut<'w, GearPool>,
    /// 棋手：经验与阶位上限。
    pub(crate) pilot: ResMut<'w, Pilot>,
    /// 提示行。
    pub(crate) toast: ResMut<'w, Toast>,
    /// 整备阶段唯一的随机源（开装备 / 征募英雄要挑一个）。
    pub(crate) rng: ResMut<'w, Rng>,
    /// 配置：装备槽数与阶位表。
    pub(crate) data: Res<'w, GameData>,
    /// 牌池：征募时按它挑英雄。
    pub(crate) pool: Res<'w, CardPool>,
    /// 阵容：装备自动上身、经验升级要报容量。
    pub(crate) roster: Res<'w, Roster>,
}

/// 结算效果牌：**先清账再结算**。
///
/// # 为什么先清账
///
/// 顺序反过来（先结算再清账）的话，结算里任何一条 `continue` 都会留下
/// 一张"已经用过但还在手里"的牌。清账在前的代价是"效果落不下去时牌也没了"，
/// 而七种效果的落点都是**不可失败**的加法或一次入库——没有失败分支，
/// 也就没有"牌没了、效果也没到"这种状态。
///
/// # 为什么只写 `Hand` 不管实体
///
/// 同 [`super::trick`]：卡面实体的死活归 `sync_hand_entities`。
pub(crate) fn resolve_use_effect(
    mut requests: MessageReader<UseEffect>,
    state: Res<State<AppState>>,
    mut table: EffectTable,
) {
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }

    for req in requests.read() {
        // 只读不取：不是效果牌（槽位已被换掉）就什么都不做。
        let Some(HandCard::Effect(card)) = table.hand.slots.get(req.slot).and_then(Option::as_ref)
        else {
            continue;
        };
        let (name, id, kind) = (card.name.clone(), card.id.clone(), card.kind);
        table.hand.slots[req.slot] = None;

        let line = effects::apply(kind, &mut table);
        table.toast.show(format!("{name}：{line}"));
        // 自动局没人看 toast。锦囊 → 效果牌这条链是本项目的主要收益来源，
        // 日志里没有它，验收就只剩"我点过，好像出来了"。
        // 带上配置 id：名字可能重复，id 不会。
        println!("▶ 效果牌 {name}（id {id}）：{line}");
    }
}
