//! 开发期开关：**一个进程内只读一次环境变量**。
//!
//! # 为什么要有这个模块
//!
//! `std::env::var` 会锁住进程的环境表并分配一个 `String`。原先这些开关
//! 直接写在系统里，而其中四个系统每帧都在跑：
//!
//! | 系统 | 每帧读几次 |
//! |---|---|
//! | `auto_advance` | 2（`TOG_AUTOFLOW` + `TOG_AUTOPLAY`） |
//! | `auto_deploy` | 2（`TOG_AUTO_DEPLOY` + `TOG_AUTO_DEPLOY_MAX`） |
//! | `probe_ui` | 1 |
//! | `pick_talent_keys` | 1–3 |
//!
//! 于是"读一个布尔"变成每秒几百次加锁与分配，而它们在整个进程生命周期里
//! 不会变——仓库里没有任何一处调用 `set_var`。读一次就够了。
//!
//! 不各写一个局部 `static`：同一个名字散在四个文件里，下一个人改开关时
//! 只会改到他顺手看到的那一个。
//!
//! # 什么**不**放进来
//!
//! `Startup` / `build` 阶段读一次的开关（`TOG_SHOP`、`TOG_CAPTURE`、
//! `TOG_DEMO_LEVELS`…）留在原地：它们本来就不在热路径上，搬过来只是
//! 把"这里读环境变量"这件事挪远了一层。
//!
//! 唯一的例外是 [`Flags::dev_session`]：它读的正是上面那几个开关，
//! 但**不改变**它们的归属——那几个系统照旧自己读自己的，这里只是
//! 把"这一局到底是谁的局"汇总成一个判据，供调试面板使用。
//! 汇总必须只有一处，否则面板的判断和实际跑起来的东西会各说各话。

use std::sync::LazyLock;

