# 34 · 从 diplopod 看 ECS：实体是事实，系统是推理，表现是反应

> 参考实现：`E:\Projects\diplopod`（1568 行，11 个文件，Bevy 0.20.1）。
> 本文不是教程复述，而是把它与 `tog` 逐行对照后提炼的判据。
> 上一轮（`docs/33`）我写的五条判据方向是对的，但漏掉了最要命的一条：
> **表现不该是构造的参数，而该是对事实的反应。**

---

## 1. diplopod 只有三件事

通读 1568 行之后，它的全部代码可以压成三句话：

```rust
// ① 事实：spawn 只声明"这是什么、在哪"
commands.spawn((Food, position));

// ② 反应：有人关心 Food 出现了，于是把它画出来
pub fn add_mesh(food: On<Add<Food>>, positions: Query<&Position>, ...) { ... }

// ③ 推理：系统按组件集合筛选，互不知道对方存在
fn check_collision(heads: Query<(&mut DiplopodHead, &Transform)>, obstacles: Query<(Entity, &Transform, &Obstacle)>, ...) { ... }
```

注意 ① 里**没有任何表现**。`Food` 是零尺寸组件，`Position` 是逻辑格坐标。
一条食物出现在世界里，与它长什么样、用什么 mesh、什么颜色，完全没有关系。
画它的是 ②，一个挂在 `Add<Food>` 上的 observer。

再看 ③：碰撞系统不知道"吃到食物要播什么音"——它只写一条消息：

```rust
spawn_consumables_writer.write(SpawnConsumables { regular: true });
```

播音的是 `spawn_consumables` 里的三行 `commands.spawn((AudioPlayer(..), PlaybackSettings::DESPAWN))`。
**决策与副作用被消息隔开**，两边可以各自改、各自测。

---

## 2. 六条判据（附 diplopod 原文与 tog 现状）

### 判据 1 · 身份用零尺寸标记组件，不用 enum 分支

```rust
// diplopod/src/game/food.rs
#[derive(Component)]
pub struct Food;          // 零尺寸。它只回答"我是不是食物"
```

`Food` / `Poison` / `Superfood` / `Antidote` / `Wall` 五个都是零尺寸。
"哪些能吃"交给 archetype：`Query<Entity, With<Food>>`，不写 `match`。

**tog 现状**：`HandCard` 四态 enum 仍在 `Hand.slots: Vec<Option<HandCard>>` 里被 `match` 了上百次。
上一轮已挂上 `HeroFace`/`GearFace`/`EffectFace`/`TrickFace`，但查询侧还没接管——**组件挂了，没人查**。

### 判据 2 · 表现是对 `Add<T>` 的反应，不是 spawn 的参数

```rust
// diplopod/src/game/poison.rs
pub fn add_mesh(poison: On<Add<Poison>>, positions: Query<&Position>, mut commands: Commands, ...) {
    if let Ok(position) = positions.get(poison.entity) {
        commands.entity(poison.entity).insert((
            Mesh2d(meshes.add(Circle::new(TILE_SIZE * RADIUS_FACTOR))),
            colors.poison_outline.clone(),
            transform, Obstacle::Poison, OnGameScreen,
        ));
    }
}
```

注册一行：`.add_observer(poison::add_mesh)`。
**规则层永远不出现 `Mesh2d`、`ColorMaterial`、`TILE_SIZE`。**

**tog 现状**：全项目 `grep "On<Add"` = 0 处，`add_observer` = 0 处，`impl Command for` = 0 处。
`spawn_card()` 是一个 200 行的函数，它同时决定"这是哪张牌"和"这张牌画多宽、边框什么颜色、立绘区多高"。
于是每一个 spawn 点都被迫知道卡面版式——`fill_shop` 知道，`sync_hand_entities` 知道，
`gear_ui` 拆装备时**也差点要知道**（上一轮为了不让它知道，只好"只写视图，下一帧补建"）。

### 判据 3 · 集合归 World，Resource 只放"没有实体能代表的东西"

diplopod 里唯一的 `Vec` 资源是：

```rust
#[derive(Default, Resource)]
pub struct DiplopodSegments(pub Vec<Entity>);   // 有序的实体索引，不是数据
```

它存的是**顺序**（头 → 尾），而顺序是组件表达不了的。位置、方向、免疫计时全在实体上。

**tog 现状**（这一条差距最大）：

```rust
pub struct Roster { pub gods: Vec<GodEntry>, .. }     // 191 处调用
pub struct Shop   { pub offers: Vec<Option<Card>> }  // 35 处调用
pub struct Hand   { pub slots: Vec<Option<HandCard>> } // 113 处（本轮已删反向投影，见 docs/37）
```

`GodRoot { id }` 更典型——**实体只是一个指向 Resource 行的句柄**：

