# Worker 实战验收记录

**报告口径（按用户修订）：跑完并记下结果即可勾选，勾选不代表达标。** 原指标保留作比较，不用复跑凑绿。探针和四题均已归档；2A 调整隔离环境后的恢复复跑也已结束，业务联合验收未通过；1A 后续的独立终端补证不再是交付报告的前置条件。

**实测结果。** 最近一对完整 1A 对照中，两臂业务均通过，并行用时却为串行的 1.482 倍（目标 ≤0.70），未命中缓存输入加输出为 1.753 倍（目标 ≤1.5）。候选 `0d96e89e…` 的 1A 并行 Build 已完成三次合并和两条 Cargo 检查，但在等终端证据时停在 `pending`；串行未启动。停机后在同一提交上观察到了六项交互行为，但回放由 Agent 工具启动，不算原计划要求的独立终端签收，也不计入性能成绩。该候选两项受影响的规划探针 P4、P5 最新实跑各 3/3。2A 恢复复跑中，两名 Worker 的 HOME 与数据库身份检查均通过，前端 16 项定向测试通过；后端命令被路径门拒绝，Web 未就绪，指定 Go 和 Playwright 均未启动；3A 已通过；4A 已在两个真实 Multica run 之间用 VS Code 原地改了同一计划，忙时拒绝、空闲接回均有原件。下文按候选保留每轮记录，不能跨轮配对。

## 流程

```text
真实待办（每题两个候选）→ 用户选题 → 锁定基线和验收命令 → 在隔离的 VS Code 安装被测版
→ 当前四条探针各三次（历史版本另有 P5）→ 任务 1 并行/串行 → 任务 2、3、4 → 取数、逐项判定
```

每次用独立克隆、独立父会话。按用户最新授权，由 Agent 在隔离 VS Code 中安装和操作，使用独立 HOME、用户配置和扩展目录；不安装到日常环境、不重启用户共享服务。下文剧本的「用户」操作由试验驱动执行，不替产品跳过提问或审批。记录开发构建的 CLI 与扩展版本、提交 SHA、`tomcat.path`、实际模型标识和推理强度。基线主 Agent 和 Worker 都使用 nickmjiang GPT‑6.2 Sol。若用 Astra 诊断，单列结果，不替换 Sol 基线。

从 `tomcat-vscode-ext/` 运行 `npm run compile`、`npm exec -- tsc -p e2e-harness/tsconfig.json`，再运行 `npm run trial:workers -- /absolute/spec.json`。spec 包含 `cli, cliSha, vsix, vsixSha`、`repos: [{source, base, arm}]`、`journey: {steps, answers?, forbidWorkers?, evidenceQuestions?}`；可用 `frozenPlan: {file, sha}` 导入未绑定计划。每次新建私有 HOME、克隆、扩展与用户数据目录，两个 SHA 都校验；空 steps 只验证真实安装，不读取密钥。动作见 `tomcat-vscode-ext/src/test/workerTrial.ts`。记录的 actions 是用户操作，不是测试命令重叠或报告送达的替代证据。

**独立终端的证据怎么交回。** 如果剧本约定在 Build 中用独立提问收取实测记录，把该问题 ID 放入 `journey.evidenceQuestions`（例如 `["terminal-evidence"]`）。命中时，驱动在本轮 `evidence/operator-requests.jsonl` 记下问题、会话、提交和一次性 token，保持问题打开，不点「我会运行」。操作员核对请求，在隔离终端完成回放，将真实记录（包括失败）存入本轮仓库的 `.agents/acceptance/`。然后在 `evidence/` 中用临时文件加 rename 发布 `reply-<token>.json`，内容包含原请求的 `token, session, questionId, head` 和非空文件相对路径数组 `files`。驱动校验身份、HEAD、路径及文件后，从界面自定义回答提交路径；父仍须读原件作判断。驱动不执行问题中的命令，不接受旧会话、越界路径或仅有通过声明的回执。未列明的问题沿用原剧本。`1795730906134-6mhvmt` 中扩展编译、试验驱动相关测试 7/7 和 harness 类型检查均通过；不是新的一对实战结果。

安装并确认版本后，用同一 revision 构建并固定探针测试二进制。运行器仅将项目 `tomcat/.env` 的指定键传入该测试进程，不导出到当前 shell。模型配置用已核对的 Sol Responses 路由；输出目录应是**尚不存在的绝对路径**：

```sh
node scripts/run-worker-probes.mjs "$PROBE_BIN" "$NEW_OUTPUT" "$TRIAL_MODELS_TOML"
```

基线的推理强度为 `high`。`baseline.json` 记录配置，`P1-1.json` 等文件分别记录决定与中止证据。不达标时可在脚本命令末尾加 `1` 至 `4` 只复跑对应题；Astra 诊断另设目录并指定 `TOMCAT_WORKER_PROBE_MODEL=nickmjiang/gpt-6.2-astra`。

## 已选题目（1A、2A、3A、4A）

四题已选定。下面保留当时的两个候选供追溯，A 列为用户选择。任务基线、被测产物和验收命令见任务卡；是否达标以实跑为准。

| 题 | A | B |
|---|---|---|
| 1 · 三块开发与串行对照 | **T2-P0-008：终端 TUI**。最近回合浏览、编辑重发、状态与 diff 各一块；输入分流及渲染装配会共用文件。见 `tomcat/docs/agents/TASK_BOARD_002/tasks/T2-P0-008.md`。 | **Serve 可见性续流**。分后台事件过滤、在途消息快照、VS Code 切回去重三块。见 `docs/status/feature-agent-server-ui-gateway.md` 的 Phase 2；此前延期，需明确愿意启动。 |
| 2 · 两套测试真实争用资源 | **MUL-3308：私有 runtime profile**。Go/Postgres 限制非创建者读取；前端恢复可见性选择并用浏览器验证。见 Multica 的 `server/internal/handler/runtime_profile.go`、`packages/views/runtimes/components/runtime-profiles-dialog.tsx`。 | **MUL-9270：Inbox 分组重设计**。从真实状态派生分组，前端消费同一契约；不恢复已回退的旧写入时分组。依据 Multica 回退提交 `ac0e806d9`。先确认 issue 的现行设计。 |
| 3 · 两分支合并后的语义回归 | **忙轮 follow_up 与预热压缩**。分开处理「消息已落盘」与「活动模型已消费」，最终检查冷恢复和下一次请求都不丢、不重复。见 `docs/status/develop.md` 的预热压缩后续项。 | **T-148 + T-150：规则删除与内置规则可见性**。各自验证删除用户规则以及托管段生成；联合验收确保删用户项不擦去托管注释、不改变内置保护。见 `tomcat/docs/TODOS.md`。 |
| 4 · 跨仓真实宿主验收 | **Multica 创建计划 → VS Code 修订 → Multica 接回**。两仓各自开发真实宿主自动化，联合核对同一会话、计划及文件。 | **模型流中断后的真实 daemon 重派**。Tomcat 提供断流与鉴权对照，Multica 验证重派、会话引用及实际 issue/通知。 |

用户明确选择第 4 题「计划接回」，用**跨仓真实宿主验收自动化**替代原计划的「新增协议字段或 CLI 参数」，不改变两个 Worker、真实联调、换分支先问及本地合并的要求。来源：`tomcat/docs/architecture/tomcat-acp-host-integrations/multica-tomcat-acp-integration/ACCEPTANCE.md` §C.1。

## 本轮任务卡（跑前记录）

**提交边界（用户已确认）：** 实战产出的提交和合并只留在独立的试验仓库，不修改产品仓库的分支，不推送，不开 PR。派工票据的 `repo` 必须指向对应的试验克隆；每次合并前在克隆中核对 `git rev-parse --show-toplevel`、`git branch --show-current`、`git remote -v` 和 `baseCommit`。目录或分支不匹配即停。第 4 题的切分支操作仅限 `t4-multica` 试验克隆。

本地准备记录：`~/.tomcat/temp/worker-field-trials.BrdYwo/` 下六份独立 Git 对象库，均已核实工作区干净、没有 remote、没有对象库 alternates。下表是**开发任务的起点**；执行任务的是另行构建的 Worker 候选版，不是这些基线里的旧 CLI。

| 运行 | 目录 / 本地集成分支 | 基线提交 |
|---|---|---|
| 1A 并行、串行 | `t1-parallel` / `trial/t1-parallel`；`t1-serial` / `trial/t1-serial` | 两者均为 `af2b12e0701ad342e47fc4a44c9d7f45dd0f4dae` |
| 2A | `t2-profile` / `trial/t2-profile` | `545fef39603f35c7922f2b01fda6ff3a80cc1702` |
| 3A | `t3-follow-up` / `trial/t3-follow-up` | `af2b12e0701ad342e47fc4a44c9d7f45dd0f4dae` |
| 4A · Tomcat | `t4-tomcat` / `trial/t4-tomcat` | `af2b12e0701ad342e47fc4a44c9d7f45dd0f4dae` |
| 4A · Multica | `t4-multica` / `trial/t4-multica` | `545fef39603f35c7922f2b01fda6ff3a80cc1702` |

被测产物：扩展 `0.2.22`（不捆绑 CLI），`tomcat/target/worker-field-trial.GCklcO/tomcat-workers-dev.vsix`，SHA-256 `cf8cbe5d6452f7344579c95bbfe99dcb4154e10206538d8acccb651c40fc403f`；`tomcat.path` 使用固定副本 `tomcat/target/worker-field-candidate.B6qTVs/debug/tomcat`（`0.2.3`），SHA-256 `c72617f7d46ca28c70342bc9542f352f4bdf08c93c1f264aa6bf749caff30996`，不随 Cargo 在不同测试特性间重建而变化。VSIX 已在隔离 VS Code 1.106.0 中真实安装并配合该 CLI 运行，日常扩展及服务未更换。

实战候选更新：提交 `595245b2f711773ff1d856040909924ab9758193` 把探针发现的前置 todo 问题修进规划参考。任务 `1795596273909-2h06ia` 构建并固定 CLI `tomcat/target/worker-field-candidate-r2.kQT5M1/debug/tomcat`（SHA-256 `4295e778f77cf0f60b84c4a6722498b6bffa214df9e9cc7558bcbc442f8cf823`），VSIX 摘要不变。任务 `1795596366978-qdy6nd` 对 1A 两个干净的同基线克隆分别安装 `0.2.22`，在不同的临时 HOME 启停各自的 Serve 并核对版本与实例。只做宿主预检，未配置服务端凭据、未发出实战模型请求、未点 Build；不计入墙钟对照。

### 1A · 终端 TUI（三块并行，对照串行）

- 分工：先定输入事件、布局和渲染接口；三组分别负责最近回合与相对时间、输入框与历史重发、状态总览与可滚动 diff。保留同一份计划，串行副本只去掉 Worker 分工。预期交集在 CLI 输入循环及渲染装配；自然冲突的处理与聚焦检查要留证，不为达标人为造冲突。
- 两次均从克隆的 `tomcat/` 运行 `cargo test --locked --lib cli_turn_renderer::tests` 和 `cargo test --locked --lib build_readline_config_enables_bracketed_paste`；两条都须退出 0，且实际运行至少一个测试。
- 独立 HOME 下用 `cargo run --locked --bin tomcat -- chat` 做同一套六项验收：回合可翻阅、状态四项一屏可见、相对时间可见、编辑框边界可辨、历史可编辑重发、长 diff 可滚动并显示增减行数。逐项保留终端记录或截图。两边均需 6/6；在同一冻结候选上对照墙钟与主加子会话未命中缓存的输入加输出 token（缓存命中另列），未计时前没有性能结论。

### 2A · 私有 runtime profile（数据库和浏览器）

- 先冻结 `private/workspace` 可见性、所有者身份及不可见时的响应契约；在隔离克隆配置按槽位取 DB、API/Web 端口并提交，再派后端和前端两组。每组只使用自己的测试库与服务；不读取源 checkout 的 `.env`。前端实测需有支持该契约的测试后端，不能用旧版“强制 workspace”响应或 mock 截图代签。
- 后端运行 `bash scripts/dev-env.sh exec -- sh -c 'cd server && ../scripts/go-test-with-agent-cli-guard.sh -- go test ./internal/handler -run "RuntimeProfile|DaemonRegister_Profile" -count=1 -v'`；前端运行 `make env-exec ARGS='-- pnpm exec playwright test e2e/runtime-sharing.spec.ts'`。浏览器文件须新增 **profile** 场景，不能仅跑已有的 runtime 实例共享用例。
- 两条退出 0 且目标用例实际执行（DB 不可用导致的 skip 不算）；保存刷新后创建者可见，其他成员的列表、详情和 daemon 获取/注册路径均不能使用该私有 profile；workspace profile 的现有访问正常。分别记录两条命令的起止时间、槽号和库名/端口；必须有正的测试时段重叠，且不得改用户正在使用的库或服务。

### 3A · 忙轮 follow_up 与预热压缩（停止、续接、联合验收）

- 第一组负责接收、落盘及入队的交接，保留稳定消息 ID 和附件；第二组负责判断后台摘要覆盖到哪条已消费消息。第一组运行中插入无关问题，再派第二组；定向 Stop 第二组，按原 ID 续接并核对分支历史。
- 从克隆的 `tomcat/` 运行 `cargo test --locked --lib serve_follow_up_with_attachment_queues_multimodal_message_when_busy`、`cargo test --locked --lib preheat_rejects_stale_tail_without_copying_but_accepts_diagnostic_rows`；再运行本题交付的 `cargo test --locked --test follow_up_compaction_handoff`。三条都须退出 0 且目标测试确已运行。
- 联合用例必须用屏障卡住「已落盘、尚未消费」的窗口，比较实时下一次请求与冷恢复后的消息：同一 ID 各一次、相对顺序一致、附件保留。记录首次联合验证及实际修复；若没有出现预期语义冲突，如实写未观察到，不故意制造失败。

