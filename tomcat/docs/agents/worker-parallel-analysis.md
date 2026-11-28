# Worker 并行为什么比串行慢：数据与分析

2026-11-28。材料来自 [worker-field-trials.md](worker-field-trials.md) 的配对试跑、各会话 transcript、7 个开源 Agent 的源码和公开研究。标了“估算”的数字是推算，其余都是实测。

## 结论

这两道题各只有一对完成样本。导出题并行多花 24:43，2A 多花 15:57。导出题派工前和合并后的工作合计约 33 分钟，比串行做完整题还长；2A 则主要等后端 Worker 和合并后验收。这说明这次拆法没有省时间，不说明所有编码任务并行都更慢。决定：删掉计划级并行，Worker 只在用户明确要求时去后台做互不相关的事，把力气花在提升主 Agent 速度上。

## 1. 配对结果：导出、2A 各一对，另列 1A 的三次历史对照

| 任务 | 并行墙钟 | 串行墙钟 | 墙钟比 | token 比（未命中输入 + 输出） |
|---|---:|---:|---:|---:|
| 会话导出 Markdown | 50:39 | 25:57 | 1.95 | 1.22 |
| 2A 私有 runtime profile | 36:31 | 20:34 | 1.78 | 1.52 |
| 1A（冷构建一对） | 72:14 | 37:10 | 1.94 | 1.47 |
| 1A（第二对） | 68:35 | 42:08 | 1.63 | 1.78 |
| 1A（最新一对） | 74:13 | 50:05 | 1.48 | 1.75 |

每对用同一份冻结计划、同一模型和推理强度。前两题从点击 Build 计到 `plan.complete`；1A 的计时口径见 [worker-field-trials.md](worker-field-trials.md) 各节，三对不能跨候选比较。

## 2. 时间去哪了

```
导出 Markdown（1 格 = 1 分钟）
              0         10        20        30        40        50
串行
  写代码      ============
  测试                    ==========  (后台跑，期间修小问题)
  验收                              ====  = 26
并行
  写共享契约  ====
  干等冷编译      ===========  (契约要先编译通过才能派工)
  Worker                     ==================  (慢的那个；含又一次冷编译 11)
  合并联调                                     =======
  验收修bug                                           ===========  = 51

2A（1 格 = 1 分钟）
              0         10        20        30
串行
  全部        =====================  = 21
并行
  后端Worker   =====================  <- 只干一半活，却和串行全程一样长
  前端Worker   =========  (9 分钟干完，之后闲着)
  验收修bug                         ===============  = 37
```

```
并行墙钟 = 派工前（只能串行） + 最慢的 Worker + 合并后验收（只能串行）
导出：就算 Worker 用 0 分钟，4 + 11 + 0 + 7 + 11 = 33，仍然大于串行全程 26
```

串行导出在 1:01 把冷编译放到后台，9:45 编译完，这段时间它一直在写代码。并行时父 Agent 在派工前对着同样的冷编译干等了 10 分钟，Serve Worker 在自己的 worktree 里又冷编译了 11 分钟。

### 每个会话的时间构成

| 会话 | 墙钟 | 模型生成 | 工具执行 | 其中等后台任务 | 轮次 | 只发 1 个工具调用的轮次 |
|---|---:|---:|---:|---:|---:|---:|
| 2A 串行 | 20.6 | 15.9 | 4.9 | 0.6 | 60 | 20（33%） |
| 导出串行 | 25.9 | 15.3 | 10.9 | 8.6 | 63 | 23（36%） |
| 2A 并行的父 Agent | 36.5 | 12.3 | 9.7 | 8.1 | 66 | 32（48%） |
| 导出并行的父 Agent | 50.7 | 14.6 | 20.0 | 19.0 | 66 | 30（45%） |
| 2A 后端 Worker | 20.5 | 14.1 | 6.3 | 4.5 | 74 | 56（75%） |
| 2A 前端 Worker | 8.7 | 6.5 | 1.7 | 1.1 | 25 | 9（36%） |

