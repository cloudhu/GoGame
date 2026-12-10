# 44 · bevy-52-card-pickup 精读：605 行能跑起来靠什么

> **一句话**：这个项目只有 605 行、5 个文件、没有配置系统、没有测试、没有 `SystemSet`，
> 但它是一个完整可玩的游戏。读完之后能学的东西**不在"模式更多"**，而在
> **"它不制造隐含顺序"**——而本仓库恰好有一处把顺序依赖靠注释维持了半年。
>
> 本轮落地两件事：状态注册搬到装配层（消掉三条"顺序错了静默失效"的依赖）、
> 静态骨架改 `children![]`。另记五条反面教材——它们比正面模式更有信息量。

---

## 0. 它是什么

`E:\Projects\bevy-52-card-pickup`，MIT，Bevy 0.20，edition 2024。玩法是经典的
"52 张牌散在地上，一张张捡起来"。

| 文件 | 行 | 一句话 |
|---|---|---|
| `main.rs` | 148 | 装配、发牌、悬停材质工厂 |
| `cards.rs` | 301 | 牌的数据、资产名、`Bundle` |
| `animator.rs` | 186 | 翻面/收牌动画 + 两个 observer |
| `menu.rs` | 158 | 两块菜单（几乎一样） |
| `state.rs` | 25 | 5 个状态 + 一个 `u8` 计数 |

**它没有**：配置系统（常量写在代码里）、测试、`SystemSet`、`Plugin` 分组
（全部系统平铺在 `main` 里注册）。

**它证明了一件事**：一个 605 行的游戏不需要那些东西。它没有证明的是
"4 万行的项目也不需要"——这两者不是同一个命题。本轮学的是**它做对了什么**，
不是**它省掉了什么**。

---

## 1. 十条模式，逐条对照

| # | 模式 | 它怎么用 | 本仓库 | 结论 |
|---|---|---|---|---|
| M1 | 事件参数化的观察者工厂 | `update_material_on::<E>` 一份逻辑挂四个指针事件 | `face/observers.rs` 四个函数，`FaceCtx` 打包共用部分 | **不学**，判据见 §2.1 |
| M2 | 行为归属组件 | `AnimatedBy(entity)`：A 的动画由 B 驱动 | 无对应物；`unit_plate` 用 `PlateKey` 而非 `Entity` | **不学**，`Entity` 会悬空 |
| M3 | 过渡态 | `OnEnter(Deal)` 发完牌立刻 `set(Play)` | `AppState` 六态，每态都写了"为什么不能是浮层" | **已更成熟** |
| M4 | 清理标记写"何时消失" | `DespawnOnExit(Play)` 挂在 `Deal` 里建的实体上 | `intro` / `menu/shell` 已用，且注释在讲同一件事 | **已吸收** |
| M5 | 声明式 spawn | `children![…]` 代替 `with_children` | **0 处 `children!`，41 处 `with_children`** | **真差距，已落地** |
| M6 | 状态注册在装配层 | 链首 `init_state`，之后插件零依赖 | **`init_state` 在 `FlowPlugin` 里** | **真差距，已落地** |
| M7 | ✗ 数据相等代替实体身份 | `collect_card` 遍历 52 实体匹配 `rank+suit` | 无同类（`play_card` 按 name 是**玩法规则**） | 反面教材 |
| M8 | ✗ 逻辑耦合动画时长 | `add_event_fn(DURATION + 0.1, set_state(Win))` | `Timer` + `tick_toast` | 反面教材 |
| M9 | ✗ 每实体重复 add 相同资产 | 52 张卡各 `materials.add` 一份**相同**背面材质 | 卡面是 UI `BackgroundColor`，无材质 | 反面教材 |
| M10 | ✗ `init_resource::<Assets<T>>` | 手写资源注册，绕过资产管理器 | 零使用 | 反面教材 |

十条里只有两条是本仓库真正缺的。**其余八条要么已经做过、要么想过并否决了、
要么是反面教材。** 这个比例本身就是结论。

### 2.1 为什么 M1 不学（本仓库的注释早就回答了）

它写的是：

```rust
fn update_material_on<E: EntityEvent>(new_material: Handle<StandardMaterial>)
    -> impl Fn(On<E>, Query<(&Card, &mut MeshMaterial3d<StandardMaterial>)>)
```

四个观察者（`PointerOver` / `PointerOut` / `PointerPress` / `PointerRelease`）
共用一份逻辑，只换事件类型与材质。注释说得很直白：*"to avoid needing to write
four versions"*。