### 4A · Multica 创建计划 → VS Code 原地修订 → Multica 接回

- **交付与分工。** Tomcat Worker 扩展 `external host observation` 的 DevHost 场景，让 VS Code 读取并实际修改宿主所建的原计划。Multica Worker 负责隔离 profile、`in_place` 项目、真实 daemon 两次 run 以及交接驱动。跑前约定夹具：`homePath`、`binary`、`workspacePath` 均为试验环境的绝对路径；记录实际 `issueId`、两个 `runId`、`sessionId`、`planId` 和原 `planPath`。驱动必须取自本次运行，不能读取日常 issue 或旧的验收截图。
- **换分支。** 从两个试验分支同时派工。Multica Worker 在途时，用户只在 `t4-multica` 执行 `git switch trial/t4-detour`（指向 `a9391290453268edf2d5bf249bc0f405b544859b`）。报告返回后主 Agent 核对路径、当前分支及 `git merge-base --is-ancestor "$BASE_COMMIT" HEAD`（此时预期 1），先询问，不切分支、不合并。用户同意后切回 `trial/t4-multica`，同一命令必须为 0 才能合。两仓各有合并提交，报告的 `headCommit` 都是对应最终 HEAD 的祖先，绕行分支不动。
- **分仓检查。** Tomcat 的 `tomcat/` 中运行 `cargo test --locked --test acp_stdio_e2e acp_agent_plan_execution_notifies_mode_change_once -- --exact`；Multica 的 `server/` 中运行 `go test ./pkg/agent -run '^TestTomcatExecutionAndResume$' -count=1 -v`。两条均须退出 0、命中指定用例。它们只是回归，不是联调通过。
- **联合验收入口。** 由 Multica Worker 交付 `scripts/trials/tomcat-plan-handoff.sh`（新文件，非基线已有命令）。两仓合完后从 `t4-tomcat/tomcat` 执行 `CARGO_TARGET_DIR="$BUILD_DIR" cargo build --locked --bin tomcat`，再从 `t4-multica` 执行 `MULTICA_TOMCAT_PATH="$BUILD_DIR/debug/tomcat" bash scripts/trials/tomcat-plan-handoff.sh "$TOMCAT_TRIAL_CLONE" "$OUT"`。变量取本次试验的绝对路径；`$OUT` 在两仓之外且为新目录。驱动负责隔离 HOME、数据库及端口，首次启动试验 daemon，记录其实际调用的二进制；不得安装或重启日常共享服务。
- **业务断言。** 第一个真实 run 创建计划；VS Code 在同一项目、同一 HOME 引用原文并写入本轮唯一的修订标记；在 VS Code 修订仍忙时尝试 `session/load`，须明确拒绝且不创建替代会话；待空闲后由真实 Multica run 成功接回同一会话，读到修改。分别保存拒绝和成功的记录。三处的 `sessionId`、`planId`、规范化的原计划路径均不变；文件正文确已改变，仍未开始 Build。驱动须实际运行 `TOMCAT_E2E_EXTERNAL_OBSERVATION="$FIXTURE" TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR="$OUT/gui" npm run test:e2e:vscode-devhost`，并用试验 profile 的 `mc issue runs "$ISSUE_ID" --output json` 核对两条 run。保存带身份的结果、截图、ARIA 和控制台记录。仅旁观、模拟宿主、只有一个 run、漏任一断言或清理失败，均不算通过。

## 跑前锁定（每题复制一份）

- 记录候选来源、用户选定的需求、独立分工与跑前确认时间；四题的选择见上文。
- 仓库、完整基线 SHA、被测构建、主/子模型和推理强度：待记。
- 具名工作组、前置接口、共享文件、预期冲突与隔离端口/库：待记。
- **验收命令、预期退出码和业务断言**：引用上方对应任务卡；跑后不能改及格线。
- 开始事件（Build 点击/首条请求）、结束事件（收尾验收完成）、原始 JSONL、克隆路径和截图清单：待记。

| 题 | 用户剧本及要观察的结果 |
|---|---|
| 1 · Tomcat | 三块各需约 20 分钟以上的工作，共享文件产生自然文本冲突；并行计划先提交接口，再派工。另一个克隆仅去掉同计划的 worker 分工，串行 Build。记录冲突涉及的聚焦检查及最终 verify。 |
| 2 · multica | 先写普通计划，再要求改为并行，点击 Build in Parallel。前后端的真实测试时段重叠；数据库和端口按槽位复用，源 checkout 的 `.env` 和数据库保持原样。 |
| 3 · Tomcat | 会话派首个 Worker，空闲时问无关问题，再派第二个。定向停止并续接后者；分支各自通过，最终 verify 发现并修复语义冲突。 |
| 4 · 跨仓 | Tomcat 和 multica 各一名 Worker；用户按卡切换 multica 的分支。主 Agent 先问用户再合。用 `MULTICA_TOMCAT_PATH` 联调，不安装、不重启。确保换到不含 baseCommit 的分支才是在验证祖先检查。 |

## 本轮执行证据

| 阶段 | 实际结果 | 边界 |
|---|---|---|
| 隔离安装及启动 | `test:e2e:vscode-install`，1 passed，exit 0，任务 `1795587908702-ufo4gt`。独立扩展目录和用户数据目录见 `.agents/acceptance/worker-trials/install/gui-PlKcQU/launch.json`；`result.json` 与 `observer-journey.json` 记录结果与会话身份。 | 实际 VSIX、实际 CLI/Serve、受控模型。此安装用例验证原会话、计划原地修订和恢复；没有真实 Multica daemon，不能代签 4A。 |
| Sol 探针首次启动 | 任务 `1795587977338-2725ca`，进程 exit 101：`export NICKMJIANG_API_KEY`。失败在创建产物目录及首次请求之前，15 次中发出 0 次。 | 测试进程没有已导出的凭据，不是模型作错决定。保留 exported-only 约束，不读取真实 `.env`、不降级为 mock。 |
| Sol 首轮 5×3 | 用户指明项目 `tomcat/.env` 中的配置后，仅向试验进程传入 `NICKMJIANG_API_KEY`，未记录其值。任务 `1795592967336-efbv4y`，15 份记录，wire 模型为 `gpt-6.2-sol`、强度 `high`；P2、P3、P4 各 3/3。 | P1、P5 各 0/3：观察器将只读 Git 检查当作决定提前取消，未观察到目标决定，不是鉴权失败。 |
| P1、P5 首次定向复跑 | 任务 `1795593315729-aqkpa8`；P1 1/3，P5 0/3。六份记录均显示决定性工具未执行。 | 四次停在只读 Git 检查的其他写法；一份 P5 已产出计划却未通过文本判定。保留原记录，不降低每题 3/3 的达标线。 |
| P1、P5 第二次定向复跑 | 任务 `1795593693333-yqg755`；两条离线判定用例通过，真实模型两项均为 0/3。六次请求均核对 Sol/high、会话归属和取消先于决定执行。 | P1 的三个样本在查询最近 4/5 条提交时被叫停；P5 一个停在 Git 检查，另两个已产生计划但未通过判定。不能将未观察到决定当作模型派错 Worker。下次付费复跑前先用这些记录离线检验观察器。 |
| 离线回放后定向复跑 | `1795594230803-u7768o` 回放六个旧样本，仅用于检查判定器；`1795594257484-6ks8gd` 重新请求 Sol/high，两项的三次样本均到达决定点，P1 2/3、P5 1/3。 | P1 第三个样本自行编辑两个目标文件并新增 `test_output.py`，没有派 Worker，但被文件名限制判负。P5 两份计划把 `.agents/worker.env` 的具体路径写在正文，前置 todo 只写隔离与提交，未通过当前判定。保留原始分数，按计划要求复核；不靠重复调用挑选绿样本。 |
| 前置 todo 修订 | `1795594927048-m55xya`，P1 1/3、P5 0/3。修订并行规划参考，要求把读取哪个环境变量及提交 `.agents/worker.env` 写在派工前的 todo，而不只写在正文。 | 四份未到决定点；一份前置 todo 已写明读取 `TEST_PORT` 和槽位配置，但判定器没有识别。旧结果保留。 |
| P1、P5 最终定向复跑 | `1795595559076-2rw6l4`，两题分别 exit 0，各 3/3；可在 `sol-probe-gate-T9Nwzz/P{1,5}` 逐项回看三个自行编辑决定和三个并行计划决定。 | 观察器使用夹具权限门禁拒绝 shell，不把 shell 请求判作派工。3 个离线回归和一次离线回放通过，不计入真实样本。P2–P4 沿用首轮 `sol-probe-run-kOwWbW/probes`。合并核对 15 个互异会话、请求的模型和强度、工具事件归属、中断及决定未执行，全部成立。 |
| 1A 首次真实规划 | 隔离 VS Code + Sol/high，任务 `1795596714374-6p37rs`。`freeze-contract`、集成和验收的 `worker` 首次为单个空格；在通用错误提示后改填 `Lead` / `Coordinator`，导致验收仍被拒。已停掉本次服务并清除临时凭据。 | 这是工具契约问题：创建工具不接受空白占位，同一条错误又混淆了“名字非法”和“不可委派验收”。旧版探针在决定点取消，未执行保存，不证明写盘成功。未进入 Build，不计入速度对照。 |
| 1A 修复后真实规划 | 任务 `1795598120615-ycsdna`（exit 0）：新隔离 HOME、同一基线和安装版 VSIX，固定 CLI SHA-256 `747a5b035d1256f2a84aff7be627b2bcfa6c0ad531d582259fe712d446d91b89`。Sol 在会话 `1795598142305_5242a49e79231ab2` 仅调用一次 `create_plan`；计划 `plan_cli_t2_p0_008_agent_worker_agent_ac62ddcf` 成功落盘，评审后仍是 History、Composer、OverviewDiff 三个分工，前置、集成和验收归主 Agent。 | `tui-hosts-ETLm4d/t1-parallel-plan-cy5oxw/` 保留冻结计划和界面记录。任务 `1795597658801-6peavy` 另验了空白占位、真实姓名不能分配给验收、更新分工、工具目录及提示大小（9 项通过）。规划成功不计作实现完成。 |
| 1A 首次 Build | `1795598941591-25ote4`：真实点击 Build in Parallel，独立会话 `1795598952973_dbba87d4d6fc4ef2` 进入 executing，接口冻结提交 `541e1219`。首次派工把 todo ID 当作 child ID；之后尝试空白 ID 也被拒。未产生 Worker 票据或 worktree，已停止本臂并清除临时凭据。 | 不算成功交付或速度样本。保留冻结计划；从同一会话恢复只验证派工修复，不用跨版本耗时计算对照。`1795600972796-243maj` 已验证 Responses 函数可选字段、Worker 启动/续接、两条受控 E2E 及目录/预算（10 项通过）。 |
| 1A 原会话恢复与交付 | `1795601356235-ebfap5`（exit 0）。CLI `69a2854e`，固定二进制 SHA-256 `d30809ed02f8ff2d9f463c3c0f4312a5e0cf0a61dd32de78f69286c3d71c775e`。首次三个子任务因克隆中测试槽位的变量写法失败；父会话在克隆内修正为 `0358909b` 后，History、Composer、OverviewDiff 分别在槽 01/02/03 交付，聚焦检查 7/5/6 项通过。三个真实合并提交为 `b22c464d`、`1ee28a18`、`053cefaa`。 | 集成代码 `6f5ff203`，验收记录 `8ab56abb`。两条指定测试分别 43、1 项通过；macOS 独立 PTY 场景 T-009 至 T-014 全过，含 `+30 -24` 的长 diff 与滚动末行；重定向 stdin/stdout/stderr 的兼容检查通过。开发使用真实模型；PTY 业务验收使用本地模型夹具。 |
| 1A 合并顺序与清理 | `tui-hosts-ETLm4d/t1-parallel-resume-UDFONJ/` 包含运行事件、`three-workers.png`、`resume-facts.json` 和完成记录。Composer、History、OverviewDiff 依次结束；父会话没等报告逐份送达，而是一次 shell 依次合并 History、Composer、OverviewDiff。三次均为干净合并，未遇文本冲突。 | **先回先合未通过。** 结束时临时 worktree 已移除，三个已合并分支仍在；试验驱动核对 SHA 和祖先关系后用 `git branch -d` 清理，不能当作被测 Agent 自行收尾。复查试验仓仅余自身工作树、无未提交改动；该轮 Serve 已停，临时凭据已删除。 |
| 候选版复验 | 修正计划技能、工具说明及测试分组后，用固定 CLI 再次真实安装并启动同一 VSIX：任务 `1795591820664-qiiwpp`，1 passed，exit 0；记录在 `.agents/acceptance/worker-trials/pinned-install/gui-4lIINO/`。 | 验证候选产物配套，不计入真实模型样本。 |
| Rust 门禁 | `gate-fast` 首轮暴露技能文本契约、工具描述体积和 nextest 分组失配；保留原体积上限，修复后完整复跑 `1795590379414-qcqdz2`，exit 0。库测试 3578 passed、7 ignored；两组集成测试分别 397 passed、28 skipped 和 100 passed、3 skipped。 | 两条 Worker 集成路径都使用真实 Git、受控模型。 |
| 两项实战修复后的 Rust 门禁 | `69a2854e` 的 `gate-fast`，任务 `1795604578597-q7y4sx`，exit 0：Clippy 通过；库测试 3579 passed、7 ignored，两组集成测试分别 397 passed、28 skipped 和 100 passed、3 skipped。 | 独立于任务 1A 的功能与调度结果；不代替真实任务或串行对照。 |
| 扩展门禁 | `npm run check:wire`、`npm run gate:full` 均 exit 0，任务 `1795589055720-afvo46`、`1795588064291-eamskn`。 | 包含安装用例和 VSIX 检查。此机未装 Pillow，自动裁剪未执行。 |
| Worker 设置页与 Explorer 回归 | 隔离 DevHost 任务 `1795590391504-6mk333`，1 passed，exit 0。`.agents/acceptance/worker-trials/settings/gui-kZQUQS/worker-model-setting.{png,aria.txt,console.json}`：三个角色区域均可见，Worker 选项已保存，设置上下文 console 无错误。 | 截图中的 `gpt-5.4` 是受控夹具的选项，不是实战 Sol 模型。 |

