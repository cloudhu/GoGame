//! 战后结算与结局结算两屏。
//!
//! # 为什么要有"结算单"这个资源
//!
//! 战报（[`crate::state::BattleLog`]）是**流水账**：每一波都往里塞两三行，
//! 越读越靠上，玩家永远在看最新的那一条。结算屏要回答的是另一个问题——
//! **刚刚这一场，我得到了什么、付出了什么**。两者不是同一份数据的两种排版：
//! 流水账按时间累积，结算单只属于这一场，而且必须能被"下一场"整张替换。
//!
//! 所以在 [`crate::state::settle_battle`] 里造一张 `Settlement`，
//! 屏上只负责画它。屏幕不认识规则，规则不必知道屏幕——`docs/18` 记的那几次
//! "面板和实战各算一遍"的同型偏差，都出自这两件事没有分开。
//!
//! # 两屏各自回答什么
//!
//! | 状态 | 屏 | 回答 |
//! |---|---|---|
//! | [`AppState::Reward`] | 战果结算 | 这一场换来了什么（香火、等级、掉落、体力） |
//! | [`AppState::RunOver`] | 结局结算 | 这一局走到哪、为什么停、要不要再来 |
//!
//! 地图（[`AppState::Map`]）不在这里：它是"下一步去哪"，
//! 而这两屏是"刚才发生了什么"。

use bevy::prelude::*;
use bevy::ui::{Display, GlobalZIndex};

use crate::data::GameData;
use crate::hud::{INK, INK_DIM, INK_HOT, PANEL, text_style};
use crate::route::Route;
use crate::run::Session;
use crate::state::{AppState, BattleLog};

/// 结算的语气：决定标题颜色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    /// 打赢了。
    #[default]
    Win,
    /// 输了。
    Loss,
    /// 一局走完（通关或止步）。
    End,
}

/// 刚结束那一场的结算单。
///
/// 战果行的顺序是**刻意的**：先"我拿到了什么"，再"我付出了什么"，
/// 最后才是"下一步"。反过来的话，玩家第一眼看到的是"神火 -1"，
/// 而赢了的那一场根本没有代价可付——他会以为自己在看上一场。
#[derive(Resource, Default)]
pub struct Settlement {
    /// 标题：`第 3 波 · 全歼敌方`。
    title: String,
    /// 语气。
    tone: Tone,
    /// 明细行。
    rows: Vec<String>,
    /// 底部那一句（下一步做什么）。
    hint: String,
}

impl Settlement {
    /// 重新写一张。
    ///
    /// 四样一起换：只改标题不改行会留下"这一场的标题配上一场的数字"的
    /// 中间态，而它只在两次 `write` 之间可见——最容易被当成渲染延迟。
    pub fn write(
        &mut self,
        title: impl Into<String>,
        tone: Tone,
        rows: Vec<String>,
        hint: impl Into<String>,
    ) {
        self.title = title.into();
        self.tone = tone;
        self.rows = rows;
        self.hint = hint.into();
    }

    /// 清空。离开结算屏时调用：留着上一场的单子，重开一局的第一屏会写着
    /// "上一局 第 12 波 止步"，而那一局已经不存在了。
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// 战果屏的根。
#[derive(Component)]
struct RewardRoot;
/// 结局屏的根。
#[derive(Component)]
struct OverRoot;
/// 战果屏标题。
#[derive(Component)]
struct RewardTitle;
/// 战果屏正文。
#[derive(Component)]
struct RewardBody;
/// 结局屏标题。
#[derive(Component)]
struct OverTitle;
/// 结局屏正文。
#[derive(Component)]
struct OverBody;

/// 结算插件。
pub struct SettlePlugin;

impl Plugin for SettlePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Settlement>()
            .add_systems(Startup, (setup_reward_panel, setup_over_panel))
            // 不挂 `run_if(in_state(..))`：两个系统自己算"该不该显示"，
            // 并**在离开时把面板收起来**。挂运行条件的写法看起来更省，
            // 代价是"收起来"那一步永远不会执行——症状是地图上叠着上一场
            // 的结算单，两块面板各说各话，而代码上两处都对。
            .add_systems(Update, (refresh_reward, refresh_over))
            // 离开结算 → 新回合。清的是"上一场"的账，不是"这一局"的账：
            // 单子留着会让重开一局的第一屏写着上一局的结果。
            .add_systems(OnExit(AppState::Reward), |mut s: ResMut<Settlement>| {
                s.clear();
            });
    }
}

/// 根节点：铺满 + 居中 + 初始隐藏 + 高一层。
fn root_node() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        right: Val::Px(0.0),
        top: Val::Px(0.0),
        bottom: Val::Px(0.0),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        display: Display::None,
        ..default()
    }
}

