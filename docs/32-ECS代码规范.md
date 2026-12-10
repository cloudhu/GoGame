# 32 · ECS 代码规范与目录重构

> 2026-12-09。本轮把 28 个模块从 `src/` 平铺改为五层目录，并把角色生命周期
> 做成第一个完整的 ECS 样板。**行为不变**，闸门全绿。
>
> 这不是一次"重写"：3.1 万行、`cards.rs` 6024 行、`board.rs` 2065 行，
> 一次性重写会把"编译通过"与"玩法没坏"两件事混在一起，出问题时无法归因。
> 采用**绞杀式迁移**：先搬文件、再抽组件、最后换系统，每一步都能单独回滚。

---

## 1. 为什么要改

改之前的三个具体症状，不是"代码不好看"：

1. **找一个系统要翻 6000 行**。商店、手牌、卡面、拖拽、棋手升级、天赋册
   全在 `cards.rs` 里，改"刷新候选"要先滚过两千行 UI。
2. **实体的状态散在三个地方**。`GodRoot` 只有 `id`；"是否阵亡"在
   `BattleSession.battle.units[].alive`；"倒下动画播到第几秒"在 `DeadGod`。
   三者没有共同的类型约束，写错一处只会表现为"偶尔有人躺着还能打"。
3. **新组件无处可放**。想加一个"嘲讽"状态，只能继续往 `board.rs` 里塞，
   而它既不是生成逻辑、也不是每帧系统——没有一层负责"这个实体现在是什么"。

---

## 2. 分层：为什么没有 `entities/`

ECS 的实体是 `Entity(u64)`——**一个编号，不带字段**。区分两尊神的不是
"两个不同的结构体"，而是挂在同一个编号上的**组件组合**。所以"实体层"
这个说法本身就是误解：`entities/` 里从来没有实体，只有 `#[derive(Resource)]`
和它们内部的值对象。

拆之前那三份文件正好印证了这一点：`board.rs` 1643 行、`enemy_preview.rs` 958、
`card.rs` 307，每一份都是"Resource + 值对象 + 一堆系统 + 一段 UI 构造"的混合物。
名字说实体，装的却是别的东西——这是最后拆掉的一处错层。

```text
delegates/   外部事件 → 世界内意图（键盘、ESC、调试注入、截图）
     ↓
ui/          资源 → 界面；点击 → 请求（不改规则数据）
     ↓
systems/     每帧推进：读组件/资源，写组件/资源
     ↓
components/  每实体一份：**实体之间的差别全在这里**
resources/   全局唯一一份：Roster / Hand / CardPool / EnemyPreview
```

`components` 与 `resources` 同层，都只依赖 Bevy。唯一的反向引用是
`components::god::spawn_god` 要读 `&GodEntry` / `&BoardShape`——那是
`Roster` 还没实体化的直接后果（§9 债务 1），不是设计。

| 层 | 回答的问题 | 允许做 | 禁止做 |
|---|---|---|---|
| `components/` | 这个实体是什么 | 数据、标记、状态、装配函数 | 每帧逻辑、查询别的实体 |
| `resources/` | 全局现在是什么 | 数据、值对象、纯查询 | 每帧推进、`spawn`、建 UI |
| `systems/` | 它每帧变成什么 | 查询、读写资源、发命令 | 持有跨帧状态、直接建 UI 树 |
| `ui/` | 玩家看到什么 | 建节点、切 `Display`、发请求 | 直接改规则数据（如 `Stamina`） |
| `delegates/` | 外部怎么进来 | 读按键、转发、注入 | 绕过域系统直接改数据 |

`tog-core` 仍然零依赖，`tog-game` 单向依赖它——ECS 分层不改变规则层的位置。

### 2.1 值对象放哪儿

`GodEntry` / `Card` / `EnemyUnit` 既不是组件也不是资源，它们是资源的**行**。
规矩一句话：**数据挂在谁身上，就和谁住一起。**

- 只作为资源字段存在（`GodEntry` 是 `Roster.gods` 的元素）→ 跟资源同文件；
- 同时是组件载荷（`Card` 是 `HeroFace` 的载荷）→ 跟组件同文件。

不另开 `model/` 之类的第六层：那只会把"这个类型到底谁在用"这个问题
从文件系统里抹掉。

---

## 3. 目录现状

