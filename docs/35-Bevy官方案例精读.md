# 35 · Bevy 官方案例精读：什么叫「地道」的 ECS

> `32` 立目录，`33` 立数据所有权，`34` 借 diplopod 看别人的写法。
> 这一篇是**对着官方源码**做的：`.bevy-examples/` 下 105 个文件、18152 行，
> 但**不是每个都读到了能写成判据的程度**——覆盖情况见 §0，别按"读过"理解。
>
> 结论先放这里：**Bevy 的 ECS 不是一个数据结构，是一台调度器 + 一套权限声明。**
> 「地道」的唯一判据是——你写的东西，调度器能不能看见、能不能并行、能不能只跑该跑的那一帧。

## 0. 覆盖表：105 个文件，读到什么程度

### 0.1 为什么要这张表

之前这里写的是「54 个示例逐行读过」。那句话掩盖了一件事：
**下载并扫过 ≠ 提炼成判据。** 于是出现"问一个补一个"的循环——
`callbacks` 和 `delayed_commands` 都是被点名之后才真正读进去的。

所以这里改成一张可查的表。三档定义：

| 档 | 含义 | 判定 |
|---|---|---|
| **A 已提炼** | 文档或专家包里有专节/具体判据，能直接查到"该怎么写" | 有节位引用 |
| **B 仅提及** | 只在清单、一行表格、一句话里出现，没有可执行判据 | 只有 `§0` 或单行 |
| **C 空白** | 文档与专家包零引用 | 无 |

**这张表衡量的是「Agent 能不能查到」，不是「我眼睛扫过多少行」。**
有些 B 档我读过全文却没写成判据（下面标了），那才是真正的浪费。

源码取自 `bevyengine/bevy` 的 `v0.20.1` tag（`showcase/*` 与 `scene/bsn.rs` 取 `latest`，
因为 0.20.1 的 games 示例已挪进 `showcase/`）。副本在 `.bevy-examples/`，已 gitignore。

节位缩写：`35§2.3` = 本篇 §2.3；`33§9` = `docs/33` §9；`模式N` = 专家包
`references/ecs-patterns.md` 第 N 种；`api§N` = `references/api-0.20.md` 第 N 节。

### 0.2 A 档：已提炼成判据（97 个）

> 97 + 8 + 0 = 105，与 `.bevy-examples/` 的 `.rs` 文件数对得上。**C 档已清零。**
> 旧版这里写 34 是笔误（实际 35），第一轮补 6 个后正好补齐；
> 历轮从 C 档提 4 个（UI 形变）、从 B 档提 4 个（调度/加载）、
> 从 C 档提 2 个（异步回主线程）、从 C 提 8 个（UI 隐藏三态 / 文字 / 滚动条、
> 平滑跟随 / 固定步长、日志层回传、键盘状态 / 事件）、
> 从 C 提 7 个（asset 的加载 / 设置 / 内嵌 / 屏障 / 生成 / 第二资源源 / 自定义 reader）；
> **第九轮把 C 档最后 31 个全部逐行读完并提上来**——是为了"以备不时之需"，
> 不是为了眼前需求：app 11 + asset 8 + input 9 + ecs 2 + ui 1，分别落在 §16–§20。

| 示例 | 行 | 提炼到 | 一句话 |
|---|---:|---|---|
| `ecs/ecs_guide.rs` | 366 | 35§1.1–1.2 | Schedule 是唯一执行入口；**System 参数列表就是权限声明** |
| `ecs/message.rs` | 166 | 35§1.4 §2.6 · 模式6 | `Message`（缓冲多读者）与 `Event`（立即回调）是两套 |
| `ecs/observers.rs` | 236 | 35§2.3 §13.2 · 模式3 | `On<Add<T>>` 不用注册、不会漏；观察者本身是实体；`Add<B>` 的 B 是 Bundle 且 OR 过滤 |
| `ecs/relationships.rs` | 215 | 35§2.2 · 模式2 | `#[relationship]` 自动维护反向索引，别手写 `id + Vec` |
| `ecs/component_hooks.rs` | 149 | 35§2.4 · 模式4 | 钩子只在维护外部索引/强制不变量时用（官方自己说不灵活） |
| `ecs/change_detection.rs` | 106 | 35§2.5 · 模式5 · 33判据5 | `Changed<T>` 免费，别拼字符串指纹 |
| `ecs/state_scoped.rs` | 187 | 35§2.7 · 模式7 | `DespawnOnExit` 比手写 cleanup 可靠 |
| `ecs/hierarchy.rs` | 381 | 35§2.7 | `ChildOf` / `children![]`；`despawn` 即递归 |
| `ecs/nondeterministic_system_order.rs` | 100 | 35§1.3 | 顺序不声明就是概率；B0001 从这来 |
| `ecs/startup_system.rs` | 20 | 35§1.1 | `Startup` 也是 Schedule，能挂 `run_if` |
| `ecs/callbacks.rs` | 85 | 33§9 · 35§10 · 模式12 | `SystemId` 存组件；**每帧全跑是示例的简化，别照抄** |
| `ecs/one_shot_systems.rs` | 111 | 33§9 · 35§10.4 · 模式12 | `Triggered` 标记 + 跑完摘掉，才是地道形态 |
| `ecs/delayed_commands.rs` | 60 | 33§10 · 35§11 · 模式13 | 不可取消；判据是「排上后会不会被改主意」 |
| `ecs/contiguous_query.rs` | 67 | 35§9.1 · 模式9 | 返回 `Option<切片>`，非 dense 时为 `None` |
| `ecs/parallel_query.rs` | 79 | 35§9.2 · 模式9 | 官方自己说 128 个元素的加法并行不会更快 |
| `ecs/system_param.rs` | 47 | 35§9.4 · 模式11 | `SystemParam` 只减参数个数，**不减权限** |
| `ecs/system_stepping.rs` | 208 | 35§9.7 · 模式11 | 「值不对但不知谁改的」→ 单步比加日志快十倍 |
| `ecs/error_handling.rs` | 198 | 35§9.5 · 模式10 · 33判据8 | `-> Result` 默认 `Severity::Panic`，不配 handler 等于 `unwrap` |
| `ecs/fallible_params.rs` | 165 | 35§3 · 33判据8 | `Single` / `Option<Single>` / `Result` 三种严格度 |
| `ecs/immutable_components.rs` | 205 | 35§9.6 · 32§4.6 | `immutable` + `on_insert`/`on_discard` = 完整捕获变更 |
| `ecs/extraction.rs` | 130 | 35§9.9 | 主世界→渲染世界三段式；2D 项目知道结构就够 |
| `ecs/custom_executor.rs` | 56 | 35§9.8 | 自定义执行器要 `unsafe`，本项目不用 |
| `state/states.rs` | 160 | 35§2.7 · api§7 | `init_state` + `OnEnter`/`OnExit` |
| `state/sub_states.rs` | 239 | 35§2.7 | 子状态随父状态存在/消失 |
| `state/computed_states.rs` | 638 | 35§2.7 | 派生状态，不手写同步 |
| `state/custom_transitions.rs` | 326 | 35§2.7 | 转移条件写成 `run_if`，不散在系统里 |
| `usage/cooldown.rs` | 202 | 35§2.1 · 模式1 | 冷却 = 组件存在与否 + `run_if` 让空转归零 |
| `ui/widgets/button.rs` | 150 | 35§2.3 · ui§0 | `Button` + `On<Activate>` + `Pressed`，键盘可达性白送 |
| `ui/widgets/standard_widgets.rs` | 986 | 35§2.3 · 模式8 | 全套标准件；本项目只在设置页那类界面用 |
| `ui/widgets/standard_widgets_observers.rs` | 482 | 35§2.3 · 模式8 | 一个泛型观察者注册五次 = 生命周期矩阵 |
| `scene/bsn.rs` | 62 | 35§5 · api§11 | `bsn!` 0.20 刚大改语法，**存量项目不引入** |
| `showcase/breakout.rs` | 422 | 33判据1/3 | 完整项目的最小骨架；数据与行为分离的正面样本 |
| `showcase/alien_cake_addict.rs` | 410 | 33判据2 · 35§4 | 资源边界取舍：查询表留 Resource，格子做实体 |
| `app/plugin.rs` | 52 | 33判据8 · 35§6.1 | Plugin 是装配单位，不是逻辑单位 |
| `ecs/entity_disabling.rs` | 152 | 33§11 · 35§12 · 模式14 | 禁用组件 = 默认查询过滤器；`Option<&T>` 在多组件查询里不算提及，必须 `Allow<T>` |
| `ecs/observer_propagation.rs` | 122 | 35§13.3 · 模式3 | `Traversal` 可换（默认 `&ChildOf`）；每层都跑全局观察者；`propagate(false)` 只停往上 |
| `ecs/iter_combinations.rs` | 159 | 35§13.1 | 两两配对的 O(n²)；可变版不是 `Iterator`（soundness）；`K > N` 是空集 |
| `ecs/removal_detection.rs` | 56 | 35§13.2③④⑤ · 33判据6 | `Remove` 触发时组件还在；`despawn` 依次发 `Despawn`/`Discard`/`Remove` |
| `picking/sprite_picking.rs` | 162 | 35§14.1 §14.5 · 模式8 | 只在非透明像素命中；泛型观察者工厂 `recolor_on::<E>` |
| `picking/mesh_picking.rs` | 197 | 35§14.4 §14.6 | `MeshPickingPlugin` 非默认；默认全网格可拾取且遮挡，不挂 `Pickable` ≠ 不可拾取 |
| `picking/dragdrop_picking.rs` | 172 | 35§14.2 §14.3 | 七个拖拽事件分两组；`event.dragged` 与 `event.entity` 是两个实体 |
| `ui/ui_transform.rs` | 324 | ui§5b · api§UI | `UiTransform` 形变与布局解耦；**`RemovedComponents` 补变更检测看不到移除** |
| `ui/ui_drag_and_drop.rs` | 100 | ui§5b · 模式8 | `PointerDragDrop`：`event_target()` 落点 + `dropped` 被拖；交换不改真源外的东西 |
| `ui/layout/flex_layout.rs` | 160 | ui§5b | `AlignItems` 交叉轴 / `JustifyContent` 主轴；**文字节点不能直接挂 margin** |
| `ui/layout/grid.rs` | 203 | ui§5b | `RepeatedGridTrack::flex` 等分；不写坐标自动放置；弹窗用 `Visibility::Hidden` 不重建 |
| `ecs/fixed_timestep.rs` | 40 | state§5.2 | `FixedUpdate` 内 `Res<Time>` 是固定步长；`Time<Fixed>::overstep()` 看余量 |
| `ecs/run_conditions.rs` | 107 | state§5.1 | `.and_then` / `.or_else` **短路**；自定义条件可返回闭包复用 |
| `ecs/system_piping.rs` | 77 | state§5.3 | `.pipe()` 传 `In<T>`；`.map()` 就地消费 `Result` 比改全局 handler 局部 |
| `showcase/loading_screen.rs` | 305 | api§14b | 加载完成 = 递归依赖 loaded + pipeline ready + **连续 N 帧**确认 |
| `async_tasks/async_compute.rs` | 161 | 专家包 advanced§1 | `Task<CommandQueue>` + `check_ready`；**后台不碰 World**，不 `block_on` |
| `async_tasks/async_channel_pattern.rs` | 169 | 专家包 advanced§1 | 一发式任务的 channel 路径；与 `Task<CommandQueue>` 的取舍表 |
| `ui/layout/display_and_visibility.rs` | 413 | 专家包 ui§5c | `Display::None` 不占空间、`Visibility::Hidden` 占；继承沿 `ChildOf` |
| `ui/text/text.rs` | 202 | 专家包 ui§5c | `TextSpan` 子实体分段；`FontSize::Vh`；`**span = format!` 原地改 |
| `ui/scroll_and_overflow/scrollbars.rs` | 193 | 专家包 ui§5c | `Overflow::scroll` 在容器、滚动条是兄弟按 id 指向；`Or<(Changed,Changed)>` 过滤 |
| `movement/smooth_follow.rs` | 132 | 专家包 state§5.2b | `smooth_nudge` + `.chain()`：`Single` 与 `Without` 分离读写 |
| `movement/physics_in_fixed_timestep.rs` | 417 | 专家包 state§5.2b | `RunFixedMainLoopSystems` 前后两段；逻辑位置与 `Transform` 分离 + 插值 |
| `app/log_layers_ecs.rs` | 176 | 专家包 advanced§1 | 官方自己的 mpsc 回传：`try_iter()` 非阻塞、`NonSend<Receiver>` |
| `input/keyboard_input.rs` | 43 | 专家包 api§14c | `KeyCode` 按物理位置、`Key` 按字符；`pressed/just_pressed/just_released` |
| `input/keyboard_input_events.rs` | 17 | 专家包 api§14c | `MessageReader<KeyboardInput>` 逐事件；与 `ButtonInput` 状态的取舍 |
| `asset/asset_loading.rs` | 100 | 35§15.5 · api§14d | 同路径 `load()` 两次不会二次加载；`load_folder()` 的 handle 必须持有 |
| `asset/asset_settings.rs` | 78 | 35§15.2 · api§14d① | `AssetPlugin.file_path` 的官方写法即项目 `paths.rs`；`.meta` 写全量、`with_settings` 只写差异且首次加载后忽略 |
| `asset/embedded_asset.rs` | 58 | 35§15.2 · api§14d① | `embedded_asset!` + `embedded://`：免磁盘的另一条路，适合加载屏与小资源 |
| `asset/multi_asset_sync.rs` | 280 | 35§15.6 · 专家包 advanced§3.1 | `with_guard` + `AssetBarrier`；`wait_async` 必须先 listen 再 check count |
| `asset/generated_assets.rs` | 71 | 35§15.5 · api§14d④ | `Assets::add` / `add_async` / `reserve_handle` + `insert` 三种运行时生成 |
| `asset/extra_source.rs` | 46 | 35§15.3 · api§14d② | `register_asset_source` 必须在 `DefaultPlugins` 之前，source 表一次性固化 |
| `asset/custom_asset_reader.rs` | 65 | 35§15.3 · api§14d② | 自定义 reader 同顺序注册；`AssetReader` 只管字节、不管格式 |
| `app/empty.rs` `empty_defaults.rs` | 7+7 | 35§16.1 · 专家包 app§0 | `App::new().run()` 连 `Time` 都没有；正常入口要 `DefaultPlugins` |
| `app/without_winit.rs` | 14 | 35§16.1 · app§0 | `DefaultPlugins.build().disable::<WinitPlugin>()`：无事件循环，setup 跑一次 |
| `app/drag_and_drop.rs` | 16 | 35§16.5 · app§5 | 文件拖进窗口 = `MessageReader<FileDragAndDrop>` |
| `app/return_after_run.rs` | 27 | 35§16.1 · app§1 | `App::run()` 在 iOS/Web 不返回；窗口终止后不能重建 |
| `app/custom_loop.rs` | 49 | 35§16.1 · app§1 | `set_runner` 必须补 `app.finish()` + `app.cleanup()`，再手动 `app.update()` |
| `app/plugin_group.rs` | 59 | 35§16.3 · app§3 | `PluginGroupBuilder::start::<Self>()`；装配侧 `.build().disable::<P>()` 而不是在 `build()` 里写 `if` |
| `app/logs.rs` | 81 | 35§16.4 · app§4 | `info_once!` / `once!`：每帧系统里按**调用点**只打一次，别自己塞 `Local<bool>` |
| `app/settings.rs` | 138 | 35§16.2 · app§2 | `ExitCondition::DontExit` 拦截关闭 → `SaveSettingsSync::IfChanged` + `AppExit`；高频改动用 `SaveSettingsDeferred` 防抖 |
| `app/headless.rs` | 62 | 35§16.1 · app§0 | `ScheduleRunnerPlugin::run_once/run_loop`；一个进程两个 App 时第二个要 `.disable::<LogPlugin>()` |
| `app/headless_renderer.rs` | 528 | 35§16.5 · app§5 | 渲染世界→主世界 channel **固有 1 帧延迟**；单帧截图用 `Screenshot`，别抄这 528 行 |
| `asset/alter_sprite.rs` | 139 | 35§17.1 · 模式§3.3 | 改 handle 只影响一个实体；改 `Assets<T>` 影响所有引用者；CPU 改图要 `RenderAssetUsages::all()` |
| `asset/repeated_texture.rs` | 97 | 35§17.2 · §3.3 | sampler 的 `ImageAddressMode::Repeat`；`uv_transform: Affine2` 不只是比例 |
| `asset/hot_asset_reloading.rs` | 37 | 35§17.5 · §3.3 | 只加插件不够，桌面要 `file_watcher` feature |
| `asset/web_asset.rs` | 22 | 35§17.6 · §3.3 | `WebAssetPlugin` + `https` feature；`load("https://..")` 直接吃 URL |
| `asset/asset_decompression.rs` | 133 | 35§17.4 · §3.3 | loader 内 `load_untyped_value_from_reader` 递归；`ErasedLoadedAsset::take::<A>()` |
| `asset/asset_saving.rs` | 299 | 35§17.3 · §3.3 | `save_using_saver` 放 `IoTaskPool` 并 `detach()`，别主线程写盘 |
| `asset/custom_asset.rs` | 159 | 35§17.4 · api§14d③ | 同扩展名 + **不同 Handle 类型**可共存（靠类型消歧）；同类型才需 `.meta` |
| `asset/processing/asset_processing.rs` | 267 | 35§17.7 · §3.3 | `AssetMode::Processed` + `LoadTransformAndSave`；加工可改变资源类型 |
| `input/char_input_events.rs` | 26 | 35§18 · 模式§4 | 字符 = `KeyboardInput.logical_key` 的 `Key::Character`，**没有 `ReceivedCharacter`**；先过滤 `is_pressed()` |
| `input/keyboard_modifiers.rs` | 20 | 35§18 · §4 | `any_pressed([ShiftLeft, ShiftRight])` 左右都要列 |
| `input/gamepad_input.rs` | 30 | 35§18 · §4 | `Query<(Entity, &Gamepad)>`：手柄是实体上的组件，`get()` 读连续轴 |
| `input/gamepad_input_events.rs` | 60 | 35§18 · §4 | 四类事件按"阈值 vs 连续值"分；帧内顺序才用聚合 `GamepadEvent` |
| `input/mouse_input.rs` | 43 | 35§18 · §4 | `AccumulatedMouseMotion/Scroll` 是帧累计，不同于逐事件 |
| `input/mouse_input_events.rs` | 58 | 35§18 · §4 | 逐条事件读者；`PinchGesture` 等三种只在 macOS 触发 |
| `input/mouse_grab.rs` | 31 | 35§18 · §4 | `Single<&mut CursorOptions>`：`grab_mode = Locked` + `visible = false` |
| `input/touch_input.rs` | 38 | 35§18 · §4 | `Res<Touches>` 的 `iter_just_pressed/released/canceled` + `id()` 追踪多指 |
| `input/touch_input_events.rs` | 16 | 35§18 · §4 | 逐事件 `MessageReader<TouchInput>` |
| `ecs/dynamic.rs` | 377 | 35§19 · 引擎§4d | 组件/事件本质是 `ComponentId`；`QueryBuilder` + `EventKey` + `trigger_dynamic` 全可运行期注册 |
| `ecs/hotpatching_systems.rs` | 94 | 35§19 · 引擎§4d | 依赖 dioxus CLI + `hotpatching` feature，不是 Bevy 自带；普通函数包 `hotpatch::call` |
| `ui/navigation/directional_navigation.rs` | 493 | 35§20 · ui§5d | `InputFocus` + `AutoDirectionalNavigation` + `AutoDirectionalNavigator`，采集与推进在 `PreUpdate` 且 `chain()` |

