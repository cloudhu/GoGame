# 36 · Agent 能力基线：把今天学到的变成「下次能用」

> 记录日：2026-12-09。今天 15 笔提交，把 `docs/32`–`docs/35` 与专家包
> `skills/bevy-ecs-guide/references/`（12 份）推到了「专家」档。
>
> **学习 ≠ 能力。** 能力的判据是：遇到症状能定位、能查到可执行判据、
> 拿得出源码/实机证据、并且知道自己哪一层还没读到。这篇就是把散在
> 四份文档和专家包里的东西，收成一张「下次直接用」的入口表。
>
> 位置说明：专家包在 `~/.workbuddy/plugins/marketplaces/my-experts/plugins/bevy-game-developer/`，
> **不在本仓库的 Git 里**；本文件是仓库内的能力索引快照，引用它的节位即可复现。
> 节位缩写沿用 `docs/35 §0`：`35§12` = 本篇文档 §12，`api§14d` = 专家包
> `references/api-0.20.md §14d`，`engine§4b` = `references/engine-internals.md §4b`。

## 0. 今天之后，Agent 能做什么

每行都是「现在能独立完成」的事，不是「读过」；首查一列就是下次该翻的地方。

| 能力 | 现在能独立完成 | 首查 | 边界 |
|---|---|---|---|
| 数据归位 | 判断一份数据进组件 / 资源 / 值对象；集合进 World，资源只放没有实体能代表的东西；按职能拆文件并守住门面 | `32§2` `33判据1–3` `34§2` · `module-boundaries.md` | 不把「拆得细」当目标，过度拆分有症状表 |
| 调度诊断 | 用 `SystemSet` 把顺序定死；诊断"时好时坏"先查未声明顺序；知道 `FixedUpdate` / `RunFixedMainLoopSystems` 五段式与 `ApplyDeferred` 的自动插入 | `state§5.2b` `engine§1` · `state-and-scheduling.md` | 歧义检测默认 `LogLevel::Ignore`，不会替你报警 |
| 反应式生命周期 | 用 `On<Add<T>>` / 钩子 / `Changed<T>` 取代手写同步；区分观察者与 Message；知道 callbacks 与观察者的分工 | `33判据5/6` `33§9` `34§2` · `ecs-patterns.md` | callbacks 本仓 0 处，这个 0 是对的，不为"先进"引入 |
| 实体禁用与退场 | 用禁用组件让"死掉"从查询里消失；安排动画/隐藏/禁用的先后；避开 `Option<&T>` 不算提及、子树不随父禁用等坑 | `33§11` `31` · `api§7` · `engine§4b` | 禁用挡查询，挡不住观察者 |
| UI 形态与交互 | 一屏一状态一树；多退少补 + 先比后写；picking 事件的两个实体；焦点三件套的采集/推进都在 `PreUpdate` 且 `.chain()` | `32§7` `33§16/§17` `ui§5b–5d` | 0.20 没有 `ReceivedCharacter`，也没有旧 `Interaction` |
| 资源路径与加载 | 定位"开发期正常、交付即坏"；根路径覆盖口子、重复 loader 的真实行为、`AssetBarrier` 的监听顺序、资源源注册时机 | `35§15` · `api§14d` · `advanced§3` | 私有格式/写盘/CDN 读过但本项目不用，别顺手加 |
| 插件选型与接入 | 四步检索 + 三门槛 + `cargo tree -d`；查两级 `default-features`；接入后记一笔账；知道难点在领域才用插件 | `33§14` · `ecosystem.md §七` | 已实证：kira 音频与 inspector 各踩过一次套娃坑 |
| 输入设备 | 11 种输入的状态/事件 API 映射；字符输入走 `Key::Character`；手柄热插拔与触摸/鼠标各自事件 | `35§18` · `advanced§4` | 项目只用 picking + 少量 `ButtonInput`，其余是备用 |
| App 生命周期 | 四种 App 骨架、runner、退出条件、设置持久化（`IfChanged`/`Deferred` 防抖）、`info_once!` 防洪泛、无头运行 | `35§16` · `app-lifecycle.md` | 单帧截图用 `Screenshot`，别抄 headless_renderer |
| 机制级解释 | 从调度 DAG、`QueryState` 原型匹配、位集冲突、缓冲同步、观察者双 target、抽取交换解释行为；用 `shuffle_seed` 把概率 bug 变稳定 | `engine§1/§2/§4b–4i` | 原 4 项欠账已清零；§5 另列 5 项新边界 |
| 变更检测与重绘控制 | 判断"这个 `run_if` 到底能不能省"；区分"只读借用"与"真写"；把"先比后写"贯彻到同一函数的每个字段 | `api§12b` · `engine§4i` | 只到 `DerefMut` 一层；`Tick` 的 wrap 策略未读 |
| 验收与回归 | 写完判据要能写"拆掉修复就变红"的测试；最后跑 fmt + 全量 test + 两次 clippy（含 `inspector`） | `08` · `33§8` · 本仓闸门命令 | 测试全绿不等于判据有效，先看测试是不是真红过 |