```text
crates/tog-game/src/
├── main.rs                  应用装配（插件顺序、兼容别名）
├── data.rs                  配置加载与规则参数包
├── components/              ← 实体之间的差别全在这里
│   ├── god.rs               GodRoot / GodPart / CellTile / March /
│   │                        PrepareState / WarState / DiedState / DeadGod / spawn_god
│   ├── card.rs              Card / GearCard / EffectCard / HandCard（载荷）+
│   │                        CardRoot / InShop / InHand / SlotIndex /
│   │                        HeroFace / GearFace / EffectFace / TrickFace / CardUi
│   └── enemy.rs             EnemyView / EnemyMarker
├── resources/               ← 全局唯一的状态
│   ├── board.rs             Roster / GodEntry / MergeKey / MergeState / MergeBook /
│   │                        BoardShape / GodAssets / PantheonView + 棋盘几何常数
│   ├── card.rs              CardPool / Hand（手牌投影）
│   └── enemy.rs             EnemyPreview / EnemyUnit / FormationShape / PreviewLog
├── systems/
│   ├── board.rs             BoardPlugin：建 Roster / BoardShape / 演示阵容
│   ├── lifecycle.rs         **样板**：状态投影 + 行军 + 阵亡 + 复活
│   ├── card_view.rs         实体 → Hand.slots 单向投影（PostUpdate）
│   ├── enemy_preview.rs     敌情生成：Session + 配置 → EnemyPreview
│   ├── state.rs             AppState / TurnPhase / 战斗推进
│   ├── deploy.rs            布阵与撤回
│   ├── gear.rs / pilot.rs / run.rs / enemy_ai.rs / enemy_pilot.rs
│   ├── route.rs / forge.rs / sale.rs / settle.rs / sfx.rs / vfx.rs
│   └── params.rs            跨系统的 SystemParam 包（原 ctx.rs）
├── ui/
│   ├── board_view.rs        棋盘格子 / 河界 / 神像模型 / 等级发光 / 选择环
│   ├── enemy_view.rs        敌方阵列模型
│   ├── cards.rs             **门面**：共享状态 + 系统参数 + 装配（394 行）
│   ├── cards/               ← 卡牌域，一个文件一个职能（见 §3.1）
│   │   ├── deck.rs          开局牌堆与重开（485）
│   │   ├── shop.rs          抽卡 / 刷新 / 补货 / 购买（543）
│   │   ├── face.rs          一张卡长什么样（669）
│   │   ├── panel.rs         面板骨架与货架摆放（404）
│   │   ├── hand.rs          手牌实体增删与排布（127）
│   │   ├── interact.rs      热键 / 点击 / 拖拽 / 选中（396）
│   │   ├── auto.rs          自动演示的买与刷（243）
│   │   ├── resolve.rs       装备穿戴与特殊牌结算（357）
│   │   ├── refresh.rs       刷屏与提示计时（205）
│   │   ├── round.rs         回合开始（181）
│   │   ├── talent.rs        天赋册与棋手经验（620）
│   │   └── tests.rs         卡牌域单测（1408）
│   ├── card_text.rs         卡面文案（纯函数，不是数据的方法）
│   ├── hud.rs / inspect.rs / unit_plate.rs
│   └── menu.rs / intro.rs / settings.rs / gear_ui.rs
└── delegates/
    ├── board_input.rs       数字键 1–6 选神
    ├── input_sim.rs         键鼠与自动演示的注入
    ├── esc.rs               ESC 键
    ├── flags.rs             环境变量开关（含推导值 `dev_session`）
    └── inspector.rs         调试面板（F1，`--features inspector`，且只在开发者模式挂载）
```

### 3.1 文件边界：一个文件一个功能

判据不是行数，是**职能数**。一句话测试：**能不能用一句没有"和"的话说清这个文件负责什么。**

| 合格 | 不合格 |
|---|---|
| `systems/lifecycle.rs` — "角色生命周期"（748 行，5 个系统，1 个职能） | `ui/cards.rs`（2026-12-09 之前）— "卡牌"（5925 行，67 个系统，8 个职能） |
| `ui/cards/hand.rs` — "手牌实体增删与排布"（127 行） | `ui/cards.rs` 里的 `buy()` — 它要读 `Shop` / `Hand` / `Stamina` / `Pilot` 四个域 |

"卡牌"是名词不是职能。它下面藏着牌堆、商店、卡面、手牌同步、拖拽、天赋册、
棋手经验、特殊牌结算——八个互不共享数据的职能。

**2026-12-09 已按职能拆成 12 个文件**（上面 §3 的 `cards/` 目录）。
拆完最大 669 行（`face.rs`），最小 127 行（`hand.rs`），
没有一个文件需要"读到第三屏才知道自己在哪"。拆法见 `docs/33 §13.6`。

三条规则：

1. **一个组件只服务一个功能。** 不写 `CardState { hp, price, is_dragging }`。
2. **一个功能的组件 + 系统放同一个文件。** 改血量只开 `health.rs` 那种形态。
3. **一个文件只装一个功能。** 无关的挪走；文件过大时**按层拆，不按功能拆**。

按层拆的意思：`shop/mod.rs`（装配）+ `shop/model.rs`（组件与纯函数）+
`shop/systems.rs` + `shop/ui.rs`。反面是按动词拆成
`shop_buy.rs` / `shop_reroll.rs`——共享 `Shop` 组件，谁都不完整。

完整判据、拆分方案与过度拆分的症状见 `docs/33 §13`；
给外部审查用的版本在专家包 `references/module-boundaries.md`。

---

## 4. 组件规范

### 4.1 三类组件，别混

| 类型 | 例子 | 生命周期 | 谁写 |
|---|---|---|---|
| 身份 | `GodRoot{id}`、`CardRoot` | 与实体同生共死 | `entities/` 的 spawn |
| 状态 | `PrepareState` / `WarState` / `DiedState` | 随战局切换 | **一个**状态系统 |
| 过程 | `DeadGod{age,base,…}` | 一段动画 | 播放它的系统 |

身份组件带**稳定 id**，不带下标。`GodRoot.id` 指向 `Roster` 里的那一尊，
`CardRoot` 指向一张牌；`Vec` 下标会因增删失效，本项目已经因此踩过
"点这个、亮那个"。

