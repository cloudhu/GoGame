# 万神黄昏 / Twilight of Pantheons

公版神话 Roguelite 自走棋。Bevy ECS + 低模 3D + Shader。

- **游戏类型**：单机 PVE Roguelite（哈迪斯式房间推进）+ 回合制自走棋 + 局外元成长
- **单局时长**：20–35 分钟 / 15 个房间 / 3 幕
- **核心机制**：词条触发拓扑驱动 999 级养成、6 基础件 → 定向铸造 → T1–T5 淬炼、局内局外双螺旋
- **引擎**：Bevy 0.20.1（Rust，edition 2024），ECS 架构
- **美术**：基础几何体拼装低模 + Bloom 辉光；Shader 阶段待接

---

## 快速开始

```bash
cargo run                          # 启动原型（8×8 双半场棋盘 + 河界 + 6 尊神祇 + HUD + 卡牌商店）
cargo test --workspace             # 56 项单测（规则 32 / 配置契约 10 / 棋盘几何与卡牌 14），0.00s
cargo run --release -p tog-sim     # 八流派千局模拟，约 40s，结论见 docs/14
```

操作：

| 键 | 作用 |
|---|---|
| `1`–`6` | 选择神祇 |
| `+` / `-` | 调整等级 ±50 |
| `Tab` | 跳到下一质变节点 |
| `空格` | 开战 / 继续 |
| `B` | 开关卡牌商店（也可点右下角按钮） |
| `F` | 刷新商店候选（1 点体力） |
| `A` | 买第一张买得起的卡（或直接点卡） |

画面会自动按队伍战力挑一间 `need` 最接近的房——调高等级会真的换成更强的敌人。
体力 8/12 起手，每打完一场（离开结算）恢复 3 点，上限 12。

棋盘是 **8 列 × 8 行、每方 32 格**，中间一条河界（楚河汉界）。红方（己方）在下半场，
蓝方（敌方）在上半场；**整备阶段谁也不越界，开战后双方前沿一起推进到河岸**——
敌方不是"本来就在那儿"，是打过来的。手牌只显示实际持有的卡，超过 760px 宽自动折叠。

视觉验证（可复现）：

```bash
TOG_DEMO_LEVELS=1 TOG_CAPTURE="screenshots/ui_ready.png" TOG_CAPTURE_DELAY=3.0 cargo run
TOG_SHOP=1 TOG_DEMO_HAND=5 TOG_CAPTURE="screenshots/ui_shop.png" TOG_CAPTURE_DELAY=3.0 cargo run
TOG_DEMO_HAND=8 TOG_CAPTURE="screenshots/ui_hand8.png" TOG_CAPTURE_DELAY=3.0 cargo run
TOG_DEMO_LEVELS=1 TOG_AUTOBATTLE=1 TOG_CAPTURE="screenshots/ui_battle.png" TOG_CAPTURE_DELAY=1.4 cargo run
TOG_DEMO_LEVELS=1 TOG_AUTOBATTLE=1 TOG_AUTOFLOW=1 TOG_CAPTURE="screenshots/ui_round2.png" TOG_CAPTURE_DELAY=7 cargo run
```

开发期开关：`TOG_DEMO_LEVELS`（摆到各质变节点）/ `TOG_CAPTURE` + `TOG_CAPTURE_DELAY`
（延时截图，字体库建好前拍会拍到空面板）/ `TOG_AUTOBATTLE`（跳过整备直接开战）/
`TOG_AUTOFLOW`（结算页停 2.5 秒自动回整备）/ `TOG_SHOP`（启动即展开商店）/
`TOG_DEMO_HAND=n`（直接塞 n 张手牌，用来看折叠态——买到 8 张要按 7 次 A，截图验证不了）。

## 工程结构

```
config/*.ron         数据（唯一真理源）
crates/tog-config/   配置解析 + 跨文件校验 → 转成规则类型
crates/tog-core/     规则真值层，零外部依赖（等级曲线、确定性战斗）
crates/tog-game/     Bevy 表现层（棋盘、HUD、卡牌商店、状态机、视觉、Bloom）
tools/sim/           八流派千局模拟器（workspace 成员，与实机共用同一份战斗代码）
```

