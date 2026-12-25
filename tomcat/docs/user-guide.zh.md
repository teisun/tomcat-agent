# tomcat 操作说明

<p align="center">
  <a href="user-guide.md">English</a> |
  <a href="user-guide.zh.md">简体中文</a>
</p>

本文档面向第一次使用 tomcat 的用户。若你主要在 VS Code 中使用，请先走插件路径；若你主要在终端中使用，再继续阅读下面的 CLI 章节。本文仍按"获取程序 → 初始化 → 逐功能体验"顺序，覆盖 tomcat 的主要使用方式与可用功能。

---

## 目录

- [先选使用方式：VS Code 插件 / CLI](#先选使用方式vs-code-插件--cli)
- [0. 下载 Release 二进制直接使用](#0-下载-release-二进制直接使用)
- [1. 下载源码并编译构建](#1-下载源码并编译构建)
- [2. 初始化与环境检测](#2-初始化与环境检测)
- [3. 配置管理](#3-配置管理)
- [4. 会话管理](#4-会话管理)
- [5. 工作区管理](#5-工作区管理)
- [6. 对话模式](#6-对话模式)
- [7. 审计日志](#7-审计日志)
- [8. 附录](#8-附录)
- [9. rquickjs 插件运行时](#9-rquickjs-插件运行时)

---

## 先选使用方式：VS Code 插件 / CLI

### A. 我主要在 VS Code 里使用（推荐）

直接走 VS Code 插件路径，不要先手动研究 CLI 安装细节：

```text
GitHub Release
   -> 下载平台对应的 bundled .vsix
   -> code --install-extension xxx.vsix
   -> Cmd/Ctrl+Shift+P -> Tomcat: Focus Agent Box
   -> 或打开右侧 Secondary Side Bar 后点击 Tomcat Agent Box
   -> 打开项目文件夹；空窗口会显示「打开项目文件夹」
   -> 在 Tomcat 设置里配置模型，然后开始聊（不必去终端跑 init）
```

平台扩展会自动安装/更新统一默认入口 `~/.local/bin/tomcat`（Windows 为 `tomcat.exe`），再使用这个入口；包内文件只作安装素材。独立安装也使用同一位置，每次平台扩展激活都可能把它换回包内程序，包括更新的或同版本的开发构建，没有关闭维护的开关。原生支持 Tomcat 的 Multica 沿用 PATH/登录 shell 发现；PATH 变化后请重新打开终端或桌面应用。

扩展包选择、显式覆盖、卸载边界，以及设置页版本信息下方、断线也能用的**查看日志**入口，统一看：

- [`tomcat-vscode-ext/README.zh.md`](../../tomcat-vscode-ext/README.zh.md)

### 原版 Multica Desktop（macOS / Windows x64）

确认公司允许、已登录 Multica、已配置 Tomcat 模型。在运行 Multica 的电脑上执行 `tomcat multica`，或在本机 VS Code 的 Tomcat 聊天框单独提交 `/multica`。无需二次确认，安装或升级不会自动启用。同账号下多个工作区的内置 Kiro 可能一起切换。

- **macOS**：新装或从旧版迁移都执行一次上述命令。它创建 `~/.local/bin/kiro-cli`，终端和其他软件也能找到它。这是 Tomcat 的兼容入口，不是完整 Kiro；发现其他 Kiro 或无法排除冲突时不安装。旧版登录项在入口就绪后撤销，不再依赖登录顺序。原版 Desktop 0.16.0 的 Daemon 约每 2 分钟探测一次；也可在空闲时仅重启 Daemon。若已有排队消息，先核对原任务，不要重发。
- **Windows**：设置保存在当前用户环境中，重启后不必重配。首次使用或重新登录后，先在 VS Code 打开 Tomcat，或在独立 PowerShell 运行 `tomcat serve start`，再从「开始」菜单打开 Multica。不要从旧终端启动。若仍未切换，保存工作后注销并重新登录 Windows。
- **Windows 切换**：若 Multica 已运行，停派并等本机任务结束，在系统托盘选择「停止本地 Daemon」→「退出 Multica」，再从「开始」菜单重开，必要时选择「启动本地 Daemon」。仅关窗口、只重启 Daemon 或使用 Tomcat 的 `/restart` 不会刷新 Windows 客户端环境。
- **确认**：`tomcat multica status` 只读检查入口及设置；macOS 还检查运行中进程的查找路径。它不保证接单。到「运行时」确认本机内置 Kiro 在线并列出 Tomcat 模型，再用无敏感内容的小任务验证。
- **撤销**：停派、等任务结束并检查绑定，运行 `tomcat multica disable`，按提示重开。关闭或卸载插件不会撤销。更多细节见[接入说明](architecture/tomcat-acp-host-integrations/multica-kiro-compat.md)。

### VS Code 首启与浏览器工具排障

```text
空窗口 → 打开项目文件夹 → 配模型 → 对话
没有浏览器工具 → 设置 / 连接器 → 看失败原因 → 修复 → 重新加载
```

- 空窗口尚未选项目，不能建项目会话。点**打开项目文件夹**，不用反复重试；设置页仍可用。仍显示 `unknown_session` 时，检查 `tomcat.path` 是否指向旧 CLI。
- 普通启动会补建缺失的 `~/.tomcat/mcp.json`，写入固定版本的 Playwright 默认配置，不要求跑过 `tomcat init`。已有空文件、坏 JSON、自定义配置均不覆盖。删除整文件后下次启动会恢复默认；长期不用请在设置里禁用来源，或设置 `connector.enabled=false`。
- 内置 Playwright 需要 **Node.js 20+** 和可用浏览器。首次准备或修复需要服务 PATH 能找到 `npm`，可能联网。「正在准备…」有独立的 120 秒时限。中断后点**重新加载**即可重试。准备好后从本地直接启动，不必清理 `npx` 缓存或改旧默认命令。找不到程序/权限不足会给出操作建议；启动即退出请查看 Tomcat 输出和 `~/.tomcat/agents/<id>/serve/serve.log`。不会自动安装浏览器。
- 改完 MCP 配置后点**重新加载**：先重读磁盘，再重连该来源，同时被修改或新增的其他来源也会自动连接。坏 JSON、目标被删除或禁用会明确报错；收到重连回执不等于已经可用。JSON 错误只显示类别、行列，不回显敏感值。
- 只想给某个来源更多时间？在 `mcp.json` 的对应条目中加 `"startupTimeoutMs": 60000`（启动、握手和工具发现）或 `"callTimeoutMs": 300000`（排队及可由进度续期的调用空闲时限），再点**重新加载**。单位为正整数毫秒，过去被忽略的同名字段也会生效。未填项分别继承 `tomcat.config.toml` 中 `[connector.mcp]` 的 `startup_timeout_ms`（30000）和 `call_timeout_ms`（120000），修改全局默认需重启。改 PATH 后请从命令面板显式重启共享服务，**会停止所有任务**；重新加载不会刷新后台的环境变量。
- Tomcat 运行期间代理或 VPN 发生变化、聊天请求报连接失败时，点**重试**即可按当前代理重新连接；401、429、503 等服务端返回的错误与此无关。

### B. 我主要在终端里使用

继续看下面的 CLI 安装与初始化章节即可。

---

## 0. 下载 Release 二进制直接使用

适合只想尽快运行 CLI 的用户。推荐使用一键安装脚本：它会自动识别平台、下载对应的 release 压缩包、校验 `SHA256SUMS`、解压后安装到 `~/.local/bin`。若该目录尚未加入 `PATH`，脚本会把 `export PATH="$HOME/.local/bin:$PATH"` 追加到正确的 shell 启动文件（zsh 会同时写 `~/.zprofile` 与 `~/.zshrc`）。

```bash
# 1. 一键安装最新 release
curl -sSf https://raw.githubusercontent.com/teisun/tomcat-agent/main/tomcat/scripts/install.sh | bash

# 2. 初始化
~/.local/bin/tomcat init
# 若当前 shell 已包含 ~/.local/bin，也可直接运行：
tomcat init

# 3. 验证
~/.local/bin/tomcat --help
# 或
tomcat --help
```

安装指定版本时，可在脚本后追加 `-v` 参数：

```bash
curl -sSf https://raw.githubusercontent.com/teisun/tomcat-agent/main/tomcat/scripts/install.sh | bash -s -- -v 0.1.8
```

如果你更希望手动下载 Release 压缩包，请先按平台选择对应的 `target`：

- Apple Silicon（M1/M2/M3）：`aarch64-apple-darwin`
- Intel Mac：`x86_64-apple-darwin`
- Linux x86_64：`x86_64-unknown-linux-gnu`

Release 资产命名格式为 `tomcat-<tag>-<target>.tar.gz`。CLI 现在使用独立 tag 命名空间，所以最新命名会像 `tomcat-cli-v0.1.8-aarch64-apple-darwin.tar.gz`。手动下载后的安装步骤如下：

```bash
# 1. 解压 release 压缩包
tar -xzf tomcat-<tag>-<target>.tar.gz

# 2. 若是 macOS 且文件来自浏览器下载，可先清除 quarantine
xattr -dr com.apple.quarantine ./tomcat

# 3. 安装当前程序并配置用户 PATH（不跑模型向导）
./tomcat self-install --add-to-path

# 4. 初始化
"$HOME/.local/bin/tomcat" init
```

`tomcat init` 会保存选定的模型、创建工作目录、部署资源并配置 API Key。初始化完成后，可继续阅读 [第 2 节](#2-初始化与环境检测) 与 [第 6 节](#6-对话模式)。

### Windows x64

Windows 没有一键安装脚本，请从 Release 页面下载 `tomcat-<tag>-x86_64-pc-windows-msvc.tar.gz`。先安装 [Git for Windows](https://git-scm.com/download/win)（`winget install --id Git.Git -e`）：`bash` 工具通过其中的 Git Bash 执行命令，不会使用 WSL 的 `bash.exe`。

```powershell
# 1. 解压（Windows 10 及以上自带 tar）
tar -xzf tomcat-<tag>-x86_64-pc-windows-msvc.tar.gz

# 2. 复制到 %USERPROFILE%\.local\bin 并配置用户 PATH，不跑模型向导
.\tomcat.exe self-install --add-to-path

# 3. 打开一个新终端（这样才能读到新的 PATH），然后验证
tomcat --version
```

请在 Windows Terminal、PowerShell 或 cmd 中运行 `tomcat chat`。Git Bash 自带的 mintty 窗口不在验收范围内。

---

## 1. 下载源码并编译构建

适合需要从源码运行、调试或参与开发的用户。

### 前置依赖

| 依赖 | 版本要求 | 用途 |
|------|----------|------|
| Rust | stable 1.70+ | 编译 |

### 构建

先获取仓库源码，再进入仓库中的 `tomcat/` 目录执行构建：

```bash
# 拉取源码后进入仓库中的 tomcat/ 目录
cd tomcat
cargo build --release
```

```bash
./target/release/tomcat --help
# 然后初始化一次；init 会创建 ~/.local/bin/tomcat 并写入稳定的 PATH：
./target/release/tomcat init
# 新开一个 shell（或 source 对应 profile）后再运行：
tomcat --help
```

查看版本：

```bash
tomcat --version
# tomcat 0.1.8
```

### Windows 开发环境

| 依赖 | 说明 |
|------|------|
| Visual Studio Build Tools | 勾选"使用 C++ 的桌面开发"（提供 MSVC 链接器和 Windows SDK） |
| Rust | `rustup`，默认 `x86_64-pc-windows-msvc` 工具链，并安装 `clippy` |
| Node.js | 22，用于 VS Code 插件 |
| Git for Windows | 提供 Git Bash，`bash` 工具和测试脚本都用它 |
| cargo-nextest | 运行集成测试分组 |
| ripgrep（`rg`） | `search_files` 的测试覆盖 ripgrep 后端（`winget install BurntSushi.ripgrep.MSVC`）；没有它时工具改用不带上下文行的兜底实现 |

仓库根目录的 `.gitattributes`（`* text=auto eol=lf`）让所有文本文件都以 LF 换行检出，不管 `core.autocrlf` 怎么设，Windows 上的夹具和快照都能逐字节一致。如果是在这个文件加入之前克隆的仓库，请重新克隆，让已有文件以 LF 检出。

请在 Git Bash 里运行测试门禁，不要用 WSL；PowerShell 里直接输入 `bash` 可能会进入 WSL：

```bash
cd tomcat
./scripts/run-integration-tests.sh gate-fast
```

插件侧在 Windows 上运行 `npm run gate:fast` 与 `npm run test:integration`。使用假 CLI 脚本的 VS Code 端到端测试（`gate:full`、`test:e2e:*`）只在 macOS 和 Linux 上运行；Windows 包由发布流水线用真实的 `tomcat.exe` 验证。

#### 编译并更新安装副本

首次使用 `tomcat init` 或 `self-install --add-to-path` 配好 PATH。之后 Windows 日常开发更新，在**独立 PowerShell/CMD 终端**的仓库根目录执行：

```powershell
.\scripts\dev-install.cmd
```

脚本只进入 `tomcat/` 并转交 `cargo run --release --bin tomcat -- self-install`。Cargo 负责编译并运行本次实际产物，沿用 `CARGO_TARGET_DIR`；编译失败就停止，不会误装 PATH 上的旧 EXE。普通 `cargo build` 和测试构建不安装。项目规则 `.cursor/rules/windows-dev-update.mdc` 为读取项目规则的 Agent 标明这个入口。

不带参数的 `self-install` 只把当前可执行文件安装到 `~/.local/bin`，不跑初始化向导、不修改 PATH、配置或凭据，也不重启服务；尚未初始化或配置损坏时也可用。`self-install --add-to-path` 额外确保用户 PATH，不要求先配模型。文件安装失败时非零退出、不继续写 PATH；PATH 失败也非零退出并给出手动步骤，已安装的程序保留。Windows 隔离 HOME 不允许改真实账户的 PATH。

两个平台都先把同目录临时副本写完整并落盘，再发布到入口。Unix 把已有软链替换成独立副本，普通文件通过原子 rename 替换；Windows 把运行中的旧副本停放为 `*.old`，再发布完整新副本，失败尽力回滚，后续安装尝试清理停放副本。强行结束进程可能留下未发布的 `.tmp`，或在 Windows 两次改名之间暂缺入口；再次安装会修复入口。这不是事务升级，也不承诺零残留。运行中的进程继续使用旧程序。Tomcat Agent 工具仍受嵌套调用保护，请在独立终端执行，不能删除保护标记。

**换文件不等于换后台。** 需要切换时，由你在 VS Code 主输入框发送 `/restart`；输入框不可用时用命令面板的“Tomcat: 重启共享服务（停止所有任务）”，也可在独立终端执行 `tomcat serve restart`。这会停止共享服务的所有任务，包括其他窗口/宿主的任务。关窗或 Reload 仍只断开本窗口。VS Code 现在默认使用用户级入口；显式非默认 `tomcat.path` 仍优先，包内文件只作安装素材。

macOS 在独立终端的仓库根目录执行 `./scripts/dev-install.sh`，编译并更新同一个用户级命令副本。清理 `target/` 不影响它，仅重新编译不会刷新副本。**下次平台扩展激活时，可能把这个开发副本换回包内构建。** 要持续使用开发构建，请让它留在构建目录，用 `tomcat.path` / `MULTICA_TOMCAT_PATH` 指定，终端直接运行完整路径；这些覆盖不关闭标准入口的维护。

### 工作目录

tomcat 默认将所有数据存放在 `~/.tomcat/`。可在 `tomcat.config.toml` 的 `[storage]` 段修改 `work_dir`。

子目录结构（由 `tomcat init` 或首次启动自动创建）：

```
~/.tomcat/
├── tomcat.config.toml                 # 主配置文件（tomcat init 生成）
├── models.toml                        # 模型清单（tomcat init 生成；增删模型只改这里）
├── agents/
│   └── main/
│       ├── agent/                 # 身份与凭据
│       ├── sessions/              # 会话 JSONL transcript
│       ├── logs/                  # 日志文件
│       └── audit/                 # 审计日志
├── workspace-main/                # agent_definition_dir：默认 agent 设计态目录
├── assets/
│   ├── .env                       # API Key 等敏感配置（0600 权限）
│   ├── .versions.json             # 内嵌资源 SHA-256 版本记录
│   ├── .lock                      # 并发写入保护锁
│   └── js/                        # 运行时注入脚本与 shim 资源
├── plugins/                       # 插件目录（见第 9 节）
└── memory/                        # 向量检索索引
```

详见 [directory-structure.md](architecture/directory-structure.md)。

目录概念速记：`agent_workspace_dir` 是当前会话绑定的工作目录（通常为启动 `tomcat code` 时的 shell 当前目录），是“当前目录 / 这个项目 / 相对路径”的语义来源，但不自动授权文件访问；`agent_definition_dir` 是 `workspace-<agentId>/` 设计态目录，也是默认可写根；`agent_trail_dir` 是 `agents/<agentId>/` 运行态目录。

---

## 2. 初始化与环境检测

### tomcat init — 三步向导

```bash
tomcat init
```

首次运行 `tomcat init` 时，主配置 `tomcat.config.toml` 只写入向导中选定的 `llm.default_model`。其余设置随安装版本采用相应的默认值。运行 `tomcat config get` 可查看生效值，包括 `TOMCAT__*` 环境变量的临时覆盖。向导不会把这些临时值写进文件。

再次运行向导会保留其他设置，包括旧配置中显式写入的 `serve.max_sessions = 16`。删除这一项并重启共享服务即可使用当前默认值 64。向导还会清理旧连接字段，移除旧默认项 `llm.max_concurrent_requests = 4`，让当前默认上限 16 生效。

模型怎么连（`api` / `provider` / `base_url` / `api_key_env`）已经全部迁到 `~/.tomcat/models.toml`。

三步流程如下：

1. **[1/3] 环境初始化**：先确保 `~/.tomcat/models.toml` 含由内嵌 `builtin_models.toml` 预置源释放出的受管预置条目（共 15 项，见下文 [models.toml](#modelstoml--增删模型与-mimo-token-plan)），再加载模型 catalog 进入交互式选模；随后将所选模型写入 `~/.tomcat/tomcat.config.toml`、创建目录结构、释放内嵌资源（modules 等）、在当前二进制来自本地构建时创建稳定的 `~/.local/bin/tomcat` 命令入口、清理旧的 tomcat 注入过的 `target/*` PATH 垃圾，然后把稳定行 `export PATH="$HOME/.local/bin:$PATH"` 追加到正确的启动文件（zsh 写 `~/.zprofile` + `~/.zshrc`；bash 写 `~/.bashrc`，并保持 `~/.bash_profile` 同时 source `.profile` 与 `.bashrc`；其它 shell 写 `~/.profile`）
2. **[2/3] 资源检查**：与 `tomcat doctor` 相同的检查项（配置合法、内嵌资源、资源版本等），**不包含** `.env` 权限与 `OPENAI_API_KEY` 环境变量提示
3. **[3/3] API Key 配置**：先按你在向导里选中的默认模型提示对应的凭证变量（例如 `OPENAI_API_KEY` / `OPENAI_GATEWAY_API_KEY` / `DEEPSEEK_API_KEY` / `MIMO_API_KEY` / `ANTHROPIC_API_KEY`），再可选顺手补其它 provider 的 key。可回车跳过；**跳过不会写入空 Key**。后续可再次运行 `tomcat init`、自行编辑 `~/.tomcat/assets/.env`，或直接执行 `tomcat model key set`

预期输出（节选）：

```
[1/3] 环境初始化
  ✓ 配置文件已写入: ~/.tomcat/tomcat.config.toml
  ✓ 默认模型: gpt-5.6
  ✓ 默认模型协议线: openai-responses
  ✓ 模型逻辑厂商: openai
  ✓ 目录结构就绪
  ✓ 已生成模型清单 models.toml（含全部受管预置模型）
  ✓ 内嵌资源已释放
  ✓ 已加入 PATH 环境变量

[2/3] 资源检查
✓ 配置合法 (~/.tomcat/tomcat.config.toml)
✓ 内嵌资源已就绪
  资源版本: modules=...

[3/3] API Key 配置
  ✓ API Key 已配置
  （或 ⚠ 未设置时的提示与 `.env` 路径）

初始化完成！运行 `tomcat code` 开始对话。
```

若无法自动写入 shell 配置，会打印 `⚠ 无法自动配置 PATH`，并给出一行可手动执行的精确命令：`export PATH="$HOME/.local/bin:$PATH"`。

**幂等性**：若 `~/.tomcat/tomcat.config.toml` **已存在**，会以现有配置为基线更新；`models.toml` 不会重写你已有的条目与注释，只会在缺失时补齐受管预置模型。第二次起会看到「已更新配置文件」与「受管预置模型已齐全」类提示。

**旧配置迁移**：如果老配置里还残留 `[llm].provider` / `[llm].api_base` / `[llm].api_key_env`，`tomcat init` 会允许你进入向导并在写回时清掉这些旧连接字段，把连接事实迁到 `models.toml`。

**与 `tomcat doctor`**：`init` 第二步与 `doctor` 共用同一套检查逻辑；配置与资源有疑义时可再运行 `tomcat doctor` 查看含 API Key / `.env` 的完整诊断。

### models.toml — 增删模型与 MiMo Token Plan

`tomcat init` 会生成 `~/.tomcat/models.toml`（**模型清单**）。这是「增删模型」的唯一入口：

- **启动自动加载**：`tomcat code` / `tomcat claw` 等启动路径会合并「内置模型表 + `models.toml`」，**同 id 覆盖内置、新 id 新增**，无需改代码、无需重新编译。
- **运行时单源、文件里可见可改**：常用预置的运行时事实源只有一份内嵌 `builtin_models.toml`：OpenAI Responses（`gpt-5.6` / `openai/gpt-6-astra` / `openai/gpt-6.1-sol`）、DeepSeek（`deepseek-v4-pro` / `deepseek-v4-flash`）、MiMo（`mimo/mimo-v2.6-pro`）、GLM（`glm-5.2`）、Kimi（`kimi-k2.7-code` / `kimi-k3`）、Gemini（`google/gemini-4-carbon` / `google/gemini-4-neon`，共用 `GEMINI_API_KEY`）以及 Anthropic Messages（`claude-fable-5` / `claude-opus-5` / `claude-sonnet-5` / `anthropic/claude-opus-5-5`）。`tomcat init` 会把这份内嵌预置原样释放到 `models.toml`，所以你既能直接看到 / 编辑 / 删除这些 seed 条目，也不会再维护第二份手写真相。
- **幂等生成**：`models.toml` 不存在则按受管预置清单创建；已存在但缺受管预置条目则**仅追加缺失项**；已齐全则原样不动——**绝不覆盖你已有的条目或注释**。重复 `tomcat init` 安全。
- **下架的预置照常用你的副本**：`gpt-5.2/5.4/5.5`、`utility-flash`、`mimo-v2.5-pro`、`claude-opus-4-8/4-7/4-6` 与 `claude-sonnet-4-6` 不再内置。升级从不改写已存在的 `models.toml`，所以早先 `init` 写下的副本继续可用，在设置页里和你自己加的型号一样显示。没有副本时（例如只装了 VS Code 插件），仍指向已下架预置的默认模型或会话会提示你重选。内置已删、只剩部分字段的旧覆盖条目会被跳过，并逐条给出诊断，不会让整个目录加载失败。
- **再加一个模型**：复制现有 `[[models]]` 段，显式填写 `api` / `provider` / `base_url`；`api_key_env` 可选，不写时默认推断成 `<PROVIDER>_API_KEY`。

字段语义：

- `id`：本地模型 id，给 `/model list`、默认模型选择、会话持久化使用
- `model_name`：真正发给上游的模型名；省略时默认等于 `id`
- `api`：走哪条 wire，目前支持 `openai`、`openai-responses`、`anthropic-messages` 与 `google-gemini`。Gemini 适配器会把 API 版本段统一换成 `/v1beta`。
- `provider`：逻辑厂商名，只用于凭证推断、展示、审计
- `api_key_env`：显式指定环境变量名；省略时自动推断为 `<PROVIDER>_API_KEY`
- `base_url`：既可以只填 host，也可以带显式厂商路径。tomcat 会自动补 leaf，所以 `https://api.openai.com` 会拼成 `/v1/...`，而 GLM 这类 `https://open.bigmodel.cn/api/paas/v4` 会保留 `/api/paas/v4/...`
- `kimi-k2.7-code` / Moonshot 端点说明：当前内置预置默认走 Moonshot 中国站 `https://api.moonshot.cn`，因为本仓 real-LLM 冒烟已按这个端点验证通过。Moonshot 全球站使用 `https://api.moonshot.ai`。如果你的 API Key 是在全球站申请的，请在 `models.toml` 里把 `base_url` 改成 `https://api.moonshot.ai`。

### 模型 Speed 与 Effort（VS Code）

```text
模型菜单 → 点某一行 Edit
              Speed   Standard / Fast
              ──────────────────────────────────
              Context 400K / 1M
              Effort  Low … Xhigh / Max
```

Speed 是服务加速，Effort 是思考强度，两者互不替代：模型同时支持时，可以 Fast + Max。改某一行的 Speed 不会切换当前模型，也不会改 Context/Effort；选择按模型记住，下次运行生效。

- 默认 **Standard**。OpenAI 协议的模型只要声明了速度控制，就会明确发送 `service_tier = "default"`，防止上游项目默认启用收费加速档；Anthropic 模型在 Standard 下不发速度字段。
- **Fast** 在 OpenAI 协议下发 `service_tier = "priority"`；在 Anthropic Messages 下发 `speed: "fast"`，并带 beta 头 `fast-mode-2026-02-01`。加速可能更贵，上游也可能拒绝或降档；菜单选中 Fast 不等于服务端真的按 Fast 执行。
- Anthropic 的 Fast 是研究预览，需要 Anthropic 为你的账号开通；只能直连 Claude API 使用，支持 Opus 5.5、Opus 5、Opus 4.8；价格约为标准的 2 倍，有单独的限流（超限返回 429），在快慢之间切换会让提示缓存失效。没开通、超限或型号不支持时，按上游错误原样提示，Tomcat 不会悄悄降回 Standard。
- 模型声明了 `supported_speeds = ["fast"]` 才出现 Speed 区，Standard 永远隐含；空列表或不写都隐藏 Speed 区，也不发速度字段。内置声明 Fast 的有 `gpt-5.6`、`openai/gpt-6-astra`、`openai/gpt-6.1-sol` 与 `anthropic/claude-opus-5-5`。
- Ultrafast 已删除。`models.toml` 或已保存的模型偏好里残留的 `"ultrafast"` 按 Standard 读入，文件不改写；所以 `["fast", "ultrafast"]` 现在只声明 Fast。
- 在设置页新建的型号，名字以 `gpt-` 或 `claude-` 开头、或参照的内置型号声明了 Fast 时，默认勾选 **支持 Fast**；已有条目一律不改。若中转不认 `service_tier` 或 Anthropic 的 fast beta，到该型号 **编辑 → 高级设置** 取消 **支持 Fast**（或在 `models.toml` 里删掉它的 `supported_speeds`）。
- 只有上游支持时才在 `supported_reasoning_levels` 里补 `max`；不会自动把已有 Xhigh 偏好改为 Max。

在 `models.toml` 里同时声明两者时，在已有 `[[models]]` 条目中写：

```toml
supported_speeds = ["fast"]
supported_reasoning_levels = ["low", "medium", "high", "xhigh", "max"]
```

**Tomcat 设置 → 模型 → 编辑 → 高级设置** 里的 **支持的思考强度** 支持英文、中文逗号，输入时原样保留文字，点保存才 trim、去空、去重；**支持 Fast** 是一个复选框，保存为 `["fast"]` 或不写。中转站配置是用户对能力的声明，不会自动探测网关是否透传。

### tomcat model —— 不手改文件也能管模型与 Key

如果你不想手动编辑 `models.toml` 或 `.env`，可以直接使用专门的模型管理子命令：

```bash
tomcat model list
tomcat model add claude-opus-gateway \
  --api anthropic-messages \
  --provider anthropic \
  --model-name claude-opus-5 \
  --base-url https://api.anthropic.com/v1 \
  --reasoning --tools \
  --thinking-format anthropic-adaptive

tomcat model key set anthropic
# 或：tomcat model key set anthropic sk-ant-xxxxx
tomcat model key list
tomcat model default claude-opus-gateway
tomcat model remove claude-opus-gateway
```

这些命令分别做什么：

- `tomcat model add/remove` 通过与运行时相同的校验路径更新 `~/.tomcat/models.toml`。
- `tomcat model key set` 既支持 `tomcat model key set <provider>`（交互式密码输入），也支持 `tomcat model key set <provider> <value>`（脚本友好）；它会以 `0600` 权限写入 `~/.tomcat/assets/.env`，保留其它键，不会在响应里回显明文 Key。
- `tomcat model list` 会显示模型来自内置表还是用户目录，以及对应 API Key 是否已就绪。
- `tomcat model default` 用来切换 `tomcat.config.toml` 中的 `[llm].default_model`。

VS Code 的 **Tomcat 设置 → 模型** 写的是同一批文件，按供应商分卡管理：

```text
Tomcat 设置 → 模型
  辅助模型 [deepseek-v4-flash · DeepSeek          v]   ← llm.title_model
  供应商                                [+ 连接供应商]
  ┌ Fcodex · api.fcodex.com · Key 已保存          [⋯] ┐   ⋯ = 更换 Key / 删除
  │  fcodex/gpt-6.1-sol      OpenAI Responses  默认    │
  │  fcodex/claude-opus-5-5  Anthropic         [编辑]  │
  │  + 添加模型                                        │
  └────────────────────────────────────────────────────┘
  还可以连接：DeepSeek · OpenAI · Anthropic · … · 其它地址...
```

- **一个 Key 槽（`api_key_env`）一张卡片。** 某家有了 Key 或你加过型号才出现卡片，每行各自显示协议。**更换 Key** 往同一个槽写新值。**删除** 会删掉你在该槽下加的型号，清掉指向它们的默认模型、辅助模型和会话选择，再删除 Tomcat 保存的 Key；系统环境变量提供的 Key 删不掉，界面会如实说明。内置预置仍留在“还可以连接”里。
- **+ 连接供应商** 可选 8 个预置（DeepSeek、OpenAI、Anthropic、Google、Kimi、智谱、Moonshot、MiMo，地址与协议固定）或 **其它地址...**，再填 API Key。型号清单合并三处来源：该家的内置推荐、用你刚填的 Key 向它的 `/models` 拉回的名字（这把 Key 只用于这次请求），以及你手填的名字；同名型号只留一个。卡片里的 **+ 添加模型** 复用同一个对话框并沿用该卡的 Key。点取消不写任何数据。
- **一把 Key 通用多协议**（中转的同一把 Key 在它的 OpenAI 兼容端点和 Anthropic 端点都能用）：用 **其它地址...** 连接一次，给每个勾选的型号各选协议。默认协议依次取同名内置型号的协议、`claude-*` 用 Anthropic、`gemini-*` 用 Google Gemini、其余用 OpenAI Completions。这些型号共用一张卡片、一个 Key 槽，槽名为 `{SLUG}_API_KEY`，例如 `FCODEX_API_KEY`。
- **同一地址两把 Key**（例如中转把 OpenAI 和 Anthropic 分成两个分组）：再连接一次这个地址，界面会问你是加到已有卡片（沿用已保存的 Key），还是用另一把 Key 新建卡片；新卡片的槽名加序号，例如 `FCODEX_2_API_KEY`。已有槽不改名、不迁移。
- **第一个配置成功的型号就是默认模型。** 还没有默认模型时，连接成功保存的第一个型号、或刚补上 Key 的卡片的第一行，会写入 `llm.default_model`；已有默认一律不覆盖，两个窗口同时保存也一样。当前默认不可用时，对话框会预勾 **设为默认**。你在某个会话里明确选过的型号保持不变。
- **辅助模型** 就是 `llm.title_model`：负责会话标题、回合标题和命令说明，默认 `deepseek-v4-flash`，可改指任意已配置型号。辅助模型缺 Key、不存在或未设置时，会话标题暂用对话模型生成，回合标题和命令说明暂不生成；设置页会如实提示，不会自动改选。上下文压缩默认跟随对话模型，除非你设置了 `context.compaction_model`。
- **编辑** 打开单个型号：地址（必填）、模型名，以及 **高级设置**（协议、Key 槽、思考格式、思考强度、Context、最大输出 token、**支持 Fast**、能力）。Tomcat 没有内置数据的型号，能力旁标注“默认声明，未探测”。
- Key 存在 `~/.tomcat/assets/.env`（`0600`）。后端从不把完整或部分 Key 字符返回 Webview，界面只显示 Key 已保存或来自系统环境变量。

**MiMo Token Plan 最小配置**（init 默认就帮你写好一条）：

```toml
[[models]]
id = "mimo/mimo-v2.6-pro"
model_name = "mimo-v2.6-pro"
api = "openai"                                  # 走 OpenAI-compatible /v1/chat/completions
provider = "mimo"                               # 决定取 MIMO_API_KEY
base_url = "https://token-plan-cn.xiaomimimo.com"  # 只填 host，后缀程序拼接
thinking_format = "doubao"
context_window = 1000000
capabilities = { vision = true, files = false, tools = true, reasoning = true }
```

- **Key**：设置环境变量 `MIMO_API_KEY=tp-xxxxx`（写入 `~/.tomcat/assets/.env` 或当前 shell）。`tp-xxxxx`（Token Plan）不能与按量 `sk-xxxxx` 混用。
- **base_url**：只填 **host**，`/v1/chat/completions` 由程序拼接，**不要**写成完整 endpoint。host 以你订阅页显示的为准（CN / SGP / AMS 区域代号对应中国 / 新加坡 / 欧洲）。
- **使用**：在 `tomcat code` / `tomcat claw` 里用 `/model mimo/mimo-v2.6-pro` 切换，或把 `[llm] default_model` 设成它。
- **能力边界**：`mimo-v2.6-pro` 能理解图片，但官方未写明支持 PDF 输入，故 `vision=true、files=false`；thinking 服务端默认开，本集成走豆包系 `thinking` 线格式。它替代 MiMo 将于 2026-10-21 停用的 `mimo-v2.5-pro`。

### OpenAI 与网关并存

如果你既想保留官方 `gpt-5.6`，又想加一条走公司网关的 `gpt-5.6`，不要复用同一个 `id`。推荐在 `models.toml` 新增一条：

```toml
[[models]]
id = "gpt-5.6_gateway"
model_name = "gpt-5.6"
api = "openai-responses"
provider = "openai-gateway"
base_url = "https://gateway.example.com"
thinking_format = "openai"
capabilities = { vision = true, files = true, tools = true, reasoning = true }
```

- 切到网关：把 `[llm].default_model` 改成 `gpt-5.6_gateway`
- 切回官方：改回 `gpt-5.6`
- `provider = "openai-gateway"` 默认会把 key 推断成 `OPENAI_GATEWAY_API_KEY`

### 在 Magpie 的 Agents 页选模型

使用包含受管模型支持的 Tomcat 构建，至少启动一次 CLI 或扩展。然后从仓库根执行 `magpie plugin add ./tomcat-magpie-plugin`，在 **Agents → Tomcat AI Agent** 选择模型。仅安装不改 Tomcat；连接才写 `~/.tomcat/models.d/magpie.json` 和 `llm.default_model`。用 `magpie tomcat default` 断开。连接、切换或断开后，在 CLI 或 VS Code 直接新建会话即可生效，无需打开设置页或重启服务。

实测平台：macOS 26.3.1 x86_64、Magpie 0.1.5183、Tomcat CLI 0.2.11 加本改动、扩展 0.2.30、VS Code 1.147.0。[插件说明和手配示例](../../tomcat-magpie-plugin/README.zh.md)另列出原版 CLI 用法、回环限制、自定义 `work_dir` 和卸载方式。Tomcat 拒绝编辑或删除受管模型定义。

### 旧配置迁移

`tomcat.config.toml` 以及合并的 `TOMCAT__*` 环境变量中，不认识或已删除的键会被忽略；启动时用一条警告日志列出路径，不改写文件。已知键的值类型错误或越界仍会报错。以后改变配置项的类型或含义时应使用新键名，使旧键仍可安全忽略。

这包括旧 `[llm].provider` / `[llm].api_base` / `[llm].api_key_env`、旧白名单键及 `[tools.bash].timeout_ms`。启动不会自动迁移旧连接信息：没有可用模型时，按现有模型配置引导重新添加，连接信息存入 `models.toml`。`tomcat workspace add` 等整结构写回操作保存时会丢弃不支持的键。工具参数、Serve 消息、会话索引与项目信任记录仍保持原有严格校验。

### tomcat doctor — 环境诊断

```bash
tomcat doctor
```

doctor 逐项检查环境并给出可执行的修复建议：

| 检查项 | 通过示例 | 失败示例 |
|--------|---------|---------|
| 配置文件 | `✓ 配置合法 (~/.tomcat/tomcat.config.toml)` | `✗ 未找到配置文件` |
| 内嵌资源 | `✓ 内嵌资源已就绪` | `✗ 资源释放失败` |
| 资源版本 | `资源版本: modules=def456...` | — |
| 代理语义 | `✓ llm.proxy 已配置，将优先于环境代理` / `✓ 检测到环境代理（HTTPS_PROXY）` | `⚠ HTTPS_PROXY 含首尾空格` / `⚠ ALL_PROXY 使用 socks5://...` |
| .env 权限 | `✓ .env 权限: 0600` | `⚠ .env 权限: 0644（建议 0600）` |
| API Key | `✓ OPENAI_API_KEY 已设置` | `⚠ OPENAI_API_KEY 未设置` |

每个失败/警告项都会给出 `→ 运行 tomcat init 或...` 修复建议。插件运行时相关检查见 [第 9 节](#9-rquickjs-插件运行时)。

代理诊断的规则是：

- `llm.proxy` 已配置时，优先于 `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`。
- `llm.proxy` 未配置时，Tomcat 的出网 client 会尊重环境代理；`web_search`、`web_fetch`、plugin `pi.fetch` 走同一套语义。
- `doctor` 会提示代理值的首尾空格，因为这类配置很容易造成“看起来配了代理，实际行为不一致”。
- 当前构建未启用 reqwest 的 socks feature，`ALL_PROXY=socks5://...` 不作为 `web_search` 的推荐配置；优先使用 `HTTPS_PROXY=http://...`。

---

## 3. 配置管理

`tomcat config` 提供对 `tomcat.config.toml` 的读写操作，无需手动编辑文件。

### 显示语言

```text
Settings → 通用 → 语言 ─┐
                       ├─ tomcat.config.toml 中的 ui.language
独立终端 config set ────┘
```

`ui.language` 支持 `auto`（默认）、`zh-CN`、`en`。在独立终端执行 `tomcat config set ui.language en`（或 `zh-CN` / `auto`）可修改同一份偏好。自动模式下，扩展跟随 VS Code 显示语言，独立 CLI 跟随系统语言。`TOMCAT__UI__LANGUAGE` 是进程级覆盖，例如 `TOMCAT__UI__LANGUAGE=en tomcat --help`。

Settings 保存后当前窗口及 Serve 原地切换，无需重启会话；其他窗口和独立进程下次启动读取。既有对话及已经生成的后端提示不重新翻译；VS Code 原生命令和菜单仍跟随 VS Code 自身语言。命令名、flag、配置键、模型 ID、外部原始诊断均保持不变。

置顶、安全删除和可跳过的计划审查见[扩展使用说明](../../tomcat-vscode-ext/README.zh.md#会话settings-与计划审查)。审查可能需要几分钟或更久，并消耗额外模型用量；跳过直接打开已保存的计划，不启动审查或执行。

明确说“切换到 Plan 模式”或“切回 Chat 模式”，Agent 才会调用 `mode_switch`。默认先确认；`tomcat acp --mode-switch=auto` 只省略这一步。切回 Chat 不会启动计划。

在 Plan 模式下，可以说“把计划保存到 `docs/login.plan.md`”，或指定 `docs/plans/` 让 Tomcat 自动命名。`create_plan` 不覆盖已有文件。相对路径以会话目录为准。任意位置的 `.plan.md` 只要有写权限就能原地修订。换会话时可向 `start_plan` 或 `update_plan` 传文件路径。执行期间只保护正在执行的那份计划，进度用 `update_plan` 更新。

当你明确要求实施或继续已保存的计划时，Agent 可调用 `start_plan`，不必再请你点 Build。在 PLAN 模式内会先通过现有问题面板确认；其它模式下直接开工。执行中可以用 `ask_question` 等你回答后继续；Stop 会中断回合并将计划停放为 pending。Build 和 `/plan build` 仍保留，把 todo 标为进行中不会顺带开工。

### 查看完整配置

```bash
tomcat config get
```

命令用 TOML 格式显示当前生效的设置。以下是输出节选。

```toml
[log]
level = "warn"
file_enabled = true

[llm]
default_model = "gpt-5.6"
title_model = "deepseek-v4-flash"   # 辅助模型，这是它的默认值

[context]
compaction_model = ""   # 留空：压缩跟随对话模型
...
```

`tomcat config get` 会合并程序默认值、`tomcat.config.toml` 中的设置和环境变量覆盖。模型连接细节（`api` / `provider` / `base_url` / `api_key_env`）在 `~/.tomcat/models.toml`，不会出现在这里。

### serve 网关

```bash
tomcat serve --stdio
```

`tomcat serve` 是给 IDE / GUI 宿主使用的 Agent Server 入口。Phase 1 当前只开放 `--stdio`：

- 上行：宿主经 stdin 发送一行一个 NDJSON 命令帧（如 `initialize`、`prompt`、`new_session`、`interrupt`）
- 下行：Tomcat 经 stdout 只输出 NDJSON 响应/事件帧，不夹杂普通日志
- 多会话：通过 `sessionId` 路由；未带 `sessionId` 时默认命中当前活跃会话
- 审批回环：`ask_question` 通过 `control_request` / `control_response` / `control_cancel` 往返

如需导出协议工件给扩展侧消费：

```bash
tomcat serve --print-schema
```

该命令会输出 schema 目录路径，目录内包含 `serve.schema.json` 与 `serve.d.ts`。

### 查询单个配置项

使用点路径格式查询，支持所有 TOML 嵌套字段：

```bash
tomcat config get log.level
# warn

tomcat config get llm.default_model
# gpt-5.6

tomcat config get llm.proxy
# （空或当前代理地址）
```

如果字段不存在：

```
未找到配置项: nonexistent.key
  同级可用项: [...]
```

### 修改配置项

```bash
tomcat config set log.level debug
# 已设置 log.level = debug

tomcat config set llm.default_model gpt-4o
# 已设置 llm.default_model = gpt-4o

tomcat config set log.file_enabled true
# 已设置 log.file_enabled = true
```

有默认值的常规设置可以直接用 `tomcat config set` 添加。即使文件里还没有 `[serve]`，执行 `tomcat config set serve.max_sessions 32` 也会自动创建该节并写入上限。重启共享服务后新上限生效。

Tomcat 根据已有值或程序默认值判断类型，校验通过才保存。键名拼错或值不合法时文件保持原样。对于 `llm.proxy` 这类既未写入文件又没有默认值的可选项，请使用 `tomcat config edit`。

### 启动预检与搜索工具安装

进入 `tomcat code` / `tomcat claw` 后，tomcat 会在后台探测 `search_files` 的快速实现依赖（`rg`/ripgrep 与 `fd`/`fdfind`）。若缺失，会按当前平台尝试后台安装（Unix 用 Homebrew 或 apt，Windows 用 `winget`）；该流程不阻塞聊天，失败时 `search_files` 会自动使用进程内 Tier2 兜底（walkdir + globset + Rust regex）。默认情况下这些预检仍会执行，但 `[tools]` / `[git]` 终端提示默认**关闭**，避免打扰输入。

如需关闭后台安装尝试，可在配置中设置：

```toml
[preflight]
auto_install_search_tools = false
```

也可以通过配置命令修改：

```bash
tomcat config set preflight.auto_install_search_tools false
```

如果想单独打开终端提示而不影响后台预检功能，可设置：

```toml
[preflight]
show_search_tools_ui = true
show_git_ui = true
```

对应配置命令：

```bash
tomcat config set preflight.show_search_tools_ui true
tomcat config set preflight.show_git_ui true
```

CI 或一次性运行可用环境变量覆盖：

```bash
TOMCAT__PREFLIGHT__AUTO_INSTALL_SEARCH_TOOLS=false tomcat code
```

### 用编辑器打开配置

```bash
tomcat config edit
# 使用 $EDITOR（默认 vi）打开配置文件，保存后自动重新校验
```

工作目录增删、工作区条目和路径或命令规则的追加共用同一把配置锁。每次读最新文件，只改目标列表，保留其他字段和注释；校验通过后才原子替换，不会把环境变量或未填写的默认值写进配置。`workspace remove` 只移除根目录记录，不删除工作区条目或磁盘目录。

### 路径规则（pathrules）

除工作区根目录外，可用 `tomcat pathrules` 追加细粒度路径规则（写入 `primitive.path_rules`，与内置 deny/readonly 规则合并生效）：

```bash
tomcat pathrules add ~/.ssh --mode deny      # 拒绝读写
tomcat pathrules add ~/notes --mode readonly # 仅可读
tomcat pathrules list                      # 查看 builtin / user / session 三段规则
```

路径支持 `~` 前缀；目标不存在时仅警告，仍允许写入配置。

---

## 4. 会话管理

tomcat 按 **scope** 组织会话：`tomcat claw` 绑定全局 scope，`tomcat code` 绑定当前项目 scope。每个 scope 下都可以有多条 session，并以 JSONL transcript 格式持久化；`tomcat session` 默认作用于当前默认 mode，也可显式传 `--scope claw|code`。

### 创建新会话

```bash
tomcat session new --scope claw
# 已创建会话: 1773299946709_70b6fc3c6c5723b2  agent:main:main
```

### 在主仓库查找 worktree 里的任务

```bash
tomcat session list --scope code
tomcat session search 177329 --scope code
```

主仓库和同一仓库的各个工作树共享会话列表。`[worktree]` 后面是任务的工作目录，`*` 只标出本工作树的当前会话。要用 `switch` 切换到另一个工作树的会话，请在该工作树执行。可以直接在主仓库用 `delete` 删除或用 `archive` 归档可见会话。

在 VS Code 主仓库窗口里，展开会话列表即可旁观 Multica 的 worktree 任务。悬停在会话标题上可以查看目录。任务结束后，如果 Multica 删除了工作树，仍可查看历史，无法继续执行。

同一个远程仓库的不同克隆、子模块各有自己的列表。没有 Git 时只共享同一目录的会话，上下级目录彼此独立。升级前的会话仍按原目录归属，不补记仓库信息或 worktree 标记。

### 列出当前 scope 的会话

```bash
tomcat session list --scope claw
# * 1773299946709_70b6fc3c6c5723b2  agent:main:main
#   1773299947001_aabbccddeeff0011  agent:main:main
```

无会话时输出：

```
当前无会话。使用 session new 创建。
```

### 切换会话

```bash
tomcat session switch 1773299946709_70b6fc3c6c5723b2 --scope claw
```

切换到不存在的会话时：

```
会话不存在: nonexistent-session-id
```

### 搜索会话

```bash
tomcat session search 1773299 --scope claw
# 按当前 scope 下的 key 或 session_id 包含关键词过滤，输出匹配的会话列表
```

### 归档会话

```bash
tomcat session archive 1773299946709_70b6fc3c6c5723b2 --scope claw
# 已归档会话: 1773299946709_70b6fc3c6c5723b2
```

### 删除会话

```bash
tomcat session delete 1773299946709_70b6fc3c6c5723b2 --scope claw
# 已删除会话: 1773299946709_70b6fc3c6c5723b2
```

---

## 5. 工作区管理

tomcat 通过 `workspace` 子命令管理 **额外**可访问的外部目录根（与每个 agent 默认可写的设计态目录 `agent_definition_dir` 不同）。授权列表为**全局**配置，持久化在 `~/.tomcat/tomcat.config.toml` 的 `[workspace]` 表（字段 `workspace_roots`），**所有 agent 共用同一份列表**。启动 `tomcat code` 时的当前目录不会自动加入该列表；需要访问当前项目时，可用 `tomcat workspace add --cwd`、对话中的 cwd lazy prompt 或 `/path <路径>` 授权命令显式加入。cwd lazy prompt 使用 `[s]` 本次会话允许、`[w]` 写入 `workspace_roots`、`[c]` 取消；输错选项会提示可选项并按取消处理，不会静默吞掉。若取消后工具再次因当前目录未授权失败，错误会提示下次触达 cwd 可重新选择 `[s]/[w]/[c]`，也可执行 `tomcat workspace add <路径>` 永久授权。旧的 `primitive.path_whitelist` 已删除，请使用 `workspace.workspace_roots` 或 `primitive.path_rules`。

### 添加工作区

```bash
tomcat workspace add /path/to/project
# 已添加工作区: /path/to/project
```

将**当前工作目录**加入授权列表（无需敲绝对路径）：

```bash
cd /path/to/project
tomcat workspace add --cwd
# 已添加工作区: /path/to/project
```

路径必须是已存在的目录；`tomcat workspace add` 须提供路径**或** `--cwd`。重复添加会去重。

### 列出已授权工作区

```bash
tomcat workspace list
# /path/to/project
# /another/project
```

### 移除工作区

```bash
tomcat workspace remove /path/to/project
# 已移除工作区: /path/to/project
```

### PackageManager 安装

从 T2-P1-017 开始，plugin / skill 的**正式安装入口**统一为 `PackageManager`。它只做本地 source 的静态校验、三层落盘和账本维护；真正的 runtime 发现仍然复用现有的 `plugins/` / `skills/` 三层扫描。

支持的 source 形态：

- `package.json` 顶层带 `tomcat` 块的 package 目录。
- bare plugin：带 `plugin.json` 的目录。
- bare skill：带 `SKILL.md` 的目录。

三层可见范围：

- `scope`：当前项目，落到 `<scope_root>/<workspace.project_resource_dir>/{plugins,skills,packages}`（默认 `.agents`）。
- `agent`：当前 agent，落到 `~/.tomcat/agents/<id>/{plugins,skills,packages}`。
- `global`：全局共享层，落到 `~/.tomcat/{plugins,skills,packages}`。

shell CLI：

```bash
# 安装到当前项目（非交互 shell 缺省即 scope；交互式 TTY 未传时会弹 chooser）
tomcat install ./my-package --visibility scope

# 安装到 agent / global
tomcat install ./my-plugin --visibility agent
tomcat install ./my-skill --visibility global

# 显式指定 scope 根
tomcat install ./my-package --visibility scope --scope-root /path/to/project

# 同层已有同名资源时允许覆盖
tomcat install ./my-package --visibility scope --force

# 查看已安装 package 账本（缺省列出当前 scope + agent + global）
tomcat packages
tomcat packages --visibility agent

# 按 package 名称卸载某层资源与账本
tomcat uninstall my-package --visibility scope
```

终端对话和 VS Code 输入框都能管理资源：

```text
/reload
/install './source with space/my-plugin' agent
/install ./my-skill current-project
/uninstall my-package agent
```

```text
外部 CLI / 手工改文件 → /reload → 本会话 Skill、工具和插件实例更新
对话内安装 / 卸载     → 自动执行同一套核对，不必再 /reload
```

- `/reload` 重扫有效 Skill 和插件资源，汇报增、删、改并更新下一轮模型请求；不重读任意配置，也不重连 MCP。当前**没有每次发送提示词都扫盘**，外部改动后请主动 `/reload`。
- `current-project` 是 `scope` 的用户标签，也可选 `agent` / `global`。终端 `/install`、`/uninstall` 缺层时弹选择面板；VS Code 不弹交互面板，缺参数返回用法。带空格的路径用引号。斜杠命令 `/install` 不支持 `--force`；要覆盖安装，先 `/uninstall` 再 `/install`，或使用外层命令行 `tomcat install --force`。
- `/uninstall` 参数是 `tomcat packages` 列出的**包名**，不是工具名；只卸载指定层包账本管理的资源。手工放入的资源，需手动删除本层 `plugins/` 或 `skills/` 下目录，再 `/reload`。
- 包安装本身仍只做静态操作。核对会把已删除插件从共享工具表下架，已获准调用可以收尾。更新插件时，本会话清理旧 VM 登记并通知退出；其他对话在当前轮仍可使用已有的旧 VM，下一轮核对再切换。旧 VM 不能再登记新能力，权限仍按出生时的清单判断。静态 Lazy 插件保持懒加载；Session 插件初始化可能在核对期间执行。无关插件保持不变。
- VS Code 在输入开头、空格后或换行后输入 `/` 弹菜单；路径和 URL 内不弹。选择只是插入文字，发送才执行；只有开头的共享命令且**纯文字**才被拦截，句中命令、含引用/附件的草稿仍当普通消息。等待回包期间禁用发送、压缩和 Build，结果显示为提示/错误气泡。旧 Serve 未下发命令表时不显示该菜单。

---

## 6. 对话模式

tomcat 提供两个正式对话入口：

- `tomcat code`：按项目隔离的对话模式，推荐默认使用
- `tomcat claw`：全局对话模式，不绑定项目 scope

历史命令 `tomcat chat` 仍作为**隐藏兼容别名**保留，行为等价于 `tomcat code`；对外文档与验收口径统一以 `code` / `claw` 为准。

### 前提条件

确保已运行 `tomcat init` 并配置了 API Key。`tomcat init` 会将 Key 写入 `~/.tomcat/assets/.env`，启动时自动加载。

也可手动设置环境变量：

```bash
export OPENAI_API_KEY=sk-...
```

### 查看主模型 Token 用量

```text
第一问（工具前后两次请求） 150 + 90 → 最近一轮 240，累计 240
第二问                       47 → 最近一轮  47，累计 287
```

- **VS Code**：普通会话和同一会话的旁观窗口，点击输入框旁的 `Ctx`（或用量按钮）展开，键盘可用 Enter 打开、Esc 关闭。按钮上的 `Ctx` 百分比表示当前上下文占用，不是用量。没有实测记录时不显示用量按钮。
- **会话平均缓存命中率**：VS Code 弹窗用主模型命中缓存的输入 Token 总数除以对应的输入 Token 总数。例如两轮分别命中 30/200 和 10/40，显示 `16.7%`（40/240）。未报告缓存读取量或读写数不合理的请求只计入用量表；明确报告读取量为 0 则计入平均值。没有可统计的输入时隐藏整行。旧会话保留原有用量，命中率从首次收到有效数据开始计算。
- **交互式 CLI**：在 `code` 或 `claw` 中输入 `/usage`，本地查看最近一轮和会话累计，不请求模型，也不上报平台。

每轮结束后更新。输入包括每次请求发送的历史、工具结果和缓存；输出包括推理，明细不再加一次。手动重试、回滚重发另算一轮，自动重试和关联续答并入当前轮。压缩、回滚和切换模型不退还已用 Token。只计主模型已报告的用量，缺失用 `—` 表示，部分缺失时本轮只显示已知数；不追补旧会话历史，不含标题、压缩和子 Agent 的独立调用，不等同于账单。

升级只替换文件，不会替换已运行的共享服务。请先确认所有窗口和宿主的任务都已结束，再在 VS Code 主输入框发送 `/restart`，或在独立终端执行 `tomcat serve restart`。

### 启动对话

```bash
# 按项目隔离（推荐）
tomcat code

# 全局模式
tomcat claw
```

banner 输出样例：

```
tomcat 对话模式 (模型: gpt-5.6)
输入消息开始对话，Ctrl+D 退出，Ctrl+C 中断生成。
输入 /help 查看命令列表。

> 
```

### 启动画面（Splash 吉祥物）

在**交互式终端**下启动 `tomcat code` / `tomcat claw` 时，banner 上方会先绘制像素风吉祥物「Tommy」（4 帧 idle 动画，播放一次后定格），随后照常打印上面的文本 banner。管道 / 重定向 / CI 等**非 TTY** 场景自动跳过绘制。

```toml
# ~/.tomcat/tomcat.config.toml
[splash]
enabled = true       # 关闭吉祥物：false
animations = true    # 只显示静态首帧：false
max_width = 56       # 居中参考宽度上限
```

环境变量 `TOMCAT_SPLASH=0` 可临时关闭；`NO_COLOR` 去除颜色转义。读屏器用户建议设 `animations = false` 或 `enabled = false`。

逐字流式输出 AI 回复：

```
u> 你好，介绍一下你自己

agent.main> 你好！我是一个通过 API 访问的 AI 助手，可以用中文或英文和你交流...
```

退出时：

```
再见！
```

### 本地命令

进入交互式对话后，tomcat 会在消息发送给 LLM 前识别以 `/` 开头的本地命令（完整列表以 `/help` 为准）：

| 命令 | 说明 |
|------|------|
| `/reload` | 重扫本会话 Skill 与插件工具 |
| `/install <source> <current-project\|agent\|global>` | 安装并同步资源 |
| `/uninstall <package-name> <current-project\|agent\|global>` | 卸载账本管理的包并同步 |
| `/help` | 显示当前支持的本地命令 |
| `/path <绝对路径>` | 为单个路径打开授权菜单（本次会话 / 写入工作区 / 只读 / 禁止 / 取消） |
| `/model`（`current` / `list` / `use <id>`） | 查看或切换当前会话模型（catalog 来自内置表 + `models.toml`） |
| `/thinking`（`minimal` / `summary` / `full` / `toggle`） | 切换 Thinking 展示档位（缺省为 toggle） |
| `/ckpt list [--limit N]` | 列出最近 checkpoint |
| `/ckpt show <id>` / `/ckpt diff <id>` | 查看 checkpoint 元数据或与工作区差异 |
| `/restore <id> [--path <rel>]... [--dry-run]` | 从 checkpoint 恢复 |
| `/plan` | 进入 PLAN 规划模式（默认保存到 `~/.tomcat/plans/`） |
| `/plan exit` | 退回 Chat 模式 |
| `/plan build <plan_id或路径>` | 在 Chat 模式开始或继续执行计划 |
| `/plan list` | 列出 `~/.tomcat/plans/` 下计划文件 |

直接拖拽或粘贴路径后回车不会触发授权菜单，会按普通聊天消息发送给 LLM。需要显式授权路径时，请输入 `/path <绝对路径>`。

终端 `/restore` 成功后会把磁盘历史重新装入内存，和 VS Code checkpoint 恢复保持一致；恢复后尾部若是未回答的问题，会自动续问。dry-run 或失败不改变内存上下文。

#### Checkpoint 启动目录建议

`tomcat code` 的 checkpoint 会把**启动时当前目录**当成工作区根。也就是说，如果你在一个塞了多个项目的共享目录里启动，checkpoint 每回合都会把整棵大树当成扫描范围。

实测（2026-06-09，本机 `~/.tomcat/temp`）：

- 共享目录 `~/.tomcat/temp`：约 `33031` 个文件，单次 `os.walk` 约 `0.313s`
- 单项目目录 `~/.tomcat/temp/iron-vanguard`：约 `3026` 个文件，单次 `os.walk` 约 `0.053s`

因此更稳妥的做法是：**先进入具体项目目录，再启动 `tomcat code`**。

```bash
cd ~/.tomcat/temp/iron-vanguard
tomcat code
```

如果你在 `~/.tomcat/temp` 这类共享目录里直接启动，即使现在已经加入了超时退避和噪音目录排除，checkpoint 仍然会盯住整棵共享树，卡顿概率会明显更高。

### 快捷键

| 按键 | 动作 |
|------|------|
| `Ctrl+D` | 结束输入，正常退出对话模式 |
| `Ctrl+C` | 中断当前生成，可继续输入下一条消息 |
| `↑` / `↓` | 历史输入切换 |

### 恢复上次会话（--resume）

```bash
tomcat code --resume
# 若使用全局模式，则对应为：
tomcat claw --resume
```

会从当前 scope（`code` 或 `claw`）的 JSONL transcript 加载历史消息，LLM 会拥有之前对话的上下文。

### 工具调用

在对话中，LLM 通过内置工具与宿主交互（Agent 循环自动多轮，轮次上限见配置）。常用工具如下（名称以 catalog 为准；旧名如 `read_file` 已不再接受）：

| 工具 | 说明 |
|------|------|
| `read` | 读取文件（可选 hashline 模式，配合 `hashline_edit`） |
| `write` | 创建或覆盖文件 |
| `edit` | 对已有文件做精确替换（支持多段 `edits`） |
| `bash` | 执行 shell 命令（可 `run_in_background` + `task_output` / `task_stop` / `task_list`） |
| `dispatch_agent` | 只读调查派 Explorer；明确委派的开发任务可派后台 Worker，在独立 Git worktree 中完成。 |
| `subagent_list` / `subagent_output` / `subagent_stop` | 看子任务、按 ID 取回已保存的报告、只停一个。`task_*` 只管 shell 命令。 |
| `list_dir` | 列出目录 |
| `search_files` | 在授权路径内搜索文件（优先 ripgrep/fd，缺失时进程内兜底） |

此外还有 `create_plan`、`update_plan`、`todos`、`web_search`、`web_fetch` 等，按模型与配置启用。

后台 Explorer 批次结束后，空闲的交互式 CLI 可以不等回车自动续跑。已经开始输入时会保留输入。中断主会话会取消它的子任务并丢弃待交付报告，但不会停掉已后台化的命令。

**让 Worker 开发。** 在对话中明确说「启动 Worker 实现 CSV 导出」。点击 **Build** 由主 Agent 执行计划；旧计划仍能打开和执行，但其中的分工标记不会启动 Worker。Plan 模式不能启动 Worker。

每个 Worker 从**一个仓库的已提交 HEAD** 建工作树，看不到源目录尚未提交的改动。它在自己的分支自测、提交。报告在主 Agent 的工具轮之间送达，空闲时会唤醒它；主 Agent 只合已看过报告的分支，一次一个，冲突做聚焦检查，全部合完再统一验收。回合结束时，Tomcat 用非强制方式删除已合入各仓库当前 HEAD 的分支；未合并的或 Git 拒删的都保留。干净的工作树由 Git 移除；移除失败会保留目录并在报告里给出路径。用 `resume_agent` 传入原 ID 和新指令即可续接：运行中追加指令，结束后恢复原会话。若已合并的分支被删除，会先确认上次提交已包含在仓库当前 HEAD 中，再从该 HEAD 重建同名分支。在设置页「子 Agent → Worker」可单独选模型和推理深度；不选就跟随主会话，由目标模型调整到支持的档位。修改影响新启动或重启的 Worker，不影响运行中的任务。

计划内派工会保留原计划路径，压缩或续接也能重读。独立任务按任务说明执行。Worker 用私有待办记录分工及逐项证据，报告附工作本路径。打开子会话可看本次模型和可用的推理档；Worker 旁看页还显示自己的活跃后台 Shell 和待办，结束后仍可回看待办。

**Worker 能用哪些外部工具？** 新派发或重新启动时，Worker 从主会话最近的工具清单中取得 `web_search`、`web_fetch`，以及共享 MCP 的 `tool_search`、`tool_describe`、`tool_call`、`tool_run_code`（须已配置共享服务）。搜索结果可复用，抓取的文件保存在各自的目录。追加指令不会刷新工具清单；连接器在调用时仍检查当前权限。停止 Worker 不会断开其他 Worker 的连接，也不会撤销外部服务已经执行的动作。

安装与配置由主 Agent 负责。Worker 不接收客户端临时接入的私有 MCP 或插件直接注册的工具。项目技能要先**在本地提交，再派新 Worker**；不必推送，父工作区未提交的技能不会带过去。可读的 Agent 层和托管技能仍可使用。

联调由主 Agent 在合并后跑。文件工具的写入范围是工作树；Bash 沿用命令检查与审批，**不是操作系统沙箱**。

**用户确认提示**（当 `require_approval_for_all_write = true` 时）：

```
[工具调用] write: /path/to/file
内容预览: ...
是否执行？[y/N]
```

按 `y` 确认执行，按 `N` 或直接回车拒绝。

> 可在 `tomcat.config.toml` 的 `[primitive]` 段调整确认策略：
> - `auto_confirm = true`：白名单内自动确认，无需交互
> - `require_approval_for_all_write = false`：写操作不强制询问

### 无 API Key 时的行为

若未设置 `OPENAI_API_KEY`，进入 `tomcat code` / `tomcat claw` 后会快速失败并输出错误提示（不会挂起）：

```bash
tomcat code
# Error: LLM 配置错误：...（含 key/API/失败 等关键词）
```

---

## 7. 审计日志

tomcat 将 4 原语操作、工具调用等记录到**独立审计日志**，便于事后排查。审计日志仅追加、不可篡改，与业务日志分离。（插件相关审计类型见 [第 9 节](#9-rquickjs-插件运行时)。）

**说明**：当前审计日志为明文存储；加密存储为后续 TODO。

### 审计日志配置

审计日志**默认开启**（`security.enable_audit_log = true`），无需额外配置。如需关闭可设为 `false`：

```bash
tomcat config set security.enable_audit_log false
# 可选：调整保留天数（默认 90）
tomcat config set security.audit_log_retention_days 90
```

审计文件存放于 `~/.tomcat/agents/main/audit/audit.jsonl`（专用 JSONL，仅追加）。

### 查看审计记录列表

```bash
tomcat audit list
# 或指定条数（默认 50）：
tomcat audit list --limit 20
```

输出格式（有记录时）：

```
#   时间                    类型          状态   详情
0   2026-03-10T10:00:00Z    primitive     ok     operation=Read path=/home/user/...
1   2026-03-10T10:00:05Z    tool_call     ok     tool_name=echo plugin_id=...
2   2026-03-10T10:00:10Z    hostcall      ok     module=fs method=readFile ...

共 3 条
```

无记录时给出友好提示。执行 `tomcat audit list` 时会按配置自动清理过期记录。

### 审计记录类型

| 类型 | 触发场景 |
|------|----------|
| `primitive` | LLM 调用内置原语（如 read / write / edit / bash） |
| `tool_call` | 插件或 LLM 通过工具注册表调用 tool |
| `hostcall` | 插件 JS 通过 `__pi_host_call` 调用宿主 API |
| `plugin_lifecycle` | 插件 load / enable / disable / unload |

### 查看单条审计记录

```bash
tomcat audit show 0
# 显示序号为 0 的记录的完整详情
```

序号不存在时：

```
未找到审计记录: 0
```

### 导出审计记录

```bash
tomcat audit export /tmp/audit_backup.json
# 已导出 N 条审计记录到 /tmp/audit_backup.json
```

导出为 JSON 数组格式，可用 `jq` 进一步处理：

```bash
jq '.[0]' /tmp/audit_backup.json
```

---

## 8. 附录

### 环境变量速查

| 变量名 | 是否必填 | 说明 |
|--------|----------|------|
| `OPENAI_API_KEY` | 必填（code/claw/LLM） | LLM API 密钥 |
| `HTTPS_PROXY` | 可选 | 全局 HTTPS 代理（curl 兼容格式）|
| `HTTP_PROXY` | 可选 | 全局 HTTP 代理 |
| `ALL_PROXY` | 可选 | 兜底代理；当前更推荐配 `HTTPS_PROXY=http://...`，`socks5://` 不作为 `web_search` 官方支持路径 |
| `TOMCAT__LLM__PROXY` | 可选 | 仅 LLM 请求使用的代理，覆盖 config |
| `TOMCAT__LLM__API_BASE_FALLBACK` | 可选 | 主 API 不通时的备用 base URL |
| `TOMCAT__LLM__DEFAULT_MODEL` | 可选 | 覆盖 `[llm] default_model`；未设置时以配置文件为准。代码里没有编译默认值：配置之前，新会话会提示你选择模型 |

> LLM 相关的 `TOMCAT__LLM__*` 变量可覆盖 `tomcat.config.toml` 中对应字段，`__` 作为嵌套分隔符。仓库与安装包**不会**默认注入这些变量；若本机 shell 里长期设置了旧模型 id，会导致与 `tomcat init` 新写入的 toml 不一致。
>
> `web_search` / `web_fetch` / plugin `pi.fetch` 的代理优先级与此保持一致：`llm.proxy`（或 `TOMCAT__LLM__PROXY`）优先；未配置时回退到环境 `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`。

> 测试仓库中的 `tomcat/.env` 只服务于本地/CI 测试夹具；生产 CLI 实际读取的是 `~/.tomcat/assets/.env`。两者都可能把代理变量灌进当前进程环境，但用途不同，不要混用排障结论。

### 常见问题

**Q: `tomcat code` / `tomcat claw` 启动后立即报错退出**

原因：未设置 `OPENAI_API_KEY`，或 key 无效。

```bash
# 检查是否已加载：
echo $OPENAI_API_KEY

# 加载 .env：
set -a && source .env && set +a
tomcat code
```

---

**Q: `tomcat code` / `tomcat claw` 连接 OpenAI 超时（curl exit 28）**

原因：当前网络无法直连 `api.openai.com`。

```bash
# 在 .env 中配置代理：
HTTPS_PROXY=http://127.0.0.1:7890
# 确保本机代理进程已启动，然后：
set -a && source .env && set +a
tomcat code
```

可用 `scripts/verify-openai-apis.sh` 验证连通性：

```bash
./scripts/verify-openai-apis.sh 1 2 3
# [PASS] GET /v1/models - HTTP 200
# ...
```

---

### 相关文档

| 文档 | 内容 |
|------|------|
| [README.zh.md](../README.zh.md) | 项目简介、快速开始 |
| [Architecture.md](openspec/specs/Architecture.md) | 系统架构与分层设计 |
| [src/infra/README.md](../src/infra/README.md) | 基础设施层（配置/日志/审计/事件总线）|
| [src/core/llm/README.md](../src/core/llm/README.md) | LLM 模块（OpenAI 适配器、流式输出）|
| [src/core/session/README.md](../src/core/session/README.md) | 会话管理与 CLI 设计 |
| [src/core/README.md](../src/core/README.md) | Agent 循环（多轮对话、工具调用、重试）|
| [src/api/README.md](../src/api/README.md) | CLI / chat / render 入口层 |
| [INTEGRATION_TEST_LOGGING.md](openspec/specs/guides/testing/INTEGRATION_TEST_LOGGING.md) | 集成测试日志查看方法 |

---

## 9. rquickjs 插件运行时

> **状态**：插件系统当前走**进程内 `rquickjs`**，不再依赖 WasmEdge、QuickJS wasm 文件或额外 C 运行时安装。`tomcat doctor` 只检查当前构建与 `rquickjs` 运行时是否可用。

### 运行时特性

- 入口仍是 `plugin.json` + `main.js` / `main.ts`。
- manifest 里有两条注册面：`tools[]` 给 LLM，`functions[]` 给宿主；两者都允许为空，但已声明的 `functions[]` 条目必须同时提供非空 `point` / `function`。
- 敏感能力统一走 `pi.*` hostcall，例如 `pi.readFile()`、`pi.writeFile()`、`pi.editFile()`、`pi.exec()`。
- `node:fs`、`node:child_process`、`node:os` 不会直接暴露给插件；会返回明确的 fail-closed 错误。
- 当前默认提供的轻量能力包括：
  - `path`
  - `util.format`
  - `events.EventEmitter`
  - `Buffer`
  - `crypto`（含 `hash` / `hmac` / `randomBytes` / `randomUUID` / `aes-gcm` / `ed25519`）
  - `@sinclair/typebox`
  - `ms`
- 可用环境变量：
  - `PI_PLUGIN_DISABLE=1|true|yes|on`：整套插件运行时入口短路。

**最小插件示例**

`plugin.json`：

```json
{
  "id": "my-plugin",
  "name": "My Plugin",
  "version": "0.1.0",
  "description": "体验用最小插件",
  "author": "me",
  "main": "main.js",
  "requiredPermissions": [],
  "tools": [
    {
      "name": "hello_world",
      "description": "返回一条问候语",
      "parameters": {
        "type": "object",
        "properties": {}
      }
    }
  ],
  "events": ["session_start"],
  "activation": "lazy",
  "requiredApiVersion": "1.0",
  "tags": []
}
```

`main.js`：

```js
pi.on("session_start", function () {
  pi.log("my-plugin: session_start");
});

pi.log("my-plugin: 已加载");
```

说明：

- 敏感能力一律走 `pi.*`，例如读写文件用 `pi.readFile()` / `pi.writeFile()`，执行命令用 `pi.exec()`。
- `tools[]` 是给 LLM 的静态工具契约；`functions[]` 是给宿主自己的静态函数契约。宿主函数不会进入 `ToolRegistry`，也不会出现在喂给 LLM 的工具清单里。
- `functions[]` 的 `point` 是宿主扩展点 ID，例如 `web_search.backend`、`test.echo`。宿主按 `point` 枚举候选函数，再回 VM 调用 `function` 字段对应的 JS 入口名。
- `pi.registerFunction(name, handler)` 只负责把 JS 实现绑定到当前 VM；宿主能否“看见”这条能力，仍然只取决于 manifest 里的 `functions[]`。
- `node:fs`、`node:child_process` 等 Node 内置模块不会直接暴露给插件；当前只保留少量轻量能力与 fail-closed alias。
- 加载期 `requiredPermissions` 本期默认放行，但真正敏感的文件/命令/会话能力仍由 `pi.*` 路由统一鉴权与审计。

**宿主函数最小示例**

`plugin.json`：

```json
{
  "id": "my-host-function-plugin",
  "name": "My Host Function Plugin",
  "version": "0.1.0",
  "description": "给宿主提供一个 echo 扩展点",
  "author": "me",
  "main": "main.js",
  "requiredPermissions": [],
  "requiredApiVersion": "1.0",
  "tags": [],
  "tools": [],
  "functions": [
    {
      "point": "test.echo",
      "function": "echoHost"
    }
  ]
}
```

`main.js`：

```js
pi.registerFunction("echoHost", function (params) {
  return {
    echoed: params && params.text ? params.text : null
  };
});
```

说明：

- `functions[]` 只报“我提供哪个宿主扩展点、回 VM 时该调哪个 JS 函数名”，不要把插件内部默认参数、排序或厂商细节上浮到宿主。
- 当前 host-facing function 与普通 plugin 一样复用 `project > agent > global` 三层发现 / 安装链；真正特殊的地方只在注册面：进入 `FunctionRegistry` 前会按 `point` 做 override，高层声明覆盖低层。
- 一个插件可以同时有 `tools[]`、`functions[]`、`events[]`，也可以只有其中一类。

```bash
tomcat plugin load ~/tomcat-plugins/my-plugin
tomcat plugin list
tomcat plugin info my-plugin
tomcat plugin disable my-plugin
tomcat plugin enable my-plugin
tomcat plugin unload my-plugin
```

`tomcat plugin load` 仍是**运行态加载入口**，会执行一次短生命周期初始化校验，并把登记信息写入全局 `{work_dir}/plugins/registry.json`。而 `tomcat install` / `/install` 是**安装管理入口**：它会按 `scope|agent|global` 三层分别写对应层的 `plugins/registry.json` 与 `packages/registry.json`，但不会在安装路径执行插件代码。后续会话激活会立即创建 Session 插件 VM，静态 Lazy 插件则等首次调用；`/install` 与 `/reload` 同步清单后复用这套激活策略。

实现细节见 [architecture/plugin-system-overview.md](./architecture/plugin-system-overview.md) 与 [src/ext/README.md](../src/ext/README.md)。