### 4.2 状态用零尺寸标记，不用枚举字段

```rust
#[derive(Component)] pub struct PrepareState;
#[derive(Component)] pub struct WarState;
#[derive(Component)] pub struct DiedState;
```

理由有三条：

1. 查询 `With<DiedState>` 不需要再比一次枚举；
2. 不会出现"字段说是 Died、却没挂对应组件"的双份真相；
3. Bevy 的 `Without<DiedState>` 能直接参与冲突证明，枚举字段做不到。

**互斥由 `sync_god_lifecycle` 独家维护**：先 `remove` 三个，再 `insert` 一个。
别处只读，不许写。

### 4.3 状态从规则层派生，不自己记

`BattleSession.battle.units[].alive` 是唯一判据。表现层每帧只做一次投影：

```rust
phase_of(session, roster, id) -> Prepare | War | Died
```

自己记一份"我死了"的后果不是报错，而是"规则说活着、画面躺着"——
两者各自都说得通，只有玩家看出来的那一下才露馅。

### 4.4 命名

- 数据组件用名词：`GodRoot`、`March`、`DeadGod`；
- 状态组件用 `XxxState`：`PrepareState`、`WarState`、`DiedState`；
- 纯标记不加 `Component` 后缀（Bevy 生态惯例）；
- 组件里不放 `Handle` 以外的资源句柄；需要配置就存键，不存快照。

### 4.5 `#[require]`：把"必然伴随"写进类型

`spawn_god` 现在是手写四件套：

```rust
commands.spawn((
    GodRoot { id: god.id },
    WornGearVisual::default(),
    Transform::from_translation(base).with_scale(Vec3::splat(GOD_BASE_SCALE)),
    Visibility::default(),
))
```

规范写法是把"离不开"的三件挂到类型上：

```rust
#[derive(Component)]
#[require(WornGearVisual, Transform, Visibility)]
pub struct GodRoot {
    pub id: usize,
}
```

**判据**：这个组件**离开**那几个组件还有意义吗？没有 → `#[require]`。
（`GodRoot` 没有 `Transform` 就是一团画在原点、不可见的空气。）

三条边界：

1. `#[require]` 只提供 `Default` 值。**有初值的仍要显式传**——`Transform` 依然要写
   `from_translation(base)`，否则神会站在原点。显式传入覆盖 require 的默认值，不冲突。
2. `#[require]` 是**递归**的：A require B、B require C，spawn A 会带 C。
   别拿它做"业务依赖"（`HeroFace` require `CardBorder`），那会让"挂什么组件"失去表达力。
3. 漏写的后果是**静默的**：`spawn_god` 忘了 `WornGearVisual`，新上阵的神就是裸的，
   日志里一个字都没有。这正是 `#[require]` 存在的理由——把这条从"记得写"变成"写不出来"。

### 4.6 `#[component(immutable)]`：只增删、不原地改

```rust
#[derive(Component)]
#[component(immutable)]
pub struct GodId(u32);
```

一旦插入就只能读、只能删、只能整体替换（`take::<T>()` 改完再 `insert`）。
`Query<&mut GodId>` **编译不过**——这不是限制，是编译器替你把"谁改了身份"这条约束执行了。

官方 `examples/ecs/immutable_components.rs` 的用法值得抄：不可变 + `on_insert`/`on_discard`
钩子，可以**完整捕获**所有变更，于是能安全维护一张 `Name → Entity` 的外部索引：

```rust
#[component(immutable, on_insert = on_insert_name, on_discard = on_discard_name)]
pub struct Name(pub &'static str);
```

**判据**：这个字段一旦定下就不该被原地改吗？（稳定 id、模板引用、所属阵营）
**代价**：改一次要 `take` + `insert`，且钩子里拿不到 `&mut`（只能 `DeferredWorld`）。
**现状**：本项目 0 处。`GodRoot{id}`、`CardRoot` 的模板引用是候选，但只有在
"确实有人原地改 id"成为问题时才值得动——现在没有，先记规矩，不急着改。

---

## 5. 装配规范

### 5.1 一个角色由什么组成

```text
GodRoot{id}
├─ PrepareState / WarState / DiedState   三选一
├─ March(Vec3)                            有则行军
├─ DeadGod{age,base,base_scale}           有则正在播倒下
├─ WornGearVisual                         装备外观
└─ Transform / Visibility                 表现
```

生成只有一个入口：`components::god::spawn_god`。起手阵容与"打出上阵"
共用它——分开写两份的后果不是多几行，而是有一处加了新部件、另一处没加，
玩家会看到两种长得不一样的神。

### 5.2 卡牌：模板与实例分开

```text
Card（模板，components/card.rs）
  名字 / 阵营 / 阶位 / 价格 / 词条 / 战技
        │  进入手牌或货架时 spawn
        ▼
CardRoot（实体）
├─ InHand / InShop      位置状态
├─ CardBorder(Color)    选中态（原地改色，不重建实体）
└─ CardUi::*            卡面文字槽位
```

**为什么模板不直接是实体**：同一尊神可以同时有多张牌（两次合成机会），
而模板只有一份。把模板做成实体，就必须在"第二张同名卡"出现时复制一份，
而复制出来的两份配置迟早不一致。