单位是分钟。模型生成指从上一条工具结果或消息到模型回复完成的时间；墙钟减去前两列，剩下的是父 Agent 结束回合、空等 Worker 报告的时间。

- **串行的瓶颈是模型生成。** 两题串行都有约 15 分钟花在模型生成上（约 60 轮，每轮约 15 秒）。工具执行只占 5–11 分钟，大头是等测试。
- **单工具轮不等于只做一件事。** 后端 Worker 前两轮就会成批调用。第 2 轮的一次 `search_files` 卡了 43.9 秒，之后改用批量 `read(paths=[…])` 和复合 Bash：30 个单 Bash 轮中，27 个用 `;` 或 `&&` 串了多条命令。真正占时间的是大文件生成、定位和准备离线 Go 依赖缓存；不能把 74 轮简单归咎于不会并发。

## 3. 原因

### 3.1 天生的，换谁做都一样

**阿姆达尔定律：只能串行的那部分，决定了并行最快能有多快。**

```
一件活 = 只能一个人做的部分 S + 能分给多人的部分 P

1 个人：  [ S 只能串行 ][ P 能拆开的部分          ]
2 个人：  [ S 只能串行 ][ P/2       ]
无数人：  [ S 只能串行 ]

人再多，也快不过 S。
```

在 Worker 模式下，S 包括写共享契约、等它编译、提交、合并和合并后验收。导出题的 S 是 33 分钟，比串行做完整件事还长。

**契约必须先做完并提交。** 契约指两个 Worker 共同依赖的接口，例如导出题里 Rust 服务端和 VS Code 扩展共用的 `export_session` 协议类型。

```
并行：  写共享接口 -> 等编译通过 -> git commit -> 才能派 Worker
                                        |
                                        +-> Worker 的 worktree 从这个提交开始，
                                            看不到没提交的改动

串行：  写共享接口 -> 接着写两边的代码（编译丢到后台跑）
```

**串行 Agent 本来就在并行。** 它一轮发多个工具调用，编译和测试放到后台，边跑边写。导出题里真正用于思考和写代码的时间只有约 12 分钟，拆给两个 Worker 最多省 6 分钟，却要多付 15 分钟以上的固定开销。

**上下文没法拆开共享。** 每个 Worker 都要重新读一遍代码，父 Agent 合并后还得再读一遍才能验收，所以 token 是串行的 1.2–1.8 倍。合并后父 Agent 还在改代码：2A 改了 e2e 用例和 `runtime-machines.ts` 等 4 个视图文件，导出改了 `connection_test.rs` 和 `hostE2eScenario.ts`。

### 3.2 工程问题，可以修

- **Worker 拿到的是缩水版提示词。**
  - `worker.rs` 给 Worker 的系统提示词只有 `worker.txt` 加任务单，约 2 KB。
  - 主 Agent 那套里的并行工具调用规则、后台任务用法、AGENTS.md 项目规则、技能清单，Worker 都没有。
  - 缺少执行指导是可修的次因，不是后端慢的主因。前端 Worker 用的是同一份提示词，单调用轮仅占 36%；本次没有单独控制提示词变量。
- **worktree 每次冷编译。** 新 worktree 没有 Rust 的 `target/` 缓存，导出题的 Serve Worker 冷编译了约 11 分钟。
- **门槛靠模型估时，估不准。** 门槛要求“至少两块、每块 20 分钟以上”，可两题整个串行做完也才 20–26 分钟，结果都被判成该并行。
- **2A 串行的 24 次搜索合计约 3.3 分钟（全程 16%）。** 没有 `rg` 时，Rust 遍历器对每个目录项重新展开路径、解析真实路径并编译 deny glob。列文件不读正文也用了 16.7 秒，是区分路径开销和内容读取的关键对照。整改计划记录的 7 条慢查询：原兜底 9–49 秒；独立 `rg` 对照 19–32 毫秒，单线程 24–97 毫秒。这是查询对照，不是新 Build 成绩。
  - 其次，遍历本身不检查时间预算，且先打开文件嗅探二进制、后按 glob 过滤，再次打开读正文。已存在的目录并非都从仓库根开始；传入**不存在**的 `server/internal/telemetry` 才误扫上一级 `server/internal` 的 1910 个文件。
