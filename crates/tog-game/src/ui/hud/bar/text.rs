//! 一段数字怎么排成字。纯函数，没有 `Query`。
//!
//! 排版规则集中在这里，是因为它们必须**一致**：名字补空格、波次补零、
//! 战报折行，任一处的宽度口径不同，顶栏就会在这几行之间来回跳。

use super::*;

/// 按**显示宽度**补空格，而不是按字符数。
///
/// `format!("{:<7}")` 数的是 `char`，但界面上一个汉字占两列——
/// 于是"关胜"（2 字 4 列）会被补成 7 列、"呼延灼"（3 字 6 列）补一格，
/// 名单就成锯齿。这里按 2 列/汉字算，超出宽度则不截断（宁可挤，不要吃掉名字）。
pub(crate) fn pad_display(s: &str, width: usize) -> String {
    let used: usize = s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    if used >= width {
        return s.to_string();
    }
    let mut out = String::from(s);
    out.push_str(&" ".repeat(width - used));
    out
}

/// 选中神祇的详情卡。数字与档位名全部来自配置，这里只排版。
///
/// # 装备那一块搬走了（2026-12-08）
///
/// 这张卡原来有一行「装备 2 / 破军（战士件·适配）/ …」。现在装备槽是
/// 紧挨着这张卡右边的一块浮层（`inspect::GearDockRoot`）：那里能点、能拖、
/// 能双击卸下，而这里只能读。同一份信息写两遍，读的那份会让人以为
/// 它也能点。
///
/// 顺带把这张卡压矮了约 50px——它和战报在同一列里，卡片一高，
/// 战报就被顶到棋盘下缘。
pub(crate) fn god_card(g: &GodEntry, rules: &Rules) -> String {
    let next = rules
        .grades
        .tiers()
        .iter()
        .map(|t| t.level)
        .find(|&lv| lv > g.level);
    let to_next = next.map_or_else(
        || "已至上限".to_string(),
        |lv| format!("距下一质变还差 {} 级", lv - g.level),
    );
    format!(
        "等级    {}\n原型    {}\n质变    {}\n倍率    ×{:.2}\n词条槽  {}\n阵位    {} 排 {} 列\n\n{}",
        g.level,
        g.proto.name(),
        rules.grades.name(g.level),
        rules.level.mult(g.level),
        rules.grades.tag_slots(g.level),
        g.row + 1,
        g.col + 1,
        to_next
    )
}

/// 一条战报会折成几行。
///
/// 不接 Bevy 的文本布局来问"实际行数"——那要等排版结果回读，而这里每帧都在拼字符串。
/// 用一个显式的估算：面板宽 236 − 左右内边距 20 = **216px** 可用，
/// 字号 11.5px，于是每行约 `216 / (11.5 × 1.05) ≈ 18` 个"全角字宽"。
/// 中文按 1 个全角、ASCII 按 0.55 个（数字与冒号的实测宽度）。
/// 估偏一行无害（少显示一条），估少一行才是那个"半行字"。
pub(crate) fn visual_lines(s: &str) -> usize {
    /// 面板里一行能放下的全角字宽数。取整后偏保守。
    const PER_LINE: f32 = 18.0;
    let mut width = 0.0_f32;
    let mut lines = 1;
    for c in s.chars() {
        if c == '\n' {
            lines += 1;
            width = 0.0;
            continue;
        }
        let w = if c.is_ascii() { 0.55 } else { 1.0 };
        if width + w > PER_LINE {
            lines += 1;
            width = w;
        } else {
            width += w;
        }
    }
    lines
}

/// 战报最多占几行（含"还有 N 条"那句）。
///
/// 由几何推出来，不是试出来的：面板顶在 `top: 228`，720 高的窗口下
/// 留 40px 底部余量 → 452px 可用；行高 = 11.5 × 1.15 ≈ 13.2 → 34 行。
/// 取 22 是留足余量的结果：菜单缩放、系统字体回退都可能把行高抬到 1.4 倍。
pub(crate) const LOG_VISUAL_LINES: usize = 22;
