# 用原版 Multica 调用 Tomcat

```text
本机内置 Kiro（用户启用）→ kiro-acp ─┐
管理员自定义运行时（类型 kiro）───────┴→ tomcat compat kiro acp → 本机 Tomcat 共享服务
                               ├─ 模型探测：只读，不开会话
                               └─ 任务：新建或恢复 → 设置模型和档位 → 执行
```

这是一条独立于 [原生接入包](./multica-tomcat-acp-integration/README.md) 的路径。无需安装或登录 Kiro，不应用 Multica 补丁，不改表结构。保存配置、执行任务仍会写入 Multica 现有表。界面可显示 Tomcat，协议、监控和技能目录按 Kiro 归类。此模式不实现完整 Kiro CLI，不承诺执行中插话。

## 1. 配置执行机：两种方式选一种

### 原版 Desktop 的内置 Kiro（macOS / Windows x64，普通成员）

先登录工作区，确认公司允许、Tomcat 模型可用，检查现有 Kiro 绑定并暂停派单。提交 `/multica` 或执行 `tomcat multica`，不弹确认。安装和升级不会自动启用。专用入口给用户级 Tomcat 增加 `compat kiro` 前缀，不修改 PATH 或管理员配置。同一登录环境下其他工作区也可能受影响，不能在同一个内置 Kiro 中同时调度两个后端。

- **macOS**：原版 Desktop 0.16.0 将 `~/.local/bin` 补入搜索目录。无 `MULTICA_KIRO_PATH` 时，Daemon 按名发现 `~/.local/bin/kiro-cli`；旧进程指定的 `~/.tomcat/integrations/multica/kiro-acp` 仍然可用。两份脚本内容一致，一次 `exec` 调用用户 CLI，不启动额外服务。`kiro-cli` 对同账号其他工具也可见，不是完整 Kiro。
- **迁移**：在 Mac 重新提交一次 `/multica`。先查当前进程、Desktop 与 Daemon 的搜索目录及 Desktop 的三个默认目录，检查显式路径与文件归属。发现其他 Kiro 或无法排除冲突就停止。逐文件无覆盖发布，均就绪才卸载旧 `com.tomcat.multica` 登录项并清除自管 GUI 变量。若清理未完成，修复权限后重试。新安装不依赖登录顺序。Daemon 启动时和约每两分钟检查新命令；可在空闲时重启 Daemon 加快发现。不要重发尚在排队的消息。
- **Windows**：CLI 将内嵌的原生 `kiro-acp-<SHA256>.exe` 写入同一专用目录，设置 `HKCU\Environment` 中的 `MULTICA_KIRO_PATH` 并通知资源管理器。当前用户下次登录无需重配，无管理员权限要求。不走 `cmd.exe`：入口按自身位置定位 `.local\bin\tomcat.exe`，保留参数、标准流和退出码，去除 `=C:` 等隐藏盘符条目，不驻留、不处理协议。用户 CLI 更新无需替换入口。
- **Windows 冷启动**：原版 0.16.0 的 `server/pkg/agent/proc_windows.go` 用 Job 管理进程树，可能不允许从任务中独立拉起共享服务。首次使用或重新登录后，先在 VS Code 打开 Tomcat 或从独立 PowerShell 运行 `tomcat serve start`，再从「开始」菜单打开 Multica。此命令幂等，不是 `restart`。本接入不会自动启动、重启服务或添加开机任务。

`tomcat multica status` 只读检查入口和已保存设置，macOS 还会核对当前登录域、原版 Desktop 主程序及其 Daemon 的启动环境，**不是任务执行证明**。若 Windows 切换时已在运行，或 macOS 提示旧设置，等任务结束后按[操作指南](../../user-guide.zh.md)停止本地 Daemon、完全退出并重开客户端，必要时启动本地 Daemon。到「运行时」核对本机 Kiro 的模型，用无敏感任务核实执行者。停派、完成任务并处理原绑定后，用 `tomcat multica disable` 撤销，再按提示重开。没有安装真 Kiro 时，恢复默认不代表仍有 Kiro 可用。

**复跑 macOS 排队恢复**（从 `tomcat/` 执行）：准备原版 Multica Desktop 0.16.0、含 `v0.13.0` 对象的 Multica Git 仓库、Go 1.26.9、Python 3.9+、PostgreSQL 17 + vector。

```bash
cargo build --locked --bin tomcat
python3 scripts/verify-multica-restart.py --repo ../../multica
```