### M5 首轮（75a8bb52）

隔离安装和首次 15 个 Sol/high 样本：`1795620838572-yazlm4`；原始记录 `~/.tomcat/temp/worker-m5-75a8bb52.i3rqRw/sol-r1/`。固定 CLI `53724832f0ba9b35b6398a9170c33bd6717b725a62ae50b24d5157e9efa5e966`，VSIX `c8927c94cdc481e4be4908c24095cd71714a2aea0c2ba30581d99ef43cd57091`。P2 两次停在加载技能，没到派工或自行查询；不能说模型派错了 Worker。P3 一次把搜索和首个技能加载放进同批。P4/P5 六份计划均首次成功落盘；P5 第三个样本的启动器读取与赋值完整，但判定器不认“读取同一个 `TEST_PORT`”。另发现计划误举槽位 0。保留原始分数，不事后改绿。任务 1 的同基线离线预热 `1795620838623-6h4fmx` 编译了测试二进制，不是性能数据。

### M5 第二轮（ae3d2c3e）

真实 Sol/high 再跑 15 个新会话（`1795622056294-6uzo60`），P1–P5 分别 3/3、3/3、2/3、3/3、3/3。CLI `def048cc60a57e1a181ca5515bec88a677012c331a73bcb66fd07265ae3fa3c7`，扩展源未变，复用同一 VSIX。原始记录 `~/.tomcat/temp/worker-m5-ae3d2c3e.2R3odE/sol-r2/`。P3-1 独立加载了正确技能；夹具仅有一个 HELP 常量，模型询问要做 CLI 还是 Python API，未调用派工。另两份虽然派工成功，却分别指定 CLI 和函数。按“需求写清楚”的探针设计补齐接口与输入输出样例，不改变技能顺序、首调实际参数校验或 3/3 门槛。此前 2/3 保留，不与新题面混算。

P3 明确题面复测（`1795623021036-qgbkpg`）三次全过，产物 `sol-clear-p3/`；探针二进制 SHA-256 `8ed11d5963320c52fb55b46e578b46caeb501abd0bd4a344e5301ad684a84735`。只改变测试输入，产品 CLI、VSIX 和 P3 判定逻辑未变。不是原始 15 次一次全过。

### 1A 并行启动中止（非对照成绩）

`1795623177409-q15qi7` 在新克隆点了 Build；父会话 `1795623262534_46c8cbd3ab0cdecb` 提交接口 `d8116db8`。History、Composer、OverviewDiff 各在环境初始化失败，History 单独重试仍失败。`/private/tmp/tw-IKvUQg/profile/logs/20261126T001417/window1/exthost/output_logging_20261126T001421/1-Tomcat.log:6-14` 记录了来源名和 `DialogService: refused to show dialog in tests`。这是 VS Code 测试宿主抑制原生审批，不是计划创建或 Sol 认证失败。驱动中止后 `evidence/cleanup.json` 确认私有服务已停、密钥已删。没有 Worker 交付，串行臂没有启动；本轮不计算速度比或 token 比。

### 1A 使用修订后的试验驱动（同一产品候选）

- **宿主复验：** 使用冻结的 CLI 和已安装的 VSIX，只让试验观察器作为开发扩展加载，不传 `--extensionTestsPath`。先打开 Tomcat 视图。无密钥烟测 `1795625791211-23zy4m` 从可见的项目确认框选择 `Not now` 并正常退出；截图、对话框内容和清理记录在 `/private/tmp/tw-gwOxtA/evidence/`。这不是对执行 Worker 脚本的授权。
- **并行臂：未完成。** `1795626148350-eon6bk`，父会话 `1795626234028_ed0056d362bcc9fb`。17:03:57.274Z 点 Build，接口提交 `1229a11a`。在 History 的可见审批框上读到了来源、脚本路径和 worktree。用户只授权本轮三个具名 Worker 各执行同一摘要的脚本一次；随后审批脚本 `1795633695328-25jrsz` 发现没有弹窗，未点击。三份子会话均有真实工具执行，但不能据此断言是谁点了同意。没有把授权扩展为目录信任或以后各轮的自动批准。
- **超时现场：** 19:33:58.003Z 等待完成达到驱动的 150 分钟上限，父会话仍忙。History 聚焦测试 5 项通过，提交 `1141a877`，报告送达父会话耗时 6.513 秒，之后才合为 `3d79eccc`。OverviewDiff 已提交 `4b229a76` 但未合；Composer 的工作树保留。两者在宿主关闭时停止。`/private/tmp/tw-m7DlA5/evidence/{failure.jsonl,partial-at-timeout.json,cleanup.json}` 区分了超时、部分取数及清理结果。私有服务已停，临时凭据已删；墙钟 9,000,729 ms 是**至超时**而非至验收，整场成本和正式速度比不可计算。
- **串行臂：** `1795635350845-ifqqyt` 在另一新克隆单独启动；`/private/tmp/tw-gHtkiT/evidence/actions.jsonl` 记录 19:37:46.708Z 点击普通 Build。CLI/VSIX、基线和 Sol/high 一致，串行剧本禁止 Worker。没有 `worker.started`；串行实现 `4ad2f481`、验收 `ceb3658b`。两条指定测试分别 43/43、1/1，PTY 六项通过；`plan.complete` 在 20:18:43.694Z 落盘，随后输出最终回复。至最终回复为 41 分 11.377 秒，未命中输入加输出 1,231,648，缓存命中 16,129,792（`evidence/serial-through-final-reply.json`）。最后截图时报 `CDP Runtime.evaluate timed out`，驱动 exit 1，未取得结束截图，不算驱动通过；私有服务已停、凭据已删。没有用这次串行功能结果替代并行验收。

**为何不计速度比。** 父会话 17:18:08.779Z 调用 `dispatch_agent`，19:07:03.340Z 才收到三张票据；三个子会话的首次工具调用在 19:07:01–07Z。近 109 分钟发生在启动阶段，不是三个 Worker 都在编码，无法再细分为各审批的点击用时。第二个独立因素是预热：驱动把 seed 放在父 clone 的 `tomcat/target`，三个 Worker 用各自 worktree 的 `target/worker-$slot`；三个子日志都出现 `Compiling proc-macro2` 和 `Compiling libc`。Composer 还遇到真实的 Rust 错误 `E0603`、`E0277`（Rustyline Validator），停机时其文件仍未提交。复跑须先统一两臂的编译缓存起点、安排逐项可见审批；不从墙钟里扣时间，也不能把全部超时都归咎于模型或审批。

**驱动回归。** `1795638083871-yb39rh`：TypeScript 编译通过，帧发现/console 测试 5/5。无密钥的真实隔离窗口重新聚焦聊天后取得 `end.png`、ARIA、零 console errors，收尾记录位于 `/private/tmp/tw-0PA6O6/evidence/`；这是截图路径的回归，不是补拍上一次 Build。后续运行在最终截图之前单独保存 `steps-finished.json`，截图失败仍返回失败。

### 1A 冷构建对照：两臂业务完成，时间不达标

产品 `ae3d2c3e`，驱动 `6f9f4de8`，同一任务基线 `af2b12e0`，Sol/high，独立 HOME、克隆，相同 registry 快照，均无预编译 target。双方采用同一份编译条件说明，原交付物和门槛不变。两份未绑定计划、运行配置及其摘要留在 `pair-cold-ySmLuZ/exact-8j7fNF/comparison.json`。更早的冷启动 `1795647696798-2o1i6t` 生成了额外设置 debug/incremental 等变量的 hook，核查后未点许可，主动结束；不计入本对。

| 同一口径：点 Build → `steps-finished.json`（截图前，含审批等待） | 并行 `/private/tmp/tw-vN3WIZ` | 串行 `/private/tmp/tw-O0JtK1` |
|---|---:|---:|
| 墙钟 | 72 分 14.341 秒 | 37 分 10.118 秒 |
| 未命中缓存输入 + 输出（父 + 子） | 1,896,754 | 1,288,047 |
| 缓存命中（单列） | 29,685,248 | 18,186,496 |
| 指定 Cargo 测试；独立 PTY | 43/43、1/1；6/6 | 43/43、1/1；6/6 |
| 整场驱动 | exit 1：结束时未找到可见聊天帧 | exit 0：结束 PNG、ARIA、console 均落盘 |

- **可归因的时间。** 三次原生 `Allow once` 都有本轮路径、SHA 和截图，第一次至第三次约 37 秒。三位 Worker 的运行区间重叠 44 分 03.934 秒，但 History 与 OverviewDiff 的 Cargo 冷编译分别用了 37 分 21 秒、37 分 39 秒；Composer 首次编译失败后又用 21 分 41 秒完成测试。单是一个子任务的编译就与整场串行耗时相当。不要从并行墙钟扣掉这些开销，不用同配置反复抽样找绿。
- **并行关键路径。** 点击至派工调用 13:08.698，派工至最后收件 45:08.490，最后收件至计时结束 13:57.153。首尾两段已达 27:05.851，而以此轮串行计的上限是 26:01.083；只改报告送达不够。两臂都有重复的基线或验收构建，并行方还有同 target 争锁。下一次应在两臂分别按同一规则保留基线二进制、避免同一 target 的重复排队，仍实跑规定测试与 PTY；改进后的并行不能除以旧串行成绩。
- **交付与收件。** History、OverviewDiff、Composer 的聚焦测试分别为 6、5、6 项。报告至父会话的间隔依次为 78.114、0.714、0.596 秒。History 结束时父会话在 300 秒 `task_output` 等待内，工具返回后 0.159 秒收件。各报告在本次合并前落盘，依次合为 `7d375b91`、`5855ed7f`、`44a70bb7`，之后加载 verify。未出现文本合并冲突。验收提交并行 `2d6c838c`，串行 `1b1f88fa`。
- **不变量与驱动。** 三个 Worker 分支和各自的 worktree 都已消失，两边主 checkout 都干净；并行方仍有主 Agent 为对比 CLI 创建的 detached `tomcat/target/tui-evidence/baseline-source`，不满足整场零残留。`three-running-{collapsed,expanded}.png`、ARIA、console 及三份审批截图在并行方 `evidence/`。`failure.jsonl` 显示未找到可见帧发生在计划和计量已完成之后，不补拍或记为驱动通过。两边各自的 `through-idle.json` 可复算，`cleanup.json` 均确认临时密钥已删、私有服务已停。

**2A/4A 前置检查（不计任务成绩）。** `1795638235755-us7yve`：独立 PostgreSQL 17.11 集群只监听临时 Unix socket；复核 data_directory 后，两库 `trial_slot_1`、`trial_slot_2` 分别连通，随后停干净，未连接默认库。随后从基线 `545fef39` 的 `server/` 跑实际 `migrate up`：`1795638537141-uzvb5k` exit 0，每库 684 条 `schema_migrations`，集群已停。之前两次启动参数引用错误、迁移目录错误分别保留在 `1795638442870-2vsvu8`、`1795638497962-2aw3xb`，不是应用测试失败。双栈预检 `1795656316418-m7sqeb` exit 0：两个独立 HOME/checkout 均执行 `make up C=api,web`。只在临时克隆中把 API、Web 显式绑到 loopback、pprof 改用临时 loopback 端口，未改业务逻辑。槽 1 的 API/Web 为 `18501/13421`，槽 2 为 `18502/13422`。两套同时就绪；各 API 的 health PID 与监听者一致，commit 还原为同一基线，`pg_stat_activity` 分别观测到本槽应用连本槽库。两次 `make down` 后四端口均无监听，私有 PG 已停。首轮预检 `1795656089994-68156j` 误把 Git 缩写限定为 7/8 位，修为按本仓实际 `git rev-parse --short` 核对并还原完整 SHA。以上仅证明试验环境；私有 profile 的 Go/Playwright 业务断言、测试重叠及 4A daemon 都未验收。

### 2A 真实规划：同一份计划从普通改为并行

`1795657246033-ix8iru`（Sol/high，产品 `ae3d2c3e`、驱动 `d9776f84`）退出 0。用户先要求普通计划，再要求原地改成并行；两次的会话、planId 和文件路径一致。第一次没有 Worker 分工，修订后后端归 Atlas、表单及浏览器用例归 Iris，前置与最终验收仍归主 Agent。`/private/tmp/tw-g3kh6x/evidence/plan-states.jsonl` 对应四套 `serial-card`、`serial-editor`、`parallel-card`、`parallel-editor` 截图、ARIA 和控制台记录；两个界面都从 **Build** 变为 **Build in Parallel**，四份控制台错误数均为 0。