```rust
commands.spawn((GodRoot { id: god.id }, ...));
// 之后所有系统都要 roster.find(root.id) 才能拿到数据
```

diplopod 里没有任何一个实体需要"反查资源才知道自己是谁"。

### 判据 4 · 状态迁移 = 增删组件，不是改字段

diplopod 的蛇头：

```rust
#[derive(Component)]
pub struct DiplopodHead { pub direction: Vec2, pub immunity: Timer }
```

吃到解药 → `head.immunity = Timer::from_seconds(10.0 + remaining, ..)`。
"免疫中"不是一个 bool，是 `immunity.is_finished()`——**状态是数据的函数**。

**tog 现状**：`PrepareState`/`WarState`/`DiedState` 已经这么做了（上一轮的样板），
但 `GodEntry.awake: bool`、`Shop.offers[i] = None`、`hand.slots[s] = Some(..)` 还是"改字段"。
`offers[i] = None` 尤其糟：它用 `None` 表示"这一格空了"，而"空"是一种状态，
本该是 `remove::<HeroFace>()`——移除组件，archetype 自动把它移出查询。

### 判据 5 · 跨系统用 Message，不靠返回值手工传递

```rust
// diplopod/src/game.rs
#[derive(Message)]
struct SpawnConsumables { pub regular: bool }

// 决策方
spawn_consumables_writer.write(SpawnConsumables { regular: true });
// 执行方（另一个系统，run_if(on_message::<SpawnConsumables>)）
fn spawn_consumables(mut reader: MessageReader<SpawnConsumables>, ...) { ... }
```

**tog 现状**：上一轮我让 `play_card` 返回 `PlayResult { outcome, ops }`，再由 `apply_hand_ops` 施加。
这**不是** ECS 写法，是我手写了一个命令队列——而 Bevy 的 `Commands` 本来就是命令队列。
正确的形状是决策方 `commands.entity(card).remove::<InHand>()`，或写一条 `Message`。

### 判据 6 · 系统按动词切到最小，用 run_if 组合

```rust
.add_systems(Update, (
    diplopod::keyboard,            // 读键盘 → 写 direction
    diplopod::limit_immunity,      // 7 行：tick 计时器
    superfood::rotate_superfood,   // 4 行：转一下
    fading_text::fade_text,        // 15 行：淡出、到点 despawn
    game_over.run_if(on_message::<GameOver>),
).run_if(in_state(GameState::Game)))
```

最漂亮的一行是存档：

```rust
save_highscore.run_if(
    resource_changed::<Highscore>.and_then(not(resource_added::<Highscore>))
)
```

"变了才存，但插入那一帧不算"——**变化检测写在调度层，不写在系统里**。
我们上一轮在系统里拼字符串指纹判断"变了没"，正是这一条的缺席。

---

## 3. 为什么这六条合起来叫 ECS

不是"分了三个文件夹"。是**所有权与因果链**：

| | OOP 式 | ECS 式 |
|---|---|---|
| 数据住哪 | 一个对象的字段里 | 一组实体各自持有的组件里 |
| 谁能改 | `&mut self`，谁拿到引用谁改 | 只有持 `&mut Component` 的系统能改，编译器盯着 |
| 变化怎么传播 | 调用方手动通知 | archetype 变化 → 查询自动看见 |
| 表现从哪来 | 构造时传进去 | 观察者对着事实反应 |
| 怎么扩展 | 加分支 / 加字段 | 加组件 + 加系统，旧代码不改 |

最后一行是全部理由：**加一个新状态不该改任何已有系统**。
`add_observer(poison::add_mesh)` 这一行不会让 `check_collision` 变长一个字符。

---

## 4. 本轮的落地：observer 接管卡面

六条判据里，我们**得分为零**的是判据 2（表现不是事实的反应）。
全项目 `On<Add` / `add_observer` / `impl Command` 各 0 处。本轮先补这一条——
它不涉及数据所有权，风险最低，却是"代码写法"层面最明显的分水岭。

### 4.1 spawn 点不再知道卡面版式

```rust
// 改前：spawn 点必须把七个表现参数算好传进去
let card_e = spawn_card(
    commands, card, 132.0,
    card.cost <= stamina.current,   // 买不买得起
    0.0, Some(i),
    offer_is_deployed(card, roster), // 要不要高亮
    false,
);
commands.entity(card_e).insert((ChildOf(row), InShop, SlotIndex(i), HeroFace(card.clone())));

// 改后：一条 spawn 说完"哪张牌、第几格"
let card_e = commands
    .spawn((CardRoot, ChildOf(row), InShop, SlotIndex(i), HeroFace(card.clone())))
    .id();
```

买不买得起、要不要高亮、画多宽，全部由 observer 从资源里自己取：

