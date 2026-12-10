# 38 · diplopod 精读：实体自足，以及对账系统的终局

> 起因：`docs/37` 已经判定"病灶不在 `food.rs` 那一层，而在双写者"。这一轮把
> `E:\Projects\diplopod` 全部 11 个文件、1568 行读完，目的是把那份判断**下沉成
> 可复用的判据**，并沿判据把本项目剩下的对账痕迹清掉。
>
> 读法：§0 是一句话结论，§2 是 diplopod 的九条做法（带行号），§3 是逐条对照，
> §5 是 diplopod 自己的缺陷（不盲目崇拜），§6 是本轮最贵的那条判据，
> §7 是落地的四处改动。只想看结论读 §0 与 §6。

---

## 0. 一句话结论

**diplopod 之所以"看起来完全 ECS"，是因为它的实体是事实；本项目之所以还残留
面向对象的观感，是因为本项目的实体是投影、事实在 Resource 里。**

这个差别不是风格问题，它有一个可执行的判据：

> **删掉那个实体，事实还在吗？**
>
> - diplopod 删掉 `Food` 实体 → 那个食物就不存在了。**事实与实体同生共死。**
> - 本项目删掉手牌实体 → `Hand.slots[i]` 还是那张牌，下一帧 `sync_hand_entities`
>   把它建回来。**实体是可再生的**，所以它不是事实。

于是本项目必然会有一个 diplopod 没有的东西：**对账系统**
（`sync_hand_entities` / `sync_shop_entities`）。而"面向对象"的全部观感，
都是这个对账系统的副产品——它是 MVC 里的 View 同步器，只不过写成了 Rust。

本轮不去取消对账（理由见 §6.2），而是给对账立三条纪律，并按纪律清掉四处残留。

---

## 1. 证据边界

读完的是 `src/` 全部：`main.rs`(102) · `game.rs`(473) · `highscore.rs`(235) ·
`menu.rs`(246) · `game/{antidote,fading_text,food,poison,superfood,wall}.rs` ·
`game/diplopod.rs`(219)。合计 1568 行。

没有动态验证（不改它、不跑它）：所有结论都来自静态阅读，行号可复核。
凡是我推断而非读到的地方，文中标了"推断"。

---

## 2. diplopod 的九条做法

每条给**代码事实（文件:行）→ 判据 → 反例**。反例写的是"不这么做会长出什么"，
因为判据只有在能说出反面时才有约束力。

### 2.1 实体 = 标签 + 数据，没有"类型"

```rust
// food.rs:8
#[derive(Component)] pub struct Food;      // 零字段
// game.rs:220
commands.spawn((Food, position));          // 标签 + 数据，两个组件
```

`Food` 不带 `position` 字段。位置是**另一个组件**，谁都能读、谁都能写。

**判据**：数据不隶属于标签。`Query<&Position, With<Food>>` 与
`Query<&Position, With<Poison>>` 是两条查询，但它们读的是同一份 `Position`。

**反例**：`struct Food { position }` —— 于是"移动食物"必须走 `Food` 的方法，
而"找出所有位置"必须遍历 `Food`/`Poison`/`Wall` 三个类型各一次。

### 2.2 出生意向与出生落实分离

```rust
// game.rs:220  spawn 点只声明"这里有个食物"
commands.spawn((Food, position));
// food.rs:10   表现由"这件事发生了"触发
pub fn add_mesh(food: On<Add<Food>>, positions: Query<&Position>, ...) {
    commands.entity(food.entity).insert((
        Mesh2d(...), colors.food.clone(), transform,
        Obstacle::Food, OnGameScreen,
    ));
}
```

spawn 点不知道圆圈多大、什么颜色、要不要跟随清屏。它只知道"第 3 波刷了一个食物"。

**判据**：**派生出来的组件是事实的后果，不是意向的一部分。**
`Obstacle::Food` 由 observer 插，不由 spawn 点插——因为"碰撞系统怎么分类它"
是碰撞系统的事，不是刷怪系统的事。

### 2.3 派生组件按**消费者**命名，不按生产者

