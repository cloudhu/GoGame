//! 地图路线：三幕十五位次，玩家在分叉口选下一条路。
//!
//! # 它解决的是什么
//!
//! 在此之前，一局的形状在开跑那一刻就定死了：`full_run()` 把三幕的波次
//! 一次装完，门位次**静默取第一个候选**（`tog_config::run` 的模块文档写着这条约定）。
//! 于是"路线"这东西在实机上不存在——玩家从来没有面对过一张图。
//!
//! 现在装配下沉到**一位**：玩家在分叉口选哪条路，那一段的波次才被追加进
//! [`Run`]（[`Run::append`]）。整局装配与逐位装配共用同一个 `slot_waves`，
//! 所以"走默认路线会得到和以前一模一样的局"是构造上成立的
//! （`逐位选路与整局装配一致` 钉着它）。
//!
//! # 为什么路线要单独成资源，而不是塞进 `Run`
//!
//! `Run` 在规则层，它只认识"波次序列 + 游标"。哪一站是战斗房、哪一站是
//! 分叉口、还剩几个位次——这些是**地图**的事，而地图的形状来自
//! `rooms.ron` 的 `acts`。`Run` 看不到配置，也不该看到：它是能被量具
//! 直接驱动的那一层，里面多一个 `Config` 字段，量具就得跟着造一份配置。
//!
//! # 非战斗房怎么办
//!
//! 选了非战斗房（事件 / 商店 / 献祭 / 神谕）**不打架**：那一段不产生波次，
//! 产出直接按 `room_types[].reward` 结算，然后留在图上接着选下一站。
//! 这样"绕开一场硬仗去换一笔资源"是一个真选择——代价是少了一段波次香火，
//! 收益是 [房间奖励](crate::route::Offer::gains)。
//!
//! 三个非战斗房（商店/献祭/神谕）当前都是**空房**：配置里奖励为 0、
//! 对应的 `grants` 也还没接线。界面上直接写"未实装"，不假装它有内容——
//! 与天赋里那些标 `Pending` 的卡同一条规矩。

use bevy::prelude::*;
use bevy::ui::{Display, GlobalZIndex};
use tog_config::Config;
use tog_core::run::{Outcome, WaveSpec};
use tog_core::{Run, rules::Rules};

use crate::ctx::Table;
use crate::hud::{INK, INK_DIM, INK_HOT, PANEL, text_style};
use crate::run::Session;
use crate::state::AppState;

/// 路线上的一个位次。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// 幕号。
    pub act: u8,
    /// 幕内位次 1..=5。
    pub slot: u8,
    /// 房型 id（`rooms.ron` 的 `room_types[].id`）。
    pub kind: String,
    /// 房型中文名。
    pub name: String,
}

/// 已走过的路线 + 下一个待选位次。
///
/// 存"走过什么"而不是只存"走到哪"：地图要画已过站点的名字，
/// 而位次号反查不了"我在这条路上选过事件房还是战斗房"。
#[derive(Resource, Debug, Default)]
pub struct Route {
    /// 已走过的位次，按顺序。
    taken: Vec<Stop>,
    /// 下一个待选位次 `(幕, 位次)`。全部走完为 `None`。
    next: Option<(u8, u8)>,
}

/// 一个可选的去向。地图面板按它画行，选路按它装配。
#[derive(Debug, Clone)]
pub struct Offer {
    /// 房型 id。
    pub kind: String,
    /// 房型中文名。
    pub name: String,
    /// 房号（`enemies.ron` 的 `room`）。0 = 这一位没有对应的敌人房。
    pub room: u8,
    /// 要打几波。0 = 不战斗。
    pub waves: u8,
    /// 敌人总战力（0 = 不战斗）。
    pub enemy_pv: u32,
    /// 为什么选它（配置原文）。
    pub why: String,
    /// 错过的代价（配置原文）。
    pub miss: String,
    /// 即时收益，形如 `淬炼石 +150`。空表示这一站没有产出。
    pub gains: Vec<String>,
}

impl Offer {
    /// 是否是战斗位次。
    #[must_use]
    pub fn is_fight(&self) -> bool {
        self.waves > 0 && self.enemy_pv > 0
    }

    /// 一行摘要，地图面板与日志共用。
    ///
    /// 战斗房写"3 波 · 敌 137"，非战斗房写"不战斗"。收益单独一行。
    /// 两处共用同一个函数：面板说"3 波"、日志说"2 波"这种偏差
    /// 不会报错，只会让玩家以为自己记错了。
    #[must_use]
    pub fn summary(&self) -> String {
        if self.is_fight() {
            format!(
                "房 {} · {} 波 · 敌 {}",
                self.room, self.waves, self.enemy_pv
            )
        } else if self.gains.is_empty() {
            format!("房 {} · 不战斗 · 未实装", self.room)
        } else {
            format!("房 {} · 不战斗 · {}", self.room, self.gains.join(" "))
        }
    }
}

