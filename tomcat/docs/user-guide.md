# tomcat User Guide

<p align="center">
  <a href="user-guide.md">English</a> |
  <a href="user-guide.zh.md">简体中文</a>
</p>

This document is for first-time tomcat users. If you mainly use tomcat inside VS Code, start with the extension route first. If you mainly use it in the terminal, continue to the CLI sections below. The guide still follows the order "get the program -> initialize -> try features one by one" and covers tomcat's main usage patterns and available capabilities.

---

## Table of Contents

- [Choose Your Path First: VS Code Extension / CLI](#choose-your-path-first-vs-code-extension--cli)
- [0. Use the Release Binary Directly](#0-use-the-release-binary-directly)
- [1. Build from Source](#1-build-from-source)
- [2. Initialization and Environment Checks](#2-initialization-and-environment-checks)
- [3. Configuration Management](#3-configuration-management)
- [4. Session Management](#4-session-management)
- [5. Workspace Management](#5-workspace-management)
- [6. Chat Modes](#6-chat-modes)
- [7. Audit Log](#7-audit-log)
- [8. Appendix](#8-appendix)
- [9. rquickjs Plugin Runtime](#9-rquickjs-plugin-runtime)

---

## Choose Your Path First: VS Code Extension / CLI

### A. I mainly use VS Code (recommended)

Go straight through the VS Code extension path. Do not start by manually researching CLI installation details:

```text
GitHub Release
   -> download the bundled .vsix for your platform
   -> code --install-extension xxx.vsix
   -> Cmd/Ctrl+Shift+P -> Tomcat: Focus Agent Box
   -> or open the Secondary Side Bar on the right and click Tomcat Agent Box
   -> open a project folder; an empty window shows Open project folder
   -> configure a model in Tomcat Settings, then chat (no terminal init required)
```

The platform extension automatically installs/updates the shared default entry at `~/.local/bin/tomcat` (`tomcat.exe` on Windows), then uses that entry. The bundled file is installation material only. Standalone installations use the same location; every platform-extension activation can replace it, including newer or same-version development builds, with no maintenance-off switch. Multica builds with native Tomcat support discover it through existing PATH/login-shell lookup; open a fresh terminal/desktop application after PATH changes.

For package selection, overrides, uninstall behavior and the offline-capable **View Logs** link below the Settings version information, see:

- [`tomcat-vscode-ext/README.md`](../../tomcat-vscode-ext/README.md)

### Stock Multica Desktop (macOS / Windows x64)

Check company policy, sign in to Multica and configure a Tomcat model. On the machine running Multica, run `tomcat multica` or submit `/multica` alone in local VS Code Tomcat chat. There is no second confirmation. Installation and upgrades do not opt you in. Existing built-in Kiro bindings across workspaces under this login may be affected.

- **macOS**: run the command once, including when migrating. It creates `~/.local/bin/kiro-cli`, visible to terminals and other apps. This is a Tomcat compatibility entry, not a full Kiro installation. If another Kiro is detected or a conflict cannot be ruled out, setup stops. Once both entries are ready, the old login item is retired. Stock Desktop 0.16.0 checks for new CLIs about every two minutes; alternatively restart just the idle daemon. Check the original queued task before resending anything.
- **Windows**: the user setting survives a reboot. Before first use or after signing in again, open Tomcat in VS Code or run `tomcat serve start` in a separate PowerShell window. Open Multica from Start, not an old terminal. If it still uses old settings, save your work, sign out of Windows and sign back in.
- **Switch on Windows**: if Multica was running, pause dispatch and finish local tasks. In the system tray choose **Stop Local Daemon** → **Quit Multica**. Reopen from Start and choose **Start Local Daemon** if needed. Closing the window, restarting only the daemon or using Tomcat's `/restart` does not refresh the Windows client's environment.
- **Check**: `tomcat multica status` inspects local settings and entry points; macOS also checks running processes' search paths. It does not verify dispatch. Check that this machine's built-in Kiro is online under Runtimes and lists Tomcat models, then verify with a non-sensitive task.
- **Undo**: pause dispatch, finish tasks and review bindings. Run `tomcat multica disable` and reopen if prompted. Closing or uninstalling the extension does not undo this. See the [integration notes](architecture/tomcat-acp-host-integrations/multica-kiro-compat.md).

### VS Code startup and browser-tool troubleshooting

```text
Empty window → Open project folder → Configure a model → Chat
Missing browser tools → Settings / Connectors → Read the error → Fix → Reload
```

- Empty windows intentionally cannot create a project session. Use **Open project folder**, not Retry. Settings remains available. If you still see `unknown_session`, check whether `tomcat.path` points to an older CLI.
- Normal startup creates missing `~/.tomcat/mcp.json` with the pinned Playwright default, even without `tomcat init`. Existing files, including empty, invalid or customized files, are never overwritten. Deleting the whole file restores the default on next startup; disable the source in Settings (or `connector.enabled=false`) to keep it off.
- Built-in Playwright needs **Node.js 20+** and a usable browser. First setup or repair needs `npm` on the service's PATH and may need network access. **Preparing…** has a separate 120-second allowance. If interrupted, click **Reload**. The default runs locally after setup; no need to clear the `npx` cache or edit the old default command. Program-not-found and permission-denied errors include a next step. Early exit points to Tomcat Output / `~/.tomcat/agents/<id>/serve/serve.log`. Browser installation is not automatic.
- After editing MCP configuration, **Reload** rereads disk and reconnects that source. Other sources modified or added in the same edit also connect automatically; invalid JSON or a removed/disabled target produces an explicit error. An accepted reconnect request is not proof of readiness. JSON errors show category/line/column without quoting sensitive values.
- To give only one source more time, add `"startupTimeoutMs": 60000` (startup and discovery) or `"callTimeoutMs": 300000` (queue and renewable tool idle timeout) to its `mcp.json` entry and **Reload**. Previously ignored values now apply. Use positive integer milliseconds. Omitted fields inherit `startup_timeout_ms` (30000) and `call_timeout_ms` (120000) under `[connector.mcp]` in `tomcat.config.toml`. Restart to change these defaults. After changing PATH, explicitly restart the shared service from the command palette; **this stops all tasks**. Reload does not refresh the service's environment.
- If chat requests fail to connect after a proxy or VPN change while Tomcat is running, click **Retry** to reconnect using the current proxy. Server responses such as 401, 429 and 503 are separate issues.

### B. I mainly use the terminal

Continue with the CLI installation and initialization sections below.

---

## 0. Use the Release Binary Directly

This path is for users who just want to get the CLI running quickly. The recommended option is the one-line install script: it automatically detects your platform, downloads the matching release archive, verifies `SHA256SUMS`, extracts the archive, and installs it into `~/.local/bin`. If that directory is not yet in your `PATH`, the script appends `export PATH="$HOME/.local/bin:$PATH"` to the right shell startup files (for zsh: both `~/.zprofile` and `~/.zshrc`).

```bash
# 1. One-line install of the latest release
curl -sSf https://raw.githubusercontent.com/teisun/tomcat-agent/main/tomcat/scripts/install.sh | bash

# 2. Initialize
~/.local/bin/tomcat init
# If your current shell already includes ~/.local/bin, you can also run:
tomcat init

# 3. Verify
~/.local/bin/tomcat --help
# Or:
tomcat --help
```

To install a specific version, pass `-v` after the script:

```bash
curl -sSf https://raw.githubusercontent.com/teisun/tomcat-agent/main/tomcat/scripts/install.sh | bash -s -- -v 0.1.8
```

If you prefer to download the Release archive manually, first choose the matching `target` for your platform:

- Apple Silicon (M1/M2/M3): `aarch64-apple-darwin`
- Intel Mac: `x86_64-apple-darwin`
- Linux x86_64: `x86_64-unknown-linux-gnu`

Release assets are named `tomcat-<tag>-<target>.tar.gz`. The CLI now uses its own tag namespace, so recent artifacts look like `tomcat-cli-v0.1.8-aarch64-apple-darwin.tar.gz`. After downloading manually, install it like this:

```bash
# 1. Extract the release archive
tar -xzf tomcat-<tag>-<target>.tar.gz

# 2. On macOS, if the file came from a browser download, clear quarantine first
xattr -dr com.apple.quarantine ./tomcat

# 3. Install the current program and configure user PATH (no model wizard)
./tomcat self-install --add-to-path

# 4. Initialize
"$HOME/.local/bin/tomcat" init
```

`tomcat init` saves your model choice, creates the working directory structure, deploys embedded assets, and configures API keys. After initialization, continue with [Section 2](#2-initialization-and-environment-checks) and [Section 6](#6-chat-modes).

### Windows x64

There is no install script for Windows; download `tomcat-<tag>-x86_64-pc-windows-msvc.tar.gz` from the Release page. Install [Git for Windows](https://git-scm.com/download/win) first (`winget install --id Git.Git -e`): the `bash` tool runs commands through its Git Bash and never uses WSL's `bash.exe`.

```powershell
# 1. Extract (tar ships with Windows 10 and later)
tar -xzf tomcat-<tag>-x86_64-pc-windows-msvc.tar.gz

# 2. Copy to %USERPROFILE%\.local\bin and configure user PATH, without the model wizard
.\tomcat.exe self-install --add-to-path

# 3. Open a new terminal so it picks up the new PATH, then verify
tomcat --version
```

Run `tomcat chat` in Windows Terminal, PowerShell, or cmd. The mintty window that ships with Git Bash is not covered by acceptance testing.

---

## 1. Build from Source

This path is for users who need to run from source, debug, or contribute to development.

### Prerequisites

| Dependency | Version Requirement | Purpose |
|------------|---------------------|---------|
| Rust | stable 1.70+ | Build |

### Build

First get the repository source, then enter the `tomcat/` directory inside the repo and build there:

```bash
# After cloning the repository, enter the tomcat/ directory inside it
cd tomcat
cargo build --release
```

```bash
./target/release/tomcat --help
# Then initialize once; init creates ~/.local/bin/tomcat and writes a stable PATH entry:
./target/release/tomcat init
# Open a new shell (or source your profile), then:
tomcat --help
```

Check the version:

```bash
tomcat --version
# tomcat 0.1.8
```

### Windows Development Environment

| Dependency | Notes |
|------------|-------|
| Visual Studio Build Tools | "Desktop development with C++" workload (MSVC linker and Windows SDK) |
| Rust | `rustup` with the default `x86_64-pc-windows-msvc` toolchain and `clippy` |
| Node.js | 22, for the VS Code extension |
| Git for Windows | Provides Git Bash for the `bash` tool and for the test scripts |
| cargo-nextest | Runs the integration test groups |
| ripgrep (`rg`) | The `search_files` tests cover the ripgrep backend (`winget install BurntSushi.ripgrep.MSVC`); without it the tool uses a fallback that has no context lines |

The repository root `.gitattributes` (`* text=auto eol=lf`) checks every text file out with LF line endings, so fixtures and snapshots match byte-for-byte on Windows regardless of `core.autocrlf`. If you cloned before that file existed, re-clone so existing files are checked out with LF.

Run the test gate from Git Bash rather than WSL; a bare `bash` in PowerShell may resolve to WSL:

```bash
cd tomcat
./scripts/run-integration-tests.sh gate-fast
```

For the extension, `npm run gate:fast` and `npm run test:integration` run on Windows. The VS Code end-to-end suites that use a fake CLI script (`gate:full`, `test:e2e:*`) only run on macOS and Linux; the Windows package is verified with the real `tomcat.exe` by the release pipeline.

#### Build and update the installed copy

First configure PATH with `tomcat init` or `self-install --add-to-path`. For subsequent Windows development updates, run this in an **independent PowerShell/CMD terminal**, from the repository root:

```powershell
.\scripts\dev-install.cmd
```

The script enters `tomcat/` and delegates to `cargo run --release --bin tomcat -- self-install`. Cargo builds and runs its actual output, honoring `CARGO_TARGET_DIR`; a failed build never installs an older PATH executable. Ordinary `cargo build` and test builds do not install. The project rule `.cursor/rules/windows-dev-update.mdc` records this entry for agents that load project rules.

Without flags, `self-install` only installs the current executable into `~/.local/bin`; it does not run the setup wizard, change PATH/configuration/credentials, or restart services. It works before initialization and with a broken config. `self-install --add-to-path` additionally ensures the user PATH, without requiring model setup. File installation failure exits nonzero without attempting PATH; PATH failure also exits nonzero with manual steps, while keeping the installed program. Windows refuses to change the real user PATH from an isolated HOME.

Both platforms write and flush a complete same-directory temporary copy before publishing it. Unix replaces existing symlinks with standalone copies and atomically renames regular replacements. Windows parks a running old copy as `*.old`, publishes the prepared copy, attempts rollback on failure, and later tries to clean parked copies. A hard kill can leave an unpublished `.tmp`, or briefly leave the Windows entry absent between renames; another installation repairs the entry. This is not a transactional upgrade or a zero-orphan guarantee. Running processes keep the old program. Tomcat Agent tools remain blocked by the nested-invocation guard; use an independent terminal, never remove the marker.

**Updating files does not switch the running backend.** When you choose to switch, use `/restart` in the main VS Code composer, or **Tomcat: Restart Shared Service (Stops All Tasks)** in the Command Palette when input is disabled. A standalone terminal can also run `tomcat serve restart`. This stops every shared-service task, including those from other windows/hosts. Closing or reloading a window still only disconnects that window. VS Code now defaults to the user-level entry; an explicit non-default `tomcat.path` still wins, and bundled files are installation material only.

On macOS, run `./scripts/dev-install.sh` from the repository root in an independent terminal to build and update the same user-level command copy. Cleaning `target/` does not break it; rebuilds alone do not refresh it. **The next platform-extension activation can replace this development copy with its bundled build.** To keep a development build, leave it in the build directory and select it through `tomcat.path` / `MULTICA_TOMCAT_PATH`, or run its full path in the terminal; these overrides do not disable maintenance of the standard entry.

### Working Directory

By default, tomcat stores all data under `~/.tomcat/`. You can change `work_dir` in the `[storage]` section of `tomcat.config.toml`.

Subdirectories are created automatically by `tomcat init` or on first startup:

```
~/.tomcat/
├── tomcat.config.toml                 # main config file (generated by tomcat init)
├── models.toml                        # model catalog (generated by tomcat init; add/remove models here only)
├── agents/
│   └── main/
│       ├── agent/                 # identity and credentials
│       ├── sessions/              # session JSONL transcripts
│       ├── logs/                  # log files
│       └── audit/                 # audit logs
├── workspace-main/                # agent_definition_dir: default design-time directory
├── assets/
│   ├── .env                       # sensitive config such as API keys (0600 permissions)
│   ├── .versions.json             # embedded asset SHA-256 version record
│   ├── .lock                      # lock for concurrent writes
│   └── js/                        # runtime injected scripts and shim assets
├── plugins/                       # plugin directory (see Section 9)
└── memory/                        # vector retrieval index
```

See [directory-structure.md](architecture/directory-structure.md) for details.

Quick glossary: `agent_workspace_dir` is the working directory bound to the current session (usually the shell's current directory when you start `tomcat code`). It is the source of meanings such as "current directory", "this project", and relative paths, but it does not automatically grant file access. `agent_definition_dir` is the design-time directory `workspace-<agentId>/` and is also the default writable root. `agent_trail_dir` is the runtime directory `agents/<agentId>/`.

---

## 2. Initialization and Environment Checks

### tomcat init - Three-Step Wizard

```bash
tomcat init
```

On the first run, `tomcat init` saves only the selected `llm.default_model` in `tomcat.config.toml`. Omitted settings follow the defaults of the installed version. Run `tomcat config get` to see effective values, including temporary `TOMCAT__*` overrides. The wizard does not save those overrides.

Running the wizard again preserves your other settings, including an explicit `serve.max_sessions = 16`. Remove that setting and restart the shared service to follow the current default of 64. The wizard also removes obsolete connection fields and the old `llm.max_concurrent_requests = 4` default, so the current limit of 16 applies.

Connection details for models (`api`, `provider`, `base_url`, `api_key_env`) have all moved into `~/.tomcat/models.toml`.

The three steps are:

1. **[1/3] Environment initialization**: ensure that `~/.tomcat/models.toml` contains the managed preset entries released from the embedded `builtin_models.toml` preset source (15 presets, listed under [models.toml](#modelstoml---addremove-models-and-mimo-token-plan) below), then load the model catalog and enter interactive model selection; then save your choice in `~/.tomcat/tomcat.config.toml`, create the directory structure, extract embedded assets (modules and so on), create a stable `~/.local/bin/tomcat` command entry when the current binary comes from a local build, prune old tomcat-injected `target/*` PATH exports, and append the stable line `export PATH="$HOME/.local/bin:$PATH"` to the right startup files (`~/.zprofile` + `~/.zshrc` for zsh, `~/.bashrc` for bash while keeping `~/.bash_profile` sourcing both `.profile` and `.bashrc`, or `~/.profile` for other shells)
2. **[2/3] Asset checks**: the same checks as `tomcat doctor` (config validity, embedded assets, asset versions, and so on), **excluding** `.env` permissions and `OPENAI_API_KEY` environment variable reminders
3. **[3/3] API key setup**: first prompt for the credential variable that matches the default model you selected in the wizard (for example `OPENAI_API_KEY`, `OPENAI_GATEWAY_API_KEY`, `DEEPSEEK_API_KEY`, `MIMO_API_KEY`, `ANTHROPIC_API_KEY`), then optionally let you add keys for other providers. You can press Enter to skip; **skipping does not write an empty key**. Later you can run `tomcat init` again, edit `~/.tomcat/assets/.env` yourself, or use `tomcat model key set`

Expected output (excerpt):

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

If tomcat cannot update your shell config automatically, it prints `⚠ 无法自动配置 PATH` plus the exact one-line command `export PATH="$HOME/.local/bin:$PATH"` that you can run manually.

**Idempotency**: if `~/.tomcat/tomcat.config.toml` **already exists**, tomcat updates it using the existing file as the baseline. `models.toml` never rewrites your existing entries or comments; it only fills in missing managed preset models. On the second run and later, you will see messages such as "configuration file updated" and "managed preset models are complete".

**Legacy config migration**: if old fields such as `[llm].provider`, `[llm].api_base`, or `[llm].api_key_env` still exist in an older config, `tomcat init` lets you go through the wizard and removes those legacy connection fields when it writes back, moving the connection facts into `models.toml`.

**Relationship to `tomcat doctor`**: step 2 of `init` shares the same checking logic as `doctor`. If you are unsure about config or embedded assets, run `tomcat doctor` again to see the full diagnostics including API key and `.env` checks.

### models.toml - Add/Remove Models and MiMo Token Plan

`tomcat init` generates `~/.tomcat/models.toml` (the **model catalog**). This is the only entry point for adding or removing models:

- **Auto-loaded on startup**: startup paths such as `tomcat code` and `tomcat claw` merge the built-in model table with `models.toml`. **The same id overrides the built-in entry, and a new id adds a new model**. No code changes or recompilation are required.
- **Single runtime source, user-visible seed file**: the embedded `builtin_models.toml` is the single runtime source of truth for common presets: OpenAI Responses (`gpt-5.6` / `openai/gpt-6-astra` / `openai/gpt-6.1-sol`), DeepSeek (`deepseek-v4-pro` / `deepseek-v4-flash`), MiMo (`mimo/mimo-v2.6-pro`), GLM (`glm-5.2`), Kimi (`kimi-k2.7-code` / `kimi-k3`), Gemini (`google/gemini-4-carbon` / `google/gemini-4-neon`, both using `GEMINI_API_KEY`), and Anthropic Messages (`claude-fable-5` / `claude-opus-5` / `claude-sonnet-5` / `anthropic/claude-opus-5-5`). `tomcat init` releases that same embedded preset list into `models.toml`, so you can inspect, edit, or delete the seeded entries without creating a second hand-maintained source of truth.
- **Idempotent generation**: if `models.toml` does not exist, tomcat creates it with the managed preset list. If it exists but is missing managed preset entries, tomcat **only appends the missing entries**. If it is already complete, tomcat leaves it untouched. It **never overwrites your existing entries or comments**. Running `tomcat init` repeatedly is safe.
- **Retired presets keep working from your copy**: `gpt-5.2/5.4/5.5`, `utility-flash`, `mimo-v2.5-pro`, `claude-opus-4-8/4-7/4-6` and `claude-sonnet-4-6` are no longer built in. Upgrading never edits an existing `models.toml`, so a copy written by an earlier `init` stays usable and appears in Settings like any model you added. Without such a copy (for example a VS Code-only install), a default or session that still names a retired preset asks you to choose another model. A leftover partial override whose built-in is gone is skipped with one diagnostic per entry instead of breaking the catalog.
- **Add one more model**: copy an existing `[[models]]` block and explicitly fill in `api`, `provider`, and `base_url`. `api_key_env` is optional; when omitted it defaults to `<PROVIDER>_API_KEY`.

Field meanings:

- `id`: the local model id used by `/model list`, default-model selection, and session persistence
- `model_name`: the real model name sent upstream; when omitted it defaults to `id`
- `api`: which wire protocol to use; currently `openai`, `openai-responses`, `anthropic-messages`, and `google-gemini` are supported. The Gemini adapter normalizes the API version segment to `/v1beta`.
- `provider`: the logical vendor name, used only for credential inference, display, and auditing
- `api_key_env`: explicitly names the environment variable; when omitted it is inferred as `<PROVIDER>_API_KEY`
- `base_url`: either a bare host or a host with an explicit provider path. tomcat appends the leaf automatically, so `https://api.openai.com` becomes `/v1/...`, while GLM-style paths such as `https://open.bigmodel.cn/api/paas/v4` keep `/api/paas/v4/...`
- `kimi-k2.7-code` / Moonshot endpoint note: the built-in preset currently defaults to Moonshot China `https://api.moonshot.cn`, because that is the endpoint verified by the live smoke setup in this repo. Moonshot's global platform uses `https://api.moonshot.ai` instead. If your API key was created on the global platform, override `base_url` in `models.toml` to `https://api.moonshot.ai`.

### Model Speed and Effort (VS Code)

```text
Model menu → Edit a row
              Speed   Standard / Fast
              ──────────────────────────────────
              Context 400K / 1M
              Effort  Low … Xhigh / Max
```

Speed controls service acceleration; Effort controls how much the model reasons. They are independent: Fast + Max is valid when both are supported. Editing a row's Speed does not switch the selected model or change Context/Effort. Choices are remembered per model and take effect on the next run.

- Standard is the default. For OpenAI-protocol models declaring speed control, Tomcat explicitly sends `service_tier = "default"` so an upstream project's paid default cannot enable Fast implicitly. Anthropic models send no speed field in Standard.
- Fast sends `service_tier = "priority"` on the OpenAI protocols. On Anthropic Messages it sends `speed: "fast"` together with the `fast-mode-2026-02-01` beta header. Acceleration may cost more and the upstream may reject or downgrade a request. A selected option is not proof of the tier actually served.
- Anthropic Fast is a research preview that Anthropic must enable for your account. It works only on the Claude API itself, for Opus 5.5, Opus 5 and Opus 4.8, costs about twice the standard price, has separate rate limits (429 when exceeded), and switching speed invalidates the prompt cache. A missing grant, an exceeded limit or an unsupported model returns the upstream error as-is; Tomcat does not silently fall back to Standard.
- The Speed section appears only for a model declaring `supported_speeds = ["fast"]`; Standard is implicit. An empty or missing list hides the section and omits the request field. Built-in Fast declarations: `gpt-5.6`, `openai/gpt-6-astra`, `openai/gpt-6.1-sol` and `anthropic/claude-opus-5-5`.
- Ultrafast has been removed. An old `"ultrafast"` in `models.toml` or in saved model preferences is read as Standard and the file is not rewritten, so `["fast", "ultrafast"]` now declares Fast only.
- A model you add in Settings starts with **Supports Fast** checked when its name begins with `gpt-` or `claude-`, or when the built-in it is based on declares Fast; existing entries are never changed. If a relay rejects `service_tier` or the Anthropic fast beta, clear **Supports Fast** under the model's **Edit → Advanced** (or delete `supported_speeds` from its `models.toml` entry).
- Add `max` only to a model's declared `supported_reasoning_levels` when its upstream supports it. This does not automatically change an existing Xhigh preference to Max.

To declare both for a model in `models.toml`, add these fields to its existing `[[models]]` entry:

```toml
supported_speeds = ["fast"]
supported_reasoning_levels = ["low", "medium", "high", "xhigh", "max"]
```

In **Tomcat Settings → Models → Edit → Advanced**, **Supported effort levels** accepts English or Chinese commas; typing preserves the raw text and Save trims, removes empty items and duplicates. **Supports Fast** is a checkbox that saves `["fast"]` or nothing. A gateway declaration is an assertion of support, not an automatic gateway capability probe.

### tomcat model - Manage models and keys without hand-editing files

If you do not want to edit `models.toml` or `.env` manually, use the dedicated model-management subcommands:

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
# or: tomcat model key set anthropic sk-ant-xxxxx
tomcat model key list
tomcat model default claude-opus-gateway
tomcat model remove claude-opus-gateway
```

What these commands do:

- `tomcat model add/remove` updates `~/.tomcat/models.toml` through the same validation path used at runtime.
- `tomcat model key set` accepts either `tomcat model key set <provider>` (interactive password prompt) or `tomcat model key set <provider> <value>` (script-friendly form); it writes `~/.tomcat/assets/.env` with `0600` permissions, keeps other keys intact, and never prints the plaintext key back in responses.
- `tomcat model list` shows whether each model comes from the built-in table or the user catalog, plus whether its API key is already present.
- `tomcat model default` switches `[llm].default_model` in `tomcat.config.toml`.

**Tomcat Settings → Models** in VS Code writes the same files and organizes models by provider:

```text
Tomcat Settings → Models
  Utility model [deepseek-v4-flash · DeepSeek       v]   ← llm.title_model
  Providers                          [+ Connect provider]
  ┌ Fcodex · api.fcodex.com · Key saved           [⋯] ┐   ⋯ = Replace key / Delete
  │  fcodex/gpt-6.1-sol      OpenAI Responses  Default │
  │  fcodex/claude-opus-5-5  Anthropic         [Edit]  │
  │  + Add model                                       │
  └────────────────────────────────────────────────────┘
  Also available: DeepSeek · OpenAI · Anthropic · … · Other address…
```

- **One card per key slot** (`api_key_env`). A provider gets a card once it has a key or a model you added; each row shows its own protocol. **Replace key** writes a new value into the same slot. **Delete** removes the models you added under that slot, clears a default, utility role or session choice that pointed at them, and deletes the key Tomcat saved; a key supplied by a system environment variable is not deleted and Settings tells you so. Built-in presets remain under "Also available".
- **+ Connect provider** offers 8 presets (DeepSeek, OpenAI, Anthropic, Google, Kimi, Zhipu, Moonshot, MiMo; address and protocol fixed) or **Other address…**, plus the API key. The model list merges the provider's built-in recommendations, the names returned by its `/models` endpoint (fetched with the key you typed, which is used only for that request), and names you type yourself; entries with the same model name are merged. **+ Add model** on a card reuses the same dialog with the card's key. Cancel writes nothing.
- **One key for several protocols** (a relay whose single key works on both its OpenAI-compatible and Anthropic endpoints): connect once with **Other address…** and pick a protocol on each checked model. The default is the protocol of the built-in model with the same name, else Anthropic for `claude-*`, else Google Gemini for `gemini-*`, else OpenAI Completions. All rows share one card and one key slot named `{SLUG}_API_KEY`, for example `FCODEX_API_KEY`.
- **Two keys on one address** (for example separate OpenAI and Anthropic groups at the same relay): connect the address again. Settings asks whether to add to the existing card with its saved key, or create another card with a new key, which gets a numbered slot such as `FCODEX_2_API_KEY`. Existing slots are never renamed or migrated.
- **The first configured model becomes the default.** When no default exists, the first model of a successful connection, or the first row of a card whose key you just filled, is written as `llm.default_model`; an existing default is never replaced, even if two windows save at once. If the current default cannot be used, the dialog pre-checks **Set as default**. A session where you explicitly picked a model keeps it.
- **Utility model** is `llm.title_model`. It writes session titles, turn titles and command descriptions, defaults to `deepseek-v4-flash`, and can point to any configured model. If it has no key, no longer exists, or is unset, session titles fall back to the conversation model while turn titles and command descriptions are skipped; Settings says so and never picks a replacement for you. Context compaction follows the conversation model unless you set `context.compaction_model`.
- **Edit** opens a single model: Base URL (required), model name, and **Advanced** (protocol, key slot, thinking format, effort levels, Context, max output tokens, **Supports Fast**, capabilities). For a model Tomcat has no built-in data for, capabilities show "Declared by default, not probed".
- Keys are stored in `~/.tomcat/assets/.env` (`0600`). The backend never returns complete or partial key characters to the Webview; Settings only shows whether a key is saved or comes from a system environment variable.

**Minimal MiMo Token Plan config** (written by `init` by default):

```toml
[[models]]
id = "mimo/mimo-v2.6-pro"
model_name = "mimo-v2.6-pro"
api = "openai"                                  # uses OpenAI-compatible /v1/chat/completions
provider = "mimo"                               # determines MIMO_API_KEY
base_url = "https://token-plan-cn.xiaomimimo.com"  # host only; the program appends the suffix
thinking_format = "doubao"
context_window = 1000000
capabilities = { vision = true, files = false, tools = true, reasoning = true }
```

- **Key**: set `MIMO_API_KEY=tp-xxxxx` either in `~/.tomcat/assets/.env` or in the current shell. `tp-xxxxx` (Token Plan) cannot be mixed with usage-based `sk-xxxxx`.
- **base_url**: enter the **host only**. The program appends `/v1/chat/completions` for you, so **do not** write the full endpoint. Use the host shown on your subscription page (CN / SGP / AMS map to China / Singapore / Europe).
- **Usage**: switch to it with `/model mimo/mimo-v2.6-pro` inside `tomcat code` or `tomcat claw`, or set `[llm].default_model` to it.
- **Capability boundary**: `mimo-v2.6-pro` understands images but has no documented PDF input, so `vision=true, files=false`; server-side thinking is enabled by default, and this integration uses the Doubao-style `thinking` wire format. It replaces `mimo-v2.5-pro`, which MiMo retires on 2026-10-21.

### OpenAI and Gateway Side by Side

If you want to keep the official `gpt-5.6` and also add a gateway-backed `gpt-5.6`, do not reuse the same `id`. The recommended approach is to add another entry in `models.toml`:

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

- Switch to the gateway: set `[llm].default_model` to `gpt-5.6_gateway`
- Switch back to the official endpoint: change it back to `gpt-5.6`
- `provider = "openai-gateway"` defaults to the key name `OPENAI_GATEWAY_API_KEY`

### Choosing a model in Magpie

Use a Tomcat build with managed model support and start the CLI or extension once. Run `magpie plugin add ./tomcat-magpie-plugin` from the repository root, then pick a model in **Agents → Tomcat AI Agent**. Installation alone leaves Tomcat untouched; connecting writes `~/.tomcat/models.d/magpie.json` and `llm.default_model`. Disconnect with `magpie tomcat default`. After connecting, switching or disconnecting, start a new conversation in the CLI or VS Code. There is no need to open Settings or restart the service.

Tested on macOS 26.3.1 x86_64 with Magpie 0.1.5183, Tomcat CLI 0.2.11 plus this change, and extension 0.2.30 in VS Code 1.147.0. See the [plugin guide and manual alternative](../../tomcat-magpie-plugin/README.md) for the stock CLI, loopback scope, custom work directories and removal. Tomcat rejects edits and deletes of externally managed definitions.

### Legacy Config Migration

Unknown or removed keys in `tomcat.config.toml` (and its `TOMCAT__*` environment layer) are ignored. Startup logs one warning listing their paths; it does not rewrite the file. Invalid values for known keys still fail validation. When a setting's type or meaning changes, a new key name must be used so the old key remains safely ignorable.

This includes the removed `[llm].provider`, `[llm].api_base`, `[llm].api_key_env`, legacy whitelist keys, and `[tools.bash].timeout_ms`. Startup does not migrate old connection settings: if no usable model is configured, use the existing model setup flow and store connection data in `models.toml`. Whole-structure writers such as `tomcat workspace add` discard unsupported keys when saving. Tool arguments, Serve messages, session indexes and project trust records retain their existing strict checks.

### tomcat doctor - Environment Diagnostics

```bash
tomcat doctor
```

`doctor` checks the environment item by item and gives you executable remediation advice:

| Check Item | Passing Example | Failure Example |
|------------|-----------------|-----------------|
| Config file | `✓ 配置合法 (~/.tomcat/tomcat.config.toml)` | `✗ 未找到配置文件` |
| Embedded assets | `✓ 内嵌资源已就绪` | `✗ 资源释放失败` |
| Asset version | `资源版本: modules=def456...` | — |
| Proxy semantics | `✓ llm.proxy 已配置，将优先于环境代理` / `✓ 检测到环境代理（HTTPS_PROXY）` | `⚠ HTTPS_PROXY 含首尾空格` / `⚠ ALL_PROXY 使用 socks5://...` |
| `.env` permissions | `✓ .env 权限: 0600` | `⚠ .env 权限: 0644（建议 0600）` |
| API key | `✓ OPENAI_API_KEY 已设置` | `⚠ OPENAI_API_KEY 未设置` |

Each failed or warning item includes a fix suggestion such as `→ 运行 tomcat init 或...`. For plugin runtime-related checks, see [Section 9](#9-rquickjs-plugin-runtime).

Proxy diagnostics follow these rules:

- If `llm.proxy` is configured, it takes precedence over `HTTPS_PROXY`, `HTTP_PROXY`, and `ALL_PROXY`.
- If `llm.proxy` is not configured, tomcat's outbound client respects environment proxies. `web_search`, `web_fetch`, and plugin `pi.fetch` follow the same rules.
- `doctor` warns about leading or trailing whitespace in proxy values because this kind of configuration often causes "it looks configured, but behaves inconsistently" problems.
- The current build does not enable reqwest's socks feature, so `ALL_PROXY=socks5://...` is not the recommended configuration for `web_search`; prefer `HTTPS_PROXY=http://...`.

---

## 3. Configuration Management

`tomcat config` reads and writes `tomcat.config.toml`, so you do not need to edit the file by hand.

### Display Language

```text
Settings → General → Language ─┐
                              ├─ ui.language in tomcat.config.toml
Independent CLI config set ────┘
```

`ui.language` accepts `auto` (default), `zh-CN`, and `en`. Set it from an independent terminal with `tomcat config set ui.language en` (or `zh-CN` / `auto`). Auto uses VS Code's display language for the extension and the system locale for the standalone CLI. `TOMCAT__UI__LANGUAGE` is a process-level override, for example `TOMCAT__UI__LANGUAGE=en tomcat --help`.

In shared-service mode, Auto and `TOMCAT__UI__LANGUAGE` are resolved from the connecting VS Code window's environment, not the service launcher's. Missing keys do not inherit the launcher's values. Each window receives its own effective UI language; service-generated prompts and errors use one process-wide language, following the most recently initialized window or language change. Simultaneous windows with different display languages therefore keep their own panel language, but do not get independently translated service messages.

Saving in Settings updates the current window and Serve without restarting the session; other windows and standalone processes pick it up next time they start. Existing conversation content and already-produced backend messages are not translated again. Native VS Code contribution labels still follow VS Code's own language. Command names, flags, configuration keys, model IDs, and external diagnostic details do not change.

Session pins, safe deletion, and optional plan-review consent are explained in [the extension guide](../../tomcat-vscode-ext/README.md#sessions-settings-and-plan-review). Review may take several minutes or longer and uses additional model tokens; skipping opens the already-saved plan without starting review or execution.

Ask explicitly to switch to Plan or Chat. The agent's `mode_switch` tool asks for confirmation by default. `tomcat acp --mode-switch=auto` skips only that confirmation; switching to Chat does not start a plan.

In Plan mode, ask to save to `docs/login.plan.md` or to `docs/plans/` for an automatically named file. `create_plan` never overwrites a file. Relative paths start at the session directory. Plans outside the default folder can be revised in place with write permission. Pass the file path to `start_plan` or `update_plan` in another session. Only the executing plan is protected from direct edits; update its progress with `update_plan`.

When you explicitly ask to implement or resume a saved plan, the agent can call `start_plan` instead of asking you to press Build. In PLAN mode its existing question panel asks for confirmation first; outside PLAN it starts directly. Execution may pause for `ask_question` and continue after your answer. Stop interrupts the turn and parks the plan as pending. Build and `/plan build` remain available; marking a todo in progress does not implicitly start a plan.

### View the Full Config

```bash
tomcat config get
```

The output shows effective settings in TOML format. A typical excerpt looks like this.

```toml
[log]
level = "warn"
file_enabled = true

[llm]
default_model = "gpt-5.6"
title_model = "deepseek-v4-flash"   # the utility model; this is its default

[context]
compaction_model = ""   # empty: compaction follows the conversation model
...
```

`tomcat config get` merges built-in defaults, settings in `tomcat.config.toml`, and environment overrides. Model connection details (`api`, `provider`, `base_url`, `api_key_env`) live in `~/.tomcat/models.toml` and do not appear here.

### serve Gateway

```bash
tomcat serve --stdio
```

`tomcat serve` is the shared Agent Server entry point for IDE / GUI hosts (`start`, `status`, `stop`, `restart`). `--stdio` retains the standalone NDJSON transport:

- Upstream: the host sends one NDJSON command frame per line over stdin (for example `initialize`, `prompt`, `new_session`, `interrupt`)
- Downstream: tomcat writes only NDJSON response/event frames to stdout, without mixing in normal logs
- Multi-session: routing happens via `sessionId`; if no `sessionId` is provided, the current active session is used
- Approval loop: `ask_question` round-trips through `control_request`, `control_response`, and `control_cancel`

To export protocol artifacts for the extension side:

```bash
tomcat serve --print-schema
```

This command prints the schema directory path. That directory contains `serve.schema.json` and `serve.d.ts`.

### Read the Shared-Service Model Catalog

```text
Multica runtime → its Tomcat executable + launch prefix → serve models
                → saved configuration and credentials → ListModelsPayload
                → existing model picker → save original ID → ACP execution
```

```bash
tomcat serve models
```

This read-only command prints one existing `ListModelsPayload` JSON object (`models`, `defaultModelId`, `utilityModelId`, optional `warnings`). It uses the same effective storage directory, agent identity and saved-only configuration/credentials as the shared service, even when that service is stopped. It does not start a service, create a conversation, connect MCP or make a model request. Existing temporary-directory validation may still initialize the normal temp root; it is not a zero-write promise.

Unlike the unchanged human-readable `tomcat model list`, it does not use shell-only model settings or provider keys. An invalid configuration produces a safe diagnostic and nonzero exit. A valid catalog can contain no usable models: Multica's Tomcat adapter then reports discovery failure and asks you to save credentials. A listed model proves local configuration/key presence, not network access, quota or provider health.

Multica invokes the executable bound to that runtime, not whichever `tomcat` happens to be first on your terminal's PATH. Explicit refresh rereads newly saved settings without an adapter cache. Only IDs/providers/key-presence leave the adapter; local endpoints and key-slot metadata do not. The existing creation menu shows failure reasons and allows refresh, a manual model ID or provider default. No toast or new error protocol is added; the details-page error display remains unchanged. A CLI lacking `serve models` reports a clear failure but is not blocked from its existing default/manual ACP execution path.

### Query a Single Config Item

Use dot-path syntax. All nested TOML fields are supported:

```bash
tomcat config get log.level
# warn

tomcat config get llm.default_model
# gpt-5.6

tomcat config get llm.proxy
# (empty or the current proxy address)
```

If the field does not exist:

```text
Configuration key not found: nonexistent.key
  Sibling keys: [...]
```

### Change a Config Item

```bash
tomcat config set log.level debug
# sets log.level = debug

tomcat config set llm.default_model gpt-4o
# sets llm.default_model = gpt-4o

tomcat config set log.file_enabled true
# sets log.file_enabled = true
```

`tomcat config set` can add a setting with a known default even when its section is missing. For example, `tomcat config set serve.max_sessions 32` creates `[serve]` if needed. Restart the shared service to apply the new limit.

Tomcat infers the type from the saved value or the built-in default and validates the result before saving. Unknown keys and invalid values leave the file unchanged. Use `tomcat config edit` for optional settings such as `llm.proxy` that have neither a saved value nor a default.

### Startup Preflight and Search-Tool Installation

After you enter `tomcat code` or `tomcat claw`, tomcat checks in the background for fast implementations used by `search_files` (`rg`/ripgrep and `fd`/`fdfind`). If they are missing, tomcat attempts a background install for the current platform (Homebrew or apt on Unix, `winget` on Windows). This does not block chat. If installation fails, `search_files` automatically falls back to the in-process Tier 2 implementation (`walkdir + globset + Rust regex`). These preflights still run by default, but the `[tools]` / `[git]` terminal prompts are **off** by default to avoid interrupting input.

To disable background installation attempts, set:

```toml
[preflight]
auto_install_search_tools = false
```

You can also change it through the config command:

```bash
tomcat config set preflight.auto_install_search_tools false
```

If you want to turn on terminal prompts without disabling background preflight, set:

```toml
[preflight]
show_search_tools_ui = true
show_git_ui = true
```

The equivalent config commands are:

```bash
tomcat config set preflight.show_search_tools_ui true
tomcat config set preflight.show_git_ui true
```

For CI or one-off runs, you can override it with an environment variable:

```bash
TOMCAT__PREFLIGHT__AUTO_INSTALL_SEARCH_TOOLS=false tomcat code
```

### Open the Config in an Editor

```bash
tomcat config edit
# opens the config file in $EDITOR (default: vi) and re-validates after save
```

### Path Rules (pathrules)

Besides the workspace root, you can use `tomcat pathrules` to add fine-grained path rules (written into `primitive.path_rules` and merged with the built-in deny/readonly rules):

```bash
tomcat pathrules add ~/.ssh --mode deny      # deny read and write
tomcat pathrules add ~/notes --mode readonly # read-only
tomcat pathrules list                        # show builtin / user / session rule groups
```

Paths support the `~` prefix. If the target does not exist, tomcat only warns and still allows the config write.

---

## 4. Session Management

tomcat organizes sessions by **scope**: `tomcat claw` binds to the global scope, and `tomcat code` binds to the current project scope. Each scope can contain multiple sessions, persisted as JSONL transcripts. `tomcat session` operates on the current default mode by default, and you can also pass `--scope claw|code` explicitly.

### Create a New Session

```bash
tomcat session new --scope claw
# creates session: 1773299946709_70b6fc3c6c5723b2  agent:main:main
```

### Find a task in a Git worktree

```bash
tomcat session list --scope code
tomcat session search 177329 --scope code
```

The main checkout and its linked worktrees share a session list. `[worktree]` and the path identify where a session runs. `*` marks the current session in your checkout. `switch` only changes that checkout’s current session. To switch to a session in another worktree, run the command there. You can delete or archive a visible session from either checkout.

In VS Code, open the session from the main checkout to follow a running task. Hover over its title to see the directory. If the host removes the worktree, you can still read the history. Tomcat blocks further execution there.

Separate clones and submodules have their own lists. Outside Git, only the same directory shares sessions. Sessions created before repository tracking remain visible under their original directory key and have no worktree label.

### List Sessions in the Current Scope

```bash
tomcat session list --scope claw
# * 1773299946709_70b6fc3c6c5723b2  agent:main:main
#   1773299947001_aabbccddeeff0011  agent:main:main
```

When there are no sessions, the output is:

```
当前无会话。使用 session new 创建。
```

### Switch Sessions

```bash
tomcat session switch 1773299946709_70b6fc3c6c5723b2 --scope claw
```

If you switch to a non-existent session:

```
会话不存在: nonexistent-session-id
```

### Search Sessions

```bash
tomcat session search 1773299 --scope claw
# filters sessions in the current scope whose key or session_id contains the keyword
```

### Archive a Session

```bash
tomcat session archive 1773299946709_70b6fc3c6c5723b2 --scope claw
# archives session: 1773299946709_70b6fc3c6c5723b2
```

### Delete a Session

```bash
tomcat session delete 1773299946709_70b6fc3c6c5723b2 --scope claw
# deletes session: 1773299946709_70b6fc3c6c5723b2
```

---

## 5. Workspace Management

tomcat uses the `workspace` subcommand to manage **additional** accessible external directory roots. This is different from the design-time directory `agent_definition_dir`, which each agent can write to by default. The authorization list is a **global** configuration stored in the `[workspace]` table of `~/.tomcat/tomcat.config.toml` (field `workspace_roots`), and **all agents share the same list**. The current directory when you start `tomcat code` is not automatically added. If you need access to the current project, explicitly add it with `tomcat workspace add --cwd`, the cwd lazy prompt inside chat, or the `/path <path>` authorization command. The cwd lazy prompt supports `[s]` for this session only, `[w]` to write into `workspace_roots`, and `[c]` to cancel. Invalid input shows the valid choices and is treated as cancel, rather than being silently swallowed. If you cancel and a tool later fails again because the current directory is still unauthorized, the error explains that the next cwd access can choose `[s]` / `[w]` / `[c]` again, or you can run `tomcat workspace add <path>` for permanent authorization. The old `primitive.path_whitelist` has been removed; use `workspace.workspace_roots` or `primitive.path_rules` instead.

### Add a Workspace

```bash
tomcat workspace add /path/to/project
# adds workspace: /path/to/project
```

To add the **current working directory** to the authorization list without typing an absolute path:

```bash
cd /path/to/project
tomcat workspace add --cwd
# adds workspace: /path/to/project
```

The path must be an existing directory. `tomcat workspace add` requires either a path **or** `--cwd`. Duplicate additions are deduplicated.

### List Authorized Workspaces

```bash
tomcat workspace list
# /path/to/project
# /another/project
```

### Remove a Workspace

```bash
tomcat workspace remove /path/to/project
# removes workspace: /path/to/project
```

### PackageManager Installation

Starting from T2-P1-017, the **official installation entry point** for plugins and skills is unified under `PackageManager`. It only performs static validation of local sources, writes to the three storage layers, and maintains the registries. Actual runtime discovery still reuses the existing three-layer scans for `plugins/` and `skills/`.

Supported source shapes:

- a package directory whose top-level `package.json` contains a `tomcat` block
- a bare plugin: a directory with `plugin.json`
- a bare skill: a directory with `SKILL.md`

The three visibility layers are:

- `scope`: the current project, written to `<scope_root>/<workspace.project_resource_dir>/{plugins,skills,packages}` (default `.agents`)
- `agent`: the current agent, written to `~/.tomcat/agents/<id>/{plugins,skills,packages}`
- `global`: the globally shared layer, written to `~/.tomcat/{plugins,skills,packages}`

Shell CLI:

```bash
# Install into the current project (in a non-interactive shell the default is scope; in an interactive TTY, a chooser appears if omitted)
tomcat install ./my-package --visibility scope

# Install into the agent / global layer
tomcat install ./my-plugin --visibility agent
tomcat install ./my-skill --visibility global

# Explicitly specify the scope root
tomcat install ./my-package --visibility scope --scope-root /path/to/project

# Allow overwriting when the same-name resource already exists in the same layer
tomcat install ./my-package --visibility scope --force

# View the installed package registries (by default: current scope + agent + global)
tomcat packages
tomcat packages --visibility agent

# Uninstall resources and registry entries in one layer by package name
tomcat uninstall my-package --visibility scope
```

Manage resources from terminal chat or the VS Code composer:

```text
/reload
/install './source with space/my-plugin' agent
/install ./my-skill current-project
/uninstall my-package agent
```

```text
External CLI / manual file change → /reload → current skills, tools and plugin instances
Chat /install or /uninstall       → the same synchronization runs automatically
```

- `/reload` rescans effective Skill and plugin resources, reports additions/removals/updates, and refreshes the next model request. It does not reload arbitrary configuration or reconnect MCP servers. External changes are **not scanned on every prompt**; run `/reload` explicitly.
- `current-project` is a label for `scope`; `agent` and `global` are also accepted. Terminal `/install` and `/uninstall` can ask for the layer if omitted; VS Code is non-interactive and returns usage instead. Quote paths containing spaces. Slash `/install` does not support `--force`: uninstall first and then install, or use the outer CLI's `tomcat install --force`.
- `/uninstall` takes the **package name** from `tomcat packages`, not a tool name. It only uninstalls ledger-managed packages in the specified layer. For manually placed resources, delete the directory under that layer's `plugins/` or `skills/`, then run `/reload`.
- Package installation itself remains static. Synchronization removes deleted plugins from the shared tool catalog and lets already admitted calls finish. For an update, this session clears its stale VM registration and requests shutdown; other sessions may keep using their existing VM for the current turn and switch at the next turn. Old VMs cannot register new capabilities, and their permissions still come from their birth manifest. Static Lazy plugins remain lazy; Session initialization can run during synchronization. Unrelated plugins are preserved.
- In VS Code, `/` opens suggestions at the start, after whitespace, or on a new line; paths and URLs do not open them. Selecting inserts text, not executes it. Only a leading shared command with **text only** is intercepted on send; mid-message commands and drafts with references/attachments remain ordinary prompts. Waiting commands disable send, compact and Build; replies appear as notice/error bubbles. Older servers without the command table do not show this menu.

---

## 6. Chat Modes

tomcat provides two official chat entry points:

- `tomcat code`: project-isolated chat mode, recommended as the default
- `tomcat claw`: global chat mode, not bound to a project scope

The historical command `tomcat chat` still exists as a **hidden compatibility alias** and behaves the same as `tomcat code`, but public docs and acceptance criteria are standardized on `code` / `claw`.

### Prerequisites

Make sure you have already run `tomcat init` and configured an API key. `tomcat init` writes keys into `~/.tomcat/assets/.env`, which is loaded automatically on startup.

You can also set the environment variable manually:

```bash
export OPENAI_API_KEY=sk-...
```

### Start a Chat

```bash
# Project-isolated (recommended)
tomcat code

# Global mode
tomcat claw
```

Sample banner output:

```
tomcat 对话模式 (模型: gpt-5.6)
输入消息开始对话，Ctrl+D 退出，Ctrl+C 中断生成。
输入 /help 查看命令列表。

> 
```

### Startup Screen (Splash Mascot)

When you start `tomcat code` or `tomcat claw` in an **interactive terminal**, tomcat first renders the pixel-art mascot "Tommy" above the banner (a four-frame idle animation that plays once and then stops on the final frame), and only then prints the regular text banner above. In **non-TTY** scenarios such as pipes, redirection, or CI, rendering is skipped automatically.

```toml
# ~/.tomcat/tomcat.config.toml
[splash]
enabled = true       # set false to disable the mascot
animations = true    # set false to show only the first static frame
max_width = 56       # maximum reference width for centering
```

The environment variable `TOMCAT_SPLASH=0` disables it temporarily. `NO_COLOR` removes color escapes. Screen-reader users should consider `animations = false` or `enabled = false`.

AI replies stream out incrementally:

```
u> Hi, introduce yourself

agent.main> Hi! I'm an AI assistant accessed through an API, and I can talk with you in Chinese or English...
```

On exit:

```
再见！
```

### Local Commands

Inside interactive chat, tomcat intercepts local commands starting with `/` before the message is sent to the LLM (use `/help` for the complete list):

| Command | Description |
|---------|-------------|
| `/reload` | Rescan Skills and plugin tools in the running session |
| `/install <source> <current-project\|agent\|global>` | Install and synchronize resources |
| `/uninstall <package-name> <current-project\|agent\|global>` | Uninstall a ledger-managed package and synchronize |
| `/help` | Show the currently supported local commands |
| `/path <absolute path>` | Open the authorization menu for one path (this session / write to workspace / read-only / deny / cancel) |
| `/model` (`current` / `list` / `use <id>`) | View or switch the current session model (catalog = built-in table + `models.toml`) |
| `/thinking` (`minimal` / `summary` / `full` / `toggle`) | Switch the Thinking display level (default is `toggle`) |
| `/ckpt list [--limit N]` | List recent checkpoints |
| `/ckpt show <id>` / `/ckpt diff <id>` | View checkpoint metadata or workspace diffs |
| `/restore <id> [--path <rel>]... [--dry-run]` | Restore from a checkpoint |
| `/plan` | Enter PLAN mode (default plan folder: `~/.tomcat/plans/`) |
| `/plan exit` | Return to Chat mode |
| `/plan build <plan_id or path>` | Start or resume a plan in Chat mode |
| `/plan list` | List plan files under `~/.tomcat/plans/` |

Dragging or pasting a path and pressing Enter does not open the authorization menu. It is sent to the LLM as a normal chat message. If you need to authorize a path explicitly, use `/path <absolute path>`.

After a successful terminal `/restore`, the durable transcript is reloaded into memory, just like VS Code checkpoint restore. If the restored tail contains an unanswered question, terminal chat resumes it automatically; dry-run and failed restore leave memory unchanged.

#### Project Commands and Rules

```text
.cursor/commands/*.md or .agents/commands/*.md -> explicit user-turn instructions
.cursor/rules/*.{md,mdc} or .agents/rules/*.{md,mdc} -> User Custom Instructions
```

Commands are named by their relative path without `.md` (`git/commit.md` becomes `/git/commit`). Optional frontmatter `description` supplies a menu description; absent descriptions are omitted. Both roots, and a configured `workspace.project_resource_dir`, are scanned recursively (maximum 8 levels); hidden subdirectories and symlinks are skipped. The scope is the session's persisted project root, with cwd fallback for legacy sessions. CLI sessions keep their startup-root semantics; Serve with an explicit cwd may use the Git root. No parent/subproject/home rules are added.

- `/command list` lists names, sources and IDs; `/command use command:.cursor/commands/review.md [intent]` invokes an exact entry.
- `/review [intent]` in the CLI invokes a unique command. Duplicate names require an exact ID; unknown names remain ordinary chat and built-in commands win collisions.
- `/skill use <name> <intent>` retains its existing syntax and user-only skill support, but stores the same structured snapshot as a VS Code skill chip.
- In VS Code, select a menu item to create a yellow chip; unselected `/name` text remains ordinary text. Prompt and follow_up support instruction segments; steer rejects them. Failed loading preserves the draft. Retry uses the already-sent body snapshot; restoring a message to composer and sending again reads the current file.
- Rules in **both `.md` and `.mdc` require boolean `alwaysApply: true`** in YAML frontmatter. No frontmatter, false, missing, or quoted `"true"` does not apply. `globs`, intelligent selection and rule-specific manual activation are not implemented. Rules refresh at each user-turn boundary and are not injected into internal reviewers/explorers.
- Runtime instruction reads respect hard Deny, do not grant tool access and do not request per-file confirmation. LLM read/load_skill tools retain the full permission gate. Individual files are capped at 64 KiB; discovery is capped at 4096 entries / 256 candidates / 4 KiB headers with truncation diagnostics. Rule chapters are capped at 32,000 Unicode characters or 10% of the model character budget, whichever is smaller; whole rules only. Explicit invocations have no aggregate body limit beyond existing model-context handling.
- `/reload` (also install/uninstall receipts) reports Commands/Rules counts and skip reasons. Old servers without `get_instruction_catalog` retain Terminal commands only; new clients migrate old drafts. Downgrading the runtime cannot read newly stored command/skill reference kinds; keep the matching runtime for replay.

Example rule:

```md
---
alwaysApply: true
description: Team conventions
---
Follow the team's code style and testing conventions.
```

#### Recommended Startup Directory for Checkpoints

The checkpoint system in `tomcat code` treats the **current directory at startup** as the workspace root. That means if you start it inside a shared directory that contains many projects, every checkpoint turn scans the entire large tree.

Measured on 2026-06-09 in `~/.tomcat/temp` on the local machine:

- shared directory `~/.tomcat/temp`: about `33031` files, one `os.walk` takes about `0.313s`
- single-project directory `~/.tomcat/temp/iron-vanguard`: about `3026` files, one `os.walk` takes about `0.053s`

So the safer pattern is: **enter the specific project directory first, then start `tomcat code`**.

```bash
cd ~/.tomcat/temp/iron-vanguard
tomcat code
```

If you start directly from a shared directory such as `~/.tomcat/temp`, checkpoints still watch the whole shared tree even though timeout backoff and noisy-directory exclusions have already been added, so the chance of noticeable stalls is still much higher.

### Keyboard Shortcuts

| Key | Action |
|-----|--------|
| `Ctrl+D` | End input and exit chat mode normally |
| `Ctrl+C` | Interrupt the current generation and keep chatting |
| `↑` / `↓` | Browse input history |

### Resume the Previous Session (`--resume`)

```bash
tomcat code --resume
# If you use global mode, the equivalent command is:
tomcat claw --resume
```

This loads prior messages from the JSONL transcript in the current scope (`code` or `claw`), so the LLM resumes with the previous conversation context.

### Tool Calls

During chat, the LLM interacts with the host through built-in tools (the Agent loop runs multi-turn automatically; the max turn count is controlled by config). Common tools are:

| Tool | Description |
|------|-------------|
| `read` | Read files (optional hashline mode, useful with `hashline_edit`) |
| `write` | Create or overwrite files |
| `edit` | Perform precise replacements in existing files (supports multi-entry `edits`) |
| `bash` | Run shell commands (supports `run_in_background` plus `task_output` / `task_stop` / `task_list`) |
| `dispatch_agent` | Use Explorer for read-only investigations; use a background Worker for explicitly delegated coding work in a Git worktree. |
| `subagent_list` / `subagent_output` / `subagent_stop` | List child tasks, retrieve a saved report by ID, or stop just one. `task_*` is for shell commands. |
| `list_dir` | List directories |
| `search_files` | Search files under authorized paths (prefers ripgrep/fd, falls back to in-process search when missing) |

Other tools such as `create_plan`, `update_plan`, `todos`, `web_search`, and `web_fetch` are also available depending on the model and configuration.

An idle interactive chat can continue automatically when a background Explorer batch finishes. Once you start typing, the editor keeps your input. Interrupting the parent cancels its children and discards pending reports, not commands already running in the background.

**Coding with Workers.** Ask “Start a Worker to implement the CSV exporter” in chat. **Build** runs the plan in the main session. Older plans still open, but their Worker assignments do not start Workers. Workers cannot start in Plan mode.

Each Worker starts from the committed HEAD of **one repository**, not from your uncommitted changes. It tests and commits on its own branch. Reports arrive between tool rounds or wake the idle parent. The parent integrates only reported work, one branch at a time, and verifies the combined result. At turn end Tomcat deletes branches merged into their repository’s current HEAD if Git allows it; unmerged branches stay. Git removes clean worktrees; if removal fails, inspect the retained path in the report. Use `resume_agent` with its ID and new instructions to continue the same Worker. A running Worker receives the instructions; a finished one reopens with its history. If its merged branch was deleted, it can restart from the repository’s current HEAD after checking the previous work is included. In **Subagents → Worker**, set a model and reasoning level independently, or follow the parent session. The target model limits the available effort. Changes apply on the next launch or restart, not mid-run.

Plan-bound Workers retain the original plan path through compaction and resume; standalone Workers use the brief. Each records its own checklist and item evidence, and the report includes its working document path. Open a child conversation to see its bound model and selectable effort. A Worker view also shows its own active shell jobs and checklist; the checklist remains available after completion.

**Which external tools can a Worker use?** On dispatch or restart, a Worker takes `web_search`, `web_fetch` and the shared MCP gateways (`tool_search`, `tool_describe`, `tool_call`, `tool_run_code`) from the parent’s latest tool list. The gateways require a configured shared server. Searches can reuse cached hits; downloaded files go to each Worker’s own directory. Sending a running Worker more instructions does not refresh its tool list. Connector permissions are still checked at call time. Stopping a Worker does not disconnect its siblings or undo actions an external service has already taken.

The main Agent handles installation and configuration. Workers do not inherit controller-private MCP servers or directly registered plugin tools. To share a project skill, **commit it locally before dispatching a new Worker**; no push is needed. Uncommitted skills in the parent checkout stay there. Readable agent-level and managed skills remain available.

The parent runs integration tests after merging. File-tool writes are scoped to the worktree; Bash uses the usual command checks and approvals, **not an OS sandbox**.

**User confirmation prompt** (when `require_approval_for_all_write = true`):

```
[工具调用] write: /path/to/file
内容预览: ...
是否执行？[y/N]
```

Press `y` to confirm. Press `N` or just Enter to deny.

> You can adjust the confirmation strategy in the `[primitive]` section of `tomcat.config.toml`:
> - `auto_confirm = true`: auto-confirm within the allowlist, with no interaction
> - `require_approval_for_all_write = false`: do not force prompts for write operations

### Behavior Without an API Key

If `OPENAI_API_KEY` is not set, entering `tomcat code` or `tomcat claw` fails quickly with an error message instead of hanging:

```bash
tomcat code
# Error: LLM configuration error: ... (contains keywords such as key/API/failure)
```

---

## 7. Audit Log

tomcat records the four primitive operations, tool calls, and related events in a **separate audit log** for after-the-fact investigation. The audit log is append-only, tamper-resistant by design, and separate from business logs. (For plugin-related audit event types, see [Section 9](#9-rquickjs-plugin-runtime).)

**Note**: audit logs are currently stored in plaintext. Encrypted storage is a future TODO.

### Audit Log Configuration

The audit log is **enabled by default** (`security.enable_audit_log = true`) and needs no extra setup. To disable it, set it to `false`:

```bash
tomcat config set security.enable_audit_log false
# Optional: adjust retention days (default 90)
tomcat config set security.audit_log_retention_days 90
```

Audit records are stored in `~/.tomcat/agents/main/audit/audit.jsonl` (a dedicated append-only JSONL file).

### List Audit Records

```bash
tomcat audit list
# Or specify the count (default 50):
tomcat audit list --limit 20
```

Output format when records exist:

```
#   时间                    类型          状态   详情
0   2026-03-10T10:00:00Z    primitive     ok     operation=Read path=/home/user/...
1   2026-03-10T10:00:05Z    tool_call     ok     tool_name=echo plugin_id=...
2   2026-03-10T10:00:10Z    hostcall      ok     module=fs method=readFile ...

共 3 条
```

If there are no records, tomcat prints a friendly message. Running `tomcat audit list` also cleans up expired records automatically according to config.

### Audit Record Types

| Type | Trigger |
|------|---------|
| `primitive` | The LLM calls a built-in primitive such as `read`, `write`, `edit`, or `bash` |
| `tool_call` | A plugin or the LLM calls a tool through the tool registry |
| `hostcall` | Plugin JavaScript calls host APIs through `__pi_host_call` |
| `plugin_lifecycle` | Plugin `load` / `enable` / `disable` / `unload` |

### View One Audit Record

```bash
tomcat audit show 0
# shows the full details of record 0
```

If the index does not exist:

```
未找到审计记录: 0
```

### Export Audit Records

```bash
tomcat audit export /tmp/audit_backup.json
# exports N audit records to /tmp/audit_backup.json
```

The export format is a JSON array, which you can process further with `jq`:

```bash
jq '.[0]' /tmp/audit_backup.json
```

---

## 8. Appendix

### Environment Variable Quick Reference

| Variable | Required | Description |
|----------|----------|-------------|
| `OPENAI_API_KEY` | Required (`code` / `claw` / LLM) | LLM API key |
| `HTTPS_PROXY` | Optional | Global HTTPS proxy (curl-compatible format) |
| `HTTP_PROXY` | Optional | Global HTTP proxy |
| `ALL_PROXY` | Optional | Fallback proxy. `HTTPS_PROXY=http://...` is currently preferred; `socks5://` is not the official path for `web_search` |
| `TOMCAT__LLM__PROXY` | Optional | Proxy used only for LLM requests; overrides config |
| `TOMCAT__LLM__API_BASE_FALLBACK` | Optional | Backup base URL when the primary API is unreachable |
| `TOMCAT__LLM__DEFAULT_MODEL` | Optional | Overrides `[llm].default_model`; if unset, tomcat uses the config file. There is no compiled default: until one is configured, new sessions ask you to choose a model |

> `TOMCAT__LLM__*` variables override the matching fields in `tomcat.config.toml`, with `__` used as the nesting separator. The repository and installation packages do **not** inject these variables by default. If your local shell still exports an old model id for a long time, it can diverge from the TOML newly written by `tomcat init`.
>
> `web_search`, `web_fetch`, and plugin `pi.fetch` follow the same proxy priority: `llm.proxy` (or `TOMCAT__LLM__PROXY`) comes first; if unset, tomcat falls back to environment `HTTPS_PROXY`, `HTTP_PROXY`, and `ALL_PROXY`.
>
> `tomcat/.env` inside the test repository is only for local/CI test fixtures. The production CLI actually reads `~/.tomcat/assets/.env`. Both can inject proxy variables into the current process environment, but they serve different purposes, so do not mix their debugging conclusions.

### FAQ

**Q: `tomcat code` / `tomcat claw` exits immediately with an error after startup**

Reason: `OPENAI_API_KEY` is not set, or the key is invalid.

```bash
# Check whether it is already loaded:
echo $OPENAI_API_KEY

# Load .env:
set -a && source .env && set +a
tomcat code
```

---

**Q: `tomcat code` / `tomcat claw` times out when connecting to OpenAI (`curl exit 28`)**

Reason: the current network cannot reach `api.openai.com` directly.

```bash
# Configure a proxy in .env:
HTTPS_PROXY=http://127.0.0.1:7890
# Make sure your local proxy process is running, then:
set -a && source .env && set +a
tomcat code
```

You can verify connectivity with `scripts/verify-openai-apis.sh`:

```bash
./scripts/verify-openai-apis.sh 1 2 3
# [PASS] GET /v1/models - HTTP 200
# ...
```

---

### Related Documents

| Document | Content |
|----------|---------|
| [README.md](../README.md) | Project overview and quick start |
| [Architecture.md](openspec/specs/Architecture.md) | System architecture and layered design |
| [src/infra/README.md](../src/infra/README.md) | Infrastructure layer (config / logging / audit / event bus) |
| [src/core/llm/README.md](../src/core/llm/README.md) | LLM module (OpenAI adapter, streaming output) |
| [src/core/session/README.md](../src/core/session/README.md) | Session management and CLI design |
| [src/core/README.md](../src/core/README.md) | Agent loop (multi-turn chat, tool calls, retries) |
| [src/api/README.md](../src/api/README.md) | CLI / chat / render entry layer |
| [INTEGRATION_TEST_LOGGING.md](openspec/specs/guides/testing/INTEGRATION_TEST_LOGGING.md) | How to inspect integration test logs |

---

## 9. rquickjs Plugin Runtime

> **Status**: the plugin system now runs on **in-process `rquickjs`**. It no longer depends on WasmEdge, QuickJS wasm files, or extra C runtime installation. `tomcat doctor` only checks whether the current build and the `rquickjs` runtime are usable.

### Runtime Characteristics

- The entry points are still `plugin.json` plus `main.js` / `main.ts`.
- The manifest has two registration surfaces: `tools[]` for the LLM and `functions[]` for the host. Both may be empty, but every declared `functions[]` entry must provide non-empty `point` and `function`.
- Sensitive capabilities always go through `pi.*` hostcalls, such as `pi.readFile()`, `pi.writeFile()`, `pi.editFile()`, and `pi.exec()`.
- `node:fs`, `node:child_process`, and `node:os` are not exposed directly to plugins; they return explicit fail-closed errors.
- The lightweight capabilities currently provided by default include:
  - `path`
  - `util.format`
  - `events.EventEmitter`
  - `Buffer`
  - `crypto` (including `hash`, `hmac`, `randomBytes`, `randomUUID`, `aes-gcm`, and `ed25519`)
  - `@sinclair/typebox`
  - `ms`
- Available environment variable:
  - `PI_PLUGIN_DISABLE=1|true|yes|on`: short-circuits the entire plugin runtime entry path.

**Minimal plugin example**

`plugin.json`:

```json
{
  "id": "my-plugin",
  "name": "My Plugin",
  "version": "0.1.0",
  "description": "Minimal plugin for experimentation",
  "author": "me",
  "main": "main.js",
  "requiredPermissions": [],
  "tools": [
    {
      "name": "hello_world",
      "description": "Return a greeting",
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

`main.js`:

```js
pi.on("session_start", function () {
  pi.log("my-plugin: session_start");
});

pi.log("my-plugin: loaded");
```

Notes:

- Sensitive capabilities always go through `pi.*`. For example, use `pi.readFile()` / `pi.writeFile()` for file I/O and `pi.exec()` for commands.
- `tools[]` is the static tool contract for the LLM. `functions[]` is the static function contract for the host itself. Host functions do not enter `ToolRegistry`, and they do not appear in the tool list passed to the LLM.
- The `point` field in `functions[]` is a host extension point id such as `web_search.backend` or `test.echo`. The host enumerates candidate functions by `point`, then calls back into the VM using the JavaScript entry name stored in `function`.
- `pi.registerFunction(name, handler)` only binds the JavaScript implementation into the current VM. Whether the host can "see" that capability still depends entirely on `functions[]` in the manifest.
- Node built-ins such as `node:fs` and `node:child_process` are not exposed directly to plugins. Only a small set of lightweight capabilities and fail-closed aliases remain.
- During this phase, `requiredPermissions` is allowed by default at load time, but truly sensitive file, command, and session capabilities are still routed through `pi.*` for unified authorization and auditing.

**Minimal host-function example**

`plugin.json`:

```json
{
  "id": "my-host-function-plugin",
  "name": "My Host Function Plugin",
  "version": "0.1.0",
  "description": "Expose one echo extension point to the host",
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

`main.js`:

```js
pi.registerFunction("echoHost", function (params) {
  return {
    echoed: params && params.text ? params.text : null
  };
});
```

Notes:

- `functions[]` should only declare which host extension point the plugin provides and which JavaScript function name the VM should call. Do not lift plugin-internal default parameters, ordering, or vendor-specific details into the host surface.
- Host-facing functions reuse the same `project > agent > global` discovery and installation chain as ordinary plugins. The only special behavior is at registration time: before entering `FunctionRegistry`, functions are overridden by `point`, with higher-layer declarations taking precedence over lower-layer ones.
- A plugin can expose `tools[]`, `functions[]`, and `events[]` together, or any one of them alone.

```bash
tomcat plugin load ~/tomcat-plugins/my-plugin
tomcat plugin list
tomcat plugin info my-plugin
tomcat plugin disable my-plugin
tomcat plugin enable my-plugin
tomcat plugin unload my-plugin
```

`tomcat plugin load` is still the **runtime loading entry point**. It performs a short-lived initialization check once and writes the registration data into the global `{work_dir}/plugins/registry.json`. By contrast, `tomcat install` and `/install` are the **installation management entry points**: they write the corresponding layer's `plugins/registry.json` and `packages/registry.json` under `scope|agent|global`, but they do not execute plugin code inside the install path. The subsequent session activation creates Session VMs immediately, while static Lazy plugins wait for first use. `/install` and `/reload` reuse that activation policy after synchronizing the inventory.

Implementation details: [architecture/plugin-system-overview.md](./architecture/plugin-system-overview.md) and [src/ext/README.md](../src/ext/README.md).
