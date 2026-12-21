# Plan Runtime

## 需求背景

Plan Runtime 让计划模式、计划文件和执行中的 todo 共享一个小而可恢复的状态模型。
它的职责是保存状态和给出下一步提示；它不应承担“替 LLM 验收代码”的职责。

```text
AgentMode                         PlanFile.state
─────────                         ──────────────
Chat ── /plan ──► Plan            planning ── /plan build ──► executing
  ▲                  │                ▲                            │
  └── /plan exit ────┘                └──────── pending ◄──────────┘
                                                               │
                                                               ▼
                                                           completed
```

主会话仅在用户明确要求切换模式时调用 `mode_switch({mode: "chat" | "plan"})`。默认先确认，重复指定当前模式不询问。复用 `/plan` 和 `/plan exit` 的模式迁移；不启动或停放计划。同批调用照常按序执行，每项按实际模式鉴权。

## 显式开工与执行中提问

```text
Build / /plan build ───────────────────────┐
                                          ├─ build_plan：授权、锁、状态、绑定、事件
start_plan({plan_id?, path?}) → PLAN 确认 ──┘
  └─ 工具入口继续当前回合；不插入新的用户消息
```

`start_plan` 只在用户明确要求实施/继续时调用。依次使用显式 ID、显式文件路径、当前绑定的 planning/pending 计划。匹配当前 ID 时沿用绑定路径，否则从默认目录查 ID。写路径授权先于确认，等待确认时不持锁。PLAN 内拒绝/跳过不改变状态；其它模式不额外确认。重复开工、已完成、其他执行中计划等拒绝规则由 `build_plan` 统一负责，子 Agent 仍受现有工具白名单约束。

同一 AgentLoop 的稳定 system 快照和 tools 不重建，runtime tail 实时切换提醒。供应商适配器会把 tail 合并到 wire 的 system/instructions 中（OpenAI Completions 亦如此），因此**不承诺整个 wire 前缀或缓存命中不变**。PLAN 中开工的首回合仍不显示 `package_install`，下一用户回合刷新工具后恢复。

执行中 `ask_question` 沿用原有等待式问答；回答/跳过继续当前回合，Stop 停放计划。恢复的问题接当前回合取消信号，不会因为恢复问题而自动开工。执行 A 时修改或新建 B 不得替换 A 的执行绑定。程序换当前计划时才向 transcript 写一条 `plan.current`，记录 ID、路径和状态，或清空绑定及其原因。重启取最后一笔并读盘确认；正常重启或同路径状态变化不重复记。升级前的会话没有这类记录时，以最后一条带计划路径与 ID 的计划事件为准。

## 计划文件

一个 PlanFile 是 YAML frontmatter 加自由 Markdown body：

```text
PlanFile
├─ identity: plan_id, goal, created_at, session identifiers
├─ lifecycle: planning | executing | pending | completed
├─ todos[]
│   ├─ id, content, status, evidence
│   └─ kind: work | acceptance | unknown
└─ body: user-visible plan prose and Todos Board projection
```

关键决策清单：

- `work` 是普通任务；`acceptance` 仅表示最终验收。一个计划最多一个 acceptance。
- `unknown` 仅用于反序列化旧 kind。旧计划可显示，但旧行为不会被重新启用。
- 未知 frontmatter 字段经 flatten 保留，避免读取旧计划失败。
- 许可检查通过后，按规范化文件路径的 SHA-256 在 `~/.tomcat/plans/.locks/` 取锁。同目录临时文件同步后，新建时不覆盖，更新时原子替换。
- Plan 主会话可创建或编辑任何获权的 `<名>.plan.md`，删除范围仍限默认计划目录的 Markdown。执行期间两种模式都禁止直接改写或删除执行文件，其他计划照常鉴权，进度走 `update_plan`。

## Todo 更新和完成

`create_plan` 只保存 LLM 给出的 todos。编码计划通常有一个末尾的 `acceptance` todo，
但这是一条提示词建议，不是自动追加或创建阻塞条件。

`update_plan` 使用原子 todo ops：

```text
upsert(id, content?, status?, todo_kind?)
set_status(id, status, evidence?)
remove(id)
```

操作 discriminator 已占用 `kind`，所以 upsert 的 todo 语义字段命名为 `todo_kind`。
它可以让 plan reviewer 的“缺少最终验收 todo”建议被实际执行。

```text
update_plan
    │
    ├─ apply todo operations
    ├─ reject a second acceptance todo
    ├─ rewrite visible Todos Board
    ├─ Acceptance + in_progress → RunVerify hint
    └─ non-empty + all terminal → completed
```

所有 todo `completed` 或 `cancelled` 且列表非空时完成计划。若已完成计划有 todo 被重新
打开，状态回到 `pending`。完成的计划仍保留绑定；压缩摘要不再列它的待办。
`park_executing_plan` 在现有文件锁内确认计划仍由本会话执行，才写成 `pending` 并发事件；已完成的计划不改文件，只刷新缓存。暂停不会改待办状态。

无参数 `/plan build` 续跑当前绑定的 `planning/pending` 文件：使用绑定中已有的真实路径，
不把路径降成 ID 后重新去默认目录查找。工作区里的计划与默认目录的同 ID 文件不能串改；
显式 ID/路径入口及 `executing/completed` 拒绝规则保持不变。

## 最终验收

final acceptance 是提示词驱动的：

1. planner 在正文写人话验收章节，并通常写一个最终 acceptance todo；
2. plan reviewer 检查遗漏、错误 kind 和过度设计，保持 advisory；
3. executor 在需要最终验收时加载 `verify` skill；
4. verify skill 执行“核对 diff 与计划 → 修复确认问题 → 按影响范围验证”。

Runtime 给 Acceptance 进入 `in_progress` 的 todo 返回 verify hint，但不会自动派发
code reviewer、verifier 或全量测试。

## 保留但不在完成路径的能力

- `CodeReviewerDispatcher` 和相关生产实现保留，供独立手动流程使用。
- code-review frontmatter 保留，避免破坏现有计划读取。
- verifier 资产和配置在本轮不删除；`update_plan` 不调用它。

## 验证

- create/update 两个入口都校验 acceptance 数量；
- `todo_kind=acceptance` 可新增或修改 todo；
- acceptance 开始时返回 verify hint；
- 全部 todo 终态后完成；
- 恢复、同步和 park 保持 todo 状态；
- 旧 kind 与旧字段可解析和显示。