```rust
fn on_hero_face_added(
    face: On<Add<HeroFace>>,
    faces: Query<&HeroFace>,
    slots: Query<(&SlotIndex, Has<InShop>)>,
    stamina: Option<Res<Stamina>>,
    roster: Option<Res<Roster>>,
    deploy: Option<Res<Deploy>>,
    mut commands: Commands,
) { /* 推导 FaceCtx，再 build_hero_face */ }
```

`FaceCtx` 的五项全部是**推导量**，不是入参：宽度看 `InShop` 有没有、
高亮看 `Roster` 里有没有同名的、选中看 `Deploy.selected == Some(slot)`。

### 4.2 四个 Face 各挂一个 observer

`HeroFace` / `GearFace` / `EffectFace` / `TrickFace` 各一个 `On<Add<T>>`。
合不成一个泛型 observer（`On<Add<T>>` 的 T 各不相同），但好处是
**加一种牌不用改任何 spawn 点**：写个新 Face 组件、挂一个 observer 就完了。

### 4.3 `fill_shop` 少两个参数

```rust
// 改前
fn fill_shop(commands, row, shop: &Shop, stamina: &Stamina, roster: &Roster)
// 改后
fn fill_shop(commands, row, shop: &Shop)
```

省这两个参数不是省字：它意味着"货架怎么铺"改不动"卡面怎么画"。
上一轮 `gear_ui` 拆装备时差点被迫知道卡面版式，只好退成
"只写视图、下一帧补建"——那个退让的根因就在这里。

---

## 5. 待办：三处 Resource-Vec

这三处是**数据所有权**层面的问题，不是写法问题。按规模排序：

| 项 | 调用点 | 卡在哪 |
|---|---|---|
| `Roster.gods: Vec<GodEntry>` → 实体 | 191 | `GodRoot { id }` 是"指向 Resource 行的句柄"，去掉它要同时改 `tog-core` 的单位 id 映射 |
| ~~`Hand.slots` → 删投影~~ | ~~113~~ | **本轮完成**：`systems/card_view.rs` 149 行整文件删除，同步改成比内容；`Hand.slots` 保留为规则真源（单写者），理由见 `docs/37 §6.2` |
| `Shop.offers: Vec<Option<Card>>` → 实体 | 35 | 只被 `ui/` 三个文件读，最小的一处。`init_cards` 在 UI 之前上货，需要把"上货"从构造器挪成系统 |

`Shop` 那一处的最小，且能顺带删掉 `pending_refill: Vec<usize>`——
**"待补货"就是"没有 `HeroFace` 的格"**，一条查询就能问出来。
这是判据 4 的典型收益：一个状态字段消失，因为它本来就是一个可查询的事实。

另外两处不属于卡牌域，单独立项：

- `Toast::show/warn/awake`（72 处）是 `&mut self` 方法，应改实体 + `Lifetime`；
- `refresh_card_ui` 是 100+ 行的"上帝系统"，应按动词拆开，用
  `resource_changed::<T>` 驱动，而不是在里面拼指纹。

---

## 6. 补记：`entities/` 被删掉了（2026-12-09 第四批）

判据 1（身份用零尺寸标记组件）反过来读还有一层含义：**实体是 `Entity(u64)`，
不带字段**。既然如此，"实体层"这个文件夹名就是错的——里面装的只能是
Resource 和它们的值对象。这一批把那三份文件按"这东西到底是什么"拆了。

| 原文件 | 拆成 |
|---|---|
| `entities/board.rs` 1643 行 | `resources/board.rs`（Roster/GodEntry/MergeBook/BoardShape/GodAssets）+ `components/god.rs`（+`spawn_god`）+ `systems/board.rs`（插件与装配）+ `ui/board_view.rs`（格子/河神/发光）+ `delegates/board_input.rs`（数字键选神） |
| `entities/card.rs` 307 行 | `components/card.rs`（`Card`/`GearCard`/`EffectCard`/`HandCard` 作组件载荷）+ `resources/card.rs`（`CardPool`/`Hand`） |
| `entities/enemy_preview.rs` 958 行 | `resources/enemy.rs`（数据）+ `systems/enemy_preview.rs`（生成）+ `components/enemy.rs`（标记）+ `ui/enemy_view.rs`（摆模型） |

新增一层 `resources/`，与 `components/` 同层。规矩一句话：
**数据挂在谁身上，就和谁住一起**——只作资源字段的（`GodEntry`）跟资源同文件，
同时是组件载荷的（`Card`）跟组件同文件。不另开 `model/` 第六层。

### 这一批**没有**动的

`Roster.gods: Vec<GodEntry>` 还是 `Vec`。目录改名不等于真源转移：
`GodRoot { id }` 仍然是一个"指向 Resource 行的句柄"，这正是 §5 第 1 项
（191 处调用点）。**先把家安对，再动所有权**——两件事混在一次提交里，
出问题就无法归因。