**为什么 `Card` 是值对象而不是组件**：它没有"每帧变化"的字段，是配置的
只读投影。它作为 `HeroFace` 的**载荷**住在 `components/card.rs`，
而"这一局有几张、在哪一格"由 `CardRoot` + `InHand`/`InShop` + `SlotIndex`
表达。等商店也改成实体查询（§9 第 2 项）后，`Card` 会进一步降级成
`CardTemplate` 资源，实体只留 `HeroFace` 与位置状态。

### 5.3 生成函数只做三件事

1. 从配置算初值（颜色、尺寸、等级缩放）；
2. `spawn` 组件组合；
3. 返回根实体。

不做注册系统、不读输入、不发日志（除非是"这一局生成了谁"这类一次性事实）。

---

## 6. 系统规范

### 6.1 一个域一个 Plugin

系统按业务域分文件，每个文件自带 `Plugin` 负责注册顺序。顺序即约束，
写在注册处，不写在注释里：

```rust
app.add_systems(Update, (sync_god_lifecycle, march, animate_deaths).chain())
   .add_systems(OnExit(AppState::Battle), march_home);
```

三个系统都写 `Transform`，所以必须 `chain()`。并行执行时谁最后写谁生效，
症状是"偶尔有人死在不同位置"。

### 6.2 单写者原则

同一个字段只允许一个系统写：

| 字段 | 唯一写者 | 其他系统 |
|---|---|---|
| `Transform.translation`（阵位） | `lifecycle::march_home` | 只读 |
| `Transform.rotation`（倒下） | `lifecycle::animate_deaths` | 只读 |
| `Transform.scale`（等级） | `board::apply_level_visuals` | 复活时算一次再交还 |
| 状态三组件 | `lifecycle::sync_god_lifecycle` | 只读 |

`animate_deaths` 在复活时按等级重算一次缩放，然后交还给
`apply_level_visuals`——两个系统同时每帧写同一个字段，症状是
"人一会儿大一会儿小"。

### 6.3 日志是验收面

生命周期这种"半秒内发生完"的行为，截图撞不到。状态切换与阵亡/复活
各打一行，实机可 grep：

```text
▶ 状态：朱富 整备 → 战斗
▶ 状态：朱富 战斗 → 阵亡
▶ 阵亡：朱富 倒下 · 0.56s 后消失 · 下一波原位复活
▶ 状态：朱富 阵亡 → 整备
▶ 复活：朱富 站回阵位（Lv4 · 满血）
```

只在状态真的变化时打。每帧打会把日志淹掉——上一轮刚修过这个毛病。

### 6.4 顺序集中声明，不在各处织网

`chain()` 只适合**两三个系统**的局部约束。一旦有"派生 → 消费"这种跨文件语义，
就该立 `SystemSet`，并且**顺序只在一个地方声明**。

本项目已经做了一半，`systems/state/app_state.rs` 就是范本（该文件原属
`systems/state.rs`，2026-12-10 按职能拆开，见 `docs/39 §5`）：

```rust
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SimSet {
    Derive,   // 从配置 / 棋手 / 等级派生：人口、刷新价、每波香火
    Input,    // 读玩家输入，消费 Derive 的结果
    ...
}
// 顺序只在这一处声明，各系统只负责 in_set
.configure_sets(Update, (SimSet::Derive, SimSet::Input).chain())
```

要补的是棋盘域：`sync_god_lifecycle → march → animate_deaths` 现在靠
`systems/lifecycle.rs:416` 的一处 `chain()` 兜着，一旦有第三个文件要插进来就说不清了。
照 `SimSet` 的样式立一个 `BoardSet::{Derive, Animate, Present}` 即可。

**判据**：跨文件的两个系统有先后要求吗？有 → `SystemSet`，顺序写在插件装配处。
**反模式**：A 文件 `.after(B)`、B 文件 `.after(C)`、C 文件 `.before(A)`——三处各写一半，
最后谁也说不清真实顺序。**同一对系统只允许在一处声明顺序。**

`chain()` 与 `in_set()` 的分工：局部（同一函数注册的相邻系统）用 `chain`；
跨模块用 `SystemSet`。两者可以叠加，但不要用 `chain` 去连不同插件的系统。

### 6.5 唯一实体用 `Single`，不要 `unwrap`

```rust
// 反模式：函数体里自己断言唯一
fn update_hud(hud: Query<&mut Text, With<HudRoot>>) {
    let Ok(mut text) = hud.single() else { return };
    ...
}

// 正解：把"恰好一个"写进签名
fn update_hud(mut hud: Single<&mut Text, With<HudRoot>>) { ... }
```

区别不只是好看：`Single` 在**系统参数解析阶段**就过滤，不满足时系统整体跳过（不执行、
不占调度）；`Query + single()` 是进了函数才失败。前者是类型约束，后者是运行时检查。

| 语义 | 写法 |
|---|---|
| 恰好一个 | `Single<D, F>` |
| 零或一个 | `Option<Single<D, F>>` |
| 至少一个 | `Populated<D, F>` |
| 确实要遍历 | `Query<D, F>` |