### 0.3 B 档：只在清单里出现（8 个）

> 本轮把 4 个提到 A 档：`fixed_timestep` / `run_conditions` / `system_piping` →
> 专家包 `state-and-scheduling.md` §5.1–5.3；`loading_screen` → `api-0.20.md` §14b。

剩下 8 个是**读过后决定不提炼**的（不是没读），理由写在这里，免得下轮又"补一次"：

| 示例 | 行 | 决定不用的理由 |
|---|---:|---|
| `ecs/custom_query_param.rs` | 227 | `#[derive(QueryData)]` 具名查询；收益是少写 `q.0`，本项目的查询元组都在 3 元以内，加个 struct 反而多一层 |
| `ecs/custom_schedule.rs` | 84 | 自建 `Schedule` + `MainScheduleOrder::insert_after`；本项目没有"要和 Main 并列的独立调度"需求 |
| `ecs/generic_system.rs` | 89 | 泛型系统 + `IntoSystem` 约束；没有"同一逻辑跑在多种组件上"的需求，枚举 + 标记组件够 |
| `ecs/system_closure.rs` | 47 | 闭包系统只省一个 fn 定义；一律用具名系统，方便 `configure_sets` 与测试直接调用 |
| `app/thread_pool_resources.rs` | 12 | `TaskPoolOptions::with_num_threads(4)` 一行；除非压测证明线程争用，否则不动默认值 |
| `showcase/game_menu.rs` | 785 | **已成文**于 `docs/33 §17`（一屏 = 一个状态；`DespawnOnExit`；UI 节点默认可拾取的源码证据） |
| `usage/character_creation.rs` | 876 | UI 状态机大样本，核心结论（一屏一状态 + 投影回写）已由 `game_menu` 与 `docs/33 §17` 覆盖；再读是重复 |
| `usage/context_menu.rs` | 182 | 右键菜单 = picking + `#[derive(Event)]` 定向触发；两者本项目已分别有判据（35§14 / 33§9），无新增 |

### 0.4 C 档：零引用（0 个，已清零）

**第九轮已把最后 31 个逐行读完并全部提到 A 档。** 此前这一档的记录是：
`app/` 11、`asset/` 8、`ecs/` 2、`input/` 9、`ui/navigation` 1，
曾标注"只读文档注释 + 关键调用行，没有逐行读实现"。
这个免责声明现在**作废**：本轮 3427 行全部逐行精读，判据落在 §16–§20 与专家包
`app-lifecycle.md` / `advanced-patterns.md §3.3 §4` / `engine-internals.md §4d` /
`ui-and-picking.md §5d`。

**"读过"和"会用"仍是两件事**：这 31 个里大部分是"以备不时之需"查得到的映射表，
不是项目正在用的模式。判断标准没变——能不能在专家包里查到可执行判据。
读完却判断"本项目不用"的理由，见 `advanced-patterns.md §5` 的取舍表。

### 0.5 缺口优先级：按"本项目会不会用到"排

| 优先 | 目录 | 为什么 | 建议 |
|---|---|---|---|
| **1** | `ui/` 里的 `ui_transform` `ui_drag_and_drop` `layout/flex_layout` `layout/grid` | 卡面版式与拖拽命中区；`ui_transform` 是 0.20 新的 UI 变换 | **已读并提炼到 ui§5b**；顺带修正了旧笔记里 `On<DragStart>` 的错误事件名 |
| **2** | B 档剩下的"读过没写" | 8 个已提到 A（`state§5.1–5.3` / `api§14b`），另 4 个写了"决定不用"的理由；`game_menu` 早在 `docs/33 §17` | **已清** |
| 3 | `asset/` 15 | 「exe 直跑静音 + 双 loader」触发第七轮 7 个；第九轮补完余 8 个 | **全部已读**，判据在 §15 与 §17；`custom_asset` 还修正了 §14d③ 的冲突边界 |
| 4 | `input/` 11 | 项目走 picking + 少量 `ButtonInput` | **全部已读**，映射表在 §18；顺带修正了 `ReceivedCharacter` 的错误 |
| 7 | `app/` 12 | `log_layers_ecs` 已 A；第九轮补完余 11 个 | **全部已读**，判据在 §16 与专家包 `app-lifecycle.md` |
| 8 | `ecs/dynamic` `hotpatching_systems` | 动态组件与热重载，实验性 | **第九轮已读**，判据在 §19；结论是"知道机制但不用" |

**缺口表到此清零**：没有"待读"项了。剩下的不是没读，而是读完判定"本项目不用"——
理由逐条写在专家包 `advanced-patterns.md §5`，将来需求变了直接按 §0.6 重算覆盖度。

### 0.6 怎么重算这张表

引用度是脚本算的，不是估的。换一台机器或改完文档后可以重跑：

```python
# 1) 用 _tree.json 把本地文件名还原成仓库路径（ui_widgets_button.rs → ui/widgets/button.rs）
# 2) 在 docs/32–35 与专家包 references/ 里统计该路径、去扩展名路径、末段名 的出现次数
# 3) 次数 ≥3 且有节位 → A；1–2 → B；0 → C
```

判定必须人工复核一次：`headless`、`settings`、`button` 这类词会和项目自己的模块名撞车，
纯靠计数会把 `app/settings.rs` 误判成"已提炼"（实际匹配的是 `ui/settings.rs`）。
**脚本给候选，人给结论。**

## 1. 运行时骨架：一帧里到底发生什么

### 1.1 Schedule 是唯一的执行入口

`ecs_guide.rs` 把这件事说得最直白：

```rust
App::new()
    .add_systems(Startup, startup_system)        // 只跑一次
    .add_systems(Update, print_message_system)   // 每帧
    .add_systems(Last, print_at_end_round)       // 帧末
    .configure_sets(Update, (Before, Round, After).chain());
```

`Main` 里的顺序是固定的：`First → PreUpdate → Update → PostUpdate → Last`，
状态切换插在 `PreUpdate` 与 `Update` 之间（`StateTransition`），`OnEnter`/`OnExit` 在那里跑。
这不是"约定"，是 `MainScheduleOrder` 里写死的资源。

**对本项目的意义**：`CardViewPlugin` 把投影放在 `PostUpdate`，这是对的——
`Update` 里所有人写完，`PostUpdate` 才把实体投影回 `Hand.slots`，消费者下一帧读到的是完整结果。
如果放进 `Update`，投影和写点谁先谁后就成了掷骰子。

### 1.2 System 的参数列表 = 权限声明

这是 Bevy 与"随便一个 ECS 库"最大的区别。`ecs_guide.rs` 的注释原文：

> Systems can also read and modify resources. `Res<GameRules>` is read-only. `ResMut<GameState>` can modify the resource.

调度器读你的签名，决定两件事：

| 签名 | 调度器读到的信息 |
|---|---|
| `Res<T>` | 只读，可与其它只读系统并行 |
| `ResMut<T>` | 独占写，与任何碰 `T` 的系统互斥 |
| `Query<&T>` | 只读该组件 |
| `Query<&mut T>` | 写该组件，与其它写 `T` 的系统互斥 |
| `Commands` | 延迟写，不参与冲突判定（所以能并行） |
| `&mut World` | 独占整个 World，**其它系统全部停摆** |

`ecs_guide.rs` 里那个 `exclusive_player_system(world: &mut World)` 旁边有一句警告：

> WARNING: These will block all parallel execution of other systems until they finish.

**判据**：一个函数只要参数是 `&mut World`，它就退出了 ECS 的并行体系。
本项目目前没有独占系统，这是好事，要保持。

### 1.3 顺序必须显式声明，否则是概率

`ecs_nondeterministic_system_order.rs` 的标题就是结论：

> By default, Bevy systems run in parallel with each other.
> Unless the order is explicitly specified, their relative order is nondeterministic.

三种显式手段，按粒度从细到粗：

```rust
// 1. 两个系统之间
(game_over_system.after(score_check_system))

// 2. 一串系统
(new_round_system, new_player_system).chain()

// 3. 系统集（推荐：跨插件、可复用）
#[derive(SystemSet, Debug, Hash, PartialEq, Eq, Clone)]
enum MySystems { BeforeRound, Round, AfterRound }
app.configure_sets(Update, (BeforeRound, Round, AfterRound).chain());
```

本项目已经有 `SimSet::{Derive, Input, Equip}` 并在 `FlowPlugin` 里 `configure_sets(...).chain()`，
这是官方推荐的形态：**顺序只在装配处声明一次，各插件只负责入集**。
`docs/33 §4` 记的那次"点第 4 格偶尔没反应"，根因就是顺序没声明。

### 1.4 四种"稍后"：别用错

这是最容易混的一层，官方用四个不同示例分别讲：

| 机制 | 何时生效 | 典型用途 | 官方示例 |
|---|---|---|---|
| `Commands` | 本系统之后、下一个同步点 | 增删实体、插组件 | 几乎所有 |
| `commands.delayed().secs(t)` | 指定秒数之后 | 波次、动画节奏 | `delayed_commands` |
| `commands.trigger(E)` → `On<E>` | **同一帧，立即**（观察者可嵌套触发） | 反应式回调、连锁 | `observers` |
| `MessageWriter<T>` → `MessageReader<T>` | 写入后，读者下次读取时 | 广播给多个消费者 | `message` |

`delayed_commands.rs` 的用法很干脆：

```rust
let mut delayed = commands.delayed();
delayed.secs(delay).entity(entity).insert(Sprite::from_color(WHITE, SIZE));
```

**本项目对照**：`Toast` 的 72 处 `show/warn/awake` 属于第一类被滥用成方法调用——
它既不是"稍后"，也不是"广播"，只是"改一个 Resource 里的字符串"。
正确的形态是 `ToastMsg` 消息 + 一个消费系统，或带 `Lifetime` 的实体（`docs/33 §7` 已列）。