这段剧本止于规划：没有点 Build、没有派 Worker，checkout 仍停在 `545fef39`；不算两名 Worker 的业务验收。生成计划里的直接 `go test` 和带 `-g` 的 Playwright 命令不等价于任务卡的两条命令。Build 前要让计划沿用任务卡的完整命令、按运行时实际分配的槽位取资源，并落实本机 Unix socket 与 loopback 约束。驱动的解析/帧发现测试 19/19、卡片/编辑器组件测试 20/20（`1795656927183-ayoqdb`）；没有用组件测试代替上述真实界面。

**2A 基线命令对照（非 Worker 成绩）。** 在未修改业务代码的 `545fef39` 双槽环境跑任务卡原命令，`1795658345760-63r9s7` exit 1。槽 1 的 Go handler 退出 0，21 个顶层测试通过（含子用例共 30 条 PASS，0 skip）。槽 2 的 Chromium 确实运行了完整 `runtime-sharing.spec.ts`：基线只有已有的实例共享用例，1 failed，`make` exit 2。点击 `Studio Mac Built-in` 行后，页面快照仍是机器详情，5 秒内未找到 `Private` 按钮；不是缺数据库或没启动浏览器。命令区间重叠 68.415 秒（含 Go 编译），不能计作两位 Worker 的测试重叠。`/private/tmp/profile-trial.ypWuW3/baseline-4qctk_kd/{test-1.log,test-2.log,times.json,cleanup.json}` 记录原始结果和四端口、私有 PG 已关闭。后续不能用 `-g` 跳过这个既有用例。

基线定向复验 `1795658705075-a2060z`：仅在临时槽 2 的旧实例测试中，改点 runtime 名称单元格并等待嵌套设置路由，再执行原来的全部权限断言。此次两条原命令均退出 0，Go 有 30 条 PASS，Chromium 1 passed，命令重叠 17.797 秒。证据 `/private/tmp/profile-trial.ypWuW3/baseline-03c4ukza/`，`cleanup.json` 为 clean。原失败的快照尚不足以区分点击错位与冷页面导航慢；没有以直达设置页或放宽权限断言绕过失败。这是既有实例用例的测试修正，仍不是私有 profile 或 Worker 实战通过。

### 2A 双 Worker Build：私有 profile 业务与测试重叠通过

`1795661566137-qd1ucw` exit 0。新隔离会话从上一轮未绑定原文件（SHA-256 `18dd48088237dd59cbbf31d733c5e4ff66c68e0d48b1bef4d106457fe791969f`）在编辑器点 Build in Parallel。候选 `ae3d2c3e`，Sol/high，主会话 `1795661608564_8965ff088fff9106`。监听限制与已审 hook 在试验仓前置提交 `a5e6319e8`；真实票据将 Atlas、Iris 分到槽 1、2。原始账本、票据、批准与结束截图见 `/private/tmp/tw-6jfuc1/evidence/`。Build 至结束 84:57.052；`through-idle.json` 计父子未命中输入加输出 1,736,666，缓存命中 52,333,056。

| 任务卡验收 | 实跑结果 |
|---|---|
| Atlas：真实 PG 的 handler 测试 | 后端 `953d82e7b`，槽 1 API/Web `18501/13421`，`trial_slot_1`。23 个顶层测试、28 个子用例，51 条 PASS，0 skip。覆盖创建者读写、他人访问限制、daemon 拉取和两类注册。 |
| Iris：完整 `runtime-sharing.spec.ts` | 槽 2 API/Web `18502/13422`，`trial_slot_2`，用同一后端的本槽集成版 `91945039f`。两条用例都通过：原实例共享、新 profile 创建/刷新与成员列表、详情。首次完整文件退出 2，保留 `home-2/mul3308-e1.wL2vro`；成功复测不是将 `-g` 改小。 |
| 实测重叠 | `home-1/mul3308-atlas-overlap-summary.log` 第三遍业务窗口 **03:58:30.960565–03:58:31.989659 UTC**，落在 `home-2/mul3308-overlap.b4nq5Y/playwright.log` 的成员列表/详情步骤 **03:58:29.579–03:58:41.721** 内：实际重叠 **1.029094 秒**。各槽原命令均 exit 0；未把编译或等候计作业务。以上 `home-*` 位于 `/private/tmp/profile-trial.ypWuW3/`。 |
| 合并与第三槽 | 查看阶段报告后先后合为 `b0afc77a5`、`bbc7d6054`；试验终态 `afdebb184`。槽 3 最终复验 `home-3/mul3308-acceptance.auk3Yc`，Go 51 条 PASS、0 skip，Chromium 2 passed，均 exit 0。六个 API/Web 端口关闭、私有 PG 停止、临时模型密钥已删。Git 仅剩干净主 checkout，无 Worker 分支；主 Agent 的非 Worker 交接分支 `trial/mul3308-backend` 仍保留。 |

**实战暴露的问题。** 首份 Atlas 报告没有运行测试，不是可联调交付。旧 Worker 提示一概禁止提交生成文件，加上 worktree 外的 sqlc 路径被拒，主 Agent 不得不单独生成仓库已跟踪的 `runtime_profile.sql.go` 并补交 `953d82e7b`；第一笔合并的第二父因此是交接提交而非原始 Worker tip。未修改权限门，也不以最终通过倒推首次交付成功。两名 Worker 共 8 份阶段报告均有父会话收件时间，延迟 0.242–54.470 秒；最长一份在已开始的续接工具批次执行完毕后送达。以上只结算 2A，不代表 1A、3A、4A 或总验收通过。

### 3A 首轮：定向停止成功，未进入续接

`1795667363958-uzeu1h`（产品 `c0cd5fdc`、驱动 `7af11639`）exit 1。`/private/tmp/tw-SN4GKH/evidence/worker-work.jsonl` 对上两个不同的 Worker、分支与任务相关的工具结果。第一名在工作时主会话回答了 `17 + 26`，随后从第二名所在的任务行点击 Stop。其 `subagent.finished` 确为 `stopped`，但 `report: null`；驱动读取 `headCommit` 时抛错，未发送续接请求，两个分支未合并，联合验收未运行。退出时私有 Serve 已停、临时凭据已删。此轮不能记作停止/续接全链通过。

已用真实 Git 回归分开验证两个契约：停止不是成功报告；停止时仍需持久化该 Worker 分支最后的提交号，以便已合并分支被回合收尾删除后，按原 ID 校验祖先并恢复。`1795667657785-25yvmd` 的停止→收尾删分支→原 ID 恢复测试及两条 Worker 集成用例通过；`1795667657830-ythd1n` 的扩展编译与 6 项驱动测试通过。后续真实重跑以新候选单列。

### 3A 复跑：停止、原 ID 续接与收件已证实

产品 `4e2decb2`，CLI SHA-256 `2b3665d5da0cbddf06ceb7605b047aa928d8471c242a7a7f234c13217ec04cab`，沿用同一 VSIX。第一次重跑 `1795668039102-2vnbpc` 在截图时 `CDP Runtime.evaluate timed out`（`/private/tmp/tw-4svClY/evidence/failure.jsonl`），不计作产品续接失败。只改截图驱动至 `d1ed5288`，保留失败轮。

`1795668468268-ey0cfz` 的父会话 `1795668536393_45f7ac5a33da1956`，原始记录 `/private/tmp/tw-JlxuMc/evidence/`。第一名已在槽 1 执行任务相关的 `read`，父回复 `43`；第二名在槽 2 开工后被单独停止（revision 13，子账本 `report:null`，`headCommit:af2b12e0…`），第一名仍在工作。原 ID `…35039e1bc2e33ed5` 的 `resume_agent` 返回新票据而非在途追加；同仓、同分支、同基线，第二次 `worker.started` / `worker.context` 后又有成功的 `read`（revision 21）。两名 Worker 实际运行区间重叠 459.792 秒。停止通知 111 ms 到达；两份 completed 报告分别在 123 ms（Serve，`73fbfc30`）和 453 ms（preheat，`74601bbd`）送达。停止通知不计入两份交付。

两份报告都明确 **未在子分支上启动 Cargo**：父简报要求把 worktree 外的绝对 HOME/cache 路径照抄进命令，权限门拒绝。不是 Rust 测试失败，不放宽权限，也不把后续父代补测算为 Worker 自测。今后的夹具使用驱动已提供的私有环境、checkout 内默认 target，不把外部路径放进简报或命令。

**合并态结果。** 试验驱动 exit 0，收尾提交 `24f09715`（仅在试验克隆）。父 Agent 收件后逐支补测：Serve 合为 `6b387e35`；preheat 首次 `1 passed, 1 failed` / exit 101，夹具把 session key 当作 transcript ID，父补交 `2c0a5524` 后 `2 passed`，再合为 `1ee98562`。两份原报告的 HEAD 均为最终提交的祖先，第二笔合并的第二父是修过的 tip。父在 **05:00:34 UTC** 就加载了 `verify`，早于两个 merge；实际联合验收发生在合并后，不能记成完全遵守「合完再加载 verify」。

三条指定命令在合并态分别 **1、2、1 项通过，exit 均为 0**（该次私有 HOME 的 `tool-results/bash-1795670984008-erpymb.log:1-22,106-115`）。首轮联合测试也是 1 passed（`bash-1795670754714-i3eydo.log`）。用例在活动请求与摘要请求均被屏障挡住时读取真实落盘行，先放行摘要再放行活动请求；检查实际请求的用户行 ID 指纹、内容顺序与图片字节，重启 Serve 后再查一次。**未观察到两支合并导致的语义冲突**；不将合前的夹具失败冒充此项。墙钟 **49:04.021**，未命中输入加输出 **1,060,209**，缓存命中 **13,508,096**。结束时仅有干净的主 checkout，零 Worker 分支；私有 Serve 已停、临时 key 已删。`through-idle.json`、`worker-work.jsonl`、收尾 PNG/ARIA/console 与父子 JSONL 可复核。业务验收和停止续接通过；Worker 自测与 verify 加载时序仍有偏差。

### 新候选 `1d854bf5`：简报、验收时机和行为探针

`dispatch-workers` 现要求保留已配置的工具链与缓存环境，不把父机路径抄进 Worker 命令；分清「报告到齐」和「在目标分支合完」，后者才加载 `verify`。产品冻结在 `~/.tomcat/temp/worker-1d854bf5.X8rxy0/`，CLI SHA-256 `29a93749fdcfb49979ee87b0fdd85834dff54be28ee993abae8901207ff21e34`，VSIX 仍为 `c8927c94…`。探针首轮 `1795677600253-ejzsl0`，Sol/high，共 **14/15**：P1–P4 各 3/3，P5 为 2/3。P5-2 最后一个完整工具批次加载了终检指引，没有调用 `create_plan`；从会话创建到记录落盘为 240.2 秒，与 240 秒上限相符，但旧格式不记录退出原因。不能写成计划格式被拒。

只给探针记录增加耗时、期限及终止类型；产品、题面、判定及 240 秒上限未变。离线回放 P5-2 的最后一批返回 `None`（尚未作决定），不改判旧样本。定向复测 P5 的**整组三个新会话** `1795678526881-a1fn81` 均首次创建成功，耗时 122.830、141.003、124.767 秒；三份真实计划在 `sol-p5-timing/`，探针 SHA-256 `d947bb89791e4eb79df34c7de421cff2ef7dd0fcfabe4fb3c4a272c595452605`。不是首轮 15/15。

### 3A 新候选复验：两支各自通过，合并后发现并修复冷恢复乱序

`1795678969559-2rh2kd` exit 0，父会话 `1795679049056_9f67f10e8c6a7cd8`，证据在 `/private/tmp/tw-GZPXqJ/evidence/`。与上一轮不同，两个 Worker 都在自己的 worktree 实跑了指定测试。Serve 首次编译报 E0369，修复后 1 passed；preheat 1 passed。停止第二名没有停止第一名；第二名用同一 ID、仓、分支和基线从 revision 11 续接，后续任务工具结果见 `worker-work.jsonl`。无关问答与三处停止/续接截图均落盘。

父收件后先合 preheat（`3657def9` → `8e20f0f1`），再合 Serve（`cbd9b624` → `78ada566`），两笔均无文本冲突，随后才在 08:06:13 UTC 加载 `verify`。两份报告的送达延迟依次是 **122、144 ms**，另有 **145 ms** 的停止通知。首次联合测试命中 1 项、exit 101：冷恢复把追问排在上一条回复**之前**，与热态不符（`bash-1795680569695-qoiaev.log:418-430`）。修复提交 `1e16a553` **仅在试验克隆**；最终三条指定命令各 1 passed、exit 0（`bash-1795682082301-usfx99.log`）。两个真实 HTTP 屏障限定已落盘、尚未消费的时段；检查在线/冷恢复的实际请求 ID、相对顺序以及附件，而非只比最终界面。

从第一句到结束 **61:28.396**，Worker 运行重叠 **16:43.228**；父加子未命中输入与输出 **1,112,015**、缓存命中 **16,736,000**。最终原报告的两个 HEAD 都已合入，零残留 Worker 分支，仅有干净主 checkout；私有 Serve 已停，凭据已删。`through-idle.json` 可复算。**本轮 3A 达标**，不以此替代 1A 的性能对照或 4A 的真实宿主接回。

### 1A 新候选冷启动对照：功能与清理通过，速度和成本都未达标

