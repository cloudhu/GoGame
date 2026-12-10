//! tests —— 路线模型与自动选路的测试。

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

    let spawn = |app: &mut App, slot: MapText| app.world_mut().spawn((Text::new(""), slot)).id();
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
