//! tests —— HUD 文本与缓存的测试。

use super::*;
/// `ALL` 必须覆盖全部变体，且顺序与 `index()` 一致。
///
/// 这条钉的是一个真实崩过的位置：`probe_ui` 的 `Local` 数组长度写的是 6，
/// 而 `HudSlot` 有 8 个变体——`Battle` / `Enemy` 一进来就
/// `index out of bounds`。长度现在从 `COUNT` 推出来，这段断言负责保证
/// `COUNT` 本身没有跟着变体数脱节。
#[test]
fn 槽位表覆盖全部变体且下标连续() {
    assert_eq!(
        HudSlot::ALL.len(),
        HudSlot::COUNT,
        "COUNT 与 ALL 长度不一致"
    );
    for (i, slot) in HudSlot::ALL.iter().enumerate() {
        assert_eq!(slot.index(), i, "{slot:?} 的 index 与 ALL 的顺序不一致");
    }
    // 八个槽位都要有独立的缓存格：`HudCache` 与 `probe_ui` 都按 COUNT 定长。
    let mut seen = [false; HudSlot::COUNT];
    for slot in HudSlot::ALL {
        assert!(!seen[slot.index()], "{slot:?} 的下标重复");
        seen[slot.index()] = true;
    }
}
