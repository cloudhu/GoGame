# 07 · Bevy 工程规格

> 目标：让程序拿到本文就能起工程。API 以团队锁定的 Bevy 版本为准（0.15+），细节按实际 crate 版本调整。

---

## 1. 插件划分

```
TwilightPlugin (根)
├── CorePlugin          State 机 / 时间 / 全局常量
├── DataPlugin          .ron 加载 → Resource（启动时一次性）
├── RunPlugin           单局生命周期、房间推进、神火
├── BoardPlugin         九宫阵、图腾格、上阵
├── GearPlugin          装备铸造、淬炼、共鸣
├── TagPlugin           词条装配、触发链解析
├── BattlePlugin        ATB、伤害、技能、胜负
├── EconomyPlugin       香火 / 淬炼石 / 神格
├── MetaPlugin          天赋树、符文、解锁
├── UiPlugin            整备界面、战报
├── VisualPlugin        3D 低模、Shader、特效
└── SavePlugin          双存档分离、原子写
```

**每个 Plugin 只通过 Event / Resource 通信，不直接查询其他 Plugin 的组件。** 这条约束让 Vertical Slice 可以只装 4 个 Plugin 就跑。

---

## 2. 状态机

```rust
#[derive(States, Default, Clone, Eq, PartialEq, Hash, Debug)]
enum AppState {
    #[default] Boot,
    Meta,        // 局外：天赋树、符文
    Run,         // 单局
}

#[derive(SubStates, Default, Clone, Eq, PartialEq, Hash, Debug)]
#[source(AppState = AppState::Run)]
enum TurnPhase {
    #[default] Shop,
    Prepare,
    Battle,
    Settle,
}

#[derive(SubStates, Default, Clone, Eq, PartialEq, Hash, Debug)]
#[source(AppState = AppState::Run)]
enum RunFlow {
    #[default] RoomSelect,   // 门选择
    InRoom,                  // 房间内（TurnPhase 生效）
    RunEnd,                  // 结算
}
```

**`TurnPhase` 必须是 State 而不是 Resource 里的 enum 字段。** 用 State 才能用 `OnEnter` / `OnExit` 挂一次性系统，避免"每帧触发"的事故（04 §6 的备战淬炼就是这么踩坑的）。

> **实现偏差（2026-11-30，以 `docs/13 §11` 为准）**：
> 原型只落地了三段，没有按上面三个枚举铺开：
> `AppState = { Ready, Battle, Reward }`，`TurnPhase = { Intro, Running, Resolved }`。
> 原因是 `Shop`（商店）/ `Prepare`（备战）/ `RoomSelect`（门选择）这三个阶段的**内容都还不存在**，
> 先建空状态只会让 `OnEnter` 里全是空函数，等于是把规划伪装成实现。
> 三段的职责与设计一致：`AppState` 管玩家可见的大阶段，`TurnPhase` 管一次战斗的内部阶段。
> 接入商店与门选择时按本节的枚举回填，`TurnPhase` 由 `Battle` 一档扩成四档。

> **后续修正（2026-12-03）**：实际枚举是
> `AppState = { Menu, Ready, Battle, Reward, RunOver }`。
> 相比上一条多了两端：`RunOver`（一局结束，只能按 `R` 重开）与 `Menu`（主菜单，**已设为默认值**）。
>
> `Menu` 不是"又一个空状态"，它承载三件在系统层面必须成立的事：
> ① 开局是一个**动作**而不是既成事实；② 换棋手/看开场白有地方；③ 整备期的自动系统
> （`auto_deploy` / `auto_forge` / `auto_advance`）在菜单背后**不许跑**。
> 详见 `docs/18 §6.21`。

> **后续修正（2026-12-07）**：`AppState` 再插一档 `Map`，成
> `AppState = { Menu, Ready, Battle, Reward, Map, RunOver }`。
>
> 这里补的是上一条注释里说的「`RoomSelect`（门选择）」——它当时被推迟，理由是"内容不存在"。
> 现在内容存在了（`rooms.ron` 的 `acts` 给出每一位的候选房型，选完才装配那一段波次），
> 于是它按原计划回填成一个独立状态，而不是"结算页上的一个按钮"。
>
> 三条理由，每条都是"用别的形状就会坏"：
> ① 地图要决定**下一段装什么波次**——这是装配动作，不是显示动作；
> ② 它必须关掉整备期的全部系统（图上按 `F` 不该开始铸件，格子也不该还能布阵）；
> ③ 它必须能在同一状态里**连选多站**（非战斗房不进战斗、不进结算，产出入账后留在图上）。
>
> `Reward` 与 `Map` 因此是两个状态而不是一个：前者回答"刚才发生了什么"（每场一次），
> 后者回答"接下来去哪"（每站一次）。合在一起的话，`run_if(in_state(Reward))` 那种
> 面板会在地图上继续跑，而它写的是上一场的数。