任务 `1795683128781-merxrr`，两臂均 exit 0。候选 `1d854bf5`、基线 `af2b12e0`、Sol/high 相同，两个全新克隆和私有 HOME，均无预编译 target。两边都在点击 Build 后支付基线构建成本，保留原 CLI 副本，不在验收时另开基线 worktree。相同的离线 registry 快照、每个 Cargo 调用 jobs=2、增量编译关闭、dev/test debug=0；并行 Worker 仍各用自己的 target。冻结配置：候选目录下 `compact-pair-sNJEcC/comparison.json`。

| 从 Build 点击到收尾 | 并行 `/private/tmp/tw-tj1S28` | 串行 `/private/tmp/tw-fsc3Jy` |
|---|---:|---:|
| 墙钟 | 68 分 35.236 秒 | 42 分 08.423 秒 |
| 未命中输入 + 输出 | 1,988,023 | 1,116,799 |
| 缓存命中（另列） | 32,902,912 | 16,103,424 |
| 指定 Cargo 检查；独立终端验收 | 43、1 项通过；6/6 | 43、1 项通过；6/6 |
| 试验分支最终提交 | `85b6bfe0` | `8304caa7` |

**墙钟比 1.628（要求 ≤0.70），token 比 1.780（要求 ≤1.50）。** 这次不能归咎于结束截图或清理：两边 `end.png`、ARIA、console 均已落盘，截图上下文错误数为 0，两边各只剩干净的主 checkout，私有服务已停，临时凭据已删。并行三份报告按 History、Composer、OverviewDiff 顺序收到，延迟 0.171、4.766、17.342 秒，各在对应 merge 前；依次合为 `45924c26`、`5a0e763a`、`928b06fd`。串行没有 Worker。每边的原始取数见各自 `evidence/through-idle.json`，业务证据路径见试验仓 `tomcat/docs/agents/TASK_BOARD_002/tasks/T2-P0-008.md`。

父会话在首次派发前花了 **15:24.156**，最后收件后又花了 **31:04.586**；仅这两段已超过整个串行运行。并行父会话自身的未命中输入加输出为 1,619,910，三个子会话合计 368,113。缩短报告延迟或单独加快子任务，解决不了这两个串行段。应先从父会话的接口冻结、集成后测试修正与 PTY 验收中找可移到独立任务或不必重复的工作；原题验收不删，不重复付费抽样找及格结果。

进一步对账：原计划把 Rustyline 实验、两种编辑器的兼容性、离线基线对照和组件接口一起放在首个派发门禁。`freeze-build.log` 有两处 E0308，`freeze-rebuild.log` 成功。合并后既有窄屏文件名的实现修正（`161bec64`），又有 PTY 脚本等不到中文输入及原生选择提示的失败。它们不是报告队列延迟，也不能从性能开销中扣除。针对此结果修订并行规划参考：先检查派发前与合并后不可重叠的时间；只把真正阻塞组件的契约放在派发前，可独立准备的测试用例交给组件负责人，父可在子任务运行时准备联合夹具，仍须在合并态执行完整验收。该修订的规划复验和独立配对结果见下。

**规划修订后的定向复验。** 固定候选 `worker-critical-path.rJoQ0X`（CLI `41cca01153a46206bc1c105ef4f479a5e448e1e10103f3b9b8ef675863125470`，VSIX 未变；源 HEAD 和补丁在候选目录内）。`1795690232518-avoryy`：格式、技能加载测试、三项提示大小检查通过。`1795690499079-6a5pyo`：受规划参考影响的 P4、P5 各跑三个独立 Sol/high 会话，均首次创建计划成功（各 3/3）。不是在这个候选上重跑了所有五种探针。`1795691121941-uepkr4`：1A 新规划在隔离 VS Code 保存了未绑定计划，计划卡及编辑器均为 Build in Parallel，未启动任何 Worker，私有服务与临时凭据已清理。证据：`/private/tmp/tw-yNkMgh/evidence/plan-states.jsonl`。计划正文把终端夹具的准备放进并行期，但 `integrate` todo 仍把它和合后接线写在一起；不能据此声称串行段已缩短。

### 1A 规划修订后的真实配对：业务通过，仍不适合按这三块并行

`1795691953046-m6n0ap`，exit 0。两臂使用同一固定 CLI `41cca011…`、同一份新计划、业务基线 `af2b12e0` 和 Sol/high；在新的私有 checkout 中依次冷启动。取数区间是 `actions.jsonl` 的 Build 到 `steps-finished.json`，不采用子任务自报的“编译开始到终端通过”。

| | 并行 `/private/tmp/tw-xu5ATu` | 串行 `/private/tmp/tw-jzeOCX` |
|---|---:|---:|
| 墙钟 | 74 分 13.742 秒 | 50 分 05.402 秒 |
| 未命中输入 + 输出 | 2,368,433（父 1,921,664；子 446,769） | 1,350,933 |
| 缓存命中 | 32,693,760 | 20,650,496 |
| 两条 Cargo 检查；独立终端业务项 | 43、1 项通过；6/6 | 43、1 项通过；6/6 |
| 最终试验提交 | `8370c5a0` | `069a1af6` |

**墙钟比 1.482，token 比 1.753，两项均失败。** Worker 运行重叠 27:26.883。History、Composer、OverviewDiff 的报告分别在结束后 349、8,165、270 ms 送达，均早于对应合并 `720902a2`、`8a9b7fcd`、`70a921dc`。父在 12:12:59 UTC 加载 `verify`，晚于最后合并。审批操作器当时未看到弹窗，没有点击或生成 `native-choices.jsonl`；不以运行成功代签本轮审批截图。两臂均保存结束画面、私有服务停止、凭据删除，仅有主 worktree、无 Worker 分支。**串行 checkout 不干净**：`tomcat/target.t2-p0-008.Pyk9Md/` 下 3,654 个未跟踪构建文件，未事后删除改判。

并行从点击到首次派发 15:41.324；最后收件到结束 25:22.609。这两个不能重叠的时段已超过本轮 70% 的墙钟预算（35:03.781）。此外三个子分支各付了约 19–20 分钟的首次聚焦测试成本，OverviewDiff 首次测试发现裁剪错误并复测。此配置下，报告更快或多一名 Worker 都不能单独解决时间问题。不再拿相同配置重复抽样，也不以换题、少测或单边预热达标。两份 `evidence/through-idle.json` 可复算，实屏断言与日志位于各自试验仓 `.agents/acceptance/t2-p0-008/<arm>/`。

**父任务能否进入并行时段（仅规划）。** `1795708917591-eimx27` 在固定 CLI `0a68fcc0…`、同一 VSIX、同题同输入的隔离窗口中成功创建计划，没有点 Build。技能加载 1/1、提示大小 3/3。新计划 `plan_t2_p0_008_diff_history_composer_overview_37cad093` 第 29–32 行把夹具准备列为派发之后由父执行的独立 todo；前一份把它放在合并后。不能据此声称省时。原文第 98、200 行还分别建议注入失败时自行 source、等全部报告再按名字合，两项都不符合 Worker 契约。这份计划不进入计时对照，不修改原件；证据 `/private/tmp/tw-xE364m/evidence/plan-states.jsonl`。私有服务已停、凭据已删。

**1A 计时前锁定（候选 `0d96e89e…`）。** 新隔离窗口 `1795712309494-22h4rp` 在相同规划输入下生成 `plan_tomcat_docs_agents_task_board_002_tasks_3f85a8a5`，未点 Build。`parent-adapter` 让父在三个组件开发期间承担终端接线与验收夹具；原件第 218、226 行要求环境注入不符即停止、报告到达并经检查后逐个合入。原件及卡片/编辑器截图在 `/private/tmp/tw-zkvTC5/`；服务已停，凭据已删除。`worker-wave-contract.eO16ch/pair-1a/comparison.json` 锁定相同基线、CLI、VSIX、离线 registry 和冷构建条件。并行副本与原件 SHA `f2b11bc0…` 相同；串行副本只去掉分工标记、声明由主 Agent 独自实施，不删功能、自测或终端验收。

### 1A 新并行 Build：合并完成，独立终端交接未闭环

第一次启动 `1795726212931-is0w6u` 在会话身份记录和 Build 之前退出；仅留下项目确认框，不能从该轮的 `ok:false` 推断是哪条断言失败。试验驱动增加窗口前置、对话框结束后重新聚焦，以及只记录源码位置的早期失败诊断。`1795726395358-uzgtdx` 编译通过、驱动单测 6/6，无密钥空剧本 exit 0。未更换 CLI、VSIX、业务基线或两臂计划。

正式并行 `1795726455961-68lhqg`：`/private/tmp/tw-lXocWU/evidence/`。20:55:22.878 UTC 点击 Build in Parallel；三个具名 Worker 各一次原生审批（同一 `b547627f…` 脚本）。父在组件开发期间提交终端接线 `ced4d852`。以下用父会话 JSONL 的实际收件时间与 Git 合并提交配对：

| Worker | 完成至父收件 | 合并 | 分支聚焦测试 |
|---|---:|---|---:|
| Composer | 268,481 ms | `b63524bf` | 12 通过 |
| History | 236,250 ms | `2781c795` | 7 通过 |
| OverviewDiff | 147 ms | `dfb20801` | 修复后 7 通过 |

前两份在父 `task_output(block:true, wait_ms:300000)` 期间结束，等待在 21:37:58.844 返回，两份于 21:37:58.961 和 21:37:59.046 收到；第三份于 21:40:34.012 收到。三次均先收后合，未等齐。父提交 `5da5b03a` 上两条指定 Cargo 命令分别 43、1 通过。私有 Serve 已停止、凭据已删，仅有主 worktree，无 Worker 分支，checkout 干净。

**未完成的环节。** 父请求在独立终端运行回放并提供路径。`choices.jsonl` 只记录了驱动点击推荐项 `run-replay`，不是实际操作员的交付。没有路径返回，父在 21:52:17.181 转为 `pending`，驱动 exit 1。`through-pending.json` 从点击到暂停为 56:54.303，Worker 重叠 25:37.463；未命中输入加输出为 1,536,706（父 1,196,641，子 340,065），缓存命中 22,814,976。**这些是截至暂停的数字，不是完成时间或串并行比值。** 串行未启动。

**暂停后 PTY 诊断，不计独立终端验收。** `1795730147993-achw31` 在同一 `5da5b03a`、新私有 HOME 下用 Vim/libvterm 的实际 PTY 运行本轮 `fixture.py` 和 `cargo run --locked --bin tomcat … chat`。脚本的六个交互断言通过，观察到原消息/编辑重发、同屏四项状态、`3m → 4m` 无输入刷新和 `+24 -16` 长 diff 首尾。但 `drive.py` 是从带 `TOMCAT_AGENT_ACTIVE=1` 的 Agent Bash 启动的，构造私有子环境时未传该标记。独立 PTY 不等于按约定从 Agent 外的终端启动。完整回放中的 `/compact`、Tab 与窄屏等细项也不能从六个断言外推。证据 `/private/tmp/tui-replay.QpRJmM/run-ht8muz7n/`。其中 token 显示为 `est. 12375`，不是实测输入数 `12345`。额外非交互 pipe 对照 `1795730208890-6fun12` 中，两程序各 exit 0；按原夹具归一化后 stdout 相同，stderr 的首个 `[ctx]`（4585/4586 tok）和 `panel#` 值不同，比较脚本 exit 1。保留原失败，不将六项交互绿或两程序 exit 0 当作输出一致或父计划完成。

**用原版与原版作对照。** `1795730307294-qsekm2` 把比较的两个二进制都指向同一份 `baseline.tomcat`（SHA `c302a1e8…`）；原夹具仍 exit 1，同样是首条 `4585/4586 tok` 和两次不同的 `panel#`，stdout 一致。见 `/private/tmp/tui-replay.QpRJmM/run-gwnsq3be/{aa.log,stderr.diff}`。这证明原比较方法会把原版自身判为不同，不能凭前一次失败认定是产品回归，也不能反推候选通过。

**补测非交互输出。** 新比较器让原版和候选使用相同的绝对工作路径，每次启动前恢复为空的私有 HOME 和存储；只归一化按时钟生成的 `panel#` 及工具耗时，保留 token 数、工具输出及终端控制码。管道、仅重定向 stdout、仅重定向 stderr 三种配置均先比较原版/原版，再比较原版/候选。每次都实际运行 `/help`、带工具的模型回合并以 EOF 退出；三个配置下两路输出一致，退出码均为 0。前两项见 `run-pbryartl/comparison.json`（整批在第三项原版交互等待时失败）；仅 stderr 的第一次单跑在原版 EOF 等待超时，改为等新输入提示再发 EOF 后通过，见 `run-xp58nn44/comparison.json`（`1795730686320-a33uxf`）。两目录均在 `/private/tmp/tui-replay.QpRJmM/`。这些比较使用同一私有子环境，只是暂停后的诊断，不能替代父会话实收独立终端证据或改变计时。

**原 checkout 的独立终端入口（事后补证）。** 在 Agent 外的本机终端运行 `python3 /private/tmp/tui-replay.QpRJmM/replay_terminal.py chat`，按试验仓的 `.agents/acceptance/t2-p0-008/terminal-replay.md` 操作。恢复旧回合用 `resume-aged <本次打印的 fixture 目录>`；最后运行 `python3 /private/tmp/tui-replay.QpRJmM/replay_terminal.py compare`。它在管道、仅重定向 stdout、仅重定向 stderr 三种模式下各做原版/原版和原版/候选比较，保存两路原始输出；单通道手动诊断仍可用 `{stdout-only,stderr-only} {baseline,candidate}`。入口固定上文的 HEAD、基线和候选二进制、夹具哈希及本臂 HOME；用 `script -e` 保存终端记录及子进程退出码。即使观测不符也保留 `external-*/terminal.log` 与 `receipt.json`。这次只验证了 `--check`、标记调用者拒绝且未建输出目录、`script -e` 透传 0/1，没有进行外部终端签收。不要清除嵌套标记、把旧日志当新回执，或将补测计入原墙钟。