## 1. 症状 → 首查（今天真实踩过的坑）

**用法：先在这一表定位，再去 §0 的「首查」读判据，不要先改代码。**

| 症状 | 真因 | 首查 |
|---|---|---|
| 英雄阵亡没播动画就消失 / 同帧隐藏仍在画 | 禁用组件冻结子树传播；`Hidden` 与 `Fallen` 同帧时子实体仍按 `InheritedVisibility` 绘制 | `31` `33§11.3–11.4`：`DiedState` → 动画 → `Hidden` → 下一帧 `Fallen` |
| 敌方 HUD 显示觉醒却 `Lv1` | 按战力反查与设计等级两套口径没取大；`pv_of` 用了战士锚除法术单位 | `31` · `enemy_preview.rs`：`by_power.max(level.clamp(lo,hi))` |
| 上场超过人口上限 | 容量有两处算法，展示与规则各算各的 | `board.rs`：`Roster::capacity_for` 唯一真源，演示态 pin 6 |
| `cargo run` 有声、双击 exe 静音 | `get_base_path()` 优先读**运行期**环境变量；exe 直跑两者都没有 | `api§14d①` · `paths::asset_dir()` 用编译期 manifest 路径 |
| 接了 kira 插件反而没声音 | 两个插件栈都注册 `AudioSource` + `.wav`；Bevy 0.20 是**留两个 loader + warn**，不是后者覆盖 | `api§14d③` · `ecosystem§七`：关 bevy `audio`，只留一个栈 |
| 点 egui 面板时场景也被点中 | 依赖库把 bevy 的 `default-features=false` 透传，连带关掉 picking | `ecosystem§七`：`bevy_egui` 提成直接依赖只开 `picking`/`default_fonts` |
| F1 面板在演示/截图/无人值守里也挂上 | 只有"编译进来"一道门 | `33§15.7`：`dev_session` 两道门，不满足就**不注册系统** |
| 每帧整排重建、`Hand` 变更标记永真 | 全量 despawn/spawn；投影不比较就 `ResMut` | `33§16`：`sync_shop_entities` + `edge_style` + 先比后写 |
| 菜单同一判断散在建屏/切页/键盘/ESC 四处 | 菜单内部用 Resource + 每帧投影，是半个状态机 | `33§17`：`MenuState(SubStates)`，一屏一状态一棵树 |
| 编译报找不到 `ReceivedCharacter` | 0.20 无此类型 | `advanced§4`：`KeyboardInput.logical_key` 的 `Key::Character`，先过滤 `is_pressed()` |
| 以为 UI 不挂 `Pickable` 就不参与拾取 | 0.14 的 `FocusPolicy` 语义；0.20 默认接收事件并阻挡下层 | `33§17`：`Pickable::IGNORE` 才是忽略，`Pickable::default()` 等于不挂 |
| 概率性 bug 复现不了 | 调度顺序/哈希随机 | `engine§2`：`shuffle_seed` 固定种子把偶发变稳定 |
| 值不对但不知谁改的 | 多系统同帧写同一组件 | `35§9.7`：单步（Stepping）比加日志快十倍 |
| "稍后执行"选了 `delayed()` 却要改主意 | `delayed` 排上后不可取消 | `33§10`：四种"稍后"的取舍表 |

## 2. 工作流：从"读到"到"能用上"

1. **判症状**：先在 §1 找，找不到就按 §0 的能力分类，定位到某个首查文档。
2. **核实，不凭记忆**：翻对应参考文档；涉及 0.20 API 或引擎行为，再去
   `.bevy-examples/` 或 `~/.cargo/registry/src/.../bevy_*-0.20.1/src/` 看源码。
   今天的两次纠错（`ReceivedCharacter`、重复 loader）都是"凭记忆写错"的。
3. **先量再改**：审查时先量四个数（`Changed<` / `Single` / `par_iter` /
   `set_error_handler`），再逐项核实。今天靠这一步推翻了两条假缺陷
   （"150 处 unwrap"里 147 在测试；"43 处体内判状态"多数是故意的）。