impl Route {
    /// 从第一幕第一位次开始。**不校验位次存在**：`rooms.ron` 的
    /// `acts` 为空是装配期就该炸的配置错误（`full_run` 会先报出来）。
    #[must_use]
    pub fn start(config: &Config) -> Self {
        Self {
            taken: Vec::new(),
            next: config
                .rooms
                .acts
                .iter()
                .map(|a| a.act)
                .min()
                .map(|a| (a, 1)),
        }
    }

    /// 下一个待选位次。
    #[must_use]
    pub fn next(&self) -> Option<(u8, u8)> {
        self.next
    }

    /// 是否已经走完（没有下一位）。
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.next.is_none()
    }

    /// 已走过的位次。
    #[must_use]
    pub fn taken(&self) -> &[Stop] {
        &self.taken
    }

    /// 这一站有哪几条路。
    ///
    /// 固定位次给一条，门位次按配置顺序全列出。空数组表示配置里这一位
    /// 既没有 `fixed` 也没有 `gate`——那时地图会显示"位次缺失"，
    /// 而不是安静地让玩家卡住。
    #[must_use]
    pub fn offers(&self, config: &Config) -> Vec<Offer> {
        let Some((act, slot)) = self.next else {
            return Vec::new();
        };
        let enemy = config.enemy_room(act, slot);
        config
            .slot_candidates(act, slot)
            .into_iter()
            .filter_map(|kind| {
                let rt = config.rooms.room_types.iter().find(|r| r.id == kind)?;
                let (room, pv) = enemy.unwrap_or((0, 0));
                // 战斗波数由**敌人 PV** 决定，而不是只看房型的 `waves`：
                // `rooms.ron` 说这一位是战斗房、`enemies.ron` 说这一位没有敌人
                // （`type: none`, pv 0）时，真打起来是 0 波。两处都读才不撒谎。
                let fight = pv > 0 && rt.waves > 0;
                let mut gains = Vec::new();
                if rt.reward.faith > 0 {
                    gains.push(format!("香火 +{}", rt.reward.faith));
                }
                if rt.reward.forge_stones > 0 {
                    gains.push(format!("淬炼石 +{}", rt.reward.forge_stones));
                }
                Some(Offer {
                    kind: rt.id.clone(),
                    name: rt.name.clone(),
                    room,
                    waves: if fight { rt.waves } else { 0 },
                    enemy_pv: if fight { pv } else { 0 },
                    why: rt.why_choose.clone(),
                    miss: rt.miss_out.clone(),
                    gains,
                })
            })
            .collect()
    }

    /// 记下这一站并推进到下一位。
    ///
    /// 只推进指针，**不碰 `Run`**：装配是调用方的事（它才知道 `k` 是几）。
    /// 两者分开的代价是"推进了却没装配"这种中间态——它由 `Route::next`
    /// 与 `Session::wave()` 的不一致暴露出来，而不是被一个函数吞掉。
    fn advance(&mut self, config: &Config, kind: &str) {
        let Some((act, slot)) = self.next else {
            return;
        };
        let name = config
            .rooms
            .room_types
            .iter()
            .find(|r| r.id == kind)
            .map_or_else(|| kind.to_string(), |r| r.name.clone());
        self.taken.push(Stop {
            act,
            slot,
            kind: kind.to_string(),
            name,
        });
        let last_act = config.rooms.acts.iter().map(|a| a.act).max().unwrap_or(act);
        let slots = config.slots_of(act).max(1);
        self.next = if slot < slots {
            Some((act, slot + 1))
        } else if act < last_act {
            Some((act + 1, 1))
        } else {
            None
        };
    }

    /// 全部走完时的结算：封盘 + 通关。
    ///
    /// # 为什么还要问一句"这一站的波次打完了吗"
    ///
    /// 地图的游标与局的游标是两条链，它们在多波房里**暂时脱钩**：
    /// 玩家在图上选了战斗房（地图随即推进到下一位），但那一段有 3 波，
    /// 局的游标还在第 1 波上。此时 `is_finished()` 已经是 `true`——
    /// 只看它就会在第 1 波打完那一刻把整局封成通关，而后面两波还没打。
    ///
    /// 所以判据是两条同时成立：**地图没有下一位，且局没有当前波**。
    /// 返回"这一下有没有封盘"，让调用方决定要不要转 `RunOver`——
    /// 一个返回 `()` 的函数会让调用方无条件转屏，而那正是上面那个 bug 的形态。
    ///
    /// 只有这一处写 `Outcome::Cleared`（`Run::settle` 在可延长的局里
    /// 永远不会自己判通关，见 `Run::with_open` 的文档）。
    pub fn finish(&self, run: &mut Run) -> bool {
        if !self.is_finished() || run.current().is_some() {
            return false;
        }
        run.close(Outcome::Cleared);
        true
    }

    /// 路线概览：`幕一 ●●◆○○   幕二 ○○○○○   幕三 ○○○○○`。
    ///
    /// 画圈而不是写名字：五个名字排一行会撑出面板，而这一行要回答的问题
    /// 是"我走到哪了"，不是"每一站叫什么"——后者在选项行里。
    #[must_use]
    pub fn overview(&self, config: &Config) -> String {
        let mut out: Vec<String> = Vec::new();
        for act in &config.rooms.acts {
            let slots = self.slots_of(config, act.act).max(1);
            let marks: String = (1..=slots)
                .map(|slot| {
                    if self.next == Some((act.act, slot)) {
                        '◆'
                    } else if self
                        .taken
                        .iter()
                        .any(|n| n.act == act.act && n.slot == slot)
                    {
                        '●'
                    } else {
                        '○'
                    }
                })
                .collect();
            out.push(format!("{} {marks}", act_name(act.act)));
        }
        out.join("   ")
    }

    /// 三幕一共几站。结局屏写"路程 7 / 15 站"用。
    #[must_use]
    pub fn station_count(&self, config: &Config) -> usize {
        config
            .rooms
            .acts
            .iter()
            .map(|a| usize::from(config.slots_of(a.act)))
            .sum()
    }

    /// 一局走到哪一句：`幕二 · 位次 3/5`。已走完时为 `三幕走完`。
    #[must_use]
    pub fn label(&self) -> String {
        self.next.map_or_else(
            || "三幕走完".to_string(),
            |(act, slot)| format!("{} · 位次 {slot}/5", act_name(act)),
        )
    }

    /// 这一位在第几站（1 起）。给"第 N 站"这类序数用。
    #[must_use]
    fn slots_of(&self, config: &Config, act: u8) -> u8 {
        config.slots_of(act)
    }
}

