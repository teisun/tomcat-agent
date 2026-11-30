# `bash` 工具：前台观察、后台任务与输出治理

本文描述当前仓库已经落地的 `bash` 执行契约。历史 `execute_bash` 名称不再注册；实现的事实源是 `catalog.rs`、`tool_exec`、`executor/bash.rs` 与 `bash_task.rs`。

## 1. 目标与原则

`bash` 同时解决四件事：命令先经过权限/确认/审计、所有模式共用一次 spawn、输出实时可见且有界、长命令不会占住一次工具调用。AST 检查是可选接线，当前生产 `ChatContext` 明确禁用，不能算作始终存在的安全保障。

```text
LLM 调用 bash
    │
    ├─ permission gate（AST hook 当前生产禁用）
    │
    └─ unified spawn（新进程组）
          │
          ├─ stdout/stderr ─▶ 实时事件 ─▶ CLI / WebView
          ├─ DrainingOutput ─▶ 有界内存结果 + 完整输出落盘
          └─ 前台观察 8–16 秒
                 ├─ 进程结束：返回 completed result
                 └─ 窗口到期：返回 task_id，进程继续后台运行
```

前台等待窗口不是进程生命周期上限。窗口到期只改变“这次调用是否继续等待”，不会终止进程。明确的 `task_stop`、用户取消或宿主 shutdown 才会终止对应 process group 并等待收口。

## 2. 调用与结果协议

### 2.1 `bash`

主要入参：

- `command`：必填的完整 shell 命令行，含可执行程序和全部参数；Unix 经 `sh -c`、Windows 经 Git Bash 的 `bash.exe -c` 执行（见 §3.1），支持管道、重定向、条件执行和引号；
- `cwd`：可选工作目录；
- `run_in_background`：立即转为 tracked background task；
- `foreground_wait_ms`：单次调用覆盖前台观察窗口，执行前统一 clamp 到 `8000..=16000`。

调用在前台窗口内结束时返回退出码和有界输出。窗口到期或显式后台运行时返回 `task_id` 与日志路径，后续由 task 工具接续；它不是失败，也不代表进程已退出。

### 2.2 task 工具

- `task_output(task_id, since, max_bytes, block, wait_ms)`：从字节游标读取增量；`block=true` 时最多等待 `wait_ms`，返回 `finished`、`wakeReason` 与 `next_offset`。`message_arrived` 表示有新消息，`wait_window_elapsed` 表示观察窗口到期，两者均不代表进程退出；
- `task_list`：返回 `{tasks, omittedFinished}`，列出全部活跃任务及最近十个已结束任务，并给出省略数；
- `task_stop`：终止任务所属 process group，随后 wait/reap，避免只杀 shell 而遗留孙进程。

```text
bash -> { task_id, log_path }
             │
             ├─ task_output(since=N, wait_ms=M) -> chunk + next_offset
             ├─ task_list()                     -> status snapshot
             └─ task_stop()                     -> kill process group + reap
```

后台自然结束会发 lifecycle event；host 使用 completion route 去重后，把 `<background-task-finished ...>` 通知放入 follow-up queue。未落盘的通知按队列顺序接在已落盘输入之后；标签和系统提示明确它是补充上下文，不是新的用户指令，不靠调整消息顺序区分。

显式后台与前台超时转后台共用 `nextActions`：有独立工作先做，剩余工作依赖结果时才阻塞。子 agent 在自己的队列接收同样的通知，退出时清理自己的进程树；不会停止主会话任务。

## 3. 统一 spawn 与取消

前台观察和显式后台都经过同一 spawn 基础设施：

1. 解析并校验 `cwd`；
2. 可选 `BashAstChecker` 接线（仅显式启用才检查；当前生产禁用）；
3. permission gate / confirmation / audit；
4. 经 `platform::ProcessTree::spawn` 创建独立进程树并 spawn（Unix 是新 process group，Windows 是独立 Job Object）；
5. stdout、stderr reader 持续泵流；
6. 等待自然退出、转后台或收到取消。

