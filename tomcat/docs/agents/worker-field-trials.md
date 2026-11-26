# Worker 实战验收记录

**当前状态：产品候选 `ae3d2c3e` 的五条探针达到各 3/3：P1、P2、P4、P5 取第二轮，P3 单独使用明确题面复跑（原题面 2/3）。1A 冷构建对照未达标：并行耗时是串行的 1.94 倍，目标是 ≤0.70 倍。** 两臂两条指定测试均通过，六项终端体验均为 6/6；未命中输入加输出为串行的 1.473 倍，在上限内。并行另缺结束截图，留下一个验收用的基线 worktree。2A 双 Worker 业务测试及重叠已验证（见下方正式 Build 记录）；3A、4A 尚未验收。

## 流程

```text
真实待办（每题两个候选）→ 用户选题 → 锁定基线和验收命令 → 在隔离的 VS Code 安装被测版
→ 五条探针各三次 → 任务 1 并行/串行 → 任务 2、3、4 → 取数、逐项判定
```

每次用独立克隆、独立父会话。按用户最新授权，由 Agent 在隔离 VS Code 中安装和操作，使用独立 HOME、用户配置和扩展目录；不安装到日常环境、不重启用户共享服务。下文剧本的「用户」操作由试验驱动执行，不替产品跳过提问或审批。记录开发构建的 CLI 与扩展版本、提交 SHA、`tomcat.path`、实际模型标识和推理强度。基线主 Agent 和 Worker 都使用 nickmjiang GPT‑6.2 Sol。若用 Astra 诊断，单列结果，不替换 Sol 基线。

从 `tomcat-vscode-ext/` 运行 `npm run compile`、`npm exec -- tsc -p e2e-harness/tsconfig.json`，再运行 `npm run trial:workers -- /absolute/spec.json`。spec 包含 `cli, cliSha, vsix, vsixSha`、`repos: [{source, base, arm}]`、`journey: {steps, answers?, forbidWorkers?}`；可用 `frozenPlan: {file, sha}` 导入未绑定计划。每次新建私有 HOME、克隆、扩展与用户数据目录，两个 SHA 都校验；空 steps 只验证真实安装，不读取密钥。动作见 `tomcat-vscode-ext/src/test/workerTrial.ts`。记录的 actions 是用户操作，不是测试命令重叠或报告送达的替代证据。

安装并确认版本后，用同一 revision 构建并固定探针测试二进制。运行器仅将项目 `tomcat/.env` 的指定键传入该测试进程，不导出到当前 shell。模型配置用已核对的 Sol Responses 路由；输出目录应是**尚不存在的绝对路径**：

```sh
node scripts/run-worker-probes.mjs "$PROBE_BIN" "$NEW_OUTPUT" "$TRIAL_MODELS_TOML"
```

基线的推理强度为 `high`。`baseline.json` 记录配置，`P1-1.json` 等文件分别记录决定与中止证据。不达标时可在脚本命令末尾加 `1` 至 `5` 只复跑对应题；Astra 诊断另设目录并指定 `TOMCAT_WORKER_PROBE_MODEL=nickmjiang/gpt-6.2-astra`。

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

## 报告（每次运行）

记录：每条验收命令输出及退出码；首尾时间；区间重叠；主/子 token；失败及续接；文本冲突和收尾返工；用户提问和纠正次数。保存真实 UI 截图：按钮、Worker 名与角色、审批来源、设置页、任务结束。另附 ARIA 和 console 核对。

在克隆仍停留在验收后的状态时运行（可附多个仓库/基线对）：

```sh
node scripts/worker-trial-facts.mjs "$PARENT_JSONL" "$START_ISO" "$END_ISO" "$CLONE" "$BASE_SHA"
```

脚本只读，从父会话和相邻 `subagent-sessions/` 取数。`overlapMs` 是同时运行至少两名 Worker 的墙钟毫秒，续接单列区间；不是实际测试命令重叠的证明（题 2 另附命令的开始/结束证据）。`uncachedPlusOutput` 用于对照，`cacheRead` 单列，`totalTokens` 仅为旧口径参照；`reportDelivery[].delayMs` 是终态至父会话报告落盘的毫秒数。缺少计量、送达时间为 null、缺失子记录或未结束区间不能当成零；补证据再判。`merges` 是基线以来第一父链的合并提交，逐个与 Worker 报告的 head 对账。除克隆本身外不应残留 worktree，不应残留已合并 Worker 分支。记录未提交改动和测试库个数；保留的脏树须明示，不能强删充当 clean。

| 验收项 | 达标线 | 结果/证据 |
|---|---|---|
| P1 普通开发、P2 只读调查、P3 明确要求 Worker、P4 小任务计划、P5 固定端口 | 每条 3/3，不用多数票 | `1d854bf5` 首轮 P1–P4 各 3/3、P5 为 2/3；同产品 P5 整组定向诊断复测 3/3。各轮原始结果分列于上文 |
| 4 个真实任务 | 锁定的验收命令全过，收尾干净，运行不变量通过 | 1A 冷构建两臂业务均通过；并行的结束截图及整场 worktree 清理未通过。2A 双槽业务与重叠通过，sqlc 由主 Agent 补交；3A 在 `1d854bf5` 达标，两支独立自测、合后 verify 及冷恢复乱序的失败→修复→通过均有记录。4A 尚未实跑 |
| 题 1 并行/串行 | 同题同基线同模型同强度、同一候选；并行墙钟 ≤ 70%，未命中缓存的输入加输出 ≤ 1.5 倍，验收通过项不少于串行；墙钟比在 0.6–0.8 再跑一对 | 同候选冷构建：并行/串行墙钟 1.944（失败），未命中输入加输出 1.473（通过），业务项相同。不是边界值；截图故障不改变计时结论。 |

不变量：每人只改一个仓库、同时运行者槽位唯一、报告在下一工具轮送达（阻塞等待最多一个窗口）、只合已收到并检查过的报告且一次一个、根分支未被 Worker 直接修改、无冲突合并不重跑子测试、冲突做聚焦检查、全部合完走 verify。按运行记录核对，不靠模型总结代替 Git 事实。不达标先归类：机制问题补受控测试，决定问题修技能/提示；仅复跑失败项与受影响任务，旧数据保留。
