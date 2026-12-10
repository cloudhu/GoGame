//! 开发期指针模拟：把"布阵 / 双击 / 拖拽 / 合成"这条链路做成**可以无人值守跑一遍**的形式。
//!
//! # 为什么必须有它
//! `TOG_AUTO_DEPLOY` 走的是 `play_card_auto` 直调——它证明"落点判定对不对"，
//! 却绕过了整条输入链路：UI 命中、连击计数、拖拽事件、observer 绑定。
//! 这几处任何一处断了，表现都是"点了没反应"，而日志里一个字都没有。
//!
//! 本模块不伪造命中结果，也不直接调 `play_card`：它**只写 [`PointerInput`] 消息**，
//! 和真人移动鼠标发出的东西是同一种消息，之后完全交给 `bevy_picking` 与 UI 后端。
//! 于是"跑通"这件事就有了与手点同一级别的证据。
//!
//! # 怎么用
//! ```text
//! TOG_SIM_INPUT=deploy  cargo run   # 点卡 → 点格：两段式布阵
//! TOG_SIM_INPUT=click   cargo run   # 双击手牌：直接上阵（落点随机）
//! TOG_SIM_INPUT=drag    cargo run   # 拖到手牌到指定格
//! TOG_SIM_INPUT=merge   cargo run   # 先上阵，再双击同名卡合成
//! TOG_SIM_INPUT=select  cargo run   # 只单击：选中不重建卡实体
//! TOG_SIM_INPUT=awake   cargo run   # 预置到 2/3 合成 → 双击触发觉醒回手
//! TOG_SIM_INPUT=full    cargo run   # 预置满员 → 双击非同名卡 → 验拒绝提示
//! TOG_SIM_INPUT=sell    cargo run   # 上一尊 → 右键拖到商店 → 验出售链路
//! ```
//! 每帧打印一行 `[sim]`，结尾打印一条 `[sim] 结论`。
//!
//! # 为什么从"空棋盘"起手
//! 试玩版的开局是空棋盘 + 三张手牌（`board::Roster::from_config`）。
//! 这不是量具的方便，而是被测对象本来的样子：模拟器如果能靠"开局已站三尊"
//! 才跑得通，那它验的就不是玩家会遇到的那条路。
//!
//! # 时序为什么这么啰嗦
//! picking 的 Press 判定读 `hover_map`（本帧），Click 判定读 `previous_hover_map`
//! （上一帧）。所以"移过去 → 空一帧 → 按下"不能省：少了那一帧，
//! 指针虽然已经在目标上，但"上一次悬停的位置"还是空的，Click 不会触发。
//! 这不是模拟器的怪癖，是真实鼠标也会遇到的一帧延迟。

use bevy::camera::{NormalizedRenderTarget, RenderTarget};
use bevy::ecs::system::SystemParam;
use bevy::picking::pointer::{
    Location, PointerAction, PointerButton, PointerId, PointerInput, PointerInteraction,
};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::cards::{Card, CardPool, Hand, HandCard, SlotIndex, Toast};
use crate::data::GameData;
use crate::deploy::Deploy;
use crate::resources::board::{BoardShape, GodEntry, PantheonView, Roster};
use crate::run::Session;

/// 模拟脚本里的一步。
///
/// 位置**不在编脚本时算死**：每出一张牌，手牌栏就会重排，卡心随之变化。
/// 每一步执行时才去查当前位置，脚本才不必关心"上一步改了什么布局"。
#[derive(Clone, Copy, Debug)]
enum Step {
    /// 移到最左那张手牌的中心。
    ///
    /// 最左是刻意的：折叠是"后一张压前一张的右缘"，最左那张是唯一整张露在外面的。
    ToCard,
    /// 移到**某个槽位**上的手牌中心。
    ///
    /// `ToCard` 只认最左，而"刚拆下来的装备牌"落在第一个**空槽**上——
    /// 手里已经有别的牌时它不是最左那张。脚本说的是槽位号，不是"第几张"：
    /// 空槽不上屏，第几张与槽位号不是一回事。
    ToHand(usize),
    /// 移到某个己方格的中心（屏幕坐标由相机投影现场算）。
    ToCell(u8, u8),
    /// 移到最左一尊上阵英雄的头顶牌中心（查属性）。
    ToPlate,
    /// 移到右下「开战」按钮的中心。
    ///
    /// 按钮的位置是布局算出来的，脚本里没法写死——而且它必须由 UI 自己给出，
    /// 模拟器要是自己算一个坐标，验的就成了"我算的对不对"。
    ToBattle,
    /// 移到右下「商店」按钮的中心（右键拖出售的落点）。
    ToShop,
    /// 移到属性面板里第 `n` 行装备的中心（双击卸下 / 拖拽转移）。
    ///
    /// 位置由面板自己的节点给出，脚本不写死坐标——装备行会随英雄的
    /// 装备数量增减，写死一个 y 值等于把"三槽"这个配置抄进脚本。
    ToGear(usize),
    /// 按下左键。
    Press,
    /// 松开左键。
    Release,
    /// 按下 / 松开右键（上阵单位拖拽）。
    PressRight,
    ReleaseRight,
    /// 空过一帧。
    Wait,
}

impl Step {
    fn label(self) -> String {
        match self {
            Step::ToCard => "ToCard".to_string(),
            Step::ToHand(n) => format!("ToHand({n})"),
            Step::ToCell(r, c) => format!("ToCell({r},{c})"),
            Step::ToPlate => "ToPlate".to_string(),
            Step::ToBattle => "ToBattle".to_string(),
            Step::ToShop => "ToShop".to_string(),
            Step::ToGear(n) => format!("ToGear({n})"),
            Step::Press => "Press".to_string(),
            Step::Release => "Release".to_string(),
            Step::PressRight => "PressRight".to_string(),
            Step::ReleaseRight => "ReleaseRight".to_string(),
            Step::Wait => "Wait".to_string(),
        }
    }
}