```rust
// game.rs:94
enum Obstacle { Food, Poison, Superfood, Antidote, Wall }
// game.rs:317  碰撞只认识这一个抽象
obstacles: Query<(Entity, &Transform, &Obstacle)>,
```

`check_collision` 里**没有一处**提到 `Food` / `Poison` / `Wall`。要知道"刷怪系统
都刷了什么"，看 `game.rs:189` 的 `setup_game`；要知道"碰撞怎么分派"，看 `Obstacle`。
两个问题两个答案，谁也不需要在对方文件里出现。

注意这里 `Food` 标签与 `Obstacle::Food` **不是重复**：前者用于触发与筛选
（`On<Add<Food>>`、`Query<_, With<Superfood>>`），后者用于分派（`match`）。
Bevy 没有"按组件集合 match"的语法，所以"一个标签 + 一个分派枚举"是两种职责，
不是一个事实写两遍。

**判据**：消费者声明它要的抽象，实体在出生时把自己**注册**进那个抽象。

**反例**：碰撞系统直接 `match` 五个具体类型 —— 加一种可吃的东西就要改碰撞。

### 2.4 没有 update / sync，也没有"对账"

全项目搜 `fn sync_` / `fn update_`：只有 `rotate_superfood`（`superfood.rs:38`）、
`move_antidote`（`antidote.rs:47`）、`movement`（`diplopod.rs:149`）、
`limit_immunity`（`diplopod.rs:181`）、`change_color_during_immunity`、
`fade_text`。**没有一条是"把 A 对齐到 B"。**

三处最常见的动作都是**就地改**：

```rust
// superfood.rs:41   旋转
transform.rotate(Quat::from_rotation_z(1.5 * delta));
// antidote.rs:73    移动
*transform = new_transform.with_translation(...);
// diplopod.rs:163   蛇头前进
head_pos.translation.x += head.direction.x * TILE_SIZE;
```

**判据**：投影只在"事实发生的那一刻"做一次，之后各自独立演化。
`Transform` 的写者是明确的——谁动谁写，且每个量只有一个系统动它。

**反例**：每帧比较"该在哪"与"现在在哪"，不一致就写。这就是对账，
它需要一个"该在哪"的副本常驻，而那个副本与实体永远可能不一致。

### 2.5 消息承载"发生"，不承载"该做什么"

```rust
// game.rs:112
#[derive(Message)] struct SpawnConsumables { pub regular: bool }
// game.rs:332  碰撞只报告"吃到了"，不管补货怎么补
spawn_consumables_writer.write(SpawnConsumables { regular: true });
// game.rs:251  补货自己带齐依赖
fn spawn_consumables(segments, reader, obstacles, diplopod, superfood, antidotes, ...)
```

`check_collision` 因此不需要 `LastSpecialSpawn`、不需要"找空位"、不需要
`Sounds.special_spawn`。它的参数表因此短了四项。

**判据**：跨系统传**事实**，让收到事实的人带自己的依赖。
不是"传指令"——`SpawnConsumables { regular }` 里没有"补在哪"，那是收方的决定。

### 2.6 `Command` 只用于系统参数表达不了的世界级访问

```rust
// diplopod.rs:42
pub struct SpawnDiplopodSegment;
impl Command for SpawnDiplopodSegment {
    fn apply(self, world: &mut World) {
        let segments = &world.resource::<DiplopodSegments>().0;   // 读上次结果
        let is_head = segments.is_empty();
        let position = if is_head { START_POSITION }
                       else { *world.get::<Transform>(*segments.last().unwrap()).unwrap() };
        let mut segment = world.spawn((DiplopodSegment, position));  // 立刻 spawn
        if is_head { segment.insert(DiplopodHead::default()); }
    }
}
```

它必须读"上一次 spawn 的结果"再决定这一次 spawn 在哪。系统参数表达不了
（`Commands` 是延迟的，`Query` 看不到本帧新实体），所以下沉到 `Command`——
`apply` 拿的是 `&mut World`，同步。

**判据**：**当系统参数表达不了时就下沉，而不是随手写个 helper 函数。**
helper 拿不到 `&mut World`，会退化成"再抄一份状态"。