**已核实的坑（本项目踩过）**：同一个系统里写两个 `Single<&mut Text>` 会触发 **B0001**——
Bevy 无法证明两个查询不指向同一实体。修法不是加 `ParamSet`，而是**用一个判别组件合成一条查询**
（`ui/intro.rs` 的 `IntroText::{Body, Hint}`、`hud::PanelText` 都是这个办法）。
运行期 panic 的报表里只有 `query state 216`，看不出是哪两个参数，所以这条要在写的时候就避开。

### 6.6 失败分级：`-> Result`，不 `unwrap` 也不 `panic!`

```rust
fn setup(mut commands: Commands, assets: Res<AssetServer>) -> Result {
    let font = assets.load("fonts/x.ttf");   // 同步加载，失败要能上报
    commands.spawn((Text::new("…"), TextFont { font, ..default() }));
    Ok(())
}
```

可失败系统与普通系统注册方式完全相同，区别只在返回 `Result`（`BevyError`）：

```rust
app.set_error_handler(warn);                          // 全局：降级成日志
// 单点：改严重度
world.get_resource::<R>().ok_or("未初始化").with_severity(Severity::Warning)?;
// 按错误类型分档
.map_severity(|e| match e { E::Benign => Severity::Debug, E::Fatal => Severity::Error })?;
// 命令里的失败
commands.queue_handled(|world: &mut World| -> Result { … }, |err, ctx| error!("{err}, {ctx}"));
```

**判据**：这个失败该中断整个应用，还是该记一笔继续跑？
表现层（缺字体、缺贴图、找不到实体）一律不该中断——玩家看到的是"点了没反应"，
而不是崩溃报表，后者至少还告诉你出了什么事。

**注意**：默认严重度是 `Severity::Panic`。不改 `set_error_handler` 的话，
`-> Result` 与 `unwrap` 在行为上没有区别，只是写法更干净。

---

## 7. UI 与 Delegates

### 7.1 UI 只做投影与请求

按钮的 observer **发请求**，真正的写入由 `systems/` 的域系统完成。
这样同一份规则能被鼠标、键盘、自动演示三条入口复用；
反过来把写入塞进 observer，就会出现"手动能买、自动买不了"。

### 7.2 常驻面板 vs 动态列表

- 常驻面板：根节点常驻，切 `Display`；
- 动态列表：内容变了整行重建。

两者不要混。常驻面板重建会丢 picking 的连击计数（`CardBorder` 的注释），
动态列表只切显隐会留下一排"还没抽到的位子"。

### 7.3 Delegates 是唯一入口

`TOG_AUTOPLAY` 与真人操作必须走同一条路径。按键处理塞回业务模块，
就会出现只在一条路径上复现的 bug。

### 7.4 `Interaction` 已废弃：0.20 的 UI 交互是 `bevy_ui_widgets`

这一条是版本事实，不是偏好。`bevy_ui` 里的旧 `Interaction` 枚举在 0.20 已经改名为
`DeprecatedInteraction`（`bevy_ui/src/focus.rs`，源码注释写着 "Should be removed after 0.20
is released"），只是留了个 `pub type Interaction = DeprecatedInteraction` 的别名兜住老代码。
**新代码不要再写 `Interaction`。**

0.20 的替代品是 `bevy_ui_widgets`（`DefaultPlugins` 已包含），它提供的是**只有行为、没有样式**
的部件：

| 类型 | 作用 |
|---|---|
| `Button` | 无样式按钮，自己跟踪按下态、自己判定点击 |
| `Activate` | 点击完成时触发的事件，用 `On<Activate>` 接 |
| `Pressed` | 按住期间存在的标记组件 |
| `Hovered`（`bevy::picking::hover`） | 悬停态，由 picking 后端维护 |
| `InteractionDisabled` | 禁用：插入后不再触发 `Activate` |
| `ActivateOnPress` | 按下即触发（菜单类按钮） |
| `TabIndex` / `TabGroup` | 键盘可达性，配 `TabNavigationPlugin` |
| `AutoDirectionalNavigation` | 方向键导航，按屏幕位置自动算 |

```rust
use bevy::ui_widgets::{observe, Activate, Button};

commands.spawn((
    Button,
    Hovered::default(),
    Node { width: px(150), height: px(65), ..default() },
    BackgroundColor(NORMAL),
    children![(Text::new("确定"), TextFont { font_size: FontSize::Px(24.0), ..default() })],
    observe(|_activate: On<Activate>| { /* 发请求，不写规则数据 */ }),
));
```

**本项目的取舍**：`tog-game` 的卡牌、格子、商店格子全部走 picking + 自绘，
不用 `Button`——因为它们的视觉与命中区都不是标准矩形按钮，用 `Button` 反而要拆掉它的默认行为。
**但设置页、菜单页这类标准按钮应当用 `Button` + `Activate`**，理由有三：

1. 键盘可达性与无障碍（`TabIndex`、`AccessibilityNode`）是框架送的，自己写要写几百行；
2. 禁用态有统一语义（`InteractionDisabled`），不必每个面板自己存一个 `enabled: bool`；
3. 按下/悬停/禁用三态由组件表达，`On<Insert<Hovered>>` 之类观察者直接可用，
   不用每帧重算三态。