/// 全部开关的快照。
#[derive(Debug)]
pub struct Flags {
    /// `TOG_AUTOFLOW`：结算页自动回到整备。
    pub autoflow: bool,
    /// `TOG_AUTOPLAY`：整备页自动开战（配合 `autoflow` 能连打一局）。
    pub autoplay: bool,
    /// `TOG_AUTO_RESTART`：结束态自动重开（`R` 的替身，供无人值守用）。
    pub auto_restart: bool,
    /// `TOG_AUTO_PICK=<n>`：自动路径在**地图**上选第 n 条路（从 0 起，默认 0）。
    ///
    /// # 为什么需要一个下标而不是"自动选第一条就行"
    ///
    /// 三幕的门位次里，第一条永远是战斗房、第二条是事件/商店房。
    /// 只走第一条的话，"**绕开一场硬仗换一笔资源**"这条唯一的路径
    /// 在自动路径上等于不存在——而它恰恰是这张地图要回答的问题。
    /// 顺带：非战斗房的结算（不进战斗、直接进账、留在图上）也只有
    /// 这条路径能跑到。
    ///
    /// 越界按**最后一条**处理，不是"什么都不做"：固定位次只有一条路，
    /// 写 `TOG_AUTO_PICK=1` 在那里静默卡死，症状是"窗口不动了"。
    pub auto_pick: Option<usize>,
    /// `TOG_MAP_DWELL=<秒>`：地图在自动路径上停多久（默认 0.8）。
    ///
    /// 存在的唯一理由是截图：0.8 秒的窗口靠运气撞，而这张面板的排版
    /// （两行选项、概览圈、血与火）只能用眼睛验。拉长到 5 秒，
    /// `TOG_CAPTURE` 就能稳稳拍到它。
    pub map_dwell: Option<f32>,
    /// `TOG_AUTO_TALENT`：三选一自动选第一张。
    ///
    /// 下面两条无人值守路径也包含在内：不自动选完，`flow_hotkeys` 会一直被
    /// 三选一锁着，`TOG_AUTOPLAY` 看起来就像"卡在面板上"。
    pub auto_talent: bool,
    /// `TOG_UI_DEBUG`：打印每个文字块的盒子高与文字高。
    pub ui_debug: bool,
    /// `TOG_TALENT_BOOK`：进入整备页时自动打开「棋手天赋」面板，只用于截图。
    ///
    /// 与 `TOG_INTRO` 同一条理由：面板默认收起，`TOG_CAPTURE` 只能撞到
    /// 一张空棋盘。要验的是"已解锁列表与解锁路径排得对不对"，
    /// 而那个画面只能由这条开关稳定地摆出来。
    pub talent_book: bool,
    /// `TOG_VFX_HOLD`：把闪光与粒子的停留时间拉长 8 倍，只用于截图。
    ///
    /// # 为什么需要它
    ///
    /// 一次受击的闪光只活 0.15～0.24 秒，而 `TOG_CAPTURE` 只截一张。
    /// "光球多大、是什么颜色"是这一轮唯一的验收点，靠运气撞帧等于没验。
    ///
    /// 它**只**改表现时长，不改任何规则或尺寸参数——
    /// 若为了截图把半径调大，拍到的就不是实机画面了。
    pub vfx_hold: bool,
    /// `TOG_AUTO_DEPLOY`：整备页每 0.6 秒按原型排位布一张（坦克前排、其余后排）。
    pub auto_deploy: bool,
    /// `TOG_AUTO_DEPLOY_MAX=n`：自动布阵最多布到 n 尊。
    ///
    /// 用来量"少布阵"这条真实的失败路径——它是唯一能自动制造一场败仗的手段。
    pub auto_deploy_max: Option<usize>,
    /// `TOG_AUTO_EQUIP=n`：整备页把全队补到 n 件（每神 `per_god` 槽封顶）。
    ///
    /// 注意 `n` 是**全队**件数，不是每神件数：`docs/04` 的一局预算就是三件。
    /// 「每神三槽」是规则，`n` 只是"自动路径铺几件"的旋钮——
    /// 玩家手穿不走这条，所以 n 写多少都不会越过三槽。
    /// 解析失败按 0（不启用）——写坏了就什么都不做，比"按 1 件"更难被误读成
    /// "这条开关生效了"。
    pub auto_equip: usize,
    /// `TOG_GEAR_ALL`：开局把 20 件全部标为已拥有。
    ///
    /// # 为什么需要它，而它为什么不是"作弊键"
    ///
    /// 装备线接通之前，`TOG_AUTO_EQUIP=3` 的对照实验（"裸装 vs 三件"）
    /// 是可跑的——因为库存本来就是满的。接通之后库存归零，
    /// 于是那条对照实验**在自动路径上跑不出来了**：无人值守的一局
    /// 要到第 1 房打完才有第一件基础件，而战斗早已开始。
    ///
    /// 这个开关把"装备从哪来"这一步短路掉，让那个对照实验仍然成立。
    /// 它与 `TOG_AUTO_EQUIP` 是一对：后者说"穿几件"，前者说"有没有货"。
    pub gear_all: bool,
    /// `TOG_AUTO_FORGE`：整备页自动铸造（`F`）与自动升阶（`T`）。
    ///
    /// # 为什么这个开关是必需品，不是便利
    ///
    /// 装备零入口能躺那么久，直接原因是**没有一条能自动跑的验证路径**——
    /// `G` 是键盘、`TOG_SIM_INPUT` 只能合成鼠标事件，于是"穿上装备"这件事
    /// 从来没人自动验证过，而它恰恰是唯一能证明"20 件真的进了游戏"的东西。
    ///
    /// 装备线接通之后同样的风险换了个位置：铸造是 `F`、升阶是 `T`，
    /// 两个都是键盘。没有这个开关，"第一局到底能不能靠掉落+铸造通关"
    /// 就只能靠人手点一遍，而人手点的那一遍不会留下可 diff 的日志。
    pub auto_forge: bool,
    /// `TOG_START_SEED=<u64>`：固定起手装备牌的随机种子（十进制或 `0x` 十六进制）。
    ///
    /// 默认从系统熵取种子，于是每次启动、每次重开的起手装备牌都不同——
    /// 这正是"随机一张装备牌"的字面要求。但截图与量具需要在两次运行之间
    /// 对账：设了它以后，第 N 次发牌始终是同一件，画面才可 diff。
    /// 解析失败按"没设"处理（走熵），而不是退回一个写死的牌——
    /// 那会让一个手滑的开关值重新制造"永远冰心"的旧问题。
    pub start_seed: Option<u64>,
    /// `TOG_EXPORT_PARTY=<path>`：每次开战把**装配好的双方单位**写成对账文件。
    ///
    /// 存在的理由见 `tog_config::party`：量具与实机各自装配一遍，
    /// 就会得到"同一个总战力、不同的形状"，而那种分歧无法归因到任何一处。
    /// 这个开关让量具直接吃实机的单位，于是只剩下引擎一条差异。
    ///
    /// 每场战斗覆盖同一个文件：无人值守跑一局之后，文件里是**最后一战**
    /// （通常是止步的那一场），而那正是要查的对象。
    pub export_party: Option<String>,
    /// 开发者模式：这一局是"我自己坐在键盘前调东西"的那一局。
    ///
    /// # 为什么它没有自己的环境变量
    ///
    /// 加一个 `TOG_DEV=1` 就等于加一个**可以和别人打架**的开关：设了
    /// `TOG_DEV=1` 又设了 `TOG_CAPTURE`，谁是真理？推导没有这个问题——
    /// 外部目的一律优先，因为"这张图要给别人看"比"我在调东西"更硬。
    ///
    /// 判据见 [`is_developer_session`]：release 构建、演示形态、截图、
    /// 无人值守，四者任一成立就不是开发者模式。
    ///
    /// 唯一的消费者是调试面板（`delegates/inspector.rs`）：它只在开发者
    /// 模式下默认展开，其余模式下**根本不挂载**——不是"打开但收起来"，
    /// 是连 egui 那一趟 pass 都不跑。
    pub dev_session: bool,
    /// `TOG_INSPECTOR`：**强制**挂载并展开调试面板，压过 [`dev_session`]。
    ///
    /// 存在的场合是"面板本身就是被拍的对象"：给面板拍一张图必然同时是
    /// `TOG_CAPTURE`（于是不是开发者模式），而那张图恰恰要拍到面板。
    ///
    /// 它进这张表而不是留在面板里，理由和 `dev_session` 一样：启动日志
    /// （`main::report_mode`）与面板自己都要读它。留在面板里的话，
    /// 面板说"我挂载了"而日志说"不挂载"，两句里必有一句是假的。
    pub force_inspector: bool,
}