/// 下一次按下**应该**落在什么上。
///
/// 只在"指针下面是东西"是不够的：启动期 `world_to_viewport` 可能还算不准，
/// 于是"移到格子"实际停在手牌上——按下就变成第二次点同一张牌，
/// 把选中状态又切回去。症状是"脚本跑完了，但场上一个人都没多"，
/// 而它偶尔才发生一次，最容易被当成偶发。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Aim {
    /// 还没有目标（脚本开头）。
    Any,
    /// 手牌。
    Card,
    /// 己方格。
    Tile,
    /// 上阵英雄头顶牌。
    Plate,
    /// 开战按钮。
    Button,
    /// 商店按钮（出售落点）。
    Shop,
    /// 属性面板里的装备行。
    Gear,
}

/// 模拟器状态。
#[derive(Resource)]
struct Sim {
    acts: Vec<Step>,
    cursor: usize,
    last: Vec2,
    mode: String,
    /// 脚本开跑前的场上人数。结论用它判断"这一下到底有没有改到世界"。
    baseline: Option<usize>,
    /// 连续多少帧没能解析出下一步的位置。
    stall: u32,
    /// 上一次移动的落点类型。按下前用它核对"指针下面是**该有的东西**"。
    aim: Aim,
    done: bool,
}

/// 起手那一格：`(相对行, 列)`。
///
/// 取中轴偏左：8 列的中轴落在 3 与 4 之间，列 3 是最快的"看着像中间"的一格。
const FIRST_SEAT: (u8, u8) = (1, 3);

/// 指针模拟插件。没设 `TOG_SIM_INPUT` 时完全不注册。
pub struct InputSimPlugin;

impl Plugin for InputSimPlugin {
    fn build(&self, app: &mut App) {
        let Ok(mode) = std::env::var("TOG_SIM_INPUT") else {
            return;
        };
        println!("▶ TOG_SIM_INPUT={mode}：开始模拟指针");
        app.insert_resource(Sim {
            acts: script(&mode),
            cursor: 0,
            last: Vec2::ZERO,
            mode: mode.clone(),
            baseline: None,
            stall: 0,
            aim: Aim::Any,
            done: false,
        })
        .add_systems(First, drive.before(bevy::picking::PickingSystems::Input));

        // 预置系统要造"差一张就觉醒"或"已经满员"的局面。
        //
        // 为什么不在 `drive` 里顺手改：`drive` 每帧都在跑，拿着 `ResMut` 会让
        // roster / hand 每帧都是 changed，从而让手牌与模型每帧重建——测出来的东西全变味。
        //
        // 为什么必须挂 `PostStartup`：`Session` 与 `CardPool` 都是在 `Startup` 里
        // `insert_resource` 的，同阶段注册的系统顺序不确定——撞在前面就是
        // "Resource does not exist"，而 panic 发生在渲染线程，日志里只剩一行空泛的报错。
        match mode.as_str() {
            "awake" => {
                app.add_systems(PostStartup, prime_awake);
            }
            "full" => {
                app.add_systems(PostStartup, prime_full);
            }
            "sell" => {
                app.add_systems(PostStartup, prime_sell);
            }
            "battle" => {
                app.add_systems(PostStartup, prime_battle);
            }
            "gear" => {
                app.add_systems(PostStartup, prime_gear);
            }
            _ => {}
        }
    }
}

/// 从一张卡造一个上场单位。字段口径与 `deploy::play_card` 完全一致。
/// `level` 由调用方按「香火加成 + 阶位个人等级」算好，这里不再碰 `Run`。
fn entry_of(card: &Card, row: u8, col: u8, level: u16) -> GodEntry {
    GodEntry {
        id: 0,
        name: card.name.clone(),
        pantheon: PantheonView {
            id: card.pantheon_id.clone(),
            name: card.pantheon.clone(),
            color: card.color,
            is_neutral: card.is_neutral,
        },
        proto: card.proto,
        level,
        merges: 0,
        awake: false,
        rank: card.rank,
        art: card.art,
        row,
        col,
        is_core: card.is_core,
    }
}

/// 预置：场上先站一尊"再打一张同名牌就觉醒"的神，手牌留着那张同名卡。
///
/// 这不是绕过规则——`record_copy` 就是真实出牌走的那条路，这里只是替玩家
/// 把"前面三张"点了。前三张本身由 `merge` / `click` 脚本覆盖，
/// 所以觉醒脚本只需要验最后一段：**合成进度满 → 觉醒 → 金身**。
///
/// 起手卡组现在可以是空的（`start_deck: []`），所以英雄牌从卡池直接注入
/// 槽 0；脚本的 `ToCard` 永远取最左一张，这一格必须是英雄。
fn prime_awake(
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    session: Res<Session>,
    data: Res<GameData>,
    pool: Res<crate::cards::CardPool>,
) {
    let Some(card) = pool.cards().first().cloned() else {
        println!("[sim] 卡池为空，觉醒预置跳过");
        return;
    };
    // 槽 0 留给最后那一张：它不能被 take，否则双击时手里只剩装备牌。
    hand.slots[0] = Some(HandCard::Hero(card.clone()));
    let own = tog_core::personal_level(card.rank, 0, session.rank_levels, session.merge_levels);
    let god = entry_of(
        &card,
        FIRST_SEAT.0,
        FIRST_SEAT.1,
        session.run.level().saturating_add(own),
    );
    let Some(id) = roster.deploy(god) else {
        println!("[sim] 无法上阵（容量已满），觉醒预置跳过");
        return;
    };
    let Some(placed) = roster.find(id).and_then(|i| roster.gods().get(i)).cloned() else {
        return;
    };
    let key = Roster::merge_key(&placed);
    // 打满 `merge_max` 张：第 1 张是本体，合成次数正好是 max − 1。
    for _ in 0..session.merge_max {
        roster.book.record_copy(key.clone(), session.merge_max);
    }
    // 等级跟着账本走：预置之后要让玩家看到的数字与规则一致。
    crate::run::apply_levels(&mut roster, &session, &data.rules);
    let state = roster.book.state(&key);
    println!(
        "[sim] 觉醒预置：{} 已合成 {}/{}，同名卡还在手里",
        placed.name,
        state.merges(),
        session.merge_max
    );
}