/// 幕号 → 幕名。与 `run.rs` 的 `act_name` 同一条映射。
///
/// 两处各写一份的话，地图写"幕二"、HUD 写"幕三"这种偏差不会报错。
pub(crate) fn act_name(act: u8) -> &'static str {
    match act {
        1 => "幕一",
        2 => "幕二",
        _ => "幕三",
    }
}

/// 一局的波次怎么起手：空路线 + 第一位次。
///
/// # 为什么开局就把第一位装进来
///
/// 三幕的首位都是固定战斗房（`rooms.ron` 的 `acts`，`check_rooms` 没钉这一条，
/// 但三幕都写着 `fixed: "battle"`），所以开局**没有选择**可做。
/// 不先装第一位的话，`Ready` 状态会没有当前波次——而整备页的一切
/// （自动布阵、敌方情报、开战按钮）都以那一波为前提。
///
/// 万一哪天首位改成门，这里按 `full_run` 的同一约定取第一个候选，
/// 然后进地图（[`Route::has_pick`]）让玩家选后面的位次。
pub fn blank_run(plan: &tog_config::run::RunPlan, config: &Config, rules: &Rules) -> Run {
    let life = config.rooms.life.max;
    Run::blank(rules.xp, &rules.level, plan.start_faith)
        .unwrap_or_else(|e| panic!("建局失败：{e}"))
        .with_flame(plan.flame)
        .with_flame_cap(plan.flame_cap)
        .with_life(life)
        .with_open()
}

/// 把开局的第一个位次装进 `run`，并让 `route` 走到下一位。
///
/// 返回装了几波。0 表示第一位次不产生战斗（配置异常，但不必 panic：
/// 那会让开局停在一张没有当前波次的整备页上——见 `resolve_first` 的调用方）。
pub fn resolve_first(config: &Config, run: &mut Run, route: &mut Route) -> usize {
    let Some((act, slot)) = route.next() else {
        return 0;
    };
    let kind = config
        .slot_candidates(act, slot)
        .first()
        .copied()
        .unwrap_or("battle")
        .to_string();
    let waves = config
        .room_waves(
            act,
            slot,
            &kind,
            u32::try_from(run.cleared_waves()).unwrap_or(0),
        )
        .unwrap_or_else(|e| {
            println!("! 开局位次装配失败（{act}/{slot}）：{e}");
            Vec::new()
        });
    let n = run.append(waves);
    route.advance(config, &kind);
    n
}

/// 一局进度的**唯一**口径：`幕一 · 位次 2/5 · 第 1/3 波 · 房 2`。
///
/// 从这里拿掉 `Session::progress_label()` 的理由：那一份读的是
/// `plan.waves`（默认路线的整局序列），而地图之后一局的真实路线可能
/// 与默认路线不同（比如在分叉口走了事件房）——两套口径迟早对不上，
/// 症状是"地图上写着位次 4，HUD 上写着第 9 波"。
#[must_use]
pub fn progress_label(session: &Session, route: &Route) -> String {
    let mut label = route.label();
    if let Some(w) = session.wave() {
        label.push_str(&format!(" · 第 {}/{} 波 · 房 {}", w.index, w.total, w.room));
    }
    label
}