- **只更新 todo 状态的回合。** 2A 串行有 7 轮只调用了 `update_plan`，约 1 分钟，导出串行有 3 轮。执行提示要求“改状态 BEFORE 干活”，模型于是把它单独发一轮。
- **最多 3 个 in_progress 的上限从没撞到过。** 两次串行触发次数都是 0，拆掉它不会让这两题变快，但它是一条多余的规则。

### 候选的七条慢查询回放（不是完整 Build）

从旧串行 transcript 按 `stats.elapsedMs` 选取最慢七条，保留原顺序和参数。旧工具列是当时自报耗时；历史 debug 是单次工具调用墙钟；独立 `rg` 是另起进程的墙钟（文件枚举用 `rg --files -g`），不含 Tomcat 权限、分页或结果处理，也不是 Tomcat Tier1。最新一列是在现存历史 Multica 工作树上，用整改后的 release 二进制、空 PATH、默认 10 秒预算顺序回放三轮的墙钟中位数；不包含编译时间。

| 查询（缩写） | 旧工具 / 秒 | 历史 debug / 秒 | 独立 rg / 毫秒 | 本轮 release 中位 / 毫秒 | release 扫描数 |
|---|---:|---:|---:|---:|---:|
| `server` / `lumberjack` | 49.004 | 0.718 | 41 | 97.212 | 2 |
| 不存在的 `server/internal/telemetry` | 29.085（误扫父目录） | 0.001（报错） | 19（退出 2） | 0.344（预期报错） | — |
| `server` / SQL 方法 | 18.657 | 10.076（超时截断） | 777 | 546.258 | 4131 |
| 列 `**/*telemetry*.go` | 16.569 | 1.504 | 29 | 51.161 | 11 |
| handler / profile 调用 | 14.775 | 3.699 | 45 | 77.655 | 590 |
| packages / 机器查找 | 14.206 | 6.668 | 154 | 271.178 | 2368 |
| packages / profile 或 sync | 11.233 | 0.620 | 70（无匹配） | 54.470 | 18 |

**release 的六条有效查询中位数均低于 1 秒，但不是每次都低于 1 秒。** SQL 三次为 1347.573、546.258、440.018 毫秒。三轮扫描数和告警一致：六条均为 Tier2、`truncated=false`，没有分页截断或耗尽时间预算；机器查找仍提示不返回前后文。第 2 条直接报目录不存在，不计作成功搜索。回放没有保存逐条命中明细，不据此宣称和 `rg` 完全等价。历史 debug 有四条超过 1 秒，SQL 触及预算，不能按搜完计算。不同源码、缓存和系统负载未控制，不能将全部差异归因于编译优化，也不外推整题 Build 时间。

复核材料：原参数、历史 debug 和裸 `rg` 数据在 `/private/tmp/tomcat-2a-single.wd9Uh7/{queries,fallback,rg}.json`；早先记录的 `rg` 19–32 毫秒、单线程 24–97 毫秒是另一轮汇总。release 用 Tomcat `6debc279` 加未提交整改，测试进程调用 `DefaultPrimitiveExecutor::search_files`；被搜目录 `/private/tmp/tw-vf4hGP/repos/profile` 是 Multica `66d61243` 的现存工作树，不保证内容与最初试验逐字节相同。`/private/tmp/tomcat-review-release.0PW2Xl/final/` 保存 `candidate.diff`、原参数以及三轮 `fallback.json`（后两轮在 `run2/`、`run3/`）。

### 新候选：同环境 2A 串行复测

| 指标 | 旧串行 | 新串行 |
|---|---:|---:|
| Build 点击到 `plan.complete` | 20:34.003 | **22:43.435** |
| `search_files` 次数 | 24 | 44（40 次外部工具，4 次兜底） |
| 搜索累计：相邻事件间隔 | 197.669 秒 | **9.993 秒** |
| 搜索累计：工具自报 `elapsedMs` | 195.814 秒 | **6.217 秒** |
| 未命中输入＋输出 | 826,181 | 1,002,701 |
| 独立判分：Go 顶层 / Chromium | 24 / 2，0 跳过 | 22 / 2，0 跳过 |

