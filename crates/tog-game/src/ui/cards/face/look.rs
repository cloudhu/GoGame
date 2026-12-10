//! 配色、圆角、半透明底——卡面唯一知道颜色长什么样的地方。
//!
//! 牌桌是暗底，卡面是半透明亮块，稀有度靠一道边。这三个关系决定了所有色值：
//! `shade()` 负责"同一底色压暗一档"，于是缺省牌与买不起的牌不会用两个手调色。

use super::*;

/// 面板圆角。
pub(crate) const RADIUS: f32 = 6.0;

/// 商店面板底色：比普通面板更实。
///
/// 弹出层浮在棋盘正上方，0.78 的透明会让棋盘线穿过来，三张卡的边界就糊了。
/// 普通 HUD 面板贴在四角的暗背景上，可以透；弹出层必须压住底下。
pub(crate) const SHOP_PANEL: Color = Color::srgba(0.02, 0.03, 0.06, 0.96);

/// 卡面底色（可买）。
pub(crate) const CARD_BG: Color = Color::srgba(0.09, 0.11, 0.18, 0.94);

/// 买不起的卡：压暗而不是隐藏，玩家要看得见"差多少"。
pub(crate) const POOR_BG: Color = Color::srgba(0.06, 0.07, 0.10, 0.94);

/// 空槽（只有商店会有：买走的位留着，方便记"我买的是第几张"）。
pub(crate) const EMPTY_BG: Color = Color::srgba(0.14, 0.16, 0.22, 0.30);

/// 卡名用的近白色。比 `INK` 更亮，因为它压在花色底板上。
pub(crate) const CARD_NAME: Color = Color::srgb(0.97, 0.96, 0.93);

/// 警告色（"这一下没做成"）。比正红浅一档：它压在深色棋盘上，
/// 纯红在暗底上发闷，偏橙的珊瑚色才既醒目又不刺眼。
pub(crate) const WARN: Color = Color::srgb(1.00, 0.55, 0.44);

/// 觉醒色（白金）。
///
/// 比 `INK_HOT`（1.00, 0.82, 0.42）更亮、更接近白：金色的"更金"是量变，
/// 玩家在深色底上分不出两条黄色提示；**往白里推**才读得出"这一条不一样"。
pub(crate) const AWAKE_GOLD: Color = Color::srgb(1.00, 0.96, 0.74);

/// 商店里"这张牌的英雄已经上阵"的边缘高光。
///
/// 选青白而不是金：金色已经属于选中与觉醒，同一个颜色两种含义会让玩家
/// 分不清"我点过了"和"这张能合"。加粗到 2.6px 是因为卡在 132px 宽、
/// 三张并排时，1px 的亮边在 1280×720 下几乎看不见。
pub(crate) const DEPLOYED_EDGE: Color = Color::srgb(0.55, 0.94, 0.95);

pub(crate) const DEPLOYED_EDGE_W: f32 = 2.6;

// ── 卡面 ──────────────────────────────────────────────────────────────

/// 卡面的几何参数，全部由卡宽等比推出。
///
/// 手牌 112 宽、商店 132 宽：两处必须"看起来是同一张卡"，
/// 所以比例只写一份。写两套写死的尺寸，改一处另一处就走形。
#[derive(Clone, Copy)]
pub(crate) struct CardMetrics {
    /// 卡宽。
    pub(crate) w: f32,
    /// 卡高。
    pub(crate) h: f32,
    /// 立绘区高。
    pub(crate) portrait: f32,
    /// 名字字号。
    pub(crate) name: f32,
    /// 正文字号。
    pub(crate) body: f32,
    /// 底部色带高。
    pub(crate) band: f32,
}

impl CardMetrics {
    pub(crate) fn of(w: f32) -> Self {
        Self {
            w,
            h: w * 1.46,
            portrait: w * 0.60,
            name: w * 0.125,
            body: w * 0.082,
            band: w * 0.145,
        }
    }
}

/// 把颜色按比例压暗。立绘底板与底部色带是"同一个阵营色、两个明度"，
/// 用同一个函数推，色相就不会在两处漂移。
pub(crate) fn shade(color: Color, k: f32) -> Color {
    let l = LinearRgba::from(color);
    Color::linear_rgb(l.red * k, l.green * k, l.blue * k)
}
