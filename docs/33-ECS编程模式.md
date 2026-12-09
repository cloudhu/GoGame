# 33 · ECS 编程模式：数据归实体，行为归系统

> 上一篇 `32-ECS代码规范.md` 立的是**目录**：`entities/` `components/` `systems/`。
> 这一篇立的是**代码**：同一个功能，为什么 OOP 那样写就不对。
>
> 立目录是分文件，立模式是分**所有权**。前者一晚上能做完，后者要动真源。

## 0. 一句话

**ECS 不是"把类改名叫 Component"，而是"把数据的所有权从对象搬到 World，把行为从方法搬到系统"。**

判断一段代码有没有真的 ECS 化，只看一个问题：

> 这个数据，谁拥有它？是一个 Resource 里的 `Vec`，还是 World 里的一组实体？

前者是对象容器，后者是实体集合。这一条决定了后面所有写法。

## 1. 九条判据（两轮精读）

第一轮读了 `ecs/` 与 `showcase/` 的核心示例，立下前五条——它们管的是**数据归谁**。
第二轮补读了 `ecs/` 的性能与调试组（`contiguous_query` / `parallel_query` / `system_param` /
`system_stepping` / `error_handling` / `immutable_components`），立下后四条——它们管的是
**代码能不能被调度器和工具看见**。

| # | 判据 | 反例（OOP） | 正例（ECS） |
|---|---|---|---|
| 1 | **数据与行为分离** | `impl Card { fn subtitle(&self) }` | `fn card_subtitle(card: &Card) -> String` |
| 2 | **集合归 World，不归 Resource** | `struct Hand { slots: Vec<Option<HandCard>> }` | `Query<(&SlotIndex, &HeroFace), With<InHand>>` |
| 3 | **跨系统传身份，不传引用** | `fn buy(shop: &mut Shop, hand: &mut Hand, ...)` | `fn buy_offer(offer: Entity, commands: Commands, ...)` |
| 4 | **状态迁移 = 增删组件** | `hand.take(slot); shop.offers[i] = None;` | `entity.remove::<InShop>().insert(InHand)` |
| 5 | **变化用 `Changed<T>` 检测** | 字符串指纹 `hand.signature() != sig` | `Query<&SlotIndex, Changed<SlotIndex>>` |
| 6 | **生命周期即回调** | 每帧扫一遍"谁还没建 UI" | `On<Add<HeroFace>>` 一挂上就建 |
| 7 | **唯一即类型** | `q.single().unwrap()` | `Single<&mut Text, With<HudRoot>>` |
| 8 | **失败要分级** | `unwrap()` / `panic!` | `-> Result` + `set_error_handler(warn)` |
| 9 | **查询形态即性能** | 每帧全量遍历 + 全量写 | `run_if` + `Changed<T>` + `par_iter_mut` |

下面逐条用**本项目的真实代码**对照。

### 判据 1：数据与行为分离

官方 `breakout.rs` 里也有 `impl`——但都是**构造**和**纯换算**：

```rust
// 官方：Wall::new 只是拼一个组件元组，不持有状态、不修改 self
impl Wall {
    fn new(location: WallLocation) -> (Wall, Sprite, Transform) { ... }
}
```

而本项目的 `impl` 是**对象自己改自己**：

```rust
// entities/card.rs（重构前）
impl Hand {
    pub(crate) fn take(&mut self, slot: usize) -> Option<HandCard> {
        self.slots.get_mut(slot).and_then(Option::take)
    }
    pub(crate) fn push(&mut self, card: HandCard) -> bool { ... }
}
```

`take` / `push` 不是数据，是**规则**。规则应该住在系统里，因为它需要知道"谁有权改"——而 `&mut self` 把这条信息抹掉了：任何拿到 `&mut Hand` 的人都能改，编译器帮不上忙。

**判据**：`impl` 里只允许出现
- `fn new(..) -> (A, B, C)` 这类**组件元组构造**（`Wall::new`）
- 纯换算（`WallLocation::position`）
- 常量派生（`Card::subtitle` 若只依赖自身字段，可以留，但**属于表现层，不该住在 `entities/`**）

不允许出现：`&mut self`、跨字段的规则判定、IO、日志。

### 判据 2：集合归 World

这是本项目最严重的一条。

```rust
// ui/cards.rs（重构前）
#[derive(Resource)]
pub struct Shop {
    pub offers: Vec<Option<Card>>,   // ← 货架上的牌，住在 Resource 里的数组
    ...
}

#[derive(Resource)]
pub struct Hand {
    pub slots: Vec<Option<HandCard>>, // ← 手里的牌，住在 Resource 里的数组
}
```

对比官方 `alien_cake_addict`：

```rust
#[derive(Resource, Default)]
struct Game {
    board: Vec<Vec<Cell>>,     // 棋盘地形：纯数据，没有身份，可以留
    player: Player,            // 玩家位置：单个对象，可以留
    bonus: Bonus,              // 蛋糕位置：同上
}

// 但"棋盘格子"本身是实体：
commands.spawn((Transform::from_xyz(i as f32, height - 0.2, j as f32), WorldAssetRoot(cell_scene.clone())));
```

区别在哪？**格子有身份（可以被相机聚焦、被销毁），所以是实体；棋盘高度表只是查询表，所以留 Resource。**

映射到卡牌：

- 一张牌**有身份**：它被点击、被拖拽、被 inspect、被高亮。它有生命周期（买、打出、卖掉）。→ **必须是实体**。
- `Vec<Option<Card>>` 把身份抹掉了，只剩下标。于是所有交互只能回到"第几格"，再通过下标反查实体——这就是 `OfferBg(i)` / `HandSlot(i)` 存在的原因，它们是**给丢失的身份打的补丁**。

**判据**：如果一个集合的元素会被单独操作（点、拖、删、加状态），它必须是实体集合，不能是 `Vec`。

### 判据 3：跨系统传身份，不传引用

```rust
// ui/cards.rs（重构前）
fn buy(
    shop: &mut Shop,
    hand: &mut Hand,
    stamina: &mut Stamina,
    toast: &mut Toast,
    index: usize,
) { ... }
```

四个 `&mut` + 一个下标。这个签名在说："我能改这四样东西里的任何一样，而且我只知道第几格。"

官方 `breakout` 的碰撞系统：

```rust
fn check_for_collisions(
    mut commands: Commands,
    mut score: ResMut<Score>,
    ball_query: Single<(&mut Velocity, &Transform), With<Ball>>,
    collider_query: Query<(Entity, &Transform, Option<&Brick>), With<Collider>>,
) {
    for (collider_entity, collider_transform, maybe_brick) in &collider_query {
        if maybe_brick.is_some() {
            commands.entity(collider_entity).despawn();   // 用 Entity 定位，不用下标
        }
    }
}
```

差别：`Entity` 是**编译器校验过的身份**，下标是**运行时可能越界的猜测**。`buy(index)` 里每个 `shop.offers[index]` 都可能 `None`，于是每处都要 `if let Some`——这些分支不是为了处理业务，是为了弥补"身份丢了"。

### 判据 4：状态迁移 = 增删组件

这是 ECS 最漂亮的地方，也是 OOP 版本根本做不到的。

OOP 版本，"牌从货架到手牌"是两次写：

```rust
shop.offers[index] = None;              // 从 A 数组删
hand.slots[slot] = Some(HandCard::Hero(card));  // 往 B 数组插
```

两次写之间，如果中途 return（体力不足、手牌满），就必须**回滚**——本项目 `deploy.rs:465` 真的在回滚：

```rust
let Some(taken) = hand.take(slot) else { ... };
// ... 中间一堆校验 ...
hand.slots[slot] = Some(taken);   // 校验失败，放回去
```

ECS 版本：

```rust
commands.entity(offer_entity)
    .remove::<InShop>()
    .insert((InHand, SlotIndex(slot)));
```

**同一个实体，换一个位置组件**。没有"删了再插"，也就没有"插失败要回滚"——因为 `Commands` 是延迟执行的，整批命令要么都排上、要么都没排上。

### 判据 5：变化用 `Changed<T>`

```rust
// ui/cards.rs（重构前）
let hand_sig = hand.signature();          // 拼一个字符串
if sig.hand.as_deref() != Some(hand_sig.as_str()) {
    for entity in &hand_cards { commands.entity(entity).despawn(); }   // 全量重建
    fill_hand(&mut commands, root_entity, &hand, deploy.selected);
}
```

这是 **React 式的 diff**：序列化 → 比较 → 重建。它的三个代价，本项目注释里都记着：

1. 重建换掉了实体 → picking 的连击计数丢失 → 双击失效（`CardBorder` 的注释就是在讲这个）；
2. 重建换掉了实体 → 拖拽中的实体消失 → `PointerDragEnd` 不触发，拖拽永久丢失；
3. 重建是 O(n) 分配，每买一张牌重铺一整排。

ECS 的写法是**实体常驻**，只同步变了的字段：

```rust
// ui/cards/hand.rs（现在）——增删只看集合差
fn sync_hand_entities(hand: Res<Hand>, existing: Query<(Entity, &SlotIndex), With<InHand>>) {
    // 视图有、实体没有 → 补一张；实体有、视图没有 → 只删那一张；都对 → 一根手指都不动
}
```

> **这一节原来的示例是错的。** 它写的是
> `Query<(&SlotIndex, &mut Node), (With<InHand>, Changed<SlotIndex>)>` 配
> `node.margin.left = px(hand_step(slot.0))`，看着很"ECS"，实际漏了一件事：
> 折叠间距是**这一排有几张**的函数（`hand_step(len, w)`），
> 所以"补一张 / 删一张"时，**所有**牌的边距都变了，而它们的 `SlotIndex`
> 一个都没动——`Changed<SlotIndex>` 那天一条都不会触发，手牌会停在旧的折叠宽度上。
>
> 判据：**`Changed<T>` 只回答"这个字段变了没"，回答不了"它依赖的集合变了没"。**
> 依赖集合的派生值要么每帧重算（本项目 `sync_hand_layout` 就是这么做的：
> 八张牌的边距比较比维护一套失效通知便宜），要么把"集合变了"表达成一个
> 自己的信号（`Local<usize>` 记上一帧的张数）。

`Changed<T>` 由 Bevy 在写入时自动打标，不需要序列化、不需要存指纹、不会误判。
本项目目前**0 处**用它，原因不是它不好，而是剩下的派生量都依赖集合而不是单个字段
（见上面那段）。真正的落地是**增删**与**原地改**，不是"给每个字段加个 `Changed`"：
`sync_hand_entities` / `sync_shop_entities` 管增删，`sync_card_edges` 管原地改边框，
三处都是"比对数据本身"，不是"比对字符串"（`docs/33 §16`）。

### 判据 6：生命周期即回调

「这张牌刚变成英雄牌」和「这张牌是英雄牌」是两件事。前者是**事件**，后者是**状态**。
把前者写成"每帧扫一遍 `Query<&HeroFace, Added<HeroFace>>`"，就多了一次全表扫描；
写成观察者，则是挂上那一刻就回调，且**系统跑不跑都不影响**（比如暂停时不跑 Update）。

```rust
// ui/cards.rs（第三批已落地）
app.add_observer(on_hero_face_added)   // On<Add<HeroFace>>
   .add_observer(on_gear_face_added)
   .add_observer(on_effect_face_added)
   .add_observer(on_trick_face_added);
```

于是 `spawn` 点不再知道版式：它只挂 `HeroFace`，卡面由观察者建。

**`Added<T>` 与 `On<Add<T>>` 怎么选**：

| | `Added<T>`（查询过滤器） | `On<Add<T>>`（观察者） |
|---|---|---|
| 时机 | 系统运行时扫描 | 插入那一刻立即 |
| 能带其他条件吗 | 能（`With` / `Without` / `Changed` 叠加） | 只能 `run_if` 粗过滤 |
| 系统不跑时 | 错过（`Added` 只保留一帧） | 照样触发 |
| 适合 | "本帧新出现的，和其他条件一起筛" | "一挂上就该发生，与调度无关" |

**判据**：这件事是"某件事发生了"还是"现在处于什么状态"？前者 → 观察者；后者 → 查询。
**反模式**：`Query<Entity, (With<CardRoot>, Without<CardUi>)>` 每帧找"还没建卡面的"。
它就是 `On<Add<CardRoot>>` 的手写版，慢、且会漏（建到一半崩溃的实体永远留在集合里）。
**还缺的对偶**：`On<Remove<T>>`。现在 UI 靠 `despawn` 级联清理，一旦有"不 despawn 但要收尾"
的场景（比如把牌从手牌移回牌库、实体复用），就必须补 Remove 那一端。

