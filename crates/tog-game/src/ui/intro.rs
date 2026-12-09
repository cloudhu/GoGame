//! 序章逐字字幕：`AppState::Intro` 的全部逻辑。
//!
//! # 状态机位置
//!
//! `Menu --新游戏--> Intro --任意键--> Ready`。
//!
//! 它不是"盖在整备页上的一层"：序章期间整备系统一个都不该跑，否则
//! `auto_deploy` 会在字幕背后把人布上去，玩家读完片头发现人已经站好了。
//! 这与主菜单为什么是 `AppState` 而不是浮层是同一条理由（见 `menu.rs` 模块头）。
//!
//! # 两段输入，而不是一段
//!
//! - **播放中**任意键/点击 = 跳到底（不是开局）；
//! - **播放完**任意键/点击 = 开局。
//!
//! 合成一段的后果是：玩家想跳过片头，按一下却直接掉进整备——
//! 而那句"你是执棋的人"他一次都没读完。分两段让"跳过"和"开始"是两个动作，
//! 也不需要一个画在屏幕上的「开始游戏」按钮（用户明确要求去掉它）。
//!
//! # 文案从哪来
//!
//! 全部来自 `config/narrative.ron`。这里只做"怎么播"，不做"播什么"。

use bevy::prelude::*;

use crate::ctx::Table;
use crate::state::{AppState, start_first_room};
use crate::{
    hud::{INK_DIM, INK_HOT, text_style},
    sfx::{Sfx, SfxQueue},
};

/// 打字机进度。纯数据，可单测；不含任何 Bevy 句柄。
#[derive(Resource, Debug, Clone, PartialEq)]
pub(crate) struct IntroState {
    /// 当前卡下标。
    pub card: usize,
    /// 当前卡已显示的字符数（按 `chars()` 计）。
    pub shown: usize,
    /// 打字机的"半个字"余量（秒）。
    ///
    /// 0.04s/字在 60Hz 下每帧 0.0167s ≈ 0.42 字。若每帧取整后丢掉余量，
    /// 就永远停在 0 字——"片头不动"是这类 bug 的表征。余量必须跨帧保留。
    pub credit: f32,
    /// 当前卡打完后的停顿累计（秒）。
    pub hold: f32,
    /// 全部卡都打完并停顿过了。
    pub done: bool,
}

impl Default for IntroState {
    fn default() -> Self {
        Self {
            card: 0,
            shown: 0,
            credit: 0.0,
            hold: 0.0,
            done: false,
        }
    }
}

/// 一步推进：给 `dt` 秒，返回更新后的进度。
///
/// # 为什么按字符而不是按字节
///
/// 文案是中文。`"嘉".len() == 3`，按字节切会把一个汉字切成两半，
/// 表现出来是"半个字符的方块"——而 `s[..n]` 在非字符边界会 panic。
/// 这里全程 `Vec<char>` 计数，切片也走 `chars().take()`。
fn advance(mut s: IntroState, cfg: &tog_config::narrative::NarrativeFile, dt: f32) -> IntroState {
    if s.done || cfg.cards.is_empty() {
        return s;
    }
    let card = &cfg.cards[s.card];
    let total = card.text.chars().count();
    if s.shown < total {
        s.credit += dt;
        let interval = cfg.char_interval.max(f32::EPSILON);
        let newly = (s.credit / interval) as usize;
        if newly > 0 {
            s.shown = (s.shown + newly).min(total);
            s.credit -= newly as f32 * interval;
        }
        return s;
    }
    s.hold += dt;
    let need = if s.card + 1 < cfg.cards.len() {
        cfg.card_hold
    } else {
        cfg.end_hold
    };
    if s.hold >= need {
        s.hold = 0.0;
        if s.card + 1 < cfg.cards.len() {
            s.card += 1;
            s.shown = 0;
            s.credit = 0.0;
        } else {
            s.done = true;
        }
    }
    s
}

/// 直接跳到末卡末字并置 `done`（播放中的任意键）。
///
/// 与逐帧推进共用同一个终态：跳过之后屏幕上停的字，和自然播完看到的字
/// 是同一串。如果跳过走另一条路（比如显示"跳过"两个字），
/// 玩家会以为自己跳到了一个不同版本的片头。
fn skip_to_end(mut s: IntroState, cfg: &tog_config::narrative::NarrativeFile) -> IntroState {
    if let Some(last) = cfg.cards.last() {
        s.card = cfg.cards.len() - 1;
        s.shown = last.text.chars().count();
    }
    s.hold = 0.0;
    s.credit = 0.0;
    s.done = true;
    s
}