判断标准：**这个控件的行为能一句话说完（"点了触发一次"）吗？** 能 → `Button`；
不能（卡牌要拖、要连击、要按下去时算落点）→ picking + 自绘。

---

## 8. 迁移对照表

两轮搬家的完整账。**左列都还能用**（兼容别名），但新代码一律写右列。

| 最初路径 | 现在的位置 | 说明 |
|---|---|---|
| `board.rs` 的数据 | `resources/board.rs` | `Roster` / `GodEntry` / `MergeBook` / `BoardShape` / `GodAssets` |
| `board.rs` 的组件 | `components/god.rs` | `GodRoot` / `GodPart` / `CellTile` / `March` / `spawn_god` |
| `board.rs` 的装配 | `systems/board.rs` | `BoardPlugin` / `build_roster` / `build_shape` |
| `board.rs` 的界面 | `ui/board_view.rs` | `setup_board` / `apply_level_visuals` / `update_selection_ring` |
| `board.rs` 的输入 | `delegates/board_input.rs` | `handle_input` + `report` |
| `card.rs` 的模型 | `components/card.rs` | `Card` / `GearCard` / `EffectCard` / `HandCard` |
| `card.rs` 的状态 | `resources/card.rs` | `CardPool` / `Hand` |
| `enemy_preview.rs` 的数据 | `resources/enemy.rs` | `EnemyPreview` / `EnemyUnit` / `FormationShape` / `PreviewLog` |
| `enemy_preview.rs` 的生成 | `systems/enemy_preview.rs` | `build_enemy_preview` / `prepare_enemy_preview` / `formation_order` |
| `enemy_preview.rs` 的模型 | `ui/enemy_view.rs` + `components/enemy.rs` | `spawn_enemy_views` / `EnemyView` / `EnemyMarker` |
| `cards.rs` | `ui/cards.rs` | 卡面与商店 UI |
| `ctx.rs` | `systems/params.rs` | 跨系统 `SystemParam` |
| `state.rs` / `deploy.rs` / `gear.rs` / `pilot.rs` / `run.rs` | `systems/…` | 域系统 |
| `hud.rs` / `inspect.rs` / `unit_plate.rs` / `menu.rs` / `intro.rs` / `settings.rs` / `gear_ui.rs` | `ui/…` | 界面 |
| `input_sim.rs` / `esc.rs` / `flags.rs` | `delegates/…` | 外部入口 |

### 兼容别名

`main.rs` 在 crate 根保留了旧模块名的 re-export：

```rust
pub(crate) use resources::board;               // crate::board::Roster
pub(crate) use resources::enemy as enemy_preview;
pub(crate) use systems::{deploy, gear, params as ctx, …};
pub(crate) use ui::{cards, hud, inspect, …};
```

注意 `crate::board` 现在指向 **`resources::board`**，里面**没有** `GodRoot` /
`March` / `CellTile` / `spawn_god`——组件在 `components::god`。
这些引用已经在搬家时全部改到新路径，别名只兜住 `Roster` / `GodEntry` /
`BoardShape` 这类真正的资源类型。

---

## 9. 债务与下一步

### 9.1 已接入的第三方依赖

`docs/33 §14` 要求每引入一个插件就记一条"它替代了哪段自写代码"。
目前两条：

| 依赖 | 版本 | 特性门控 | 替代了什么 | 记录 |
|---|---|---|---|---|
| `bevy-inspector-egui` | 0.38 | `inspector`（默认关） | 没有替代——它是新能力。在此之前"场上有哪些实体、某资源的值是多少"只能靠 `println!` + 重启 | `docs/33 §15` |
| `bevy_kira_audio` | 0.27 | 无（常开） | 替代 `bevy_audio` 的播放层：`commands.spawn(AudioPlayer + PlaybackSettings)` 每帧按需建实体，换成 `AudioChannel<SfxChannel>::play`。**判据（节流、开关、类别权重）原样保留**，只换了"怎么出声" | `docs/25 §5.5` |

它同时带进 `kira` 0.12（后端）与 `cpal` / `symphonia`（设备与解码）。

`bevy_kira_audio` 与 Bevy 自带的 `bevy_audio` **不兼容**（两者都注册
`AudioSource` 加载器与音频后端），所以 `Cargo.toml` 里 `bevy` 改成
`default-features = false` 并把默认特性 `2d` / `3d` / `ui` 逐字列回来。
**这是本项目唯一一处关掉引擎默认特性的地方**——再加插件时如果要动默认特性，
先问"能不能不动"，不能动再照这个格式写清"抄了哪几条、抄错会怎样"。

它同时带进 `bevy_egui` 0.43（直接依赖，只为开 `picking` / `default_fonts`）。
两者都是 `optional`，不带 `--features inspector` 时不进编译、不进二进制。

**没有 `bevy` 的第二份副本**（`cargo tree -d` 为空）——这是每次引入插件
都必须过的那道门。

### 9.2 债务清单

按收益排序，每一项都应单独提交、单独验证：

