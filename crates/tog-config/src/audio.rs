//! `config/audio.ron`：音量与音效开关。
//!
//! # 为什么音效文件不入配置
//!
//! 配置里只有**可调参数**（音量、开关、节流窗口），没有"哪个音效用哪个文件"。
//! 那是一个固定映射：`Sfx::Click` 永远是 `sfx/ui_click.wav`。
//! 把它写进配置，就多了一处会写错、而且写错之后**不会报错**的地方——
//! 改成 `sfx/ui_clik.wav` 的结果只是"这个按钮没声音"，而按钮照样能用。
//!
//! 这与 `Element::beats` 不写进配置是同一条规矩：定义留在代码里，
//! 配平留在配置里。

use serde::Deserialize;

/// 音频配置。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct AudioFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 总开关。关掉时所有 `play` 调用变成空操作（但调用点照旧存在）。
    pub enabled: bool,
    /// 主音量 0..=1。
    pub master_volume: f32,
    /// 界面音效相对权重 0..=1（按钮、悬停）。
    pub ui: f32,
    /// 战斗音效相对权重 0..=1（命中、阵亡、开战）。
    pub battle: f32,
    /// 元素反应音效相对权重 0..=1。
    ///
    /// 单独一组而不是并进 `battle`：反应比普攻稀有，用同一权重会被
    /// 普攻的密度淹没——而"反应响了"正是玩家要学会听的那件事。
    pub reactions: f32,
    /// 同名音效的最小间隔（秒）。
    ///
    /// 一帧里可能有好几次命中（ATB 同时到点），不节流的话同一段波形
    /// 会叠成一片噪音。0.035 秒约等于"两次点击之间还听得出是两下"。
    pub min_gap: f32,
}

impl Default for AudioFile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            enabled: true,
            master_volume: 0.60,
            ui: 0.55,
            battle: 0.75,
            reactions: 0.85,
            min_gap: 0.035,
        }
    }
}

impl AudioFile {
    /// 音量是否在合法区间内。
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let v = |x: f32| x.is_finite() && (0.0..=1.0).contains(&x);
        v(self.master_volume)
            && v(self.ui)
            && v(self.battle)
            && v(self.reactions)
            && self.min_gap.is_finite()
            && self.min_gap >= 0.0
    }

    /// 某一类音效的最终音量。
    #[must_use]
    pub fn volume_for(&self, kind: SfxKind) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let w = match kind {
            SfxKind::Ui => self.ui,
            SfxKind::Battle => self.battle,
            SfxKind::Reaction => self.reactions,
        };
        (self.master_volume * w).clamp(0.0, 1.0)
    }
}

/// 音效类别。决定读哪个权重，也决定节流池（不同类别可以同时响）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfxKind {
    /// 界面：按钮、悬停、穿脱装备。
    Ui,
    /// 战斗：开战、命中、阵亡、胜负。
    Battle,
    /// 元素反应。
    Reaction,
}
