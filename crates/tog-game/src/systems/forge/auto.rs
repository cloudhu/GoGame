//! auto —— 自动铸造（`TOG_AUTOPLAY`）：把"铸哪一件"交给原型排位。

use super::*;
/// `TOG_AUTO_FORGE`：整备页自动铸一件、再试着升一阶。
///
/// 排在 `SimSet::Equip` **之前**（`Input` 集之后）：自动装备会读刚铸出来的那件。
/// 反过来时，这一帧铸出来的装备要等下一帧才会被穿上，而 `auto_advance`
/// 只等 1 秒——4 倍速下那"一帧"会变成"最后一件裸装进 BOSS 战"。
// 11 个形参：与 `forge_hotkeys` 同一条理由——Bevy 系统的形参就是它的依赖声明，
// 收进 `SystemParam` 只是把同样几行挪到别处，外加一层要单独维护的样板。
#[allow(clippy::too_many_arguments)]
pub(crate) fn auto_forge(
    state: Res<State<crate::state::AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    pool: Option<ResMut<GearPool>>,
    mut forge: ResMut<Forge>,
    // 只为淬炼价（守炉人的 `ReforgeFree`）。与 `forge_hotkeys` 读同一个方法，
    // 手动与自动才不会在两套价格上各走一条路。
    pilot: Res<crate::pilot::Pilot>,
    mut stamina: ResMut<Stamina>,
    // "停在哪一步"要报，但**只在原因变化时**报。
    //
    // 这里原本用 `Local<bool>`（只报第一次）。那是错的，而且错得很安静：
    // 第一帧阵容还是空的，第一次失败必然是"场上没有一尊神穿着装备"，
    // 于是这一句占掉了唯一的名额——之后"淬炼石不够"、"体力不够"
    // 这些**真正**的阻塞原因全部被吞掉。2026-12-03 实机第一局就撞上了：
    // 三件都铸了、350 淬炼石到手，日志上却只有开局那一句，看起来像升阶根本不存在。
    //
    // 记"上一次报的那个错误"：同一条原因仍然只报一次（不会 60 行/秒刷屏），
    // 但原因一变就立刻再报。这才是这个开关承诺的东西——**断在哪一步可被日志回答**。
    //
    // 类型是 `ForgeError` 而不是 `String`：用字符串比较时，"石头从 0 变 350"
    // 之所以能触发重报，是因为文案里恰好拼了石头数。换成枚举后这件事由
    // `NotEnoughStones::have` 参与相等性来保证，见该变体的文档。
    mut reported: Local<Option<ForgeError>>,
    // 助燃那一步的"上一次报的原因"。与 `reported` 分开而不是共用：
    // 两步在同一次调用里都会失败（升阶没石头 + 助燃差柴），
    // 共用一个 `Local` 会让后一步把前一步的原因覆盖掉，
    // 于是升阶的阻塞原因**永远不会**被报第二次。
    mut burn_reported: Local<Option<ForgeError>>,
    mut session: ResMut<Session>,
) {
    use crate::state::AppState;
    use tog_core::run::Ignite;
    if *state.get() != AppState::Ready {
        return;
    }
    if !crate::flags::get().auto_forge {
        return;
    }
    let Some(mut pool) = pool else { return };
    // 先铸满所有能铸的，再升阶——顺序不能反：
    // 升阶要求"这件已经穿在身上"，而没铸出来就没有可穿的东西。
    while forge.first_stock().is_some() {
        match forge_once(&mut pool, &mut forge, &roster, &data, &mut session.run) {
            Ok((msg, ember)) => println!("▶ TOG_AUTO_FORGE：{msg}（薪火 +{ember}）"),
            Err(e) => {
                // 上一版这里是静默 `break`。有 4 件基础件却一件新装备都没铸出来，
                // 日志上只会看到"4 件基础件、0 次铸造"，和"系统坏了"长得一样。
                // 现在把原因写出来：`AllForged` 意味着这种材质的每个方向都满了，
                // 那是玩家该知道的（"这堆陨铁已经没用了"），也是改配置的人该知道的。
                println!("▶ TOG_AUTO_FORGE（停）：{e}");
                break;
            }
        }
    }
    // 每次调用只升一阶：这个系统每帧都跑，一帧多升几阶没有意义，
    // 而"一帧升满"会让日志上三行挤在一起，看不出是哪一次整备升的。
    match upgrade_once(
        &mut pool,
        &mut forge,
        &roster,
        &data,
        &pilot,
        &mut stamina,
        &mut session.run,
        None,
    ) {
        Ok((msg, ember)) => {
            *reported = None;
            println!("▶ TOG_AUTO_FORGE：{msg}（薪火 +{ember}）");
        }
        // 失败行带上判断所需的三个数：没有它们，"升阶没发生"仍然要再猜一次
        // 是没石头、没体力，还是没人身上有装备。
        //
        // 去重条件从"文案字符串相等"变成"错误相等"：`NotEnoughStones` 的
        // `have` 参与相等性，所以石头一变就重报一行；而 `NoGodEquipped`
        // 不含数值，石头从 0 涨到 500 也不会重报——因为原因确实没变。
        // 这个区分是**声明**出来的，不是文案碰巧拼出来的。
        Err(e) => {
            if reported.as_ref() != Some(&e) {
                println!(
                    "▶ TOG_AUTO_FORGE（停）：{e}（淬炼石 {} · 体力 {}/{} · 上身 {} 件）",
                    forge.stones,
                    stamina.current,
                    stamina.max,
                    pool.total_worn()
                );
                *reported = Some(e);
            }
        }
    }

    // 自动点火：一帧最多一次，理由与"一帧只升一阶"相同——否则一次整备
    // 会把攒了半局的薪火在一帧里烧完，日志上四行挤在一起，
    // 而"是哪一房点的火"就没法回答了。
    //
    // # 2026-12-03：火满时先试助燃，而且**差柴时要等**
    //
    // 第一版只加了"火满 → 试助燃 → 失败就折香火"。实机跑完一整局，
    // `助燃` 那一行**一次都没出现**：`ember_per_ignite = 5`、
    // `ember_per_burn = 6`，而自动路径一到 5 就折香火，柴永远攒不到 6。
    // 这正是上一轮薪火接线的翻版——量的和玩的是两个游戏。
    //
    // 错不在阈值，在**分支的顺序**：火满之后 `添薪` 只剩 240 香火
    // （Lv155 时不到 2% 一级），那是代码注释里写过的"收据"；
    // 而 `助燃` 是一件永久成装。两者不等价，所以自动路径在
    // "再铸一件就够"的时候**必须停手等一等**，不能把差的那一点柴
    // 换成一张收据。手工玩家面对的是同一个判断，只是他看得见 `6/5` 那个数。
    //
    // 三条分支因此必须分开：
    // - `NotEnoughEmber`：差一点 → 等（什么都不做）
    // - `NoCore` / `BurnedThisRoom` / `FreeAllForged`：这一房换不出来 → 折香火
    // - `Ok`：烧成功 → 直接返回，不再添薪
    let flame = &data.config.rooms.flame;
    if session.run.ember() >= flame.ember_per_ignite {
        if session.run.flame() >= session.run.flame_max() {
            match forge_free(&mut pool, &mut forge, &roster, &data, &mut session.run) {
                Ok(msg) => {
                    // `msg` 自带"助燃 · "前缀（来自 `forge_free` 的返回），
                    // 这里不再加一遍——第一版加了，日志里出现"助燃 · 助燃 · 铸成"。
                    println!("▶ TOG_AUTO_FORGE：{msg}");
                    return;
                }
                Err(e @ ForgeError::NotEnoughEmber { .. }) => {
                    // 只在原因变化时报：`NotEnoughEmber` 的 `have` 参与相等性，
                    // 所以每铸一件会重报一行（那正是"还差多少"在变），
                    // 而同一帧循环里只报一次。
                    if burn_reported.as_ref() != Some(&e) {
                        println!("▶ TOG_AUTO_FORGE：助燃（等）：{e} —— 攒够就换成装，不折香火");
                        *burn_reported = Some(e);
                    }
                    return;
                }
                Err(e) => {
                    if burn_reported.as_ref() != Some(&e) {
                        println!("▶ TOG_AUTO_FORGE：助燃（换不出）：{e} —— 这一房改折香火");
                        *burn_reported = Some(e);
                    }
                }
            }
        }
        match session
            .run
            .ignite(flame.ember_per_ignite, flame.ember_to_faith)
        {
            Ignite::Flame { left, cap } => println!("▶ TOG_AUTO_FORGE：添薪 · 神火 {left}/{cap}"),
            Ignite::Faith { gained, level } => {
                println!("▶ TOG_AUTO_FORGE：添薪 · 火已满，折 {gained} 香火（全队 +{level} 级）")
            }
            Ignite::NotEnough { .. } => {}
        }
    }
}