/// 面板本体：底色 + 描边 + 竖排。
fn panel_node(width: f32) -> Node {
    Node {
        width: Val::Px(width),
        padding: UiRect::all(Val::Px(20.0)),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(8.0),
        border: UiRect::all(Val::Px(1.5)),
        border_radius: BorderRadius::all(Val::Px(6.0)),
        ..default()
    }
}

fn setup_reward_panel(mut commands: Commands) {
    commands
        .spawn((root_node(), Pickable::IGNORE, GlobalZIndex(45), RewardRoot))
        .with_children(|root| {
            root.spawn((
                panel_node(560.0),
                BackgroundColor(PANEL),
                BorderColor::all(INK_HOT),
                // 面板本身可拾取：它盖在棋盘正中，若点穿，玩家会在
                // "看结算"的时候顺手布阵——而那时候棋盘上的模型是上一场的。
                Pickable::default(),
            ))
            .with_children(|panel| {
                panel.spawn((Text::new(""), text_style(16.0, INK_HOT), RewardTitle));
                panel.spawn((Text::new(""), text_style(12.5, INK), RewardBody));
            });
        });
}

fn setup_over_panel(mut commands: Commands) {
    commands
        .spawn((root_node(), Pickable::IGNORE, GlobalZIndex(46), OverRoot))
        .with_children(|root| {
            root.spawn((
                panel_node(600.0),
                BackgroundColor(PANEL),
                BorderColor::all(INK_HOT),
                Pickable::default(),
            ))
            .with_children(|panel| {
                panel.spawn((Text::new(""), text_style(20.0, INK_HOT), OverTitle));
                panel.spawn((Text::new(""), text_style(12.5, INK), OverBody));
            });
        });
}

/// 战果屏：画结算单。
///
/// 标题要同时改字与色，正文只改字——两块 `Text` 的 `&mut` 靠 `Without`
/// 互斥，形状被借用检查逼成这样，不是排版偏好。
#[allow(clippy::type_complexity)]
fn refresh_reward(
    state: Res<State<AppState>>,
    settlement: Res<Settlement>,
    mut root: Query<&mut Node, With<RewardRoot>>,
    mut title: Query<(&mut Text, &mut TextColor), (With<RewardTitle>, Without<RewardBody>)>,
    mut body: Query<&mut Text, (With<RewardBody>, Without<RewardTitle>)>,
    mut sfx: ResMut<crate::sfx::SfxQueue>,
    mut played: Local<Option<AppState>>,
) {
    let show = *state.get() == AppState::Reward;
    set_display(root.iter_mut(), show);
    if !show {
        return;
    }
    // 胜负音效：**进入这一屏的那一帧**放一次，而不是每次重画都放。
    //
    // `refresh_reward` 每帧都在写文字（它靠"值不同才改"省重排），
    // 若把 push 放在无条件路径上，一屏会连响好几百声——而症状是
    // "胜负音效像蜂鸣器"，一眼看不出是"每帧都放"。
    // 先把本帧的状态记进 `played`，再用**上一帧**的值判断"是不是刚进来"。
    // 只 take 不 replace 会让每一帧都认为自己是刚进来的（`None`），
    // 症状就是胜负音变成蜂鸣器。
    let prev = played.replace(*state.get());
    let entered = prev != Some(AppState::Reward) && *state.get() == AppState::Reward;
    if entered {
        match settlement.tone {
            Tone::Win => sfx.push(crate::sfx::Sfx::Win),
            Tone::Loss => sfx.push(crate::sfx::Sfx::Lose),
            // `End` 是整局走完，由结局屏自己负责（它有自己的语气）。
            Tone::End => {}
        }
    }
    let color = tone_color(settlement.tone);
    // 标题的颜色随语气走：赢了是金色、输了是灰玫瑰。
    // 颜色与描边分开写——描边说"这是一块面板"，颜色说"这一场怎么样"，
    // 两者混在一起，玩家会以为是同一个信号。
    for (mut t, mut tc) in &mut title {
        if t.0 != settlement.title {
            t.0.clone_from(&settlement.title);
        }
        if tc.0 != color {
            tc.0 = color;
        }
    }
    let text = format!("{}\n\n{}", settlement.rows.join("\n"), settlement.hint);
    for mut t in &mut body {
        if t.0 != text {
            t.0.clone_from(&text);
        }
    }
}