本仓库 `ui/cards/face/observers.rs` 有四个 `on_*_face_added`，`mod.rs` 的注释
写着：

> 分开写而不是合成一个泛型，是因为 `On<Add<T>>` 的 T 各不相同——
> 泛型 observer 在 Bevy 里要额外包一层，可读性反而更差。

**两个判断都对，因为前提不同**：

| | 52-card | 本仓库 |
|---|---|---|
| 四段逻辑 | **完全相同**，只差一个材质句柄 | 只有"取 `FaceCtx`"相同，之后 `build_hero_face` / `build_gear_face` / … 完全不同 |
| 适合 | 泛型工厂 | 提取共同的一步（`face_ctx`），其余各写 |

所以真正的判据不是"签名相同就该合并"，而是：

> **泛型工厂的适用条件是「行为相同、参数不同」。「签名相同」不够。**

这条判据值得记住，因为它反过来也能查本仓库：`vfx/fx/` 七个文件结构相同
（组件 + spawn + tick）但行为不同（飘字 / 前冲 / 闪光 / 火星 / 消散 / 飞行 / 震屏），
所以拆七个是对的。`effects/` 七个载荷落点同理。

---

## 3. 落地一：状态注册搬到装配层

### 3.1 原来是什么样

```rust
// systems/state/flow.rs
app.init_state::<AppState>()
   .add_sub_state::<TurnPhase>()

// ui/menu/mod.rs
app.init_resource::<MenuAutoTimer>()
   .add_sub_state::<MenuState>()
```

于是 `main.rs` 里每个读 `State<…>` 的插件都多了一条隐含依赖，而注释把它写成了
一段警告：

> 菜单排在 `FlowPlugin` 之后：`init_state::<AppState>()` 在那里，
> 而菜单的 `Startup` 要读 `State<AppState>` 定初始显隐。
> **顺序反了的话，读的是一个还不存在的资源（Bevy 会跳过整个系统，
> 于是菜单永远不显示——而它不会报错）。**

三条这样的依赖（`SettlePlugin` / `MenuPlugin` / `EscPlugin`），全靠注释维持。
**这就是"约定不是编译期"最坏的一种**：它不会报错，只会让某块界面永远不出现。

### 3.2 改成什么

```rust
// main.rs，DefaultPlugins 之后、所有业务插件之前
app.init_state::<state::AppState>()
   .add_sub_state::<state::TurnPhase>()
   .add_sub_state::<menu::MenuState>();
```

插件里一条都不注册状态。于是"状态存在"在业务插件注册之前就是事实，
`MenuPlugin` 排在哪里都能读到 `State<AppState>`，`EscPlugin` 排在哪里都能读到
`State<MenuState>`。那三段警告随之删掉——**它们保护的东西已经不存在了**。

### 3.3 踩到的坑，以及由它得到的一条判据

第一次搬的时候我放在了 `App::new()` 之后立刻调，构建期就炸：

```text
The `StateTransition` schedule is missing.
Did you forget to add StatesPlugin or DefaultPlugins before calling init_state?
```

`init_state` 需要 `StatesPlugin` 提供的 `StateTransition` schedule，而它在
`DefaultPlugins` 里。所以正确位置是 **`DefaultPlugins` 之后、业务插件之前**。

这个坑反过来给了一条判据——**顺序依赖分两类，只有一类必须消**：

| 类型 | 失败方式 | 处置 |
|---|---|---|
| 构建期依赖（`init_state` 需要 `StatesPlugin`） | **当场 panic**，带一行明确提示 | 留着。它不会漏过任何一次 `cargo run` |
| 运行期依赖（读一个还没插的资源） | **静默跳过系统**，不报错不警告 | 必须消掉 |

所以"消掉所有顺序依赖"不是目标，**"消掉那些不会响的"才是**。`bevy_kira_audio`
必须排在 `SfxPlugin` 之前那一条也属于第一类（`add_audio_channel` 需要通道系统已注册），
但它错了的表现是"命令进了队列、一条也不响"——**这是第二类**，所以那条注释得留着。

### 3.4 结果

`main.rs` 的装配从"120 行里一半在解释顺序"变成"顺序只影响可读性"。
剩下真正不能动的只有两处：`bevy_kira_audio` → `SfxPlugin`（第二类），
以及两个元组的分批（Bevy 的插件元组上限 16 个）。

---

## 4. 落地二：`children![]`

`ui/hud/bar/build.rs` 是"开局把六格建出来、只跑一次"的静态骨架，11 处
`with_children`。换成 `children![]` 之后剩 5 处：