### 判据 7：唯一即类型

```rust
// 运行时断言：进了函数才知道不满足
fn update_hud(hud: Query<&mut Text, With<HudRoot>>) {
    let Ok(mut text) = hud.single() else { return };
}

// 类型约束：参数解析阶段就过滤
fn update_hud(mut hud: Single<&mut Text, With<HudRoot>>) { ... }
```

`Single` 的价值不在省几行，而在**它出现在签名里**：读函数头就知道"这个系统要求唯一"，
而 `Query` 的签名说"可能有很多个，我在函数体里自己处理"。

**已踩过的坑**：同一系统写两个 `Single<&mut Text>` 会触发 **B0001**——
Bevy 无法证明两个查询不指向同一实体（`ui/intro.rs:157` 的注释记着这件事）。
修法不是 `ParamSet`，而是**用一个判别组件把两段文字合成一条查询**
（`IntroText::{Body, Hint}`、`hud::PanelText` 都是这个办法）。
运行期 panic 只报 `query state 216`，看不出是哪两个参数，所以这条要在写的时候就避开。

**现状**：`.single()` 7 处，全部是 `let Ok(..) else`（`unwrap` 0 处，这点是干净的）；
`Single<` 真实用量 **0**——全仓唯一一次出现是 `ui/intro.rs` 的注释，在讲 B0001 的坑。
不要一次全改：`Single` 不满足时**系统静默跳过**，而 `let Ok else { return }` 至少还能打一行日志。
先改那些"不满足本来就是异常"的（HUD 根、相机、棋盘根）。

### 判据 8：失败要分级

```rust
fn setup(mut commands: Commands, assets: Res<AssetServer>) -> Result {
    let font = assets.load("fonts/x.ttf");
    commands.spawn((Text::new("…"), TextFont { font, ..default() }));
    Ok(())                       // 失败交给 Bevy 的错误处理
}
```

**本项目现在有一个半成品**：已经有 6 处 `-> Result`，但 `set_error_handler` **一处都没有**。
默认严重度是 `Severity::Panic`，所以这 6 处和 `unwrap()` 行为完全一样——
只是写法更体面。**这是全套里最便宜的一改**：

```rust
App::new()
    .set_error_handler(warn)     // 一行。表现层缺字体、缺贴图不该中断整个游戏
    .add_plugins(DefaultPlugins)
```

分档工具：

```rust
.ok_or("资源未初始化").with_severity(Severity::Warning)?;          // 单点降级
.map_severity(|e| match e { Benign => Severity::Debug, Fatal => Severity::Error })?;  // 按类型分档
commands.queue_handled(|w: &mut World| -> Result { … }, |err, ctx| error!("{err}, {ctx}"));  // 命令内
```

**判据**：这个失败该中断整个应用，还是该记一笔继续跑？
玩家看到"点了没反应"时，日志里至少得有一行；否则你连"出过事"都不知道。

### 判据 9：查询形态即性能

性能有三个档，**顺序不能颠倒**：

| 档 | 手段 | 什么时候用 | 本项目用量 |
|---|---|---|---|
| 1. 不跑 | `run_if(any_with_component::<T>)` / `resource_changed::<R>` | 没有匹配实体 / 资源没变 | 13 处 |
| 2. 少跑 | `Changed<T>` / `Added<T>` | 只有变了的才需要重算 | `Changed` **1** 处、`Added` 3 处 |
| 3. 跑得快 | `par_iter_mut()` / `contiguous_iter()` | 上万实体 + 计算量足够大 | **0** 处 |

**先量再改**。第 3 档是最后手段，官方示例自己都写着警告：

> This example is only for demonstrative purposes. Using a `ParallelIterator` for an inexpensive
> operation like addition on only 128 elements will not typically be faster than just using a normal `Iterator`.
> —— `examples/ecs/parallel_query.rs`

本项目的实体量级是"棋盘几十 + 手牌几张"，**第 3 档永远用不上**。
真正缺的是第 2 档：`Changed<` 全仓 1 处，意味着 HUD、单位面板、血条、等级发光
大概率在每帧全量重写——写进去的值九成没变，但 `Changed` 标记全被打上了，
下游的同步系统于是每帧都跑。这是一条会自己繁殖的债。

```rust
// 第 2 档的写法：值没变就不算改
transform.set_if_neq(new_transform);        // 要求 PartialEq
node.left = px(x);                          // 或者外面套 Changed<SlotIndex>
```

**调试第 3 档之前，先学会第 0 档**：`Stepping`。插一个资源就能逐系统单步，
专治"到底是哪个系统把它改坏的"：

```rust
app.insert_resource(Stepping::new());
// 运行期：stepping.enable() / step_frame() / continue_frame()
// 见 examples/ecs/system_stepping.rs
```

**判据**：这段逻辑的瓶颈是**算法**还是**遍历方式**？先回答这个，再决定加不加并行。
答不上来就去量（`Stepping` + 计时），不要凭直觉上 `par_iter`。

## 2. 本项目最严重的三处 OOP 残留

按危害排序，不是按行数。

### ① 集合内嵌 Resource（危害最大）

`Shop.offers: Vec<Option<Card>>`、`Hand.slots: Vec<Option<HandCard>>`。

后果：所有交互回到下标，实体沦为投影，每帧 diff 重建。

### ② 行为挂在数据上

`Hand::take/push`、`Shop::affordable`、`Toast::show/warn/awake`。

后果：`&mut` 权限无法被编译器约束，任何系统都能改任何东西；测试只能测"对象方法"，测不了"系统在某组组件下的行为"。

### ③ UI 全量重建

`fill_hand` / `fill_shop` 每次 despawn 整排再 spawn。

后果：见判据 5 的三条，其中两条已经是修过的 bug。

## 3. 目标形态（卡牌域）

```text
CardRoot                         一张牌的根
├─ HeroFace(Card)                数据：英雄牌的配置投影
│  或 GearFace(GearCard)         数据：装备牌
│  或 EffectFace(EffectCard)     数据：效果牌
│  或 TrickFace                  数据：锦囊（零尺寸）
├─ InShop / InHand               位置状态：二选一，由系统迁移
├─ SlotIndex(usize)              槽位：手牌第几格 / 货架第几格
├─ CardBorder(Color)             表现：描边色（原地改）
└─ CardUi::*                     表现：卡面文字槽位
```

Resource 退到只放**过程参数**：

```rust
#[derive(Resource)]
pub struct Hand {
    /// 手牌容量。规则参数，不是数据。
    pub capacity: usize,
    /// 派生视图：由 `project_card_view` 从实体投影，**生产代码不写**。
    pub(crate) slots: Vec<Option<HandCard>>,
}

#[derive(Resource)]
pub struct Shop {
    pub open: bool,
    pub turn: u32,
    pub reroll_count: u32,
    pub refills: u32,
    pub held: HashMap<String, u8>,
    // ... 全是过程参数 ...
    /// 派生视图：同上。
    pub(crate) offers: Vec<Option<Card>>,
}
```

**为什么保留派生视图**：`deploy` / `pilot` / `route` 里有一批纯函数只吃 `&Hand` / `&Shop`，它们不碰 World，也不该为了一次判定开 `Query`。投影让"真源在实体"和"纯函数好测"同时成立——**方向是单向的：实体 → 视图，绝不反向**。

单向这条要写进代码里，不能只写进文档：投影系统每帧覆盖视图字段，谁写视图谁的数据下一秒就没了。

## 4. 迁移手法

1. **先立组件，再删字段**。新增 `HeroFace` 等组件，实体先挂上；此时真源仍是旧字段，程序行为不变。
2. **改生产写点**。`buy` / `reroll` / `refill` / `deploy` 逐个从"写数组"改成"改组件"。每改一个，跑一次测试。
3. **开投影**。投影系统上线，旧字段变成只读派生；此时真源已经转移，但消费方没动。
4. **删旧方法**。`Hand::take/push` 等确认无生产调用后删除，测试改用构造器。

每一步都能编译、能回滚。这是绞杀式重构的全部要义：**不让"编译通过"和"玩法没坏"混在一次提交里**。

## 5. 新代码检查清单

写任何新模块前，先回答：

- [ ] 这个数据类型，会被单独操作吗？会 → 实体；不会 → 组件或 Resource。
- [ ] 这个 `impl` 里有 `&mut self` 吗？有 → 它应该是系统。
- [ ] 这个函数参数里有 `&mut` 吗？有 → 能不能换成 `Entity` + `Commands`？
- [ ] 这段逻辑需要知道"谁有权改"吗？需要 → 写成系统，让签名声明权限。
- [ ] 这个 UI 是"重建"还是"同步"？重建 → 想想能不能 `Changed<T>`。
- [ ] 这个集合住在 Resource 里吗？住 → 元素有身份吗？有 → 搬进 World。
- [ ] 这是"发生了"还是"是什么"？发生了 → `On<Add<T>>`；是什么 → `Query`。
- [ ] 这个实体唯一吗？唯一 → `Single`；两个 `Single<&mut T>` → B0001。
- [ ] 这个失败该中断还是该记一笔？表现层 → `-> Result`，且 `set_error_handler` 配了吗？
- [ ] 这个系统每帧都必要吗？`run_if` / `Changed<T>` 用上了吗？

## 6. 与 `32` 的关系

| | `32-ECS代码规范.md` | 本篇 |
|---|---|---|
| 管什么 | 文件放哪儿 | 代码怎么写 |
| 判据 | 目录名 | 数据所有权 |
| 失效表现 | 找不到文件 | 编译过、逻辑对、但不可扩展 |
| 修复成本 | 一次 `git mv` | 一次真源迁移 |

`32` 是这一篇的前置。只做 `32`，会得到"看起来像 ECS 的 OOP 项目"——这正是重构前的状态。

---

## 7. 落地记录（2026-12-09 第二批）

这一节只记**已经改完的**与**明确没改的**，避免下一篇文档又变成"看起来改了"。

### 已改

| 位置 | 改前 | 改后 |
|---|---|---|
| `entities/card.rs` | `impl Card { subtitle }`、`impl GearCard { subtitle }` | 搬到 `ui/card_text.rs` 的自由函数 |
| `entities/card.rs` | `impl Hand { take, push }`（`&mut self`） | 删除。`play_card` 返回 `Vec<HandOp>`，`deploy::apply_hand_ops` 唯一施加 |
| `entities/card.rs` | `impl Hand { signature }`（字符串指纹） | 删除 |
| `components/card.rs` | `HandSlot(usize)` | `SlotIndex(usize)`，手牌与货架共用 |
| `components/card.rs` | 无 Face 组件 | `HeroFace` / `GearFace` / `EffectFace` / `TrickFace` |
| `systems/deploy.rs` | `play_card(.., &mut Hand, ..) -> ClickOutcome` | `play_card(.., &Hand, ..) -> PlayResult`，纯函数只读 |
| `systems/deploy.rs` | 六个调用点各自 `hand.take` / `hand.push` | 只在 `apply_hand_ops` 一处施加 |
| `ui/cards.rs` | `fill_hand` 整排 despawn + 重铺 | `sync_hand_entities` 多退少补 + `sync_hand_layout` 算间距 |
| `ui/cards.rs` | `refresh_card_ui` 里拼手牌指纹 | 删除，改由实体集合本身表达变化 |
| `systems/card_view.rs` | 无 | 新增：实体 → `Hand.slots` 单向投影 |

### 没改（按收益排序，留给下一批）

1. **`Shop.offers` 仍是真源**。货架还是 `fill_shop` 整排重建 + 指纹 diff。
   手牌那套（`sync_shop_entities` / `sync_shop_layout`）可以照抄，但
   `buy` / `reroll` / `refill_slot` 三个写点要一起改，否则投影会和重建打架。
2. **`Toast` 仍是 `impl Toast { show, warn, awake }`**。72 处调用点。
   正确的形态是 `ToastMsg` 消息 + 一个消费系统，或者干脆做成带 `Lifetime`
   的实体。改动面比卡牌域大，且不属于同一主题。
3. **`Hand::free_slot` / `append_slot` / `cards` / `heroes` / `len` / `has_room`
   保留为方法**。它们是 `&self` 纯查询，不违反判据 1——官方 `WallLocation::position`
   也是这么写的。判据是"有没有 `&mut self`"，不是"有没有 `impl`"。
4. **`Hand.slots` / `Shop.offers` 仍是 `Vec`**，只是语义降级成"投影"。
   等第 1 项做完，它们可以进一步收成只读访问器。

### 第三批（2026-12-09，见 `docs/34`）