### 2.7 hook 管顺序敏感，observer 管顺序无关

```rust
// diplopod.rs:35  同步 hook：插段的那一刻就把 Entity 推进列表
#[component(on_add = on_add_diplopod_segment)]
fn on_add_diplopod_segment(mut world: DeferredWorld, HookContext { entity, .. }) {
    world.resource_mut::<DiplopodSegments>().0.push(entity);
}
// food.rs:10  延迟 observer：命令 flush 之后统一挂表现
pub fn add_mesh(food: On<Add<Food>>, ...)
```

差别不是"哪个更潮"，是**必须同步**：`setup_game` 里 `commands.queue(SpawnDiplopodSegment)`
连排若干次，每一次都要读 `DiplopodSegments` 的**最新**长度来决定 `is_head`
与"接在谁后面"。用 observer 的话，几次 queue 之间列表还没更新，蛇会全叠在头的位置。

**判据**：同一条命令流里后续步骤要读它的 → hook；只是"有人关心这件事发生了" → observer。

### 2.8 `run_if` 把触发条件搬到装配处

```rust
// game.rs:158
game_over.run_if(on_message::<GameOver>),
// game.rs:167
diplopod::movement.run_if(on_timer(Duration::from_millis(75))),
// game.rs:144
toggle_pause.run_if(input_just_pressed(KeyCode::Space).or_else(input_just_pressed(KeyCode::P))),
```

系统体里没有"要不要做"的判断。`game_over` 的第一行就是 `reader.read()`。

**判据**：触发条件是**装配的事实**，不是系统内部的 `if`。写进 `if` 之后，
"这条系统多久跑一次"就只能靠读函数体回答，而调度器完全不知道。

### 2.9 状态标记 + 一次性清屏

```rust
// game.rs:104
#[derive(Component)] struct OnGameScreen;
// game.rs:174
.add_systems(OnExit(GameState::Game), despawn_screen::<OnGameScreen>)
// main.rs:98
fn despawn_screen<T: Component>(to_despawn: Query<Entity, With<T>>, mut commands: Commands)
```

一个标签管住该屏幕上的一切——**包括音频实体**（`antidote.rs:87` 的
`AntidoteSound` 同时挂 `OnGameScreen`）。离场时一把清，不需要逐个系统记得清理。

**判据**：生命周期用标签表达，退出用一个泛型系统收口。

---

## 3. 逐条对照本项目

| # | diplopod | 本项目 | 判定 |
|---|---|---|---|
| 2.1 | `struct Food;` + 独立 `Position` | `HeroFace(Card)` 等四组件 + `SlotIndex` | **一致**（`Card` 15 字段是载荷大小差异，见 `docs/37 §6.1`） |
| 2.2 | `add_mesh(On<Add<Food>>)` | `on_*_face_added` 四个 observer | **一致** |
| 2.3 | `Obstacle` 由 observer 插 | **缺**：消费者直接 match Face | **欠账**，见 §8 |
| 2.4 | 无 sync 系统 | `sync_hand_entities` / `sync_shop_entities` | **结构性差异**，见 §6 |
| 2.5 | `SpawnConsumables { regular }` | `PlayRequest` / `SpecialPlay` / `EquipRequest` | **一致** |
| 2.6 | `impl Command for SpawnDiplopodSegment` | `impl Command for ...` 未见；改用 `HandOp` 清单 | **本项目更严**，见 §4.2 |
| 2.7 | hook + observer 分工 | 只有 observer，`DiplopodSegments` 那一角色由 `Hand` 承担 | **部分一致**，见 §6.2 |
| 2.8 | `run_if(on_message)` | `SimSet` 显式集，但四条 UI 系统**每帧无条件跑** | **本轮修掉**，见 §7.3 |
| 2.9 | `OnGameScreen` + `despawn_screen::<T>` | `OnGameScreen` 同类做法 | **一致** |

九条里，**七条已经对齐**，一条是本轮修的（2.8），一条是结构性差异（2.4）。

---

## 4. 本项目其实更 ECS 的三处