搜索时间明显减少，但**整题反而慢了 2:09.432（10.5%）**。这不是同一串模型调用的重放：新样本搜索次数更多、未命中输入加输出也更多。只凭这两次不能把净差归因于某个模型回合或某个改动。Go 数量是各自实现的测试数，不是覆盖率比较。

- 同一份冻结计划 `daf139df…`、同一业务准备提交 `66d61243…`、同一 Sol/high，真实 VS Code 1.106.0 单击 Build；两次都没有派 Worker。新臂准备至点击 2:09.327，独立判分（Go 57.4 秒、浏览器 37.8 秒）与预热、清理不计入 Build。判分对象是有 30 项改动的工作树，不是基线提交。
- 源码基线 `ef65273f` 加工作树修改；新 CLI `82734c22…`，新 VSIX `ac4c0055…`。`/private/tmp/tomcat-2a-single.wd9Uh7/` 含两个完整摘要（`spec.json`）、源码差异、`facts.json`、`summary.json`、逐次搜索时间和观察器退出回执。独立 HOME `/private/tmp/tw-oVZp7Z/` 含 `evidence/`、`profile-receipts/`，父会话 `1795872175593_2ee37b05bdf6e96b`。驱动退出 0；私有 PG 和 Serve 已停，临时凭据已删。可选后端 Worker 单跑未执行。

**工程验收。** macOS 上 `cargo fmt`、全目标 Clippy、扩展 lint、wire 与版本检查通过；最终 Rust 库单测 3588 过、7 忽略，7 个受影响的集成测试目标共 34 过、1 忽略；扩展核心 978 过、GUI 930 过。首次全库有两处失败：新增 Google 模型后的向导断言、平台判断放错层；修正后全库重跑通过。上表是修正前已锁定的 CLI/VSIX 成绩，没有用最终测试耗时代替 Build。技能目录已与 `5ce649bb` 比对，Rust 加载测试通过；可选 Python 校验因环境和离线缓存都缺 PyYAML，未运行成功。未在日常环境安装、未重启共享服务、未推送。

## 4. 全修好能不能赢（估算）

把冷编译、派工前干等和 Worker 提示词都修好：

- 导出约 4 + 1 + 10 + 4 + 11 ≈ 30 分钟，串行 26 分钟。
- 2A 约 1 + 12 + 8–14 ≈ 21–27 分钟，串行 21 分钟。

最好也就打平。只有串行要一两个小时以上、又能切得很干净的大任务才可能赢，而规划时模型判断不出哪些任务属于这种。

## 5. 同类 Agent 怎么做（读源码）

| Agent | 子 Agent 写代码的方式 | 会不会自动把计划拆给并行 Worker |
|---|---|---|
| Codex | 能写；提示词写明用户没明确要求就别派，还提醒下一步就要用的结果别外包（`multi_agents_spec.rs:738-744`）；结果以文本交回父 Agent 审，没有自动合并 | 不会 |
| OpenCode | 后台子会话，和父共用目录；提示“只用于独立工作、别碰同一批文件”（`subagent.ts:24,61`） | 不会 |
| Cline | `spawn_agent` 和父共用目录，父 Agent 等结果 | 不会 |
| Continue | beta 子 Agent 在同一进程、共用目录，父 Agent 等结果 | 不会 |
| VS Code | `runSubagent` 同步执行、共用目录；worktree 里的后台会话由用户手动开 | 不会 |
| Hermes | `delegate_task` 默认共用目录，文档提醒并行改代码会冲突，worktree 隔离要手动开启 | 不会 |
| pi | 核心没有子 Agent，只提供示例扩展 | 不会 |
| Tomcat（改前） | 规划时自动分组，用 worktree 隔离并自动合并 | 会 |

它们都把重心放在单个 Agent 回合内的并行工具调用上（例如 pi 默认 `toolExecution = "parallel"`，见 `agent.ts:261`），共用目录的子 Agent 基本只用来同步执行或做只读调研。