| 位置 | 改前 | 改后 |
|---|---|---|
| `ui/cards.rs` | `spawn_card` 七参构造卡面 | `build_hero_face(commands, root, ..)`：建在已有实体上 |
| `ui/cards.rs` | `spawn_hand_card` 按 enum 分派两套版式 | 删除。分派交给"挂哪个 Face 组件" |
| `ui/cards.rs` | 无 observer | `on_hero/gear/effect/trick_face_added` 四个 `On<Add<T>>` |
| `ui/cards.rs` | `fill_shop(.., stamina, roster)` | `fill_shop(..)`：表现参数由 observer 推导 |
| `ui/cards.rs` | spawn 点算 `affordable` / `deployed` / `selected` | `FaceCtx` 从 `Stamina` / `Roster` / `Deploy` 推导 |

### 这一批的验证面

- `cargo test --workspace`：514 项全绿；
- `cargo clippy --workspace --all-targets -- -D warnings`：干净；
- `cargo fmt --all -- --check`：干净；
- 实机（`TOG_AUTO_DEPLOY` 自动局 30s）：起手牌 → 装备穿戴（手牌消耗）→
  合成（`ops` 施加）→ 状态/阵亡/复活，日志成对，无 panic。

---

## 8. 第二轮（2026-12-09）：判据 6–9 从哪来，本项目的账

判据 1–5 出自 `ecs/` 的机制组与 `showcase/` 的成品；判据 6–9 出自**性能与调试组**
（`contiguous_query` / `parallel_query` / `system_param` / `system_stepping` /
`error_handling` / `immutable_components`），原始笔记在 `docs/35 §7`。

这一轮**没有改一行代码**，只做了三件事：把判据补齐、把差距量出来、把整改排成批。
理由很简单——前五条管"数据归谁"，改起来要动真源；后四条管"表达方式"，
改起来便宜，但必须先有统一口径，否则每个人各改一版。

量出来的账（`grep` 计数，2026-12-09）：

| 项 | 用量 | 该有的样子 |
|---|---|---|
| `Changed<` | **1** | 每个"数据变了才动"的 UI 同步系统一处 |
| `Added<` | 3 | — |
| `run_if` | 13 | 够用，但还缺 `resource_changed::<R>` 那类 |
| `add_observer` / `On<` | 50 / 39 | **最健康的一项**，第三批的四个 Face 观察者带的头 |
| `-> Result` | 6 | 有，但 `set_error_handler` **0 处** → 默认 Panic，等于白写 |
| `Single<` | **0** | 7 处 `.single()` 里的"确实唯一"那几处 |
| `par_iter` / `Stepping` | 0 / 0 | 本项目实体量级用不上并行；`Stepping` 值得会用 |
| `#[require]` / `immutable` | 0 / 0 | 新代码该开始用 |

两条判断，写在这里避免以后反复讨论：

1. **并行那一档（`par_iter_mut` / `contiguous_iter`）本项目永远用不上。**
   棋盘几十个实体、手牌几张，开并行的调度开销远大于计算本身。
   记进文档是为了"知道它在哪、什么时候才轮到它"，不是为了用。
2. **`Changed<` 的 1 处才是真债。** 它不报错、不掉帧，只是让下游每帧都跑；
   等到某天帧率掉了，你会发现所有系统都在"正确地做无用功"。
   修它不需要动数据归属，是性价比最高的一批。

整改批次见 `docs/32 §9` 的路线表。**判据立在这里，落地记在那里**，两处不要各写一份。

---

## 9. 补记（2026-12-09）：callbacks —— 把系统存进组件

`examples/ecs/callbacks.rs`（85 行）讲的是另一件事，和判据 6 的观察者不是一回事：

> 把一段逻辑注册成 `SystemId`，塞进组件，需要时自己手动跑。

```rust
#[derive(Component)]
struct Callback {
    system_id: SystemId<(), ()>,
}

fn setup(mut commands: Commands) {
    // 每个实体可以挂完全不同的逻辑——这就是它和观察者的根本差别
    let a = commands.register_system(|| println!("甲"));
    let b = commands.register_system(|q: Query<&Callback>| println!("{} 个", q.iter().len()));
    commands.spawn(Callback { system_id: a });
    commands.spawn(Callback { system_id: b });
}

fn run_callbacks(mut commands: Commands, query: Query<&Callback>) {
    for cb in query.iter() { commands.run_system(cb.system_id); }
}
```

### 三条路，按"要不要复用"选

| 写法 | 要不要注册 | 什么时候用 |
|---|---|---|
| `world.run_system_once(f)` | 不用 | 跑一次就完，没有"以后还要再跑" |
| `commands.run_system_cached(f)` | 自动，但**只收 ZST** | 同一段逻辑反复跑，不捕获环境 |
| `commands.register_system(f)` → `SystemId` 存组件 | 手动 | **每个实体挂不同的逻辑**（唯一非它不可的场合） |

### 四条必须知道的事实

1. **`SystemId` 就是一个 `Entity` 的包装**（`SystemId::entity()` 拿得出来）。
   所以"一次性系统"本身活在 World 里，**不会自动回收**——要么 `unregister_system`，
   要么它就跟着 World 活到进程结束。挂一堆回调用完不注销，是慢性泄漏。
2. **`commands.run_system` 没有返回值**。命令是延迟执行的，输出拿不到；
   要输出只能用 `World::run_system`。失败处理也不对等：`Commands` 版**固定打 warn**
   （源码 `handle_error_with(warn)`），`World` 版返回 `Result<O, RegisteredSystemError>`。
3. **`run_system_cached` 只接受零尺寸系统**。捕获环境的闭包进不去，
   要传值请用 `run_system_cached_with`。
4. **独占、单线程**。跑慢系统会直接卡住整条调度链，官方原话是
   *"Running slow systems can become a bottleneck."*

### 和观察者的分工

| | `On<E>` 观察者 | `SystemId` 回调 |
|---|---|---|
| 谁触发 | 框架，事件一发生就触发 | 你自己，在任意系统里手动调 |
| 逻辑能不能因实体而异 | 不能（同一事件类型一套逻辑） | **能，每个实体挂不同的** |
| 能不能带参数 | 事件本身带 | `run_system_with(input)` 可带任意 `Send` 值 |
| 开销 | 低（按事件类型索引） | 高（注册 + 独占调度） |
| 适合 | 反应式：「牌变成英雄牌就建卡面」 | 剧本式：「这一步演什么由数据决定」 |

官方在示例末尾自己写了一句（第 79–80 行）：

> In many cases, you might want to use an observer to detect when a callback should run,
> triggering the callback in response to some entity-event!

也就是说：**观察者是首选，callbacks 是它的下位替代**——只有当"逻辑本身是数据"时才升级。

### 一个示例本身的坑，别照抄

`callbacks.rs` 的 `run_callbacks` **每帧遍历所有 Callback 全跑一遍**。而它的文件头注释写着
*"works well for ... one-off ... that don't need to run every frame"*——示例为了短，省掉了触发条件。

正确的形状在 `ecs/one_shot_systems.rs`：多一个 `Triggered` 标记组件，
只跑带标记的，跑完 `remove::<Triggered>()`。

```rust
// one_shot_systems.rs 的写法
fn evaluate_callbacks(query: Query<(Entity, &Callback), With<Triggered>>, mut commands: Commands) {
    for (entity, cb) in query.iter() {
        commands.run_system(cb.0);
        commands.entity(entity).remove::<Triggered>();
    }
}
```

「该不该跑」由组件表达，「跑什么」由 `SystemId` 表达——这才是地道形态。

### 本项目的判断：现在不用

三条理由：

1. **卡牌效果是 `EffectKind` 枚举**（`components/card.rs:301`），`match` 分支执行。
   它是数据驱动，但**不是可执行数据**。真要做"数据即逻辑"，该引入的是效果 DSL，
   不是 `SystemId`——后者会把玩法逻辑从可审查的 `match` 搬进不可 grep 的注册表。
2. **50 处观察者已经覆盖了"发生了就反应"**，没有一处需要"每个实体挂不同函数"。
3. **6 处 `just_finished()` 的 Timer**（`main.rs:226`、`route.rs:692`、`state.rs:577`、
   `menu.rs:966`）是"到点执行"，`Timer` + `run_if` 比注册系统清楚得多，
   而且它们本来就要每帧 tick。

**什么时候该回头用它**：做过场动画或剧本。一段演出 = 一串步骤，每步做什么由**剧情表**决定，
不由代码分支决定。那时 `Callback` + `Triggered` 才是对的形状——而现在项目里没有剧本系统。

**全仓用量：`SystemId` / `register_system` / `run_system` 各 0 处。** 这个 0 是合理的 0，
不是欠账，别写进整改批次。

---

## 10. 补记（2026-12-09）：delayed commands —— 唯一一种"真的会忘掉"的写法

`examples/ecs/delayed_commands.rs`（60 行）：点一下，一圈方块按距离先后闪白再变黑。

```rust
let mut delayed = commands.delayed();          // 注意：提到循环外
for (entity, transform) in squares.iter() {
    let delay = dist / 1000.0;
    delayed.secs(delay).entity(entity).insert(Sprite::from_color(WHITE, SIZE));
    delayed.secs(delay + 0.1).entity(entity).insert(Sprite::from_color(BLACK, SIZE));
}
```

### 它在哪：不在 `bevy_ecs`，在 `bevy_time`

```rust
// bevy_time-0.20.1/src/delayed_commands.rs
pub trait DelayedCommandsExt<'w> { fn delayed(&mut self) -> DelayedCommands<'w, '_>; }
```

`DelayedCommandsExt` 已进 prelude，`TimePlugin` 已把 `check_delayed_command_queues`
挂在 **`PreUpdate`**。所以它"能用"，但**不在 ECS 核心**——这一点决定了它所有的限制。

### 实现决定用法：`HashMap<Duration, CommandQueue>`

```rust
pub struct DelayedCommands<'w, 's> {
    queues: HashMap<Duration, CommandQueue>,   // 按延迟去重
    commands: Commands<'w, 's>,
}
```

三条推论，都是写代码时直接可用的：

1. **`delayed` 必须提到循环外**。放循环里就是每条命令一个 `CommandQueue`、
   一次 `spawn_batch`、一个 `DelayedCommandQueue` 实体。示例把它写在外面不是随手。
2. **相同 `secs` 自动合并**。`delayed.secs(0.5).spawn(A)` 与 `delayed.secs(0.5).spawn(B)`
   进同一个队列、同一个实体。
3. **`DelayedCommandQueue` 是普通组件**。`Query<&DelayedCommandQueue>` 就能看到
   "现在有几个队列在等、各自何时到期"——一个免费的调试面，官方没宣传。

### 四条必须知道的事实

1. **计时基准是 `Time::elapsed()`，不是 `Time<Real>`**。`time_system` 在 `First` 里把
   `Time<Virtual>` 泛化给默认 `Time`，所以**暂停虚拟时钟 → 延迟命令一起冻结**。
   这通常正是想要的（暂停时动画也停），但意味着**不能拿它做"真实 N 秒后"的事**。
   源码自己承认：*"There's currently no way to specify different clocks for different
   delayed commands — this is a limitation."*
2. **目标实体被 despawn，命令静默失败**。`commands.entity(e)` 不校验存在性
   （源码注释：*"does not guarantee that commands queued ... will be successful,
   since the entity could be despawned before they are executed"*）。
   闪白目标在 0.1 秒内死了，那两条 `insert` 就白写了，而且不报错。
3. **拿不到结果，也不能取消**。没有句柄、没有 `Cancel`、没有进度。
   想"重新计时"只能再排一条，旧的照样执行。
4. **`Entity` 编号立即分配**。这是官方文档里一个反直觉的好处：

   ```rust
   let e = delayed.secs(1.0).spawn_empty().id();  // 还没生成，编号已经有了
   delayed.secs(2.0).entity(e).despawn();         // 1 秒后它才存在，但这里能引用
   ```

### 核心判据：它只适合"到点必发生、中途不会被改写"的事

这是本节最该记住的一句。判断标准不是"要不要等"，而是：

> **这件事一旦排上，中间会不会有别的逻辑来改主意？**

会 → **不能用 `delayed()`**，因为它不可取消。用 `Timer` 或 ttl 字段（可重置）。

用本项目的两个真实例子对照：

| | `Toast.ttl`（`ui/cards.rs:168`） | 该用 `delayed()` 吗 |
|---|---|---|
| 形式 | 每帧 `ttl -= delta`，`<= 0` 就清空 | 看起来一模一样 |
| 关键差别 | 新提示来了会 `ttl = 2.6` **重置** | **不能**——旧延迟命令仍会把新提示清掉 |
| 结论 | 保持 ttl 字段 | 用 `Timer` 都不行，必须可重置 |

