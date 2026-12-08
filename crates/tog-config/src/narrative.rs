//! `config/narrative.ron`：序章逐字字幕的文案与节奏。
//!
//! # 为什么文案进配置而不是写死在 `intro.rs`
//!
//! 序章文案属于**内容**：改动它的人是策划/叙事，不是程序。写死在代码里，
//! 改一句就要重新编译，而且"改了文档没改界面"这件事不会报错——
//! 这正是本项目反复吃的那类静默失效（见 `docs/26 §5.1`）。
//!
//! 节奏参数同样进配置：`docs/21` 首版裁决"整段淡入"，本轮改为逐字打字机，
//! 若把 0.04s/字 写死在代码里，调一次手感就要动一次 Rust。

use serde::Deserialize;

/// 序章配置。
#[derive(Debug, Clone, Deserialize)]
pub struct NarrativeFile {
    /// 配置格式版本。
    pub schema_version: u32,
    /// 逐字速度：每个字出现的间隔（秒）。
    ///
    /// 0.04 秒 = 25 字/秒。三行短句大约 2 秒打完，一张卡连停顿约 4 秒，
    /// 四卡 + 标题约 20 秒——与 `docs/21 §3.1` 的 25.5s 预算同量级。
    pub char_interval: f32,
    /// 一张卡打完后的停顿（秒），让玩家读完再换下一张。
    pub card_hold: f32,
    /// 全部打完后，"按任意键开始"提示之前的停顿（秒）。
    pub end_hold: f32,
    /// 字幕卡，按顺序播放。
    pub cards: Vec<NarrativeCard>,
}

/// 一张字幕卡。
#[derive(Debug, Clone, Deserialize)]
pub struct NarrativeCard {
    /// 卡名（用于日志与测试定位，不直接上屏）。
    pub name: String,
    /// 正文。带 `\n` 的按行显示，逐字推进跨行连续计数。
    pub text: String,
    /// 是否作为"标题卡"渲染（更大的字号、居中）。
    #[serde(default)]
    pub title: bool,
}

impl Default for NarrativeFile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            char_interval: 0.04,
            card_hold: 1.2,
            end_hold: 0.6,
            cards: Vec::new(),
        }
    }
}

impl NarrativeFile {
    /// 参数是否可用。
    ///
    /// 卡数不能为 0：空序章会显示一个黑屏并等玩家按键，
    /// 那不是"跳过片头"，是"游戏卡住了"。想知道为什么，看加载期报错。
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.schema_version == 1
            && self.char_interval.is_finite()
            && self.char_interval > 0.0
            && self.card_hold.is_finite()
            && self.card_hold >= 0.0
            && self.end_hold.is_finite()
            && self.end_hold >= 0.0
            && !self.cards.is_empty()
            && self
                .cards
                .iter()
                .all(|c| !c.name.is_empty() && !c.text.is_empty())
    }

    /// 整段字幕按当前节奏播完需要多少秒（不含等待玩家按键）。
    ///
    /// 逐字段按 Unicode 标量计数：中文字与 ASCII 各算一个字符，
    /// 与打字机实际逐字推进的口径一致（见 `intro::visible_chars`）。
    #[must_use]
    pub fn total_secs(&self) -> f32 {
        let chars: usize = self.cards.iter().map(|c| c.text.chars().count()).sum();
        chars as f32 * self.char_interval + self.cards.len() as f32 * self.card_hold + self.end_hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards(n: usize) -> Vec<NarrativeCard> {
        (0..n)
            .map(|i| NarrativeCard {
                name: format!("卡{i}"),
                text: "测".to_string(),
                title: false,
            })
            .collect()
    }

    #[test]
    fn 默认配置是空的所以无效() {
        // 空卡表必须无效：这条钉住"加载期报错"而不是"黑屏等按键"。
        assert!(!NarrativeFile::default().is_valid());
    }

    /// 用结构体字面量造夹具：先 `default()` 再逐个改字段会触发
    /// `field_reassign_with_default`，而项目闸门是 clippy 零告警。
    fn with(cards: Vec<NarrativeCard>) -> NarrativeFile {
        let d = NarrativeFile::default();
        NarrativeFile { cards, ..d }
    }

    #[test]
    fn 合法的四卡配置() {
        assert!(with(cards(4)).is_valid());
    }

    #[test]
    fn 零间隔与空卡都被拒绝() {
        let mut c = with(cards(1));
        c.char_interval = 0.0;
        assert!(!c.is_valid());
        assert!(!with(Vec::new()).is_valid());
    }

    #[test]
    fn 字数相同时长按字符数变而不是只按卡数() {
        // 同样两张卡，字数不同 → 时长必须不同。这条钉住的是
        // "逐字打字机的总时长要真的计入字数"，否则时长预算会说谎。
        let short = with(cards(2));
        let mut long_cards = cards(2);
        long_cards[0].text = "一二三四五六七八九十".to_string();
        let long = with(long_cards);
        assert!(long.total_secs() > short.total_secs());
    }
}