## 2. 七种数据流模式（第一轮提炼；后续补充见 §9–§11，专家包已合为十三种）

下面每一条都是「官方怎么写 → 为什么 → 本项目怎么用」。**这是本篇的主体。**

### 2.1 组件即状态：状态迁移 = 增删组件

`usage/cooldown.rs` 是全场最漂亮的一个例子。冷却不是 `if timer > 0 { return }`，而是：

```rust
#[derive(Component)]
#[component(storage = "SparseSet")]
struct ActiveCooldown;          // 存在 = 冷却中，不存在 = 可用

// 开始冷却
commands.entity(entity).insert(ActiveCooldown);
// 结束冷却
commands.entity(entity).remove::<ActiveCooldown>();

// 只处理冷却中的
fn animate_cooldowns(... buttons: Query<..., With<ActiveCooldown>>) { ... }
```

再配一个运行条件，整个系统在没人冷却时**根本不跑**：

```rust
.add_systems(Update, animate_cooldowns.run_if(any_with_component::<ActiveCooldown>))
```

三个收益，缺一不可：
1. 查询自带过滤，不用在循环里 `if`；
2. `run_if` 让空转成本归零；
3. `SparseSet` 存储让增删是 O(1)，且不扰动其它组件的表。

**这是"状态用组件表达"的范本**。本项目可用的地方：
- 卡牌位置：`InShop` / `InHand` 已经是这个形态（`docs/33 §3` 的目标图），继续保持；
- `GearDrag`：拖拽中应该是实体上的 `Dragging` 组件，而不是 `Resource` 里的 `Option<Entity>`；
- 阵亡：`Dead` 组件 + `run_if`，比 `if god.hp <= 0` 更省。

### 2.2 关系即索引：别再手写 `Vec<Entity>`

`ecs/relationships.rs` 定义了一对组件：

```rust
#[derive(Component, Debug)]
#[relationship(relationship_target = TargetedBy)]
struct Targeting(Entity);              // 真源：我打谁

#[derive(Component, Debug)]
#[relationship_target(relationship = Targeting)]
struct TargetedBy(Vec<Entity>);        // 反向索引：谁打我，由钩子自动维护
```

关键约束，注释里写得很清楚：

> Relationship components are immutable! We can't query for the `Targeting` component mutably and modify it directly,
> but we can insert a new `Targeting` component to replace the old one.

**改关系 = 重新 `insert`**，因为只有插入才会触发维护反向索引的钩子。直接 `&mut Targeting` 改字段会让两边不一致。

还有一组遍历 API，`check_for_cycles` 里用了 `query.iter_ancestors(entity)`。

**本项目对照**：`GodRoot { id }` + `Roster.gods: Vec<GodEntry>` 是**手写的反向索引**——
`id` 是指向 Resource 数组的下标，191 处代码靠它互查。这正是 `TargetedBy` 手写版：
一个字段存"我是谁"，另一个 Vec 存"有谁"。官方已经把这件事做成组件，不需要自己维护。
这是 `docs/32 §9` 第 1 项欠账的技术依据。

短期不必动（191 处），但**新增的实体间引用一律用关系组件**，不要再加 `id: usize` 字段。

### 2.3 观察者即回调：`On<E>` 是"事件驱动"的正解

`observers.rs` 展示了三层：

```rust
// ① 普通事件：谁监听谁跑
#[derive(Event)]
struct ExplodeMines { pos: Vec2, radius: f32 }

// ② 实体事件：带上目标实体，能定向
#[derive(EntityEvent)]
struct Explode { entity: Entity }

// ③ 生命周期事件：组件被加/删时自动触发
fn on_add_mine(add: On<Add<Mine>>, ...) { ... }
fn on_remove_mine(remove: On<Remove<Mine>>, ...) { ... }
```

三个容易踩的点，官方都示范了：

```rust
// 观察者也能带运行条件
.add_observer((|e: On<ExplodeMines>, ...| { ... }).run_if(|en: Res<Enabled>| en.0))

// 观察者可以复用（不必每个实体建一个）
let mut observer = Observer::new(explode_mine);
for _ in 0..1000 { observer.watch_entity(commands.spawn(...).id()); }
commands.spawn(observer);

// 触发是立即的，且能链式
commands.trigger(Explode { entity });
```

`ui_widgets/standard_widgets_observers.rs` 把这套用在 UI 上，最值得抄的是这个泛型观察者：

```rust
fn button_on_interaction<E: EventPattern<Event: EntityEvent>>(
    event: On<E>,
    mut buttons: Query<(&Hovered, Has<InteractionDisabled>, Has<Pressed>, &mut BackgroundColor), With<DemoButton>>,
) {
    if let Ok((hovered, disabled, pressed, mut color)) = buttons.get_mut(event.event_target()) { ... }
}
// 注册：同一个函数挂到 Add<Pressed> / Remove<Pressed> / Insert<Hovered> / ...
.add_observer(button_on_interaction::<Add<Pressed>>)
.add_observer(button_on_interaction::<Remove<Pressed>>)
.add_observer(button_on_interaction::<Insert<Hovered>>)
```

**一个函数，按"发生了什么"分派，而不是"每帧算一遍状态"。** 这是 UI 不重建的关键。

**本项目对照**：`ui/cards.rs` 已经有 `on_hero/gear/effect/trick_face_added` 四个 `On<Add<T>>`（第三批改的），
方向对了。还差的是**交互态**：`CardBorder` 的选中/悬停/可购买三态目前靠 `refresh_card_ui` 每帧刷，
应该改成 `On<Add<Selected>>` / `On<Remove<Selected>>` 这类事件驱动。

### 2.4 钩子即不变量：只在"必须维护索引"时用

`component_hooks.rs` 开头就给了警告，这句要背下来：

> Whenever possible, prefer using Bevy's change detection or Events for reacting to component changes.
> Events generally offer better performance and more flexible integration into Bevy's systems.
> Hooks are useful to enforce correctness but have limitations (only one hook per component, less ergonomic than events).

四个钩子的分工：

| 钩子 | 时机 | 用途 |
|---|---|---|
| `on_add` | 组件**新加**到实体（原来没有） | 建索引 |
| `on_insert` | 每次插入（含覆盖），在 `on_add` 之后 | 刷新派生值 |
| `on_discard` | 覆盖旧值**之前**、删除之前 | 清索引 |
| `on_remove` | 删除时（此时数据还在） | 清索引、级联清理 |

官方给的适用场景只有两条：**维护外部索引**、**强制结构规则**。其余一律用观察者或变更检测。

**本项目对照**：`CardViewPlugin` 的投影系统做的是"每帧从实体重算 `Hand.slots`"，
这是"轮询"。若改成在 `Add<InHand>` / `Remove<InHand>` 上维护，就是钩子的合法用途——
但更简单的做法是**删掉投影**（`docs/32 §9` 第 2 项），让消费者直接查实体。

### 2.5 变更检测即 diff：`Changed<T>` 是免费的

`change_detection.rs` 讲透了三件事：

```rust
// ① 可变解引用就算"改过"，哪怕值没变
component.set_if_neq(new_component);   // 想避免误报，用这个（要求 PartialEq）

// ② 过滤：只拿变过的
Query<Ref<MyComponent>, Changed<MyComponent>>

// ③ 想知道"谁改的"（调试用，需 track_location feature）
component.changed_by()   // 返回文件与行号
```

`Changed<T>` 的语义是"**自该系统上次运行以来**变过"，不是"这一帧变过"。所以它天然适合
"变化驱动"的系统，且不需要存指纹。

**本项目对照**：`docs/33 §1 判据 5` 已经写过这一点，代码里却只有 **1 处** `Changed<`。
最该用的地方：
- `sync_hand_layout`：`Query<(&SlotIndex, &mut Node), (With<InHand>, Changed<SlotIndex>)>`（`docs/33` 的示例已经这么写，但没落地）；
- `HudPlugin` 的血条/金币：`Res<X>` 配 `.run_if(resource_changed::<X>)`；
- `unit_plate`：血量没变就不该每帧重写 `Text`。

### 2.6 消息即广播：`Message` 与 `Event` 是两套东西

0.17 起 Bevy 把原来的 `Event` 拆成了两个（`message.rs` 全文都在讲这个）：

| | `Message` | `Event` |
|---|---|---|
| 派生 | `#[derive(Message)]` | `#[derive(Event)]` / `#[derive(EntityEvent)]` |
| 注册 | `app.add_message::<T>()` | 不用注册 |
| 读 | `MessageReader<T>`（按读者记游标） | `On<T>` 观察者 |
| 写 | `MessageWriter<T>` / `MessageMutator<T>` | `commands.trigger(T)` |
| 语义 | **缓冲**，多读者各读各的，可晚一帧 | **立即**，触发即回调，可嵌套 |

`message.rs` 里两个细节值得记：

```rust
// 同一系统里既读又写同一类型 → 用 Mutator，Reader+Writer 会冲突
fn apply_extra_damage(mut dmg: MessageMutator<DealDamage>) { ... }

// 写者与读者的顺序必须显式 chain，否则读者可能晚一帧
(deal_damage, apply_armor, apply_damage_to_health).chain()
```

**本项目对照**：`PlayRequest` / `SpecialPlay` / `EquipRequest` / `MoveRequest` / `SellRequest`
都是 `Message`，选型正确——它们是"UI 发请求，系统消费"，多消费者、可延迟。
但要注意：**写者与消费者之间是否 `chain` 或同集？**
`SimSet::Input` 把输入类系统放在一起，如果写者和消费者都在 `Input` 里且无顺序声明，
就会重现 `message.rs` 注释里说的"晚一帧"。

### 2.7 状态即作用域：`DespawnOnExit` 比手写 cleanup 可靠

`state_scoped.rs` 的核心是三个组件：

```rust
commands.spawn((
    DespawnOnExit(GameState::A),    // 离开 A 时自动 despawn
    DespawnOnEnter(GameState::B),   // 进入 B 时自动 despawn
    DespawnWhen::new(|t| matches!(t.exited, Some(GameState::C(_)))),
    ...
));
```

注释里一句很重要：

> If the entity was already despawned then no error will be logged.
> This means that you don't have to worry about duplicate `DespawnOnExit` and `DespawnOnEnter` components deep in your hierarchy.

**本项目对照**：`cleanup_battle` 是手写 `OnExit` 清理，能用；但新代码应该优先挂 `DespawnOnExit`，
理由不是"少写代码"，是**层级里的每个实体都能自己声明生命周期**，不依赖某个 cleanup 系统记得遍历到它。

状态本身还有三种进阶形态（`sub_states` / `computed_states` / `custom_transitions`）：

```rust
// 子状态：只在外层状态存在时才存在
app.add_sub_state::<TurnPhase>();       // 本项目已用

// 计算状态：由别的状态/资源推导，不手动 set
#[derive(Clone, PartialEq, Eq, Hash)]
struct IsPaused(bool);
impl ComputedStates for IsPaused { ... }

// 自定义转换：加 OnReenter / OnReexit 这类钩子
app.add_system(OnTransition { exited: S, entered: S2 }, ...);
```

## 3. 参数形态：`Single` / `Populated` / `Has` / `ParamSet`

`fallible_params.rs` 把"查询失败怎么办"讲清楚了：

| 参数 | 语义 | 不满足时 |
|---|---|---|
| `Single<D, F>` | 必须**恰好一个** | 系统静默跳过 |
| `Option<Single<D, F>>` | 零或一个 | 多于一个时跳过 |
| `Populated<D, F>` | 至少一个 | 跳过 |
| `Query<D, F>` + `.single()` | 恰好一个 | 返回 `Err`，自己处理 |
| `Has<T>` | 有没有 | 返回 `bool`，不阻断 |

```rust
fn move_paddle(
    mut paddle: Single<&mut Transform, With<Paddle>>,   // 没有球拍就不跑，不用 unwrap
    ...
)
```

`ParamSet` 解决"同一系统里要两次冲突查询"：

```rust
mut transforms: ParamSet<(Query<&mut Transform, With<Camera3d>>, Query<&Transform>)>,
// 用的时候：transforms.p0() / transforms.p1()，同一时刻只能借一个
```

**本项目对照**：全仓只有 **1 处** `Single<`，其余全是 `Query<...>` + `.single().unwrap()` 或 `if let Ok`。
`unwrap` 在"实体一定存在"时不危险，但它把"一定存在"变成了运行期假设；
`Single` 把这条假设写进签名，调度器替你把关。摄像头、棋盘根、HUD 根这类**唯一实体**都该用 `Single`。

## 4. 资源边界：什么时候它真的该是 Resource

`alien_cake_addict.rs` 是最有说服力的反面教材兼正面教材：

```rust
#[derive(Resource, Default)]
struct Game {
    board: Vec<Vec<Cell>>,      // 地形高度表：纯查询表，没有身份 → 留 Resource
    player: Player,             // 玩家位置：单例 → 留 Resource
    bonus: Bonus,               // 蛋糕位置：单例 → 留 Resource
    score: i32,
}

// 但棋盘格子本身是实体：
commands.spawn((Transform::from_xyz(i as f32, height - 0.2, j as f32), WorldAssetRoot(cell_scene)));
```

同一个 `Game` 里，`board` 留、格子走实体。**区别不在"是不是集合"，在"元素有没有身份"**：

- 格子会被相机聚焦、被销毁、被单独操作 → 实体；
- 高度表只被 `board[j][i].height` 读 → Resource 里一个 `f32` 就够。

而且它连 `player.entity: Option<Entity>` 都保留了——**Resource 里存 `Entity` 句柄是合法的**，
因为句柄不是数据副本，是身份引用。真正反模式的是 `Vec<Option<Card>>`：那是把**数据副本**塞进数组，
于是身份丢了，只能靠下标反查。

**判据（可以直接背）**：

> Resource 里可以放 `Entity`（句柄），不可以放"实体的副本"（值）。
> 放了副本，就得维护两份真源。

## 5. 0.20 API 速查（踩过的坑）

| 想做的事 | 0.20 的写法 | 别再写 |
|---|---|---|
| 发广播 | `#[derive(Message)]` + `add_message::<T>()` + `MessageWriter` | `EventWriter` / `add_event` |
| 触发回调 | `#[derive(Event)]` + `commands.trigger(T)` + `On<T>` | `EventReader` 轮询 |
| 带目标实体 | `#[derive(EntityEvent)]` + `event.event_target()` | 自己在事件里塞 `Entity` |
| 组件被加/删 | `On<Add<T>>` / `On<Remove<T>>` / `On<Insert<T>>` / `On<Discard<T>>` | 手写 `Added<T>` 轮询（能用但慢） |
| 必需组件 | `#[require(Sprite, Transform)]` | 每个 spawn 点手写全套 |
| 自定义关系 | `#[relationship]` / `#[relationship_target]` | 手写 `Vec<Entity>` 反向索引 |
| 延迟命令 | `commands.delayed().secs(t)` | 自己起 Timer Resource |
| 禁用实体 | `insert(Disabled)`（默认查询会跳过） | `Visibility::Hidden`（那只是不画） |
| 单实体 | `Single<D, F>` | `Query` + `unwrap` |
| 文本字号 | `FontSize::Px(33.0)` | `33.0`（旧 API） |
| 节点尺寸 | `px(12)` / `percent(100)` | `Val::Px(12.0)` |
| 子实体 | `children![...]` 宏 / `ChildOf(parent)` | `push_children`（已移除） |
| 阴影 | `shadow_maps_enabled` | `shadows_enabled` |