1. ~~`ui/cards.rs` 5925 行、67 个系统、8 个职能~~ **已还清**（2026-12-09 第九批）：
   按职能拆成 `ui/cards.rs`（门面 394 行）+ `ui/cards/` 下 12 个文件，
   最大 669 行。518 个测试原样通过，`clippy -D warnings` 零 error。
   拆法与每步的判据见 `docs/33 §13.6`。
   遗留一条：`tests.rs` 仍有 1408 行——它是 8 个职能的测试堆在一起，
   但测试不共享状态、不需要按职能隔离，**暂不拆**（见 `docs/33 §13.7`）。
2. **卡牌位置状态：UI 侧已同构，写点未迁**。
   手牌侧完成于 2026-12-09 第二批（`docs/33 §7`）：`InHand` + `SlotIndex` 是真源，
   `Hand.slots` 降级为投影，增删走 `sync_hand_entities`。
   货架侧完成于第十一批（`docs/33 §16`）：`fill_shop` + `UiSig` 指纹删除，
   改走 `sync_shop_entities`（逐格比 `Card`，`insert_children` 保顺序），
   "已上阵"高光从"烤进卡面"改成 `sync_card_edges` 原地刷边。
   **剩下的**是三个写点（`buy` / `reroll` / `refill_slot`）仍在写 `Shop.offers`，
   与手牌同一条迁移期妥协：先写视图、下一帧补实体。要收口就得让它们直接操作实体。
3. ~~`entities/board.rs` 仍带 `setup_board` / `handle_input`~~ **已还清**
   （2026-12-09 第四批）：前者搬到 `ui/board_view.rs`，后者搬到
   `delegates/board_input.rs`，`systems/board.rs` 只剩装配与插件。
4. **旧路径别名**：`crate::board` 现在指向 `resources::board`。
   剩余引用清零后删除别名，并把 `pub(crate)` 收紧到实际需要。
   别名的存在意义只是"文件搬家"与"改三百处路径"不同时发生。
5. **`resources/board.rs` 仍有 1124 行**（含 335 行测试）。它现在只有
   `Roster` / `MergeBook` / `BoardShape` 三块，是同一域的三种状态，
   暂不拆；等 `Roster` 实体化后自然消失。
6. **`Table` / `CardWorld` / `CardNodes` 这些 SystemParam 包**：
   `params.rs` 只放跨域共享的；单域用的应该留在域文件里。

以下四项是第二轮精读（`docs/35 §7`）后新量出来的，与上面的"真源迁移"不同——
它们不改数据归属，只改**表达方式**，成本低、风险小，但收益是"调度器能看见意图"。

7. **`Changed<` 全仓 0 处**（唯一一处是 `components/card.rs` 的注释）。
   **但"每帧全量重写"这条罪名不成立**，逐个查过：
   `hud` 有 `hud_dirty` + `HudCache`（内容没变不写）、
   `apply_level_visuals` 有 `if !roster.is_changed() { return }`、
   `sync_plates` 是屏幕投影（相机与单位每帧都在动，本来就该每帧算）、
   `sync_hand_layout` 是 ≤8 次边距比较（比维护失效通知便宜）。
   真正修掉的是**投影**：`card_view` 原来每帧 `clone` 整排牌再整体赋值，
   顺带让 `Hand` 的变更标记永远为真——现在先比后写（`docs/33 §16.6`）。
   剩下该问的不是"为什么没有 `Changed<`"，而是"这个派生量依赖的是字段还是集合"
   （判据见 `docs/33 判据 5` 那段注）。

8. **`#[require]` 已落 1 处**（第十一批）：`GodRoot` 带
   `#[require(Transform, Visibility)]`——少一个组件不会报错，只会让那尊神
   悄悄不参与行军/倒下/挂牌，而这类失效没有日志。`CardRoot` 暂不加：
   它要的 `SlotIndex` 带值，`Node` 由卡面 observer 建，能加的只剩 `Pickable`
   （低收益）；将来若有"忘了挂 Pickable 所以点不动"的事故，再补。

9. **`Single<` 全仓 0 处，`.single()` 7 处**（已全部是 `let Ok(..) else`，没有 `unwrap`，
   这点是干净的）。第十一批审过一次，**决定不改**：这几处的 `else` 分支要么
   顺手做了别的事（`unit_plate` 同时取相机），要么静默跳过会掩盖"UI 根没建好"
   这种真错误。收益只有"把判断提到参数解析"，代价是丢掉那条 `else` 里的信息量。

10. **`#[component(immutable)]` 与自定义关系全仓 0 处**。不是缺陷，是"还没到那一步"。
    记在这里是为了让新代码知道有这两样工具，而不是每次都手写 `id: usize` + `Vec`。

### 整改路线：从"合规"到"最佳实践"

按"改完能验证、坏了能回滚"排序，每批单独提交：

| 批 | 内容 | 验收 |
|---|---|---|
| 一 | ~~`#[require]` 落到 `GodRoot`~~ **已做**（`CardRoot` 见 §9-8） | 528 测试全绿 |
| 二 | ~~`Changed<T>` 驱动 HUD / 单位面板~~ **改成**"投影先比后写"（§9-7） | 单测 + 实机无回归 |
| 三 | ~~`SystemSet` 替掉散落的 `chain`~~ **暂缓**：`chain` 本身就是显式顺序，`SystemSet` 只在跨文件时才有额外价值 | —— |
| 四 | ~~`Shop.offers` 的 UI 侧~~ **已做**（多退少补，§9-2） | 4 条新单测 + 实机截图 |
| 五 | `Shop.offers` 的三个写点直接操作实体（§9-2 剩余） | `buy`/`reroll`/`refill` 不再写视图 |
| 六 | `Roster.gods` 实体化（§9-1，191 处） | `GodRoot{id}` 退化为关系组件 |