/// 预置：往最左手牌格塞一张英雄牌，供出售脚本打出。
///
/// 起手 `start_deck` 可以是空的（只有装备牌），脚本若直接点最左格会打出装备，
/// "右键拖到商店"就无从谈起。这里只补夹具，不改任何规则。
fn prime_sell(mut hand: ResMut<Hand>, pool: Res<CardPool>) {
    let Some(card) = pool.cards().first().cloned() else {
        println!("[sim] 卡池为空，出售预置跳过");
        return;
    };
    hand.slots[0] = Some(HandCard::Hero(card));
}

/// 预置：场上 1 尊、身上穿满槽位，供装备交互脚本用。
///
/// 起手 `start_deck: []`（2026-12-03 起只发装备牌），脚本第一步就会卡在
/// "场上没有人"——面板不会铺出装备行，`ToGear` 永远解析不出位置。
/// 这里只补夹具：牌从卡池取，装备走 `grant` → `equip` 同一条路，规则一行没改。
fn prime_gear(
    mut roster: ResMut<Roster>,
    session: Res<Session>,
    data: Res<GameData>,
    pool: Res<CardPool>,
    mut gear: ResMut<crate::gear::GearPool>,
) {
    let Some(card) = pool.cards().first().cloned() else {
        println!("[sim] 卡池为空，装备预置跳过");
        return;
    };
    let own = tog_core::personal_level(card.rank, 0, session.rank_levels, session.merge_levels);
    let level = session.run.level().saturating_add(own);
    let name = card.name.clone();
    let god = entry_of(&card, FIRST_SEAT.0, FIRST_SEAT.1, level);
    let Some(id) = roster.deploy(god) else {
        println!("[sim] 无法上阵（容量已满），装备预置跳过");
        return;
    };
    let slots = &data.config.equipment.slots;
    let tiers = &data.config.equipment.tiers;
    let mut worn = 0usize;
    for i in 0..gear.entries().len() {
        if worn >= usize::from(slots.per_god) {
            break;
        }
        // `grant` 的第二项是**淬炼阶**，不是份数：给 T1，与开局发的那件一致。
        if gear.grant(i, 1, tiers) && gear.equip(i, id, &roster, slots).is_ok() {
            worn += 1;
        }
    }

    // 第二尊：空槽，给"拖拽转移"当落点。
    //
    // 找一张不同名的卡：同名会被 `play_card` 当成合成材料，
    // 而这里要的是"另一尊英雄"，不是"同一尊的第二张"。
    if let Some(other) = pool.cards().iter().find(|c| c.name != name).cloned() {
        let own =
            tog_core::personal_level(other.rank, 0, session.rank_levels, session.merge_levels);
        let other_level = session.run.level().saturating_add(own);
        roster.deploy(entry_of(
            &other,
            FIRST_SEAT.0,
            FIRST_SEAT.1 + 1,
            other_level,
        ));
    }
    println!("[sim] 装备预置：{name} 上阵并穿 {worn} 件（脚本将拖给隔壁、再双击卸下）");
}

/// 预置：两张同名 + 一张别的英雄牌，供开战脚本用。
///
/// `battle` 脚本要验的是「布阵 → 合成一次 → 点开战 → 真进战斗」。
/// 起手 `start_deck: []` 之后它第一步就点在装备牌上，三次出牌全部落空，
/// 于是结论永远 FAIL——看起来像"开战按钮坏了"，实际是夹具不成立。
///
/// 只补夹具，不改规则：牌从卡池取，打出去走的仍是 `play_card` 那条路。
fn prime_battle(mut hand: ResMut<Hand>, pool: Res<CardPool>) {
    let cards = pool.cards();
    let Some(pair) = cards.first().cloned() else {
        println!("[sim] 卡池为空，开战预置跳过");
        return;
    };
    // 第三张要**不同名**：同名会继续合成，验不到"第二尊单独上阵"。
    let Some(other) = cards.iter().find(|c| c.name != pair.name).cloned() else {
        println!("[sim] 卡池只有一个名字，开战预置只补了同名一对");
        hand.slots[0] = Some(HandCard::Hero(pair.clone()));
        hand.slots[1] = Some(HandCard::Hero(pair));
        return;
    };
    println!("[sim] 开战预置：{}×2 + {}", pair.name, other.name);
    hand.slots[0] = Some(HandCard::Hero(pair.clone()));
    hand.slots[1] = Some(HandCard::Hero(pair));
    hand.slots[2] = Some(HandCard::Hero(other));
}