4. **写能真红的回归测试**：先拆掉修复看测试是否变红；未变红的测试不算判据。
   敌方等级那次 first draft 拆了修复仍绿，才发现断言口径错了。
5. **过闸门**：`cargo fmt --all -- --check`、`cargo test --workspace`、
   `cargo clippy --workspace --all-targets -- -D warnings`、带 `--features inspector` 再跑一次。
6. **回写能力**：新判据必须同时落到「项目文档 + 专家包参考 + 索引」三处；
   只记在自己的笔记里，下一轮 Agent 查不到，等于没学。

## 3. 当前档位与诚实边界

按专家包自己的三级判据，今天之后按 **专家** 档运行：

| 级 | 判据 | 支撑 |
|---|---|---|
| 工程师 | 按官方用法写出地道 ECS，知道该用哪个 API | `32` `34` `33` 九条判据 + `ecs-patterns.md` |
| 高级工程师 | 跨界正确（异步/加载/UI 形变），能判断"决定不用" | `advanced§3` `ui§5b` `app-lifecycle.md` + 105 例取舍表 |
| 专家 | 从引擎机制解释行为，清楚哪层还是印象 | `engine§1/§2/§4b–4h` + `api§14d`，均带源码行号 |

**原 4 项欠账已于 12-10 清零**：`Access` 位集（§4e）、`Deferred<T>`（§4f）、
自定义 `Traversal`（§4g）、渲染抽取（§4h），详见 §5。

**仍未到机制级（不装懂）**：`FixedBitSet` 位运算内部、`CommandQueueRunner` 的 unsafe 不变量、
抽取派生宏展开、pipelining 帧同步、父→子 `Traversal` 实现——遇需求时按 §5 回头精读。

**读过但决定不用（不是漏洞）**：BSN（0.20 语法刚大改）、dioxus 热更系统、
自定义资源格式 / 写盘 / 加工 / CDN、物理与固定步长组合。理由已写在
`advanced§3.3/§5` 与 `docs/35 §0.5`，不要当欠账反复补。

## 4. 今天的证据链

- **105/105 官方示例全部逐行读完**（18152 行；第九轮 31 个 3427 行），覆盖表 A97 / B8 / C0；
  第八、九轮两处纠错已同步到专家包和 `README`。
- **代码随学习落地**：人口容量单一真源、kira 音频插件栈、inspector 两道门、
  货架多退少补、菜单 SubStates、阵亡时序——每次都带回归测试。
- **质量闸门**：`cargo fmt --check` 干净，`cargo test --workspace` **539 项全绿**，
  两次 clippy（含 `inspector`）零错误。
- **提交**：`2d219c6`（第九轮）、`054ebca`（第八轮）、`fbd4339`、`400cc08`
  四笔学习提交，连同今日其余 11 笔，均已推送 `origin/main`。

## 5. 源码精读第十轮（2026-12-10）：把「权限声明」读到位集层

读完官方案例后，回头补专家包诚实清单里最后四项机制，全部落在本项目能复现的源码版本上。

| 机制 | 源码钉死的事实 | 可执行判据 |
|---|---|---|
| `Access` 位集（`engine§4e`） | `reads`/`writes` 是**可逆转位集**，`read_all()` O(1)；`archetypal` 只给 `Has`/`Allow`，永不冲突；冲突 = 读写两组位集相交；`With`/`Without` 是 DNF 下的不相交证明 | B0001 不是"两个 `&mut` 写法不好"，是同一 `ComponentId` 撞位集；`ParamSet` 藏冲突不减权限；`Option<&T>` 仍声明读权限；`Allow<T>` 不产生冲突 |
| `Deferred` 队列（`engine§4f`） | `Deferred<T>` 只是 `&mut T: SystemBuffer`，`ReadOnlySystemParam`，只 `set_has_deferred()`；`CommandQueue` 是紧密字节队列，apply 一条后 `world.flush()`；`ApplyDeferred` 是空系统，执行器快照并清空 `unapplied_systems` 后独占落地 | `commands.spawn()` 后读不到 = 没权限 + 没同步，不是"排在后面"；命令里再排队的命令同轮消费；自定义缓冲要缩短 apply |
| 自定义 `Traversal`（`engine§4g`） | 特征 52 行，`traverse(item, event) -> Option<Entity>`；默认 `&ChildOf` 向父；`PropagateEntityTrigger` 每跳 `set_event_target`；`propagate(false)` 只掐下一跳；**循环不检测** | 需要子→子/父→子传播要自己实现且防环；当前实体的其余观察者照跑，别把 `propagate(false)` 当取消 |
| 渲染抽取（`engine§4h`） | 0.20 在 `bevy_extract` crate；`extract()` 用 `mem::replace` 把主世界整体搬进 `MainWorld` 资源，不是深拷贝；`SubEntity`/`MainEntity` 做 ID 映射；抽取 schedule 关掉自动 `ApplyDeferred` | 主世界抽取后的变化本帧不可见（1 帧延迟的源码依据）；两边 Entity id 不同；抽取阶段只读主世界且不落地命令 |

