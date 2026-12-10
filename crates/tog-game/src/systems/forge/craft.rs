//! craft —— 把基础件变成成装：定向铸造、淬炼升阶、助燃、免石铸造。
//!
//! 四条动作共用一条判据：**零失败、不可回退**。所以它们都是"先验后改"，
//! 失败时世界一点都没动。

use super::*;
/// 铸一件：用第一种有货的基础件，铸成**选中神能用的**那件成装。
///
/// 返回 `(提示语, 这一下产了几点薪火)`。
///
/// # 为什么薪火在这里记账，而不是由调用方记
///
/// "铸成了"和"添了柴"是同一个事件的两面。让调用方各自 `add_ember`，
/// 手动路径与 `TOG_AUTO_FORGE` 就有了两个记账点——而漏掉其中一个的症状
/// 是"自动局一整局点不着火、手动局能点"，两边曲线悄悄分开，且不报错。
/// 这正是 `docs/18 §6.15` 里那类"两个读数各掩盖一半事实"的问题。
///
/// 抽成函数是因为它有两个调用方——人按 `F`，和 `TOG_AUTO_FORGE` 的自动路径。
/// 两处各写一遍的话，"自动铸造"和"手动铸造"迟早会铸出不同的东西，
/// 而两边都不会报错。
pub(crate) fn forge_once(
    pool: &mut GearPool,
    forge: &mut Forge,
    roster: &Roster,
    data: &GameData,
    run: &mut Run,
) -> Result<(String, u8), ForgeError> {
    let mi = forge.first_stock().ok_or(ForgeError::NoMaterial)?;
    let mat = &data.config.equipment.materials[mi];
    let targets = data.config.equipment.forge_targets(&mat.id);
    // 优先铸当前选中神能用的那件；没有对应该原型的，取第一件还没铸的。
    //
    // 方向必须由"选中神"决定，不能是"配置顺序第一件"：那样
    // `forge_dirs: 4` 就退化成 1，而"定向铸造"正是这套机制的全部内容。
    let want = roster.gods().get(roster.selected).map(|g| g.proto);
    let pick = targets
        .iter()
        .copied()
        .find(|&i| {
            pool.entries()[i].can_grant()
                && want.is_some_and(|p| pool.entries()[i].cfg.target_proto == p)
        })
        .or_else(|| {
            targets
                .iter()
                .copied()
                .find(|&i| pool.entries()[i].can_grant())
        })
        .ok_or_else(|| ForgeError::AllForged {
            material: mat.name.clone(),
            dirs: targets.len(),
        })?;
    // 这个 clone 是**必要**的，不是多余：下面 `pool.grant` 要可变借用，
    // 而提示语里要用名字。删掉它会卡在借用检查上，然后有人会去改
    // 提示语而不是理解这里的顺序。
    let name = pool.entries()[pick].cfg.name.clone();
    let proto = pool.entries()[pick].cfg.target_proto;

    // **先 grant 再 take。** 顺序反过来的话（先消耗基础件），`grant` 一旦
    // 返回 false，那件基础件就凭空消失了，而玩家只看到"铸造没成"。
    // `grant` 只在"已拥有"或"下标越界"时失败，两者都被上面的 `pick` 排除——
    // 但"被排除"是推理，不是结构。
    if !pool.grant(pick, 1, &data.config.equipment.tiers) {
        return Err(ForgeError::TierRejected { name });
    }
    // `first_stock()` 刚确认过有货，而 `forge` 在这两个调用之间是独占可变借用，
    // 没有第二个修改者——所以 `take` 不可能失败。用 `debug_assert` 而不是
    // 回滚分支：回滚要新加一个 `revoke`，而一个不可达的状态不值得新 API。
    // 注意 `debug_assert!` 的表达式在 release 下**不求值**，所以先赋值再断言。
    let took = forge.take(mi);
    debug_assert!(took, "first_stock() 刚说有货，take 不该失败");
    if !took {
        return Err(ForgeError::NoMaterial);
    }
    forge.forged += 1;
    let ember = add_ember(run, &data.config.rooms.flame, EmberAction::Forge, roster);
    Ok((format!("铸成 {name}（T1 · {}件）", proto.name()), ember))
}

/// 把一次整备动作折成薪火并记进 `Run`。
///
/// `core` 不在函数入参里、而是在这里从阵容算：`ember_core_bonus` 的定义是
/// "场上有一尊核心"，不是"玩家选中了核心"——两者在整备时经常不是同一尊。
pub(crate) fn add_ember(
    run: &mut Run,
    flame: &tog_config::rooms::FlameCfg,
    kind: EmberAction,
    roster: &Roster,
) -> u8 {
    let core = roster.gods().iter().any(|g| g.is_core);
    let gained = flame.ember_for(kind, core);
    run.add_ember(gained);
    gained
}