**BSN（`bsn!` 宏）**：0.20 已有，`usage/cooldown.rs` 与 `scene/bsn.rs` 在用。
它把 UI 写成声明式文本，确实清爽，但：
1. 0.20 刚做完语法大改（`@` 前缀、`--` 分隔），**下一个版本还会动**；
2. 本项目 UI 是**数据驱动**的（卡面文字随配置变），BSN 擅长的是静态结构；
3. 引入它意味着全仓 UI 两种写法并存。

**结论：暂不引入。** 等 0.22 之后语法稳定、且我们有大量静态面板要写时再评估。
这一条要写进决策记录，避免下次有人看到示例就想换。

## 6. 本项目的对照表

### 6.1 已经地道的（不用再改）

| 位置 | 为什么对 |
|---|---|
| `main.rs` 的 20 个 `Plugin` | 官方 `plugin.rs` 的形态：一个插件 = 一组组件+资源+系统，边界清楚 |
| `AppState` + `TurnPhase`（`SubStates`） | `state_states.rs` + `sub_states.rs` 的标准用法 |
| `SimSet::{Derive, Input, Equip}` + `configure_sets` | `ecs_guide.rs` 的 `MySystems` 同款，且注释解释了"为什么必须成集" |
| `PlayRequest` 等 5 个 `Message` | 0.20 的 `Message`/`Event` 二分，选对了 |
| `On<PointerClick>` 处理棋盘点击 | `delayed_commands.rs` / `entity_disabling.rs` 同款，picking 事件走观察者 |
| `ChildOf` 建神像部件 | 官方 `hierarchy.rs` 的标准关系组件 |
| `PostUpdate` 做投影 | `Main` 调度顺序的正确利用 |
| 没有 `&mut World` 独占系统 | 并行度没被自己掐死 |

### 6.2 还差一口气的（按收益排序）

| # | 现状 | 官方对应 | 收益 | 成本 |
|---|---|---|---|---|
| 1 | `Shop.offers: Vec<Option<Card>>` 是真源，`fill_shop` 整排重建 | `cooldown.rs` 的组件即状态 | 消掉"买一张牌重铺一排"与 picking 连击丢失 | 35 处，最小 |
| 2 | `Hand.slots` 投影 + `card_view.rs` | 同上 | 可整个删掉一个模块 | 113 处 |
| 3 | `Toast::show/warn/awake`（72 处） | `message.rs` 的 Message+消费系统 | `&mut` 权限收敛，可测 | 72 处 |
| 4 | `Roster.gods: Vec<GodEntry>` + `GodRoot{id}` | `relationships.rs` 的 `#[relationship]` | 消掉手写反向索引 | 191 处，最大 |
| 5 | `Changed<` 全仓 1 处 | `change_detection.rs` | HUD/血条/布局不再每帧重写 | 逐处 |
| 6 | `Single<` 全仓 1 处 | `fallible_params.rs` | 唯一实体不再 `unwrap` | 逐处 |
| 7 | 无 `#[require]` | `breakout.rs` 的 `#[require(Sprite, Transform, Collider)]` | spawn 点不必写全套组件 | 新增代码开始用 |
| 8 | 无自定义关系 | `relationships.rs` | 新增引用不再加 `id: usize` | 新增代码开始用 |

第 1–4 项是 `docs/32 §9` 已列的欠账，本篇只是补上「官方依据」。
第 5–8 项是**新发现**的、成本低但收益明确的。

### 6.3 明确不该照抄的

| 官方做法 | 为什么不抄 |
|---|---|
| `bsn!` 宏 | 语法仍在变；本项目 UI 是数据驱动的 |
| `Observer::new` + `watch_entity` 复用 | 官方自己说"重复观察者开销很低"，1000 个实体才值得；本项目同屏几十个 |
| `Feathers` 组件库 | 面向编辑器，视觉风格与项目不符 |
| `alien_cake_addict` 的单体 `Game` 资源 | 它是 400 行的教学示例；本项目已有分层，别把东西往一个大 Resource 里塞 |
| `ecs_guide` 的 `exclusive_player_system` | 独占系统只为演示；生产代码用 `Commands` |

## 7. 写代码前的 12 问（第一轮；完整版是专家包 `review-checklist.md` 的 17 问）

按顺序问，任何一条答不上来就先别写：

1. 这个数据会被**单独操作**吗？会 → 实体。
2. 它需要**身份**（被引用、被点击、被销毁）吗？需要 → 实体。
3. 它住在 Resource 的 `Vec` 里吗？是 → 元素有身份吗？有 → 搬进 World。
4. 这个 `impl` 里有 `&mut self` 吗？有 → 它应该是系统。
5. 这个函数参数里有 `&mut` 吗？有 → 能不能换成 `Entity` + `Commands`？
6. 状态迁移是"改字段"还是"增删组件"？改字段 → 想想 `insert/remove`。
7. 这个 UI 是**重建**还是**同步**？重建 → 能不能 `Changed<T>` 或 `On<Add<T>>`？
8. 这个系统需要**每帧跑**吗？不需要 → `run_if`。
9. 它和别的系统有**顺序依赖**吗？有 → `chain` 或 `SystemSet`，别靠运气。
10. 它是"广播给多人"还是"触发一个回调"？广播 → `Message`；回调 → `Event` + `On`。
11. 这个实体是**唯一**的吗？是 → `Single`，别 `unwrap`。
12. 它需要**必然伴随**哪些组件？需要 → `#[require]`，别在每个 spawn 点重复。

## 8. 一句话结论

官方示例里没有一行代码是"为了用 ECS 而用 ECS"。
它们只是在回答三个问题：**状态放哪、谁有权改、改完谁知道。**

- 状态放哪 → 有身份就进 World，没身份才留 Resource；
- 谁有权改 → 写进系统签名，让调度器管；
- 改完谁知道 → `Changed<T>`（轮询）或 `On<E>`（推送），不用手写指纹。

本项目离这三条还差四处（`Shop` / `Hand` / `Toast` / `Roster`），
但骨架已经对了——`SimSet`、`States`、`Message`、`On<PointerClick>` 都是官方同款。
剩下的不是"会不会 ECS"，是**肯不肯把真源交出去**。

---

## 9. 第二轮：性能与调试组（补读 10 个）

第一轮读的是"怎么组织数据"，第二轮补的是"怎么让调度器和工具看见你的代码"。
十个示例全在 `examples/ecs/`，官网页面**一个都没列**（见 §0 的说明）。

### 9.1 `contiguous_iter`：把查询变成切片（`ecs/contiguous_query.rs`）

```rust
for (mut health, decay) in query.contiguous_iter_mut().unwrap() {
    // 同一 table 的组件在内存里连续，这里拿到的是切片
    assert!(health.len() == decay.len());
    for (h, d) in health.iter_mut().zip(decay) { h.0 *= d.0; }
}
```

返回 `Option`，两种情况为 `None`：查询不是 dense（跨 archetype 迭代），
或过滤器不是 archetypal。切片可交给 SIMD 或第三方数值库。
还可以 `bypass_change_detection()` 跳过变更标记——**只在确实没人监听 `Changed` 时用**。

### 9.2 `par_iter_mut`：并行遍历，但官方自己劝你别急（`ecs/parallel_query.rs`）

```rust
sprites.par_iter_mut()
    .batching_strategy(BatchingStrategy::fixed(32))   // 批太小则调度开销吃掉收益
    .for_each(|(transform, velocity)| { ... });
```

官方注释原话：**128 个元素的加法用并行不会更快**。这条写进文档是为了记住
"它在哪、什么时候才轮到它"，不是为了用。

### 9.3 `Query::single()` 返回 `Result`，不是 `Option`（`ecs/parallel_query.rs`、`ecs/extraction.rs`）

```rust
let Ok(window) = windows.single() else { return };   // 0.20 是 Result
let a = opt_single.map(Single::into_inner);          // Option<Single<D,F>> 解包
```

`Single<D,F>` 与 `Query + single()` 的区别见 `docs/33 判据 7`。

### 9.4 `#[derive(SystemParam)]`：把一组长参数收成一个（`ecs/system_param.rs`）

```rust
#[derive(SystemParam)]
struct PlayerCounter<'w, 's> {
    players: Query<'w, 's, &'static Player>,
    count: ResMut<'w, PlayerCount>,
}
fn count_players(mut counter: PlayerCounter) { counter.count.0 = counter.players.iter().len(); }
```

**注意**：这解决的是"签名太长"，不是"权限太宽"。`SystemParam` 里的 `ResMut` 照样是全局可写，
拿它当"减少参数个数"的工具可以，拿它当"封装"就会把权限声明重新藏起来。
本项目的 `params.rs`（`Table` / `CardWorld` / `CardNodes`）用的就是这一招。

### 9.5 可失败系统：`-> Result` 与严重度分档（`ecs/error_handling.rs`）

```rust
app.set_error_handler(warn);                    // 全局兜底：panic → warn

fn setup(..) -> Result {                       // 与普通系统注册方式相同
    let mesh = Sphere::new(1.0).mesh().ico(7)?;   // 用 ? 传播
    Ok(())
}

fn failing_system(world: &mut World) -> Result {
    world.get_resource::<R>()
        .ok_or("未初始化")
        .with_severity(Severity::Warning)?;       // 单点降级
    Ok(())
}
```

- 严重度：`Severity::{Panic, Error, Warning, Info, Debug, Trace}`，默认 `Panic`；
- `map_severity(|e| ...)` 按错误类型分档；
- `commands.queue_handled(closure, handler)` 给单条命令配处理器；
- `.pipe(|result: In<Result>| ...)` 单独接管某个系统的结果；
- **观察者也可以返回 `Result`**，失败同样走全局处理器。

**关键事实**：不调 `set_error_handler` 时，`-> Result` 与 `unwrap` 行为相同。
本项目 6 处 `-> Result` + 0 处 `set_error_handler`，等于白写（`docs/33 判据 8`）。

### 9.6 不可变组件：用钩子完整捕获变更（`ecs/immutable_components.rs`）

```rust
#[derive(Component)]
#[component(immutable, on_insert = on_insert_name, on_discard = on_discard_name)]
pub struct Name(pub &'static str);
```

因为不可变，**所有**改动都必须经过 insert/remove，于是两个钩子就能维护一张
`Name → Entity` 索引而不漏。这是钩子唯一被官方鼓励的用法：
**维护外部索引**（见 `docs/35 §2.4`）。

### 9.7 逐系统单步：`Stepping`（`ecs/system_stepping.rs`）

```rust
app.insert_resource(Stepping::new());
// 运行期
stepping.enable();          // 开启步进
stepping.step_frame();      // 下一帧只跑一个系统
stepping.continue_frame();  // 下一帧全跑
```

专治"到底是哪个系统把它改坏的"。比加一堆 `info!` 快得多。

### 9.8 自定义执行器（`ecs/custom_executor.rs`）

实现 `SystemExecutor`（`init` / `run` / `set_apply_final_deferred`），
然后 `schedule.set_executor(CustomExecutor)`。`run` 里要 `unsafe { schedule.systems_mut() }`。
**知道存在即可**，本项目不需要。

### 9.9 渲染抽取（`ecs/extraction.rs`）

```rust
#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]                 // 0.20：指定抽取到哪个子 App
struct A(f32);

#[derive(Component, Clone)]
#[require(SyncToRenderWorld)]             // 主世界实体 ↔ 渲染世界实体
struct B(f32);

fn extract(b: Extract<Query<(RenderEntity, &B)>>, mut cmds: Commands) { ... }
```

三段式：主世界数据 → `ExtractSchedule` 里 `Extract<Query<..>>` 读出 → 写进渲染世界。
只做 2D 表现的项目读一遍知道结构就够，真写自定义材质时再回来。

### 9.10 这一组的总结论

前七组模式回答"数据该放哪"，这一组回答**"你的代码能不能被看见"**：

- 能被调度器看见 → 有 `run_if`、有 `SystemSet`、有 `Changed<T>`；
- 能被工具看见 → 有 `Stepping`、有 `Severity` 分档、有可 grep 的日志；
- 能被编译器看见 → 有 `Single`、有 `#[require]`、有 `immutable`。

三条都做到，才叫"地道"。只做到第一条，是"能跑"。

---

## 10. 第三轮补读：callbacks 与 one-shot 系统（两个示例对照读）

`ecs/callbacks.rs`（85 行）与 `ecs/one_shot_systems.rs`（111 行）讲同一个机制的两面：
**把系统注册成 `SystemId`，之后手动触发。** 两个必须对照读，因为前者故意省掉了触发条件。

### 10.1 机制：`SystemId` 是 `Entity` 的包装

源码 `bevy_ecs/src/system/system_registry.rs:236`：

```rust
pub struct SystemId<I: SystemInput = (), O = ()> {
    pub(crate) entity: Entity,
    pub(crate) marker: PhantomData<fn(I) -> O>,
}
```

它自带 `entity()` 与 `from_entity()` 两个方向。这一点决定了三件事：

1. 一次性系统**活在 World 里**，有实体编号、可以挂 `Name`；
2. 它**不会因为没人引用就消失**，要么显式 `unregister_system`，要么活到 World 结束；
3. `SystemId` 是 `Copy`（手写 impl，绕过 `I`/`O` 的 trait bound），塞进组件不用 `Clone`。

### 10.2 四种调用方式，差别全在"能不能拿到结果"

| 方式 | 注册 | 返回 | 失败行为 |
|---|---|---|---|
| `world.run_system_once(f)` | 不用 | `Result<O, RunSystemError>` | 返回错误 |
| `world.register_system(f)` → `world.run_system(id)` | 手动 | `Result<O, RegisteredSystemError>` | 返回错误，可重试 |
| `commands.run_system_cached(f)` | 自动（**仅 ZST**） | `()` | **固定 warn** |
| `commands.register_system(f)` → `commands.run_system(id)` | 手动 | `()` | **固定 warn** |

`Commands` 版为什么拿不到输出？源码注释写得很直白：

> There is no way to get the output of a system when run as a command, because the
> execution of the system happens later.