---

## 3. 组件定义

### 3.1 神祇

```rust
#[derive(Component)]
struct God {
    id: GodId,
    pantheon: Pantheon,
    rarity: Rarity,
}

#[derive(Component, Default)]
struct GodLevel(u16);        // 1..=999

impl GodLevel {
    fn gain(&mut self, n: u16) { self.0 = (self.0 + n).min(999); }
    fn mult(&self) -> f32 { level_mult(self.0) }
}

#[derive(Component)]
struct Stats {
    atk: f32, mag: f32, hp: f32, max_hp: f32,
    def: f32, res: f32,
    atk_speed: f32,       // 默认 0.80
    crit_rate: f32,       // 计数制换算值
    crit_dmg: f32,        // 默认 1.5
    pen: f32, cdr: f32, heal_bonus: f32,
}

#[derive(Component)]
struct BoardPos { row: u8, col: u8 }     // row/col ∈ 0..3

#[derive(Component)]
struct TagSlots(Vec<TagId>);             // 容量 1，Lv100 后 2

#[derive(Component)]
struct GearSlots([Option<Entity>; 3]);

#[derive(Component)]
struct TriggeredThisWave { mask: u16 }   // 每词条 1 bit，Settle 清空
```

### 3.2 战斗

```rust
#[derive(Component, Default)]
struct Atb(f32);                          // 0..100

#[derive(Component)]
struct CritCounter { need: u32, count: u32 }

#[derive(Component)]
struct Skill { cd: f32, remaining: f32, rule: TargetRule }

#[derive(Component)]
struct Alive;                             // 死亡时移除
```

### 3.3 装备

```rust
#[derive(Component)]
struct Gear {
    material: Material,
    forged_as: ForgeId,
    tier: u8,          // 1..=5
    refine: u32,
    resonance: Option<Pantheon>,
}
```

`refine` 与 `tier` 分开存（见 04 §7）——混成一个字段，单局回滚会计错账。

---

## 4. 资源定义

```rust
// ── 局内（单局结束即销毁）─────────────────────────
#[derive(Resource, Default)]
struct RunState {
    room_index: u8,           // 1..=15
    act: u8,                  // 1..=3
    flame: u8,                // 神火，初始 3
    faith: u32,               // 香火，清零
    forge_stones: u32,        // 淬炼石，清零
    stamina: u32,             // 体力：局内唯一动作面额，起手 8 / 上限 12
    divine_uses: u8,          // 神力剩余次数（每遭遇 2）
    faith_split: [u8; 4],     // 50/25/20/5
    ascension: u8,            // 劫数
}

// ── 跨局（永久）─────────────────────────────────
#[derive(Resource, Default)]
struct MetaState {
    essence: u32,             // 神格
    talent_nodes: BTreeSet<TalentId>,
    runes_owned: BTreeSet<RuneId>,
    runes_equipped: Vec<RuneId>,
    highest_ascension: u8,
    stats: RunStats,
}

// ── 内容生成用 RNG（战斗层禁用）───────────────────
#[derive(Resource)]
struct ContentRng(ChaCha8Rng);
```

**`RunState` 与 `MetaState` 是两个独立 Resource，序列化到两个独立文件。** 单局回滚（重开、退出）只清 `RunState`。这是 Roguelite 最常见的数据事故来源。

---

## 5. RNG 边界（重要）

| 层 | 允许 RNG | 说明 |
|---|---|---|
| 房间生成 | ✅ | 门候选、房间池抽取 |
| 商店刷新 | ✅ | 3 个候选 |
| 掉落 | ✅ | 权重表 |
| 图腾格位置 | ✅ | 每房间 2 格 |
| **战斗模拟** | ❌ **绝对禁止** | 暴击/闪避/触发全部是计数制 |
| **等级/伤害结算** | ❌ | 确定性 |

**CI 检查**：在 `BattlePlugin` 目录下搜索 `rand` / `random` / `thread_rng`，出现即 CI 失败。