| | `Flash` / `Spark`（`systems/vfx.rs:415/430`） | 该用 `delayed()` 吗 |
|---|---|---|
| 形式 | `age` / `life` 逐帧插值缩放、位移 | 不是离散切换 |
| 结论 | 必须逐帧 tick | **不能**，`delayed()` 没有"每帧"这一说 |

**所以 `delayed()` 的窗口很窄**：一次性、无中间表现、不可被覆盖的**离散状态切换**。
典型就是示例本身做的事——闪一下，0.1 秒后变回来。

### 四种"稍后"，别用错

| 写法 | 何时生效 | 能取消吗 | 能查进度吗 | 适合 |
|---|---|---|---|---|
| `commands.spawn/insert` | 本系统之后的 apply 点 | 否 | — | 绝大多数 |
| `commands.delayed().secs(t)` | `PreUpdate` 检查，虚拟时钟 | **否** | 只能查队列 | 到点必发生的离散切换 |
| `Timer` + `run_if` | 每帧 tick | 是（重置/丢弃） | 是 | 有进度、会改主意、要插值 |
| `trigger` / `Message` | 同帧 | — | — | 不是延迟，别混 |

### 本项目的判断：0 处，且短期内不该增加

- **4 处自动流程 Timer**（`main.rs:226`、`route.rs:692`、`state.rs:577`、`menu.rs:966`）
  都要改时长、要循环、要查进度——`route.rs` 还在 `reset()` 复用。换成 `delayed()` 全是退化。
- **`Flash` / `Spark`** 逐帧插值，本质不是延迟。
- **`Toast`** 可被新提示覆盖，`delayed()` 不可取消，正好是反例。

**什么时候该用**：做"演出一段"的时候——爆炸后 0.2 秒震屏、0.5 秒出飘字、
1.2 秒切镜头。这些一旦排上就不会被改写，`delayed()` 比手搓 Timer 表干净得多。

**全仓用量：`commands.delayed` 0 处。** 同样是合理的 0。但这一条与 §9 不同：
`delayed()` 的 0 是**因为项目还没有演出层**，等做剧本时会真的用到。

---

## 11. 补记（2026-12-09）：entity disabling —— 让"死掉"从查询里消失

前面十条讲的是"数据该放哪"。这一条讲的是**"不该被看见的东西怎么藏"**——
它不改变数据归属，只改变**可见性**，但用错会让角色永久卡死。

### 11.1 它不是"跳过系统"，是"从查询里消失"

官方示例 `ecs/entity_disabling.rs` 开头的注释就把定位写清楚了：

> While disabling entities *will* make them invisible, that's not its primary purpose!
> [`Visibility`] should be used to hide entities; disabled entities are skipped entirely,
> which can lead to subtle bugs.

实现机制是 **默认查询过滤器**（`DefaultQueryFilters` 资源）：
`QueryState` 初始化时，对每个禁用组件，如果查询的 `FilteredAccess` 没"提及"它，
就自动补一个 `Without<该组件>`。

所以它**不是**"系统不跑"，而是"查询看不到"。这个区别决定了三件事：

| 事情 | 会不会被禁用影响 |
|---|---|
| `Query` 遍历 | **会**——默认看不见 |
| `On<Add<T>>` 等观察者 | **不会**——observer 走实体目标，不经查询 |
| `commands.entity(e).insert/remove/despawn` | **不会**——`EntityCommands` 不查过滤 |

第三条正是"卖出才销毁"能成立的原因：`sale.rs` 的 `despawn` 打在 `Fallen` 实体上照样有效。

### 11.2 坑一：`Option<&T>` **不一定**算"提及"

`FilteredAccess::contains` 的文档原话：

> This includes most ways to access a component, but **notably excludes `EntityRef` and
> `EntityMut` along with anything inside `Option<T>`**.

实测比文档更微妙——**是否算"提及"取决于查询形状**（2026-12-09 在 `World` 上逐个量的）：

| 查询 | 看得见被禁用实体 |
|---|---|
| `Option<&Fallen>` 单独 | 看得见 |
| `(Entity, Option<&Fallen>)` | 看得见 |
| `(Entity, &GodRoot, Option<&Fallen>)` | **看不见** |
| `Allow<Fallen>` | 看得见 |

**一旦查询里有一个必需组件，`Option<&T>` 就失效了。**

所以凡是"既要看见被禁用实体、又要读它"的查询，必须写两条：

```rust
Query<
    (Entity, &GodRoot, Option<&DiedState>, Option<&Fallen>),  // 读状态
    Allow<Fallen>,                                            // 让它进得来
>
```

`Allow<T>` 不是保险，是唯一正确写法。

**症状有多隐蔽**：`With<Fallen>` 能数到实体，`Option<&Fallen>` 却看不见它。
于是"复活"分支永远等不到执行，角色阵亡后**永久卡死**，日志上一片干净——
只有连续打两波才看得出来。本项目就踩了这个坑，`sync_god_lifecycle` 一开始只写了
`Option<&Fallen>`，实机表现为"第一次阵亡后再无状态日志"。

### 11.3 坑二：挂载时机比挂载方式更重要

第一版把 `insert(Fallen)` 写在 `animate_deaths` 的"化完"分支里（`gone == true`）。
实机跑出来 **`Fallen` 一次都没加上**：死亡动画 0.56 秒，而一波常常在此之前就结束了，
`gone` 永远等不到 `true`。**"禁用"这件事只存在于理论里。**

正确位置是**阵亡那一帧**——`sync_god_lifecycle` 切 `DiedState` 时一起挂：

```rust
GodPhase::Died => {
    commands.entity(entity).insert((DiedState, Fallen));
}
```

语义也才对得上需求：**先退出战斗，再演死亡**。阵亡那一刻起，敌方选靶、AOE 溅射、
行军、收兵全都看不见它；只有显式 `Allow<Fallen>` 的 `animate_deaths` 还看得见，负责演完。

> **判断挂载时机的问法：这件事"从什么时候起成立"？**
> 不是"什么时候演完"，是"什么时候开始不需要被其他系统看见"。

### 11.4 坑三：子实体不受影响

官方注释：*"Note that the `Disabled` component is only added to the entity, its children
are not affected."*

本项目的神像是三层子实体（冠/身/底座）。只给 `GodRoot` 挂 `Fallen`，子实体仍在
archetype 里、仍可被拾取。**视觉上没问题**——`Visibility::Hidden` 沿 `ChildOf` 继承，
父节点一隐藏子节点全不可见。**但拾取上有隐患**：如果子实体挂了 `Pickable`，它照样能点。

本项目规避了这个隐患：三个部件都是 `Pickable::IGNORE`，只有格子挂 `Pickable`，
而格子不是 `GodRoot` 的子实体。**新加可拾取的子部件时，必须回头检查这一条。**

需要连子实体一起禁用时用 `insert_recursive`。

### 11.5 自定义禁用组件 vs 内置 `Disabled`

```rust
#[derive(Component)]
pub struct Fallen;

// main 里，App::new() 之后第一件事：
app.register_disabling_component::<Fallen>();
```

**为什么不用内置 `Disabled`**：`Disabled` 是框架保留字，读代码的人会以为"被框架禁用"。
自定义名字能承载语义（`Fallen` = 阵亡退场），而且 `DefaultQueryFilters` 内部是
`SmallVec<[ComponentId; 4]>`——**可以注册多个**，未来加"场下待命""被封禁"不用挤在一个组件上。

**注册时机是硬约束**：`QueryState` 在**首次初始化**时把当时的过滤表编进去，
之后注册的不会追溯生效。放在 `App::new()` 之后、任何 `add_plugins` 之前最稳。

### 11.6 本项目的三档降级（不是一步到位）

```
① 规则层 alive = false
   → sync_god_lifecycle：insert (DiedState, Fallen)      ← 此刻起退出所有默认查询
② animate_deaths（Allow<Fallen>）：播倒下 + 化掉          ← 唯一还看得见它的系统
③ 化完 → Visibility::Hidden                             ← 视觉消失
④ 下一波 → sync_god_lifecycle：remove Fallen → PrepareState ← 复活
```

**为什么是三档而不是两档**：`DiedState` 是语义（"本波倒下了"），`Fallen` 是可见性手段
（"从查询里消失"）。两者正交——`DiedState` 让 `animate_deaths` 知道该演什么，
`Fallen` 让其他 19 处 `GodRoot` 遍历不再扫到它。合并成一个组件会丢掉其中一层的表达力。

**为什么不是"销毁再重建"**：销毁会丢掉 `GodRoot{id}` 与模型实体的绑定，重建要重新
spawn 三层子实体、重贴材质、重算等级缩放。而"倒下的角色"和"活着的角色"组件组合
只差一个标记——零分配、零重算。

**卖出仍然走 `despawn`**：`EntityCommands` 不过查询过滤，对 `Fallen` 实体同样有效。

### 11.7 什么时候**不该**用禁用组件

- **只是不想显示** → `Visibility::Hidden`。禁用是"查不到"，不是"看不见"。
- **只是不想让它出手** → 业务查询里加 `Without<Stunned>` 更明确；禁用是全局的，
  会把 UI、血条、选中环一起挡掉。
- **只是暂时不用** → 想想是不是该 `despawn`。禁用适合"高频往返"的场景
  （阵亡/复活、屏幕外休眠、网络实体断连），不适合"再也不用了"。

判据一句话：

> **禁用组件适合"还要回来"的东西。回不来的，就该销毁。**

### 11.8 验收面

- `cargo test`：`fallen_多组件查询必须显式allow才看得见被禁用实体` 钉住 §11.2 的坑
  （含"`Option<&T>` 在多组件查询里不算提及"这条断言）；
- 实机自动局：日志必须成对出现
  `insert Fallen → 阵亡 → remove Fallen → 复活`，且连续两波以上都成立；
- 只跑一波看不出问题——**这是这条改动最容易漏测的地方**。

---

## 12. 补记（2026-12-09）：观察者与传播 —— 项目一直在用，只是没记账

这一节来自三个官方示例（`observers` / `observer_propagation` / `iter_combinations`），
源码事实写在 `docs/35 §13`。这里只留**项目要做什么判断**。

### 12.1 先记住一条分界：禁用挡查询，挡不住观察者

§11 的 `Fallen` 让实体"从默认查询里消失"。但观察者**不经 `QueryState`**——
`trigger` 按事件键直接找观察者，压根不查 `DefaultQueryFilters`。

实测（`systems/lifecycle.rs` 的 `fallen_挡不住观察者`）：

```
挂了 Fallen 的实体 → 默认查询数到 0 个
同一个实体收 Probe 事件 → 观察者照样跑 1 次
```

于是 §11 留的那个隐患成立：**阵亡并隐藏的角色，照样能被点到**。
现在没出事，是因为"点角色 = 点脚下的格子"（`click_tile` 只认 `CellTile`），
**不是**因为挂了 `Fallen`。

> **判据：禁用和观察者是两套过滤器，谁也挡不住谁。**
> 想让观察者也停，只能在观察者里自己判 `is_fallen`。

将来若给 `GodRoot` 直接挂 `On<PointerClick>`，第一件事是加这一句。

### 12.2 picking 就是传播：卡牌根上的 observer 为什么能响应子节点

项目里 35 处 `On<PointerClick>` / `On<PointerOver>`，绝大多数挂在**根节点**上
（卡牌根、按钮根、格子）。点到的往往是子节点（头像、文字、数字）。

这件事能成，不是理所当然：picking 的每个事件都声明了传播
（`bevy_picking/src/events.rs`，17 处）：

```rust
#[entity_event(propagate = PointerTraversal, auto_propagate)]
```

`PointerTraversal` 是自定义遍历器：有 `ChildOf` 就往父走，到根之后转向 window。

**所以"给根挂观察者、点子节点也生效"是传播的红利，不是 ECS 的默认行为。**
自己写的 `EntityEvent` 不写 `propagate`，就没有这个效果。

### 12.3 三种"通知"，按触发范围选

| 想做的事 | 用什么 | 关键差别 |
|---|---|---|
| 广播给所有订阅者（音效、统计、成就） | `Message` | 每帧一队，谁读谁处理，**不按实体数放大** |
| 某实体身上发生了什么（加组件、点它） | 实体级 `.observe()` | 只在该实体那一层跑 |
| 部件 → 整体、内层 → 外层的**分层拦截** | 传播（`propagate`） | 每层都跑，**成本 = 层数 × 观察者数** |