精读的诚实结论之一：不是处处都该学。有三处本项目的做法比 diplopod 更接近
"状态只有一个写者"。

### 4.1 交互结算：事务清单 vs 就地改

diplopod `check_collision` 的五个分支各自 `despawn` + `queue` + `write` + `spawn(音频)`，
写在同一段 `match` 里。中途任何一步出问题，世界已经半改。

本项目 `play_card` 返回 `PlayResult { outcome, ops }`，`ops: Vec<HandOp>` 是
**变更清单**，由 `apply_hand_ops` 一处施加。任何一条拒绝路径 `return`，
`ops` 随之丢弃——"要么全做、要么全不做"是构造成立的，不需要手写回滚。

### 4.2 消息驱动音频 vs 内联 spawn

diplopod 在每个碰撞分支里 `commands.spawn((AudioPlayer(sounds.eat_food.clone()), ...))`。
本项目有独立的 `systems/sfx.rs`，碰撞只管发事实。

### 4.3 收尾集显式声明 vs 注册顺序

diplopod 的顺序靠注册顺序（`game.rs:140-173` 那一大片元组）。本项目有
`configure_sets(Update, (Derive, Input, Equip, Project).chain())`，
"界面收尾必须最后"是声明过的事实。

---

## 5. diplopod 自己也不完美

保持诚实：读得越细，越能看到它的问题。**其中第 2 条直接对应本项目本轮修掉的一个缺陷。**

### 5.1 `DiplopodSegments(Vec<Entity>)` 是双写者

`diplopod.rs:17` 存 `Vec<Entity>`，由 hook 只 push（`diplopod.rs:39`）、
由 `game_over` 手动清（`game.rs:433` `segments.0 = Vec::new()`）。
实体被 `despawn` 时**没人从 Vec 里移除**——`Vec` 里会留下悬垂 `Entity`。
它今天不出错，只是因为整屏 despawn 与 `Vec::clear()` 恰好配对。
diplopod 在本项目最反对的那条判据上，自己犯了同一个错。

### 5.2 `Obstacle` 与 `Food` 的双重分类被**两个消费者**共用 → 认错实体

这不是 diplopod 的 bug，而是"一个组件两个语义消费者"的通用陷阱。
本项目的 `OfferBg` 正好踩中：卡面要它（`click_offer` 反查下标）、空框要它
（上底色）。于是 `sync_shop_entities` 里"按槽位找空框"会找到**牌本身**，
同一张牌被 `despawn` 两次。

实测：自动局 45 秒 **27 条** `Encountered an error in command: Entity despawned`。
给空框一个正面标记 `EmptyOfferSlot` 之后 **0 条**（§7.4）。

### 5.3 消息读一半

```rust
// game.rs:444
if let Some(rumble) = rumble_reader.read().next() { ... }
```

`read()` 已经把游标推到末尾，`.next()` 只取第一条——同一帧两条 `Rumble`
只响一次。同理 `game.rs:262`、`game.rs:418`。**用 `for` 才对。**

### 5.4 浮点相等判自撞

```rust
// game.rs:166
if segment_positions.contains(&head_pos.translation) && (head.direction.x != 0.0 || ...)
```

`Vec3` 的 `PartialEq` 逐位比较浮点。今天成立是因为位置由 `+= TILE_SIZE`
累加得到、误差不扩散；换一种算法（插值、速度积分）就会静默失效。

### 5.5 一个系统干七件事

`game.rs:407` `game_over` 有 8 个参数、`#[allow(clippy::too_many_arguments)]`
（`spawn_consumables` 同样），干的事是：播音效、发震动、写 lastscore、
写 highscore、清 `last_special_spawn`、清 `segments`、切状态。
与本项目 `refresh_card_ui` 同一个病，本轮在 §7.3 治了本项目那一份。

### 5.6 `u32` 减法不设防

`game.rs:281` `segments.0.len() as u32 - last_special_spawn.0`。今天
`last_special_spawn` 由 `(len / N) * N` 算出、且 game_over 会归零，
所以不会下溢；但这是**"靠调用顺序保证不 panic"**，不是类型保证。

