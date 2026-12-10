# 37 · 卡牌域的两个写者：与 diplopod 的一次逐条对照

> 起因：把 `E:\Projects\diplopod` 的 `food.rs` 与 `crates/tog-game/src/components/card.rs`
> 摆在一起看，结论是"后者还残留面向对象"。这个判断**方向对、落点偏**。
> 本文按证据把偏差定位到真正的那一层，并记录本轮改掉的部分与**故意不改**的部分。
>
> 读法：§1 是结论，§2 是逐条对照表，§3–§5 是本轮改动，§6 是反对意见与理由，
> §7 是剩余欠账。不想读全文的话，只读 §1 和 §6。

---

## 1. 结论

**病灶不在 `food.rs` 那一层。**

diplopod 的 `food.rs` 只有 28 行，做三件事：零载荷标记 `Food`、位置组件 `Position`、
一个 `On<Add<Food>>` 观察者把网格/材质/变换挂上去。这个形状本项目**在本轮之前就已经有了**：

| diplopod | 本项目 | 落地时间 |
|---|---|---|
| `#[derive(Component)] pub struct Food;` | `HeroFace` / `GearFace` / `EffectFace` / `TrickFace` | 2026-12-09（`docs/34 §4`） |
| `add_mesh(On<Add<Food>>, ..)` 派生表现 | `on_hero_face_added` … 四个 observer | 同上 |
| `commands.spawn((Food, position))` | `commands.spawn((CardRoot, SlotIndex(s), InHand))` + `attach_face` | 同上 |
| `Query<&Position, With<Food>>` | `Query<&HeroFace, With<InHand>>` | 同上 |

**真正的偏差是另一个：同一个事实有两个写者。**

```text
本轮之前（双向）
    Hand.slots ──写──▶ 实体
         ▲               │
         └──── project_hand_view（每帧从实体重算）──┘
```

`systems/card_view.rs` 每帧把实体上的 Face 组装回 `Hand.slots`，而 `shop::buy`、
`cards::resolve`、`gear_ui`、`deck` 又把 `Hand.slots` 写成它们想要的样子，实体再由
`sync_hand_entities` 跟着改。两个方向同时存在时，"谁赢"由**帧序**决定，而那条帧序
没有任何一处声明。为了让它别打架，代码里长出了两样东西：

- `project_hand_view` 的「只增不删」守卫（30 行 + 一段自认是"迁移期补丁"的注释）；
- "投影必须排在最后"这条隐含约定（`PostUpdate`）。

这不是面向对象，但**后果与面向对象一样**：状态分散在两个地方，一致性靠约定而不是靠构造。

**本轮的处置**：删掉反向投影（整个 `card_view.rs`，149 行），实体同步从"比有没有"
改成"比内容"，四个 UI 系统搬进新声明的 `SimSet::Project`。

---

## 2. diplopod 六条判据 × 本项目

| # | 判据 | diplopod | 本项目（本轮前） | 本轮后 | 判定 |
|---|---|---|---|---|---|
| 1 | 身份用零尺寸标记组件 | `struct Food;` | 四个 Face **带载荷**（`HeroFace(Card)`，`Card` 15 字段） | 不变 | **一致**（载荷大小是规模差异，见 §6.1） |
| 2 | 表现是对 `Add<T>` 的反应 | `add_mesh` | `on_*_face_added` | 不变 | **一致**（早已落地） |
| 3 | 集合归 World，Resource 只放实体代表不了的 | `DiplopodSegments(Vec<Entity>)` | `Hand.slots: Vec<Option<HandCard>>`（**存值**） | 存值但**单向** | **差异保留**，理由见 §6.2 |
| 4 | 状态迁移 = 增删组件，不是改字段 | `remove::<Poison>()` | `InHand`/`InShop` 已用组件；`offers[i] = None` 仍改字段 | 不变 | **部分一致**，见 §7 |
| 5 | 跨系统用 Message | `SpawnConsumables` | `PlayRequest` / `SpecialPlay` / `EquipRequest` | 不变 | **一致** |
| 6 | 系统按动词切最小 + `run_if` + 显式集 | `(Derive, Input).chain()` 式的显式顺序 | 11 个子模块，但四条 UI 系统**不在任何集里** | 新增 `SimSet::Project` | **本轮修掉** |

