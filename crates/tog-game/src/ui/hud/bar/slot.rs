//! 顶栏有几格、每格的缓存位。
//!
//! 用一个枚举而不是六个标记组件：Bevy 要求同帧写入的多个 `Query<&mut Text>`
//! 在类型上互斥（否则没法证明不冲突），六个标记就要写六条 `Without<…>` 链。
//! 枚举 + 单查询没有这个问题，也和 `board` 的 `GodPart`、`cards` 的 `CardUi` 同构。

use super::*;

/// HUD 的六个文本格子。
///
/// 用一个枚举而不是六个 `#[derive(Component)]` 标记：Bevy 要求同帧写入的多个
/// `Query<&mut Text>` 在类型上互斥（否则没法证明不冲突），六个标记就要写六条
/// `Without<…>` 链。枚举 + 单查询没有这个问题，也和 `board.rs` 的 `GodPart`、
/// `cards.rs` 的 `CardUi` 同构。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HudSlot {
    /// 顶部主状态行。
    Status,
    /// 顶部操作提示行。
    Hint,
    /// 左侧卡片标题（神名，强调色）。
    Title,
    /// 左侧卡片正文。
    Card,
    /// 右侧全队一览。
    Roster,
    /// 左下战报。
    Log,
    /// 右下「开战」按钮上的文字。
    Battle,
    /// 开战按钮上方的一行敌情。
    Enemy,
}

impl HudSlot {
    /// 变体总数。
    ///
    /// 缓存数组与 `probe_ui` 的 `Local` 都按它定长。这两个长度以前是手写的
    /// （一个 8、一个 6），于是 `probe_ui` 在 `Battle` / `Enemy` 上越界崩了一次——
    /// **同一个枚举的长度写了两遍，就一定会有一遍是旧的**。
    pub(crate) const COUNT: usize = 8;

    /// 全部变体，顺序即 [`Self::index`] 的返回值。
    ///
    /// 只给测试用：生产路径不需要遍历槽位，而它存在的意义是让
    /// `槽位表覆盖全部变体且下标连续` 有一份**手写清单**可以去对。
    #[cfg(test)]
    pub(crate) const ALL: [Self; Self::COUNT] = [
        Self::Status,
        Self::Hint,
        Self::Title,
        Self::Card,
        Self::Roster,
        Self::Log,
        Self::Battle,
        Self::Enemy,
    ];

    /// 缓存下标。顺序与 [`HudCache`] 对齐。
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Status => 0,
            Self::Hint => 1,
            Self::Title => 2,
            Self::Card => 3,
            Self::Roster => 4,
            Self::Log => 5,
            Self::Battle => 6,
            Self::Enemy => 7,
        }
    }
}

/// 上一帧写进 UI 的文本。内容没变就不写——重写会触发整段文本重排。
#[derive(Resource, Default)]
pub(crate) struct HudCache(pub(crate) [String; HudSlot::COUNT]);