/// 当前该显示的字。跨卡只显示当前卡，不做"已播卡堆叠"——
/// 四卡都留在屏幕上是剧透，第四卡的反转也就没了。
fn visible_text<'a>(s: &IntroState, cfg: &'a tog_config::narrative::NarrativeFile) -> &'a str {
    let Some(card) = cfg.cards.get(s.card) else {
        return "";
    };
    let n = s.shown.min(card.text.chars().count());
    // `char_indices` 给出的是字节位置，切片永远落在字符边界上。
    let end = card
        .text
        .char_indices()
        .nth(n)
        .map_or(card.text.len(), |(i, _)| i);
    &card.text[..end]
}

/// 光标：打字中闪一下，卡停住时不闪。
fn caret(s: &IntroState, cfg: &tog_config::narrative::NarrativeFile) -> &'static str {
    if s.done {
        ""
    } else {
        let card = cfg.cards.get(s.card);
        if card.is_some_and(|c| s.shown >= c.text.chars().count()) {
            ""
        } else {
            "_"
        }
    }
}

/// 两段文字用**一条**查询区分。
///
/// 两个 `Single<&mut Text>` 会触发 B0001：Bevy 无法证明它们不指向同一实体，
/// 而运行期 panic 的报表里只有"query state 216"和一串
/// "enable the debug feature"，看不出是哪两个系统参数。
/// 合成枚举后类型层面就互斥了——与 `hud::PanelText` 同一个办法。
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum IntroText {
    Body,
    Hint,
}

/// 序章插件。
pub(crate) struct IntroPlugin;

impl Plugin for IntroPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<IntroState>()
            .add_systems(
                OnEnter(AppState::Intro),
                (
                    |mut state: ResMut<IntroState>| *state = IntroState::default(),
                    setup_intro,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (tick_intro, intro_input, refresh_intro)
                    .chain()
                    .run_if(in_state(AppState::Intro)),
            );
    }
}

fn setup_intro(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(28.0),
                ..default()
            },
            BackgroundColor(Color::srgb(0.035, 0.045, 0.075)),
            // 根要吃点击：任意键/点击都能推进，点击边缘也算。
            // 这里不挂 `Pickable` 也照样接收事件并阻挡下层（`bevy_ui` 的
            // picking backend 对没有该组件的节点默认 block），正是要的行为。
            GlobalZIndex(80),
            // 离开序章时整棵拆掉。
            //
            // 它曾经是一个手写的 `OnExit(AppState::Intro)` 系统
            // （`cleanup_intro` 遍历 `IntroRoot` 逐个 despawn）。那条系统
            // 唯一的职责就是这件事，而 `DespawnOnExit` 就是它——差别在于
            // 前者要有人记得注册，后者挂在实体上、跟着实体走。
            //
            // 漏掉清理的后果不是崩溃：这块是全屏铺底 + `GlobalZIndex(80)`，
            // 留着它切进整备就是"字幕盖在棋盘上"且吃掉所有点击，
            // 症状是"进游戏后点什么都没反应"。
            DespawnOnExit(AppState::Intro),
        ))
        .with_children(|root| {
            root.spawn((
                Text::new(""),
                text_style(22.0, INK_HOT),
                Pickable::IGNORE,
                IntroText::Body,
            ));
            root.spawn((
                Text::new(""),
                text_style(13.0, INK_DIM),
                Pickable::IGNORE,
                IntroText::Hint,
            ));
        });
}

/// 逐帧推进打字机。自动路径下整段跳过——`TOG_AUTOPLAY` 等脚本按帧推进，
/// 停在片头等按键会立刻超时，而那不是"片头做得好"，是无人值守跑不动。
fn tick_intro(time: Res<Time>, data: Res<crate::data::GameData>, mut state: ResMut<IntroState>) {
    let auto = (crate::flags::get().autoplay || std::env::var("TOG_SIM_INPUT").is_ok())
        && std::env::var("TOG_INTRO").is_err();
    if auto {
        *state = skip_to_end(state.clone(), &data.config.narrative);
        return;
    }
    *state = advance(state.clone(), &data.config.narrative, time.delta_secs());
}