---

## 6. 最贵的一条：实体自足

### 6.1 判据

> **删掉这个实体，事实还在吗？**

| | diplopod | 本项目 |
|---|---|---|
| 实体删掉 | 食物没了，蛇头位置退了 | `Hand.slots[i]` 仍是那张牌 |
| 下一帧 | 什么都没有 | `sync_hand_entities` 建回来 |
| 结论 | **实体是事实** | **实体是投影，事实在 Resource** |

这条判据比"集合归 World"更本质。它是**唯一**能把"看起来像 ECS"与
"真的是 ECS"分开的检验，而且只需要一行 `despawn` 就能做。

### 6.2 为什么不取消对账（`docs/37 §6.2` 的重述与加固）

因为本项目的规则层要**脱离 `World` 做断言**：544 个测试里绝大多数不建 `App`。
`play_card`、`auto_buy_pick`、`Shop::affordable` 都是纯函数，读 `&Hand` / `&Shop`。
把 `Hand.slots` 改成 `Vec<Option<Entity>>`，这些函数就必须吃一份"查询快照"——
而那份快照就是 `Hand`。绕一圈回到原地，只多了 91 处改动。

所以对账留下。**留下就要立规矩**，否则它会长回 MVC。三条：

| # | 纪律 | 违反时的症状 | 本轮 |
|---|---|---|---|
| 1 | 对账**只在该发生时**发生 | 每帧 O(n²) 比较 + 每帧 `format!`，`refresh_card_ui` 七件事 | §7.3 |
| 2 | 对账之外，**实体能回答的就问实体** | observer 把实体换成下标再回查模型 | §7.1 |
| 3 | 规则函数**只收它要的那一份** | `play_card` 收整个 `Hand`，再用 `slot` 反查 | §7.2 |

### 6.3 "回查模型"为什么是面向对象

```text
// 旧：事件给了实体，立刻扔掉
PointerClick { entity } → SlotIndex → Hand.slots[i] → match HandCard
                        ↑ 实体只被当索引用
```

这是 MVC 的 View→Model 依赖：视图必须回查模型才能决定做什么。
diplopod 的 `check_collision` 反过来——`Obstacle` 就在实体上，
**事件给的东西本身就够用**。

判据：**手势层的问题（"我点到了什么"）必须由实体回答；
规则层的问题（"这能不能打出去"）才去问模型。**

---

## 7. 本轮落地的四处改动

### 7.1 observer 不再回查手牌模型（`ui/cards/interact.rs`）

```rust
// 前
cards: Query<&SlotIndex>,   hand: Res<Hand>,        // 8 个参数 + #[allow(too_many_arguments)]
let card = cards.get(event.entity)?;
if hand.slots.get(card.0)...is_none() { return; }
if !matches!(hand.slots.get(card.0)..., Some(HandCard::Hero(_))) { ... }

// 后
cards: Query<(&SlotIndex, Has<HeroFace>), With<InHand>>,   // 7 个参数，allow 消失
let (card, hero) = cards.get(event.entity)?;
if !hero { ... }
```

`start_drag` 同步收紧（7 → 6 个参数）。

丢掉的那条 `hand.slots[槽位].is_none()` 守卫不需要替代品：槽位被清空但实体还在
只可能发生在同一帧内（清视图在 `Input`、删实体在 `Project`），玩家点不到；
而 `play_card` 与 `SpecialPlay` 的处理者各自都会重新验一次槽位——
那是规则层的职责，不是手势层的。

**`end_drag` 有意保留 `Res<Hand>`**，理由写进了 `DragEnd` 的字段文档：
拖拽的生命周期比实体身份长（`start_drag` 记槽位，中间可能过几帧，期间实体
可能被 `sync_hand_entities` 换掉）。判据是
**"实体能回答的时候问实体，实体可能不在了的时候问槽位"**。

### 7.2 `play_card` 收 `&Card`，不收 `&Hand`（`systems/deploy.rs`）

```rust
// 前
fn play_card(roster: &mut Roster, hand: &Hand, deploy, slot, cell, ctx)
// 后
fn play_card(roster: &mut Roster, card: &Card, deploy, slot, cell, ctx)
```