```rust
// build.rs 或 CI 脚本
// grep -rn "rand" src/battle/ && exit 1 || exit 0
```

---

## 6. 系统调度

```rust
app.configure_sets(FixedUpdate, (
    BattleInput,
    AtbTick,
    ActionSelect,
    DamageCalc,
    DamageApply,
    DeathCheck,
    TriggerResolve,
).chain());
```

| Set | 职责 | 关键约束 |
|---|---|---|
| `AtbTick` | ATB 累加、判定出手者 | 同 ATB 值按行→列排序 |
| `ActionSelect` | 目标选择（6 级优先级） | 全确定性 |
| `DamageCalc` | 伤害公式 | 纯函数，可单测 |
| `DamageApply` | 扣血、护盾、状态 | — |
| `DeathCheck` | 移除 `Alive`，触发 `sacrifice` | — |
| `TriggerResolve` | 触发链 BFS | `MAX_DEPTH=8`，每词条每波 1 次 |

**全部在 `FixedUpdate`。** 渲染只在 `Update` 读快照，掉帧不影响战斗结果。

### 6.1 备战淬炼的挂载点

```rust
app.add_systems(OnEnter(TurnPhase::Shop), resolve_prepare);

fn resolve_prepare(
    mut q: Query<(&GodLevel, &mut Gear, &ForgeDir), With<PrepareTag>>,
    mut pool: ResMut<ArtifactPool>,
) {
    for (level, mut gear, dir) in q.iter_mut().take(2) {   // 上限 2 个备战位
        let quality = 1 + level.0 / 100;
        gear.refine += dir.0.quality_bonus(quality);
    }
}
```

**必须是 `OnEnter`，不能放在 `Update`。** 放 `Update` 里会每帧淬炼，装备瞬间拉满，T5 变成必达。

**`ForgeDir` 必须由玩家输入**，不能给 `Default`。这是防挂机化的最后一道闸。

---

## 7. 数据加载

```rust
#[derive(Resource)]
struct GameData {
    tags: TagTable,          // config/tags.ron
    gear: GearTable,         // config/equipment.ron
    grades: GradeTable,      // config/grades.ron
    rooms: RoomTable,        // config/rooms.ron
    enemies: EnemyTable,     // config/enemies.ron
    economy: EconomyTable,   // config/economy.ron
    meta: MetaTable,         // config/meta.ron
}

fn load_data(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(GameData {
        tags:    assets.load("config/tags.ron"),
        // ...
    });
}
```

**代码里不写死任何数值常数。** 只有 `MAX_DEPTH = 8` 这类安全阀可以是常量。

> **实现偏差（2026-11-30，以 `docs/13 §10` 为准）**：
> 实际落地没有走 `AssetServer` 异步加载，而是在 `main` 里同步读、校验、转换后再插进 App。
> 两个原因：① 配置缺失是启动期致命错误，应该报错退出而不是异步加载失败；
> ② 数据要先转成 `tog-core` 的规则类型才能用，`AssetServer` 的句柄态不适合做转换。
> 读取与转换在独立 crate `tog-config` 里，规则层依旧零依赖。
> 另外新增了 `config/combat.ron`：减免常数、帧率、基准属性原先散在 Rust 常量里。

---

## 8. 存档

```rust
fn save_meta(meta: Res<MetaState>) {
    let ron = ron::ser::to_string_pretty(&*meta, Default::default()).unwrap();
    let tmp = "meta.ron.tmp";
    std::fs::write(tmp, ron).unwrap();
    std::fs::rename(tmp, "meta.ron").unwrap();     // 原子写
}
```

| 文件 | 内容 | 丢失后果 |
|---|---|---|
| `meta.ron` | `MetaState` | 严重（玩家永久进度） |
| `run.ron` | `RunState` | 轻微（只丢一局） |

**保存时机**：房间结算后、陨落/通关时、元层购买后。**不要在战斗中每帧保存**。

**原子写（tmp → rename）是必须的**：直接覆盖写入时崩溃会得到半截 JSON，玩家永久进度全毁。这是最容易忽略又最致命的一条。

---

## 9. 3D 与 Shader

### 9.1 低模拼装

| 部位 | 几何体 | 变化依据 |
|---|---|---|
| 躯干 | Cylinder | 神系决定高矮胖瘦 |
| 头 | Sphere | — |
| 冠 | Cone / Torus | 神系决定形状 |
| 环（阵营标记） | Torus | 神系配色 |
| 武器 | Box / Capsule | 词条决定 |