/// 升一阶：给选中神穿的第一件装备。
///
/// `F` 与自动路径共用。体力价读 `rooms.prep.actions` 里 `tier_up` 那一行，
/// 不写死 1——写死的话，改配置的人会发现"体力扣得和面板上写的不一样"。
/// `pilot` 在场时会把它改成 0（守炉人的 `ReforgeFree`），见下面那段注释。
/// `only = Some(id)` 只给那一尊升（玩家按 `T` 时的语义）；
/// `None` 则挑**第一个身上有装备**的（自动路径的语义）。
///
/// # 为什么要这个参数
///
/// 自动路径里"选中的是哪尊"是 `auto_deploy` 布的最后一尊，
/// 而 `TOG_AUTO_EQUIP` 的三件是分给"穿得最少的那几尊"——两者经常不是同一尊。
/// 只看 `selected` 的话，自动路径会一直回报"这尊身上还没有装备"，
/// 于是淬炼石攒到 500 也一件都升不上去，而日志上看不出为什么
/// （2026-12-03 实机第一局就是这样：三件都铸了、一次升阶都没有）。
// 8 个形参越了 clippy 的阈值（7）。这里不合并成结构体：八个参数里
// 五个是**互不相干**的可变资源（装备池、铸造台、体力、局、阵容），
// 打包只会多一层要单独维护的借用样板，而借用检查仍然要逐个可变借用。
#[allow(clippy::too_many_arguments)]
pub(crate) fn upgrade_once(
    pool: &mut GearPool,
    forge: &mut Forge,
    roster: &Roster,
    data: &GameData,
    pilot: &crate::pilot::Pilot,
    stamina: &mut Stamina,
    run: &mut Run,
    only: Option<u32>,
) -> Result<(String, u8), ForgeError> {
    let god = match only {
        Some(id) => roster
            .gods()
            .iter()
            .find(|g| g.id == id)
            .ok_or(ForgeError::NotDeployed)?,
        // `first_worn_on` 而不是 `worn_on(..).is_empty()`：这个分支每帧为全队
        // 每一尊各问一次"有没有"，而 `worn_on` 会为每一尊收集一个 `Vec`
        // 再把它丢掉。见 `GearPool::first_worn_on`。
        None => roster
            .gods()
            .iter()
            .find(|g| pool.first_worn_on(g.id).is_some())
            .ok_or(ForgeError::NoGodEquipped)?,
    };
    let god_id = god.id;
    let idx = pool
        .first_worn_on(god_id)
        .ok_or_else(|| ForgeError::NoGearOnGod(god.name.clone()))?;
    let tier = pool.entries()[idx].tier;
    let name = pool.entries()[idx].cfg.name.clone();
    let cost = data
        .config
        .equipment
        .upgrade_cost(tier)
        .ok_or_else(|| ForgeError::MaxTier {
            name: name.clone(),
            tier,
        })?;
    if forge.stones < cost {
        return Err(ForgeError::NotEnoughStones {
            name,
            next: tier + 1,
            need: cost,
            have: forge.stones,
        });
    }
    // 淬炼价过棋手：守炉人的全部收益就是"这一步不花体力"（`docs/16 §3`）。
    //
    // 这一条以前不存在，于是 `ReforgeFree` 从 S0 起就写在配置里、
    // 却从来没有被任何代码读过——守炉人只付了 `StaminaStart(-4)`，
    // 一分钱收益都没拿到。判据收在 `upgrade_once` 里而不是两个调用点各算一次：
    // 手动按 `T` 与 `TOG_AUTO_FORGE` 走的是同一笔账，分开算迟早分叉，
    // 而分叉的症状是"自动局淬炼免费、手动局收费"。
    //
    // 免费时**直接是 0**，不是"跳过检查"：下面的 `stamina.current < 0`
    // 恒为假，于是免费这条路连余额都不读——这正是"不消耗体力"该有的形状。
    let cost_stamina = if pilot.reforge_free(&data.config) {
        0
    } else {
        data.config
            .rooms
            .prep
            .actions
            .iter()
            .find(|a| a.id == "tier_up")
            .map_or(1, |a| u32::from(a.cost))
    };
    if stamina.current < cost_stamina {
        return Err(ForgeError::NotEnoughStamina {
            need: cost_stamina,
            have: stamina.current,
        });
    }

    // **先升阶，成功了再扣。** 上一版是反过来的：先 `stones -= cost` 与
    // `stamina -= cost`，再 `match raise_tier { None => 报"升不上去" }`。
    // 那个分支今天不可达（价格查得到隐含 `tier < max`），但它意味着
    // "付了钱、没升阶、日志说升不上去"——读起来像玩家自己没满足条件。
    // 把扣款放在成功之后，这个状态在结构上写不出来。
    let max = data.config.equipment.max_tier();
    let now = pool
        .raise_tier(idx, max, &data.config.equipment.tiers)
        .ok_or_else(|| ForgeError::TierRejected { name: name.clone() })?;
    forge.stones -= cost;
    stamina.current -= cost_stamina;
    let ember = add_ember(run, &data.config.rooms.flame, EmberAction::TierUp, roster);
    Ok((format!("{name} 升到 T{now}（花 {cost} 淬炼石）"), ember))
}