"这一格现在是什么"收敛成一处：

```rust
fn hero_at(hand: &Hand, slot: usize) -> Result<&Card, &'static str> {
    match hand.slots.get(slot).and_then(Option::as_ref) {
        Some(HandCard::Hero(card)) => Ok(card),
        Some(_) => Err("这张牌直接点它就能用，不用选格子"),
        None => Err("这张牌已经打出去了"),
    }
}
```

五条入口（点击格 / 双击 / 拖拽 / `Enter` / 自动布阵）与四个测试夹具共用它，
两句拒绝话术因此只有一份。

**两条守卫被类型消掉了**，不是被删掉：

- `hand.slots[slot].is_none() → 自愈`：`card: &Card` 取到就意味着那一格此刻有这张牌。
- `let HandCard::Hero(card) = taken else { 放回去 }`：`hero_at` 已经挡掉非英雄牌。

第二条尤其值得记：它原本是"取错了再放回"的回滚分支，而**回滚分支是
"牌凭空消失"这类 bug 的唯一产地**。现在"取不到就不往下走"，
回滚这件事不存在了。

判据：**能靠签名排除的状态，不要靠运行时再查一遍。**

### 7.3 刷新系统按数据源拆三条 + `run_if`（`ui/cards/refresh.rs`、`ui/cards.rs`）

`refresh_card_ui` 一条系统管七件事：商店显隐、体力文本、人口提示、升级按钮、
天赋进度、提示行、货架底色。它的两个参数包（`CardWorld` / `CardNodes`）
正是"把七件事挤进一个签名"的产物。

拆成：

| 系统 | 读 | `run_if` |
|---|---|---|
| `show_shop` | `Shop` | `resource_changed::<Shop>` |
| `refresh_card_texts` | `Stamina` / `Pilot` / `GameData` / `Toast` | `Stamina` ∨ `Pilot` ∨ `Toast` 变过 |
| `tint_offer_bg` | `Shop` / `Stamina` | `Shop` ∨ `Stamina` 变过 |

`CardWorld` / `CardNodes` 两个 `SystemParam` 一并删除。留下的 `CardWallet` 是
真需要的：买一张牌就是同时改商店、手牌、体力、提示，四者同生共死。

对账系统也上了条件：

```rust
(
    sync_hand_entities.run_if(resource_changed::<Hand>),
    sync_hand_layout.run_if(resource_changed::<Hand>),
    sync_shop_entities.run_if(resource_changed::<Shop>),
).chain().in_set(SimSet::Project)
```

**判据**：对账系统常驻，等于承认"模型和视图从来没有被信任过一致"。
至少要让对账**只在事实变过时**发生。

#### 代价，以及为什么它不是 bug

`run_if` 换来一条新约束：**对账不再修复"脱轨的删除"**。以前谁把一张手牌实体
删掉，下一帧就补回来；现在只有 `Hand` 变过才补。

生产代码里三处删除（`drop_hand_entity` 的三个调用点）都**先写** `Hand.slots`，
所以没有脱轨路径。`手牌实体只在视图变过时才对齐` 这条测试就把那句"没有"
钉住了：它先只删实体、不碰视图，断言这一帧**不该**补回来。

#### 首帧风险与实测

`resource_changed` 在**首次运行**是否成立，取决于资源插入那一刻的 change tick
与系统 `last_run` 的比较——Bevy 里 `Tick(0)` 是个边界，读文档判断不了。
写错的表现是"界面一片空白，直到玩家买第一张牌"，且不报错。

所以 `商店显隐只在开关变过时才写` 与 `手牌实体只在视图变过时才对齐` 两条测试
**把系统挂进 `Update` 跑 `app.update()`**，而不是 `run_system_once`——后者绕过
`run_if`，测了个寂寞。实测两条的首帧断言都成立（§9）。

### 7.4 `OfferBg` 的双消费者缺陷（`ui/cards/panel.rs`、`components/card.rs`）

