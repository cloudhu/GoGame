//! 演示阵容（`TOG_DEMO_LEVELS`）怎么铺。
//!
//! 这是**整个模块唯一读演示态**的地方：`Roster::demo_pinned` 问一次环境变量，
//! 装配按它决定铺不铺满、容量钉不钉住。别处（每帧的 `sync_roster_capacity`）
//! 只读 `Roster::pinned_capacity`，不再问第二次。
//!
//! 演示阵是**装配脚本**，不是运行时分支：它产出的是与试玩态**同一种** `Roster`，
//! 只有一个 `pinned` 位不同。所以它住在独立文件里，而不是在 `Roster` 的方法里
//! 到处 `if 演示态 { ... }`——那正是「同一个量两个实现」那类缺陷的温床。

use tog_config::Config;
use tog_config::combat::ProtoKeyCfg;

use super::{GodEntry, PantheonView, ROSTER_SEATS, Roster};

/// 演示阵容取哪一行。
///
/// 【S1】从"三系各取 Core + Support（3+3）"改成**整行 6 尊**（金）。
/// 理由是这一版的骨架要展示的东西变了：
///   · 五行羁绊有三档（3/5/7），而 3 个不同行各 2 尊**永远凑不出第一档**；
///   · 金行恰好六原型各一，演示阵就能同时展示"六种形状"与"羁绊 5 人档"。
/// 代价是看不到别的行——那属于 S2（108 入池）之后再做混编演示。
const ROSTER_PANTHEONS: [&str; 1] = ["Metal"];

impl Roster {
    /// 这一局是不是**演示阵容**（`TOG_DEMO_LEVELS`）。
    ///
    /// 只有两处需要问它：装配（决定铺不铺满、容量钉不钉住）与启动横幅
    /// （决定"人口上限"报哪个数）。两者都往下走 [`Roster::capacity_for`]，
    /// 所以判据本身仍然只有一份。
    #[must_use]
    pub fn demo_pinned() -> bool {
        std::env::var("TOG_DEMO_LEVELS").is_ok()
    }

    /// 按配置生成初始阵容。
    ///
    /// # 为什么开局是空棋盘
    /// 试玩版的第一分钟必须是玩家自己的决定：手里三张牌、棋盘空着、人口 3——
    /// "先上谁、站哪儿"是他要回答的第一个问题。原来的做法是系统先摆好三尊
    /// （`START_SEATS`），开局即满员，玩家能做的只剩"双击同名卡"：
    /// 布阵这一步被系统替他做完了，而他连"这里本来可以摆"都不知道。
    ///
    /// 卡不放进 `Roster`：起手卡组归手牌（`cards::init_cards`），
    /// 阵容只管"已经站在场上的"。两处各放一份就有两份真相，
    /// 而"手牌少了一张却没人说明"这类问题最难查。
    ///
    /// `TOG_DEMO_LEVELS` 下仍铺满六个阵位：那套开关的用途是
    /// "一张截图对比全部质变档位"，空棋盘会让它什么都拍不到。
    /// 这是唯一一处演示路径与试玩路径分叉的地方。
    ///
    /// # Panics
    /// 演示态下配置缺少三系阵营之一时 panic。这是启动期不变量：
    /// `Config::validate` 已保证 8 个阵营且各有 Core，走到这里缺失只可能是
    /// 有人改了 `ROSTER_PANTHEONS` 而没改配置。
    ///
    /// # 为什么棋手要从外面传进来
    /// 本函数以前自己 `Pilot::from_config(config)` 造一个**用完即弃**的棋手，
    /// 只为读一次 `deploy_cap`。那时 `Pilot` 资源在 `PreStartup` 由
    /// `init_cards` 插入，与 `build_roster` 同处一个调度、**没有先后约束**，
    /// 于是造第二个是最省事的写法。代价是同一帧里可能存在两个棋手：
    /// 一个给了容量、一个是之后真正的那个，而它们各自读过环境变量。
    /// 现在 `Pilot` 由 `main` 在构建 App 时插入（早于一切系统），
    /// 这里只借它一次。
    #[must_use]
    pub fn from_config(config: &Config, pilot: &crate::pilot::Pilot) -> Self {
        let demo = Self::demo_pinned();

        // 人口上限 = `Roster::capacity_for`——**唯一真源**。
        //
        // 以前这里自己算一遍（`min(等级表, max_deployed)`），于是"容量"有两个实现：
        // 装配时一份、升级时另一份，而两份都不认识天赋与铭文的修正。
        // 现在两边都调同一个函数，修正加进去之后不会出现"升级时涨了、重开又没了"。
        //
        // 演示态**钉住**：装配时按阵位数定下来，之后 `sync_roster_capacity`
        // 不再动它。曾经这里给的是几何上限（32），而同步那边按棋手等级压回 3，
        // 于是开局第一帧面板就写着「全队 6/3」（2026-12-09 用户报的"超过人口限制"）。
        let capacity = Self::capacity_for(config, pilot, demo);

        let mut roster = Self::new(capacity, demo);
        if demo {
            for ((name, pantheon, proto, rank, art), (row, col)) in
                demo_picks(config).into_iter().zip(ROSTER_SEATS)
            {
                // `demo_picks` 每行的第一尊就是 `god_by_role("Core")` 挑出来的，
                // 但这里仍按名字查一次配置：让"谁是核心"只有 `role` 一个真源，
                // 而不是"第一尊"这种只在这一个循环里成立的约定。
                let cfg = config
                    .factions
                    .pantheons
                    .iter()
                    .flat_map(|p| p.gods.iter())
                    .find(|g| g.name == name);
                let is_core = cfg.is_some_and(|g| g.role == "Core");
                roster.deploy(GodEntry {
                    id: 0,
                    name,
                    pantheon,
                    proto,
                    level: 1,
                    merges: 0,
                    awake: false,
                    rank,
                    art,
                    row,
                    col,
                    is_core,
                });
            }
        }
        roster
    }
}