选错的症状各不相同：`Message` 用成实体观察者 → 得给每个实体挂一遍；
实体观察者用成 `Message` → 拿不到 `entity`；传播用成 `Message` → 触发三次。

### 12.4 唯一会咬人的成本：全局观察者按层数放大

`add_observer` 注册的观察者在传播链的**每一层**各触发一次。实测 3 层 = 3 次。

项目现状是安全的：`hover_sfx` 挂在按钮根（实体级），文字是子节点。
鼠标停在文字上 → 文字层（无观察者）→ 按钮根（触发 1 次）→ window。**正好一次**。

但这是**结构凑巧**，不是设计保证。给文字也挂一个就响两次。

> **判据：同一个事件，一条祖先链上只挂一个观察者。**

要检查的地方：新加 `.observe(same_fn)` 之前，先确认父链上没有同一个函数。

### 12.5 生命周期的三个实用结论

1. **清理逻辑挂 `On<Remove<T>>` 就够**。`despawn` 会依次触发
   `Despawn` → `Discard` → `Remove`，不用再挂一个 `On<Despawn<T>>` 重复一遍。
2. **`Remove` 触发时组件还在**，能拿到旧值去反查索引（这正是它适合做清理的原因）。
3. **`Add<B>` 的 `B` 是 Bundle 且是 OR 过滤**。`Add<(A, B)>` 是"A 或 B"，
   不是"A 且 B"。项目里 `On<Add<HeroFace>>` 这类单组件写法没问题，
   将来写 `Add<(X, Y)>` 要小心。

### 12.6 组合遍历：本项目 0 处，且不该为用而用

`iter_combinations` 适合"任意两个实体之间有关系，且双向影响"。
本项目三个场景都不符合：

- 战斗是**轮流出手**（`combat.rs` 的 `for idx in ready`），不是同时结算；
- 棋盘靠 `(row, col)` 索引，查邻居 O(1)，不该退化成 O(n²)；
- 词条 / 连携是**计数**不是配对。

唯一候选：将来做"单位推挤 / 站位重叠修正"。**在那之前不引入。**

### 12.7 验收面

- `cargo test` 三条新测试钉住 §12.1 / §12.4：
  `fallen_挡不住观察者`、`传播事件每层都跑全局观察者`、`停止传播不影响当前层`；
- 改 UI 观察者时自查：这条祖先链上，同一个事件是否已有观察者（§12.4）；
- 给 `GodRoot` 加直接点击前，先判 `Fallen`（§12.1）。

---

## 13. 单一职能：一个文件一个功能

这一条不是官方案例里的，是**工程约束**。前十二节管"代码写得对不对"，
这一节管"代码放在哪"——后者在项目变大之后，对维护成本的影响更大。

### 13.1 原则本身

三句话：

1. **一个组件只服务一个功能。** 不要写 `CardState { hp, price, is_dragging, cooldown }`，
   那是四个功能挤在一个组件里。
2. **一个功能的组件 + 系统放同一个文件。** `health.rs` 装 `Health` / `Damage` /
   `apply_damage` / `regen`，改血量相关的东西只开这一个文件。
3. **一个文件只装一个功能。** 与之无关的挪走。文件大到不好读时再拆——
   **按层拆，不按功能拆**（见 §13.4）。

### 13.2 为什么这条在 ECS 里比在 OOP 里更要紧

OOP 里"这个类的逻辑放这个文件"是自然的，因为类本身就是一个边界。
ECS 里没有这个边界，于是三个后果：

**① 组件是全局命名空间。** `Health` 重名就是编译错误，放哪个文件都躲不掉。
所以"组件归哪个文件"实际在回答一个设计问题：**这个概念由谁拥有**。

**② 系统按数据流分组，不按屏幕分组。**
OOP 的直觉是"这个界面的逻辑放这个文件"，ECS 的正确切法是
"读同一批数据的系统放一起"。卡面渲染和商店购买都读 `CardPool`，
但它们改的东西不同（一个改 `CardFace` 的节点树，一个改 `Shop.offers`）——
它们是两个功能，只是恰好共用一份输入。

**③ 文件是唯一的查找单位。**
Bevy 没有类可以跳转。`grep Health` 出来的那几个文件，就是你的心智地图。
一个文件混装八个功能，这张地图就糊了。

### 13.3 判据：怎么算"一个职能"

**测试一：能不能用一句话说清，且这句话里没有"和"。**

- 合格：`health.rs` —— "负责生命值与伤害结算"
- 不合格：`cards.rs` —— "负责卡牌"。"卡牌"是**名词**不是职能，它下面藏着
  牌堆、商店、卡面、手牌同步、拖拽、天赋册、棋手经验、特殊牌结算八件事

**测试二：改一个玩法，要动几个文件？**

- 只改商店价格 → 只动 `shop.rs` ✓
- 只改商店价格 → 要在一个 5925 行的文件里翻到 `buy` ✗

**测试三：文件里的组件共享数据吗？**

- `Shop` 与 `Offer` 共享"卡牌原型" → 同文件合理，是同一功能的两面
- `Shop` 与 `TalentBook` 不共享任何字段 → 不该同文件

### 13.4 三个档位：合 / 拆 / 跨

| 情形 | 做法 |
|---|---|
| 功能内聚、几百到一千多行 | **一个文件**：组件 + 系统 + 测试，全在里面 |
| 功能内聚、但超过约 1500 行 | 按**层**拆成目录：`shop/mod.rs`（装配）+ `shop/model.rs`（组件与纯函数）+ `shop/systems.rs` + `shop/ui.rs` |
| 一个功能要跨多个既有模块 | 用 `mod.rs` 汇总导出，外部只见一个入口 |

**关键：拆的时候按层拆，不按功能拆。**

按功能拆会把一个功能又切碎：`shop_buy.rs` / `shop_reroll.rs` / `shop_refill.rs`——
三个文件共享 `Shop` 组件，谁都不完整，改一个促销规则要开三个文件。
按层拆则每个文件都完整地属于同一个功能，只是职责不同（数据 / 行为 / 表现）。

### 13.5 项目实证：`ui/cards.rs` 5925 行，67 个系统

先看数据（`#[derive(Component)]` 数、顶层 `fn` 数、`On<...>` 数）：

| 文件 | 行 | 组件 | 系统 | observer | 职能数（粗估） |
|---|---:|---:|---:|---:|---:|
| `ui/cards.rs` | **5925** | 0 | **67** | 14 | **8** |
| `systems/deploy.rs` | 2140 | 1 | 21 | 1 | 2 |
| `systems/gear.rs` | 1964 | 2 | 9 | 0 | 1 |
| `systems/vfx.rs` | 1783 | 8 | 20 | 0 | 3 |
| `systems/state.rs` | 1782 | 0 | 14 | 0 | 2 |
| `ui/hud.rs` | 1467 | 9 | 17 | 1 | 3 |
| `ui/menu.rs` | 1097 | 13 | 24 | 10 | 2 |
| `systems/lifecycle.rs` | 748 | 0 | 5 | 6 | **1** |

> 职能数只有 `cards.rs` 与 `lifecycle.rs` 逐个核过系统名，其余是粗估。
> 要动某个文件前先核一遍，别拿这张表的数字当结论。

`lifecycle.rs` 是正面样本：748 行不少，但它只做"角色生命周期"一件事，
五个系统读的是同一批状态组件。**合格与否不看行数，看职能数。**

`cards.rs` 里数出来的八个职能：

| # | 职能 | 代表系统 |
|---|---|---|
| 1 | 开局牌堆 | `fill_start_deck` `start_seed_base` `fill_start_gear` `split_mix` |
| 2 | 商店货架 | `shop_seed` `tutor_card` `pin_offer` `draw_batch` `reroll_offers` `fill_shop` `reroll` `refill_*` `buy` `auto_buy*` `auto_refresh` |
| 3 | 卡面渲染 | `build_hero_face` `build_plain_face` `attach_face` `face_ctx` `on_*_face_added`×4 `accent_of_hero` `shade` |
| 4 | 手牌实体同步 | `sync_hand_entities` `sync_hand_layout` `drop_hand_entity` `refresh_card_ui` |
| 5 | 手牌交互 | `click_hand_card` `start_drag` `update_drag` `end_drag` |
| 6 | 天赋册 | `open_talent_book` `close_talent_book` `fill_talent_book` `refresh_pilot_book` `click_pilot_book` `pilot_book_hotkey` |
| 7 | 棋手经验 | `try_buy_pilot_xp` `buy_pilot_xp` `click_pilot_upgrade` `grant_stamina` |
| 8 | 特殊牌结算 | `resolve_equip_requests` `resolve_special_plays` `trick_bracket` `auto_use_special` |

八个职能共享同一个文件，但它们之间**几乎不共享数据**：
天赋册读 `Pilot`，商店读 `CardPool` 与 `Shop`，卡面渲染读 `CardFace`。
这正是 §13.3 测试三的反例。

### 13.6 拆分实录（2026-12-09 已执行）

计划是六个文件，实际落成 **11 个功能文件 + 门面 + 测试**。计划偏保守：
真正动手时每个职能的边界比预估清楚，硬凑成六个反而会让"商店"和"卡面"
这种本该分开的东西挤在一起。

| 文件 | 一句话 | 行数 |
|---|---|---:|
| `ui/cards.rs` | 门面：共享状态 + 系统参数 + 装配 | 394 |
| `ui/cards/deck.rs` | 开局给什么牌、重开怎么复位 | 485 |
| `ui/cards/shop.rs` | 货架上出现哪三张、刷新、补货、买下 | 543 |
| `ui/cards/face.rs` | 一张卡长什么样 | 669 |
| `ui/cards/panel.rs` | 面板骨架与货架摆放 | 404 |
| `ui/cards/hand.rs` | 手牌实体多退少补与横向排布 | 127 |
| `ui/cards/interact.rs` | 热键、点击、拖拽、选中 | 396 |
| `ui/cards/auto.rs` | 自动演示时的买与刷 | 243 |
| `ui/cards/resolve.rs` | 装备穿戴与特殊牌结算 | 357 |
| `ui/cards/refresh.rs` | 把状态刷到屏幕上、提示行计时 | 205 |
| `ui/cards/round.rs` | 回合开始 | 181 |
| `ui/cards/talent.rs` | 天赋册与棋手经验 | 620 |
| `ui/cards/tests.rs` | 卡牌域单测 | 1408 |

**结果**：5925 → 最大 669 行；518 个测试一条不改地通过。

#### 四个必须知道的执行细节

**① `foo.rs` 与 `foo/` 可以并存——这是最平滑的迁法。**

Rust 允许 `ui/cards.rs` 和 `ui/cards/shop.rs` 同时存在，
`cards.rs` 里的 `mod shop;` 会去找 `cards/shop.rs`。
于是**路径 `crate::cards::X` 一处都不用改**，三百多个调用点零改动。
反面做法是先把 `cards.rs` 改成 `cards/mod.rs`，那一刻起所有 `mod` 声明
和相对路径都要重新对齐——纯属自找的搬迁噪音。

**② `pub(super)` 在子模块里不够用，差一层。**

- `cards/shop.rs` 里写 `pub(super) fn buy` → 可见性是 `pub(in cards)`；
- 门面 `cards.rs` 里写 `pub(super) use shop::*` → 要求项至少 `pub(in ui)`。

两者差一层，编译器报的是 `glob import doesn't reexport anything with
visibility pub(in crate::ui) because no imported item is public enough`。
最后统一成 `pub(crate)`：这是 bin crate，`pub(crate)` 就是"整个程序可见"，
再收窄只会让门面导不出来。**别在 bin crate 里为可见性打三层补丁。**

**③ 门面集中写一份 `pub(crate) use`，子模块统一 `use super::*;`。**

11 个子文件如果各自写 20 行 import，加一个依赖要改 11 处，
而且没人能回答"卡牌域到底能用哪些外部类型"。门面里写一次：

```rust
// cards.rs
pub(crate) use bevy::prelude::*;
pub(crate) use crate::board::Roster;
pub(crate) use crate::pilot::Pilot;
// ……

// cards/shop.rs
use super::*;          // 上面那一份，全都能看见
```

代价是门面成了"依赖清单"，但这恰恰是好处——**加依赖必须先过门面这一关**。

**④ 测试模块的 `mod tests { }` 外壳要去掉。**

原文件是 `mod tests { use super::*; ... }`，切到 `cards/tests.rs` 后
外层还留着，变成"文件名 tests、模块名也 tests"，clippy 直接报
`module has the same name as its containing module`。
去掉外壳后还要**整体减 4 空格缩进**，否则 `cargo fmt` 会把每一行都改一遍。

#### 测试没拆