/// 判定 [`is_developer_session`] 的四个输入。
///
/// 单独抽成结构体而不是在函数里直接读环境变量，是为了能单测：真实环境
/// 变量在一个进程里只有一个值，而这张表要钉的组合有十六种，其中三种
/// "不是开发者模式"的理由各不相同——一条断言钉不住。
#[derive(Debug, Clone, Copy)]
pub struct SessionInputs {
    /// `cfg!(debug_assertions)`：release 构建是发给玩家的那个二进制。
    ///
    /// 这一条最容易被忽略：`--features inspector` 只说明"面板编进来了"，
    /// 不说明"这一次该显示"。把面板打进 release，等于给玩家发一个
    /// 按 F1 就能看穿全部实体与资源的游戏。
    pub debug_build: bool,
    /// `TOG_DEMO_*`：把一局摆成演示形态（等级、棋手、手牌）。
    pub staged: bool,
    /// `TOG_CAPTURE`：这一局只为一帧画面。
    pub capture: bool,
    /// `TOG_AUTOPLAY` / `TOG_SIM_INPUT` / `TOG_AUTO_RESTART`：没人坐在键盘前。
    pub unattended: bool,
}

/// 开发者模式 = debug 构建 + 没有外部目的。
///
/// # 为什么"外部目的"这一栏里没有 `TOG_AUTO_DEPLOY` / `TOG_AUTOBATTLE`
///
/// 这两个只是**省掉手点**：`TOG_AUTO_DEPLOY` 让整备页自己布阵，
/// `TOG_AUTOBATTLE` 跳过整备直接开打——但人都还在看，而且看的时候
/// 往往正需要面板（调战斗数值就是在这个场景下发生的）。
///
/// 进这一栏的是"这一局不是给我看的"：摆成演示形态给人演示、拍一张图、
/// 或者整局自己跑完没人盯。判据是**有没有人在看**，不是"有没有自动成分"。
pub fn is_developer_session(inputs: SessionInputs) -> bool {
    inputs.debug_build && !inputs.staged && !inputs.capture && !inputs.unattended
}