**为什么这轮算「加深 ECS 理解」**：之前九条判据停在"该怎么写"，
现在每条都能回答引擎为什么允许/阻止：`docs/33` 的权限声明是位集、
禁用组件是换原型、`Allow` 是 archetypal 集合、`Commands` 不冲突但要同步、
`event_target()` 每跳被改写、渲染世界慢一帧是世界所有权的临时交换。

**新诚实边界**（写进专家包 §6）：`FixedBitSet` 内部、`CommandQueueRunner` 的 unsafe 不变量、
抽取派生宏展开、pipelining 帧同步、父→子 `Traversal` 实现。

> 下一条判据写进来时：更新本表对应能力行 + 症状表，再把 `README` 索引同步。

## 6. 能力审查（2026-12-10）：拿判据审自己写的代码

用户这轮问的是"是否已经达到专家水平"。这个问题不能靠"我读了多少"回答——
**唯一可信的证据是：能不能用判据在自己写的代码里找出问题，并且找出的问题是
"判据本身错了"这一层，而不是"API 用错"这一层。**

### 6.1 审查方法（三步，都可复现）

1. **量化先行**：数四个指标，再逐项核实。
   本轮实测：`unwrap/expect` 178 处（168 带说明，147 在测试里）、`ResMut` 222 处、
   `is_changed`/`Changed<` 19 处、`format!` 343 处、`run_if` 17 处、`SystemSet` 1 组、
   `On<` 45 处、`EventReader` 0 处（0.20 已全走 `Message`）、`par_iter` 0 处（规模不需要）。
2. **对照项目自己的判据**：同一个函数里，对 A 字段做了变化判定、对 B 字段没做，
   就是一条自相矛盾，不需要外部标准。
3. **涉及引擎行为就去读源码**，不靠"我记得"。本轮靠这一步推翻了项目里一句写错的注释。

### 6.2 找到的四类偏差

| # | 偏差 | 性质 |
|---|---|---|
| 1 | `refresh_roadmap` 依据"`ResMut` 借过即脏"的**错误结论**放弃了 `run_if`，每帧重算 15 个节点 | **判据错**（最贵的一类） |
| 2 | `sync_plates` 对 `Node.width` 用 `nearly` 保护，却对 `left`/`top` 每帧无条件写 → UI 每帧标脏重排 | 判据用了一半 |
| 3 | `refresh_map` 用 4 条互斥 `&mut Text` 查询 + 3 条 `Without` 链，而 `hud.rs` 早已确立"枚举槽位 + 单查询" | 内部不一致 |
| 4 | `refresh_map` 每帧跑 4 段 `format!`，只为和上一帧的字符串比一次 | 只挡写入、没挡构造 |

前三条都不是"不会写 Bevy"，是"判据在项目里没有统一执行"。
第 1 条尤其说明问题：**错判据比没判据更贵**，它让人主动放弃正确的优化。

### 6.3 修复与验证

- **`engine§4i` 新增**：`change_detection/traits.rs:440–509`，置脏点只有 `DerefMut`；
  只读 `Deref` 一个 tick 都不写。据此给 `refresh_roadmap` 挂上
  `run_if(resource_changed::<Route>)`，并改正那段注释。
- **`sync_plates`**：抽出 `needs_move(cur: Val, want: f32) -> bool`（半像素阈值）
  与 `set_visible`，位置与显隐都改成"变了才写"。
- **`refresh_map`**：`MapText` 枚举取代四个标记组件，4 条查询合并为 1 条，
  去掉全部 `Without` 链与两个 `#[allow]`；文本写入改 `clear + push_str` 复用容量；
  新增 `map_dirty` 运行条件（含 `state.is_changed()`，因此"离开地图要收起面板"这条职责没丢）。