可用 `--pg` 指定 PostgreSQL bin 目录，`--binary` 指定刚构建的 CLI。脚本从 `35b54a374` 临时导出服务端，构建迁移工具及带原版 TestMain 路由的测试程序，使用临时数据库、独立 HOME、profile 和回环模型。先复现 Daemon 在线、Kiro 离线的聊天排队，再用仅测试构建可用的安装驱动执行生产配置逻辑。分别验证重启首轮注册、运行中周期发现和再次重启不重复回复。仅模拟 Desktop 的启动环境，不操作真实菜单、GUI 登录域、账号或工作区。

**本次隔离验证（macOS Intel）**：`122478446` 原版 Daemon，重启组原 Kiro `41d8b6b5…`、任务 `…8cbab435`，安装后重启并在首轮注册，2.9 秒完成；不重启组 `0b3c912e…`、任务 `…6dd8cfa2`，同一进程 122.9 秒完成。两组都再次重启，仍是原运行时、一次请求和一条对应回复。时间为本次测量，不是服务承诺。任务过期、主动停用、网络或并发问题、之后另装同名程序不在保证范围。需要真 Kiro 时先撤销。

**旧版环境变量方案验证（历史，macOS Intel）**：下列记录不是当前按名发现的验收依据。

在独立 HOME、具名 profile、专用健康端口、临时 PostgreSQL 和本地模型下，用 v0.13.0 源码服务端（`35b54a374`）普通成员和 Desktop 0.16.0 内置 Daemon（`122478446`）验证：测试启动器给子进程传入专用入口，内置 `kiro` 私有注册，无自定义 Profile，版本 `tomcat-compat-kiro 0.2.26`。只列出有凭据的两个模型，显式 B + `xhigh` 的任务完成，长任务取消后确认写进程退出、文件停增。启用时同名 Kiro 替身调用为零，去掉变量重开隔离 Daemon 后恢复调用。此处验证的是原版 Daemon 路由，不在正式账号执行启用或撤销，不涉及公司任务。复测时使用单独的环境和启动参数，不能仅靠临时 HOME 隔离 `launchctl`。

### 独立自定义 Profile（管理员）

1. 在 daemon 所在机器、同一操作系统账号下准备包含此功能的 Tomcat 构建，保存可用的模型和凭据。使用绝对路径检查 `tomcat compat kiro --version` 和 `tomcat compat kiro acp --help`。本次开发构建自报 `0.2.24`；同版本号的旧安装不一定有此命令。若已有共享服务无法回显兼容设置，先排空工作，再由维护者升级服务；CLI 不会自动重启。
2. 确保 Multica daemon 已在目标工作区上线，且满足原版的内置运行时探测要求。创建自定义 Profile 不会自动安装软件，也不能替代 daemon 首次注册。验证环境使用独立的内置版本探测夹具，未验证空白机器只装 Tomcat 能否启动 daemon。
3. 工作区 owner/admin 为该机器创建独立 Runtime Profile：

| 字段 | 填写内容 |
|---|---|
| 显示名称 | `Tomcat` |
| 基础运行时 | `Kiro` |
| 命令 | `tomcat compat kiro`（若 daemon 找不到 `tomcat`，将这一行的 `tomcat` 换成可执行文件的绝对路径，路径含空格时用双引号括住路径） |

网页只有一个「命令」输入框，填完后核对下方预览：可执行文件是 `tomcat`，参数是 `compat kiro`。只有直接调用 API 时才拆成 `command_name: "tomcat"` 和 `fixed_args: ["compat", "kiro"]`。不要填写 `acp` 或 `--trust-all-tools`，Multica 会按需追加。刷新模型后，把测试智能体绑定到新 Profile。要精确指定推理强度，请**同时选定模型和该模型支持的档位**。

## 2. 每个智能体独立设置

智能体「自定义参数」页的命令预览可能以 `kiro-cli acp` 开头，这是基础运行时的预览，不代表实际启动了 Kiro。实际可执行文件以自定义运行时配置为准。以下参数在智能体页逐项添加：

```text
--mode=plan
--plan-review=auto
--question-policy=recommended
--plan-start=auto
```

这表示以规划模式接手、保存后自动评审、普通问答采用推荐项、明确要求开工时省略额外询问。**保存或评审不会自动开工**，以上参数也不授予工具权限。省略 `--mode` 时，新会话为聊天，旧会话保留已存模式。手动问答、评审和开工询问需要同机、同账号且观察同一项目会话的 Native 客户端，例如 VS Code；无观察端时可取消等待。

