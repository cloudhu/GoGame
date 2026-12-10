//! `config/ui.ron`：界面节奏。
//!
//! # 为什么这个文件这么小
//!
//! 界面上绝大多数尺寸（字号、行高、面板宽）都由布局决定，改了要么立刻看得出来、
//! 要么根本不生效——它们不是平衡数值，写进配置只是把常数搬远一点。
//!
//! 真正属于配置的只有一类：**玩家读得完读不完**。提示停多久不是美术参数，
//! 是"这条提示有没有被看到"的唯一变量。三个数分别对应三种阅读负担：
//! 流水账（扫一眼）、拒绝（附带下一步该怎么做）、觉醒（一局最重的正反馈）。
//!
//! # 为什么分类留在代码里
//!
//! `ToastKind` 是 `tog-game` 的枚举，本 crate 不认识它。这里只有三个具名时长，
//! 谁对应谁由 UI 层那张 `match` 决定——配置层不该知道"觉醒"这个概念存在。
//! 这与 [`crate::audio`] 里"类别留在代码、权重留在配置"是同一条规矩。

use serde::Deserialize;

/// 界面节奏配置。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct UiFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 提示行的停留时长。
    pub toast: ToastCfg,
}

impl UiFile {
    /// 是否全部在合理区间内。
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.toast.is_valid()
    }
}

/// 三类提示各停多久（秒）。
///
/// # 顺序是有意义的
///
/// `info < refused < awake` 不是凑出来的三个数，而是三种阅读负担的排序：
/// 拒绝提示附带一条"接下来该怎么做"，玩家此刻正在疑惑、读得比平常慢；
/// 觉醒一局只发生几次，停短了玩家会错过它，而它恰恰是唯一值得庆祝的时刻。
///
/// 这个顺序由 `config_contract.rs` 守着，不在 [`Self::is_valid`] 里——
/// 前者是"当前设计长什么样"，后者是"这个数是不是打错了"。
/// 把顺序写进 `is_valid` 会让"策划想把拒绝调得比觉醒更久"变成一件要改代码的事，
/// 而那是一次正当的平衡调整。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ToastCfg {
    /// 普通流水账（"已购入 关胜"）。
    pub info: f32,
    /// 没做成（"体力不足"）。
    pub refused: f32,
    /// 觉醒。
    pub awake: f32,
}

impl Default for ToastCfg {
    fn default() -> Self {
        Self {
            info: 2.6,
            refused: 3.4,
            awake: 4.2,
        }
    }
}

impl ToastCfg {
    /// 三个数是否都是"人类读得完"的秒数。
    ///
    /// 下界 0.2：低于它等于没显示（一帧 16 毫秒，0.2 秒只有十二帧）。
    /// 上界 12：超过它就不再是"提示"，是挡在屏幕中间的一块字。
    /// 区间存在的意义是**接住手滑**——`2.6` 打成 `26` 或 `.26` 时，
    /// 症状分别是"提示不走"和"提示一闪"，两者都很难归因到配置文件。
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let v = |x: f32| x.is_finite() && (0.2..=12.0).contains(&x);
        v(self.info) && v(self.refused) && v(self.awake)
    }
}