/// 助燃：把薪火烧成**一件成装**（免基础件、免体力、一房一次）。
///
/// # 它补的是回路缺失的那条边
///
/// 薪火之前的流水线是单向的：整备 → 薪火 → 神火 → 重打 → 整备。
/// 这条边只回答"打不过时还有没有得退"，不回答"打之前要不要变强"。
/// 于是玩家攒到上限之后只剩一个出口（240 香火），而那个出口
/// 明显比"留着火"差——它不是一个选择，是一个收据。
///
/// 助燃把同一笔薪火接到**整备**上：6 点柴 → 一件成装。
/// 两个出口的代价可比（6 比 5），收益不可比（永久一件 vs 一次重打），
/// 所以答案取决于"这一房我需不需要保险"——那正是决策。
///
/// # 为什么需要核心
///
/// 核心是这套机制的炉心（`docs/18 §6.17`：整备喂养核心、核心放大收益）。
/// 加一条"炉心必须在场"，核心才不只是 +1 薪火的被动件，而是一个
/// 位置决策：把它换下去，薪火线就只剩一半。
///
/// # 为什么先给件、后扣柴
///
/// 与 [`forge_once`] 同一条理由：先扣后给，`grant` 一失败就是"付了柴、
/// 没拿到件"。这里的 `grant` 只可能在"已拥有/下标越界"时失败，
/// 而两者都被上面的 `find` 排除——但"被排除"是推理，不是结构。
/// 反过来，扣柴那一步同样不该失败（刚查过 `ember >= cost`），
/// 所以它失败时**退柴**，让"付了没拿到"这个状态在两边都不成立。
pub(crate) fn forge_free(
    pool: &mut GearPool,
    forge: &mut Forge,
    roster: &Roster,
    data: &GameData,
    run: &mut Run,
) -> Result<String, ForgeError> {
    let flame = &data.config.rooms.flame;
    // 炉心：场上任意一尊 `role: Core` 上阵。与 `add_ember` 读同一个字段——
    // 两处各查一次配置的话，"薪火加成认核心、助燃不认"这种分叉不会报错。
    if !roster.gods().iter().any(|g| g.is_core) {
        return Err(ForgeError::NoCore);
    }
    let god = roster
        .gods()
        .get(roster.selected)
        .ok_or(ForgeError::NotDeployed)?;
    let want = god.proto;
    let proto_name = want.name().to_string();

    // 一房一炉。房号从 `Run` 的当前波次来，不从 `Forge` 另存一份——
    // 重打是同一房（不该重置），换房才重新点得着，这个语义由 `Run` 定义。
    let room = run.current().map(|w| w.room);
    if let Some(r) = room
        && forge.burned_rooms.contains(&r)
    {
        return Err(ForgeError::BurnedThisRoom { room: r });
    }

    if run.ember() < flame.ember_per_burn {
        return Err(ForgeError::NotEnoughEmber {
            have: run.ember(),
            need: flame.ember_per_burn,
        });
    }
    // 定向：只出选中神这个原型的件。与 `forge_once` 的方向规则同源，
    // 不另写一份"随便挑一件"——那会让助燃铸出玩家穿不上的东西。
    let (pick, name) = pool
        .entries()
        .iter()
        .enumerate()
        .find(|(_, e)| e.can_grant() && e.cfg.target_proto == want)
        .map(|(i, e)| (i, e.cfg.name.clone()))
        .ok_or_else(|| ForgeError::FreeAllForged {
            proto: proto_name.clone(),
        })?;

    if !pool.grant(pick, 1, &data.config.equipment.tiers) {
        return Err(ForgeError::TierRejected { name });
    }
    // 扣柴。失败只可能是"刚才那一查之后薪火被别处花掉了"，
    // 而这一整段是单线程、中间没有任何 `Run` 的写入者——
    // 所以它不该发生；真发生了就把件留下、柴退回去，宁可白送也不能收钱不出货。
    if let tog_core::run::EmberSpend::Spent { .. } = run.spend_ember(flame.ember_per_burn) {
        forge.forged += 1;
        if let Some(r) = room {
            forge.burned_rooms.push(r);
        }
        Ok(format!("助燃 · 铸成 {name}（T1 · {proto_name}件）"))
    } else {
        // 退件：把刚 grant 的那件标回未拥有。走 `GearPool::revoke`
        // 而不是在这里改字段——库存的"拥有/穿戴/阶位"三者是一组不变量，
        // 在消费方各改一半，下一次就会有人只改其中两个。
        let _ = pool.revoke(pick, &data.config.equipment.tiers);
        Err(ForgeError::NotEnoughEmber {
            have: run.ember(),
            need: flame.ember_per_burn,
        })
    }
}
