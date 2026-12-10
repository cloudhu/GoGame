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
| 机制级解释 | 从调度 DAG、`QueryState` 原型匹配、位集冲突、缓冲同步、观察者双 target、抽取交换解释行为；用 `shuffle_seed` 把概率 bug 变稳定 | `engine§1/§2/§4b–4h` | 原 4 项欠账已清零；§5 另列 5 项新边界 |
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