失败处理也不对等——`Commands::run_system` 内部是
`self.queue(command::run_system(id).handle_error_with(warn))`，**写死 warn**。
所以「注册了但 ID 失效」这类错误在 `Commands` 路径上永远不会中断，只会刷一行警告。
要可恢复，只能在 `World` 上跑。

`RegisteredSystemError` 七个变体（`system_registry.rs:842`）：
`SystemIdNotRegistered` / `SystemNotCached` / `MissingRegisteredSystemComponent` /
`SelfRemove` / `Skipped`（参数校验没过，**官方说不算错误**）/ `Failed(BevyError)` /
`IncorrectType` / `SystemMissing`（上次跑 panic 了，系统没还回去）。

### 10.3 `run_system_cached` 的 ZST 限制

> This method only accepts ZST (zero-sized) systems to guarantee that any two systems of
> the same type must be equal.

捕获环境的闭包不是 ZST，进不去；函数指针也不行。要传值走 `run_system_cached_with`。
这个限制来自实现：缓存键是 `TypeId`，只有类型相同才能保证"同一个系统"。

### 10.4 两个示例的差别，就是"该不该跑"的表达

| | `callbacks.rs` | `one_shot_systems.rs` |
|---|---|---|
| 触发 | `run_callbacks` 每帧遍历**全部** Callback | 按键插 `Triggered`，只跑带标记的 |
| 跑完 | 不清 | `remove::<Triggered>()` |
| 文件头说 | "one-off ... don't need to run every frame" | "run once when triggered" |

`callbacks.rs` 的正文与它自己的注释矛盾——为了 85 行内讲完机制，省了触发条件。
**读示例要读注释，别只抄正文。**

`one_shot_systems.rs` 里还有一个值得记的细节：

```rust
.add_systems(Startup, (
    setup_ui,
    setup_with_commands,
    setup_with_world.after(setup_ui),   // 它在 world 里直接跑了一次，必须在 setup_ui 之后
))
```

在 `&mut World` 里跑系统，等于**跳出调度器**：`after` 管不到它，
必须自己写 `.after()` 或者靠显式顺序。这是"用 exclusive 换能力"的代价。

### 10.5 与本项目的关系

`SystemId` / `register_system` / `run_system` 全仓 **0 处**，且这个 0 是对的：
卡牌效果走 `EffectKind` 枚举 + `match`，观察者覆盖了全部"发生了就反应"。
判断与理由写在 `docs/33 §9`，不在这里重复。

一句话结论：**这是"剧本系统"的工具，不是"游戏逻辑"的工具。**
等到要写「第 3 波结束后演一段过场，第 5 步放一个 Boss」时再回来读这两个示例。

---

## 11. 第四轮补读：delayed commands（`ecs/delayed_commands.rs`，60 行）

示例本身很短：点一下，一圈方块按到光标的距离先后闪白、再变黑。

```rust
let mut delayed = commands.delayed();
for (entity, transform) in squares.iter() {
    let delay = dist / 1000.0;
    delayed.secs(delay).entity(entity).insert(Sprite::from_color(WHITE, SIZE));
    delayed.secs(delay + 0.1).entity(entity).insert(Sprite::from_color(BLACK, SIZE));
}
```

但 `docs/35` 第一轮只把它列进"四种稍后"的表格，没有读实现。这次读了
`bevy_time-0.20.1/src/delayed_commands.rs` 全文（232 行），四个发现：

### 11.1 它不在 `bevy_ecs`，在 `bevy_time`

```rust
// bevy_time/src/lib.rs:38（prelude 已导出）
pub use crate::{DelayedCommandsExt, Fixed, Real, Time, Timer, TimerMode, Virtual};
// bevy_time/src/lib.rs:88
.add_systems(PreUpdate, check_delayed_command_queues)
```

`DelayedCommandsExt` 给 `Commands` 加 `.delayed()`。`TimePlugin` 负责注册检查系统。
**这意味着 `delayed()` 依赖 `TimePlugin`**——headless 测试里只加 `MinimalPlugins` 而没加
`TimePlugin` 的话，排进去的命令永远不会执行，而且不报错。

### 11.2 实现是 `HashMap<Duration, CommandQueue>`

```rust
pub struct DelayedCommands<'w, 's> {
    queues: HashMap<Duration, CommandQueue>,
    commands: Commands<'w, 's>,
}
```

`impl Drop` 里 `submit()`：把 `HashMap` 里每个 `(submit_at, queue)` 转成
`DelayedCommandQueue { submit_at, queue }`，用 `spawn_batch` 生成实体。

三条可直接用的推论：

1. **相同 `secs` 自动合并**——`HashMap` 的键就是 `Duration`。
2. **`delayed` 要提到循环外**，否则每条命令一个队列实体、一次 `spawn_batch`。
3. **`DelayedCommandQueue` 是普通组件**，`Query<&DelayedCommandQueue>` 能看到队列数与到期时刻。
   官方文档没提这个调试面。

### 11.3 相对时间在提交时转成绝对时刻

```rust
fn submit(&mut self) {
    self.commands.queue(move |world: &mut World| {
        let time = world.resource::<Time>();
        let elapsed = time.elapsed();
        for queue in queues.iter_mut() {
            queue.submit_at += elapsed;      // 相对 → 绝对
        }
        spawn_batch(queues).apply(world);
    });
}
```

所以延迟是**相对"提交那一刻"的 `Time::elapsed()`**，不是相对系统开始跑的时刻。
中间隔着多少个 apply 点，就偏多少——正常情况可以忽略，但别在同一个系统里
先排延迟、再指望它从"这一帧开头"算起。

检查系统的判断只有一句：

```rust
if queue.submit_at <= elapsed { commands.append(&mut queue.queue); commands.entity(e).despawn(); }
```

**没有"追赶"逻辑**：一帧跨过多个到期队列时，它们都在同一帧执行，顺序是查询顺序。
低帧率下"按距离先后"的波纹会挤在一起——示例的效果依赖帧率，这是它的隐含前提。

### 11.4 `Time` 是虚拟时钟，会随暂停冻结

`time_system`（`bevy_time/src/lib.rs:152`）里，默认 `Time` 由
`Time<Virtual>` 的 `as_generic()` 填充。所以：

- `time.pause()` → `Time::elapsed()` 冻结 → **延迟命令一起冻结**（通常正是想要的）；
- 想按真实时间跑，只能自己写，源码承认这是限制：
  *"There's currently no way to specify different clocks for different delayed commands."*

### 11.5 最容易踩的坑：目标实体没了

`Commands::entity(e)` 不校验实体存在（`commands/mod.rs:309`），源码注释写得很直白：

> This method does not guarantee that commands queued by the returned `EntityCommands`
> will be successful, since the entity could be despawned before they are executed.

示例里方块不会死，所以看不出问题。换成"给受击单位闪白"就会：
单位在 0.1 秒内阵亡，那条恢复黑色的命令打在一个已经不存在的实体上，**静默失败**。

### 11.6 一个反直觉的好处：编号立即分配

官方 trait 文档里写的，示例没演示：

```rust
let e = delayed.secs(1.0).spawn_empty().id();   // 还没生成，Entity 已经有了
delayed.secs(2.0).entity(e).despawn();          // 1 秒后它才存在，但这里能引用
```

因为 `Commands::spawn_empty()` 会立刻向 `Entities` 预留编号，延迟的只是"写入组件"。
这让"先排生成、后排销毁"成为可能。

### 11.7 示例自身的瑕疵

`cameras.single().unwrap()` —— 官方示例在讲最佳实践，自己却还在 `unwrap`。
`single()` 在 0.20 返回 `Result`，正确写法是 `Single<(&Camera, &GlobalTransform)>`
写进签名，或者至少 `let Ok(..) else { return }`。**读示例只学它想教的那件事，别整段抄。**

### 11.8 结论：`delayed()` 的窗口比看上去窄

它只适合「**到点必发生、中途不会被改写**」的离散状态切换。
任何"可以被新事件覆盖"的状态（`Toast` 的 ttl）、任何"要每帧插值"的动画
（`Flash` / `Spark`），都必须留在 `Timer` / ttl 字段里。

判断与项目对照写在 `docs/33 §10`，这里只留源码事实。

---

## 12. 第五轮补读：entity disabling（`ecs/entity_disabling.rs`，152 行）

这是 §0 表里 B 档"全文读过却没写成判据"的第一个，也是**踩了真坑才补上的**。
补读过程中本项目改了一版实现，实机两次失败，才把机制摸清。

### 12.1 它到底是什么：默认查询过滤器，不是"跳过系统"

文件头注释先把定位划清：

> While disabling entities *will* make them invisible, that's not its primary purpose!
> [`Visibility`] should be used to hide entities; disabled entities are skipped entirely,
> which can lead to subtle bugs.

实现落在 `bevy_ecs/src/entity_disabling.rs` 的 `DefaultQueryFilters` 资源上。
`QueryState::new` 里这几行是全部秘密：

```rust
// src/query/state.rs:280
if let Some(default_filters) = world.get_resource::<DefaultQueryFilters>() {
    default_filters.modify_access(&mut component_access);
    is_dense &= default_filters.is_dense(world.components());
}
```

`modify_access` 的实现只有四行（`entity_disabling.rs:226`）：

```rust
for component_id in self.disabling_ids() {
    if !component_access.contains(component_id) {
        component_access.and_without(component_id);   // 补一个 Without<T>
    }
}
```

所以"禁用"= **给所有不提及它的查询补 `Without<T>`**。三件推论：

| 路径 | 受不受影响 | 依据 |
|---|---|---|
| `Query` 遍历 | **受** | 上面这段 |
| `On<Add<T>>` 等观察者 | **不受** | observer 走实体目标，不经 `QueryState` |
| `commands.entity(e).insert/remove/despawn` | **不受** | `EntityCommands` 不查过滤，直接 `EntityWorldMut` |

第三条是"卖出才销毁"能成立的前提：`despawn` 打在 `Fallen` 实体上照样有效。

### 12.2 坑一：`Option<&T>` 算不算"提及"，取决于查询形状

`FilteredAccess::contains` 的文档（`src/query/access.rs:900`）：

> Returns true if the index is used by this `FilteredAccess` in filters or archetypal access.
> This includes most ways to access a component, but **notably excludes `EntityRef` and
> `EntityMut` along with anything inside `Option<T>`**.

按字面理解，`Option<&Fallen>` 一律不算。但实测不是——**要看查询里有没有别的必需组件**。
2026-12-09 在 `World` 上逐个量（同一份数据，只换查询形状）：

| 查询 | 看得见被禁用实体 |
|---|---|
| `Option<&Fallen>` | ✅ 2 |
| `(Entity, Option<&Fallen>)` | ✅ 2 |
| `(Entity, &GodRoot, Option<&Fallen>)` | ❌ 1 |
| `(Entity, &GodRoot, Option<&DiedState>, Option<&Fallen>)` | ❌ 1 |
| `Allow<Fallen>` | ✅ |

**只要出现一个必需组件，`Option<&T>` 就失效。** 原因是 `Option<&T>` 单独时会产生
archetypal 访问（`has_archetypal` 为真），而混进元组后这条访问被合并掉了。

结论：**"既要看见被禁用实体、又要读它"的查询，必须写 `Allow<T>`。**

```rust
Query<
    (Entity, &GodRoot, Option<&DiedState>, Option<&Fallen>),  // 读
    Allow<Fallen>,                                            // 放行
>
```

### 12.3 本项目踩坑实录（值得完整记下来）

**第一版**：`insert(Fallen)` 写在 `animate_deaths` 的 `gone == true` 分支，
`sync_god_lifecycle` 只加了 `Option<&Fallen>`。

实机症状：
1. 朱富阵亡后，**再无任何状态日志**；侯健、龚旺照常切换。
2. `TOG_DIAG` 打印 `主查询 1 尊 / Fallen 实体 1 个`——`With<Fallen>` 数得到，
   主查询看不见。**这就是 §12.2 那个坑的现场。**
3. 更早一版连 `Fallen` 都没挂上：死亡动画 0.56s，一波常常在此之前结束，
   `gone` 永远等不到 `true`。**"禁用"只存在于理论里。**

**修法两条**：
- 挂载点从"动画播完"挪到"阵亡那一帧"（`sync` 里 `insert((DiedState, Fallen))`）；
- `sync` 的查询补 `Allow<Fallen>`。

修完后实机连续三轮闭环：

```
▶ 状态：朱富 整备 → 战斗
▶ 状态：朱富 战斗 → 阵亡
▶ 阵亡：朱富 倒下 · 0.56s 后消失 · 下一波原位复活
▶ 状态：朱富 阵亡 → 整备
▶ 复活：朱富 站回阵位（Lv4 · 满血）
```

### 12.4 坑二：子实体不受影响

官方注释：*"Note that the `Disabled` component is only added to the entity, its children
are not affected."*

本项目神像是三层子实体（冠/身/底座）。只给 `GodRoot` 挂 `Fallen`：
- **视觉没问题**——`Visibility::Hidden` 沿 `ChildOf` 继承，父隐藏则子全不可见；
- **拾取有隐患**——子实体若挂 `Pickable` 照样能点。

本项目恰好规避了：三个部件都是 `Pickable::IGNORE`，只有格子挂 `Pickable`，
而格子不是 `GodRoot` 的子实体。**新加可拾取子部件时必须回头查这一条。**
需要连子实体一起禁用时用 `insert_recursive`。

### 12.5 自定义禁用组件：`register_disabling_component`

```rust
// src/world/mod.rs:339
pub fn register_disabling_component<C: Component>(&mut self) {
    let component_id = self.register_component::<C>();
    self.resource_mut::<DefaultQueryFilters>()
        .register_disabling_component(component_id);
}
```

`DefaultQueryFilters` 内部是 `SmallVec<[ComponentId; 4]>`——**可以注册多个**，
默认只含 `Disabled`。`App` 上也有同名方法（`bevy_app/src/app.rs:1160`），返回 `()`，
**不能插进链式调用**，得先拿 `app` 再往下接。

**注册时机是硬约束**：`QueryState` 首次初始化时把当时的过滤表编进去。
本项目放在 `App::new()` 之后、任何 `add_plugins` 之前。

### 12.6 三个"不该用"的判断

| 想做的事 | 该用什么 | 为什么不用禁用组件 |
|---|---|---|
| 只是不想显示 | `Visibility::Hidden` | 禁用是"查不到"，不是"看不见" |
| 只是不想让它出手 | 业务查询加 `Without<Stunned>` | 禁用是全局的，会把 UI、血条、选中环一起挡掉 |
| 再也不用了 | `despawn` | 禁用适合"高频往返"，不适合"一次性" |

一句话：**禁用组件适合"还要回来"的东西。回不来的，就该销毁。**

### 12.7 结论

`entity_disabling` 是 0.20 里少数"机制简单、坑在细节"的特性。机制只有四行
（`and_without`），但三个坑全是实机才暴露的：`Option<&T>` 的提及判定、
挂载时机、子实体不继承。

