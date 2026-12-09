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

## 2. 五层职责

```text
delegates/   外部事件 → 世界内意图（键盘、ESC、调试注入、截图）
     ↓
ui/          资源 → 界面；点击 → 请求（不改规则数据）
     ↓
systems/     每帧推进：读组件/资源，写组件/资源
     ↓
components/  纯数据：这个实体现在是什么
     ↑
entities/    装配：一尊神/一张牌/一块棋盘由哪些组件拼出来
```

依赖方向**自上而下**，`components` 不被任何层依赖（它只依赖 Bevy）。
`tog-core` 仍然零依赖，`tog-game` 单向依赖它——ECS 分层不改变规则层的位置。

| 层 | 回答的问题 | 允许做 | 禁止做 |
|---|---|---|---|
| `entities/` | 它生下来是什么 | 读配置、一次性算派生字段、`spawn` | 每帧逻辑、读输入、布局 |
| `components/` | 它现在是什么 | 数据、标记、状态 | 行为、查询、写别的组件 |
| `systems/` | 它每帧变成什么 | 查询、读写资源、发命令 | 持有跨帧状态、直接建 UI 树 |
| `ui/` | 玩家看到什么 | 建节点、切 `Display`、发请求 | 直接改规则数据（如 `Stamina`） |
| `delegates/` | 外部怎么进来 | 读按键、转发、注入 | 绕过域系统直接改数据 |

---

## 3. 目录现状

```text
crates/tog-game/src/
├── main.rs                  应用装配（插件顺序、兼容别名）
├── data.rs                  配置加载与规则参数包
├── entities/
│   ├── board.rs             GodEntry / Roster / MergeBook / BoardShape / spawn_god
│   ├── card.rs              Card / CardPool / HandCard / Hand（模板与手牌数据）
│   └── enemy_preview.rs     敌方编成预览与敌方实体
├── components/
│   ├── god.rs               GodRoot / GodPart / CellTile / March /
│   │                        PrepareState / WarState / DiedState / DeadGod
│   └── card.rs              CardRoot / InShop / InHand / CardUi / ShopRoot /
│                            HandSlot / CardBorder / UiSig …
├── systems/
│   ├── lifecycle.rs         **样板**：状态投影 + 行军 + 阵亡 + 复活
│   ├── state.rs             AppState / TurnPhase / 战斗推进
│   ├── deploy.rs            布阵与撤回
│   ├── gear.rs              装备穿脱与战斗接入
│   ├── pilot.rs             棋手等级、人口、天赋
│   ├── run.rs               单局推进与结算
│   ├── enemy_ai.rs          敌方棋手打牌
│   ├── enemy_pilot.rs       敌方棋手经验账本
│   ├── route.rs             三幕地图
│   ├── forge.rs / sale.rs / settle.rs / sfx.rs / vfx.rs
│   └── params.rs            跨系统的 SystemParam 包（原 ctx.rs）
├── ui/
│   ├── cards.rs             商店 / 手牌 / 卡面 / 天赋册（**待继续拆分**）
│   ├── hud.rs / inspect.rs / unit_plate.rs
│   ├── menu.rs / intro.rs / settings.rs / gear_ui.rs
└── delegates/
    ├── input_sim.rs         键鼠与自动演示的注入
    ├── esc.rs               ESC 键
    └── flags.rs             环境变量开关
```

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

---

## 5. 实体规范

### 5.1 一个角色由什么组成

```text
GodRoot{id}
├─ PrepareState / WarState / DiedState   三选一
├─ March(Vec3)                            有则行军
├─ DeadGod{age,base,base_scale}           有则正在播倒下
├─ WornGearVisual                         装备外观
└─ Transform / Visibility                 表现
```

生成只有一个入口：`entities::board::spawn_god`。起手阵容与"打出上阵"
共用它——分开写两份的后果不是多几行，而是有一处加了新部件、另一处没加，
玩家会看到两种长得不一样的神。

### 5.2 卡牌：模板与实例分开