- **授权**：Multica 的 Kiro 客户端会对 Tomcat 类型的单次许可自动选允许。此入口不把它当审批人。已有策略允许或拒绝的操作照旧；需要确认的操作直接拒绝，不把工具预览交给宿主，也不允许旁观者代批。请勿为接入而全局放宽权限。只配置可信 MCP 服务。
- **技能和项目说明**：使用任务目录下已有的 `.kiro/skills` 作为本连接附加根；显式 `--skills-dir` 优先，须是绝对可读目录。没有目录则不添加。隐式目录解析到任务目录外时启动失败。原有项目资源和 `AGENTS.md` 仍走 Tomcat 自己的读取流程。普通 `tomcat acp` 不会自动追加该目录。
- **可用模型**：探测和选模使用与原生界面相同的判断，只列出运行中服务的模型目录里已有凭据的模型。探测不会刷新其他会话。请通过运行中服务的密钥设置添加或清除密钥，直接编辑 `.env` 不会立即更新服务凭据。手工从配置中删除的模型在目录重载前可能仍可见，但切换时原生命令会再检查配置并拒绝已删除的模型。
- **推理强度**：模型或档位设置失败后，本连接不能继续执行。未收到档位时保留原有会话设置；更换实际模型时按原逻辑清除不再适用的设置。Multica 可能在启动前按默认模型过滤档位，Tomcat 无法还原未送达的值。清空宿主选择不等于重置旧会话。
- **续接**：保留相同项目、目录和会话 ID。更换目录、权限不足或会话忙时不能当作历史不存在。另一连接正在工作时可能返回 `busy` 或 `session_in_use`，不要用新会话强行覆盖。

### 续接耗时与复测

`compat kiro acp` 和标准入口都按文件顺序分批回放历史。宿主即使不展示旧消息，也要持续读取 `session/update`，等 `session/load` 成功再发送新指令。不要把回放通知当成新任务产出。