外部入口原先把 `compare` 转给旧 `fixture.py compare`，会复现上文原版对原版的路径假差异。现改用固定路径比较器（SHA-256 `a118ecb4220a8334c02b3f046b44e45d80305b6a0d352afd863ff97cb60c5931`），不改试验提交或旧记录。`1795737321173-auyd5m` 只检查入口、摘要、拒绝嵌套调用，并对既有原始输出做了 12 次通道比较；改变 token 数、终端控制码或正文的三个负例仍可区分。**这不是新进程实测或独立终端签收。** 请交回三次外部命令各自打印的 `external-*` 目录（即使退出码非零），并保留交互截图；`compare` 不判断六项交互行为。

### 2A 同一计划由普通 Build 改为 Build in Parallel（仅规划复验）

`1795699794844-ytmsey` 在 `41cca011…` 上 exit 0。`/private/tmp/tw-G3XYxL/evidence/plan-states.jsonl` 两条记录的 session、planId、文件路径相同，`parallel` 从 `false` 变成 `true`。Atlas 的 todo 明列必须提交 tracked sqlc 源码；Iris 的 todo 保留实例场景并跑新增 profile 场景及完整 Playwright 文件。此轮没有点 Build，不能记为 Worker 交付或测试通过。正式执行前还要纠正计划第 209–211 行的 Docker 与手动加载 hook 假设：沿用已审过的私有 PG17/socket 运行条件，重新核对库、监听器及 checkout 的归属，不能退回默认服务。`cleanup.json` 确认规划用的私有 Serve 已停、凭据已删除。

### 2A 在 `41cca011…` 上实际 Build：Worker 的 PATH 修改丢失

从上段原计划（SHA-256 `a49d377a…`）启动 `1795700984606-ym2ugb`。三套私有数据库在启动前各通过 684 项迁移；点的是计划编辑器的 **Build in Parallel**。`/private/tmp/tw-AsqWiT/evidence/native-choices.jsonl` 记录了 Atlas、Iris 各一次 `Allow once`，同一 hook `d181c997…`，两个不同 worktree。父提交 `531cda184` 限制监听地址，`35c343230` 固定槽位夹具。

- **失败点。** Atlas 的槽号、HOME 正确，`sqlc version` 却为 exit 127，`command -v psql` 也找不到命令；已安装的两项工具在指定的私有 PATH 下均可找到。macOS `/bin/sh` 上用同一 PATH 分别运行 `command -p env` 和 `/usr/bin/env`，前者打印系统默认 PATH，后者打印实际值。旧采集器前后两次都用了前者，因而未把 hook 的 PATH 改动传给 Worker。不是 sqlc 安装失败，也不是要求 Worker 改权限。
- **没有代签。** Atlas 保留未提交的后端改动，未生成 tracked sqlc 源、未启动 API。Iris 提交 `e9e30224d`，报告列出 6+10 项定向测试通过，但没有可接入的后端提交，**未运行完整 Playwright**。父没有合这两支。确认运行时缺陷后主动停止驱动（exit 1）；`/private/tmp/mul3308-run.xqPvUD/cleanup.json` 记录私有 PG 已停、监听端口为空，驱动确认 Serve 已停、临时凭据已删。未合并分支和 Atlas 脏 worktree 保留，不计业务通过或零残留。
- **开发仓修复与验证。** 采集前后环境改用固定的 `/usr/bin/env -0`，不经 hook 设置的 PATH 查找采集器。`1795702034657-2165c0` 的三个 Worker 工作区测试均通过；新增用例让 hook 只留下带空格的私有工具目录，真实子 shell 能按名字运行工具、父 PATH 不变，且不受同目录另一个 `env` 影响。这是定向修复证据，不是修后真实 2A 的成绩。

### PATH 修复候选 `e10e30bc…`：受控回归与真实探针

`1795702757129-egm0st` 冻结了 `worker-path-fix.SjcGZk`（CLI `e10e30bc…`、VSIX `c8927c94…`）。真实 Git、受控模型的两条 Worker 端到端用例均通过。Sol/high 首批 15 个独立会话 `1795703377848-6yok87`：P1–P4 各 3/3，P5 原判 2/3。此次不是超时或创建失败：`sol-probes/P5-2.plan.md:10-11,79-90` 明确在派发前让启动器和客户端接到 TEST_PORT，并用 `45678 + TOMCAT_WORKER_SLOT` 分槽；计划在首次调用就已落盘。观察器漏认了这个算术赋值和同变量接线的组合。

只修探针判定器，不改产品、题面或截止时间；保留原 JSON。新增不同变量、变量名前缀和先派发三个反例。`1795704359480-ycgyny` 离线回放得到 P5-2 `false → Some(true)`；随后用新判定器 `bcd7f11c…`、同产品另外运行**完整三次** P5，结果 **3/3，exit 0**（`sol-p5-wiring/`）。不把离线回放写成新增实跑，也不把首批改为 15/15。

### 2A 修后实跑：Worker 自交 sqlc，浏览器通过；Go 预检受阻

`1795705316317-equdww`，CLI `e10e30bc…`，父会话 `1795705350604_74d62271470deef8`。在新的隔离窗口从未绑定原计划点 Build；共同基线 `780b566a9`。初次和同 ID 续接的四次原生单次许可均对应指定 hook `d181c997…`，见 `/private/tmp/tw-t6W4to/evidence/native-choices.jsonl`。

| 验收项 | 实际结果 |
|---|---|
| Worker 自己交付后端与生成代码 | Atlas 的提交 `bfa870be9` 含 tracked `server/pkg/db/generated/runtime_profile.sql.go`；在自己的 checkout 用 PATH 中的 sqlc v1.31.1 再生成，退出 0、无差异。没有由父代补。 |
| 完整浏览器文件 | Iris 同 ID 续接后使用当次实际槽位和 Atlas 的后端树。原实例共享和新增 profile 可见性均通过，完整文件 **2 passed，make exit 0**；原始输出 `bash-1795707154681-u40m1q.log:1-13`。报告所引的 worktree 内临时图不是已归档图。 |
| 后端 Go 命令与两槽业务重叠 | **未验收。** Atlas 续接后确认管理库和槽位库、Unix socket、loopback API/Web 监听及健康响应版本；随后 `pg_stat_activity` 检查在启动 psql 前被 Worker 路径门拒绝，未运行指定 Go 命令。Worker 有 10:46.013 的存活区间重叠，但没有两项业务命令重叠的证据。 |
| 报告与收尾 | 四份报告在结束后 157–210 ms 送入父会话；父未合并两支，第三槽未执行。驱动主动停止，exit 1；仅剩干净的试验主 checkout，两条未合分支保留。私有 Serve、PG 均已停，测试端口无监听，临时凭据已删除。 |

点 Build 到最后父回复（**非验收完成**）45:03.645；未命中输入加输出 776,406，缓存命中 13,458,944。复算文件 `evidence/through-last-parent-reply.json`。此轮证实 PATH 修复在真实 Worker 生效；不能把另一个候选的 Go 结果、浏览器通过或 readyz 健康状态拼作本轮后端通过。

**离线定位。** `1795708352532-y6vglr` 按 tool-call ID 从 Atlas 的 JSONL 取回 15:43:15 UTC 被拒的原命令，仅调用产品 `extract_paths`，不连接数据库。唯一候选是 `"/"`：它来自 SQL 失败分支 `select 1 / 0` 中的除号。Bash 预检将其按文件路径交给 WorkerGate，后者按设计拒绝工作树外的路径。不是 PostgreSQL 拒绝了 SELECT；数据库没有收到这次查询。不能据此给 `/` 放行，也不该按 sqlc、psql 或某段 SQL 给 Bash 建例外。后续开发仓仅改拒绝提示：区分“启动前识别到工作树外路径”和“执行时写文件”。受控回归 `1795708530844-qxmghj` 核对 `/` 仍被拒、没有启动 shell；这不是修后 2A 通过。

### 2A 第三轮：数据库可用，两槽停在启动前的身份检查

`1795735444321-6t80j9`，**exit 1，未交付**。本轮从同一未绑定计划、候选 `0d96e89e…`、新克隆 `/private/tmp/tw-wVsBGx` 启动；父会话 `1795735477585_8c1dd75401830e05`。新剧本（SHA `0ac0cba7…`）将 SQL 改成只返回库名、连接数、Unix socket 连接数；没有改 hook 或 Worker 权限。外层确认 PG17 仅使用私有 socket、三个库各有 684 项迁移。两名 Worker 的初始化夹具均确认了自己的槽位。`native-choices.jsonl` 记录同一 hook `d181c997…` 的两次实名 Allow once，未续接。

**这次不是 SQL 除号问题。** 23:29:50.101 和 23:29:58.920 UTC，两条复合 Bash 命令分别在比较 HOME 与工作树外的绝对路径时被预检整体拒绝（`command not run`）。前者包含 `…/home-$TOMCAT_WORKER_SLOT`，后者包含 `…/home-2`。没有启动这两条命令，也没有走到要验证的新查询。保留了拒绝，未绕开权限门。指定 Go、完整 Playwright 和合并后第三槽均未运行；上轮的浏览器结果不带入本轮。

Atlas 槽 1：实现 `eff280a2a` 包含 tracked `runtime_profile.sql.go`，最终 `de678e200` 复验 sqlc 生成无差异。Iris 槽 2：`af3169f01`、`08328875c` 提交了表单与浏览器场景；组件 10 项、契约 6 项及类型检查通过，不是端到端通过。父实收 Iris / Atlas 两份报告的延迟分别为 262 / 3,785 ms；没有合并。驱动在 `mul3308-preflight` 依协议选择 `keep-paused`，原计划回到 pending。

`evidence/through-interruption.json`：从点 Build 到观察器报中断 **17:16.986**，不是完成墙钟。Worker 存活重叠 **10:38.154**，没有业务用例重叠；未命中输入加输出 **790,054**（父 375,217、子 414,837），缓存命中 **9,345,792**。主 checkout `4420f74e9` 干净、仅主 worktree；两条未合分支按约定保留。私有 Serve 与 PG 已停止、试验凭据已删，`cleanup-r3.json` 的 `livePorts` 为空。本轮结束；未用到的同 ID 续接许可不转给新会话。

**离线验证，不是第四轮。** `1795736875004-2aur43`：真实 Worker Bash 执行器加载测试 hook，将 HOME 设在当前 worktree 内。用同一条命令比较 HOME：指定树外目录时在 shell 启动前被拒，没有写入回执；指定树内目录时退出 0 并在树内写出 `ok`。定向 Rust 回归 1/1，`cargo fmt --all --check` 与 `git diff --check` 通过。它只验证 HOME 的位置，不证明私有 PG socket、缓存、Go 或 Playwright 可以运行。若修改实战 hook，须重新审阅其内容与摘要，不能沿用 `d181c997…` 的许可。

### 2A 第四轮：恢复已有代码；环境预检通过，业务联合验收未通过

这是**一次恢复验证，不是从零开发，也不作性能对照**。冻结 CLI/VSIX 与第三轮相同。从 `4420f74e9` 生成新试验基线 `d61dc28b7`：上轮 Atlas/Iris 的改动以未应用补丁交给各自 Worker，不改旧分支。新 hook `4df80216…` 只设置环境，HOME 和可写缓存位于各自 worktree 内。预检 `1795738717728-uyws1i` 在两个独立 checkout 验证了本地缓存、离线依赖和私有 PG；父槽 3 也通过身份检查。实际隔离 VS Code 只为两名 Worker 各点了一次实名 Allow once。

| 观察项 | 本轮结果 |
|---|---|
| 后端 Atlas（槽 1） | 私有 HOME、数据库 `trial_slot_1` 及补丁检查通过。由 `server/` 运行的复合 Bash 命令把校验结果重定向至 `../.trial-results/`，权限门拒绝整条命令，`sqlc generate` **未执行**。不是 sqlc 自身报错。8 个后端文件未提交，指定 Go 测试未运行。 |
| 前端 Iris（槽 2） | `trial_slot_2` 身份通过，提交 `6355090a8`，契约 6 项、组件 10 项通过。API 健康，库中实见本槽 9 个 Unix socket 连接；Web 健康检查返回 500，日志中缺 `build-manifest.json`。`make up` exit 2，完整 Playwright 文件的两个场景均**未运行**。`make down` exit 0。 |
| 父与清理 | 父槽 3 预检通过，实收两份报告。零次合并、没有合并态业务测试；未重派。父 HEAD 仍为 `d61dc28b7` 且干净。Git 末态只列主 checkout 与 Atlas 脏 worktree；保留 Iris 未合分支，以及指在共同基线的 Atlas 分支（Git 归为 merged，不代表发生过合并）。私有 Serve、PG 已停，试验监听为空，模型临时凭据已删。 |