**只跑一波测不出来**——这是它最容易被漏测的地方。判据与项目对照写在
`docs/33 §11`，这里只留源码事实。

---

## 13. 第六轮补读：组合遍历与观察者传播（3 个示例）

`iter_combinations` / `observers` / `observer_propagation` 这三个，最容易被当成
"语法糖"打包带走。实际是三套**代价模型完全不同**的机制，混用会出两类问题：
慢得莫名其妙，或者触发了三次而没人发现。

### 13.1 `iter_combinations`：两两配对，代价是 O(n²)（`ecs/iter_combinations.rs`，159 行）

示例是 N-body 引力：100 个天体，两两算一次力，两边加速度都改。

```rust
let mut iter = query.iter_combinations_mut();
while let Some([(Mass(m1), transform1, mut acc1), (Mass(m2), transform2, mut acc2)]) =
    iter.fetch_next()
{
    acc1.0 += force_unit_mass * *m2;
    acc2.0 -= force_unit_mass * *m1;
}
```

#### 为什么可变版不能用 `for`

`QueryCombinationIter` 内部是 `[QueryIterationCursor; K]`（`query/iter.rs:2812`）。
推进算法（`iter.rs:2870`）：第 `i` 个游标前进一次，后面 `K-i` 个游标
依次"克隆前一个再前进一次"，保证下标严格递增、不重复。

`Iterator` 只为 `ReadOnlyQueryData` 实现。源码注释写得很直接
（`iter.rs:2920`）：给可变引用实现 `next` 会同时产出两个 `&mut`，unsound。
所以可变版只有 `fetch_next()`，而它的返回值生命周期**绑在 `&mut self` 上**——
这既是它安全的原因，也是"不能收集成 `Vec` 慢慢用"的原因。

顺带一个好处：返回的是 `[D::Item; K]` 数组，能直接解构，长度编译期保证，
比 `Vec` 少一次堆分配。

#### 三个边界（`query/state.rs:1251` 文档）

| 情形 | 结果 |
|---|---|
| `K == N` | 一组，包含全部 |
| `K < N` | 全部 `K` 元组合，不含重复 |
| `K > N` | 空集（不存在这么大的组合） |

`size_hint` 用二项式系数算（`iter.rs:2939` 的 `choose`），所以 `len()` 是准的。

#### 判据：什么时候该用

1. 实体之间是**两两**关系，不是一对多。一对多用关系组件（`ChildOf`、`#[relationship]`）。
2. 关系是**双向**的：a 影响 b 的同时 b 也影响 a。单向的用一次遍历就够，不需要组合。
3. 规模小（几十到几百），或者能接受 O(n²)。

100 个天体、`K=2` 是 4950 对；1000 个就是 50 万对，每对两次 `&mut` 写。
示例自己把它放在 `FixedUpdate`，且只有 100 个——这个量级是刻意的。

#### 判据：什么时候不该用

| 想做 | 该用什么 | 为什么不用组合 |
|---|---|---|
| 相邻两个（有序） | `slice.windows(2)` / `iter.zip(iter.skip(1))` | 组合是无序的，`[a,b]` 和 `[b,a]` 只出一次 |
| 找附近的东西 | 空间索引（格子 / 网格） | 棋盘查邻居是 O(1)，别退化成 O(n²) |
| 每个实体查一次表 | `for a { for b { lookup } }` | 查表不写组件，不需要 `&mut`，也不需要组合保证 |

**本项目的账：0 处，且短期内不该增加。** 三个理由：

- 战斗是**轮流出手**，不是同时结算（`tog-core/src/combat.rs:1374` 的 `for idx in ready`）。
  同时结算才需要"两两配对"。
- 棋盘靠 `(row, col)` 索引，邻居查询是 O(1)。
- 词条 / 连携是**计数**不是配对（数有几个同阵营），不是组合。

唯一候选是将来做"单位推挤 / 站位重叠修正"时——那时才是真正的两两关系。
**现在为了"用上这个 API"去找地方用它，是本末倒置。**

### 13.2 `observers`：六个细节，五个不在示例注释里（`ecs/observers.rs`，236 行）

示例讲了两件事：自定义事件（地雷连锁爆炸）和组件生命周期事件（`On<Add<Mine>>`
把地雷登记进空间索引）。示例本身写得不错，但六个关键事实里只有两个写在注释里。

#### ① 观察者本身是实体

`Observer::new(system)` 返回的是 `Observer` 组件，`commands.spawn(observer)` 才激活。
`watch_entity(e)` 让**一个**观察者实例盯多个实体：

```rust
let mut observer = Observer::new(explode_mine);
for _ in 0..1000 {
    let entity = commands.spawn(Mine::random(&mut rng)).id();
    observer.watch_entity(entity);
}
commands.spawn(observer);   // 不 spawn 就永远不跑
```

示例注释说"重复观察者开销低，不必担心"——单次开销确实低，但 1000 个 vs 1 个
是数量级差别。**规则：观察者逻辑相同、目标不同时，复用一个实例。**

#### ② `On<Add<B>>` 的 `B` 是 Bundle，而且是 **OR** 过滤

`lifecycle.rs:348` 原文：

> All components specified in the `Bundle` are treated as an `OR` filter
> **not** an `AND` filter.

`Add<(A, B)>` 表示"A 或 B 任一被添加"，不是"两个同时"。想要 AND 就注册两个观察者
各判一次，或者在一个观察者里判另一个组件存不存在。

#### ③ 生命周期事件有五个，不是一个

| 事件 | 何时 | 组件还在吗 |
|---|---|---|
| `Add` | 组件**原本没有**，被加上 | 在 |
| `Insert` | 每次插入，含覆盖已有值 | 在（新值） |
| `Discard` | 值被替换 / 移除之前 | 在（旧值） |
| `Remove` | 被移除之前 | 在（旧值） |
| `Despawn` | 实体销毁，逐组件发 | 在 |

0.20 里 `Replace` 只是 `Discard` 的 `#[doc(alias)]`，不是独立事件。

#### ④ `despawn` 会依次触发 `Despawn` → `Discard` → `Remove`

`world/entity_access/world_mut.rs:1722-1775` 三段 `trigger_raw`。
所以示例里 `on_remove_mine` 在地雷被销毁时也会跑——注释说的
"including despawning it" 是真的，但机制是**三条事件都发**，不是 `Remove` 特殊对待。

推论：**挂 `On<Remove<T>>` 做清理，`despawn` 时同样会清理**，不必再挂一个
`On<Despawn<T>>` 重复一遍。

#### ⑤ `Remove` 触发时组件还在

`lifecycle.rs:418`："runs before the component is removed, so you can still access
the component data"。所以 `on_remove_mine` 里 `query.get(remove.entity).unwrap()`
能拿到 `pos` 去反算格子，再把实体从索引里删掉。

这也是清理逻辑**必须**用 `Remove` 而不是 `Despawn` 的理由之一：
`Remove` 给你旧值，`Despawn` 只给你实体号。

#### ⑥ 示例自己的一处瑕疵：先 despawn 再读

```rust
fn explode_mine(explode: On<Explode>, query: Query<&Mine>, mut commands: Commands) {
    let Ok(mut entity) = commands.get_entity(explode.entity) else { return; };
    entity.despawn();                              // 排队
    let mine = query.get(explode.entity).unwrap(); // 立即读——还能读到
```

能跑通是因为 `despawn` 是 command，此刻还没应用。但**读一个已排队销毁的目标**
是危险习惯：同一函数里再加一条 `commands.entity(..).insert(..)` 就会失败。
正确顺序永远是**先取数据，再销毁**。

#### ⑦ 观察者不受禁用组件影响（实测）

这一条是本轮新增的，也是 §12 那套 `Fallen` 的**另一半**。

`Fallen` 的作用是"从默认查询里消失"，而观察者不经 `QueryState`：
`trigger` 按事件键直接找观察者，压根不查 `DefaultQueryFilters`。
于是 §12 留下的隐患成立——**阵亡并隐藏的角色，照样收得到事件**。

项目里已用测试钉住（`systems/lifecycle.rs` 的 `fallen_挡不住观察者`）：
被禁用的实体查询数得到 0，事件照样收得到 1。

现在没出事，靠的是"点角色 = 点脚下的格子"（`click_tile` 只认 `CellTile`），
不是靠禁用。将来若给 `GodRoot` 直接挂 `On<PointerClick>`，得自己判 `Fallen`。

**判据：禁用和观察者是两套过滤器，谁也挡不住谁。**
禁用挡查询，观察者挡不住；想让观察者也停，只能在观察者里自己判。

### 13.3 `observer_propagation`：事件冒泡，和它藏起来的成本（`ecs/observer_propagation.rs`，122 行）

示例：哥布林穿三件护甲。攻击事件从护甲开始，护甲够厚就截停，不够就带着剩余伤害
往上冒泡到本体。

```rust
#[derive(Clone, Component, EntityEvent)]
#[entity_event(propagate, auto_propagate)]
struct Attack { entity: Entity, damage: u16 }
```

#### 声明的三个要点

- `propagate`：开启传播。
- `auto_propagate`：默认值设为 `true`。**不写这个，首次触发不传播**，
  得在第一个观察者里手动 `propagate(true)`。
- `Clone` + `Component` 是必需的：事件每层要复制一份，且要能挂在实体上。

#### 传播路径在 0.20 是**可换的**

`Traversal` 是个 trait（`bevy_ecs/src/traversal.rs:28`）：

```rust
pub trait Traversal<D: ?Sized> {
    fn traverse(item: Self::Item<'_, '_>, data: &D) -> Option<Entity>;
}
```

默认值是 `&'static ChildOf`（`bevy_ecs_macros/src/event.rs:133` 的 `unwrap_or_else`）。
而且有这条 blanket impl：

```rust
impl<R: Relationship, D> Traversal<D> for &R { ... }
```

**任何关系组件都能当传播方向**，不只是父子。这是 0.20 相对 0.16 初版最大的变化。

#### picking 就是一个自定义 Traversal——项目一直在用它

`PointerTraversal`（`bevy_picking/src/events.rs:114-155`）：有 `ChildOf` 就往父走，
到根之后转向 pointer 的 window 实体。

而 picking 的**每一个**事件都是这么声明的（`events.rs` 里 17 处）：

```rust
#[entity_event(propagate = PointerTraversal, auto_propagate)]
```

所以：**给卡牌根挂 `.observe(click_hand_card)` 能响应子节点的点击，
不是理所当然，是传播在背后工作。** 项目里所有 `On<PointerClick>` / `On<PointerOver>`
（`cards.rs`、`deploy.rs`、`sale.rs`、`route.rs`、`menu.rs`）都吃这条红利。

#### 三个必须知道的事实（都已实测）

**① 每层都跑全局观察者。**

`add_observer` 注册的观察者在传播链的**每一层**各触发一次。3 层 = 3 次。
实体级 `.observe()` 只在自己那一层跑。

项目测试 `传播事件每层都跑全局观察者` 钉的就是这个：leaf → mid → root，计数是 3。

推论：如果哪天把"悬停音效"写成全局观察者，鼠标停在一个三层嵌套的卡面上就会播三次。
项目现在把 `hover_sfx` 挂在按钮根上（实体级），恰好每层只跑挂它的那个。

**② `propagate(false)` 只停"往上"，同层其余观察者照样跑完。**

源码顺序是：先跑完当前层所有观察者，再看 `self.propagate` 决定要不要往上。
所以护甲截停伤害后，护甲自己的音效、减伤记录仍然执行。
项目测试 `停止传播不影响当前层` 钉住这一点。

**③ `event.entity` 每层被改写。**

derive 会生成 `SetEntityEventTarget` 实现（`event.rs:139`），传播每上一层就把
`entity` 字段改成当前层实体。原始目标存在 `trigger.original_event_target`。

所以示例里 `attack_hits` 打印的是**当层**实体的名字，不是最初被打的那个。
注释说 "whenever an attack hits an entity" 字面正确，但容易误读成"只打印一次"。

#### 坑：父子都挂同一事件 = 双触发

项目里的具体形状：`hover_sfx` 挂在按钮根，文字是子节点。
鼠标停在文字上 → 事件在文字层触发（没观察者）→ 冒泡到按钮根（触发一次）→ 继续往 window。
**正好一次**。

但如果哪天给按钮的文字也挂上 `hover_sfx`，就会响两次。
**规则：同一个事件，一条祖先链上只挂一个观察者。**

#### 判据：什么时候该冒泡

1. **部件要能被当作整体操作**：UI 子节点 → 卡牌根、装备模型 → 角色。
2. **拦截语义天然分层**：护甲挡伤害、护盾挡 debuff、格挡挡击退。
   这类"每层都有机会消化一点"的逻辑，冒泡是最贴形状的写法。
3. **一次触发多处响应，且响应有内外顺序**。

不该用：

| 想做 | 该用什么 | 为什么 |
|---|---|---|
| 全局一次性通知（音效、成就、统计） | `Message` | 传播会按层数放大 |
| 需要知道"谁引发的" | `Message`，或事件里自带 origin 字段 | `entity` 会被改写 |
| 深度不可控的动态树 | 慎用 | 成本 = 层数 × 观察者数 |

#### 本项目的账

- **已在用（不自知）**：所有 picking 交互。这是最大的发现——不是"要不要引入"，
  而是"已经在用，得知道它的成本"。
- **可用而未用**：`GodRoot` 的子部件（`GearPart` 等）现在是 `Pickable::IGNORE`，
  靠"点格子"绕过。若将来部件可拾取，`PointerTraversal` 会自动冒泡到 `GodRoot`——
  但 `GodRoot` 上现在没有 `On<PointerClick>`，得先挂。
- **将来的形状**：装备减伤现在在 `tog-core` 纯逻辑里算。若装备实体化
  （`docs/32 §9` 第 4 批），"护甲挡伤害"就是示例的同构版本。

### 13.4 三个示例的共同点

都在解决"多个实体之间怎么建立关系"，但代价模型完全不同：

| 机制 | 代价 | 选错的症状 |
|---|---|---|
| 组合遍历 | O(n²) 显式配对 | 能跑，单位一多就卡 |
| 观察者 | O(1) 事件派发 | 能跑，但漏了生命周期清理 |
| 传播 | O(深度) 冒泡 | 能跑，但触发了三次 |

一句话：**配对用组合，通知用 `Message`，分层拦截用传播。**
三者都不该拿来当"更高级的 for 循环"。

---

## 14. 第七轮补读：picking 三件套（3 个示例，531 行）

`picking/` 是 §0.5 里排第一的缺口，理由是**项目卡牌与棋盘全靠 picking**。
三个示例各管一段：`sprite_picking` 管 2D 命中，`mesh_picking` 管 3D 命中，
`dragdrop_picking` 管拖拽状态机。

