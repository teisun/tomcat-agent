# 多 Agent：子会话的执行、交付与观察

父会话可派只读 Explorer 或后台编码 Worker；计划流程可调用 Plan Reviewer。三者各有独立的 `AgentLoop`、工作本和历史。Code Reviewer、Verifier 仍是内部入口。服务重启不会自动恢复任务。

## 先看总图

**A.1 职责**：子会话拥有工作过程；父会话拿到结论，不接收子会话的全部上下文。

```text
父任务 → 整批准入 → 独立子会话 ── 过程 ──→ 只读旁看
                         ├── 状态 ──→ 父任务卡 / Dock / 模型查询
                         └── 报告 ──┬─ 前台：工具结果
                                    └─ 后台：票据先返回，报告进父队列
```

**A.2 实现**：前后台复用同一套子会话和监督任务。不同的是结果送给谁，不是怎样执行工具。

```text
dispatch_agent → PlanRuntime → ProdExplorerDispatcher → AgentRegistry.start_described_batch
create_plan + 审查同意       → ProdPlanReviewerDispatcher → spawn_subagent_internal
                                   ↓
                  ChildSession → AgentLoop + ContextState + TodosRuntime
                                   ↓
          私有 shell / 压缩预热收尾 → subagent.finished → 注销 → 发布终态
                    ┌─ 同步等待者（Explorer 整批一次交付）
          Explorer ─┤
                    └─ ReportBatch → follow_up_queue → 忙父消费 / 空闲父开轮
```

**B. 状态**：`stopping` 表示请求已收到，不等于任务已退出。`interrupted` 是历史证据不足的降级，不是 Stop 的回执。

```text
running ────────→ completed / failed
   └─ 定向停止 → stopping ── 清理完成 → stopped
历史开始指针 + 不在跑 + 无结束记录 → interrupted
```

## 1. 术语

| 名称 | 载体与约束 | 说人话 |
|---|---|---|
| 子会话 | `AgentHandle.session_id`：`<parent>-child-<role>-<唯一后缀>`。同名任务也有不同 ID。 | 用 ID 找孩子，不用标题猜。 |
| 任务行 | 子 Agent 的 `ChildRow` 或 Bash registry 的 shell 行，按 `(kind,id)` 和递增 `revision` 投影。不是报告。 | 进度在哪看都应一样。 |
| 报告 / 唤醒 | `MessageKind::Signal` 中的报告才是数据；`Notify` 只提醒宿主重新检查队列。 | 响铃不是信件；信已读就不开新轮。 |
| 控制 / 旁观 | 父 slot 的控制连接提供执行环境和交互策略。只读 child view 不是新 slot。 | 退出旁看不是叫停任务。 |

## 2. 选型依据

Hermes 在 `hermes-agent/tools/delegate_tool_toolsets.py` 从父工具减去不可委派项；opencode 在 `opencode/packages/core/src/plugin/agent.ts` 限制递归。Tomcat 的 Explorer 和 Reviewer 使用白名单，新工具默认不可用；Worker 继承父会话的可用工具再减去禁用项。`child_tools.rs` 统一排除调度和交互工具，并让模型目录与执行守卫使用同一份定义。

工具派发适合独立的代码勘察：只需要父子通信，不需要共享聊天历史。原设计调研中的两种基线是 Claude Code 的同步委派和 openclaw 的异步投递；Tomcat 保留两种等待体验，但对一次派发只用一条报告交付路径。定向停止沿用角色自己的执行器，不把 shell 进程和 Agent 合并为一种任务。

## 3. 落地决策与实施点