在 28 MB 合成历史上，Kiro 入口冷载中位数从 13.19 秒降至 1.08 秒，驻留加载从 12.76 秒降至 0.89 秒。每组 5 次，从发送 `session/load` 开始计时，不含启动和初始化。现场 Daemon 的 `resuming session` → `kiro session created` 还包含启动等开销，不能直接等同。详见[测试条件和两入口对照](../shared-serve-and-acp-host-integration.md#sessionload-的历史回放与复测)。在 `tomcat/` 复测：

```bash
cargo test --release --locked --test acp_stdio_e2e acp_large_history_perf -- --ignored --nocapture --test-threads=1
```

### 任务用量

```text
两次主模型请求 → Tomcat 本轮：含缓存输入 200 + 输出 40 = 240
              → Kiro 四项：普通输入 165 + 输出 40 + 缓存读 30 + 写 5 = 240
同会话下一问  → 只报新用量 47，不报会话累计 287
```

`compat kiro acp` 在已受理的 `session/prompt` 正常完成或返回取消时，仅在终态 `result.usage` 附上本轮实测值，不在流式更新中重复发送。缓存读写从输入中扣出单列，推理不从输出中另加；上游没给的缓存项省略。部分请求缺失时只报已知数，整轮无实测、错误响应或进程提前退出时不保证有用量。Multica 按有效模型归属，宿主收到用量不代表 Daemon 已上报或平台已入账。

只更新启动器或 CLI 不会替换已运行的 Tomcat 共享服务。升级该服务时，请先排空所有任务，再由用户在 VS Code 主输入框发送 `/restart`。这与切换 Multica 的 Daemon 绑定是两件事。回退不要求迁移历史；旧版服务不会提供新字段。

## 3. 任务收尾、回退与适用边界

```text
Multica：正常结束或取消 → 立即请求强制结束 CLI 进程组，不等待服务确认
Tomcat 共享服务：检测到连接断开 → 异步取消该连接的任务并回收后台进程
```

原版 Multica 的 Kiro 后端在正常收尾时关闭标准输入，紧接着取消进程上下文；取消任务时也会触发强制终止（Unix 上为 `SIGKILL`）。被终止的是本次连接的 CLI，不是独立运行的共享服务。**界面显示已完成或已取消，不代表后台工具已经停止写文件。**

同一会话忙时会拒绝其他控制端，但会话锁不能保护不同会话共用的目录。请串行分派同一目录的写任务，确认旧任务停工再复用。独立 worktree 能减少并发写入冲突，但宿主可能在停工前归档或回收工作树。实测耗时不是安全等待阈值。需要严格交接时，请使用有清理确认的[原生 Adapter](./multica-tomcat-acp-integration/README.md)。

回退：停派、排空任务并确认工具退出，把智能体切回原来的运行时及模型配置，最后停用或删除测试 Profile。不要原地改 Profile 类型，不保证跨类型自动续接。

## 4. 验证记录

**Windows x64，主模型用量（2026-12-17）。** 在隔离 HOME 中，使用 VSIX 内的 Release CLI 启动前台共享服务，校验服务映像、包内程序与构建产物字节一致。用原版 Multica v0.16.1（`c0409c2`）的 Go `agent.New("kiro", …)` 调用配套启动器，模型为本地 `usage-fixture`。按 `tests/fixtures/serve/kiro-usage.json` 回放，第一次通过工具往返产生两次模型请求，第二次由新进程续接相同会话。`Result.Usage` 只包含目标模型，按普通输入、输出、缓存读、缓存写分别为 `(165,40,30,5)`、`(28,7,10,2)`；本地累计输入 240、输出 47。这是宿主实收的验证，平台另验如下。

**Windows x64，隔离平台逐任务入账（2026-12-17）。** 使用 Desktop 自带的原版 0.16.1 Daemon、独立 HOME 和 profile、同版本官方 Go 测试路由、全量迁移的临时 PostgreSQL 17.12 和专用测试账号。通过聊天 API 向同一会话依次发送两条消息，使用内置 `kiro` 和上述本地模型。两个不同任务均完成，Tomcat 会话 ID 一致，Daemon 各记录一次 `models_with_usage=1`。按任务 ID 查询 `GET /api/tasks/{taskId}/usage` 并核对 `task_usage`：每个任务恰好一条目标模型记录，四项与上例相同，分别合计 240 和 47，第二次没有重复上报累计值。退出前活动任务、待回传和回传失败均为 0。这里验证的是任务明细，不是小时聚合、费用结算、Desktop 界面、公司线上环境或 macOS 实测。

macOS x86_64，开发构建和本地 HTTP 模型夹具；官方 Go 测试路由、隔离 PostgreSQL 17、真实 daemon、机器绑定 Profile。未接触公司数据或真实付费模型。两版均通过模型查询、指定模型和 `xhigh`、Issue 首次执行、评论续接同一 ID、取消后再派发、恢复原绑定及移除 Profile。两模型的可用档位分别为 `low/medium` 和 `high/xhigh`，缺密钥的第三个模型未列出。模型端直接核对主请求，不依据界面显示推断。

浏览器复核：通过 API 在隔离环境创建配置和任务，使用各版本原版 Web 页面查看结果。v0.13.0 核对了自定义运行时、智能体四项参数、模型与思考档位菜单、桌面与窄屏任务页；v0.15.1 复核了桌面任务页。两版中 `local/b` 对应本地回显模型 `wire-b`，首轮与续接均收到 `xhigh`，同版两次运行的 `session_id` 一致。未通过网页点选保存或取消。

**续接反例（两版均复现）**：默认模型 A 仅支持 `low/medium`，历史模型 B 支持 `high/xhigh`。首次明确选 B 和 `high`，续接时清空模型并改成 `xhigh`，主请求仍是 B 的 `high`。首次就设为 B 的 `xhigh`，续接不指定模型则仍为 B 的 `xhigh`。因此不要靠清空模型后单改档位切换强度。

| Multica 正式版 | 冷探测 | 首次 / 续接首条文本 | 直接取消后端返回 / 观察到写进程退出 |
|---|---:|---:|---:|
| `v0.13.0` (`35b54a374`) | 255 ms | 1.77 / 1.40 s | 2.3 / 143 ms |
| `v0.15.1` (`ad2c3d2f2`) | 410 ms | 1.95 / 1.21 s | 3.2 / 119 ms |

上表是原版 Go 后端直接启动 CLI 的单次样本。另经真实 daemon 发取消请求，两版 API 分别约 65 / 37 ms 返回；发出后续评论后检查，分别在约 3.77 s / 155 ms 时已观察到写进程退出，后续主模型请求分别在约 5.02 / 1.11 s 到达。检查包含额外 API 往返，只是观测上界，不是精确停工时间；未测公司调度、同目录强制重用及工作树回收顺序。未验证 Linux、Windows 和其他 Multica 版本。

另用同一个本地模型、分别隔离的 HOME 直接对照 CLI：标准路径 `serve models` 离线探测 157 ms，Kiro 首次探测含共享服务启动 334 ms；两边预先启动服务后，从启动 ACP 客户端进程到首条文本分别约 1.80 s 和 2.04 s。这不是重复采样的性能基准；两种探测是否启动服务不同，不能把差值都归为协议开销。

从 `tomcat/` 目录复跑 Tomcat 侧离线协议与隔离测试：

```bash
cargo build --bin tomcat
cargo test --test acp_stdio_e2e --test acp_observer_e2e -- --test-threads=1
```

宿主复核：在一次性工作区按上述配置刷新模型，执行一个测试 Issue、追加评论并比对两次运行的 `session_id`；在模型夹具核对模型和 `reasoning_effort`。另让测试任务持续写入临时文件，在写入期间取消，分别记录 API 应答、写进程退出及后续任务开始时间，核对文件不再增长，再演练回退。不要在真实项目运行写入试验。