/// 演示态的六尊：本行 Core + 其余五个原型各取一尊，按 [`ROSTER_SEATS`] 的楔形排开。
///
/// 阶位一起带上：合成的材料判定要看它（`MergeKey` 的三要素之一），
/// 而这张表已经是"这套阵容的身份表"，再单开一份映射迟早会漂。
///
/// # 为什么不再是"整行全上"
///
/// S1 那一行恰好 6 尊，`for god in pantheon.gods()` 与 6 个座位正好对齐。
/// S2 起一行 21 尊，同一个循环会产出 21 条，再与 `ROSTER_SEATS` 做 `zip`
/// ——`zip` 是**静默截断**的，多出来的 15 尊不会报错，只会没人知道它们被丢了。
/// 而"演示阵是不是六种形状"这件事，从此没有任何东西在保证。
///
/// 现在的取法把那个保证写回代码：Core 先占一席，剩下五席按
/// [`ProtoKeyCfg::ALL`] 逐原型取**本行最低阶**的一尊。
/// 取最低阶而不是最高阶，是因为演示阵代表的是开局那几回合的真实样子，
/// 而不是满级后的样子——拿五阶开局会让第一次看见这个界面的人误判节奏。
fn demo_picks(config: &Config) -> Vec<(String, PantheonView, ProtoKeyCfg, u8, tog_core::Art)> {
    let mut picks: Vec<(String, PantheonView, ProtoKeyCfg, u8, tog_core::Art)> = Vec::new();
    for id in ROSTER_PANTHEONS {
        let pantheon = config
            .factions
            .pantheons
            .iter()
            .find(|p| p.id == id)
            .unwrap_or_else(|| panic!("配置缺少行 {id}（检查 ROSTER_PANTHEONS 与 factions.ron）"));
        let core = pantheon
            .god_by_role("Core")
            .unwrap_or_else(|| panic!("行 {id} 没有 Core（check_factions 已验）"));
        picks.push((
            core.name.clone(),
            PantheonView::new(pantheon),
            core.proto,
            core.rank,
            core.art.to_art(),
        ));
        for proto in ProtoKeyCfg::ALL {
            if proto == core.proto {
                continue;
            }
            let Some(god) = pantheon
                .gods
                .iter()
                .filter(|g| g.proto == proto)
                .min_by_key(|g| g.rank)
            else {
                continue; // check_factions 已保证每行六原型各有一尊
            };
            picks.push((
                god.name.clone(),
                PantheonView::new(pantheon),
                god.proto,
                god.rank,
                god.art.to_art(),
            ));
        }
    }
    assert!(
        picks.len() <= ROSTER_SEATS.len(),
        "演示阵产出 {} 尊，超过 {} 个座位——zip 会静默丢掉多出来的",
        picks.len(),
        ROSTER_SEATS.len()
    );
    picks
}