`ChatContextRegistry` 管理 Serve 的父会话槽、准入和订阅；进程级 `AgentRegistry` 登记 root 与 child、限制配额并传播取消。不同父会话可并行，同一个父会话的模型回合串行；旁看 child 不另占父会话槽。原文维度 A/MA2、§14.3 的多会话设计现对应[服务端会话槽与执行注册表分工](agent-server-and-ui-gateway/02-implementation-details.md#332-chatcontextregistry-与现有-agentregistry-分工对齐-ma1ma2)。

### 3.1 路线比较

| 关注点 | 采用 | 放弃及原因 |
|---|---|---|
| 执行隔离 | 重用 AgentLoop；角色选择提示词、权限和结果格式。 | 复制父 transcript 或父待办会污染压缩和进度。 |
| 配额与取消 | Explorer 整批准入；Worker 逐项登记。监督任务持有 registration guard。 | 调用者超时或退出时就释放配额，会出现「任务还在清理，名额已复用」。 |
| 两种交付 | Explorer 默认等待；后台先回票据，随后投递 Signal。Worker 总是后台。 | 前台也入队会让主 Agent 收到两次。 |
| 旁看 | 父子 ID 校验 + 公共消息投影 + 打开的 child 订阅。 | 切换控制会话会改变输入和草稿的归属；靠路径或标题查找无法证明归属。 |
| 任务列表 | 子行属于 handle，shell 行属于 Bash registry；两者共用 UI 行协议。 | 通用执行 registry 会迫使进程、Agent 共享错误的回收语义。 |

### 3.2 实施点

| 实施点 | 交付范围（含交付物） | 主要代码落点（含落地点） | 验收锚点 | 说人话 |
|---|---|---|---|---|
| 装配与运行 | 独立预算、工作本、记录、工具与读状态 | `child_session.rs`、`child_tools.rs`、`prod_reviewer.rs` | §8 隔离/压缩 | 主清单不会显示子任务自己的便签。 |
| 派发与完成 | 整批准入、唯一终态、单路交付 | `agent_registry/mod.rs`、`rows.rs`、`child_reports.rs` | §8 前后台/停止 | 父回合结束不等于子任务结束。 |
| 宿主续跑 | Serve 自动报告回合、CLI 首键保护、ACP 原请求结算 | `child_wake.rs`、`chat/run_loop/mod.rs`、`acp/adapter.rs` | §8 CLI/ACP | 正常完成不用再发一句「继续」。 |
| 观察和设置 | 定向停止、历史降级、只读视图、下一次派发取新模型 | `serve/{commands,child_view}.rs`、扩展 `BackgroundTasks.tsx`、`SubagentSettingsView.tsx` | §8 视图/模型 | 标题看执行，角色名改设置，Stop 只停这一行。 |

## 4. 协议与行为

工具定义以 [`catalog.rs`](../../src/core/tools/contract/catalog.rs) 和[生成目录](../tool-catalog.md)为准；Serve 命令与事件以 [`types.rs`](../../src/api/serve/types.rs) 为准，扩展由 `npm run gen:wire` 生成声明。以下样例只展示业务载荷。

| `dispatch_agent` 字段 | 类型 / 默认 | 约束 |
|---|---|---|
| `tasks` | 必填非空数组 | Explorer 整批准入；Worker 逐项返回票据或带索引的错误。注册表限制普通子 Agent 每父 8、全局 128（不含根会话和 Worker），Worker 另计（见 §6），并检查深度。 |
| `tasks[].type` | 必填字符串 | `explorer` 或 `worker`，两者不能混批。PLAN 模式仅允许 Explorer。 |
| `tasks[].description`、`prompt` | 必填非空字符串 | 标题单行、最多 120 字符；完整指令单独交给 child。 |
| `tasks[].repo` | Worker 新建时可选 | 一个 Worker 一个 Git 仓库，默认父工作目录；名字由运行时按界面语言从内置名单分配，只用于显示。 |
| `run_in_background` | 可选布尔，省略为 false | 不接受 null。Explorer 的 false/true 分别返回报告/票据；Worker 总是后台。 |

```jsonc
// 请求
{"tasks":[{"type":"explorer","description":"查找路由入口","prompt":"列出请求进入路由器的位置"}],"run_in_background":true}
// 工具结果示例；同一 ID 用于旁看、查结果、停止
[{"id":"S-child-explorer-abc","type":"explorer","description":"查找路由入口"}]
```

**Explorer 交付与宿主。** 子任务将完整报告和记录写入器直接返回监督任务；监督任务写入结束记录后再交付，不按字符数截断。前台不发布后台 Signal。后台每个未被取消的 child 把自己的报告进队，忙父可在正常消费点先读；同批最后一个结束后，只有仍有报告的批次才有独立唤醒资格。Serve 在准入锁内重查控制者、busy、中断状态和自动回合预算，通过现有 `start_turn` 启动报告回合。维护任务或执行回合变空闲时也重查。不把报告当作新的用户授权。CLI 空编辑器可自动续跑，已经开始输入则保留输入；ACP 把输出映射到原 `session/prompt`，以内部 `session_settled` 而非首次 `agent_idle` 结算。父上下文实际接收报告时发 `subagent_reports_received {count}`，不带报告正文；ACP 把子进度和接收数量映射为工具通知，不混入最终答复。

**任务行与历史。** `get_state.backgroundTasks` 给出当前父会话快照；`background.updated` 推送整行。`toolCallId` 关联派发卡，内部计划审查用其明确的 `childSessionId`。完成行留在父 handle；仅活跃行进 Dock。历史分页只补当前页引用的 child，优先用注册表，再校验子记录末尾；不扫描目录。在有开始但没有结束证据时显示 Interrupted。没有可靠 ID 的旧审查仍可读摘要，不凭文件名生成链接。

```text
resume_agent({id,prompt}) → 主 Agent 非 PLAN 模式续接自己的 Worker；运行中追加，结束后恢复，不创建新身份
subagent_list()       → {agents:[{id,type,description,state,activity,startedAt,endedAt?,revision,...}]}
subagent_output({id}) → 活跃：状态/活动；完成或失败：子记录末尾的报告；停止：没有报告
subagent_stop({id})   → stop_child(parent,id)；与 stop_background(kind=subagent) 同源
```

**Stop 和断线。** 控制者的 `stop_background(sessionId,kind,taskId)` 校验所属父会话；`kind=shell` 使用该父会话的 Bash registry。重复停止不重写终态。控制者的停止流程即使收尾超时，也会作废旧报告批次并清掉待处理输入；超时仍报错，不把尚未退出的任务标为已停。主 Stop 取消此父会话所有仍登记的 child，包括上一回合派出的后台 child；**不停父会话已后台化的 shell**。控制 EOF、会话删除、回滚重发按对应边界使旧批次失效。控制连接断开时同时收掉前台、子任务、后台命令和待确认事项，等待完成再清临时队列。旁观连接 EOF 只退订；不能按客户端总数判断是否取消。

**只读视图。** `view_child(sessionId,childId,cursor?)` 不接受路径，要求当前可读父会话、合法 ID、匹配的 JSONL 头与 parent/child meta。省略或 null cursor 取最新页并订阅，非空 cursor 向前翻页。返回公共消息、可展示思考、工具卡和边界，不回送 system prompt 或 provider 签名。原父事件泵按 child ID 分发，重放当前消息并仅向订阅者转发增量。关闭、断开或终态撤销订阅；无 child 输入队列。父会话继续接收输出，返回不丢草稿。

### 4.1 Worker 的派工、合并与续接

```text
用户明确要求启动 Worker → 一项派工对应一个仓库和分支
  → 从已提交 HEAD 建 worktree → Worker 自测、提交 → 清理 worktree（不强删）
  → 共享 follow_up_queue → 父 Agent 核对目标、逐份合并 → 用合并证据结算 → 统一 verify
```

`worker.rs` 按独立任务单派发票据并装配 `ChildSession`；执行指导只列实际可用工具，项目规则和项目技能取自当前工作树，不复制父聊天。`worker_workspace.rs` 在 `~/.tomcat/worktrees` 下建 linked worktree，用文件锁在同一 HOME 内跨仓分配整数槽号 `1`–`16`（不补零）；退出释放槽位，不删除未合并的分支。Worker shell 继承父环境；联调由主 Agent 在合并后执行。`worker_scope.rs` 拒绝文件原语的外部写入及外部 shell cwd；审批走父会话并带来源。这不是隔离任意 shell 子进程的操作系统沙箱。

计划内派工的原始 `planPath` 随 `worker.context` 持久化，压缩不改变 system 票据，续接不重新绑定当前父计划。独立任务用 `standalone: true` 退出继承。两种开工指引共用逐项取证规则；工作本文档不作为完成门禁。

`child_reports.rs` 将 Worker 和 Explorer 的报告送入同一条 follow_up_queue。主 Agent 忙时在工具轮之间接收，可同时收到多份；不打断阻塞工具或正在处理的合并。空闲时报告会唤醒父会话。合并只按已收到并检查过的报告逐份进行。父回合结束时运行时非强制清理已合入目标仓库 HEAD 的 Worker 分支；未合并或 Git 拒删的不动。报告含 Git 基线/头提交、清理结果、工作本路径以及 Worker 自己的验证证据；并不自动勾主计划。父 Agent 核对分支、基线和目标工作区，按到达顺序合并。`subagent_list` 会按当前 HEAD 查 `merge`（`unmerged/merged/gone`）；仓库路径等运行事实不投影到 Dock。

`worker_resume.rs` 先验证记录属于本父会话和 Worker，再恢复历史与原仓库身份。干净的 worktree 已移除时，从原分支重建；若原分支也已删除，只有上次记录的头提交已在仓库当前 HEAD 内才从该 HEAD 重建同名分支，并把它记为新基线；保留的目录必须仍属于同一仓库、同一分支，否则拒绝。不自动丢弃脏改动。详见[用户指南](../user-guide.zh.md)及[实战验收记录](../agents/worker-field-trials.md)。

## 5. 文件职责图

```text
api/chat/context.rs：装配会话服务、role dispatcher、事件投影
 ├─ core/agent_loop/tool_exec/{mod,branches/dispatch_agent}.rs：解析与分派
 │   → core/plan_runtime/{mod,explorer,prod_reviewer}.rs：调度与角色结果契约
 │   → core/agent_registry/{mod,rows}.rs：准入、监督、取消、终态
 │   → core/plan_runtime/{child_session,child_tools,child_activity}.rs：装配、能力、活动摘要
 │      ├─ core/session/subagent_transcript.rs：种子 ID、归属校验、子 JSONL
 │      └─ core/compaction/preheat.rs：退出前 abort_and_join
 ├─ core/plan_runtime/{child_reports,child_queries}.rs：排队、取回和定向停止
 │   → api/serve/{registry,child_wake,commands}.rs：准入、开轮、结算
 │   → api/acp/adapter.rs | api/chat/run_loop/mod.rs + infra/platform/stdin.rs
 ├─ core/tools/primitive/bash_task.rs：shell 独立的注册、停止与输出排空
 ├─ api/serve/{event_pump,child_view,ownership,connection}.rs：可见范围与订阅
 │   → 扩展 sessionRouter.ts → webview/{provider,state}.ts → BackgroundTasks / ChildConversation
 └─ infra/config/{subagents,default_model,load}.rs → core/llm/resolver.rs：角色模型热更新
```

查「为什么停不掉」先看 handle 和监督任务；查「为什么没续跑」看批次资格、父队列和控制连接；只有服务行正确但界面不对时才看扩展投影。

## 6. 配置

三类配额互不占用：

| 对象 | 上限 | 计数口径 |
|---|---|---|
| 根会话 | `serve.max_sessions`，默认 **64** | Serve 进程驻留的会话数，不占子 Agent 名额 |
| 普通子 Agent（Plan / Code Reviewer、Explorer、Verifier） | 全局 **128**（`MAX_CONCURRENT_AGENTS`）、每个直接父级 **8**（`MAX_CHILDREN_PER_AGENT`） | 同一注册表内有父会话且非 Worker 的在册任务；取消后仍在清理的任务继续占额 |
| Worker | 跨进程 **80**、每会话 **16** | 见下段 |

首次 `tomcat init` 只在主配置写入选定的模型。未设置 `serve.max_sessions` 时，服务采用当前版本的默认值 64。旧配置中显式写入的 `16` 会保留，只限制根会话驻留数，不影响评审名额。要跟随版本默认值，请删除该项并重启共享服务。要固定为 64，可执行 `tomcat config set serve.max_sessions 64` 后重启共享服务。

Worker 并发有两个独立上限：`subagents.worker.max_per_session` 默认 **16**，`subagents.worker.max_total` 默认 **80**。总量按 `~/.tomcat/worktrees/slots` 的文件锁计数：共用该目录且启动时总上限相同的 CLI / Serve 才共享同一配额。只有新建和重新启动需要名额，向运行中的 Worker 追加指令不需要。不会挤占 Explorer、Reviewer 或主会话名额。

可在 VS Code「子 Agent → Worker」保存，也可运行 `tomcat config set subagents.worker.max_total 40`。设置页显示已保存的值；重启相关 CLI / Serve 后准入使用新值，保存不会中断现有任务。

可选 `[subagents.worker].thinking_level` 只覆盖 Worker，未设置时取父会话有效档再按子模型能力裁剪。三种可旁看子会话的任务行记录本次启动的 `model` / 可选 `thinkingLevel`，含终态回看。Worker 的 `session.todos` 和后台 Shell 行只沿 childId 转发。打开旁看时，即使 Worker 已结束，也从工作本补发与主会话同格式的清单条目（含 `kind` 和 `evidence`，不含 `draft`）；Explorer 不补发清单。Shell 只补发仍活跃的行，不保存历史快照。

`[subagents.explorer].model`、`[subagents.worker].model`、`[subagents.plan_reviewer].model` 分表保存。没有角色选择时继承派发时父会话的有效模型。Plan Reviewer 兼容旧 `[reviewer].model_override`，**仅当新角色表不存在**时使用；空表意味着明确继承，不让旧值复活。Code Reviewer 继续读取旧配置。适用进程环境覆盖时 `TOMCAT_REVIEWER_MODEL` 优先，Plan Reviewer 的设置只读；共享服务不引入启动者的任意环境作为个人设置。

`update_subagent_settings({role,model})` 的 role 必填，model 缺省不动，null 清除，字符串须能在目录中解析。原子落盘后复用 `refresh_all_model_catalogs` / resolver 刷新；运行中的 child 不改 provider、预算或模型。删除模型时一并清理角色引用；手改无效模型在派发时报告角色和模型，不偷偷改用其他 provider。

## 7. 降级

| 条件 | 结果 |
|---|---|
| 参数、角色、配额或前置模型解析无效 | Explorer 整批拒绝；Worker 非混批时按项报告错误，勿将整批盲目重派。 |
| 创建子 JSONL 失败 | Explorer 可继续使用独立内存压缩，但不能事后回看；Worker 因续接依赖记录而在装配失败时报错。 |
| 取消或 panic | 等待该 child 的私有 shell、预热和 loop 退出；只写一个终态，取消不作为成功报告。 |
| 服务重启 | 可重开已保存的记录，但不恢复执行、不继续旧 ACP 请求。 |

## 8. 测试矩阵

| 维度 | 实际用例 | 状态 |
|---|---|---|
| 私有待办与压缩 | `concurrent_reviewer_and_explorer_own_separate_todos_and_compress_only_child_progress`、`dispatched_child_compacts_using_its_model_budget_and_own_transcript` | ✅ 2026-11-23 |
| 批次、配额、模型查询与停止 | `real_explorer_batch_has_one_delivery_path_and_keeps_quotas` | ✅ 2026-11-23 |
| 读边界、订阅与取消 | `child_view_is_scoped_filters_private_payloads_and_detaches`、`eof_stops_owned_background_processes_before_control_can_transfer` | ✅ 2026-11-23 |
| 宿主续跑 | `background_explorer_finishes_inside_original_acp_prompt`、`tty_background_explorer_wakes_only_before_the_first_key` | ✅ 2026-11-23 |
| 热刷新与删除 | `existing_plan_reviewer_reads_new_role_then_inherits_after_clear`、`open_parent_dispatch_reads_refreshed_role_selection`、`serve_provider_commands_batch_save_point_utility_and_remove_the_card` | ✅ 2026-11-23 |
| 原生窗口 | `host.e2e.test.ts` 的 `real subagent:`，使用临时 HOME、真实 Serve 和受控模型，验证卡片停止、Dock 单停、只读旁看、返回保留草稿和 Explorer 设置 | ✅ 2026-11-23 |

## 9. 风险与边界

并发：先校验整批再登记；以 `kind + id` 和 revision 防止迟到活动覆盖完成行。资源释放：监督任务拥有配额，等待者销毁不抢先注销；shell 停止必须等进程及输出排空。历史：子执行记录单独保存在 `agents/<agentId>/subagent-sessions/<childId>.jsonl`，工作本单独保存在 `todos/<childId>.todo.md`；根会话列表不列出 child。旧版本缺少角色配置能力时选择器只读。报告唤醒不解决真实用户输入与回合收尾的所有竞态，见 [AgentLoop](agent-loop.md)。

## 10. 历史决策

早期草案的通用 `general/shell/orchestrator` schema、仅同步等待、只取消根 token 的方案已被上述实现取代；不能用作当前协议。相邻契约见[工作本](tools/todos.md)、[共享 Serve 与 ACP](shared-serve-and-acp-host-integration.md)和[工具目录](../tool-catalog.md)。