/// 任意键 / 任意点击。两段式：播放中跳到底，播完才开局。
///
/// 用 `get_just_pressed()` 而不是枚举某几个键：需求原文是"按任意键"，
/// 列一张白名单就等于把 WASD 之外的键悄悄排除掉。ESC 交给 `esc` 模块
/// 做"返回上一级"（见 `esc::back_layer`），这里跳过它免得两个系统抢同一次按键。
#[allow(clippy::too_many_arguments)]
fn intro_input(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    data: Res<crate::data::GameData>,
    state: Res<IntroState>,
    mut commands: Commands,
    mut next: ResMut<NextState<AppState>>,
    mut sfx: ResMut<SfxQueue>,
    mut table: Table,
    roots: Query<Entity, With<crate::components::god::GodRoot>>,
) {
    let key = keys
        .get_just_pressed()
        .next()
        .is_some_and(|k| *k != KeyCode::Escape);
    let clicked = mouse.get_just_pressed().next().is_some();
    if !key && !clicked {
        return;
    }

    sfx.push(Sfx::Click);
    if !state.done {
        // 跳到底这一步不换状态：它是"我不看了"，不是"开始"。
        // 两个动作合成一个，玩家想跳过片头就会直接掉进整备，
        // 而第四卡那句"你是执棋的人"一次都没被读完。
        return;
    }
    // 真正开局。`start_first_room` 是主菜单与重开共用的那一个函数：
    // 这里再写一份初始化，迟早出现"从片头进局"和"从菜单进局"起手不同。
    start_first_room(&mut table, &data, &mut commands, &roots, &mut next);
}

fn refresh_intro(
    state: Res<IntroState>,
    data: Res<crate::data::GameData>,
    mut texts: Query<(&mut Text, &IntroText)>,
) {
    let shown = visible_text(&state, &data.config.narrative);
    let text = format!("{shown}{}", caret(&state, &data.config.narrative));
    let hint_text = if state.done {
        "按任意键开始"
    } else {
        "按任意键跳过"
    };
    for (mut t, role) in &mut texts {
        let want = match role {
            IntroText::Body => text.as_str(),
            IntroText::Hint => hint_text,
        };
        if t.0 != want {
            t.0 = want.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tog_config::narrative::{NarrativeCard, NarrativeFile};

    fn cfg() -> NarrativeFile {
        NarrativeFile {
            schema_version: 1,
            char_interval: 0.1,
            card_hold: 0.3,
            end_hold: 0.2,
            cards: vec![
                NarrativeCard {
                    name: "甲".to_string(),
                    text: "一二".to_string(),
                    title: false,
                },
                NarrativeCard {
                    name: "乙".to_string(),
                    text: "三".to_string(),
                    title: false,
                },
            ],
        }
    }

    #[test]
    fn 逐字推进按字符数而不是字节数() {
        let s = IntroState::default();
        // 0.05s / 0.1s 每字 = 0.5 字；两帧后应显示 1 个字。
        let s = advance(s, &cfg(), 0.05);
        assert_eq!(s.shown, 0);
        let s = advance(s, &cfg(), 0.05);
        assert_eq!(s.shown, 1);
        assert_eq!(visible_text(&s, &cfg()), "一");
    }

    #[test]
    fn 一张卡打完后停顿再换卡() {
        let mut s = IntroState {
            card: 0,
            shown: 2,
            credit: 0.0,
            hold: 0.0,
            done: false,
        };
        s = advance(s, &cfg(), 0.2);
        assert_eq!(s.card, 0, "停顿没到不该换卡");
        s = advance(s, &cfg(), 0.2);
        assert_eq!(s.card, 1, "停顿到了应该换卡");
        assert_eq!(s.shown, 0);
    }

    #[test]
    fn 末卡停顿后置为完成() {
        let s = IntroState {
            card: 1,
            shown: 1,
            credit: 0.0,
            hold: 0.0,
            done: false,
        };
        let s = advance(s, &cfg(), 0.3);
        assert!(s.done);
    }

    #[test]
    fn 跳过与播完落在同一个终态() {
        let mut natural = IntroState {
            card: 1,
            shown: 1,
            credit: 0.0,
            hold: 0.0,
            done: false,
        };
        natural = advance(natural, &cfg(), 0.3);
        let skipped = skip_to_end(IntroState::default(), &cfg());
        assert_eq!(natural, skipped);
    }

    #[test]
    fn 完成后的文本是末卡全文() {
        let s = skip_to_end(IntroState::default(), &cfg());
        assert_eq!(visible_text(&s, &cfg()), "三");
        assert_eq!(caret(&s, &cfg()), "");
    }
}