`tests.rs` 1408 行，是八个职能的测试堆在一起。**故意不拆**：

- 测试之间不共享状态，不需要按职能隔离；
- 拆开就要在七个文件里各写一遍 `use super::*` 和夹具函数
  （`card()` / `test_table()` / `hand()` 被七个职能共用）；
- 测试的"职能"是**被测对象**，不是文件——按被测对象分文件，
  夹具就得跟着复制七份。

判据：**生产代码按职能拆，测试按被测对象聚合。** 两者不必对齐。

### 13.7 反例：过度拆分

| 症状 | 为什么不好 |
|---|---|
| 一个组件一个文件，30 行的文件满天飞 | 找 `Health` 要开五个文件，心智地图反而更碎 |
| 按技术层拆：`all_components.rs` / `all_systems.rs` | 最糟的一种：改一个功能要动两个文件，且两个都不小 |
| 按动词拆：`buy.rs` / `sell.rs` / `reroll.rs` | 一个商店碎成五个文件，共享的 `Shop` 组件不知该放哪 |

判据一句话：

> **拆完之后，"改一个功能"应该只需要打开一个目录，而不是一个文件。**

### 13.8 验收面

- 新加功能：**先建文件，再写组件和系统**，不要往最近的大文件里塞；
- 文件超过约 1500 行时问一句"这里装了几个职能"（不是"能不能再压一压"）；
- 一个文件里出现两套不共享数据的组件 → 该拆了；
- 拆的时候检查：是不是按层拆的？按功能拆会把一个功能切碎。

---

## 14. 先找插件，再写代码

### 14.1 原则

**新需求先问一句："这件事有没有人已经做成 Bevy 插件了？"**

问的顺序不能反。先设计再搜索，等于先花两天画图纸、再发现建材市场有现成的。
"自己写"应该是**搜索结果之后的决定**，不是默认起点。

判据一句话：

> **通用的轮子别造，本项目特有的轮子必须自己造。**

"通用"指：寻路、补间动画、粒子、存档、输入映射、相机控制、物理、网络、
调试面板、资源热加载。这些东西的难点在领域本身（比如 A* 的启发函数），
不在你的游戏里，自己写只能写出更差的版本。

"特有"指：卡牌商店的抽卡概率、天赋册的节点规则、本作的战斗结算。
这些的难点恰恰在**你的规则**，插件不认识你的 `Shop` 和 `Pilot`，
接了也是空壳。

### 14.2 搜索流程（四步，十分钟内能走完）

**① 先查官方索引，不要直接搜 GitHub。**

<https://bevy.org/assets/> 是 Bevy 官方维护的插件目录，带 **"Bevy last supported
version"** 过滤器。这一步能直接排掉 90% 的"看起来能用、其实只支持 0.16"的插件。

**② 关键词必须带引擎名和语言。**

```text
bevy 0.20 <能力> plugin rust
crates.io bevy <能力>
site:github.com bevy <能力> plugin
```

不带 `bevy` 会搜到 Unity/Godot 的方案；不带 `rust` 会搜到一堆 C++ 库。
带版本号 `0.20` 能过滤掉大部分过期结果——但**别信标题，去看 `Cargo.toml` 的
`bevy = "..."` 那一行**，索引页的版本标注有时滞后。

**③ 三个数决定要不要试。**

| 看什么 | 在哪看 | 红线 |
|---|---|---|
| 最近一次发布 | crates.io 的 "Versions" | 超过 12 个月没动，且 Bevy 已发新版 → 放弃 |
| 下载量 | crates.io 的 "Downloads" | 低于 1 万，先假设只有作者自己在用 |
| 依赖了哪个 Bevy | `Cargo.toml` 的 `bevy = "^0.20"` | 版本不覆盖当前 Bevy → 放弃，别指望"应该能编译" |

**④ 装上之后立刻查重复依赖。**

```bash
cargo add <crate>
cargo tree -d          # 出现第二份 bevy 就是灾难：两套 ECS 类型互不相认
cargo tree -p tog-game --depth 1   # 看新增了多少个直接依赖
```

`cargo tree -d` 里出现两个 `bevy v0.x`，症状是"组件的类型明明一样却报
`expected ComponentA, found ComponentA`"——这个错误第一次遇到能耗掉半天。

### 14.3 什么时候**不该**用插件

| 症状 | 为什么 |
|---|---|
| 你只需要它 1% 的能力 | 为一个 `lerp` 引入整个补间库，换来一棵要维护的依赖树 |
| 它要求你改数据模型 | 规则层的 `Session` / `Roster` 被插件的抽象绑架，以后每个改动都要绕着它走 |
| 版本滞后两个大版本 | 自己写 200 行，比追着插件的迁移指南改 2000 行便宜 |
| 它的核心抽象你不打算理解 | 黑盒引入 = 出问题时只能等作者修 |
| 能力只有 30 行 | 直接写，别引入 |

反过来，**这几种情况几乎一定该用插件**：

- 有数学/算法内核的（寻路、物理、噪声、补间曲线）；
- 有平台差异的（音频后端、手柄、网络、文件对话框）；
- 纯调试工具（`bevy-inspector-egui` 这类，不进生产逻辑）。

### 14.4 本项目实证：2 个第三方插件

`tog-game` 的直接依赖是 `bevy` / `bevy_kira_audio` / `tog-core` / `tog-config` /
`anyhow`，外加一个**可选**的 `bevy-inspector-egui`（见 §15）。
逐个对过之后，只有这两个该用：

| 能力 | 现状 | 该不该换插件 | 理由 |
|---|---|---|---|
| 抽卡/商店 | 自写（`cards/shop.rs`） | **不该** | 概率表、保底、持有上限全是本作规则 |
| 战斗结算 | 自写（`tog-core`） | **不该** | 规则层零依赖是硬约束（`docs/32`），要能脱离 Bevy 跑模拟 |
| 输入映射 | 自写，40 处 `KeyCode::` | 不该（现阶段） | 只有十几个键；`leafwing-input-manager` 的收益在"重绑定 UI"，本作没有 |
| 存档 | 自写（`state.rs` 的 `file.save`） | 不该 | 存的是规则层 `Session`，`bevy_save` 存的是 ECS 世界，对不上 |
| 音频 | **`bevy_kira_audio` 0.27（2026-12-09 接入）** | **已用**（见下） | 判据翻转了一次，理由见 §14.4.1 |
| 补间动画 | 自写（`systems/vfx.rs`） | **待评估** | 这是唯一一个"通用算法内核 + 本作只用到基础曲线"的地方 |
| 调试面板 | **`bevy-inspector-egui` 0.38（2026-12-09 接入）** | **已用** | 通用到没有本作特征；自己写一个世界树浏览器的成本远高于接入。见 §15 |

三条结论：

1. **"0 个插件"不是勋章，是这次盘点的结果。** 下一次加功能要重新问一遍，
   不能拿"我们一直不用插件"当理由——这条原则生效的第一件事就是把它变成 1。
2. **越通用的东西越该用插件，越像"你的规则"的越该自己写。** 调试面板是
   纯度最高的通用件：它读的是 `Reflect`，不认识 `Shop` 也不认识 `Pilot`。
3. **`vfx.rs` 的补间仍是唯一待算的账。** 要量的是 1783 行里补间占多少，
   以及 `bevy_tweening` 会往依赖树里加多少。

#### 14.4.1 一条被推翻的判据：音频

上一版这张表写的是：

> 音频 | Bevy 内置 `AudioPlayer` | **不该** | 只有 20 来个音效，
> `bevy_kira_audio` 的动态混音用不上

2026-12-09 换成了 `bevy_kira_audio`。**结论错在哪儿**，值得记下来：

判据本身没错（"本作不需要动态混音"今天仍然成立），错的是**把判据的粒度
定在了"功能清单"上**。按功能看，`bevy_audio` 确实够用——它能播、能停、
能调音量。真正坏掉的是**模型**，而模型不在任何人的功能清单里：

| 症状（都能复现） | 根因 |
|---|---|
| 拖音量滑块时正在响的那半秒不跟手 | 没有通道，主音量只能乘进单条声音 |
| 一局打下来 spawn/despawn 几千个音频实体 | 生命周期挂在实体上 |
| 想给命中加个低通、给 BGM 做交叉淡化 → 得自己写一套 | 没有效果器与 tween |

所以正确的判据不是"我要的功能它有没有"，而是：

> **我要的"用法"它的模型支不支持？** 功能可以自己补，模型补不了。

这条也解释了为什么它值得作为"第一次用插件"的样本：换掉的部分只有
`flush_queue` 里那 8 行（`commands.spawn(AudioPlayer…)` →
`channel.play(handle).with_volume(db)`），而**节流、开关、类别权重、
`Sfx` 枚举一个字没动**。判据留在我们这边，出声交给插件——这才是插件该有的
接入比例。完整实录（含两个必踩的坑：关 `audio` 特性、素材根路径）见
`docs/25 §5.5`。

### 14.5 验收面

- 提新需求时，**第一句回复里要有"查过没有"的结论**，哪怕是"查了，没有 0.20 版本"；
- 引入插件前跑一次 `cargo tree -d`，确认没有第二份 `bevy`；
- 插件的版本号写进 `Cargo.toml` 时带注释：为什么选它、它锁的是哪个 Bevy；
- 每引入一个插件，在 `docs/32 §9` 记一条"它替代了哪段自写代码"——
  否则半年后没人知道这东西为什么在依赖里。

---

## 15. 调试面板：一次插件接入的完整实录

§14 定了"先找插件再写代码"，这一节是它第一次落地的全过程——
包括**三个靠读文档发现不了的坑**。它们的共同点是：症状都指向别处。

### 15.1 选型：四个门槛都过了才动手

| 看什么 | `bevy-inspector-egui` | 判定 |
|---|---|---|
| 最近发布 | 0.38.0，2026-10-17（两个月前） | 过 |
| 下载量 | 167 万 | 过 |
| 锁的 Bevy | `bevy ^0.20.0`，项目是 0.20.1 | 过 |
| 重复依赖 | `cargo tree -d` 无第二份 `bevy` | 过 |

版本号与 Bevy **不同步**，这是它的一个陷阱：`0.38 → bevy 0.20`、
`0.37 → 0.19`、`0.36 → 0.18`。升级 Bevy 时必须回头查这张表，
不能看"0.38 比 0.20 大，应该更新"。

代价：38 个 crate。首次 `cargo build --features inspector` 9 分 53 秒
（大部分是 bevy 自己因 feature 变化重编），之后增量 33–55 秒。

### 15.2 坑一：`default-features = false` 会连带关掉两个必需开关

`bevy-inspector-egui` 这样引 `bevy_egui`：

```toml
[dependencies.bevy_egui]
version = "0.43.0"
default-features = false
```

而 `bevy_egui` 的 default 里有 **`picking`** 和 **`default_fonts`**。
两个都不开，症状分别指向两个完全不同的地方：

| 缺的 feature | 症状 | 会误判成什么 |
|---|---|---|
| `picking` | 点面板上的 `+` 调数值，棋盘上同时布了一张卡 | picking 的 bug、egui 与 3D 的层级问题 |
| `default_fonts` | 面板里一个字形都没有，全是方框 | 字体没加载、系统缺字体 |

`picking` 那条尤其阴——`EguiContextSettings.capture_pointer_input` 默认
就是 `true`，看起来"应该已经生效"，但**整个字段被
`#[cfg(feature = "picking")]` 包着**，feature 不开时那个字段根本不存在。

修法：把 `bevy_egui` 提成直接依赖，只为开这两个开关。

```toml
bevy_egui = { version = "0.43", optional = true, default-features = false,
              features = ["picking", "default_fonts"] }
```

**判据**：引入一个"套娃"插件时，先读它 `Cargo.toml` 里对下游的
`default-features` 声明，再读下游自己的 default 列表。两级都要看。

### 15.3 坑二：`ResourceInspectorPlugin` 的窗口尺寸是写死的

`quick::ResourceInspectorPlugin` 一行就能出一个资源面板，但它的窗口是：

```rust
egui::Window::new(pretty_type_name::<T>())
    .default_size((0., 0.))   // ← 按内容收缩
```

实测结果是 `Stamina` 的四行被挤成看不清的窄条，标题截断成 `St...`。
**一个看不见数字的数值面板等于没有**，而 0.38 没有 builder 能改这个值。

它自己的 README 说得很清楚："The quick plugins are meant for simple use
cases. If you want to customize it, it's actually very easy to copy the
implementation and tweak it."

于是插件在这里降级成 **widget 层**：`bevy_inspector::ui_for_resource::<T>`
负责把 `Reflect` 资源画成控件，窗口与布局归自己。