```rust
// 之前
col.spawn((
    Node { … },
    BackgroundColor(PANEL),
    BorderColor::all(LINE),
    Pickable::IGNORE,
))
.with_children(|card| {
    card.spawn((Text::new("整备"), text_style(15.0, INK_HOT), HudSlot::Title));
    card.spawn((Text::new(""), text_style(12.5, INK), HudSlot::Card));
});

// 之后
col.spawn((
    Node { … },
    BackgroundColor(PANEL),
    BorderColor::all(LINE),
    Pickable::IGNORE,
    children![
        (Text::new("整备"), text_style(15.0, INK_HOT), HudSlot::Title),
        (Text::new(""), text_style(12.5, INK), HudSlot::Card),
    ],
));
```

**收益不在行数**：262 → 259，几乎没变（缩进把省下的推回去了）。
收益在两点：

1. **嵌套层数从 4 降到 2**。原来 `spawn → with_children → spawn → with_children`
   四层闭包，读的时候要一直记住"我现在在哪个父节点里"。
2. **它可以是表达式**。`children![]` 展开成 `Children` 关系 + 子实体的 `ChildOf`，
   与 `with_children` 等价，但**能出现在任何表达式位置**——包括 `if` 分支、
   `match` 臂、函数返回值。`with_children` 收 `&mut Commands` 闭包，闭包里
   不能早退、不能条件 spawn。

**剩下 5 处为什么不换**：`for act in &data.config.rooms.acts` 那棵子树（三幕十五站）
含循环，而 `children![]` 的每个元素是一个 `Bundle`，循环产生的是**数量不定**的
子实体。判据：

> 静态骨架用 `children![]`；子节点数量由数据决定时留 `with_children`。

---

## 5. 五条反面教材

这一节比前面几节值钱：它们正好是**本仓库已经明令禁止的写法**，而它们出现在一个
被 star 过的开源项目里——说明这些错误很自然，防它们需要纪律。

### 5.1 用数据相等代替实体身份

`animator.rs` 的 `collect_card` 是全局 observer，每张牌翻面动画结束都会触发。
它拿"事件里那张牌"的方式是：

```rust
for (card, transform, …) in query {
    if card.rank == event.card.rank && card.suit == event.card.suit && … {
```

**遍历全部 52 个实体，用 rank + suit 匹配。** 52 次触发 × 52 次遍历 = 2704 次比较。

同一个文件里的 `pressed_card` 做对了：

```rust
let entity = entity_event.event_target();
if let Ok((mut card, …)) = query.get_mut(entity) { … }
```

用实体身份是 O(1)，用数据相等是 O(n) 且**依赖"数据唯一"这个不变量**——52 张牌
恰好无重复，一旦改成"两副牌"就同时收两张，而症状是"点一张，两张飞走了"。

本仓库没有同类问题：`face_ctx` 用 `slots.get(entity)`，`play_card` 里按 name 找
同名是**玩法规则**（同名即合成），不是身份查找。两者容易混，区分点在于：
**问的是"这张牌是谁"还是"场上有没有同名的"。**

### 5.2 逻辑耦合动画时长

```rust
animation_clip.add_event_fn(
    AnimationInfo::ANIMATION_DURATION + 0.1,
    |commands, _entity, _time, _weight| { commands.set_state(GameState::Win); },
);
```

"全部收完 → 切到胜利界面"这条逻辑，触发时刻写成了"动画时长 + 0.1 秒"。
改动画时长就改逻辑；动画被中断（`animation_player.stop()`）时这条逻辑**不会执行**，
而"52 张都收完了却不进胜利页"不会有任何日志。

本仓库的 `tick_toast` 用 `Timer` 与 `ttl` 自减，逻辑与表现时长是两个数——
**表现可以改，逻辑不动**。

### 5.3 每实体重复 add 相同资产

`CardBundle::new` 里每张卡都：

```rust
let back_material = materials.add(StandardMaterial {
    base_color_texture: Some(asset_server.load(Card::back_resource_name())),
    …
});
```

52 张牌的**背面完全相同**，于是 `Assets<StandardMaterial>` 里躺着 52 份一模一样的
材质（每个材质是一份 GPU bind group）。正解是 `deal` 里建一次、传进 `CardBundle`。

本仓库的卡面是 UI `Node` + `BackgroundColor`，没有材质资产，所以没有这个问题。
但"同一份资产重复 add"这个形状值得警惕——`resources/board/assets.rs` 是唯一的
资产入口，它存在就是为了防这件事。