/// 预置：场上站满，手里拿一张**场上没有**的牌。
///
/// 这样双击它才会走"上阵已满"那条拒绝路径；拿一张同名牌去双击走的是合成，
/// 验不到拒绝。三个人名写死是刻意的：这是开发期夹具，不是玩法数据。
fn prime_full(
    mut roster: ResMut<Roster>,
    mut hand: ResMut<Hand>,
    pool: Res<CardPool>,
    session: Res<Session>,
) {
    // S1 名册：同属金行的三尊（关胜 / 朱仝 / 鲁智深）。
    // 用同一行是顺带的：这个夹具只关心"人口满了没有"，
    // 但夹具与真实名册同心的话，将来排查画面问题不用先怀疑"是不是名字错了"。
    let lineup = [("关胜", (0, 2)), ("朱仝", (0, 4)), ("鲁智深", (1, 3))];
    for (name, (row, col)) in lineup {
        let Some(card) = pool.by_name(name) else {
            println!("[sim] 卡池里没有 {name}，满员预置不完整");
            continue;
        };
        let own = tog_core::personal_level(card.rank, 0, session.rank_levels, session.merge_levels);
        roster.deploy(entry_of(
            card,
            row,
            col,
            session.run.level().saturating_add(own),
        ));
    }
    // 手里换成一张不在场上的牌：双击它 = 请求上阵 = 被人口上限拒绝。
    if let Some(card) = pool.by_name("秦明") {
        hand.slots[0] = Some(HandCard::Hero(card.clone()));
    }
    println!(
        "[sim] 满员预置：场上 {} 尊 / 容量 {}，手里是场上没有的牌",
        roster.gods().len(),
        roster.capacity
    );
}

/// 开跑前空转的帧数。
///
/// 3D 格子的命中来自 `MeshRayCast`，它的包围盒树是用**上一帧的 `GlobalTransform`** 建的：
/// 启动头几帧所有网格还在原点，射线自然打空。等两三帧它才和画面一致，
/// 留八帧是余量——启动期的帧长短很不可控（着色器编译能到几百毫秒）。
///
/// 这是**模拟器的启动条件**，不是游戏的运行时问题：真人看到画面、把鼠标移过去，
/// 早就过了几百帧。把它当成一个 bug 去改输入层，只会把正常路径改坏。
const WARMUP_FRAMES: usize = 8;

/// 视为"慢帧"的阈值（秒）。
///
/// 0.1s = 10fps。低于这个帧率时脚本停等：连击阈值是 500ms，
/// 而模拟器一步一帧，慢帧会把"双击"拆成两次"单击"。
/// 正常机器上这个分支一次都不会进。
const SLOW_FRAME_SECS: f32 = 0.1;

/// 单击一次。
fn click() -> [Step; 4] {
    [Step::Wait, Step::Press, Step::Release, Step::Wait]
}

/// 双击：两次按下之间**一帧都不空**。
///
/// `bevy_picking` 用**真实时间**判断连击（`PickingSettings.multi_click_interval`，
/// 默认 500ms），而模拟器一步一帧。中间插一个 `Wait` 看着只多一帧，
/// 但启动期一帧可能几百毫秒（着色器编译）——两下就会跨过 500ms，
/// 被拆成两次单击。症状是"这条脚本偶尔 FAIL"，而它正是上一版双击失效的同一个坑。
fn double_click() -> [Step; 6] {
    [
        Step::Wait,
        Step::Wait,
        Step::Press,
        Step::Release,
        Step::Press,
        Step::Release,
    ]
}

