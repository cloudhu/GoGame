//! 一行（阵营）的表现信息：叫什么、什么颜色、算不算中立。
//!
//! 名字来自配置，颜色来自本文件的调色表——颜色是表现参数，
//! 让策划在 RON 里调十六进制色值只会增加沟通成本。

use bevy::prelude::*;
use tog_config::factions::PantheonCfg;

/// 神系（阵营）的表现信息。
#[derive(Debug, Clone, PartialEq)]
pub struct PantheonView {
    /// 阵营 id（与配置一致）。
    pub id: String,
    /// 单字名（儒 / 释 / 道 …）。
    pub name: String,
    /// 主色。
    pub color: Color,
    /// 是否中立（「江湖客」）。派生自配置的 `PantheonCfg::is_neutral`。
    ///
    /// **必须一起派生**：`PantheonView` 是 `RosterGod` 上携带的唯一"行身份"，
    /// 若它丢了这一位，游戏层就只能靠 `id == "Neutral"` 去猜，
    /// 而猜法在改名册时会静默失效——症状是中立卡忽然开始凑羁绊。
    pub is_neutral: bool,
}

impl PantheonView {
    /// 从配置构造。
    #[must_use]
    pub fn new(cfg: &PantheonCfg) -> Self {
        Self {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            color: pantheon_color(&cfg.id),
            is_neutral: cfg.is_neutral,
        }
    }
}

/// 五行配色。未知 id 回落为中性灰——宁可难看，也不要 panic。
///
/// 取的是传统五色的中间调（不取纯色）：金 = 赭白、木 = 青、水 = 玄、
/// 火 = 赤、土 = 黄。战场上六尊同色系单位要能互相分辨，所以明度拉开。
pub(crate) fn pantheon_color(id: &str) -> Color {
    match id {
        "Metal" => Color::srgb(0.78, 0.74, 0.62),
        "Wood" => Color::srgb(0.32, 0.68, 0.44),
        "Water" => Color::srgb(0.30, 0.52, 0.80),
        "Fire" => Color::srgb(0.82, 0.30, 0.24),
        "Earth" => Color::srgb(0.80, 0.64, 0.30),
        // 中立「江湖客」：墨灰。刻意**不在五行色环上**——
        // 卡面色带是玩家判断"这张属于哪一行"的第一眼依据，
        // 让它借用一个五行色（比如给个土黄）会直接导致误判。
        "Neutral" => Color::srgb(0.46, 0.47, 0.50),
        _ => Color::srgb(0.55, 0.55, 0.58),
    }
}