全部用 **Instanced Mesh**，单场景 60+ 单位不掉帧。

> **实现偏差（2026-11-30，补充在 §9 开头）**：中文 UI 文字**不需要**往仓库里放字体文件，
> 但需要显式打开两个 Bevy 特性，否则要么整块文字不渲染、要么每帧刷 ICU4X 报错：
>
> ```toml
> bevy = { version = "0.20.1", features = ["system_font_discovery", "complex_script_segmentation"] }
> ```
>
> Bevy 0.20 的文字走 Parley，`TextFont::font` 可以直接填**字体族名**
> （`FontSource::families("Microsoft YaHei, SimHei, sans-serif")`）。
> 但默认不编译 `parley/system`，字体族名一个都解析不到——症状是连 ASCII 都不画，
> 而不是显示成豆腐块。详见 `docs/13 §11.4`。
>
> **镜头参数（2026-11-30 二次定案，以 `docs/13 §13.1` 为准）**：
> 俯角 **48°**、视场 **50°**、斜距 **13.0**、取景点下移 1.34（等价于画面整体上移约 100px）。
> 本节初稿写的是"45° 俯视"，与实测基本一致，但只写角度不够——
> 角度、视场、距离、取景中心是四个联立参数，任何一个单独改都会让
> "前排挡住后排"或"UI 压住棋子"重现。
>
> 棋盘从 3×3 扩到 8×8 之后，这组数**不再能靠手感调**：它被上下两条 UI 挤死
> （顶部 HUD 56px、底部手牌栏 170px），解的是"四角投影恰好落在 76..540"的
> 唯一解。改动请连同 `ui_ready.png` 一起复验。

### 9.2 四组 Shader 参数

```wgsl
struct GodUniform {
    rim_color: vec4<f32>,       // 神系主色
    rim_intensity: f32,         // 升星阶跃：1.0 → 2.5 → 4.0
    dissolve: f32,              // 献祭：0.0 → 1.0
    dissolve_noise_scale: f32,
    totem_glow: f32,            // 站在图腾格时
    crush_overlay: f32,         // 999 神威：全屏后处理强度
}
```

| 效果 | 触发 | 实现 |
|---|---|---|
| 升星阶跃 | 等级跨 100/200/300/500 阈值 | `rim_intensity` 阶跃 + `Transform::scale` 1.0→1.15→1.3 |
| 献祭溶解 | 献祭词条触发 | `dissolve` 0→1 配合 noise 阈值裁切 + 边缘发光 |
| 图腾光带 | 站在图腾格 | 地面 SDF 环，`smoothstep` 描边 |
| 神威碾压 | 999 级击杀触发 | 全屏径向模糊 + 震屏 + `crush_overlay` |
| 权柄光环 | 200 级解锁 | 环形 Mesh + 加法混合 |

**Shader 参数必须从 `GodLevel` 派生，不能从 `tier` 派生**——两套等级（等级/装备阶）各管一层视觉，混用会让玩家看不懂"我现在强在哪"。

---

## 10. 性能预算

| 项 | 目标 | 备注 |
|---|---|---|
| 单波单位数 | ≤ 24（12v12） | 超过需改抽象兵棋表现 |
| `FixedUpdate` 单 tick | < 2ms | 触发链 BFS 是热点 |
| 帧率 | 60 fps @ 1080p | 中端显卡 |
| 内存 | < 800 MB | 低模 + 实例化 |
| 启动加载 | < 3s | 7 个 .ron 一次性读 |

**触发链 BFS 是最可能的热点**：一次链式爆发的深度 8、分叉 3，理论节点 3^8 = 6561。必须用 `Vec` 队列 + 去重，不能用递归。

---

## 11. 工程红线（PR 打回项）

1. 战斗模块出现 `rand` → 打回
2. `TurnPhase` 用 bool 而非 State → 打回
3. `RunState` 与 `MetaState` 合并为一个 Resource → 打回
4. 塔层出现 `stat *= 1.x` 的属性乘算（违反裁决 C）→ 打回
5. 数值常数写死在 Rust 里 → 打回
6. 存档非原子写 → 打回
7. 触发链递归实现 → 打回
8. 天赋 `effect` 出现 `Float` 字段 → 打回