`task_stop` 与 cancel 都经 `ProcessTree::kill` 结束整棵进程树，而不是只调用单个 child 的 kill。终态翻转与 lifecycle event 有一次性 guard，避免 stop 与自然退出竞态产生双通知。

### 3.1 Windows：Git Bash 与 Job Object

```text
posix_shell()（进程内只解析一次）
  ① git --exec-path → 向上 3 级得 Git 根 → <根>\bin\bash.exe
  ② %ProgramFiles%\Git\bin\bash.exe
  ③ %LOCALAPPDATA%\Programs\Git\bin\bash.exe
  都没有 → 报 bash.gitBashMissing（附 winget 安装命令），不执行
```

- **绝不按名字在 PATH 里找 `bash`**：`C:\Windows\System32\bash.exe` 是 WSL，不是 Git Bash。
- **找不到就失败（fail-closed）**，不回落到 `cmd`：权限层按 POSIX 语义解析命令，交给另一种 shell 执行会让检查失效。MinGit 没有 `bash.exe`，会继续查 ②③。
- 解析结果在进程内缓存，安装 Git 后需要重启 VS Code 或终端；`tomcat doctor` 会显示 Git Bash 是否找到。
- **进程树用 Job Object 代替 process group**：Git Bash 启动命令时会经过一个随即退出的中转进程，父子 PID 链断开，`taskkill /T` 找不到孙进程。每个任务以挂起方式创建、加入独立 Job 后再恢复；`task_stop`、cancel 与超时都用 `TerminateJobObject` 结束整棵树。业务层只看到 `platform::ProcessTree`（`src/infra/platform/process.rs`），Job 实现在 `src/infra/platform/process_job.rs`。CLI/Serve 退出时仍在运行的任务同样整树终止（`ProcessTree::kill_if_abandoned`）：`kill_on_drop` 只杀得到启动器，真正的 bash 会占住输出管道，而 Windows 上 tokio 的子进程管道是阻塞读，运行时关闭会一直等它；任务正常结束后用 `&` 脱离出去的进程不受影响。

## 4. 输出链路

### 4.1 `DrainingOutput`

reader 在进程运行期间持续 drain stdout/stderr，避免任一 pipe 写满后造成子进程背压死锁。内存累积按 stdout/stderr 分流限制字符数，超限采用头尾保留；完整字节流持续写入 agent trail 的 `tool-results`。

```text
child stdout/stderr
      │
      ├─ Layer 1：实时 ToolExecutionUpdate / output event
      ├─ Layer 2：DrainingOutput 有界 head + tail
      └─ Layer 3：tool-results/bash-<task>.log 完整持久化
```

三层输出面向不同消费者：实时层保障 UI 进度，有界层保障模型上下文，持久化层保障完整诊断。即使输出已经超过模型回执上限，reader 仍继续 drain 并写盘。

### 4.2 结果字段

结果通过 `completed` / `finished`、`exit_code`、`task_id`、`truncated`、`persisted_output_path`、offset 等字段表达状态。前台观察到期通过 tracked-background 结果表达，不伪装成退出码或错误。

## 5. 配置与生产装配

配置优先级为 `env > TOML > default`：

```toml
[tools.bash]
# 合法范围 8000..=16000；默认 16000
foreground_wait_ms = 16000
# stdout / stderr 各自的内存字符上限；默认 30000
max_output_chars = 30000
```

等价环境变量：

```text
TOMCAT__TOOLS__BASH__FOREGROUND_WAIT_MS=9000
```

`foreground_wait_ms` 越界在配置加载/校验时报错；工具单次参数仍在 dispatcher / executor 边界 clamp，形成双层防御。旧 `tools.bash.timeout_ms` 与其他未知键一样被忽略，启动时记一条 warning，不会迁移成 `foreground_wait_ms`。

生产装配必须把同一份 resolved policy 注入两条路径：

```text
AppConfig.tools.bash
    │
    ├─ DefaultPrimitiveExecutor
    │    ├─ foreground_wait_ms
    │    ├─ max_output_chars
    │    └─ <agent-trail>/tool-results
    │
    └─ BashTaskRegistry
         ├─ foreground_wait_ms
         └─ 同一个 tool-results 路径
```