```text
Card（模板，entities/card.rs）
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

**为什么 `Card` 还不在 `components/`**：它没有"每帧变化"的字段，是配置的
只读投影。等商店 / 手牌真正改成实体查询（§9 第 2 项）后，模板会降级成
`CardTemplate` 资源，实体只留 `CardFace` 与位置状态。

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

---

## 8. 迁移对照表

| 旧路径 | 新路径 | 说明 |
|---|---|---|
| `board.rs` | `entities/board.rs` | 生成、Roster、棋盘几何；阵亡/行军已抽出 |
| `cards.rs` | `ui/cards.rs` | 卡面与商店 UI；卡牌模型已抽出 |
| `Card` 等模型 | `entities/card.rs` | 模板、手牌、四态牌 |
| `ctx.rs` | `systems/params.rs` | 跨系统 `SystemParam` |
| `state.rs` | `systems/state.rs` | 状态机与战斗推进 |
| `deploy.rs` / `gear.rs` / `pilot.rs` / `run.rs` | `systems/…` | 域系统 |
| `enemy_ai.rs` / `enemy_pilot.rs` / `enemy_preview.rs` | `systems/…`、`entities/enemy_preview.rs` | 敌方 |
| `hud.rs` / `inspect.rs` / `unit_plate.rs` / `menu.rs` / `intro.rs` / `settings.rs` / `gear_ui.rs` | `ui/…` | 界面 |
| `input_sim.rs` / `esc.rs` / `flags.rs` | `delegates/…` | 外部入口 |
| `board::GodRoot` 等 | `components/god.rs` | `board` 仍 re-export，旧路径可用 |

### 兼容别名

`main.rs` 在 crate 根保留了旧模块名的 re-export：

```rust
pub(crate) use entities::{board, enemy_preview};
pub(crate) use systems::{deploy, gear, params as ctx, …};
pub(crate) use ui::{cards, hud, inspect, …};
```

全仓几百处 `crate::board::Roster` 不必和"文件搬家"在同一次改动里完成。
**新代码一律写新路径**；旧路径只在迁移期存在。

---

## 9. 债务与下一步

按收益排序，每一项都应单独提交、单独验证：

1. **`ui/cards.rs` 仍是 5624 行**。下一步按"抽取 → 渲染 → 交互"拆成
   `ui/cards/{mod,draw,view,interact}.rs`，模型已经先搬走了。
2. **卡牌位置状态：手牌已消费，货架未**。
   手牌侧已完成（2026-12-09 第二批，见 `docs/33 §7`）：`InHand` + `SlotIndex`
   是唯一真源，`Hand.slots` 降级为投影，增删走 `ui::cards::sync_hand_entities`。
   货架侧仍用 `Shop.offers` 推进，`fill_shop` 还在整排重建。下一步照抄手牌那套，
   但 `buy` / `reroll` / `refill_slot` 三个写点必须一起改。
   具体方案见 `docs/34 §5`。
3. **`entities/board.rs` 仍带 `setup_board` / `handle_input`**。
   前者是 UI 装配、后者是输入代理，各自应搬到 `ui/board.rs` 与
   `delegates/board_input.rs`。
4. **旧路径别名**：等 `crate::board::` / `crate::cards::` 的引用清零后删除，
   并把 `pub(crate)` 收紧到实际需要。
5. **`Table` / `CardWorld` / `CardNodes` 这些 SystemParam 包**：
   `params.rs` 只放跨域共享的；单域用的应该留在域文件里。

---

## 10. 新代码检查清单

- [ ] 这个类型是"身份 / 状态 / 过程"里的哪一类？放对文件了吗？
- [ ] 组件里有行为吗？有就搬到系统。
- [ ] 这个字段有几个写者？超过一个就停下，先定唯一写者。
- [ ] 状态是不是从规则层派生的？自己记的那份会不会和规则层不一致？
- [ ] 系统顺序是约束还是巧合？`chain()` / `in_set()` 写出来了吗？
- [ ] 新入口是否复用了既有请求路径，还是又写了一套规则？
- [ ] 这个行为有可 grep 的验收面吗？半秒内结束的动画尤其需要。
- [ ] 旧路径别名还需要吗？新代码有没有又写了旧路径？