### 5.4 `init_resource::<Assets<T>>()`

`main.rs:28`：

```rust
.init_resource::<Assets<CardMaterial>>()
```

`Assets<T>` 不归应用层注册，归 `AssetPlugin` 的 `init_asset::<T>()`。
`init_resource` 只在资源**不存在**时插入，于是这一行插入的是一个**孤儿
`Assets` 实例**——之后 `add` 进去的材质不会进渲染管线，而 `CardMaterial`
也确实从未被 `add` 过（`cards.rs` 顶部的 `#![allow(dead_code)]` 把它一起盖住了）。

正确写法是 `app.init_asset::<CardMaterial>()`。**类型没用、注册也没用，
两处一起被 `allow(dead_code)` 掩盖**——这是"静默"的典型形态。

### 5.5 其余三处小账

| 位置 | 问题 |
|---|---|
| `button_detector` 注册两次 | 两个 `run_if` 各注册一份系统实例；合并成一个 `in_state(Menu).or(in_state(Win))` 更清楚 |
| `win_menu` / `hello_menu` | 约 60 行几乎逐字重复（Node 骨架、字体、按钮），只差文案 |
| `pressed_card` 里的 `card.set_changed()` | `&mut Card` 的 `DerefMut` 已经标脏，这行多余 |

另有一处**不是 bug 但值得记**：`deal` 在 `OnEnter(Deal)` 里 spawn，
标记却是 `DespawnOnExit(GameState::Play)`。语义正确（"退出战斗时清掉"），
但代码位置让人以为"在 Deal 里建就在 Deal 里清"。清理标记该写**何时消失**，
不写**在哪建**——它做对了，只是没写注释说明这一点。

---

## 6. 闸门与实机

- `cargo fmt --all -- --check` 干净；
- `cargo clippy --workspace --all-targets -- -D warnings` 零错误；
- `cargo test --workspace` **562 项全绿**（与上一轮相同，本轮无新增测试——
  改动是装配与 spawn 写法，没有新的不变量可钉）；
- `cargo doc` 7 条旧警告，零新增。

实机：

| 场景 | 结果 |
|---|---|
| 主菜单（`TOG_CAPTURE_DELAY=7`） | 标题、开场白五行、四颗按钮、灰态「读取存档」、底部提示齐全 |
| 自动局 75 秒 | 整备 → 战斗 → 阵亡 → 整备 循环正常，跑到第 2 波，`panicked` / `B0001` 各 0 条 |
| 第一次尝试（状态注册放 `DefaultPlugins` 之前） | **构建期 panic**：`StateTransition schedule is missing`——见 §3.3 |

---

## 7. 改了什么想法

1. **"605 行能跑"不是"你也可以 605 行"。** 它没有配置、没有测试、没有分层，
   因为它没有 108 尊神、15 个配置文件和 560 条不变量。它的价值不在"省了什么"，
   在"**没有制造隐含顺序**"——这一条与代码量无关，4 万行也能做到。
2. **顺序依赖要分两类。** 构建期炸的留着（它不会漏过任何一次 `cargo run`），
   运行期静默跳过的必须消掉。我一开始想"消掉所有顺序依赖"，那是错的：
   `init_state` 依赖 `StatesPlugin` 消不掉，也不需要消。
3. **泛型工厂的条件是"行为相同"，不是"签名相同"。** 本仓库四个 face observer
   的注释早就写了"不合成泛型"，这一轮才想清楚它的**适用边界**在哪。
4. **反面教材比正面模式有信息量。** 十条模式里八条本仓库已经有了；五条反面教材
   却条条对着本仓库的既有纪律（实体身份 / 逻辑与表现分离 / 资产唯一入口 /
   `-D warnings`）。**一个项目做错了什么，比它做对了什么更容易迁移。**

## 8. 下一轮候选

- `ui/cards/panel.rs` 还有 10 处 `with_children`，其中"卡牌面板骨架"是纯静态的，
  可以按 §4 的判据过一遍；
- `main.rs` 剩下的顺序注释里，`bevy_kira_audio → SfxPlugin` 是**第二类依赖**
  （错了不响且不报错），值得加一条启动自检：通道资源存在但没系统驱动时打一行警告；
- 这个项目的 `Card` 是 `Component`，本仓库的 `Card` 是纯值——**同一个概念放在两个
  位置，因为"事实归属于谁"不同**（它删掉实体事实就没了，本仓库删掉实体下一帧
  又建回来）。这条对照可以补进 `docs/38` 的实体自足判据，作为正面例子的另一半。