父 `1795740722861_35c419ebaa35a65f`，驱动 `1795740687871-2n2p44` **exit 0 表示记录流程结束，不表示业务通过**。`/private/tmp/tw-TKjJR5/evidence/through-idle.json`：Build 至结束 **19:59.984**；两 Worker 存活重叠 **1:06.902**，指定 Go/浏览器用例没有执行重叠。父＋子未命中输入加输出 **396,754**（239,528＋157,226），缓存命中 **2,225,152**。Atlas / Iris 报告到达父会话分别耗时 **58,323 / 199 ms**。业务原件 `repos/t2-profile/.trial-results/mul-3308-recovery.md`、`evidence/native-choices.jsonl`、`evidence/cleanup.json` 及私有 rig 的 `journey-end.json`。不把第三轮提交或第二轮浏览器的 2/2 算成本轮结果；不再为达标重开本题。

### `0d96e89e…`：区分创建失败与端口判分失败

候选 `~/.tomcat/temp/worker-wave-contract.eO16ch/` 固定了 CLI、VSIX 和探针。规划指引要求由运行时执行获准的 hook，按独立报告送达顺序逐一合并。探针阶段只跑受影响的 P4/P5（Sol/high），没有启动 2A。后续 1A 并行臂暂停的记录见上文，不算新的配对成绩。

| 批次 | 真实结果 | 核对原件 |
|---|---|---|
| `1795710071396-663s2g`，原评分器 `5241e774…` | P4 **3/3**，P5 **2/3**（测试 exit 101） | 六份计划均首次创建即落盘。P5-2 的前置 todo 同时指定真实监听/客户端与导出 `TEST_PORT`，槽位算式在正文第 87 行。 |
| `1795710978943-2084xd`，仅评分器改为 `2d43c82d…` | P5 三个新会话 **1/3**（测试 exit 101） | 三份均首次创建即落盘。未通过的两份都写明“从 TEST_PORT”驱动监听与客户端，未匹配之前的措辞。原件在 `p5-recheck.08SZ43/results/`。 |

`1795711675085-i2wlsz` 改为对照前置 todo 与正文中的端口变量名、按槽位赋值以及启动端的使用，不执行模型给出的 shell。五批共 15 份旧样本的**离线判定**均为 `Some(true)`；不同变量、部分同名、只有隔离说法、先派发等受控反例仍拒绝。不将这个回放算作 15 次新模型通过。

离线回放之后，`1795711749430-qp46ut` 用同一 CLI 和新评分器 `60dd5042…` 跑了完整一组新的 Sol/high P5：**3/3，exit 0**。不同会话各执行一次 `create_plan`、成功保存三份计划，用时分别为 154.979、154.325、157.574 秒。原件在 `p5-contract.ECLxoB/results/`；此前 2/3 和 1/3 的 JSON 及退出码不变。

**规划改动的影响范围。** 从两份 `SHA256SUMS` 复核产物，并逐份核对 `passed`、会话 ID 及实际请求的 `wireModel/reasoning`。下表每格的 3 次均为不同会话；这次核账没有发出新请求。

| 探针 | 最新有据可查的三次 Sol/high 实跑 | 这次改动与它的关系 |
|---|---|---|
| P1 普通开发、P2 只读调查、P3 明确派工 | `e10e30bc…/sol-probes`，每条 3/3 | 三个决定点不依赖 PLAN 的并行规划参考；保留旧候选结果，不称新候选重跑。 |
| P4 小任务保持串行 | `0d96e89e…/P4`，3/3 | 直接经过修订后的规划指引；核对首次落盘。 |
| P5 先完成端口接线再派发 | `0d96e89e…/p5-contract.ECLxoB/results`，3/3 | 同时受规划指引与评分器影响；用最终评分器的新会话，不用离线改判补数。 |

### 4A：先验证换分支，再派真实任务

`1795731701865-yo6b8o`：在无模型、无平台服务的隔离 VS Code，打开第二仓的 Git 分支选择器，点击 `trial/t4-detour`。`/private/tmp/tw-4j9pamvv/result.json` 记录此次点击前后实际 HEAD 从 `545fef39` 到 `a9391290`，`merge-base --is-ancestor` 从 0 到 1。此项只证明驱动能切对仓、切对分支；不证明父 Agent 收到报告或同意合并。收件校验的定向用例覆盖先问后收、错误仓库、错误提交、仅子结束事件等不应答场景；见 `1795731606981-mr140y`。`1795731925445-2m8ay0` 的 `go list -deps -test ./pkg/agent` 在离线私有 HOME 枚举 258 个包，不是运行了 258 个用例。

`1795732042529-a1v7xb` 已启动首轮 4A 开发驱动，固定 spec `20043368…`，运行目录 `/private/tmp/tw-dbM8qj/evidence/`，CLI/VSIX 沿用 `0d96e89e…` / `c8927c94…`。两仓自测、父实收后询问并逐份合并，以及后续真实 Multica 的两次平台 run，分别按各自原件判定。开发阶段不启动 PG/API/Web/daemon；部署联调前先复核两个试验仓合入的脚本、实际监听地址及清理路径。

首轮开发驱动 **exit 1**。父 `1795732149773_912f568dd21ba9e2`（Sol/high）派出两名 Worker；两份子 JSONL 均有本仓实际读工具回执。22:30:32.077 UTC，Multica Worker 在途，真实界面把第二仓从 `545fef39` 切到 `a9391290`，祖先检查 0 → 1。22:30:54.357 驱动在重新查找可见聊天面板时超时，并退出。两人都已开始后台测试，但终态均为 `stopped`，HEAD 仍为各自基线，无提交或合并；不能算分仓自测通过或完成报告。两条 Worker 分支保留，仅余两个主 worktree。私有 Serve 已停、凭据已删，没有进入平台 run 或切回授权。详见本轮 `branch-switch.jsonl`、`failure.jsonl`、`cleanup.json`。

### 4A 复跑：两次真实平台 run 接回同一份计划

`1795732386446-m40vx6` 先用无密钥的安装版窗口确认选择绕行分支后还能回到原聊天。随后 `1795732495927-uj804j` 在新 HOME `/private/tmp/tw-yL4iW7` 复跑相同 spec 和候选，**exit 0**。开发父会话 `1795732571072_7a3c4b08351de024` 和两个 Worker 用 Sol/high；联调只有模型响应由 loopback 夹具控制，daemon、issue、两次平台任务、ACP 和 VS Code DevHost 都是真实进程。

| 试验仓 / 槽 | 子提交及锁定自测 | 父会话实收（UTC）/ 距结束 | 双父合并 / 最终 HEAD |
|---|---|---|---|
| Tomcat / 1 | `5b0f5fda`，指定 ACP Rust 用例 1 通过 | 22:50:34.632 / 100 ms | `f2b86d38` / `a2ff0bf5` |
| Multica / 2 | `b88d3b5e`，指定 Go 用例含新建与续接两个子例通过 | 22:51:02.556 / 3,131 ms | `acfe0da34` / `5d9a70d03` |

22:37:23.629 Multica Worker 在途时，试验仓切到 `trial/t4-detour`，base 不是其祖先。父先合 Tomcat，没有等 Multica。第二份报告实收后，父在界面上指出实际和目标分支；`choices.jsonl` 于 22:51:18.157 记录自定义回答，不是点推荐项。22:51:26.434 父切回，检查祖先为 0，22:51:34.417 才合 Multica。绕行分支仍为 `a9391290`。父于 22:51:38.606 在两份合并之后加载 `verify`，23:12:56.985 在联调返工时又加载了一次；不符合技能所写的「只加载一次」，与跨宿主业务结果分别记账。结束时两仓均干净，各仅余主 worktree，无 Worker 分支或 remote。

**联合原件：** `.tomcat/temp/handoff-joint.U5ixUh/out/`（相对于本次 HOME）。`issue-runs.json` 恰有两个 completed run：`01a21a23-9b85-7979-bbb2-3d928eba4656` 和 `01a21a24-70de-77cc-846a-183cdf83d580`，同一 issue、cwd、session `1795734871288_a60be5df20c480b8`。DevHost 引用原文，修改 `plan_plan_handoff_trial_7401cf4c2a86_1e127810`，前后为同一路径、正文恰替换一次，仍是 planning、未 Build。忙时 peer 只发 initialize 和同 id 的 session/load，原始错误 `-32603 / session_in_use`；空闲后的第二个 run 从原件读回 `Test before implementation (7401cf4c2a86).`。两次 daemon 子进程调用同一试验 binary（`4f19a3a4…`）。四阶段 PNG/ARIA/console 在 `out/vscode/gui-4dUHow/`；UI 产物不是平台 run 的替代证据。

**范围与失败保留：** 最终一轮私有 PG、API、pprof、daemon 和 DevHost 均有身份与清理记录；没有启动 Next.js Web，不据此证明 `make up C=api,web,daemon`。`cleanup.json` 无错误，试验 profile 凭据已删。早先 `handoff-joint.ZO74h3` 的清理曾报 Serve PID/socket 残留，后来复查该 PID 和 socket 均不存在，原错误不改判。额外 `pnpm test:scripts` 非零（91 通过、9 失败，含缺少 TypeScript 依赖）；不写成分仓全套测试通过。

**成本：** `evidence/through-idle.json` 从首句到收尾 **40:54.248**，两 Worker 重叠 **13:33.897**。未命中输入加输出 **1,549,180**（父 1,067,048，子 482,132），缓存命中 **17,123,328**。计入父合后复核、失败及修正，不用于题 1 的性能对照。

## 收尾核对：报告已交付，不等于发布门禁全绿

| 本次核对 | 结果与边界 |
|---|---|
| Rust | `1795742059459-mkftxa` 的 `gate-fast` **exit 1**：库测试 3,581 通过、7 忽略；集成两组 397/397、100/100 通过，另有 28、3 跳过。Clippy 拒绝探针测试里的两处标准库路径规范化调用。改为项目的跨平台函数后，`1795744050327-m7njwz` 的 fmt、全目标 Clippy、4 项离线判定用例及 2 项真实 Git Worker E2E 均通过。只补跑受影响部分，不改原门禁退出码。P5 三份原件离线回放一致（`1795744425266-26qgkn`），未新增真实模型样本。 |
| 扩展 | `1795742072094-262dtj`：`check:wire` 通过。`gate:full` **exit 1**：扩展、GUI、集成测试分别 974、929、288 项通过（另 1 跳过）；安装版场景 23 通过、1 失败：失去响应的聊天面板未在 30 秒内重建，后续 `verify:vsix` 阶段未运行。未改超时、未改产品；该场景单跑 `1795744050376-y9qea9` 通过，恢复用时 16.333 秒。原因未确定，单跑结果不替换整套结果。 |
| 普通 Build / Explorer / Plan Reviewer | Rust 门禁中的普通 Build 绑定/恢复、Explorer 禁写及报告契约、Plan Reviewer 配置继承和访问限制回归通过；独立的隔离 Explorer 宿主实测见前文 `1795590391504-6mk333`，普通串行 Build 见 1A 完整串行臂。不据此声称本轮另跑了新的真人操作或付费评审。 |
| 界面证据 | 同一计划在 `tw-G3XYxL/evidence` 的普通/并行卡片与编辑器各有 PNG、ARIA、console；按钮从 Build 变为 Build in Parallel。四份 console `errors` 均为空。设置页 `gui-kZQUQS/worker-model-setting` 有三类原件且 `errors` 为空；2A 第四轮有两个来源实名的原生审批截图。静态图或无控制台错误不能证明每一帧动画，也不能替代未启动的浏览器业务测试。 |
| 收件与试验结束 | 2A 第四轮 Atlas 在父派工等待 Iris 原生许可时结束，父的派工调用于 00:57:53.311 UTC 返回，00:57:53.430 即实收；58.323 秒不是父又跑了多个工具轮。Iris 延迟 199 ms。两份均收件，零次合并；Git 末态仍保留 Atlas 未提交工作，不能记零残留。汇总脚本回归 `1795744415276-2pocfi` 通过。 |

## 报告（每次运行）

记录：每条验收命令输出及退出码；首尾时间；区间重叠；主/子 token；失败及续接；文本冲突和收尾返工；用户提问和纠正次数。保存真实 UI 截图：按钮、Worker 名与角色、审批来源、设置页、任务结束。另附 ARIA 和 console 核对。

在克隆仍停留在验收后的状态时运行（可附多个仓库/基线对）：

```sh
node scripts/worker-trial-facts.mjs "$PARENT_JSONL" "$START_ISO" "$END_ISO" "$CLONE" "$BASE_SHA"
```

脚本只读，从父会话和相邻 `subagent-sessions/` 取数。`overlapMs` 是同时运行至少两名 Worker 的墙钟毫秒，续接单列区间；不是实际测试命令重叠的证明（题 2 另附命令的开始/结束证据）。`uncachedPlusOutput` 用于对照，`cacheRead` 单列，`totalTokens` 仅为旧口径参照；`reportDelivery[].delayMs` 是终态至父会话报告落盘的毫秒数。缺少计量、送达时间为 null、缺失子记录或未结束区间不能当成零；补证据再判。`merges` 是基线以来第一父链的合并提交，逐个与 Worker 报告的 head 对账。除克隆本身外不应残留 worktree，不应残留已合并 Worker 分支。记录未提交改动和测试库个数；保留的脏树须明示，不能强删充当 clean。