/// 编脚本。所有模式都从"空棋盘 + 三张手牌"这个真实开局起手。
fn script(mode: &str) -> Vec<Step> {
    let mut acts = vec![Step::Wait; WARMUP_FRAMES];

    match mode {
        // 两段式：点卡选中，再点格子上阵。这是界面上写着的那条路。
        "deploy" => {
            acts.extend([Step::ToCard]);
            acts.extend(click());
            acts.extend([Step::ToCell(FIRST_SEAT.0, FIRST_SEAT.1)]);
            acts.extend(click());
        }
        // 双击：两下完整的按下-松开，间隔一帧（远小于 500ms 的连击阈值）。
        "click" => {
            acts.extend([Step::ToCard]);
            acts.extend(double_click());
        }
        // 拖拽：分三段走。真人拖拽一定有中间点，而"只有一步"会让
        // 依赖多次 `PointerDrag` 的逻辑测不到。
        "drag" => {
            acts.extend([Step::ToCard, Step::Wait, Step::Press]);
            let at = Step::ToCell(FIRST_SEAT.0, FIRST_SEAT.1);
            acts.extend([at, at, at]);
            acts.extend([Step::Wait, Step::Release]);
        }
        // 合成：先上阵一张，再双击手里那张同名卡。
        "merge" => {
            acts.extend([Step::ToCard]);
            acts.extend(click());
            acts.extend([Step::ToCell(FIRST_SEAT.0, FIRST_SEAT.1)]);
            acts.extend(click());
            acts.extend([Step::ToCard]);
            acts.extend(click());
            acts.extend(click());
        }
        // 一回合闭环：布阵 → 合成 → 点「开战」。
        //
        // 这是唯一一条从头到尾走完"玩家在第一分钟会做的事"的脚本。
        // 前三条各自只验一个手势，这一条验的是它们**串起来**能进战斗。
        "battle" => {
            // 关胜上阵
            acts.extend([Step::ToCard]);
            acts.extend(click());
            acts.extend([Step::ToCell(0, 2)]);
            acts.extend(click());
            // 第二张关胜：双击合成到场上那尊
            acts.extend([Step::ToCard]);
            acts.extend(click());
            acts.extend([Step::ToCell(0, 4)]);
            acts.extend(click());
            // 朱仝上阵
            acts.extend([Step::ToCard]);
            acts.extend(click());
            acts.extend([Step::ToCell(1, 3)]);
            acts.extend(click());
            // 点「开战」
            acts.extend([Step::ToBattle, Step::Wait]);
            acts.extend(click());
            acts.extend([Step::Wait, Step::Wait]);
        }
        // 单击：验"选中只改描边、不重建实体"——
        // 重建会把 picking 的连击计数清掉，也就是双击失效的那个根因。
        "select" => {
            acts.extend([Step::ToCard]);
            acts.extend(click());
        }
        // 属性面板：悬停预览 → 点击钉住 → 移开。
        // 若钉住失效，移开后日志会打出"收起"——一眼就能判出来。
        "inspect" => {
            acts.extend([Step::ToCard, Step::Wait, Step::Wait]);
            acts.extend(click());
            acts.extend([Step::ToBattle, Step::Wait, Step::Wait]);
        }
        // 上阵英雄的检查面板：先布一尊，再悬停它的头顶牌。
        "inspect_god" => {
            acts.extend([Step::ToCard]);
            acts.extend(click());
            acts.extend([Step::ToCell(FIRST_SEAT.0, FIRST_SEAT.1)]);
            acts.extend(click());
            acts.extend([Step::ToPlate, Step::Wait, Step::Wait]);
            acts.extend(click());
            acts.extend([Step::ToBattle, Step::Wait, Step::Wait]);
        }
        // 觉醒：局面已被 `prime_awake` 预置成"差一张"，只差最后一下双击。
        "awake" => {
            acts.extend([Step::ToCard, Step::Wait]);
            // 双击前留一段**静止窗口**：既要等 3D 首帧画出来（着色器编译可能几百毫秒），
            // 也要让 `TOG_CAPTURE` 能稳稳地截到"●●○ 进度"那一帧。
            acts.extend(std::iter::repeat_n(Step::Wait, 40));
            acts.extend(double_click());
        }
        // 满员：局面已被 `prime_full` 预置成"场上 3 尊、手里一张非同名"。
        "full" => {
            acts.extend([Step::ToCard]);
            acts.extend(double_click());
        }
        // 出售：上一尊 → 右键从它身上拖到商店按钮。
        //
        // 这条脚本验的是 sale.rs 最容易静默失效的一段：observer 必须挂在
        // CellTile（而不是没有 mesh 的 GodRoot），拖拽事件才会被收到。
        "sell" => {
            acts.extend([Step::ToCard]);
            acts.extend(click());
            acts.extend([Step::ToCell(FIRST_SEAT.0, FIRST_SEAT.1)]);
            acts.extend(click());
            // 按下前留一帧，让 picking 的上一帧 hover 命中格子。
            acts.extend([Step::Wait]);
            acts.extend([Step::PressRight, Step::ToShop, Step::Wait]);
            acts.extend([Step::ReleaseRight, Step::Wait]);
        }
        // 装备交互：局面已由 `prime_gear` 预置（场上 2 尊，前者穿满槽位）。
        //
        // 脚本验两条最容易安静失效的路径：
        // ① 拖第一行到隔壁那尊 → 转移（先卸后穿，失败不丢装备）
        // ② 双击第一行 → 卸回库存
        // 前半段（上阵、穿装备）由预置替玩家做完，因为起手不发英雄牌。
        "gear" => {
            // 点己方格钉住英雄。不用 `ToPlate`：头顶牌同时含敌我，
            // 取最左侧会命中敌方单位，而敌方没有装备行。
            acts.extend([
                Step::ToCell(FIRST_SEAT.0, FIRST_SEAT.1),
                Step::Wait,
                Step::Wait,
            ]);
            acts.extend(click());
            // 静止窗口：留约 1.5 秒给 `TOG_CAPTURE` 截"身上穿满三件"的面板。
            // 没有它，脚本在 2 秒内就跑完，截图只能拍到"已经卸空"的那一帧——
            // 于是面板看起来"装备行根本没渲染"，而它其实渲染过。
            acts.extend(std::iter::repeat_n(Step::Wait, 300));
            acts.extend([Step::Wait, Step::Wait]);
            // ① 拖到隔壁那尊。中间不插 Wait：拖拽必须真的产生位移，
            // 而每一步都是一帧——插入等待只会让"按下"与"移动"隔得更远。
            acts.extend([Step::ToGear(0), Step::Wait, Step::Press]);
            acts.extend([
                Step::ToCell(FIRST_SEAT.0, FIRST_SEAT.1 + 1),
                Step::Wait,
                Step::Wait,
            ]);
            acts.extend([Step::Release, Step::Wait, Step::Wait]);
            // ② 双击第一行（面板此时钉在接受方身上，列表只剩它的一件）。
            // 拆下来的是一张**装备牌**，落在第一个空槽（起手那张装备牌还占着 0 号槽）。
            acts.extend([Step::ToGear(0), Step::Wait, Step::Wait]);
            acts.extend(double_click());
            acts.extend([Step::Wait, Step::Wait]);
            // 静止窗口：牌已经进手、还没被拖回身上。
            //
            // 它是给人眼看的（`TOG_SIM_INPUT=gear` 手动跑时能看清"手上多了一张"），
            // **但截不到图**：`TOG_CAPTURE_DELAY` 是墙钟秒，而脚本按帧推进，
            // 实测 6.2s / 8.5s / 10.5s 三张图逐字节相同——都还停在上一段静止窗口里。
            // 于是这一帧的证据改为日志与断言：`ToHand(1)` 能解析出坐标本身就说明
            // 卡牌节点在屏幕上（它按 `SlotIndex(1)` 查 UI 节点），
            // 而拖到英雄身上打出"穿上"说明这张牌真的被拖到了。
            acts.extend(std::iter::repeat_n(Step::Wait, 120));
            // ③ 把那张牌拖回第一尊身上。
            //
            // 这一步才是需求的原话（"拆下来变成装备牌，可以重新装备到其他英雄身上"）。
            // 只验"拆下来"是不够的：牌进了手却穿不回去，是另一种"装备丢了"——
            // 而它在 toast 里看起来完全正常。
            acts.extend([Step::ToHand(1), Step::Wait, Step::Press]);
            acts.extend([
                Step::ToCell(FIRST_SEAT.0, FIRST_SEAT.1),
                Step::Wait,
                Step::Wait,
            ]);
            acts.extend([Step::Release, Step::Wait, Step::Wait]);
        }
        other => {
            panic!(
                "未知的 TOG_SIM_INPUT={other}（deploy/click/drag/merge/select/awake/full/inspect/gear/sell）"
            )
        }
    }
    acts
}