## 6. 研究

- [Anthropic：多 Agent 研究系统](https://www.anthropic.com/engineering/multi-agent-research-system)：研究类任务效果提升 90%，token 约为聊天的 15 倍；原文说大多数编码任务真正能并行的部分比研究少。
- [Claude：什么时候该用多 Agent](https://claude.com/resources/articles/building-multi-agent-systems-when-and-how-to-use-them)：多 Agent 的总耗时常常比单 Agent 更长，并行换来的是更全面，不是更快。
- [Cognition：Don't Build Multi-Agents](https://cognition.ai/blog/dont-build-multi-agents)：并行写代码的 Agent 各自做隐含决定，容易互相冲突，写代码这件事应该只让一个 Agent 来做。
- [Google：Towards a Science of Scaling Agent Systems](https://arxiv.org/abs/2512.08296)：能拆开的任务提升 81%，有先后依赖的任务下降 39%–70%。
- [When Are Parallel Subagents Effective for Coding?](https://arxiv.org/abs/2611.33893)：只有模块能单独测试时，并行版才在前期领先；需要端到端测试的项目里并行不领先，成本是 2.6–3.8 倍。
- [Language Model Teams as Distributed Systems](https://arxiv.org/abs/2603.12229)：阿姆达尔定律同样适用，任务预先分好的团队，中位加速只有 1.36 倍。
- [MAST：Why Do Multi-Agent LLM Systems Fail?](https://arxiv.org/abs/2503.13657)：7 个多 Agent 框架的失败率在 41%–87%。
- 反例 [Kimi K2.5 Agent Swarm](https://arxiv.org/abs/2602.02276)：广度搜索的墙钟快 3–4.5 倍。但那是上百个互不相关的搜索，而且训练时就以缩短关键路径为目标。
- [LLMCompiler](https://arxiv.org/abs/2312.04511)：同一个 Agent 内并行调用工具，延迟最多降到原来的 1/3.7，也就是单 Agent 内部的并行。

## 7. 决定

- 删掉计划级并行：计划里的 `worker` 字段、Build 的并行/串行菜单、`write-plans` 里的并行规则。
- Worker 保留，只在用户明确要求时用于后台做互不相关的任务；共用工具使用指导，保留自己的角色、工作树规则和任务单，不接收父聊天或整套验收提示。worktree 隔离保留，因为它是和主 Agent 同时写代码的人。
- 主 Agent 提速：拆掉 in_progress 上限，让扩展复用编辑器自带的 rg；没有 rg 时优化兜底，不放宽权限或时间预算。todo 状态单独占一轮的问题本次不改。
- 不做：worktree 构建缓存共享、Worker 改为和父共用目录、把父 Agent 的上下文分叉给 Worker、回合内工具并发执行（实测最多省约 1 分钟，主要来自慢搜索，修完搜索后基本省不出时间）。

## 8. 原件

- 配对数据：`/private/tmp/wr-next.ijNUoZ/{export-isolated/export-serial-repair,profile-parallel,profile-serial}/facts.json`；`~/.tomcat/temp/worker-rectification.01f9Qa/export-parallel-facts.json`。
- 会话 transcript：
  - 导出并行：`/private/tmp/tw-5qsild/.tomcat/agents/main/sessions/1795797553643_48df5ac609ac4ee6.jsonl`
  - 导出串行：`/private/tmp/tw-fPEdGf/.tomcat/agents/main/sessions/1795816140904_1b38ccf426c6df29.jsonl`
  - 2A 并行：`/private/tmp/tw-mRE6Vm/.tomcat/agents/main/sessions/1795818855981_d69e04418e13d8e5.jsonl`，两名 Worker 在同目录的 `subagent-sessions/`
  - 2A 串行：`/private/tmp/tw-vf4hGP/.tomcat/agents/main/sessions/1795821374517_3ac602511726e173.jsonl`
- 统计方法：按 transcript 时间戳逐条计算。助手消息与上一条事件的时间差记为模型生成；工具结果与上一条事件的时间差记为工具执行；每轮的工具调用数取自助手消息的 `tool_calls`。