// ── 地图面板 ────────────────────────────────────────────────

/// 地图面板根节点。
#[derive(Component)]
struct MapRoot;

/// 地图面板里的一块文本。
///
/// 用一个枚举而不是四个标记组件：同一个系统要写四块 `Text`，而 Bevy 要求
/// 多条 `&mut Text` 查询**两两**可证不相交——四个标记就得写三条 `Without`
/// 链，少写一条是运行时 `B0001`（编译期一个字都不说）。枚举 + 单查询
/// 把互斥关系变成"一个组件只能有一个值"，不需要证明。
///
/// 这条判据先在 `hud.rs` 的 `HudSlot` 上确立（见那里的注释），这里与它对齐；
/// 十轮官方案例与源码精读都没推翻它。
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum MapText {
    /// 标题行（第几站 + 还剩几血几点火）。
    Title,
    /// 路线概览那一行。
    Overview,
    /// 底部提示。
    Hint,
    /// 一个可选去向的行。
    Offer(usize),
}

/// 一个可选去向的行。
#[derive(Component)]
struct OfferRow(usize);

/// 自动选路的计时器（`TOG_AUTOPLAY` / `TOG_AUTOFLOW`）。
#[derive(Resource)]
struct MapAutoTimer(Timer);

impl Default for MapAutoTimer {
    fn default() -> Self {
        // 0.8 秒：够自动局往下走，又不至于让它等太久。
        // `TOG_MAP_DWELL` 可以拉长它——那个开关存在的唯一理由是截图，
        // 0.8 秒的窗口靠运气撞不上。
        Self(Timer::from_seconds(
            crate::flags::get().map_dwell.unwrap_or(0.8),
            TimerMode::Once,
        ))
    }
}

/// 地图插件。
pub struct RoutePlugin;

impl Plugin for RoutePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Route>()
            .init_resource::<MapAutoTimer>()
            .add_systems(Startup, setup_map_panel)
            .add_systems(
                Update,
                (
                    // 与前两屏同一条纪律：**不挂** `in_state(Map)`，
                    // 因为"离开地图时把面板收起来"也是它的职责，挂上去就没人做了。
                    // 挂的是 `map_dirty`：它把 `state.is_changed()` 也算进来，
                    // 进出两个方向都能跑到，而地图里静止的那几百帧一次都不跑。
                    refresh_map.run_if(map_dirty),
                    map_keys
                        .in_set(crate::state::SimSet::Input)
                        .run_if(in_state(AppState::Map)),
                    auto_pick.run_if(in_state(AppState::Map)),
                ),
            );
    }
}

/// 搭一屏地图。常驻 + 切 `Display`，与天赋面板同一条路子。
fn setup_map_panel(mut commands: Commands) {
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
                display: Display::None,
                ..default()
            },
            // 根节点不挡点击：挡的是中间那块面板。铺满全屏的根若可拾取，
            // 玩家点画面边缘都会被它吃掉——症状是"某些格子点不动"。
            Pickable::IGNORE,
            GlobalZIndex(40),
            MapRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(660.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(INK_HOT),
            ))
            .with_children(|panel| {
                panel.spawn((Text::new(""), text_style(15.0, INK_HOT), MapText::Title));
                panel.spawn((Text::new(""), text_style(13.0, INK), MapText::Overview));
                panel.spawn((Text::new(""), text_style(11.0, INK_DIM), MapText::Hint));
                for i in 0..3 {
                    panel
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::all(Val::Px(6.0)),
                                border_radius: BorderRadius::all(Val::Px(4.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.10, 0.12, 0.18, 0.85)),
                            BorderColor::all(Color::srgba(0.55, 0.60, 0.78, 0.22)),
                            // 这里不挂 `Pickable`：`bevy_ui` 的 picking backend
                            // 对没有该组件的节点按"接收事件 + 阻挡下层"处理，
                            // 正是这一行要的。**别照着旧注释补回去**——
                            // 那条注释说"不挂就收不到点击"，是 0.14 的语义。
                            OfferRow(i),
                        ))
                        .observe(click_offer)
                        .with_children(|row| {
                            row.spawn((
                                Text::new(""),
                                text_style(12.5, INK),
                                Pickable::IGNORE,
                                MapText::Offer(i),
                            ));
                        });
                }
            });
        });
}