第 3 条是唯一真正的架构分歧，第 6 条是一个真实缺陷，其余四条本项目已经对齐。
"面向对象"的观感来自第 3 条的形状（一个带方法的聚合），但**性质**是双写者。

---

## 3. 改动一：删掉反向投影

`systems/card_view.rs` 整文件删除（149 行），连同它的插件注册。

留下的方向只有一条：

```text
Hand.slots / Shop.offers  ──sync_*_entities──▶  实体（Face + SlotIndex）
      （规则真源）                                （投影）
```

`compose`（四个 Face → `HandCard`）搬到了 `components/card.rs::compose_card`。
理由写在函数注释里：它是**唯一**一处「组件组合 → 值对象」的反向映射，
四个分支必须与 `HandCard` 的四个变体逐条对应；放在哪个系统里，下一个用它的系统
就会再抄一份 `match`，而两处漂移的症状是"某类牌在某个界面上变成空白"，没有日志。

---

## 4. 改动二：实体同步比"内容"，不只比"有没有"

`sync_hand_entities` 原来只处理两种不一致：视图有实体没有（补建）、实体有视图没有（删）。
"两边都有"就当对上了。这一条有一个真实后果：

```text
重开一局 → reset_run_start 把 Hand.slots 换成新起手牌
         → 上一局的实体还在，槽位也还有牌
         → "有牌、内容不同" 被当成 "对上了"
         → 屏幕上留着一整排上一局的牌
```

旧实现靠**反方向投影**把视图改回去，症状是"重开之后手牌没变"——而没有任何日志
指向那里。现在由内容比较换掉实体：

```rust
(Some(want), Some((_, Some(have)))) if have == want => {}      // 一致，一格都不动
(Some(want), Some((old, _))) => { despawn(old); spawn(..) }    // 内容变了，换实体
```

"一致就不动"不是优化，是**双击与拖拽能不能用的前提**：picking 的连击计数按实体记
（`PointerState.clicking`），拖拽中的实体被换掉则 `PointerDragEnd` 不触发。

两条新测试，都验证过"拆掉修复会红"：

| 测试 | 拆掉什么 | 红在哪 |
|---|---|---|
| `手牌内容变了要换实体` | 把内容比较退化成"两边都有就跳过" | `left: name "试" / right: name "换"` |
| `手牌内容一致时不换实体` | 把早退分支去掉（每帧重建） | 实体 id 变了 |

---

## 5. 改动三：把"碰巧对"改成"声明过"

四条 UI 系统 —— `sync_hand_entities` → `sync_hand_layout` → `sync_shop_entities`
→ `refresh_card_ui` —— 之前**不属于任何 `SystemSet`**。它们读 `Hand` / `Shop`
的终值，却没有一处声明"必须在写规则的系统之后"。能跑对，是因为注册顺序恰好靠后。

新增第四集：

```rust
(Derive, Input, Equip, Project).chain()
```

`Project` 的语义一句话：**所有写规则的系统跑完之后，才做"规则状态 → 界面"的收尾**。
`sync_card_edges`（读 `Roster` / `Deploy` 写描边）与 `refresh_pilot_book` 一并搬进来。

同一个判据在 `docs/33 §13` 里写过：两个系统写同一对组件时，"谁后跑"必须是声明过的事实，
不能是注册顺序。这四条系统此前正好踩在反面。

---

## 6. 两处**故意不改**，以及理由

### 6.1 不把 `Card` 拆成组件、不把手牌搬到实体上

先看证据，不靠判断：

```bash
$ grep -rn "\.color\b\|\.note\b\|\.resonance\b\|\.pantheon_full\b\|\.proto_label\b" --include=*.rs .
systems/deploy.rs:543        color: card.color,          # 组装 PantheonView
systems/enemy_preview.rs:225 note: card.note.clone(),    # 敌方预览
ui/inspect.rs:870/881/883    proto_label / note / resonance
ui/cards/face.rs             全部卡面文案
```