/// 只读的规则侧资源。
///
/// 打成一个 `SystemParam` 不是审美选择：`drive` 原本有 17 个参数，
/// 而 Bevy 的 `IntoSystem` 只实现到 16 个——多一个就编译不过，
/// 而报错形式是"`before` 方法不存在"，与真实原因隔了十万八千里。
#[derive(SystemParam)]
struct SimRules<'w> {
    roster: Res<'w, Roster>,
    hand: Res<'w, Hand>,
    deploy: Res<'w, Deploy>,
    toast: Res<'w, Toast>,
    shape: Res<'w, BoardShape>,
    state: Res<'w, State<crate::state::AppState>>,
    /// 装备账本。结论要断言"拆下来的那张牌真的又穿上去了"——
    /// 只看手牌空了是不够的：`Hand::take` 在别的路径上也会让它变空。
    gear: Res<'w, crate::gear::GearPool>,
}

/// 合成鼠标事件要"看见"的东西：窗口、相机、手牌节点、格子、开战按钮、悬停状态。
///
/// 这七个查询只在"把屏幕坐标换算成一个可点的实体"时用，且必须一起用——
/// 少任何一个，脚本就只能靠写死坐标，而写死的坐标一改布局就失效。
#[derive(SystemParam)]
struct SimScreen<'w, 's> {
    /// 主窗口（取尺寸与实体）。
    windows: Query<'w, 's, (Entity, &'static Window), With<PrimaryWindow>>,
    /// 主相机（屏幕 → 世界）。
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform)>,
    /// 渲染目标（判断 UI 摊在哪个窗口上）。
    targets: Query<'w, 's, &'static RenderTarget>,
    /// 手牌节点（点哪一张）。
    cards: Query<
        'w,
        's,
        (
            &'static SlotIndex,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
    >,
    /// 己方格（点哪一格）。
    tiles: Query<'w, 's, Entity, With<crate::components::god::CellTile>>,
    /// 上阵英雄头顶牌（查属性）。
    plates: Query<'w, 's, &'static UiGlobalTransform, With<crate::unit_plate::UnitPlate>>,
    /// 开战按钮。
    battle_button: Query<'w, 's, &'static UiGlobalTransform, With<crate::hud::BattleButton>>,
    /// 商店按钮。
    shop_button: Query<
        'w,
        's,
        (&'static ComputedNode, &'static UiGlobalTransform),
        With<crate::cards::ShopButton>,
    >,
    /// 属性面板里的装备行（双击卸下 / 拖拽转移）。
    ///
    /// 带 `GearRow` 的组件值而不是只取实体：脚本说的是"第几行"，
    /// 而实体创建顺序与显示顺序不是同一件事（空槽会隐藏）。
    gear_rows: Query<'w, 's, (&'static crate::inspect::GearRow, &'static UiGlobalTransform)>,
    /// 当前悬停命中（判断"上一次点击是否已经生效"）。
    hover: Query<'w, 's, &'static PointerInteraction>,
}

/// 一帧走一步。
fn drive(
    mut sim: ResMut<Sim>,
    mut input: MessageWriter<PointerInput>,
    screen: SimScreen,
    rules: SimRules,
    time: Res<Time>,
    mut exit: MessageWriter<AppExit>,
) {
    let SimScreen {
        windows,
        cameras,
        targets,
        cards,
        tiles,
        plates,
        battle_button,
        shop_button,
        gear_rows,
        hover,
    } = screen;
    if sim.done {
        // 结论打完就退：脚本跑完还挂在窗口上，外部只能靠 `timeout` 判断
        // "它到底跑完了没有"——而"卡住"和"跑完"在日志里长得一样。
        // 要截图（`TOG_CAPTURE`）时留在窗口里，那是另一条用途。
        if std::env::var("TOG_CAPTURE").is_err() {
            exit.write(AppExit::Success);
        }
        return;
    }

    // 慢帧不推进脚本。
    //
    // 连击判定读的是**真实时间**：一帧 300ms 时，`Press` 与 `Press`
    // 之间哪怕只隔一帧也会跨过 500ms 阈值，双击被拆成两次单击。
    // 启动期（着色器编译）完全可能出现这种帧。
    // 这不是在"给模拟器开后门"：真人双击也不会落在两个 300ms 的帧上——
    // 慢帧本身就是渲染还没准备好的证据，等它过去再测，测的才是输入逻辑。
    if time.delta_secs() > SLOW_FRAME_SECS {
        sim.stall += 1;
        if sim.stall > 600 {
            println!("[sim] 帧一直很慢（> {SLOW_FRAME_SECS}s），硬着头皮继续");
        } else {
            return;
        }
    }
    let Some(act) = sim.acts.get(sim.cursor).copied() else {
        // 结论给一个**可 grep 的判定**，而不只是一行数字：
        // 每次改输入层之后跑一遍，看的就是这一行有没有翻成 PASS。
        let before = sim.baseline.unwrap_or(0);
        let after = rules.roster.gods().len();
        let seated = rules.roster.occupant(FIRST_SEAT.0, FIRST_SEAT.1).is_some();
        let ok = match sim.mode.as_str() {
            // 两段式布阵：必须落在**点的那一格**上。
            "deploy" | "drag" => after == before + 1 && seated,
            // 双击：只要求"多了一尊"，落点由 `play_card_auto` 随机决定。
            "click" => after == before + 1,
            // 合成：脚本固定"先上一尊、再双击同名"，所以终局就是 1 尊 + 进度 1。
            // 这里不能拿 `before` 比：基线记在**第一次点卡**之前，
            // 而那次点卡的目的正是上阵，中间必然 +1。
            "merge" => after == 1 && rules.roster.gods().first().is_some_and(|g| g.merges == 1),
            // 单击只需证明"选中成立"——它不再重建卡面。
            "select" => rules.deploy.selected.is_some() && after == before,
            // 觉醒回手：账本记下金身，场上少一尊（人回手牌待重上），
            // 手牌里那张同名卡还在——回手不是"再交一张换回来"。
            "awake" => {
                rules.roster.book.awake_count() >= 1
                    && after == before.saturating_sub(1)
                    && rules
                        .hand
                        .slots
                        .iter()
                        .flatten()
                        .any(|c| matches!(c, HandCard::Hero(_)))
            }
            // 一回合闭环：两张场上（关胜已合成）+ 已经进战斗态。
            // 只看人数会漏掉"点了没反应"——而按钮点不动正是最可能的坏法。
            "battle" => {
                after == 2
                    && *rules.state.get() == crate::state::AppState::Battle
                    && rules.roster.gods().iter().any(|g| g.merges == 1)
            }
            // 满员：人数不变，**而且真的生成了警告提示**。
            // 只验人数的话，"被静默吞掉"也会通过——上一版就是这么坏的。
            "full" => {
                after == before
                    && rules.toast.kind == crate::cards::ToastKind::Refused
                    && rules.toast.ttl > 0.0
            }
            // 面板：点卡只是钉住，不该把牌打出去。真正的"面板没被移开收掉"
            // 由 inspect 模块的 ▶ 日志判定（钉住后移开不应出现"收起"）。
            "inspect" => after == before,
            "inspect_god" => after == before + 1 && seated,
            // 装备：证"拆下来 → 回手牌 → 再穿回去"整条往返。
            //
            // 光看"人还在场"不够（双击完全没生效时也成立）。三条一起成立才算数：
            // toast 最后一句是"穿上"（说明 `EquipRequest` 真的结算了）、
            // 手牌回到 1 张（拆下来多一张、穿上又少一张，净变化为 0）、
            // 总穿戴数回到 3（转移后 2+1、拆一件后 2、再穿上后 3——
            // 库存在中途不该多出一份，多出来就说明 `withdraw` 漏了）。
            "gear" => {
                rules.toast.text.contains("穿上")
                    && rules.toast.kind != crate::cards::ToastKind::Refused
                    && rules.hand.len() == 1
                    && rules.gear.total_worn() == 3
            }
            // 右键拖到商店：人离场，且不留下"卡在手、人还在场"的双份真相。
            // 还要求 toast 真的写了售出——只看人数会漏掉"按了别处顺手清空"的假阳性。
            "sell" => {
                after == before
                    && rules.toast.text.contains("售出")
                    && rules.roster.gods().is_empty()
            }
            _ => false,
        };
        println!(
            "[sim] 结论 {} · mode={} · 场上 {after} 尊（脚本前 {before}）/ 手牌 {} / 选中 {:?}",
            if ok { "PASS" } else { "FAIL" },
            sim.mode,
            rules.hand.len(),
            rules.deploy.selected
        );
        sim.done = true;
        return;
    };

    let Some(target) = target_of(&windows, &targets) else {
        println!("[sim] 拿不到渲染目标，模拟中止");
        sim.done = true;
        return;
    };

    // 相机的 `GlobalTransform` 要等第一次 `PostUpdate` 传播完才有值。
    // 在那之前 `world_to_viewport` 会因为单位矩阵而算出错误的屏幕点，
    // 于是"点格子"落到别的格上（或者落空）——冷启动时偶发，热启动时看不见，
    // 是最难查的一类不稳定。
    let ready = cameras
        .iter()
        .next()
        .is_some_and(|(_, cam_transform)| cam_transform.translation().length_squared() > 0.01);
    if !ready {
        sim.stall += 1;
        if sim.stall > 600 {
            println!("[sim] 相机一直没就位，模拟中止");
            sim.done = true;
        }
        return;
    }

    // 按下之前必须确认"指针下面真的有东西"。
    //
    // 命中是**上一帧**算出来的：3D 走 `MeshRayCast`（缓存在第一次 `PostUpdate`
    // 之后才有内容），UI 走 `UiStack`。启动头几帧这两样都可能还是空的，
    // 于是"移过去立刻按下"会打空——而症状是"点了完全没反应"，
    // 和真正的手势失效长得一模一样。宁可多等几帧，也不要测出一个假失败。
    let hits: Vec<Entity> = hover
        .iter()
        .next()
        .map(|i| i.iter().map(|(e, _)| *e).collect())
        .unwrap_or_default();
    let on_target = match sim.aim {
        Aim::Any => !hits.is_empty(),
        Aim::Card => hits.iter().any(|e| cards.contains(*e)),
        Aim::Tile => hits.iter().any(|e| tiles.contains(*e)),
        Aim::Plate => hits.iter().any(|e| plates.contains(*e)),
        Aim::Button => hits.iter().any(|e| battle_button.contains(*e)),
        Aim::Shop => hits.iter().any(|e| shop_button.contains(*e)),
        Aim::Gear => hits.iter().any(|e| gear_rows.contains(*e)),
    };
    if matches!(act, Step::Press | Step::PressRight) && !on_target {
        sim.stall += 1;
        if sim.stall > 600 {
            println!(
                "[sim] 指针下面一直不是该点的东西（aim={:?}，{act:?}），模拟中止",
                sim.aim
            );
            sim.done = true;
        }
        return;
    }

    // 位置解析失败时**不推进脚本**：开局前几帧 UI 还没排版完，卡还不存在。
    // 直接跳过一步会让"双击"变成"单击"——那测的是别的东西。
    // 但要有上限，否则真出问题时脚本会静默挂住。
    let resolved = match act {
        Step::ToCard => cards
            .iter()
            .map(|(_, _, transform)| transform.translation)
            .min_by(|a, b| a.x.total_cmp(&b.x)),
        Step::ToHand(slot) => cards
            .iter()
            .find(|(hand_slot, _, _)| hand_slot.0 == slot)
            .map(|(_, _, transform)| transform.translation),
        Step::ToCell(row, col) => {
            let seat = rules.shape.seat(tog_core::combat::Side::Player, row, col);
            cameras.iter().next().and_then(|(camera, cam_transform)| {
                camera.world_to_viewport(cam_transform, seat).ok()
            })
        }
        Step::ToPlate => plates
            .iter()
            .map(|t| t.translation)
            .min_by(|a, b| a.x.total_cmp(&b.x)),
        Step::ToBattle => battle_button.iter().next().map(|t| t.translation),
        Step::ToShop => shop_button.iter().map(|(_, t)| t.translation).next(),
        Step::ToGear(n) => gear_rows
            .iter()
            .find(|(row, _)| row.0 == n)
            .map(|(_, t)| t.translation),
        Step::Press | Step::Release | Step::PressRight | Step::ReleaseRight | Step::Wait => {
            Some(sim.last)
        }
    };
    let Some(position) = resolved else {
        sim.stall += 1;
        if sim.stall > 600 {
            println!("[sim] 位置一直解析不出来（{act:?}），模拟中止");
            sim.done = true;
        }
        return;
    };
    sim.stall = 0;
    sim.cursor += 1;
    match act {
        Step::ToCard | Step::ToHand(..) => sim.aim = Aim::Card,
        Step::ToCell(..) => sim.aim = Aim::Tile,
        Step::ToPlate => sim.aim = Aim::Plate,
        Step::ToBattle => sim.aim = Aim::Button,
        Step::ToShop => sim.aim = Aim::Shop,
        Step::ToGear(..) => sim.aim = Aim::Gear,
        Step::Press | Step::Release | Step::PressRight | Step::ReleaseRight | Step::Wait => {}
    }

    let action = match act {
        Step::ToCard
        | Step::ToHand(..)
        | Step::ToCell(..)
        | Step::ToPlate
        | Step::ToBattle
        | Step::ToShop
        | Step::ToGear(..) => PointerAction::Move {
            delta: position - sim.last,
        },
        Step::Press => PointerAction::Press(PointerButton::Primary),
        Step::Release => PointerAction::Release(PointerButton::Primary),
        Step::PressRight => PointerAction::Press(PointerButton::Secondary),
        Step::ReleaseRight => PointerAction::Release(PointerButton::Secondary),
        Step::Wait => PointerAction::Move { delta: Vec2::ZERO },
    };

    // 脚本第一步的位置确定之后记一次基线：这时预置已经做完，
    // 而玩家的一次手势都还没发生。
    if sim.baseline.is_none()
        && matches!(
            act,
            Step::ToCard
                | Step::ToHand(..)
                | Step::ToCell(..)
                | Step::ToPlate
                | Step::ToBattle
                | Step::ToShop
                | Step::ToGear(..)
        )
    {
        sim.baseline = Some(rules.roster.gods().len());
    }
    if matches!(
        act,
        Step::ToCard
            | Step::ToHand(..)
            | Step::ToCell(..)
            | Step::ToPlate
            | Step::ToBattle
            | Step::ToShop
            | Step::ToGear(..)
    ) {
        sim.last = position;
    }

    input.write(PointerInput::new(
        PointerId::Mouse,
        Location { target, position },
        action,
    ));
    println!(
        "[sim] #{:02} {} @({:.0},{:.0}) · 场上 {} 手牌 {} 选中 {:?} 拖动 {:?}",
        sim.cursor,
        act.label(),
        position.x,
        position.y,
        rules.roster.gods().len(),
        rules.hand.len(),
        rules.deploy.selected,
        rules.deploy.dragging()
    );
}

/// 渲染目标：指针必须和相机指向同一个 target，UI 后端才会把它算进来。
fn target_of(
    windows: &Query<(Entity, &Window), With<PrimaryWindow>>,
    targets: &Query<&RenderTarget>,
) -> Option<NormalizedRenderTarget> {
    let (window, _) = windows.iter().next()?;
    let target = targets.iter().next()?;
    target.normalize(Some(window))
}
