//! intent —— 手势层与规则层之间的三份请求。
//!
//! # 为什么是一组消息，而不是一次函数调用
//!
//! 手势发生在 observer 里（点击 / 拖拽），observer 的参数表就是系统参数表。
//! 若在 observer 里直接结算，三个入口（单击、拖拽结束、自动局）各自都要
//! 写一份"改手牌 + 改装备池 + 改石料 + 改局进度"的依赖清单，而每一次都可能
//! 少抄一个——`docs/18` 记的正是这类漏抄。
//!
//! 转发成消息之后：
//!
//! ```text
//! 手势（observer）              规则（Update 系统）
//! ─────────────                ─────────────────
//! 认出是哪一种牌 → 发请求  ──▶  每种请求一个消费者，各自只拿它要的资源
//! ```
//!
//! # 为什么按「牌种」分三条，而不是一条 `SpecialPlay`
//!
//! 一条消息 + 一个 `match card` 的消费者，就是 `docs/38 §2.3` 说的
//! "消费者认识具体类型"：加一种牌要回到那个 match 里补 arm。
//! 拆开之后，锦囊的消费者不认识装备，装备的消费者不认识效果——
//! **加一种牌 = 加一条消息 + 一个消费者**，已有的消费者一行都不动。
//!
//! 装备牌为什么不与另外两种共用：它有落点。锦囊与效果牌拖到哪儿都一样，
//! 装备牌拖到谁身上就是谁的；共用一条消息就得塞一个"看情况的字段"，
//! 而"松手就结算"那条规则会随之变成"看情况结算"。

use super::*;

/// 开一张锦囊：开出什么由**打开这一刻**的棋手等级决定。
#[derive(Message)]
pub(crate) struct OpenTrick {
    /// 手牌槽位。
    pub slot: usize,
}

/// 用一张效果牌：立即生效，牌随即离手。
#[derive(Message)]
pub(crate) struct UseEffect {
    /// 手牌槽位。
    pub slot: usize,
}

/// 把装备牌穿给某尊。
///
/// `god_id = None` 是**自动路径**：由 `auto_use_special` 发出，让结算自己挑
/// 一尊穿得最少的。玩家手动拖拽永远给 `Some`——拖到谁就是谁。
#[derive(Message)]
pub(crate) struct EquipRequest {
    /// 手牌槽位。
    pub slot: usize,
    /// 穿给谁。`None` = 自动挑一尊。
    pub god_id: Option<u32>,
}

/// 手势层能发出的全部请求。
///
/// # 为什么收成一包
///
/// 三条 consumer 各要一条消息，而**发出**的那一侧（点击、拖拽结束、自动局）
/// 三条消息全都要。写成四个 `MessageWriter` 参数，`end_drag` 的参数表会到 9 个，
/// 而"这一下能发出什么"本来就是一个概念——它与 [`CardWallet`] 是同一类东西：
/// 一组同生共死的权限，不是把多个职责藏进一个名字。
#[derive(SystemParam)]
pub(crate) struct Intents<'w> {
    /// 布阵：拖到格子 / 双击自动挑位。
    pub(crate) play: MessageWriter<'w, PlayRequest>,
    /// 开锦囊。
    pub(crate) open: MessageWriter<'w, OpenTrick>,
    /// 用效果牌。
    pub(crate) use_: MessageWriter<'w, UseEffect>,
    /// 穿装备。
    pub(crate) equip: MessageWriter<'w, EquipRequest>,
}

impl Intents<'_> {
    /// 没有落点的那两种牌：拨一下就结算。
    ///
    /// 返回 `true` 表示"已经处理掉了"。`Deploy` 与 `Equip` 返回 `false`——
    /// 它们要落点，落点由调用方按当时的输入形状（双击 / 拖到哪一格）决定，
    /// 不是这里能替它回答的。
    ///
    /// # 这是整个卡牌域**唯一**按牌种分派的地方
    ///
    /// 点击、拖拽结束、自动局三条入口共用它。加一种"拨一下就生效"的牌，
    /// 只需要在 `PlayKind` 加一个变体并在这里加一条 arm；三条入口
    /// 与三个消费者都不用改。
    pub(crate) fn poke(&mut self, kind: PlayKind, slot: usize) -> bool {
        match kind {
            PlayKind::Open => {
                self.open.write(OpenTrick { slot });
                true
            }
            PlayKind::Use => {
                self.use_.write(UseEffect { slot });
                true
            }
            PlayKind::Deploy | PlayKind::Equip => false,
        }
    }
}