**依赖方向单向**：`tog-game` / `tog-sim` → `tog-config` → `tog-core`。规则层不知道 Bevy 存在，
因此模拟与实机不会出现两套逻辑。详见 [13 · 原型实现说明](docs/13-原型实现说明.md)。

---

## 文档索引

| # | 文档 | 读者 | 内容 |
|---|---|---|---|
| 00 | [设计总纲](docs/00-设计总纲.md) | 全员 | 术语表、设计支柱、三处统一裁决、设计演进记录 |
| 01 | [单局循环与房间](docs/01-单局循环与房间.md) | 策划 / 程序 | 三层循环、15 房推进图、6 类房间、整备点规则 |
| 02 | [回合制战斗](docs/02-回合制战斗.md) | 策划 / 程序 | 回合四阶段、战斗公式、九宫阵位、胜负判定 |
| 03 | [等级与词条](docs/03-等级与词条.md) | 策划 / 程序 | 999 级曲线、5 个质变节点、6 词条、3 种触发拓扑 |
| 04 | [装备系统](docs/04-装备系统.md) | 策划 / 程序 | 6 基础件、20 成装、T1–T5、三槽共鸣、备战衔接 |
| 05 | [经济与局外成长](docs/05-经济与局外成长.md) | 策划 / 程序 | 香火/神格/淬炼石、Façade-Sink、天赋树（只给选项） |
| 06 | [数值总表](docs/06-数值总表.md) | 策划 / 平衡 | 全部公式、15 房配平表、曲线锚点、调参拨杆 |
| 07 | [Bevy 工程规格](docs/07-Bevy工程规格.md) | 程序 | 插件划分、组件定义、SystemSet、存档、Shader 参数 |
| 08 | [验证契约与风险](docs/08-验证契约与风险.md) | 全员 | 采纳门槛、四类信号、12 条风险登记簿、探针计划 |
| 09 | [模拟报告](docs/09-模拟报告.md) | **全员必读** | 千局模拟结果：三流派 0% 通关、根因、修正方案与验证数据 |
| 10 | [阵营与流派](docs/10-阵营与流派.md) | 策划 / 程序 | 万象棋 9 套流派谱系、6 个乘法维、8 阵营专属机制、8 套流派、三层共鸣 |
| 11 | [成型率模拟报告](docs/11-成型率模拟报告.md) | **全员必读** | 8 流派抽卡实测：「池稀释」假说被推翻，真问题是成型率过高 |
| 12 | [八流派模拟报告](docs/12-八流派模拟报告.md) | **全员必读** | 战斗层实测：八条引擎、等战力标定、定案配平表、溢出重定向与霜蚀上限被证实、胜负阈值化是配平死结 |
| 13 | [原型实现说明](docs/13-原型实现说明.md) | 程序 | 落地事实：架构决策、Bevy 0.20 实测 API 变更、配置勘误、已知问题 I1–I8 |
| 14 | [血量维度模拟报告](docs/14-血量维度模拟报告.md) | **全员必读** | 真战斗重跑八流派：阶跃展宽 20 倍但未根治；**集中度才是主序参量**，碾压/溢出重定向双双被证伪 |
| — | **[数值速查页](docs/数值速查.html)** | 全员 | 单页速查 + 战力计算器（输入等级/装备阶，实时算出能打通哪一房） |

## 配置数据（可直接喂给 Bevy）