`OfferBg` 同时被卡面（`click_offer` 反查下标）与空框（`tint_offer_bg` 上底色）
使用，于是**两种实体**都有它：`face.rs:322` 插在卡牌根实体，
`panel.rs` 的 `spawn_empty_slot` 插在空框。而 `sync_shop_entities` 的 `slots`
查询是 `With<OfferBg>` ——它必然命中**牌本身**。

后果：`(Some(want), _)` 分支先 `despawn(card)`、再 `despawn(slot_box)`，
而 `slot_box` 就是那张卡 —— 同一实体 despawn 两次；真正该删的空框（若存在）被跳过。

#### 第一版修错了，这里记下来

第一反应是加补集：`(With<OfferBg>, Without<CardRoot>)`。它**能让测试变绿**，
但定义的是"凡是带 `OfferBg` 又不是卡的"。将来任何新实体（锁定格、预售价签）
只要带了 `OfferBg` 就会被当成空框——**而那个错误不会报错，只会删错东西**。
补集判据的毛病正是这个：它不描述"它是谁"，只描述"它不是什么"。

#### 落地的写法：正面标记

```rust
// components/card.rs
/// 「已购入」占位框。
#[derive(Component)] pub(crate) struct EmptyOfferSlot;

// panel.rs
slots: Query<(Entity, &SlotIndex), With<EmptyOfferSlot>>,
```

这与 diplopod 的 `OnGameScreen`（`game.rs:104`）同源：**要按某件事筛实体，
就给它一个说的是那件事的组件**，不要用一串 `Without` 去逼近它。
顺带也绕开了 clippy 的 `type_complexity`——那个警告其实是对的，
`(With<A>, Without<B>)` 这种形状本身就是"我说不清它是什么"的信号。

实测（自动局，`TOG_AUTOPLAY` 等全开，5 波 / 6 买 6 补）：

| | 时长 | 成交 | `Entity despawned` WARN | panic | `B0001` |
|---|---|---|---|---|---|
| 修复前 | 45 s | — | **27** | 0 | 0 |
| `Without<CardRoot>` | 55 s | 6 买 6 补 | 0 | 0 | 0 |
| **`EmptyOfferSlot`（最终）** | 60 s | 6 买 6 补 | **0** | 0 | 0 |

这是本轮唯一一处**用户看不见**的缺陷：它不改变场上状态（第二次 despawn
被错误处理器吞掉），只制造日志噪音，并且掩盖了"该删的空框没删"这条意图。
判据（§5.2）：**一个组件被两个语义不同的消费者共用时，至少有一个消费者
需要自己的筛选依据**——而且那个依据应该是正面的。

---

## 8. 剩余欠账（更新 `docs/37 §7`）

| 项 | 规模 | 状态 | 第一步 |
|---|---|---|---|
| `refresh_card_ui` 上帝系统 | 1 处 | **本轮完成** §7.3 | — |
| `sync_*` 每帧无条件对账 | 3 条 | **本轮完成** §7.3 | — |
| 手势层回查模型 | 2 个 observer | **本轮完成** §7.1 | — |
| 规则函数持整份模型 | `play_card` 等 5 入口 | **本轮完成** §7.2 | — |
| `OfferBg` 双消费者 | 1 处 | **本轮完成** §7.4 | — |
| `Shop.offers: Vec<Option<Card>>` → 实体 | 55 处 | **决定不做**（`docs/42 §1/§5.1`）：写者只有 `shop.rs` 一处，实体化是拿最贵的办法解最便宜的问题 | — |
| `Roster.gods: Vec<GodEntry>` → 实体 | 153 处 | **改用访问器，不实体化**（`docs/42 §5`）：字段私有 + 同名 `gods()` + 六个写意图；判据是"读者要不要 `With<…>` 过滤、数量是否随负载增长" | — |
| `Toast::show/warn/awake`（`&mut self` + 三个魔法数 2.6/3.4/4.2） | 77 处 | **本轮完成**（`docs/42 §3`）：三态枚举 + 一张 `secs()` 表；三个方法名保留，调用点一行未改；数值进 RON 仍欠 `docs/07 §7` | — |
| 2.3 消费者抽象（`Obstacle` 那一角色） | 3 个 observer + 1 条 16 参系统 | **下一轮完成**（`docs/39`） | 见下 |
| `sync_shop_entities` 的 O(n²) | 1 处 | **决定不做** | 见下 |