这样，命令从前台转后台后不会发生等待策略或日志路径漂移。

## 6. AST、权限与审计

当前 `src/api/chat/context.rs::from_config_with_mode_and_overrides` 用 `BashAstChecker::new(false, vec![], vec![])` 装配 primitive 与后台 registry。组件仍保留，但默认产品链路不执行其命令片段检查；不能把组件级测试等同于生产 AST 保护，也不能声称默认拒绝所有 heredoc / 流程控制。

实际生产边界仍由 permission gate 的命令/路径规则、confirmation 和 audit 承担。显式启用 AST 的调用方可额外使用该组件；它不替代原权限流程，也不把 shell 变成文件系统只读沙箱。本次仅纠正文档，不恢复旧 AST 启用策略。

成功、拒绝、spawn 失败和 stop 都保留审计信息；后台任务额外携带 `task_id`，便于把命令、日志与终态关联起来。

### 内部诊断目录的 Bash 例外

Bash 访问以下 Tomcat 内部目录时，不再因为 `readonly` 规则被路径预检拦截：

```text
~/.tomcat/agents/<agentId>/sessions/**
~/.tomcat/agents/<agentId>/logs/**
~/.tomcat/agents/<agentId>/audit/**
```

这只是让 Bash/Python 能读取和统计历史数据，不是强制只读沙箱。Bash 本身仍可能修改文件；`deny` 规则仍优先，`write/edit` 工具仍不能借此写入。


## 7. 状态机

```text
                     foreground window elapsed
Spawned / Running ─────────────────────────────▶ BackgroundRunning
       │                                                  │
       │ natural exit                                     ├─ natural exit ─▶ Finished
       ▼                                                  ├─ task_stop   ─▶ Stopped
    Finished                                              └─ cancel      ─▶ Stopped
```

窗口到期不是终态；`task_output` 的一次 `wait_ms` 到期同样不是终态。只有自然退出或显式 stop/cancel 才结束 process group。

## 8. 测试重点

- 配置默认值、TOML/env 非默认值、边界拒绝及 legacy key 迁移提示；
- primitive 与 registry 的生产 resolved policy 一致；
- 8 秒下界、16 秒上界及单次参数 clamp；
- 前台窗口到期后任务仍可由 `task_output` 读取并自然结束；
- stdout/stderr 实时事件、有界结果、完整落盘三层一致；
- `task_stop` / cancel 终止 process group 且 lifecycle 只发一次；
- `task_output(block=true, wait_ms=...)` 的游标、等待到期与 finished 协议。

## 9. 风险与约束

- 长时间不读取 pipe 会死锁：所有路径必须使用统一 reader / `DrainingOutput`；
- 只终止直接 child 会泄漏孙进程：停止路径必须面向整棵进程树（`ProcessTree`）；
- foreground 与 registry 分别拼配置会漂移：生产只从同一 resolved policy 装配；
- 输出事件可能很密：UI 层应节流展示，但不能阻塞 drain 与落盘；
- lifecycle 与主动读取可能重复交付：completion route 与一次性 guard 共同去重。

## 10. 关联实现

- `src/core/tools/primitive/executor/bash.rs`：权限后执行、统一 spawn 与前台观察；
- `src/core/tools/primitive/bash_task.rs`：tracked task、日志、task 三件套与 lifecycle；
- `src/core/tools/primitive/executor/output_accum.rs`：有界输出；
- `src/core/agent_loop/tool_exec/branches/bash.rs`：参数解析与结果协议；
- `src/api/chat/context.rs`：生产配置装配；
- `src/infra/config/types/tools.rs`：配置契约与范围常量；
- `src/infra/platform/shell.rs`：Windows 的 Git Bash 解析；
- `src/infra/platform/process.rs`：`ProcessTree` 统一接口（Unix 进程组 / Windows Job Object）；
- `src/infra/platform/process_job.rs`：Windows 的 Job Object 进程树管理。