static FLAGS: LazyLock<Flags> = LazyLock::new(|| {
    let on = |name: &str| std::env::var(name).is_ok();
    let autoplay = on("TOG_AUTOPLAY");
    let auto_restart = on("TOG_AUTO_RESTART");
    Flags {
        autoflow: on("TOG_AUTOFLOW"),
        autoplay,
        auto_restart,
        auto_pick: std::env::var("TOG_AUTO_PICK")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok()),
        map_dwell: std::env::var("TOG_MAP_DWELL")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            // 0 或负数按默认处理：0 会让自动路径在地图上"一帧都看不见"，
            // 那不是"更快"，是"这条路根本没法被观察到"。
            .filter(|s| *s > 0.0),
        // 无人值守的两条路径也必须自动选天赋，否则它们会卡在三选一上：
        // `pick_talent_keys` 不选完，`flow_hotkeys` 就一直被锁着。
        auto_talent: on("TOG_AUTO_TALENT") || autoplay || on("TOG_SIM_INPUT"),
        ui_debug: on("TOG_UI_DEBUG"),
        talent_book: on("TOG_TALENT_BOOK"),
        vfx_hold: on("TOG_VFX_HOLD"),
        auto_deploy: on("TOG_AUTO_DEPLOY"),
        // 解析失败按"不设上限"处理，与原来的 `unwrap_or(usize::MAX)` 等价。
        auto_deploy_max: std::env::var("TOG_AUTO_DEPLOY_MAX")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok()),
        auto_equip: std::env::var("TOG_AUTO_EQUIP")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(0),
        gear_all: on("TOG_GEAR_ALL"),
        auto_forge: on("TOG_AUTO_FORGE"),
        start_seed: std::env::var("TOG_START_SEED").ok().and_then(|s| {
            let s = s.trim();
            if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                u64::from_str_radix(hex, 16).ok()
            } else {
                s.parse::<u64>().ok()
            }
        }),
        // 空串按"没设"处理：`TOG_EXPORT_PARTY=` 这种写法（脚本里删值没删键）
        // 若当成路径，会写出一个名为空串的文件——在 Windows 上是一个报错，
        // 在别的平台上可能被解释成当前目录。
        export_party: std::env::var("TOG_EXPORT_PARTY")
            .ok()
            .filter(|s| !s.trim().is_empty()),
        // 推导值放在最后：它读的是上面那些开关，不是又一个新开关。
        //
        // `TOG_DEMO_PILOT_LV` 与 `TOG_DEMO_PILOT` 分开列而不是"有 TOG_DEMO_
        // 前缀就算"：环境变量没有前缀匹配这回事，写死的名单才能被读的人
        // 一眼核完。漏一个的代价是"演示时面板还占着屏幕"。
        dev_session: is_developer_session(SessionInputs {
            debug_build: cfg!(debug_assertions),
            staged: on("TOG_DEMO_LEVELS")
                || on("TOG_DEMO_PILOT")
                || on("TOG_DEMO_PILOT_LV")
                || on("TOG_DEMO_HAND"),
            capture: on("TOG_CAPTURE"),
            unattended: autoplay || on("TOG_SIM_INPUT") || auto_restart,
        }),
        force_inspector: on("TOG_INSPECTOR"),
    }
});

/// 取开关快照（首次调用时读环境变量，之后是一个只读静态）。
#[must_use]
pub fn get() -> &'static Flags {
    &FLAGS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 反复取必须是同一个地址：这条钉的是"只读一次"，
    /// 而不是某一次读到的值——值取决于运行测试时的环境。
    #[test]
    fn 开关只读一次() {
        let a: *const Flags = get();
        let b: *const Flags = get();
        assert!(std::ptr::eq(a, b), "每次调用都重新读了环境变量");
    }

    /// 干净的一次 debug 运行就是开发者模式。
    ///
    /// 这是**唯一**该让面板默认展开的组合，所以它单独一条。
    #[test]
    fn 干净的_debug_运行是开发者模式() {
        assert!(is_developer_session(SessionInputs {
            debug_build: true,
            staged: false,
            capture: false,
            unattended: false,
        }));
    }

    /// 其余三种"有外部目的"的运行各自一条，不许被合并成一条。
    ///
    /// 合并成 `assert!(!a && !b && !c)` 的话，将来某个条件被写坏成
    /// 恒真，另外两条仍会通过，而失败信息只会说"false 不成立"。
    #[test]
    fn 演示形态不是开发者模式() {
        assert!(!is_developer_session(SessionInputs {
            debug_build: true,
            staged: true,
            capture: false,
            unattended: false,
        }));
    }

    #[test]
    fn 截图不是开发者模式() {
        assert!(!is_developer_session(SessionInputs {
            debug_build: true,
            staged: false,
            capture: true,
            unattended: false,
        }));
    }

    #[test]
    fn 无人值守不是开发者模式() {
        assert!(!is_developer_session(SessionInputs {
            debug_build: true,
            staged: false,
            capture: false,
            unattended: true,
        }));
    }

    /// release 构建永远不是：`--features inspector` 只说明面板编进来了。
    ///
    /// 这条断言的价值在**发布**那一刻：面板进了 release 二进制，玩家按
    /// 一下 F1 就能看穿全部实体与资源。它必须由构建属性挡住，而不是
    /// 靠"记得别开那个 feature"。
    #[test]
    fn release_构建永远不是开发者模式() {
        for (staged, capture, unattended) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            assert!(
                !is_developer_session(SessionInputs {
                    debug_build: false,
                    staged,
                    capture,
                    unattended,
                }),
                "release 构建被判成了开发者模式（staged={staged} capture={capture} \
                 unattended={unattended}）"
            );
        }
    }
}