/// 地图面板的重画条件。
///
/// 三个输入任一变化才需要重画：进出 `Map`（`state`）、走了一站（`route`）、
/// 血量 / 神火变了（`session`）。
///
/// # 为什么不直接 `run_if(in_state(AppState::Map))`
///
/// 那样"离开地图"那一刻系统就被挡住了，而**收起面板也是它的职责**——
/// 于是整备页上会一直压着上一次的选路面板。把 `state.is_changed()` 也算进来，
/// 进出两个方向都能跑到。
///
/// # 为什么 `session` 不会每帧为真
///
/// 变更检测只在 `ResMut` 的 `DerefMut` 上置脏（`change_detection/traits.rs`
/// 的 `change_detection_mut_impl!`），只读访问一个字节都不写；而地图界面不写
/// `Session`。这条判据 2026-12-10 用源码核实过，别按"借过就算变"的旧印象改。
fn map_dirty(
    state: Res<State<AppState>>,
    route: Res<Route>,
    session: Option<Res<Session>>,
) -> bool {
    state.is_changed() || route.is_changed() || session.as_ref().is_some_and(|s| s.is_changed())
}

/// 显隐 + 内容。
///
/// # 一条 `&mut Text` 查询，而不是四条
///
/// 先前这里是四条互斥查询（标题 / 概览 / 提示 / 选项正文），靠三条 `Without`
/// 链让 Bevy 静态证明它们不冲突——少写一条就是运行时 `B0001`。
/// 现在文本槽位是一个枚举（[`MapText`]），单查询天然不冲突，
/// 也不需要 `#[allow(clippy::type_complexity)]`。
///
/// 与 `hud.rs` 的 `HudSlot` 同一条判据：**同一系统写多块同类组件时，
/// 用"值互斥"替代"类型互斥"**。类型互斥要求每新增一块就补一条 `Without`，
/// 而那正是最容易漏、也最难在编译期发现的地方。
fn refresh_map(
    state: Res<State<AppState>>,
    session: Option<Res<Session>>,
    route: Res<Route>,
    data: Res<crate::data::GameData>,
    mut root: Query<&mut Node, With<MapRoot>>,
    mut rows: Query<(&OfferRow, &mut Node), Without<MapRoot>>,
    mut texts: Query<(&MapText, &mut Text)>,
) {
    let show = *state.get() == AppState::Map;
    for mut node in &mut root {
        let want = if show { Display::Flex } else { Display::None };
        if node.display != want {
            node.display = want;
        }
    }
    if !show {
        return;
    }

    let offers = route.offers(&data.config);

    let life = session.as_ref().map_or_else(
        || "血 —".to_string(),
        |s| format!("血 {}/{}", s.run.life(), s.run.life_max()),
    );
    let flame = session.as_ref().map_or_else(String::new, |s| {
        let left = s.run.flame();
        let max = s.run.flame_max();
        if max == 0 {
            String::new()
        } else {
            let marks: String = (0..max).map(|i| if i < left { '●' } else { '○' }).collect();
            format!(" · 神火 {marks}")
        }
    });
    let head = format!(
        "【选路】{} · 第 {} 站　{life}{flame}",
        route.label(),
        route.taken().len() + 1
    );
    let overview = route.overview(&data.config);
    let tip = if offers.len() > 1 {
        format!("按 1/{} 或点击选一条路", offers.len())
    } else {
        "按 1 或点击前进".to_string()
    };

    // 三行：谁 · 打不打 · 为什么。
    // 收益与代价都写，是因为这条选择的价值恰恰在于"你放弃了什么"——
    // 只写收益，玩家会把它当成免费加菜。
    //
    // 先把行文本一次算完再进循环：`MapText::Offer(i)` 最多三格，
    // 但"哪种槽位"和"怎么拼"是两件事，混在循环里会让 match 长出副作用。
    let lines: Vec<String> = offers
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let mut line = format!("{} ▸ {}　{}", i + 1, o.name, o.summary());
            if !o.gains.is_empty() && o.is_fight() {
                line.push_str(&format!("　{}", o.gains.join(" ")));
            }
            line.push_str(&format!("\n     {}　（错过：{}）", o.why, o.miss));
            line
        })
        .collect();

    for (slot, mut t) in &mut texts {
        let want = match *slot {
            MapText::Title => head.as_str(),
            MapText::Overview => overview.as_str(),
            MapText::Hint => tip.as_str(),
            // 多出来的行由下面的 `rows` 负责藏起来，文本留空即可。
            MapText::Offer(i) => lines.get(i).map_or("", String::as_str),
        };
        if t.0 != want {
            // `clear + push_str` 而不是 `clone_from(&want.to_string())`：
            // 复用已有容量，不为换一次字再分配一块。
            t.0.clear();
            t.0.push_str(want);
        }
    }

    for (row, mut node) in &mut rows {
        let want = if row.0 < offers.len() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != want {
            node.display = want;
        }
    }
}