**判据**：`quick::` 下的插件是"能跑就行"的样板，不是 API。
需要控制布局时，用它的函数层（`ui_for_world` / `ui_for_resource`），
不要试图给 `quick` 打补丁。

### 15.4 坑三：egui 与 `bevy_text` 是两套字体栈

`system_font_discovery` 让 Bevy 的文字找到了 `Microsoft YaHei`，
但面板标题 `调参` 依然是 `口口`。

原因：egui 有自己的字体系统，与 `bevy_text` 完全不共享。
`default_fonts` 只覆盖拉丁字母与 emoji——那是 egui 自带字体的覆盖面，
不是"系统里有什么就能用什么"。

修法：在第一次 pass 之前，从系统字体目录读一份塞给 egui。

```rust
let mut fonts = egui::FontDefinitions::default();
fonts.font_data.insert("cjk".into(),
    Arc::new(egui::FontData::from_owned(std::fs::read("C:/Windows/Fonts/msyh.ttc")?)));
// 追加到**末尾**：拉丁字母仍用 egui 自带字体（字形更规整），缺字才落到雅黑。
fonts.families.entry(egui::FontFamily::Proportional).or_default().push("cjk".into());
ctx.set_fonts(fonts);
```

三个细节：

- **`set_fonts` 会重建整张字形图集**，必须只调一次。用 `Local<bool>` 把
  "只做一次"写进类型，而不是 `Res`。
- **时机在 `PreUpdate`**，因为 `EguiPrimaryContextPass` 排在 `Update` 之后。
- **`FontData` 有 `index: u32` 字段**，所以 `.ttc`（字体集合）能用，
  `msyh.ttc` 取 index 0 就是 Regular。

### 15.5 指针：为什么"点面板不会误触棋盘"

这一条是读源码确认的，不是试出来的。

`bevy_egui` 在 `PostUpdate` 跑 `capture_pointer_input_system`：
当 `egui_wants_pointer_input()` 为真时，它往 `PointerHits` 写一条
**指向 egui 相机实体自己**的命中，`depth = 0.0`。

```rust
output.write(PointerHits::new(
    *pointer,
    Vec::from([(entity, HitData::new(entity, 0.0, None, None))]),
    camera.order as f32 + **picking_order,
));
```

棋盘格子的命中 depth 是射线距离（正数），所以 `0.0` 永远排在最前，
而 `PointerClick` 只发给最前面那个。于是点击落在 egui 上。

两件事要知道：

- `EguiContext` 用 `#[require(EguiContextSettings)]` 自动带上设置，
  默认 `capture_pointer_input: true`——**前提是 `picking` feature 开着**（见 15.2）。
- `PointerOver` / `PointerOut` 是**广播**给所有命中实体的，不受 depth 影响。
  所以鼠标划过面板时，被它挡住的格子仍可能触发 hover 高亮。
  这是视觉噪音，不是逻辑错误——但排查"面板挡住的地方为什么还在亮"时要知道。

### 15.6 能看什么、不能看什么

| 能 | 不能 |
|---|---|
| 所有实体与它们的组件名 | 未派生 `Reflect` 的组件的**字段值** |
| 所有资源的名字 | 未派生 `Reflect` 的资源的**字段值** |
| `Stamina` 四个字段，可改 | `Shop` / `Roster` / `Session` |
| `Time<Virtual>.relative_speed`（手写滑块） | 规则层的 `Run` / `GodEntry` |

第二列不是"还没做"，是**不该做**：

`Shop` 要能反射，就得让 `ShopTable` / `PityStreak` / `Card` 一起派生；
`Roster` 更直接——它嵌着 `tog_core` 的 `GodEntry`，而规则层的零依赖是硬约束
（`docs/32`）。为了一个调试窗口破这条线，代价远大于收益。

**判据：工具不该改变被它观察的东西。** 一个资源如果为了能被面板显示
而要拆结构，那它就不该被面板显示。

### 15.7 两道门：编进来了 ≠ 该出现

只靠 `--features inspector` 决定显不显示是不够的。那个开关说的是
"面板在这个二进制里"，不是"这一帧该看见它"。同一个二进制有五种跑法：

| 跑法 | `dev_session` | 面板 |
|---|---|---|
| `cargo run --features inspector`（debug，无开关） | ✔ | **默认展开**，F1 收起 |
| `TOG_DEMO_LEVELS=1` / `TOG_DEMO_PILOT` / `TOG_DEMO_HAND` | ✘ | 不挂载 |
| `TOG_CAPTURE=…` | ✘ | 不挂载 |
| `TOG_AUTOPLAY` / `TOG_SIM_INPUT` / `TOG_AUTO_RESTART` | ✘ | 不挂载 |
| release 构建 | ✘ | 不挂载 |

判据是一个纯函数（`flags::is_developer_session`），**没有自己的环境变量**：

```rust
debug_build && !staged && !capture && !unattended
```

四个输入都是现成开关的结论。加一个 `TOG_DEV=1` 就等于加一个可以和
`TOG_CAPTURE` 打架的开关——设了两个，谁是真理？推导没有这个问题：
外部目的一律优先，因为"这张图要给别人看"比"我在调东西"更硬。

**判据是"有没有人在看"，不是"有没有自动成分"。** `TOG_AUTO_DEPLOY`
（整备页自己布阵）与 `TOG_AUTOBATTLE`（跳过整备直接开打）只是省掉手点，
人还在看，而且看的时候往往正需要面板——调战斗数值就在这个场景发生。
进"不挂载"那一栏的是摆成演示形态、拍一张图、整局自己跑完没人盯。

```text
cargo run --features inspector                   # 开发者模式：面板默认展开
TOG_DEMO_LEVELS=1 cargo run --features inspector # 演示形态：不挂载
TOG_INSPECTOR=1 cargo run --features inspector   # 强制展开（演示/截图里也要看）
cargo run                                        # 没编面板，按 F1 无反应
```

`TOG_INSPECTOR=1` **压过以上全部**：它是"我就是要这个面板"，而它最常用的
场合恰恰是给面板本身拍一张图——那必然同时是 `TOG_CAPTURE`，也就必然
不是开发者模式。显式要求压过模式推导，因为推导猜的是意图，这个是说出来的。

不挂载 ≠ 挂载后收起。收起来的窗口仍然要付"存在"的钱（egui 那一趟 pass、
指针捕获、每帧遍历实体树的系统），而且在演示里按到 F1 还会弹出来。
`run_if(is_open)` 管的是**系统跑不跑**——`WorldInspectorPlugin` 每帧遍历
全部实体并生成 widget 树，实体上千时这笔开销不该在收起状态下付；
模式判断管的是**插件在不在**，比它更早一层。

启动时打一行把结论说出来（`main::report_mode`），因为"我明明编译了面板
却看不见"有五种原因，而它们从画面上无法区分：

```text
▶ 运行模式：开发者 · 调试面板：默认展开（F1 收起）
▶ 运行模式：非开发者（演示 / 截图 / 无人值守 / 发布） · 调试面板：不挂载（要强制展开请设 TOG_INSPECTOR=1）
▶ 运行模式：非开发者（演示 / 截图 / 无人值守 / 发布） · 调试面板：强制展开（TOG_INSPECTOR，F1 收起）
▶ 运行模式：开发者 · 调试面板：未编译
```

第三行必须单独一支：它是唯一"模式说不开、人说要开"的情况，
混进第二支就看不出这一局为什么和上一局不一样了。

`TOG_INSPECTOR` 因此也进了 `flags`，而不是留在面板里读第二遍——
面板说"我挂载了"而日志说"不挂载"，两句里必有一句是假的。

不带 feature 时按 F1 什么都不会发生——`toggle_inspector` 根本没注册。
若设了 `TOG_INSPECTOR` 却没编译，启动时会打一行明确提示，
而不是静默什么都不做。

### 15.8 验收面

- `cargo check -p tog-game` 与 `cargo check -p tog-game --features inspector`
  **两条都要过**（前者钉住"没编译面板时不留 dead_code 警告"）；
- `cargo clippy --features inspector -- -D warnings` 零 error；
- 实机截图：面板标题与标签必须是中文而不是方框；
- 面板打开时跑一局自动战斗，日志里不能出现 panic 或渲染错误；
- **模式四连**：裸跑 → "默认展开"；`TOG_DEMO_LEVELS=1` / `TOG_CAPTURE=…` /
  `TOG_AUTOPLAY=1` → "不挂载"且日志里**没有** `bevy_egui::render` 那一行
  （插件确实没挂）；`TOG_INSPECTOR=1` → "强制展开"且截图里有面板；
- 引入任何插件后，`cargo tree -d` 必须仍然为空。


---

## 16. 整排重建 → 多退少补：货架那一课

手牌在 2026-12-09 就从"拼指纹 → 变了整排 despawn 重铺"改成了增量同步，
货架一直留着旧写法（`fill_shop` + `UiSig` 字符串指纹）。这一节记的是
**把最后一块也搬过来时踩到的三件事**——每一件都不在"重建 vs 同步"这个
题目本身上，而在它的下游。

### 16.1 症状：一个字符串指纹撑着一整排实体

```rust
// ui/cards/refresh.rs（改前）
let mut shop_sig = shop.offers.iter()
    .map(|o| o.as_ref().map_or("-", |c| c.name.as_str()))
    .collect::<Vec<_>>().join("|");
shop_sig.push('#');
shop_sig.push_str(&roster.gods.iter().map(|g| g.name.as_str()).collect::<Vec<_>>().join("|"));
if sig.shop.as_deref() != Some(shop_sig.as_str()) {
    for e in &offer_cards { commands.entity(e).despawn(); }   // 整排删
    fill_shop(&mut commands, row, &shop);                      // 整排铺
}
```

四个代价，前两个是 bug，后两个是它一直没被删的原因：

1. **实体换了 → picking 的连击计数归零。** `PointerState.clicking` 按实体记，
   重建后第二下点击落到新实体，`count` 从 1 重来 → 货架卡的双击永远被当成
   两次单击。手牌早就没这个问题，因为它是增量。
2. **拖拽中断。** 正在拖的实体被 despawn，`PointerDragEnd` 不再触发。
3. **每帧拼两个 `String`。** 指纹只回答"要不要重建"，却要每帧算一遍
   （`refresh_card_ui` 没有 `run_if`）。
4. **整排重排。** 三张卡各是三层嵌套节点，买一张牌重排四次。

### 16.2 判据：能逐格比数据，就别比字符串

`Card` 派生 `PartialEq` 之后，"这一格变没变"直接是 `have == *want`。
这比指纹**更严**：指纹只比名字，同阶不同价、同阶不同战技的牌在指纹眼里是
同一个东西；而那种变化恰恰是货架最需要重建的。

派生 `PartialEq` 不是"给规则加接口"——它只服务一件事：**变化判据**。
`GearCard` / `EffectCard` / `HandCard` 一起派生，投影与货架同步共用。

### 16.3 坑一：`ChildOf` 会把新实体追加到末尾

货架是 `FlexDirection::Row`，**子实体顺序就是屏幕上的左右顺序**。
`commands.spawn((..., ChildOf(row)))` 把重建的那一格放到最后，于是
"补第 2 格"变成"第 2 格跑到最右边"——而 `SlotIndex` 还写着 2。

正解：`commands.entity(row).insert_children(slot, &[entity])`。
按槽位插入，顺序不再依赖 spawn 时机（`insert_children` 在 0.20 的
`EntityWorldMut` / `EntityCommands` 上都有，已核实）。

手牌是同一个问题：`sync_hand_layout` 按槽位算负边距，却从不排序子实体。
"买回一张填空"（右手边顶到头之后 `append_slot` 会回头填）时，
牌会追加到最右边而边距仍按槽位算——间距与位置各说一套，牌叠错。

### 16.4 坑二：`Commands` 是延迟的，算下标要算上本帧新建的

```rust
// 错：existing 看不到本帧 spawn 的实体
let index = existing.iter().filter(|(_, s)| s.0 < slot).count();
```

同一帧补两张（第 0 格与第 2 格）时，两次都数出 0，两张都插到 0 号位，
顺序直接反过来。**而单张补建的测试永远发现不了**——只有"一帧补多张"才暴露。

正解：自己维护一份 `placed: Vec<(slot, Entity)>`，spawn 完立刻推进去。
货架那边不需要这一份，因为每一轮循环都先 despawn 掉本格的旧实体，
子实体列表在每一步都保持"前 i 个是新的、后 len-i 个是旧的"这条不变量。

### 16.5 坑三：烤进卡面的派生状态，不能靠重建刷新