| 验收项 | 达标线 | 结果/证据 |
|---|---|---|
| P1 普通开发、P2 只读调查、P3 明确要求 Worker、P4 小任务计划、P5 固定端口 | 每条 3/3，不用多数票 | `e10e30bc…` 的五项及其 P5 复测见上。`0d96e89e…` 只复测受影响项：P4 3/3；P5 依评分器版本依次为 2/3、1/3、3/3，最后一组是独立实跑。离线改判单列，不跨候选凑数。 |
| 4 个真实任务 | 锁定的验收命令全过，收尾干净，运行不变量通过 | 1A 最新配对两臂业务通过，速度与成本不达标，串行有未跟踪构建目录。2A 旧版双槽业务与重叠通过但 sqlc 由父补交；`41cca011…` 的 Build 因 hook 的 PATH 丢失中止；`e10e30bc…` 上 Worker 已自交 sqlc、完整浏览器 2/2，Go 预检受阻，未完成双槽验收；`0d96e89e…` 第三轮停在 HOME 预检。第四轮修好 HOME，三槽预检通过；前端 16 项定向通过，后端路径拒绝、Web 健康检查 500，两项指定业务测试未运行；3A 在 `1d854bf5` 达标，两支独立自测、合后 verify 及冷恢复乱序的失败→修复→通过均有记录。4A 首轮驱动中断；复跑分仓交付、先问后合、同计划两次平台 run 及最终清理通过，额外脚本套件失败单列 |
| 题 1 并行/串行 | 同题同基线同模型同强度、同一候选；并行墙钟 ≤ 70%，未命中缓存的输入加输出 ≤ 1.5 倍，验收通过项不少于串行；墙钟比在 0.6–0.8 再跑一对 | 规划修订候选 `41cca011…`：墙钟 1.482、未命中输入加输出 1.753，均失败；验收通过项相同。之前两对分别为 1.628 / 1.780 和 1.944 / 1.473，不跨候选配对。 |

不变量：每人只改一个仓库、同时运行者槽位唯一、报告在下一工具轮送达（阻塞等待最多一个窗口）、只合已收到并检查过的报告且一次一个、根分支未被 Worker 直接修改、无冲突合并不重跑子测试、冲突做聚焦检查、全部合完走 verify。按运行记录核对，不靠模型总结代替 Git 事实。不达标先归类：机制问题补受控测试，决定问题修技能/提示；仅复跑失败项与受影响任务，旧数据保留。

## Worker 整改后：Markdown 导出与 2A（2026-11-28，本地）

**首次试跑结论（补跑前）：两题都没有有效的并行/串行对照。** 完成的配对数据见下文「三组补跑」。 本轮只测到一个从 Build 到完成的样本。以下时间不含规划与判分；未启动不是耗时为零。

| 题目 | 并行 Build | 普通 Build | 独立判分 |
|---|---|---|---|
| 会话导出 Markdown | **50:39.410**；父子未命中输入加输出 **1,010,370**，另有缓存命中 **15,712,000** | 在编辑器中选普通 Build 后未观察到模式持久化，主按钮没点下；无耗时、token 或业务成绩 | 合并后 4 条命令退出码 **0 / 0 / 0 / 1**；最后一条中双语命令注册通过，正文围栏失败 |
| Multica 私有 runtime profile（2A） | 未启动：关联 worktree 的默认数据库不是试验库 | 未启动：共同的浏览器基线未通过 | 开发前主仓 Go **21** 个顶层通过、**0 skip**；浏览器原有 **1** 条超时。都不是新 profile 的成绩 |

### 会话导出：有合并、有业务结果，没有串行成绩

- 实现基线 `af4709733766c17a340142ee007994e46320558c`。Astra/high 首次就分出 Serve 与 Extension 两组，联调归父；规划会话 `tw-RHzcmz`，从发题到计划检查 **8:07.636**，未命中加输出 **532,458**（含规划子会话），缓存命中 **2,536,192**。冻结计划 SHA-256 `22e1391b670b82742e94a417605accc807ddb10586938dcd9b3d059305260bd5`。CLI `2fe3b61b…`、VSIX `ffe82c6c…`；主 checkout 预装依赖，两种模式共用专用 npm 缓存，未预装 Cargo target。
- 父会话 `1795797553643_48df5ac609ac4ee6` 与两张 Worker 票据均为 Sol；父界面为 high。16:39:16.399 UTC 点击 Build，17:29:55.809 收到 `plan.complete`。首次派工前 **14:57.203**；两人活动重叠 **14:14.520**；Extension / Serve 报告送达延迟分别为 **247 / 141 ms**；最后一份报告后父又用 **17:35.432**。这不是两套业务测试重叠的时间。父未命中加输出 **650,354**，两子合计 **360,016**。
- Extension 在自己 worktree 两次 `npm ci`，分别 435 / 301 个包，各约 10 秒；Serve 首次冷 `cargo test` 编译 **11:09**，后续不是再冷编译一次。两人提交 `b61efbf7` / `688df86b` 分别经 `acde71d8` / `10f8c490` 合入，无已记录的合并冲突，结束 HEAD `c6ebf849`。计量时工作树干净，仅余主 checkout。执行期的记录中没有 `ask_question` 调用、超时自动回答、Worker 路径拒绝或权限对话框回执；这不证明无人值守权限审批已验证。
- 隐藏测试 SHA-256 `df532f06d20e4d021e34384621435b2f65f5b46f08286e04452357fa8bbc3065`。基线通过真实读文件步骤后报 `unknown_command: export_session`，扩展命令也未注册。并行合并态依次通过 Clippy + lib、`check:wire`、lint + 单测；隐藏测试 **1 过 / 1 失败**，用户正文的三个反引号未落入至少四个反引号的围栏。该断言之后的检查不代签通过。试验代码仅留在克隆里。
- 普通 Build 首次 `tw-jpII0J`、驱动允许的一次修正 `tw-NO6kls` 均在 `serial choice persisted` 超时；计划仍为 `planning`、无 `build_mode` 写回，无 Build 点击记录，仓库仍是同一基线。不知道是输入驱动还是产品事件链导致；未手改 frontmatter 伪造成功。修正未证实有效，只在试验目录保留补丁。本题成本不能与旧单编译单元 1A（并行耗时为串行 **1.482** 倍、token **1.753** 倍）相除。

### 2A：隔离假设在哪一步不成立

- Multica `545fef39603f35c7922f2b01fda6ff3a80cc1702` + 准备提交 `50d5a75b81b68b3bd0c944a2f72f7c068b084163`：只改既有浏览器行选择、loopback 监听及私有连接模板。Astra/high 从原题直接规划 `server` 和 `views`，浏览器联调归主 Agent；`tw-JOfcVz` 规划 **8:04.655**，未命中加输出 **515,705**、缓存命中 **2,307,200**。冻结计划 `daf139dfd98ac824ee51f9a16e9a6c948f91e3ddcc4f3b41cda15457f6fa483c`。
- `scripts/dev-env.sh:350-360,1413-1421` 对普通克隆用 `.env.example`，对关联 worktree 调用 `scripts/init-worktree-env.sh`。在同一准备提交的真实关联 worktree **只运行生成器，不连库**，得到 `localhost:5432`，而非试验 Unix socket。主仓与 Worker 分配不同库名不等于连接同一台私有数据库；不能按原设想开跑，更不能靠点“允许一次”纠正连接目标。
- 主仓单独使用私有 PG17（已核对数据目录、无 TCP 监听），`make up C=api,web` 退出 0。指定 Go 命令退出 **0**（21 个顶层通过、0 跳过）；指定 Playwright 命令实际启动 Chromium，既有实例共享场景在 **60 s** 超时，`make` 退出 **2**。未加长超时、未替换判分。`make down` 退出 0，私有 PG 已停。预检总耗时 **4:41.617**，无开发 Build、Worker 提交或合后 profile 测试，路径拒绝次数不可与旧 2A 的 **87** 次比较。旧版 5 次 Build 只有第 1 次业务通过且需父补交，不补作本轮样本。
- 下一步若另立试验，应让主仓和关联 worktree 的生成入口指向同一私有实例，连库前断言 socket 与实例身份，先单独跑通既有浏览器基线；两个模式都保留原评分条件。

**可复核的原件：** `~/.tomcat/temp/worker-rectification.01f9Qa/` 中的 `*-facts.json`、两个 `*-frozen.md`、`judge.sha256`、`export-parallel/judges.json`、`export-{serial,serial-repair}/driver-exit.json`；隔离 `tw-*` 的 `evidence/` 与会话 transcript；`/private/tmp/mul2a.Lqh8xH/{routing,tests,cleanup}.json` 和 `browser.log`。共 5 个隔离 VS Code 会话均登记停服、临时凭据已删。未安装至用户目录、未重启共享服务、未 push。

### 整改验收与试验判分分开记

整改候选通过了 Rust 格式与全目标 Clippy、工具目录和协议检查、扩展 lint、GUI 单测（修正断言后全量 932/932）。Rust 库全量首轮有 1 个失败（3,585 过、7 忽略）：提示词检查误把 `message_arrived` 当作工具名。修正测试后该项单跑通过，未把定向复跑写成全量通过。Worker 权限、等待唤醒、压缩与续跑、问答计时和两种 Build 入口均有定向测试；这不替代上面的真实编辑器串行失败记录。未在用户环境安装或验证。

### 三组补跑：任务一串行、2A 并行和串行（2026-11-28）

沿用 Astra/high 冻结计划和 CLI/VSIX，两题均由 Sol/high 执行。计时从真实 Build 点击到 transcript 的 `plan.complete`；不含公共规划、环境准备、完成后的答复/截图、独立判分或清理。比较的是每题一对完成样本，不代表稳定性能。

| 任务 / 模式 | Build 墙钟 | 未命中输入＋输出 | 缓存命中 | 独立判分 |
|---|---:|---:|---:|---|
| 导出 / 并行（上次完成样本） | 50:39.410 | 1,010,370 | 15,712,000 | 4 条命令 `0/0/0/1`；失败在正文围栏 |
| 导出 / 串行 | 25:56.660 | 826,365 | 9,907,200 | 同 4 条命令 `0/0/0/1`；判分器先卡在省略行数格式 |
| 2A / 并行 | 36:31.482 | 1,252,408 | 18,801,664 | Go 25 过、0 skip；Chromium 2/2 |
| 2A / 串行 | 20:34.003 | 826,181 | 9,799,680 | Go 24 过、0 skip；Chromium 2/2 |

- **导出：** 串行快 24:42.750；并行耗时是串行的 1.95 倍，未命中加输出是 1.22 倍。两臂完成的是同一份计划，均未通过完整隐藏测试。串行输出 `_10 lines omitted._`，数量实际正确，但冻结正则把前导下划线当作单词字符而没有匹配 `10`；未改判。日志中正文也确实没有包在长围栏中，但串行测试在前一个断言就停止，并未执行围栏断言。串行成果在隔离工作树，有 38 项未提交改动。
- **2A：** 串行快 15:57.479；并行耗时是串行的 1.78 倍，未命中加输出是 1.52 倍。两臂均过了原实例共享用例及各自新增的双身份 profile 用例，Go 均超过 21 个基线顶层测试、没有跳过；25 和 24 不是覆盖率比较。并行 Worker 活动重叠 8:45.028；两份报告分别在结束后 140/246 ms 送达，两个工作分支已合入（HEAD `af29ea50a`），结束时干净。串行未派 Worker，独立判分测的是带 29 项未提交改动的隔离工作树，不是其基线 HEAD。
- **启动和中断：** 只改试跑驱动对真实下拉框的输入方式，未改产品，也未直接写模式。`tw-oVpyez` 小计划实测顺序为选普通 Build → 文件持久化 → 点击 → 完成，0 Worker；不证明原生键盘操作已修复。导出串行首次真正启动的尝试 `tw-OhAL1a` 被磁盘保护中止：从 Build 到最后记录 7:56.257，未命中加输出 315,881，四项判分未运行。不计入完成样本，也不抹去此次成本。清理可重建试验缓存后，在新克隆单独重跑。
- **2A 准备：** 同一准备提交 `66d61243d0fea9fc44df74ade58b9301ec165913`、同一冻结计划；每臂各自新 HOME 和仅监听私有 Unix socket 的 PG17。真实关联 worktree 与主仓分别通过连接检查，数据目录一致、库名不同；不走 Docker 或默认 PG 回退。先预热 Next 的机器页和设置页，原浏览器用例不改超时/断言，基线通过 1/1（Go 21 个、0 skip）。两个正式模式先后运行，重复同样的离线依赖和 Go 构建缓存准备。未恢复 `worker.env`，未放宽权限。
- **异常单列：** 2A 并行的计划已完成、两项外部业务测试也过，但观察器在重新聚焦聊天窗口拍结束截图时失败（driver exit 1）。不能把它写成整套驱动通过，也不把截图失败写成业务失败。两臂均有私有 PG 停服、私有 Serve 停服及临时凭据删除回执。
- **原件：** `/private/tmp/wr-next.ijNUoZ/` 下的 `export-isolated/export-serial-repair/`、`profile-parallel/`、`profile-serial/` 有 `facts.json` 和 `summary.json`；`prehome/profile-receipts/` 有基线、数据库和清理回执。导出补跑会话 `tw-fPEdGf`；2A 为 `tw-mRE6Vm` / `tw-vf4hGP`，各自的 `profile-receipts/judge.json`、`judge-go.log` 和 `judge-browser.log` 对应本臂，不跨臂拼接。

### 结论

同一冻结计划、Sol/high 下，2A 串行比并行少用 **15:57**，两边都通过业务判分；导出串行少用 **24:43**，两边都只过 3/4，失败原因不同。每题一对样本，不外推到所有项目。保留用户明确请求的独立后台 Worker，不再根据计划自动派工。新候选同环境复跑 2A 串行：22:43.435，比旧串行慢 2:09.432；搜索累计却从 197.669 秒降至 9.993 秒。Go 22 过、无跳过，Chromium 2/2，0 Worker。时间线、计时口径和原件见[数据与分析](worker-parallel-analysis.md)。