前四批都不动真源，**第六批才是真正的所有权迁移**。别把它和前面混在一次提交里。

---

## 10. 新代码检查清单

**动手之前**

- [ ] 这件事有没有现成的 Bevy 插件？查过 `bevy.org/assets`（按版本过滤）了吗？
      查了没有，回复里要有"查过"的结论，哪怕结论是"没有 0.20 版本"（`docs/33 §14`）。
- [ ] 如果引入插件：`cargo tree -d` 里没有第二份 `bevy` 吗？
      插件锁的 Bevy 版本覆盖当前版本吗？

**类型与归属**

- [ ] 这个类型是"身份 / 状态 / 过程"里的哪一类？放对文件了吗？
- [ ] 组件里有行为吗？有就搬到系统。
- [ ] 这个组件离开某几个组件还有意义吗？没有 → `#[require]`。
- [ ] 这个字段一旦定下就不该原地改吗？是 → `#[component(immutable)]`。
- [ ] 这个文件能用一句**没有"和"**的话说清职责吗？说不清 → 先建新文件（§3.1）。

**写者与顺序**

- [ ] 这个字段有几个写者？超过一个就停下，先定唯一写者。
- [ ] 系统顺序是约束还是巧合？`chain()` / `in_set()` 写出来了吗？
- [ ] 跨文件的顺序是不是只在装配处声明了一次？（三处各写一半 = 谁也说不清）
- [ ] 状态是不是从规则层派生的？自己记的那份会不会和规则层不一致？

**表现层**

- [ ] 这个实体是**常驻**的吗？"内容变了就 despawn 重铺"= 换掉实体身份，
      而 picking 的连击计数、拖拽中的实体、焦点全都按实体记（§7.4、`docs/33 §16`）。
- [ ] 增删走"多退少补"了吗？只动差异的那几个，其余一根手指都别碰。
- [ ] 父节点是 Row / Column 吗？是 → **子实体顺序就是视觉顺序**，
      新建的用 `insert_children(槽位, ..)` 插，别用 `ChildOf` 追加。
- [ ] 本帧新建的实体会影响下标计算吗？`Commands` 是延迟的，
      "按已有兄弟数下标"必须算上本帧 spawn 的那些。
- [ ] 有派生状态被烤进实体了吗（"已上阵"→边框）？→ 改成每帧原地写，
      不要靠重建来同步。
- [ ] "现在在哪一屏"是 `Resource` 还是 `State`？它同时决定画什么、又被多处读来
      分支 → 它是状态。用 `SubStates` + `OnEnter` / `DespawnOnExit`，
      别写"每帧把资源投影到 `Display` 上"的系统（`docs/33 §17`）。
- [ ] 这块 UI 随状态生灭吗？随 → 根上挂 `DespawnOnExit(S)`，
      别写只干这一件事的 `OnExit` 系统。
- [ ] 悬停有**视觉**反馈吗？只推音效的话，音效一关就完全没有反馈；
      配色要挂在实体上（`ButtonSkin` 一类），否则 `PointerOut` 不知道恢复成什么。
- [ ] 挂了 `Pickable::default()` 吗？→ **删掉**：没有该组件的 UI 节点默认就
      接收事件并阻挡下层（`bevy_ui` 的 picking backend）。要留的是**文字**上的
      `Pickable::IGNORE`，它才是"让命中落到按钮本体"的那一个（`docs/33 §17.6`）。

**查询形态**

- [ ] 这个实体确实唯一吗？唯一 → `Single`，别在函数体里 `single()` + `return`。
- [ ] 同一系统里有两个 `Single<&mut T>` 吗？→ B0001，用判别组件合成一条查询。
- [ ] 这段逻辑每帧都跑吗？不需要 → `run_if(any_with_component::<T>)` 掐掉空转。
- [ ] 数据变了才需要动吗？需要 → `Changed<T>`，别每帧全量写。

**失败与可观测**

- [ ] 失败该中断还是该记一笔？表现层一律 `-> Result` + `set_error_handler`，不 `unwrap`。
- [ ] 这个行为有可 grep 的验收面吗？半秒内结束的动画尤其需要。
- [ ] 只在状态真的变化时打日志吗？（每帧打会淹掉日志）
- [ ] 新增 `TOG_*` 开关了吗？三处要同步：`flags.rs`（热路径或推导）、
      `run.bat` 的 `CLEAR_ENV`（漏一个 = 上一次运行的开关漏进这一次）、
      README 的开关表。**开发工具还要问一句"它在什么模式下该消失"**——
      编进来了不等于该出现（`docs/33 §15.7`）。

**入口与过渡**

- [ ] 新入口是否复用了既有请求路径，还是又写了一套规则？
- [ ] 控件能一句话说完行为（"点了触发一次"）吗？能 → `bevy_ui_widgets::Button`，
      不能 → picking + 自绘（§7.4）。
- [ ] 旧路径别名还需要吗？新代码有没有又写了旧路径？