### 14.1 三个示例的分工

| 示例 | 行 | 管什么 | 一句话 |
|---|---:|---|---|
| `sprite_picking.rs` | 162 | 2D 精灵 / 图集 | **只在非透明像素上命中**，九个锚点各演示一遍 |
| `mesh_picking.rs` | 197 | 3D 网格 | `MeshPickingPlugin` 不是默认插件；默认所有网格可拾取且遮挡 |
| `dragdrop_picking.rs` | 172 | 拖拽 | 七个拖拽事件，`event.dragged` 与 `event.entity` 是两个实体 |

### 14.2 拖拽是七个事件，分两组

**第一组：target 是拖拽源**

| 事件 | 关键字段 |
|---|---|
| `PointerDragStart` | `button`、`hit` |
| `PointerDrag` | `delta`、`distance` |
| `PointerDragEnd` | `distance` |

**第二组：target 是悬停/落入的实体**

| 事件 | 关键字段 |
|---|---|
| `PointerDragEnter` | `dragged`（源）、`hit` |
| `PointerDragOver` | `dragged`、`hit` |
| `PointerDragDrop` | `dragged`、`dropped`、`hit` |
| `PointerDragLeave` | `dragged` |

源码注释写得很明确（`events.rs:409` "Fires while the target entity is being dragged"
vs `:460` "Fires when a pointer dragging the `dragged` entity enters the target entity"）。

**最易错的一条**：在 `PointerDragEnter` 里，`event.entity` 是**进入的那个实体**（落点），
`event.dragged` 才是**拖拽源**。示例里每个处理函数都要写
`if event.dragged == *button` 就是这个原因——它们挂在落点上，却要判是不是自己那个按钮。

第二组事件**只有指针在实体上时才有**。拖拽经过空白处时，
`PointerDrag` 继续发，`PointerDragOver` 不发——这是两组事件的分工。

### 14.3 为什么每个拖拽观察者都写 `propagate(false)`

拖拽事件的 target 是拖拽源，沿 `PointerTraversal` 一路冒泡到根，再转向 window。
不拦的话，一次拖拽会在 window 上再触发一遍（§13.3 那条"每层都跑"的直接后果）。

示例在 `PointerDragStart` / `PointerDragEnd` / `DragEnter` / `DragOver` / `DragDrop` /
`DragLeave` 上**每一处**都写了 `event.propagate(false)`。这不是随手加的防御，
是"这个拖拽由我独占"的显式声明。

**项目对照**：`sale.rs` 的 `right_drag_start/move/end` 挂在格子上，**没有** `propagate(false)`。
现在没出事，因为 window 上没有 `On<Pointer*>` 观察者。但这和 §13.3 的 `hover_sfx`
是同一类"结构凑巧"——**哪天给 window 或根 UI 挂一个全局拖拽观察者，就会双触发**。

### 14.4 `Pickable::IGNORE` 是"不参与命中"，不是"不可见"

三处用法，同一个意思：

| 场景 | 为什么 IGNORE |
|---|---|
| 按钮里的 `Text`（dragdrop） | 让命中落到父按钮上，而不是文字节点 |
| 地面 / 装饰（mesh） | 不遮挡后面的东西 |
| 项目里角色的三个部件 | **射线穿过去，落到脚下的格子** |

**关键语义：IGNORE 让命中穿透到更远的实体，不是冒泡到父。**
UI 里子节点 IGNORE 后父节点仍能命中，是因为父节点自己也有尺寸；
3D 里部件 IGNORE 后射线继续往前走，打到格子。

这条项目已经踩过并写在 `components/god.rs:178`：

> 网格拾取默认**所有网格都可拾取且遮挡**，于是站在格子上的神会把脚下的格子挡掉
> ——点他身上什么都收不到。

反过来说：**不挂 `Pickable` 不等于不可拾取**。3D 里默认全都能拾取，
要关掉得显式 `Pickable::IGNORE`（或开 `require_markers`）。

### 14.5 泛型观察者工厂

两个示例都用了同一个技巧：**一个函数生成 N 个观察者**。

```rust
fn recolor_on<E: EntityEvent + Debug + Clone + Reflect>(
    color: Color,
) -> impl Fn(On<E>, Query<&mut Sprite>) {
    move |ev, mut sprites| {
        if let Ok(mut sprite) = sprites.get_mut(ev.event_target()) { ... }
    }
}

// 用的时候只写事件类型
.observe(recolor_on::<PointerOver>(CYAN))
.observe(recolor_on::<PointerOut>(BLACK))
```

`update_material_on::<E>(mat)` 同理。这是模式 8「生命周期矩阵」的轻量版：
**事件类型做泛型参数，表现做闭包捕获**，避免写四份几乎一样的函数。

一个细节：用 `ev.event_target()` 而不是 `ev.entity`——泛型 `E: EntityEvent`
没有 `entity` 字段，`event_target()` 是 trait 方法。

### 14.6 `MeshPickingPlugin` 的三件事

1. **不是默认插件**，要显式 `add_plugins(MeshPickingPlugin)`。
2. **默认对所有网格射线检测，且遮挡**。调试友好，但生产环境通常该开
   `MeshPickingSettings::require_markers = true`，变成"挂了 `Pickable` 才参与"。
3. `PointerInteraction` 组件挂在 pointer 实体上，`get_nearest_hit()` 能拿到最近命中
   （示例用它画 gizmo 调试球）。

第 2 条与本项目直接相关：项目**没开** `require_markers`，靠"只给己方格挂 `Pickable`、
给所有角色部件挂 `IGNORE`"来达成同样的效果。两条路都行，但含义不同——
前者是"默认不参与，显式加入"，后者是"默认都参与，逐个排除"。**新增任何 3D 装饰物时，
后者会漏**：忘了挂 `IGNORE` 就会挡掉格子。

### 14.7 本项目的账

| 项 | 现状 | 判断 |
|---|---|---|
| `MeshPickingPlugin` | 已启用（`main.rs:125`） | 对 |
| 己方格 | 挂 `Pickable::default()`（`board_view.rs:71`） | 对 |
| 敌方格 | **不挂**（点不出语义，挂上去只会制造"为什么没反应"） | 对，注释写清了 |
| 角色部件 | 全部 `Pickable::IGNORE`（`god.rs:191/205/220`、`gear.rs:1055`） | 对，注释写清了 |
| 拖拽 `propagate(false)` | **0 处** | 暂时安全，但见 §14.3 |
| 拖拽语义 | 注释已写明"从按下时的目标发出，松手时仍送到这一格" | 对，这是 `PointerDragEnd` 的 target 语义 |

唯一待办：`sale.rs` 的右键拖拽要不要加 `propagate(false)`。
**现在不用加**（没有上层观察者），但要在加 window 级观察者时回头补。

---

## 15. 第八轮补读：资源路径与加载（7 个示例，698 行 + `bevy_asset` 源码）

§0.5 原本把 `asset/` 排第 3、结论是"等有需求"。需求在上一轮自己找上门了：
音效重构后 `cargo run` 有声、双击 exe 静音；在关掉 bevy 自带 audio 之前，
两个插件同时注册 `AudioSource`。两个坑都表现成"加载成功但没声音"，
没有 panic、没有错误日志——这正是值得把源码读到行号的那类问题。

### 15.1 根路径算法：三分支，运行期环境变量优先

`bevy_asset-0.20.1/src/io/file/mod.rs:25–35`（已核实）：

```rust
pub(crate) fn get_base_path() -> PathBuf {
    if let Ok(d) = env::var("BEVY_ASSET_ROOT") { PathBuf::from(d) }
    else if let Ok(d) = env::var("CARGO_MANIFEST_DIR") { PathBuf::from(d) }
    else { env::current_exe().map(|p| p.parent().map(ToOwned::to_owned).unwrap()).unwrap() }
}
```

`AssetPlugin::build`（`lib.rs:352–363`）再 `init_default_source(&self.file_path, ..)`，
所以**最终根 = base_path.join(file_path)**。

这里的 `CARGO_MANIFEST_DIR` 是**运行期** `env::var`，由 Cargo 注入子进程。
`cargo run` 时它指向工程根、`assets/` 找得到；直接跑 exe 时它不存在，
退到 `current_exe().parent()` 即 exe 所在目录——16 个 wav 全 404。
`AssetServer::load` 返回的是 handle，失败在后台发生、不报错。

**这是"能编译、开发期正常、交付即坏"的典型形态**，和禁用组件那次（§12）同类：
症状离根因隔着一整层异步机制。

### 15.2 三条解法与项目选择

| 解法 | 写法 | 适用 | 代价 |
|---|---|---|---|
| 编译期钉根 | `AssetPlugin { file_path: concat!(env!("CARGO_MANIFEST_DIR"), "/assets").to_owned(), .. }` | 开发期直接双击 exe（本项目） | 发布包必须另带 `assets/` |
| 运行期覆盖 | 设 `BEVY_ASSET_ROOT`，代码不动 | 部署/CI 换根 | 要确认进程继承到变量 |
| 内嵌二进制 | `embedded_asset!(app, omit, "x.wav")` + `embedded://crate/x.wav` | 加载屏、小资源、单文件分发 | 二进制变大，改资源要重编译 |

`asset_settings.rs:12` 就是 `AssetPlugin { file_path: "examples/asset/files" }`——
和项目 `paths::asset_dir()` 是同一个口子。项目选编译期钉根，因为 exe 与 assets 在
同一工作区、开发期频繁直接跑；代价是发布包必须自己带 `assets/`。
**将来真做单文件分发时，改的是这一格，不是再写一套路径探测。**

`embedded_asset.rs` 给了另一条路：`embedded_asset!(app, "examples/asset", "files/x.png")`
在编译期把字节塞进二进制，运行时用 `embedded://crate_name/files/x.png` 取。
16 个 wav 是否值得内嵌取决于发布形态，目前没做。

### 15.3 注册时机：source 表只固化一次

`extra_source.rs:19` 与 `custom_asset_reader.rs:43` 都把 `register_asset_source`
写在 `add_plugins(DefaultPlugins)` **之前**。依据：`AssetPlugin::build` 里
`build_sources(watch, false)` 一次性建好 source 表（`lib.rs:372–381`）。
之后再注册，默认源已经建好，新源不生效。

**判据：改默认根 → `AssetPlugin.file_path`；加第二个源 → `register_asset_source`
且必须在 `DefaultPlugins` 之前。** 两条路别混。

### 15.4 重复 loader：`warn` + 静默失效，不是覆盖

- `bevy_audio`：`add_audio_source::<AudioSource>()` + `init_asset_loader::<AudioLoader>()`
  （`bevy_audio/src/lib.rs:99–100`），一个 loader 吃 wav/ogg/mp3；
- `bevy_kira_audio`：`init_asset::<AudioSource>()` + 按 feature 分别挂 `WavLoader` 等
  （`lib.rs:175–188`）。

两边都注册 `AudioSource` 与 `.wav`。Bevy 0.20 的处理不是"后注册覆盖前一个"，
而是**都 push 进 `extension_to_loaders["wav"]` 并打一条 warn**
（`server/loaders.rs:54–67`）：

> Loader must be specified in a .meta file in order to load assets of this type with these extensions.

也就是加载时无法从扩展名唯一决定 loader，需要 `.meta` 点名；没有 meta 就加载不出来。
项目的修法是 `Cargo.toml` 关 bevy `audio` 默认特性（保留 `system_font_discovery` 等必要项），
再挂 `bevy_kira_audio = "0.27"`。**不是调插件顺序，也不是给 16 个 wav 写 meta**——
后者只是把一个配置错误摊成 16 份要维护的配置。

### 15.5 加载的四个小事实

`asset_loading.rs` / `asset_settings.rs` / `generated_assets.rs` / `hot_asset_reloading.rs`：

1. 同路径 `load()` 两次**不会加载两次**，拿同一个 handle；
2. `load_folder()` 返回的 `Handle<LoadedFolder>` **必须持有**，handle drop 则整夹资源跟着卸载；
3. 运行时生成资源两条路：`asset_server.add_async(future)`，或 `Assets::reserve_handle()`
   先拿合法 handle、再 `Assets::insert()` 填值（值晚一帧可用）；
4. `.meta` 必须给 loader 的**所有字段**赋值，`with_settings` 只写差异，但同一路径
   **第一次加载后的设置会被后续 load 忽略**——示例因此故意换文件名副本。

### 15.6 `AssetBarrier` 与它的竞态规避

`multi_asset_sync.rs` 的屏障判据已写在专家包 `advanced§3.1`，本轮逐行读完补一条关键顺序：
`wait_async()` 是**先 `notify.listen()` 拿 listener，再 check count**（113–119 行）。
反过来的写法会在"检查完、listen 之前"最后一个 guard 刚好 drop，然后永远等下去。
任何"条件变量 + 计数"的等待都按这个顺序写。同步路径则是 `run_if(assets_loaded)` +
`barrier.is_ready()`，不必上 async。

### 15.7 剩下 8 个为什么决定不读

> **第九轮更新（2026-12-09）**：下面这张表是第八轮的判断，已被推翻。
> 用户要求"读全部以备不时之需"，这 8 个已逐行精读并提到 A 档，详见 §17。
> 保留原表是为了记录"当时的取舍依据"——读完后的结论是：
> 其中 `alter_sprite`（改 handle vs 改资源）和 `custom_asset`（类型消歧）真有知识增量，
> 其余六条维持"本项目不用"的结论，但理由从"没读"升级为"读过、不适用"。

| 示例 | 第八轮决定不用的理由（第九轮已全部精读） |
|---|---|
| `alter_sprite` | 运行时改 handle vs 改 `Assets<T>` 的语义差别；项目卡面是静态的 |
| `asset_saving` | 写回资源文件，编辑器功能 |
| `processing/asset_processing` | 自定义 Loader / Transformer / Saver，无私有格式 |
| `custom_asset` / `asset_decompression` | 私有与压缩格式，无需求 |
| `hot_asset_reloading` | 开发期便利，需 `file_watcher` feature，项目不开 |
| `repeated_texture` | 纹理重复参数，2D 卡牌不用 |
| `web_asset` | CDN / https source，单机游戏不用 |

### 15.8 结论

这一轮的知识增量不是"会用一个 API"，而是**把静默失效变成可检查的清单**：

1. 看路径：环境变量 → `file_path` → exe 目录；
2. 看 loader：同一扩展名同类型有几个？是不是留了两套插件栈？
3. 看等待：一组资源用 barrier；单资源看递归依赖 + pipeline + 连续帧确认（§14b）。

三条都已写进专家包 `api§14d` / `advanced§3`，下次遇到"没声音、没图"按这个顺序查。

---

## 16. 第九轮：`app/` 11 个——App 装配、运行器与退出（689 行）