/// `1/2/3` 选路。
///
/// # 为什么路线从 `table.route` 读，而不另写一个 `Res<Route>`
///
/// [`Table`] 里已经有一个 `ResMut<Route>`。再挂一个 `Res<Route>` 就是
/// **同一个资源在同一个系统里被借两次**——Bevy 在系统初始化时直接 panic
/// （`B0002`），而这条 panic 只在运行时露头，编译期一个字都不说。
fn map_keys(
    keys: Res<ButtonInput<KeyCode>>,
    data: Res<crate::data::GameData>,
    mut table: Table,
    mut next: ResMut<NextState<AppState>>,
) {
    let Some(idx) = keys.get_just_pressed().find_map(|k| match k {
        KeyCode::Digit1 | KeyCode::Numpad1 => Some(0),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some(1),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some(2),
        _ => None,
    }) else {
        return;
    };
    let Some(offer) = table.route.offers(&data.config).into_iter().nth(idx) else {
        return;
    };
    walk(&offer, &data, &mut table, &mut next);
}

/// 点一行选路。
///
/// `PointerClick` 是实体事件，`event.entity` 就是被点中的行；
/// 行号只能靠 `OfferRow` 反查——引擎类型里塞不进我们的下标。
fn click_offer(
    event: On<PointerClick>,
    rows: Query<&OfferRow>,
    data: Res<crate::data::GameData>,
    mut table: Table,
    mut next: ResMut<NextState<AppState>>,
) {
    let Ok(row) = rows.get(event.entity) else {
        return;
    };
    let Some(offer) = table.route.offers(&data.config).into_iter().nth(row.0) else {
        return;
    };
    walk(&offer, &data, &mut table, &mut next);
}

/// 自动路径：停 0.8 秒后选第一条路。
///
/// 与「开战」同一条判据集合：`TOG_AUTOPLAY` 是"自动玩一局"，
/// `TOG_AUTOFLOW` 是"结算页自动往前走"。两条都意味着"没人按键"，
/// 于是地图也必须自己走——否则无人值守会停在地图上，
/// 而症状是"窗口卡住了"，不是"地图坏了"。
fn auto_pick(
    time: Res<Time>,
    mut timer: ResMut<MapAutoTimer>,
    data: Res<crate::data::GameData>,
    mut table: Table,
    mut next: ResMut<NextState<AppState>>,
) {
    let f = crate::flags::get();
    if !f.autoplay && !f.autoflow {
        return;
    }
    if !timer.0.tick(time.delta()).just_finished() {
        return;
    }
    timer.0.reset();
    let offers = table.route.offers(&data.config);
    if offers.is_empty() {
        return;
    }
    // 越界钳到最后一条：固定位次只有一条路，写 `TOG_AUTO_PICK=1` 在那里
    // 静默卡死，症状是"窗口不动了"——比"选了你写的那个之外的那条"更难查。
    let idx = crate::flags::get()
        .auto_pick
        .unwrap_or(0)
        .min(offers.len() - 1);
    let offer = offers[idx].clone();
    println!("▶ 自动选路 #{idx}：{}（{}）", offer.name, offer.summary());
    walk(&offer, &data, &mut table, &mut next);
}

