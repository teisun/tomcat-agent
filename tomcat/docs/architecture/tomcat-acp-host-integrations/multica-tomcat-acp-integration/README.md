# Multica v0.13.0 接入 Tomcat：公司二开迁移说明

```text
Multica daemon / task workspace
            │
            ▼
     Tomcat Backend
            │  ACP v1 / stdio
            ▼
   tomcat acp → 共享 tomcat serve
                         │
                  Tomcat 模型与代理配置
```

这是一份**只针对 Multica** 的独立迁移包。它包含 Tomcat backend、Multica 运行时登记、执行目录/技能接线、数据库迁移、测试和无密钥配置示例；不修改公司仓库，也不依赖其它宿主资料。

## 1. 版本与范围

适用基线：[Multica v0.13.0](https://github.com/multica-ai/multica/releases/tag/v0.13.0)（`35b54a374`）。从 [PR #10660](https://github.com/multica-ai/multica/pull/10660) 的 `30412b029` 提取 Tomcat 改动，未把新版 Multica 整体合入。最低 Tomcat CLI 版本 **0.1.97**。此包提供源码，不含可执行文件、账号和密钥。

| 要合入的内容 | 来源 | 目标数 |
| --- | --- | ---: |
| 运行时、前端 MCP 登记、指标、迁移 | `existing-files.patch` 和 `new-files/` | 17 |
| 单测、协议样本、显式启用的集成测试 | `tests/existing-files.patch` 和 `tests/new-files/` | 21 |
| 版本对应的六种文档语言、工具清单和首页文案 | `docs.patch` | 51 |

目标逐项见 [FILES.md](FILES.md)，来源和 SHA-256 见 [manifest.json](manifest.json)。验证范围见 [VALIDATION.md](VALIDATION.md)，公司验收用 [ACCEPTANCE.md](ACCEPTANCE.md)。

## 2. 先核对公司代码和迁移记录

**为什么有数据库迁移？** daemon 自动发现本机 CLI 和 ACP 通信本身不需要改表。完整接入还允许用户保存自定义运行时（例如指定命令和固定参数）。这时服务端会把 `tomcat` 写入 `runtime_profile.protocol_family`；原版 v0.13.0 的 `CHECK` 约束不允许这个值。迁移只重建该约束，不新增表或列，不改历史行。仅接入内置运行时是另一种裁剪方案，需同时限制自定义配置的入口和 API，不能照搬完整包后只跳过 SQL。

- **首次接入**：在隔离分支核实公司实际基线，检查同名文件、运行时注册、数据库迁移编号和白名单。补丁不应用于运行中的服务或二进制文件。
- **从旧包升级**：不要把两版补丁叠加。若已接入 Tomcat，先比较现有实现并只合入差异；复用 v0.13.0 自带的 `Session.CleanupRequired`、`cleanup_unconfirmed` 和取消交接，不再补写这些定义。旧包的 584 与官方 `584_quick_action_optional_target` 同号；若公司已执行旧迁移，先核对历史和实际表结构，不改已执行文件、不篡改 ledger、不盲目执行 down。已经具备等价的 Tomcat 约束时不要重复迁移。
- **首次迁移编号**：官方最大编号为 755，本包示例为 **756**。若公司已有后续迁移，选公司序列下一个空号，同时改 up/down 文件名和 `tomcat_migration_test.go` 的三处引用。前置白名单来自 `656_runtime_profile_add_amp.up.sql`，若公司另有改动，测试也要改用实际前态。
- **白名单**：up 只增加 `tomcat`，down 恢复原列表、保留历史行。保留 `devin`、`zcode`、`droid`、`amp` 及公司自有协议；`museapp` 是内置 HTTP 后端，不是可自定义的协议。先在隔离数据库验证升级、回退与再升级。

## 3. 在干净的官方基线上重放

以下从 Multica 仓库根目录执行，要求 Python 3、Git 和 LF 检出。仅用于原版基线；公司二开分支请按上述清单逐项比较。将包解压到目标仓库以外的目录。

```sh
set -eu
PKG=/absolute/path/multica-tomcat-acp-integration
test "$(git rev-parse HEAD)" = 35b54a3742bb51bdf5ffa688655367ec98044862
test -z "$(git status --porcelain)"
for patch in existing-files.patch tests/existing-files.patch docs.patch; do
  git apply --check --whitespace=error "$PKG/$patch"
done
python3 - "$PKG" <<'PY'
import hashlib, json, pathlib, shutil, sys
pkg = pathlib.Path(sys.argv[1])
host = json.loads((pkg / 'manifest.json').read_bytes())['host']
for entry in host['files']:
    file = pathlib.Path(entry['path'])
    if entry['status'] == 'A' and (file.exists() or file.is_symlink()):
        sys.exit(f'目标已存在：{file}')
for entry in host['files']:
    if entry['status'] == 'A':
        file = pathlib.Path(entry['path'])
        file.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(pkg / entry['delivery'], file)
PY
git apply --whitespace=error "$PKG/existing-files.patch" "$PKG/tests/existing-files.patch" "$PKG/docs.patch"
git diff --check
```

`docs.patch` 与运行逻辑分离。公司若定制了官网，单独合并文档、环境变量和工具数量，避免覆盖现有文案；完整上游文档检查依赖这些变更。分别重建服务端、执行机 daemon 和使用共享组件的客户端；只替换 `tomcat.go` 或只升级服务端都不够。部署前安排停派和重启窗口。

## 4. Runtime profile、Agent 和工作目录

创建 runtime profile 的最小 API 请求体：

```json
{
  "display_name": "Team Tomcat",
  "runtime_type": "tomcat",
  "command_name": "tomcat",
  "fixed_args": [],
  "enabled": true
}
```

不要把 `tomcat acp` 放进 `command_name` 或 `fixed_args`。backend 实际启动形态是：

```text
<resolved command> <filtered fixed_args> acp <filtered agent custom_args>
```

`acp` 由 backend 追加；`acp`、`serve`、`--help`、`--version` 等重复/探测参数会被过滤。runtime profile 不负责保存 cwd、model 或 env。

Agent 绑定和执行参数分别负责：

- `agent.model`：可选 Tomcat 模型 ID；空值使用 Tomcat 自己的默认模型；
- `agent.thinking_level`：下次新建或续接任务的推理强度；空值是 Default，重新继承 Tomcat 默认，不是关闭推理；
- `PUT /api/agents/{id}/env` 的 `custom_env`：只放允许的任务环境变量，不放 `HOME`、`PATH`、`TMP` 或 `MULTICA_*`；
- task 的 `local_directory`：决定 cwd，支持 `in_place` 或 `worktree`；
- `mcp_config`：由已有 ACP MCP 流程构造并按能力过滤；
- `ResumeSessionID`：恢复时使用标准 ACP `session/load`，不是 Hermes 的 `session/resume`。

cwd 必须是执行 daemon 上的现有绝对目录，backend 同时用于 ACP `session/new/load` 和子进程工作目录。不要让共享 Tomcat serve 的进程 cwd 充当任务 cwd。

Windows 可能传入 `=C:=C:\work` 等隐藏环境项。Tomcat 会拒绝这类变量名，导致 `invalid connection environment` 和 `initialize failed: EOF`。只在启动 `tomcat acp` 子进程前移除以 `=` 开头的整项，不修改系统环境，也不删除值中带 `=` 的正常变量。

## 5. Tomcat 执行账号配置

在真正运行 Multica daemon 的系统账号/服务环境中准备 Tomcat，而不是只在开发者交互 shell 中准备：

```sh
tomcat init
tomcat model list
tomcat model key set company
tomcat model default company-model
tomcat serve start
tomcat serve status
```

`tomcat acp --help` 必须包含 `--skills-dir`。模型片段见 `examples/models.fragment.toml`，实际地址、协议、模型名和 Key 槽必须按公司网关替换。Key 不写入仓库、runtime profile、任务 prompt 或日志。

Tomcat 正式共享后台使用保存的 `llm.proxy` 或系统代理；Multica agent 的 `HTTP_PROXY` 等环境变量不会被转换成共享后台的模型代理配置。任务 bash/stdin MCP 环境仍按 Multica 原规则运行。

`AGENTS.md` 和 `.agents/skills` 由 Multica 既有 execenv 写入/清理。不要把 runtime brief 拼进 prompt，也不要为了测试给 agent custom env 设置 HOME；daemon 的 HOME、Tomcat 数据目录和模型凭据应在服务账号/部署层安排。

### 5.1 发现模型与错误反馈

```text
创建页/显式刷新 → 原 Query/daemon → runtime executable + prefix + serve models
                                  → 保存目录/凭据 → 原 ListModelsPayload
Tomcat adapter → 仅保留有凭据的原始ID/provider → 原菜单 → agent.model → ACP
失败 → adapter error → 原 daemon failed/error → 创建页原有失败原因/手填提示
```

在 daemon 的实际账号与目录下执行 `tomcat serve models`，而不是开发者 shell 中的另一份 `tomcat`。该命令不用已运行服务，不建会话、不调用模型/MCP；保留配置校验可能初始化常规temp目录的既有边界。文本 `tomcat model list` 的shell视角不变。目录包含 `models/defaultModelId/utilityModelId` 及可选warnings；adapter 消费 ID/provider/keyPresent，以及 `supportedReasoningLevels` 和 `defaultModelId`，不把端点、Key 槽或偏好传到服务端。

- 保存/删除凭据或修改目录后点刷新；adapter不加缓存，不要求重启daemon。
- 目录只证明本地配置及凭据存在，不证明网关、余额或网络可用。
- 零可用模型、坏配置/JSON、15秒超时、旧命令不支持都报告错误，不伪造空成功或假模型。
- 创建页复用现有错误标题、原因、刷新、手填ID和默认路径；不新增toast。详情页首次失败可能空态、刷新失败可能保留旧列表而无原因，保持原状。
- 新任务按 `agent.model` → `MULTICA_TOMCAT_MODEL` → Tomcat 默认选择模型，不默认取列表第一项。新任务和显式指定模型的续接仍按启动时的模型目录校验推理强度。
- 未指定模型的续接以会话保存的模型为准。daemon 只查询 `agent.DeferThinkingLevelCheck`；Tomcat Adapter 声明何时延后校验，在 `session/load` 后按实际模型确认推理强度，确认失败不发送 prompt。未声明此能力的后端沿用原校验。
- 使用统一入口版本的 Tomcat 时，默认入口是执行账号的 `~/.local/bin/tomcat[.exe]`；VS Code 包内文件只作安装/更新素材，不再维护 standalone/bundled 两条默认运行路径。显式 `tomcat.path` / `MULTICA_TOMCAT_PATH` 覆盖仍保留。
- 构建成功不等于安装，安装不等于运行服务已切换。正式安装、PATH 和重启由用户另行安排；重启会停止全部共享任务，插件维护不会自动重启后台。
- Multica 使用原生命令 `multica daemon start --profile local-tomcat` 和已有 PATH/登录 shell 发现，不再需要 Tomcat 专用启动脚本。先检查已保存 profile 的 daemon 状态，启动后再确认 `running` 且包含 Tomcat；发现成功不等于注册或接单成功。本迁移包不执行登录、安装或 daemon 启停。

### 5.2 启动策略与实际执行入口

四项策略通过既有 agent 启动参数（`ExecOptions.CustomArgs`）原样传入：

| 参数 | 含义 |
| --- | --- |
| `--mode=chat/plan` | 显式指定新建或恢复后的模式；省略遵循 Tomcat 原有规则。 |
| `--plan-review=ask/auto/skip` | 保存后询问、自动评审或跳过评审。 |
| `--question-policy=manual/recommended` | 人工回答或选择显式标记的推荐项；推荐答案不是开发授权。 |
| `--plan-start=ask/auto` | 明确要求开工时保留或省去额外确认；保存计划不等于开工。 |

不新增对应的 `TOMCAT_ACP_*` 环境变量，也不由 Go 改写成布尔值。manual 等待沿用同机、同 HOME、同项目的 VS Code observer；Multica 不新增答题入口，无 observer 时继续等待，取消须撤回真实待答卡片。

部署前以 daemon 账号检查 `tomcat acp --help` 和运行中的服务。内建 runtime 在握手前、stdout 为空、未超时且退出码恰为 2 时，报告参数错误及实际执行路径，保留恢复引用；自定义命令、有 stdout 或其它退出码不能套用这条例外。

同一后端只保留桌面 daemon 或一个 CLI profile 执行 Tomcat。启动前分别核对状态；更新 PATH 或安装文件不会改写已运行 daemon 继承的 `MULTICA_TOMCAT_PATH`。若仍指向旧 VS Code 扩展目录，应由用户安排切换和重启，不由本包自动安装、重启或回退到另一份二进制。

### 5.3 推理强度：下次任务生效，不改别的会话

```text
Multica：选择模型/强度 -> 保存智能体 -> 下次新建或续接任务
                                           |
                           new/load -> model -> effort -> prompt
                                                   |
                             设置失败或未确认 ------+--> 报错，不执行
```

- 档位和默认模型来自现有 `serve models`。没有档位的模型不显示强度控件；不拿目录第一项冒充默认模型。
- **High/Low 等明确档位**写入当前 Tomcat 会话。两个智能体使用同模型时可以各选不同档位，ACP 不修改共享模型默认；恢复会话保留选择，每次续接仍会应用当时的智能体配置。
- **Default** 在 ACP 中发送 `effort=default`，清除会话覆盖并继承 Tomcat 模型默认。`off` 若在目录中，是一个档位，不是 Default。切到不同模型时清除旧覆盖，再应用新选择；重复设置同一模型不清除。
- 严格先设置模型，再设置强度，确认回显后才发任务。非空要求没有 `effort` 选项、被拒或未确认时明确失败，不发 prompt、不另建会话重试；恢复失败保留原会话引用，新会话设置失败不保留新引用。
- CLI 低于 0.1.97 会被版本检查拒绝。升级 CLI 不会替换运行中的共享服务，须在确认没有活动任务后另行重启。以实际 ACP 会话返回的选项为准。
- VS Code 在任务开始时刷新同会话模型/强度，不承诺无任务时跨窗口即时同步。计划预览显示该会话的有效值；手动修改和 CLI `/effort` 仍保存模型默认，并清除目标会话的同模型覆盖。部分失败如实报告“默认已保存，但本会话覆盖未清除”。
- Tomcat 现有限制不变：`llm.thinking.enabled=false` 或 `level=off` 时，有声明档位的模型按原策略取最低档；classic Anthropic 的固定 `max_tokens` 预算可覆盖档位预算。目录两端一致，不为 ACP 另做过滤；本地声明不证明中转站接受或转发参数。
- 新建或显式选模型时，过期档位沿用宿主的告警和默认值逻辑。未指定模型的续接不按全局默认模型预先丢弃档位，改在 `session/load` 后用原会话的能力校验。

## 6. 取消、恢复和 Windows

- 单任务取消关闭 ACP forwarder stdin，等待 Tomcat 清理确认；超时才杀掉 backend 自己拥有的进程树，并明确记录共享服务清理未确认。不能把强杀写成“服务内所有工具已停止”。
- 正常完成要等 forwarder 实际退出后再交给 Multica 做 worktree 清理，避免目录提前删除。
- daemon 原有 30 秒 handoff 不延长为 adapter 的 65 秒 grace；超过 handoff 或未交付清理结果时，以 `cleanup_unconfirmed` 阻断本次自动继续，并保留 worktree、运行时文件和诊断。不要在人工确认残留进程前重新派发到该目录。
- 复用 v0.13.0 原有 daemon 停机和清理机制。daemon 停止并不能单独证明共享服务内的所有工具都已停止。
- 已完成的 turn 不被迟到的 cancel 改写；`session/load` 失败只有结构化 unknown session 等情况才进入宿主的 fresh/resume 拒绝流程。
- Windows 下 Multica Job 可能不允许 Tomcat ACP 再脱离创建共享服务。执行任务前在相同账号和配置目录的独立终端执行 `tomcat serve start`，再派任务；不要修改 Job 权限绕过这个边界。
- 这是同一台执行机器上的本地进程和本机 IPC，不是让浏览器直接访问远程 Tomcat。远程任务必须把 daemon、Tomcat 和 cwd 一起部署到目标执行机。

### 6.1 Sharing a session with VS Code

```text
Multica 的 ACP 轮次 -> 同一 serve 会话 -> VS Code 同项目打开并持续收流
  VS Code：待发 / 立即发送插话 / 停止 / 附件准备
  会话静止：VS Code 写入接手 -> 引用并修订原计划
  新 Multica 任务：session/load 接回原会话 -> 新轮
```

需要支持 `shared_session_input` 的 Tomcat 服务和匹配扩展；旧服务仍只读。`access` 仅表示是否宿主，不再由 `origin` 永久限制输入。插话、停止、附件准备不换宿主；其它写入和 ACP load 仅在旧活宿主没有活工作时接手，并切换执行环境、私有 MCP、确认路由与交互策略。会话历史、模型、模式、planId 与计划文件不变；VS Code 恢复人工确认策略，不自动开工。删除不接手；他端活宿主（含空闲）仍会阻止，断开后的 ACP 来源本身不阻止。

运行提示只显示当前宿主名称，例如“正在 multica-agent-sdk 中运行”；名称取当前连接上报值，不沿用会话创建来源，也不硬编码品牌别名。接手、换宿主或断开会同步更新/清空；未上报名或旧服务缺字段时显示“正在其他窗口或客户端中运行”，空闲后隐藏，不再附操作说明。

**仅 Tomcat 改动的七个边界（Multica 代码不变）：**

1. 插话原文不出现在 Multica 时间线：Tomcat ACP 实时映射和 Multica `normalizeACPUpdateType` 都不提供该展示；模型会收到插话，原任务期间的后续回复仍回到 Multica，不能把用户输入伪装成助手消息。
2. VS Code 停止当前轮次，Multica 将任务记为 `aborted`（`tomcat.go` 的 cancelled 分支）。
3. Multica 仅在自己的 prompt 期间接收，轮次结束关闭 stdin。VS Code 后续新轮不在 Multica 实时显示；其下次 load 继承历史/计划上下文，但不回放到 Multica UI。VS Code 重试成功也不会把原失败 Task 改成成功。
4. VS Code 正在运行或仍有后台工作时，Multica load 返回 `session_in_use`，不是 fresh 信号；等会话静止后再触发。
5. 删除对话不删计划文件；之后 Multica 收到 `unknown_session`，按其原有恢复拒绝流程新建会话、从 issue 重建上下文。旧对话和计划关联不会自动恢复。
6. 仅网络中断附英文诊断；429、5xx、额度、鉴权等如实返回。是否自动重派由 Multica 决定：其当前策略排除 autopilot、triage、`max_attempts ≤ 1` 等情况，并有次数上限。若有 VS Code 正在显示该会话，符合恢复条件的失败也可触发原有 5 分钟倒计时；新轮开始会取消它。Multica 排队超过 5 分钟时 VS Code 可能先接手，随后 load 仍可能被忙碌状态拒绝。
7. VS Code 接手不继承已结束任务的 `MULTICA_TOKEN`、任务 ID 或临时目录；之后运行 `multica` 使用本机 CLI 登录身份，通常是用户本人，未登录可能失败。若要求 Agent 身份，须另行在 Multica 侧设计有效授权。

**网络诊断是对 Multica 当前分类词表的依赖，不是新重试协议。** serve 的失败 `agent_idle` 携带与 transcript 相同来源的 `failure {kind, phase}`。仅 `kind=stream_interrupted` 时，ACP `session/prompt` 的 `error.data` 附下列不本地化文本，`message` 保留原摘要：

| phase | data |
| --- | --- |
| Connect | `network error: unable to connect to the model provider` |
| Send | `network error: error sending request to the model provider` |
| ReadTimeout | `network error: i/o timeout waiting for the model provider` |
| BodyRead / IdleTimeout / 无阶段 | `network error: model provider stream disconnected` |

网络失败分类由 `pkg/taskfailure/classify.go` 处理，重派由 `internal/service/task.go` 决定。请在公司环境另验恢复、评论和通知。

## 7. 最小验证

使用 Go 1.26.9、Node 22+、pnpm 10.28.2。按宿主说明准备依赖后在根目录执行：

```sh
(cd server && bash ../scripts/go-test-with-agent-cli-guard.sh -- \
  go test -p 1 -parallel 2 -count=1 -run 'Tomcat|^Test(CheckMinVersion|ResolveTaskModelSelectionThinkingLevelWarning|NormalizeRuntimeProviderRecognizesKnownProviders|CleanupRuntimeConfigByProvider|InjectRuntimeConfigPreservesUserContent|PrepareThenCleanupSidecarsRoundTripEmptyWorkdir)$' \
  ./pkg/agent ./internal/daemon ./internal/daemon/execenv ./internal/metrics)
pnpm --filter @multica/core exec vitest run agents/mcp-support.test.ts
pnpm --filter @multica/views exec vitest run runtimes/components/runtime-profile-catalog.test.ts runtimes/components/runtime-profiles-dialog.test.tsx
pnpm --filter @multica/docs exec vitest run
```

迁移测试仅在隔离的 `DATABASE_URL` 下执行；不能把跳过当成成功。按仓库流程生成 SQL 代码并检查差异：

```sh
make sqlc
(cd server && go test -p 1 -count=1 -v ./cmd/migrate ./internal/migrations)
```

受控 ACP 跨仓协议测试（不是付费模型测试）：

```sh
(cd server && MULTICA_RUN_REAL_AGENT_SMOKE=1 \
  MULTICA_TOMCAT_TEST_BIN=/absolute/path/to/tomcat \
  go test -tags=agentintegration ./pkg/agent \
  -run '^TestTomcatSharedServeWithHermesClient$' -count=1 -v)
```

它使用明确的 Tomcat 二进制、隔离 HOME、本地 HTTP fixture 和假 Key，会真实启动并停止**私有**本地服务但不调用外部模型；包含发现零请求、会话清单前后不变、原始 ID/model_name、四项启动策略作用于同一计划，以及人工待答卡片取消后撤回。普通测试仍经过 CLI guard，不会自动发现或启动用户的 Tomcat。

另附 `tests/new-files/e2e/tomcat-model-discovery.spec.ts` 创建页场景。仅在已准备独立 HOME、数据库、daemon、端口及本地模型 fixture 且获授权时运行。需设置 `TOMCAT_DISCOVERY_FIXTURE_ROOT` 与 `TOMCAT_DISCOVERY_EVIDENCE` 等参数；未配置时跳过不算通过，不能复用生产数据。该脚本不是本版公司环境的验收证据。

真实宿主的其它部署验收仍需另外执行：runtime profile → 本地目录 → 新任务 → 单任务取消 → 原目录/会话继续或明确 fresh → worktree 清理。

## 8. 回退和许可证边界

回退前停止派发新任务并等待运行中的 backend 收尾；然后按公司 migration ledger 反向回滚本次代码。不要直接运行全局 `make migrate-down` 来“撤销 Tomcat”，也不要只删除 `tomcat.go` 而留下 runtime type、daemon 探测和 provider 白名单。

本包随附 `LICENSE` 和 `NOTICE`。Multica 来源许可证包含 Apache 2.0 文本及额外的商业托管、品牌和归属条件；公司内部使用、对外托管、产品嵌入和再分发应由公司法务/许可证负责人按公司来源版本判断。本说明不授予额外许可证。

本包只证明来源开源分支的迁移材料完整；公司 GitLab 二开分支、公司 daemon 服务账号、数据库、Windows 环境、代理和发布流程尚未由本包代为验收。