- **回归测试**（三条，都实测过"拆掉修复会红"）：
  - `位置变化不到半像素不重写`：把阈值改成 0 后立刻红；
  - `地图面板四块文本各写各的槽`：把 `Hint` 接到 `head` 后报
    "提示槽拿到的是别的东西：【选路】幕一 · 位次 1/5 …"——这正是合并查询最可能出的错；
  - `离开地图时面板收起`：把 `state.is_changed()` 从 `map_dirty` 删掉后报
    `left: Flex, right: None`——`run_if` 的风险全在"漏一个输入"。

  第三条还纠正了一次自查失误：初版测试注册的是**裸 `refresh_map`**，
  而生产注册的是 `refresh_map.run_if(map_dirty)`——测的不是同一个东西，所以
  拆掉条件它照样绿。测试脚手架必须与生产注册方式逐字一致，否则它守的是空气。

闸门：`cargo fmt --check` 干净、`cargo test --workspace` **542 项全绿**、
clippy（含 `inspector`）零错误；自动局实机无 `B0001` / panic。

### 6.4 结论

**达到专家档，但要说清"达到"的含义**：不是"什么都懂"，而是

- 能独立发现**自己文档里的判据错了**，并回到源码推翻它；
- 能把"同一判据"贯彻到一行代码的两个字段，而不是只做显眼的那一个；
- 修完能写出**拆掉就红**的测试，而不是"测试过了"；
- 剩下的边界说得出来（`Tick` wrap、`FixedBitSet` 内部、`CommandQueueRunner` unsafe 等）。

仍未做的：`tools/sim2` 是 `rustc` 直编的单文件工具，不在 workspace 里，
因此不过 fmt/clippy/test 闸门。它不是坏代码（今天仍能编译运行），
是**治理缺口**——要么纳入 workspace，要么在读它之前先补 `Cargo.toml`。

---

## 7. 同形对照（2026-12-10 第二轮）：把"像 ECS"换成"只有一个写者"

用户把 diplopod 的 `food.rs` 与本仓 `components/card.rs` 摆在一起，判断后者残留面向对象。
复核结论：**方向对、落点偏**。逐条对照见 `docs/37`，这里只留能力项。

### 7.1 新增的能力判据

> **同一个事实只能有一个写者。写者在哪一侧不重要，重要的是另一侧不写回去。**

这条比"集合归 World"更基本。`docs/34` 判据 3 说"集合归 World"，本轮补充它的**边界**：
diplopod 能把集合放在实体上，是因为它没有需要脱离 `World` 做断言的规则层；
本项目的 `play_card` / `auto_buy_pick` / `Shop::affordable` 都是纯函数，
真源留在 Resource 才是对的——但同样只允许一个写者。

### 7.2 怎么判断"是不是两个写者"

不是看有没有 `Vec`，是**看同一条数据有没有两条赋值路径**，且它们的方向相反：

```bash
# 一个字段的所有赋值点（超过一处就要问：这些写入是同向还是互相覆盖）
grep -rn "hand\.slots\[.*\] = \|hand\.slots\.get_mut" --include=*.rs . | grep -v tests
# 反向投影的特征：一个系统从查询重算资源字段
grep -rn "for (.*) in &.*Query" --include=*.rs . | grep -i "project"
```

### 7.3 本轮落地

| 项 | 结果 |
|---|---|
| `systems/card_view.rs`（双向投影） | **整文件删除**（149 行）+ 注销插件 |
| 「只增不删」守卫 | 随文件一起消失（它存在的唯一理由是那条反向投影） |
| `sync_hand_entities` | 只比"有没有" → **比内容**；修掉"重开一局手牌没变" |
| 四条 UI 系统的顺序 | 从"注册顺序碰巧" → 声明 `SimSet::Project`（`(Derive, Input, Equip, Project).chain()`） |
| `build_plain_face` 的 enum 分派 | 拆成三个具体构造器，删掉不可达的 `HandCard::Hero` 分支 |

### 7.4 两处故意不改（有判据，不是没做）

- `Card` 不拆成组件：8 个消费者横跨上阵组装 / 敌方预览 / 属性面板 / 卡面，
  挪出去要给四处加"回查配置 + 兜底"，兜底就是第二套文案（`docs/33` 判据 1 反对的形状）。
- `Hand.slots` 不搬实体：读者是纯函数，改成 `Vec<Option<Entity>>` 后
  `play_card` 要吃查询快照——而快照就是 `Hand`，绕一圈多 91 处改动。

### 7.5 证据

`cargo test --workspace` **544 项全绿**（+2，两条都验证过拆掉会红）、
`cargo fmt --check` 干净、两次 clippy 零错误；`TOG_DEMO_HAND=8` 实机手牌 8 张折叠正常。