/// 结局屏：整局的一句话 + 重开提示。
///
/// # 为什么不读 `Settlement`
///
/// 结局屏回答的是**整局**，而结算单只描述最后那一场。用同一份数据画两屏，
/// 会出现"通关了，但屏幕上写着'第 3 波 我方全灭'"这种自相矛盾的结局。
// 8 个形参就是这一屏要读的 8 样东西：状态、单局、路线、战报、配置、
// 以及三块要写的节点。收成 `SystemParam` 只是把同样 8 行挪到别处。
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
fn refresh_over(
    state: Res<State<AppState>>,
    session: Option<Res<Session>>,
    route: Res<Route>,
    log: Res<BattleLog>,
    data: Res<GameData>,
    mut root: Query<&mut Node, With<OverRoot>>,
    mut title: Query<(&mut Text, &mut TextColor), (With<OverTitle>, Without<OverBody>)>,
    mut body: Query<&mut Text, (With<OverBody>, Without<OverTitle>)>,
) {
    let show = *state.get() == AppState::RunOver;
    set_display(root.iter_mut(), show);
    if !show {
        return;
    }
    let Some(session) = session else {
        return;
    };
    let run = &session.run;
    let cleared = run.outcome() == tog_core::run::Outcome::Cleared;
    let head = if cleared { "通 关" } else { "止 步" };
    let color = if cleared {
        INK_HOT
    } else {
        Color::srgb(0.86, 0.55, 0.58)
    };
    for (mut t, mut tc) in &mut title {
        if t.0 != head {
            t.0 = head.to_string();
        }
        if tc.0 != color {
            tc.0 = color;
        }
    }

    let mut rows = vec![format!(
        "走到　{}",
        crate::route::progress_label(&session, &route)
    )];
    rows.push(format!(
        "战绩　{} 胜 / {} 场 · 香火 {} · 全队 +{} 级",
        log.wins,
        log.fights,
        run.faith(),
        run.level()
    ));
    // 血与火分两行：它们是两种不同的代价，写在一行里读者会以为是同一笔。
    if run.life_max() > 0 {
        rows.push(format!("棋手　血 {}/{}", run.life(), run.life_max()));
    }
    if run.flame_max() > 0 {
        let marks: String = (0..run.flame_max())
            .map(|i| if i < run.flame() { '●' } else { '○' })
            .collect();
        rows.push(format!("神火　{marks}"));
    }
    // 通关的那一局写"三幕全清"，止步的写"为什么停"——
    // 后者是 `docs/08 P2` 的验收线：**让失败可归因**。
    rows.push(if cleared {
        "三幕全清 · 这一局走完了".to_string()
    } else if run.life_max() > 0 && run.life() == 0 {
        "棋手血尽：这一局打不下去了".to_string()
    } else {
        "神火用尽：再没有重打的本钱".to_string()
    });
    let total = route.station_count(&data.config);
    rows.push(format!(
        "路程　{} / {} 站（三幕地图）",
        route.taken().len(),
        total
    ));

    let text = format!(
        "{}\n\n按 R 重开一局：同一张地图，从第一站起",
        rows.join("\n")
    );
    for mut t in &mut body {
        if t.0 != text {
            t.0.clone_from(&text);
        }
    }
}

/// 显隐。
fn set_display<'a>(roots: impl Iterator<Item = Mut<'a, Node>>, show: bool) {
    let want = if show { Display::Flex } else { Display::None };
    for mut node in roots {
        if node.display != want {
            node.display = want;
        }
    }
}

/// 语气 → 颜色。
fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::Win => INK_HOT,
        Tone::Loss => Color::srgb(0.86, 0.55, 0.58),
        Tone::End => INK_DIM,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 结算单的四样必须一起换。
    #[test]
    fn 结算单四样一起换() {
        let mut s = Settlement::default();
        s.write(
            "第 1 波 · 全歼敌方",
            Tone::Win,
            vec!["香火 +500".to_string()],
            "空格 选路",
        );
        assert_eq!(s.title, "第 1 波 · 全歼敌方");
        assert_eq!(s.tone, Tone::Win);
        assert_eq!(s.rows.len(), 1);

        s.write(
            "第 2 波 · 我方全灭",
            Tone::Loss,
            Vec::new(),
            "退回本房第 1 波",
        );
        assert_eq!(s.tone, Tone::Loss);
        assert!(s.rows.is_empty(), "旧行必须被换掉，不是追加");
        s.clear();
        assert!(s.title.is_empty() && s.rows.is_empty(), "clear 要清干净");
    }

    /// 三种语气三种颜色：赢了不能和输了同色。
    #[test]
    fn 语气对应三种颜色() {
        assert_eq!(tone_color(Tone::Win), INK_HOT);
        assert_ne!(tone_color(Tone::Win), tone_color(Tone::Loss));
        assert_ne!(tone_color(Tone::Loss), tone_color(Tone::End));
    }
}