/// 真正走一步：装配 → 记账 → 决定去哪。
///
/// # 为什么战斗房与非战斗房在这里分叉
///
/// 战斗房要进 `Ready` 整备（有当前波次、有敌人情报）；非战斗房什么都不用准备，
/// 结算完就留在图上接着选。两条路都**先装配再推进指针**：反过来会出现
/// "指针已经走到下一位、波次还没装上"的一帧，而那一帧里 HUD 会显示
/// 下一位的进度、`Ready` 会拿不到当前波次。
pub fn walk(
    offer: &Offer,
    data: &crate::data::GameData,
    table: &mut Table,
    next: &mut NextState<AppState>,
) {
    let Some((act, slot)) = table.route.next() else {
        return;
    };
    let k = u32::try_from(table.session.run.cleared_waves()).unwrap_or(0);
    let waves: Vec<WaveSpec> = match data.config.room_waves(act, slot, &offer.kind, k) {
        Ok(w) => w,
        Err(e) => {
            table
                .log
                .push(format!("! 装配失败（{act}/{slot} · {}）：{e}", offer.kind));
            return;
        }
    };

    if waves.is_empty() {
        // 非战斗房：结算产出，留在图上。
        let lines = crate::forge::grant_room_drops(offer.room, &offer.kind, data, &mut table.forge);
        if offer.gains.is_empty() {
            table.log.push(format!(
                "> 路过房 {} · {}（未实装：本房型没有产出）",
                offer.room, offer.name
            ));
        }
        let faith = data
            .config
            .rooms
            .room_types
            .iter()
            .find(|r| r.id == offer.kind)
            .map_or(0, |r| r.reward.faith);
        if faith > 0 {
            table.session.run.add_faith(u64::from(faith));
        }
        for line in lines {
            table.log.push(line);
        }
        table.log.push(format!(
            "> 路线 · 房 {} {}：跳过战斗{}",
            offer.room,
            offer.name,
            if offer.gains.is_empty() {
                String::new()
            } else {
                format!("，{}", offer.gains.join(" "))
            }
        ));
        table.route.advance(&data.config, &offer.kind);
        // 走完最后一位：这一局通关，进结局结算。
        // `finish` 自己会挡"最后一站的波次还没打完"那种情况——那时返回
        // `false`，于是留在图上（下一帧的选项会刷新出来）。
        if table.route.finish(&mut table.session.run) {
            println!("一局结束：通关（路线走完）");
            next.set(AppState::RunOver);
        }
        // 否则留在 `Map`：下一站的选项会在下一帧刷新出来。
        return;
    }

    let n = table.session.run.append(waves);
    table.route.advance(&data.config, &offer.kind);
    table.log.push(format!(
        "> 路线 · 房 {} {}：{} 波，敌 {}",
        offer.room, offer.name, n, offer.enemy_pv
    ));
    next.set(AppState::Ready);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 四块文本各写各的槽位。
    ///
    /// 这条守的是本轮把四条 `&mut Text` 查询合并成一条枚举查询的那次重构：
    /// 合并的风险全在"某个槽位忘了接"——比如 `Hint` 落进 `Overview`，
    /// 或者 `Offer(i)` 全被写成第一行。四块都断言，漏一块就红。
    #[test]
    fn 地图面板四块文本各写各的槽() {
        let data = crate::data::GameData::load().expect("配置应能加载");
        let mut app = App::new();
        app.insert_resource(State::new(AppState::Map))
            .insert_resource(Route::start(&data.config))
            .insert_resource(data)
            .add_systems(Update, refresh_map.run_if(map_dirty));

        let spawn =
            |app: &mut App, slot: MapText| app.world_mut().spawn((Text::new(""), slot)).id();
        let title = spawn(&mut app, MapText::Title);
        let overview = spawn(&mut app, MapText::Overview);
        let hint = spawn(&mut app, MapText::Hint);
        let offer = spawn(&mut app, MapText::Offer(0));

        app.update();

        let body = |app: &App, e: Entity| app.world().entity(e).get::<Text>().unwrap().0.clone();

        assert!(
            body(&app, title).contains("【选路】"),
            "标题槽没拿到标题：{}",
            body(&app, title)
        );
        assert!(!body(&app, overview).is_empty(), "概览槽是空的");
        assert!(
            body(&app, hint).contains("按 1"),
            "提示槽拿到的是别的东西：{}",
            body(&app, hint)
        );
        assert!(
            !body(&app, offer).is_empty(),
            "第一行去向没写进去（三行里至少该有一行）"
        );
    }

    /// 离开地图必须把面板收起来。
    ///
    /// `refresh_map` 挂的是 `map_dirty`（含 `state.is_changed()`），而不是
    /// `in_state(AppState::Map)`——后者会在"离开"那一刻把系统挡住，
    /// 于是整备页上压着上一次的选路面板，而它看起来像"UI 层级错乱"。
    ///
    /// 这条专钉那个组合子：把 `state.is_changed()` 从 `map_dirty` 里删掉，
    /// 第二次 `update` 就不会跑，`display` 停在 `Flex`，测试立刻红。
    #[test]
    fn 离开地图时面板收起() {
        let data = crate::data::GameData::load().expect("配置应能加载");
        let mut app = App::new();
        app.insert_resource(State::new(AppState::Map))
            .insert_resource(Route::start(&data.config))
            .insert_resource(data)
            .add_systems(Update, refresh_map.run_if(map_dirty));

        let root = app.world_mut().spawn((Node::default(), MapRoot)).id();

        app.update();
        assert_eq!(
            app.world().entity(root).get::<Node>().unwrap().display,
            Display::Flex,
            "在地图里应当显示"
        );

        // 整体换掉 `State`，等价于一次真实的状态迁移。
        app.world_mut().insert_resource(State::new(AppState::Ready));
        app.update();
        assert_eq!(
            app.world().entity(root).get::<Node>().unwrap().display,
            Display::None,
            "离开地图时必须收起——漏了 `state.is_changed()` 这条会红"
        );
    }

    /// 真配置。地图的形状全部来自 `rooms.ron` 的 `acts`，夹具再造一份
    /// 就等于测另一张图——而"位次怎么排"正是这些测试要钉住的东西。
    fn config() -> Config {
        Config::load_dir(&Config::default_dir()).expect("配置应能加载")
    }

    /// 开局只装配第一位，且指针停在第二位。
    ///
    /// 这条守的是"开局不该在地图上"：三幕首位都是固定战斗房，
    /// 玩家第一步应该是布阵，不是选路。若 `resolve_first` 装漏了，
    /// 整备页会没有当前波次，而症状是"开战按钮点了没反应"。
    #[test]
    fn 开局只装第一位就停在第二位() {
        let c = config();
        let plan = c.full_run().expect("三幕应能装配");
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let mut run = blank_run(&plan, &c, &rules);
        let mut route = Route::start(&c);

        assert_eq!(route.next(), Some((1, 1)));
        let n = resolve_first(&c, &mut run, &mut route);
        assert!(n > 0, "首位次应当装配出波次");
        assert_eq!(run.total_waves(), n, "只装了这一位");
        assert_eq!(route.next(), Some((1, 2)), "指针应推进到第二位");
        assert_eq!(route.taken().len(), 1);
        assert!(run.is_open(), "可延长的局：一段打完不等于通关");

        // 整备页读的是当前这一波，必须在。
        assert!(run.current().is_some(), "首位装完之后必须有当前波次");
        // 血与火都按配置落地。
        assert_eq!(run.life_max(), c.rooms.life.max);
        assert_eq!(run.flame(), plan.flame);
    }

    /// 幕一第二位是门：两条路，一条打三波、一条不打。
    #[test]
    fn 门位次给出两条路且只有一条打架() {
        let c = config();
        let mut route = Route::start(&c);
        route.advance(&c, "battle"); // 走过首位
        assert_eq!(route.next(), Some((1, 2)));
        let offers = route.offers(&c);
        assert_eq!(offers.len(), 2, "幕一第二位是二选一的门");
        assert!(offers[0].is_fight(), "第一条是战斗房");
        assert!(!offers[1].is_fight(), "第二条是事件房：不打架");
        assert!(
            offers[1].gains.iter().any(|g| g.contains("淬炼石")),
            "事件房的产出（淬炼石 150）必须写在选项上：{:?}",
            offers[1].gains
        );
        // 两条路的房号相同：这一位次的敌人表只有一份，差别只在"打不打"。
        assert_eq!(offers[0].room, offers[1].room);
    }

    /// 走满三幕十五位次 → `is_finished`，且 `finish` 能把局封成通关。
    #[test]
    fn 走完十五位次才算通关() {
        let c = config();
        let plan = c.full_run().expect("三幕应能装配");
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let mut run = blank_run(&plan, &c, &rules);
        let mut route = Route::start(&c);
        let mut stations = 0;
        while let Some((act, slot)) = route.next() {
            let offer = route
                .offers(&c)
                .into_iter()
                .next()
                .expect("每位次至少一条路");
            let k = u32::try_from(run.cleared_waves()).unwrap_or(0);
            let waves = c
                .room_waves(act, slot, &offer.kind, k)
                .expect("单片应能装配");
            run.append(waves);
            route.advance(&c, &offer.kind);
            stations += 1;
            assert!(stations <= 20, "路线没有终点");
        }
        assert_eq!(stations, 15, "三幕 × 5 位次");
        // 默认路线装出来的波数必须与整局装配一致——28 波是配置的事实，
        // 这里读 plan 而不是写死，改配置时这条测试不会假红。
        assert_eq!(run.total_waves(), plan.len(), "默认路线 = 整局装配");

        // 只走完位次**不算**通关：波次还在排队，最后几波一场没打。
        // 这一句是 `Route::finish` 的第二个条件，也是多波房里最容易漏的一条。
        assert!(run.current().is_some(), "位次走完不等于波次打完");
        assert!(!route.finish(&mut run), "还有当前波，不许封盘");
        assert_eq!(run.outcome(), Outcome::Playing, "封盘前还没判通关");

        // 把最后这一段的波次打光。可延长的局在序列见底时**不**判通关。
        let total = run.total_waves();
        for _ in 0..total {
            run.settle(true);
        }
        assert!(run.current().is_none(), "波次打光了");
        assert_eq!(
            run.outcome(),
            Outcome::Playing,
            "可延长的局：序列见底也不自己判通关，结局只由 `close` 写"
        );
        assert!(route.finish(&mut run), "位置走完、波次打光，就该封盘");
        assert_eq!(run.outcome(), Outcome::Cleared);
    }

    /// 世界坐标无关的那条：路线概览里当前位次是 `◆`，走过的是 `●`。
    ///
    /// 三种记号如果混了，玩家会在图上看到两个"当前"或者一个都没有——
    /// 而这不会报错，只会让"我在哪"这个问题变成猜。
    #[test]
    fn 路线概览只标一个当前位次() {
        let c = config();
        let mut route = Route::start(&c);
        let text = route.overview(&c);
        assert_eq!(text.matches('◆').count(), 1, "当前位次只能有一个：{text}");
        assert_eq!(text.matches('●').count(), 0, "还没走，不该有已过站点");

        route.advance(&c, "battle");
        let text = route.overview(&c);
        assert_eq!(text.matches('◆').count(), 1, "第一站已过，当前在第二站");
        assert_eq!(text.matches('●').count(), 1, "第一站应记成已过：{text}");
        assert!(text.contains("幕一") && text.contains("幕二") && text.contains("幕三"));
    }
}
