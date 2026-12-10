//! debug —— `TOG_UI=probe` 时的版面量具。
//!
//! 打出每个文字节点的位置与尺寸，用来回答"这块面板到底压没压住棋盘"。
//! 它不参与游戏，只在环境变量打开时跑一次。

use super::*;
/// 布局探针：`TOG_UI_DEBUG` 存在时，把每个文字块的"盒子高 vs 文字实际高"打出来。
///
/// 存在理由很具体：`Node` 的自动高度与文字的排版高度对不上时，字会**溢出面板**
/// （上方溢一点、下方也溢一点，看起来像"文字画在面板外面"）。
/// 这类偏差靠截图只能估，靠数字才能定方案——所以让它能被量。
pub(crate) fn probe_ui(
    q: Query<(&HudSlot, &ComputedNode, &TextLayoutInfo)>,
    mut last: Local<[Option<(f32, f32)>; HudSlot::COUNT]>,
) {
    if !crate::flags::get().ui_debug {
        return;
    }
    for (slot, node, layout) in &q {
        let now = (node.size().y, layout.size.y);
        let i = slot.index();
        if last[i] == Some(now) {
            continue;
        }
        last[i] = Some(now);
        println!(
            "▶ UI {:?}: 盒子高 {:.1} / 文字高 {:.1}（{} 行）",
            slot,
            now.0,
            now.1,
            layout.glyphs.len()
        );
    }
}