**一条已在 `docs/39` 完成、一条决定不做，两条都留原文，免得下一轮当成漏洞重复补：**

1. **2.3 的消费者抽象 —— 已在 `docs/39` 完成。** 做法与这里预判的一致：
   `SpecialPlay` 拆成 `OpenTrick` / `UseEffect`（`EquipRequest` 本来就有），
   每种牌一条消费者；分派依据落到实体上的 `PlayKind` 组件，
   于是点击、拖拽、自动局三条入口都不再 `match` 牌种。
   原文（当时的判断）如下：

   diplopod 用一个 `Obstacle` 枚举让碰撞系统不认识具体类型。
   本项目对应的消费者是 `resolve_special_plays` 里的 `match card`（4 臂）与
   `match e.kind`（8 臂）。Bevy 没有"按组件集合 match"，要让消费者不认识类型，
   只能拆成 N 条带 `With<Face>` 过滤的系统 **加** N 条消息——即
   `SpecialPlay` 拆成 `OpenTrick` / `UseEffect` /（已有的）`EquipRequest`。
   这是**下一轮**的活：它要动 3 个 observer、1 条 16 参数系统、13 处测试。
   收益是"加一种牌不改那个 match"，够大，但不该和本轮混在一起。
2. **`sync_shop_entities` 的 O(n²)。** `shop.offer_count` 是 3。
   内层 `find` 最多 3 次比较，加上本轮的 `run_if`，这条代码每秒执行次数从 60
   降到"只在买卖时"。改成索引表是纯粹的代码洁癖，收益为零而风险非零。

---

## 9. 验证

- `cargo fmt --all -- --check` 干净；
- `cargo test --workspace` **547 项全绿**（+3 条新测试）；
- 三条新测试都验证过"拆掉修复会红"：
  | 测试 | 拆掉什么 | 红在哪 |
  |---|---|---|
  | `商店显隐只在开关变过时才写` | 去掉 `run_if` | `left: Some(None) / right: Some(Grid)` |
  | `手牌实体只在视图变过时才对齐` | 去掉 `run_if` | `left: 1 / right: 0` |
  | `货架每格恰好一个实体且空框带正面标记` | 从 `spawn_empty_slot` 删掉 `EmptyOfferSlot` | `第 1 格是空框，必须带 EmptyOfferSlot…` |
- `cargo clippy --workspace --all-targets -- -D warnings` 与
  `--features tog-game/inspector` 两次零错误；
- 实机（`TOG_AUTOPLAY` + `TOG_AUTOFLOW` + `TOG_AUTO_DEPLOY` + `TOG_AUTO_TALENT`，
  连跑 55 秒，6 买 6 补）：无 panic、无 `B0001`、`Entity despawned` WARN 为 **0**。

---

## 10. 读完 diplopod 之后，我改了什么想法

上一轮（`docs/37`）的结论是"性质相同，形状不同"。这一轮读完，把它拆得更细：

1. **"形状"是可以量化的，量具就是那条 `despawn` 判据。** 不用讨论"哪个更像 ECS"，
   删一个实体看事实还在不在就够了。
2. **对账不是原罪，常驻的对账才是。** 只要它"只在该发生时发生"，并且
   手势层与规则层都不绕过实体去回查模型，MVC 的观感就消失了。
3. **一个组件两个消费者，比双写者更隐蔽。** 双写者会有"谁赢"的争论；
   双消费者不会——它只是**认错实体**，而认错的两边都看起来在正常工作。
   `OfferBg` 就是这样活了很久：27 条日志噪音，没有一次 panic。
4. **测试抓不到"多做了一次"的错。** `despawn` 两次与 `despawn` 一次，
   场上状态一样。这类缺陷只能靠日志计数或白盒断言，而`docs/34 §5` 的
   测试纪律里没有这一条——本轮补上了（§7.4 那条"钉不变量"的测试）。