"这张牌的英雄已经上阵"是**边框**的一个取值（青白加粗），但它当年是
`build_hero_face(deployed: bool)` 的参数——建面那一刻定死。于是"阵容变了"
只能靠"指纹里塞一份阵容名单"来触发整排重建，**重建成了唯一的状态同步手段**。

正解：它只是边框的第三个取值，每帧算一遍就好：

```rust
fn edge_style(selected: bool, deployed: bool, base: Color) -> (Color, f32) {
    if selected { (INK_HOT, 2.0) }          // 操作态压过提示态
    else if deployed { (DEPLOYED_EDGE, DEPLOYED_EDGE_W) }
    else { (base, 1.0) }                     // 阵营色
}
```

抽成纯函数只为了能单测这条优先级：写错它的症状是"我点过的那张没有金边"，
很难归因。写的时候还要注意 `Deploy` 里有 `hover`（鼠标划格子也会改它），
所以循环里必须"值不同才写"，否则整棵 UI 树每帧标脏。

### 16.6 顺带：`ResMut` 一解引用就置脏

投影（`systems::card_view`）原来是每帧 `hand.slots.clone()` 再整体赋回。
两件事同时发生：**每帧克隆整排牌**（`Card` 里有六个 `String`），
以及 `Hand` 的变更标记**永远为真**——将来任何 `resource_changed::<Hand>`
都会失效，而那种失效是静默的。

正解：先扫一遍"有没有一格不同"，没有就一次都不碰 `ResMut`：

```rust
let stale = cards.iter().any(|(slot, hero, ..)| {
    hand.slots.get(slot.0).is_some_and(|cur| *cur != compose(hero, ..))
});
if !stale { return; }
```

八次比较换掉一次克隆，顺带让变更检测恢复意义。

### 16.7 验收面

- `cargo test -p tog-game`：新增 4 条——"内容没变不换实体"、"只换变的那一格
  且按槽位插入"、"买走一格补占位而不是塌缩"、"描边优先级是选中压过已上阵"，
  外加手牌那条"按槽位插入而不是追加"。这些用 `World::run_system_once`
  直接跑系统，不需要开窗口；
- 实机：`TOG_SHOP=1 TOG_SIM_INPUT=gear` 截图——三张卡按槽位顺序排开，
  买一张后剩余两格**不换实体**（肉眼等价，靠单测钉）；
- 自动局跑 45 秒（`TOG_AUTOPLAY/TOG_AUTOFLOW/TOG_AUTO_DEPLOY`），
  买卖与补货路径走满，无 panic、无 ERROR。

---

## 17. 一屏 = 一个状态：主菜单那一课

对照官方 `showcase/game_menu.rs`（785 行）审了一遍 `ui/menu.rs`（1100 行）。
结论不是"官方写法更好"，而是：**我们借错了一条，也漏了一条，还写错了一条事实。**

### 17.1 官方示例里真正值得借的，不是 `Button` 控件

它有三个 `mod`（`splash` / `menu` / `game`），每个都长一个样：

```rust
// showcase_game_menu.rs:245-269
.init_state::<MenuState>()
.add_systems(OnEnter(MenuState::Main), main_menu_setup)
.add_systems(OnEnter(MenuState::Settings), settings_menu_setup)
// 每个 setup 里第一件事：
DespawnOnExit(MenuState::Main),
```

**一屏 = 一个状态 = 一棵随状态生灭的实体树。** 建屏、清屏、门控三件事各归其位，
没有任何一处需要"记得去同步"。

本项目把 `AppState::Menu` 用对了（`menu.rs` 开头那段"浮层会让 `auto_deploy`
在背后布阵"的论证，官方示例里没有，因为它没有真实游戏），但**菜单内部的两页
退化成了 `Resource` + 每帧投影**。于是同一个判断写了四处：

| 位置 | 当时的写法 |
|---|---|
| 建屏 | `display: show(*page == Main)` 预先算好 |
| 切页 | `*page = Settings`，等别的系统把 `display` 改掉 |
| 键盘 | `if *page != Main { return }` |
| ESC | `back_layer` 里 `match page` |

`menu.rs` 的注释里记着这次翻车的另一半：原来挂 `resource_changed::<State<AppState>>`，
加第二页之后 `MenuPage` 变了而状态没变——**设置页点下去画面不变**。
当时的修法是"每帧对账兜底"，而那是用一次遍历去补一个本该由状态承担的生命周期。

改成 `SubStates` 之后：`sync_menu_visibility` 整个系统删掉、`Pane` 枚举删掉、
键盘与 ESC 各一行 `in_state`、切页写 `NextState`。

**判据**：一个 `Resource` 如果同时满足"决定画什么"和"被多个系统读来分支"，
它就不是数据，是状态。

### 17.2 为什么手写 `SubStates` 而不 `derive`

`derive` 的 `should_exist` 恒返回 `Default`。而 `TOG_MENU_PAGE=settings`
要**一进来就落在设置页**（这个环境点不了鼠标，排版对不对只有截图能回答）。
derive 只能"先进主页、下一帧再跳"——建一次再拆一次，实机上一闪，
截图可能正好拍到闪的那一帧。

手写之后初始值就是 `should_exist` 的返回值：

```rust
impl SubStates for MenuState {
    type SourceStates = AppState;
    fn should_exist(sources: Self::SourceStates) -> Option<Self> {
        match sources {
            // 非纯逻辑只有"读环境变量"这一句，判据本身在 `initial_page` 里，
            // 于是"认不出的值怎么办"仍然可以单测。
            AppState::Menu => Some(initial_page(std::env::var("TOG_MENU_PAGE").ok().as_deref())),
            _ => None,
        }
    }
}
```

`TOG_SIM_INPUT` 那条路径顺便被这个函数收掉了：它返回 `None`，
`MenuState` 根本不存在，两个页 setup 都不会跑——不需要在三个函数里各写一句
`if route == Skip { return }`。

### 17.3 子状态的两个坑

**坑一：`State<S>` 在父状态之外不存在。**

```rust
// esc.rs —— 这条系统要在所有状态上跑（序章 / 整备 / 结算都要能按 ESC）
menu: Option<Res<State<MenuState>>>,
```

用 `Res` 会在第一个非菜单帧 panic。而 `NextState<S>` 不一样：它是
`add_sub_state` 里 `init_resource` 插的**常驻**资源，不随状态移除，可以直接 `ResMut`。
两个类型长得像，生命周期完全不同。

**坑二：重置变成了状态机的固有行为。**

原来 `esc.rs` 里有一个 `OnEnter(AppState::Menu)` 匿名系统，负责"回主菜单时把页
重置回主页"——否则下一局开始前会看到上一局留着的设置页。
子状态退出时资源被移除、再进来时重新走 `should_exist`，默认值就是主页。
**那条系统可以删掉，而"重置"这件事反而更可靠了**：它不再依赖谁记得注册。

### 17.4 悬停反馈：颜色是实体数据，不是全局常量

官方示例有一对观察者改按钮底色（`on_button_over_style` / `on_button_out_style`）。
本项目只有 `hover_sfx` —— 推一个音效，**画面零变化**。而音效是可以在设置页关掉的：
关掉之后鼠标划过按钮就完全没有反馈。

补视觉时撞上一个结构问题：`PointerOut` 要知道"恢复成什么色"，而菜单有三种原色
（强调按钮 / 普通按钮 / 灰掉的「读取存档」）。颜色散在 spawn 点的字面量里，
恢复时就只能"按标记查一张表"——那张表与 spawn 点之间没有任何东西保证同步。

正解是把颜色挂到实体上：

```rust
#[derive(Component, Debug, Clone, Copy)]
struct ButtonSkin {
    bg: Color,         // 常态底色（`Color::NONE` = 不画）
    border: Color,     // 常态边框
    hot_bg: Color,     // 悬停底色
    hot_border: Color, // 悬停边框
}
```

于是 `hover_in` / `hover_out` 都是无分支的：读自己身上的两对颜色，写其中一对。
**"恢复"与"设置"读的是同一份**，这是这套写法的全部理由。

顺手把 `VolumeDown` / `VolumeUp` 两个零字段标记合成 `VolumeStep { up: bool }`：
两个标记意味着两个组件类型、两个回调、两段只差一个布尔的实现。
带载荷之后"方向"是数据，加"静音"只是多一个变体。

### 17.5 `DespawnOnExit` 替掉手写清理

`intro.rs` 原来有一个只干一件事的系统：

```rust
.add_systems(OnExit(AppState::Intro), cleanup_intro)
fn cleanup_intro(mut commands: Commands, roots: Query<Entity, With<IntroRoot>>) { ... }
```

`DespawnOnExit(AppState::Intro)` 挂在根实体上就是它。差别不在代码量，
在**漏掉的后果**：这块是全屏铺底 + `GlobalZIndex(80)`，忘了清理的症状是
"字幕盖在棋盘上"且吃掉所有点击，表现为"进游戏后点什么都没反应"——
一个不会报错、也很难归因的失效。挂在实体上之后，"漏"这件事没有位置可发生。

### 17.6 一条被写错四次的框架事实：UI 节点默认就参与拾取

`menu.rs` 里曾经写着（`hud.rs` / `cards/panel.rs` / `route.rs` 各有一份同义句）：

> **必须可拾取**：UI 节点的默认行为是不参与拾取，不挂它的话点击会穿过菜单

**这是 0.14 的 `FocusPolicy` 语义，在 0.20 不成立。** 三处源码：

```rust
// bevy_ui-0.20.1/src/picking_backend.rs:8-10（模块文档）
//! Nodes without the `Pickable` component will still trigger events
//! and block items below it from being hovered.

// bevy_picking-0.20.1/src/hover.rs:284-288
} else {
    pointer_entity_set.insert(*entity, pick_data.clone()); // Emit events by default
    break;                                                 // Entities block by default
}

// bevy_picking-0.20.1/src/lib.rs:219
/// Entities without the [`Pickable`] component will block by default.
```

而 `Pickable::default()` 恰好是 `{ should_block_lower: true, is_hoverable: true }`
（`lib.rs:248-255`）——**与"不挂"完全等价**。全项目 27 处 `Pickable::default()`
是空转，删掉行为不变。

要留的是 `Pickable::IGNORE`（103 处）：它让**文字**退出命中，
于是鼠标停在字上时命中的是按钮本体而不是那行 `Text`。
`Pickable::IGNORE` = `{ should_block_lower: false, is_hoverable: false }`，
两种字段各有含义，别把 `IGNORE` 理解成"不可见"。

> 为什么这条值得单独写一节：错误的注释会让后面每一个新 UI 都照抄一遍
> `Pickable::default()`，并且把"漏挂会出 bug"的因果解释错。
> 一条能查到源码的结论，比十行"约定"值钱。

### 17.7 官方示例里不跟的三条

| 官方做法 | 为什么不跟 |
|---|---|
| `children![]` 宏（本项目 0 处 / `with_children` 57 处） | 本项目每个按钮要 `.observe(click).observe(hover_in).observe(hover_out)`，宏返回的是 bundle，**链不上 observer**；菜单还有 `if !intro.is_empty()` 这类条件分支。硬改会让两种风格混在同一函数里。 |
| `Button` + `ActivateOnPress` widget | 它带来 `Pressed` 状态、`PointerDragEnd` / `PointerCancel` 的按下态清理、键盘 Enter/Space 激活。但本项目的 `On<PointerClick>` 已经够用（picking 的 click 本身就是按下+释放配对），键盘开局也单独实现了。**不是"官方用了就要跟"，是"缺什么补什么"。** |
| 一个 `MenuButtonAction` 枚举 + 一个分派观察者 | 官方 5 个 action 里 4 个只碰 `NextState`，并集参数很小。本项目 9 个回调各要不同资源（`SfxBank` / `Settings` / `MenuState` / `MenuHint` 查询），合并后那个观察者要吃 8 个参数——**为统一付出的代价大于收益**。 |

### 17.8 验收面

- `cargo test -p tog-game`：275 通过（+2）。新增两条钉的是这次改动的目的本身：
  「每种皮肤的悬停都与常态可辨」（一个 hot 等于常态的皮肤不报错，只让按钮
  划过时一声不响也不变色——那正是改动前的样子）、「设置行常态不画底色」；
- 实机四连：裸跑主页 / `TOG_MENU_PAGE=settings` / `TOG_INTRO=1` / `TOG_SIM_INPUT`
  ——前三张截图肉眼对版，第四条**无 panic**（这条最关键：`esc_back` 里的
  `Option<Res<State<MenuState>>>` 就是为它写的）；
- `cargo clippy -- -D warnings` 零 error；`cargo fmt --check` 干净。