| 文件 | 内容 | 条目数 |
|---|---|---|
| [config/factions.ron](config/factions.ron) | **v2.1 权威源**：8 阵营 + 11 词条 + 8 流派 + 锁定 + 掉落节奏 + 12 组共鸣 | 8 / 11 / 8 |
| [config/tags.ron](config/tags.ron) | v1（归档）：6 词条 + 6×6 神系软矩阵 + 3 套流派装配 | 6 / 36 / 3 |
| [config/equipment.ron](config/equipment.ron) | 6 基础件 + 20 成装 + T1–T5 倍率表 | 26 / 5 |
| [config/grades.ron](config/grades.ron) | 等级倍率分段 + 5 质变节点 + XP 曲线 | — |
| [config/rooms.ron](config/rooms.ron) | 6 房间类型 + 15 房推进图 + 房间池权重 | 6 / 15 |
| [config/enemies.ron](config/enemies.ron) | 敌人战力公式 + 3 幕敌人词条 + 3 Boss | — |
| [config/economy.ron](config/economy.ron) | 香火/神格/淬炼石投放回收表 | — |
| [config/meta.ron](config/meta.ron) | 局外天赋树（32 节点，只解锁选项） | 32 |

## 工具

| 文件 | 用途 |
|---|---|
| [tools/verify_config.py](tools/verify_config.py) | RON 括号/引号粗检 + 数值锚点校验 + 敌人曲线单调性检查 |
| [tools/verify_factions.py](tools/verify_factions.py) | 阵营配置结构校验：乘法维唯一性、字段集合一致性、引用完整性、权重合计 |
| [tools/sim/src/main.rs](tools/sim/src/main.rs) | **八流派千局模拟器**（战斗层 v3：真战斗判定 / 11 词条 / 8 引擎 / 标定线裁决 / 难度扫描 / 碾压敏感度） |
| [tools/sim2/src/main.rs](tools/sim2/src/main.rs) | **八流派成型率模拟器**（抽卡层，含 8×8 矩阵与参数扫描） |

```bash
python tools/verify_config.py      # 配置校验，退出码 0 = 通过
python tools/verify_factions.py    # 阵营结构校验（括号检查查不出的那类错误）

cd tools/sim2                      # 成型率：8 流派 × 8 阵营矩阵 + 掉落参数扫描
rustc -O src/main.rs -o sim2.exe && ./sim2.exe

# 战斗层：八流派千局模拟（含标定线裁决、难度扫描、碾压敏感度）
cargo run --release -p tog-sim        # 默认追踪「化身千相」
cargo run --release -p tog-sim -- 2   # 传流派序号 0..7 可换追踪对象
```

**每次改动 `.ron` 或文档里的公式后必须跑配置校验。** 它会抓出三类错误：括号失衡、倍率锚点漂移、敌人曲线倒挂。

> ⚠️ **`docs/06` 的配平表已被模拟证伪。** 原参数下三流派终局胜率均为 0%，100% 死在第 8 房。改数值前先读 [模拟报告](docs/09-模拟报告.md)。
>
> ⚠️ **八流派配平目前无解，且不是数值问题。** 血量维度上线后，胜负的主序参量变成了
> 「主C等级 / 全队均级」——七支流派严格单调，比值（PV/需求）反而乱序。
> 全局难度总闸只能平移、压不平 100pp 极差，调碾压倍率与溢出重定向均无效。
> 改规则前先读 [血量维度模拟报告](docs/14-血量维度模拟报告.md)。
>
> ⚠️ **`docs/10 §6` 的"池稀释"判断也已被证伪。** 实测成型率 70–88%，真问题是**太容易**。推荐参数 11 次掉落 / 三选一，见 [成型率报告](docs/11-成型率模拟报告.md)。
>
> ⚠️ **八套流派的通关率一个都没验证过**，只有成型率有数据。战斗层未接 v2 流派。

## 阅读路径

- **新加入的程序**：00 → 07 → 02 → 配置文件
- **新加入的策划**：00 → 01 → 03 → 04 → 06
- **主程评审**：00（三处裁决）→ 07（工程约束）→ 08（风险登记簿）
- **只想改数值**：06（拨杆表）+ 对应 `.ron`

## 三条不可动的红线

1. **整备点每回合只有 1 点**。任何"顺手就能做"的第二操作，都会把游戏从自走棋推成微操 RPG。
2. **局外天赋只解锁选项，不给数值**。天赋里出现"攻击 +10%"，Roguelite 的公平开局即失效。
3. **战力 = 基础 × 等级倍率（乘法）+ 装备固定值（加法）**。两个乘区同时存在会产生指数爆炸，第 500 级就崩。
