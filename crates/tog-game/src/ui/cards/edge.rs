//! edge —— 卡面描边：选中 > 已上阵 > 阵营色。

use crate::cards::*;

/// 把选中态与「已上阵」高光写到描边上——**原地改，不重建**。
///
/// # 为什么这两件事合成一个系统
///
/// 它们写的是**同一对组件**（`BorderColor` + `Node.border`），而且优先级交叉：
/// 选中 > 已上阵 > 阵营色。分成两个系统就变成两个写者，谁后跑谁说了算——
/// 而"后跑"取决于注册顺序，那种顺序没有任何一处声明。
///
/// # 为什么「已上阵」以前是重建触发的
///
/// 旧实现把它烤进卡面（`build_hero_face` 的 `deployed` 参数），于是"阵容变了"
/// 只能靠"内容指纹里塞一份阵容名单"来触发整排重建。那条路有两个代价：
/// 每帧拼两个 `String`，以及**重建换掉实体**——货架卡的双击与拖拽全部失效
/// （手牌早就没有这个问题，因为它先改成了增量）。
///
/// 现在它只是边框的一个取值，每帧算一遍：卡最多 11 张、阵容最多 8 尊，
/// 一次名字比较，比拼字符串便宜，也不会碰实体树。
///
/// # 只在相关数据变过时跑
///
/// `Deploy` 里还有 `hover`（鼠标划格子也会改它），所以"值不同才写"这条守卫
/// 必须保留：无脑写 `Node.border` 会把整棵 UI 树每帧标脏。
#[allow(clippy::type_complexity)]
// 六元组不是"懒得抽类型"：槽位 + 底色 + 是否在货架 + 卡面 + 两个要写的组件。
// 抽成别名只是把同样的六项挪到别处，反而让"这里在按组件组合筛选"变得不明显
// （与 `cards::sync_hand_entities` 同一条理由）。
pub(crate) fn sync_card_edges(
    deploy: Res<Deploy>,
    roster: Res<Roster>,
    mut cards: Query<(
        &SlotIndex,
        &CardBorder,
        Has<InShop>,
        Option<&HeroFace>,
        &mut BorderColor,
        &mut Node,
    )>,
) {
    if !deploy.is_changed() && !roster.is_changed() {
        return;
    }
    for (slot, base, in_shop, hero, mut border, mut node) in &mut cards {
        let selected = deploy.selected == Some(slot.0);
        // 「已上阵」只对货架有意义：手牌里的同名卡不算"买它就能合"。
        let deployed = in_shop && hero.is_some_and(|h| offer_is_deployed(&h.0, &roster));
        let (want, width) = edge_style(selected, deployed, base.0);
        // `BorderColor` 是四边分开存的（四边同色时 `left` 就是代表色）。
        // 比较 `left` 而不是整块相等，是为了让"值没变就不写"这条守卫成立。
        if border.left != want {
            *border = BorderColor::all(want);
        }
        let next = UiRect::all(Val::Px(width));
        if node.border != next {
            node.border = next;
        }
    }
}

/// 描边的取值规则：**选中 > 已上阵 > 阵营色**。
///
/// 抽成纯函数只为了能单测这条优先级：它是"操作态压过提示态"的全部实现，
/// 而写错它的症状很难归因——玩家看到的只是"我点过的那张卡没有金边"，
/// 或者"拖到一半金边没了"。
#[must_use]
pub(crate) fn edge_style(selected: bool, deployed: bool, base: Color) -> (Color, f32) {
    if selected {
        (INK_HOT, 2.0)
    } else if deployed {
        (DEPLOYED_EDGE, DEPLOYED_EDGE_W)
    } else {
        (base, 1.0)
    }
}