> 动机不是需求，是"105 个全部读完"的收尾。这一组不教 ECS 数据流，
> 教的是 **App 这个容器怎么组装、怎么启动、怎么退出**。
> 全部判据已复制进专家包新文件 `app-lifecycle.md`，这里只留结论与对照。

### 16.1 四种骨架与无头运行器

| 写法 | 适用场景 | 坑 |
|---|---|---|
| `App::new().run()`（`empty`） | 最小验证 | 连 `Time` / `AssetServer` 都没有 |
| `+ add_plugins(DefaultPlugins)`（`empty_defaults`） | 正常游戏 | 项目现状 |
| `.disable::<WinitPlugin>()`（`without_winit`） | 不要窗口事件循环 | setup 跑一次就结束，不是持续帧循环 |
| `ScheduleRunnerPlugin::run_once/run_loop(d)`（`headless`） | CI 无头逻辑测试 | 一个进程两个 App 时，第二个必须 `.disable::<LogPlugin>()`——**日志插件全局只能注册一次** |

`custom_loop.rs` 的自定义 runner：`app.finish()` + `app.cleanup()` 是 default runner 替你做的事，
自己接管就必须补，否则插件未就绪 / Startup 不跑；然后自己 `app.update()`、查 `app.should_exit()`。
`AppExit` 实现 `Termination`，可以直接从 `main` 返回。
`return_after_run.rs` 给了一盆冷水：**iOS / Web 上 `App::run()` 永不返回**，窗口事件循环终止后也不能重建——
"回到主函数再开一个窗口"的设计从根上不成立。

### 16.2 设置持久化：这一组最有用的一个

`settings.rs` 的模式可直接搬（未来做设置页 / 存档时）：

```rust
WindowPlugin { exit_condition: ExitCondition::DontExit, .. }  // 拦截默认关闭
SettingsPlugin::new("org.bevy.examples.settings")
#[derive(Resource, SettingsGroup, Reflect, Default)]          // 每个设置组一个 Resource
commands.queue(SaveSettingsDeferred(Duration::from_millis(100)));  // 高频改动防抖
// 关窗时：SaveSettingsSync::IfChanged + write_message(AppExit::Success)
```

关键判据三条：① 想"退出前存盘"就必须 `DontExit` 自己接管关闭；
② 滑杆/音量这类高频改动用 deferred 防抖，不要每帧写盘；
③ 两个 struct 标 `#[settings_group(group = "同名")]` 会合并进 TOML 同一节——
不必把所有设置塞进一个巨型 Resource（符合"一个文件一个功能"）。

### 16.3–16.5 其余

- `plugin_group.rs`：`PluginGroupBuilder::start::<Self>()` 把"总是一起装"的插件打成组；
  条件剔除用装配侧 `.build().disable::<P>()`，**不要**在 `Plugin::build()` 里写 `if`。
- `logs.rs`：每帧跑的系统里用 `info_once!` / `warn_once!` / `once!`，
  它按**调用点**只打一次（`for` 里调十次也只打一次），比手塞 `Local<bool>` 干净。
- `drag_and_drop.rs`：外部文件拖进窗口 = `MessageReader<FileDragAndDrop>`，一行遍历。
- `headless_renderer.rs`（528 行，全组最长）：渲染世界经 channel 回传主世界，
  **固有 1 帧延迟**（示例第 43–53 行自己写明：render 帧末发、主世界下一帧收），
  这是双世界架构的常识不是 bug。示例自己在开头说：**只截一帧图请用 `Screenshot`，别抄这 528 行**。
  真正可复用的只有 `RenderDevice::align_copy_bytes_per_row` 的行对齐处理——
  遇到"从 buffer 拷回的图像比原图宽"时回来查。

### 16.6 与项目的关系

项目目前只用 `DefaultPlugins` + 关闭音频默认特性，没有自定义 runner。
**直接可搬的只有 §16.2 的退出前存盘和 §16.3 的 `info_once!`**；
`headless` 等要做 CI 无头验证时再启用，启用前先确认 `bevy_window` 没被依赖链间接打开。

---

## 17. 第九轮：`asset/` 余 8 个——读写、私有格式、热更、CDN（934 行）

> 第七轮精读了 7 个（§15），第八轮把剩下 8 个标成"决定不读"。
> 第九轮逐一读完，**其中两个真有知识增量，并推翻了 §14d③ 的一句结论**。

### 17.1 `alter_sprite`：handle 和资源是两级

- `sprite.image = asset_server.load(path)` 改的是 **handle** → 只影响这一个实体；
- `images.get_mut(&handle)` 改像素 → **所有引用这个 handle 的实体**一起变；
- 想改像素必须有 CPU 侧数据：`ImageLoaderSettings { asset_usage: RenderAssetUsages::all() }`。
  默认就是 all，但很多项目为省内存改成 `RENDER_WORLD`，那时运行时读 `image.data` 会失败。

**这是本轮最有价值的一条**：将来若做卡面运行时染色、裁剪、动态图标，入口在这里。

### 17.2–17.7 其余六个

| 需求 | 判据 |
|---|---|
| 贴图平铺 (`repeated_texture`) | `load_builder().with_settings(\|s\| s.sampler = Descriptor { address_mode_u/v: Repeat, .. })`；`uv_transform: Affine2` 可缩放/旋转/平移，不只是比例 |
| 写盘 (`asset_saving`) | `save_using_saver(...).await` 放进 `IoTaskPool` 并 `detach()`，别在主线程写磁盘。示例 `images.insert(&handle, default)` 兜底被官方自称 "cursed"，正解是 `load_state` 失败后再插 |
| 私有格式 (`custom_asset`) | `#[derive(Asset)]` + `AssetLoader::{load,extensions}` + `init_asset::<T>().init_asset_loader`；**同一 `.custom` 扩展名挂两个 loader，靠 `Handle<CustomAsset>` vs `Handle<Blob>` 的类型消歧** |
| 压缩格式 (`asset_decompression`) | loader 内 `load_context.load_builder().load_untyped_value_from_reader(path, &mut reader).await` 递归；外层 `ErasedLoadedAsset`，消费时 `.take::<A>()` + `asset_server.add()` |
| 导入加工 (`asset_processing`) | `AssetMode::Processed` + `register_asset_processor::<LoadTransformAndSave<Loader,Transformer,Saver>>()` + `set_default_asset_processor::<..>("cool.ron")`；**加工可以改变资源类型**（`CoolText` → `Text`），需 `asset_processor` feature |
| 热重载 / CDN | `hot_asset_reloading` 要 `file_watcher` feature；`web_asset` 用 `WebAssetPlugin` + `https` feature，`load("https://..")` 直接吃 URL |

### 17.8 推翻 `§14d③` 的绝对化表述

§15.4 / api§14d③ 写的是"两个 loader 抢同扩展名 → warn + 静默失效"。
`custom_asset.rs` 给出了边界条件：

> 同扩展名 + **不同目标 `Handle<T>` 类型** → 类型能消歧，两个 loader 各走各的；
> 同扩展名 + **同目标类型**（音频插件两边都是 `AudioSource`）→ 才需要 `.meta` 点名，才触发 warn。

已同步修正 `api-0.20.md §14d③` 与专家包 `advanced-patterns.md §3.3`，两处不再矛盾。

**取舍**：项目 16 个 wav 继续走 `AssetServer::load`，不写私有格式、不接 CDN、不开 processor。
真正用得上的只有 §17.1 的两级差别和 `RenderAssetUsages`。

---

## 18. 第九轮：`input/` 9 个——11 种设备的 API 映射（296 行）

**没有新的 ECS 模式**，这一组是"遇到某设备去查哪条 API"的映射表，全文在专家包
`advanced-patterns.md §4`。这里只记两条**纠错**和三条易错判据：

1. **纠错一**：旧笔记写 `ReceivedCharacter` —— 0.20 **没有这个类型**。
   字符输入走 `MessageReader<KeyboardInput>`，取 `event.logical_key` 的 `Key::Character(s)`，
   并且**先 `event.state.is_pressed()` 过滤**，否则松开键也会进来（`char_input_events.rs`）。
2. **纠错二**：`MouseButtonInput` / `MouseMotion` / `MouseWheel` / `KeyboardInput` 在 0.20
   都是 **Message**，读者是 `MessageReader`（不是 `EventReader`）。
3. `just_pressed` 是"当前帧"语义——两个系统各调一次**不会**各触发一次；
   读的是同一份资源/消息，想"触发两次"就发两条消息。
4. 手柄四类事件按"连续量 vs 越过阈值"分：`GamepadButtonChangedEvent` 是连续按压力度，
   `GamepadButtonStateChangedEvent` 才在越过 `GamepadSettings` 阈值时发；
   一般业务读 `Query<(Entity, &Gamepad)>` 的 `just_pressed` / `get()` 就够（手柄是实体上的组件）。
5. `AccumulatedMouseMotion/Scroll` 是"这一帧累计位移"，与逐条 `MouseMotion` 事件不同用途；
   `PinchGesture` / `RotationGesture` / `DoubleTapGesture` **只在 macOS 触发**，跨平台要降级。

**与项目的关系**：卡牌拖拽靠 picking，不走鼠标原始事件；
设置页若加键盘快捷键，`keyboard_modifiers.rs` 的 `any_pressed([ShiftLeft, ShiftRight])`
（左右修饰键都要列）是可直接抄的一行。

---

## 19. 第九轮：`ecs/dynamic` 与 `hotpatching_systems`——组件本质是 id（471 行）

`dynamic.rs`（377 行）用 `unsafe` 在**运行期**造组件、塞实体、查询、注册事件和观察者。
核心结论不是"以后可能用"，而是**底层机制的直接证据**：

> ECS 里的"类型"本质是 `ComponentId`，Rust 类型只是编译期给的名字。

| 能力 | API |
|---|---|
| 运行期造组件 | `register_component_with_descriptor(unsafe { ComponentDescriptor::new_with_layout(..) })` → `ComponentId`；调用者保证 `Send + Sync` 与布局正确 |
| 塞组件 | `entity_mut(e).insert_by_ids(&ids, owning_ptrs)`；数据生命周期必须长于指针 |
| 动态查询 | `QueryBuilder::<FilteredEntityMut>::new(..)` → `ref_id` / `mut_id` / `with_id` / `optional` / `or` → `build()`；读结果 `entity.access().try_iter_access()` |
| 动态事件 | 给事件注册 ZST `ComponentId` → `EventKey::new(id)` → `Observer::with_dynamic_runner(runner).with_event_key(key)` → `world.trigger_dynamic(..)`，**不需要 Rust 事件类型** |

这条同时解释了三个此前分散的结论：为什么 `Query` 能编译期算权限（签名就是 id 集合）、
为什么禁用组件 = 换原型、为什么观察者能运行期注册。已写入专家包 `engine-internals.md §4d`。

`hotpatching_systems.rs` 依赖 **dioxus CLI** + `hotpatching` feature，
`dx serve --hot-patch` 下系统函数体可热替换，普通函数包 `bevy::app::hotpatch::call(|| ..)`。
不是 Bevy 自带能力，项目不引。

**取舍**：项目全部事件用 `#[derive(Event/EntityEvent)]` 静态定义就够了，不引 `unsafe` 动态组件。

---

## 20. 第九轮：`directional_navigation`——焦点导航三件套（493 行）

键盘 / 手柄在菜单里跳，0.20 拆成三件独立的事：

| 部件 | 作用 |
|---|---|
| `InputFocus` 资源 | 当前焦点实体 `get()`；`InputFocusVisible(bool)` 控制焦点框要不要画 |
| `AutoDirectionalNavigation` 组件 | 挂按钮上就按**屏幕位置**自动算八方向邻居，不用手写 up/down 的实体 id |
| `AutoDirectionalNavigator` 系统参数 | `PreUpdate` 里 `.navigate(CompassOctant)` 推进 |

装配要点：
- `AutoNavigationConfig { min_alignment_factor, max_search_distance, prefer_aligned }`
  是"为什么它没跳到我认为最近的那个按钮"的答案——先后查垂直重叠比例、最大距离、对齐偏好；
- `AutoFocus` 组件设初始焦点；`TabIndex(0)` 使点击也能设焦点；
- **采集和推进都在 `PreUpdate` 且 `.chain()`**，放 `Update` 会晚一帧；
- 焦点高亮用 `run_if(|f: Res<InputFocus>| f.is_changed())`，别每帧全量刷色；
- 手柄/键盘"确认键"示例手工构造 `commands.trigger(PointerClick { entity: focused, pointer, button: Primary, hit: HitData { camera: Entity::PLACEHOLDER, .. }, .. })`——
  这样按钮的 `On<PointerClick>` 观察者不用写两套；观察者里调 `click.propagate(false)` 停冒泡。

**取舍**：项目卡牌拖拽已有 picking；焦点导航只在"设置页 / 纯键盘操作"需求出现时启用。
示例里的 `bsn!` 写法 0.20 刚大改语法，沿用 `ChildOf` / `children![]`，不引入。
判据已写入专家包 `ui-and-picking.md §5d`。

---

## 20.1 第九轮小结：105/105 全部逐行读完

- **读的粒度**：本轮 31 个文件、3427 行全部逐行读完（不是扫注释）；
  累计 105 个示例、约 21579 行。
- **三档结果**：A 97 / B 8 / C 0。B 档 8 个是"读完判定不用"的，理由写死在
  专家包 `advanced-patterns.md §5`，不会下轮又被当漏洞补一遍。
- **两处纠错**：`ReceivedCharacter` 不存在（§18）、§14d③ 的 loader 冲突有类型消歧边界（§17.8）。
- **一个机制增量**：`dynamic.rs` 把"组件/事件是 id 而非 Rust 类型"钉成源码级事实（§19）。
- **一张新映射表**：11 种输入设备该用哪个 API，查 `advanced-patterns.md §4`。
- **一份新专家包文档**：`app-lifecycle.md`（App 装配与退出），并把入口写进 `SKILL.md` 触发条件。

**没变成项目代码改动**——这一轮是给"以备不时之需"补课，
既有行为与质量闸门不受影响；本轮仍按惯例跑 `fmt/test/clippy` 全量闸门再提交。

---

## 附：源码副本

`.bevy-examples/` 下 105 个文件、18152 行（第一轮 54、第二轮 51），按 `目录_文件名.rs` 命名
（`showcase_breakout.rs`、`ecs_contiguous_query.rs` 等）。它们是**只读参考**，
不参与构建；`.gitignore` 已排除。要复查某条结论，直接读对应文件。
**覆盖到哪一档，查 §0 的表，别按"读过"理解。**

对照口径：官网 `bevy.org/examples/` 列 **289** 个案例，`v0.20.1` 的 `Cargo.toml` 注册
**438** 个，其中 149 个官网没列（含 30 个 `ecs/`）。**要读全，必须去 GitHub 拉源码。**