`Card` 有 8 个消费者，横跨"上阵组装"、"敌方预览"、"属性面板"、"卡面"。
把表现字段挪出去，就要给这四处各加一条"按 `pantheon_id` 回查配置"的路径——
而回查会失败，失败要有兜底，兜底就是**第二套文案**。这正是 `docs/33` 判据 1 反对的形状。

**判据**：`Card` 是配置投影出的**模板**，模板持有渲染好的字符串是合理的
（它来自 `.ron`，一份来源，不存在两处会漂移的副本）。真正该反对的是
"实体上挂一份模板的克隆"——而这一点在 §6.2 里已经用"单向"约束住了。

### 6.2 `Hand.slots` 存值而不是存 `Entity`，这是本轮唯一反对 diplopod 的地方

diplopod 的 `DiplopodSegments(Vec<Entity>)` 存句柄，因为蛇只需要顺序，数据都在实体上。
本项目的 `Hand.slots` 存 `HandCard`，因为它的读者是**纯函数**：

| 读者 | 为什么必须是纯的 |
|---|---|
| `deploy::play_card` | 三条出牌通路（点击 / 双击 / 拖拽）的唯一落点；三次返工都是"某条通路漏了一条规则" |
| `auto_buy_pick` | 四次返工，每次症状都一样（日志里没有锦囊）；抽成纯函数后是几条 `assert` |
| `Shop::affordable` | 同上 |

544 个测试里绝大多数不建 `World`。把 `Hand` 改成 `Vec<Option<Entity>>`，`play_card`
就必须吃一份"查询快照"——**而那份快照就是 `Hand`**。绕一圈回到原地，只多了 91 处改动。

所以本轮的判据不是"真源必须在实体上"，而是：

> **同一个事实只能有一个写者。写者在哪一侧不重要，重要的是另一侧不写回去。**

这一条比"集合归 World"更基本：diplopod 之所以能把集合放在实体上，是因为它没有
需要脱离 `World` 做断言的规则层。本项目有，于是规则真源留在 Resource，实体做投影。
**形状不同，性质相同。**

诚实标注：如果将来规则层搬进系统（`play_card` 变成 `SystemParam` 版），
`docs/34 §5` 第 2 项那条路径依然成立，可以再走一次。

---

## 7. 剩余欠账（更新 `docs/34 §5`）

| 项 | 规模 | 状态 |
|---|---|---|
| `Hand.slots` → 删投影 | 113 处 | **完成**（删 149 行；存值保留，见 §6.2） |
| `refresh_card_ui` 是 100+ 行上帝系统 | 1 处 | **已完成**——拆成 `show_shop` / `refresh_card_texts` / `tint_offer_bg`，按 `resource_changed` 驱动（`docs/38 §7.3`） |
| `sync_*_entities` 每帧无条件对账 | 3 条 | **已完成**——挂 `run_if`（`docs/38 §7.3`） |
| `Shop.offers: Vec<Option<Card>>` → 实体 | 见 `docs/38 §8` 的重新计数 | 未动。最小的一处；`offers[i] = None` 应改成 `remove::<HeroFace>()` |
| `Roster.gods: Vec<GodEntry>` → 实体 | 见 `docs/38 §8` | 未动。`GodRoot { id }` 是"指向 Resource 行的句柄"，要连 `tog-core` 的 id 映射一起动 |
| `Toast::show/warn/awake`（`&mut self` 方法） | 72 处 | 未动。应改实体 + `Lifetime`；三个时长（2.6/3.4/4.2）也该进 RON |

"没做"与"决定不做"是两件事。上表后三项是**没做**（有明确下一步）；
§6 的两项是**决定不做**（有判据与证据）。两者都不该被下一轮当成漏洞重复补。

`docs/38 §8` 另外记下了两条**决定不做**（消费者抽象、`sync_shop_entities` 的
O(n²)）以及各自的理由——那两条看起来像欠账，实际上是把它们留在原地的成本更低。

---

## 8. 验证

- `cargo fmt --check` 干净；
- `cargo test --workspace` **544 项全绿**（+2 条新测试，两条都验证过拆掉会红）；
- `cargo clippy --workspace --all-targets -- -D warnings` 与
  `--features inspector` 两次零错误；
- 实机：`TOG_DEMO_HAND=8` 起手满 8 张，手牌栏折叠与卡面正常，日志无 panic。
