//! hotkeys —— 铸造台的键盘入口。

use super::*;
/// 整备页按键：`F` 铸造、`T` 升阶、`H` 添薪（点火）、`J` 助燃（烧成成装）。
///
/// # 为什么"点火"是手动的
///
/// 薪火攒够就自动点火会更省事，但那样这套机制就只剩"数值补贴"了：
/// 玩家永远不会为了火改变任何决定，因为他没有决定可做。
/// 手动点火把"这 5 点柴现在烧，还是留到房 13"变成一个真实的取舍——
/// 而这一整套机制存在的理由，就是让"本房打不过"的时候手里还有东西。
///
/// # 为什么助燃也要手动
///
/// 自动助燃等于把"存还是花"这个决策删掉：火满时系统总是会把柴烧成件，
/// 而玩家永远不会知道自己放弃了什么。手动按下 `J` 的那一刻，
/// 玩家是拿"这一房的一次重打"换"一件永久装备"——这个交换必须由他做。
///
/// `H` / `J` 不是随手挑的：`F` 铸、`T` 升阶、`H` 添薪、`J` 助燃，
/// 四个整备键挨在键盘同一排，而 `G` 已被 `gear_hotkeys` 占用（换装）。
/// 自动路径（`TOG_AUTO_FORGE`）因为没法按键盘，退化成"够就点"，见 [`auto_forge`]。
///
/// # 为什么方向由"选中的神"决定，而不是弹一个列表
///
/// `docs/04 §8 R14` 要求装备卡面标 ΔPV，而真实的选择界面需要卡面。
/// 在那之前做一个"点开列表挑一件"的界面，玩家只能看到三四个名字，
/// 等于在瞎选——这与 `gear_hotkeys` 里 `G` 的做法是同一个判断：
/// **先让链路通，再谈选得准**。
// 10 个形参触发了 clippy 的默认阈值（7）。Bevy 系统的形参**就是它的依赖声明**，
// 把它们塞进一个 `SystemParam` 结构体只是把同样 10 行挪到别处，外加一层
// 需要单独维护的 View/ViewMut 样板。这属于框架形态，不是函数太长。
#[allow(clippy::too_many_arguments)]
pub(crate) fn forge_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<crate::state::AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
    mut forge: ResMut<Forge>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<crate::cards::Toast>,
    mut session: ResMut<Session>,
    pilot: Res<crate::pilot::Pilot>,
) {
    use crate::state::AppState;
    use tog_core::run::Ignite;
    if *state.get() != AppState::Ready {
        return;
    }
    let Some(mut pool) = pool else { return };

    if keys.just_pressed(KeyCode::KeyF) {
        match forge_once(&mut pool, &mut forge, &roster, &data, &mut session.run) {
            Ok((msg, ember)) => {
                println!("铸造：{msg}（薪火 +{ember}）");
                toast.show(format!("{msg} · 薪火 +{ember}"));
            }
            Err(e) => toast.warn(e.to_string()),
        }
    }
    if keys.just_pressed(KeyCode::KeyT) {
        let only = roster.gods().get(roster.selected).map(|g| g.id);
        match upgrade_once(
            &mut pool,
            &mut forge,
            &roster,
            &data,
            &pilot,
            &mut stamina,
            &mut session.run,
            only,
        ) {
            Ok((msg, ember)) => {
                println!("升阶：{msg}（薪火 +{ember} · 淬炼石余 {}）", forge.stones);
                toast.show(format!("{msg} · 薪火 +{ember}"));
            }
            Err(e) => toast.warn(e.to_string()),
        }
    }
    if keys.just_pressed(KeyCode::KeyH) {
        let flame = &data.config.rooms.flame;
        match session
            .run
            .ignite(flame.ember_per_ignite, flame.ember_to_faith)
        {
            Ignite::Flame { left, cap } => {
                println!("添薪：神火 {left}/{cap}");
                toast.show(format!("添薪 · 神火 {left}/{cap}"));
            }
            Ignite::Faith { gained, level } => {
                println!("添薪：火已满，折成 {gained} 香火（全队 +{level} 级）");
                toast.show(format!("火已满 · 折 {gained} 香火（Lv{level}）"));
            }
            Ignite::NotEnough { have, need } => {
                toast.warn(format!("薪火不足：{have}/{need}（铸件 +1、升阶 +2）"));
            }
        }
    }
    // `J` 助燃：薪火的第二个出口。
    //
    // 与 `H` 并排而不是做成一个子菜单：两个出口是同一笔薪火的两个答案，
    // 玩家必须能在一眼之内比较它们。藏进菜单之后，"存还是花"就变成
    // "记不记得菜单里还有一项"，而那不是一个决策。
    if keys.just_pressed(KeyCode::KeyJ) {
        let cost = data.config.rooms.flame.ember_per_burn;
        match forge_free(&mut pool, &mut forge, &roster, &data, &mut session.run) {
            Ok(msg) => {
                println!("助燃：{msg}（薪火 -{cost} · 剩 {}）", session.run.ember());
                toast.show(format!("{msg} · 薪火 -{cost}"));
            }
            Err(e) => toast.warn(e.to_string()),
        }
    }
}
