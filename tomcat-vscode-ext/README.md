# Tomcat AI Agent for VS Code

<p align="center">
  <a href="https://github.com/teisun/tomcat-agent/blob/main/tomcat-vscode-ext/README.md">English</a> |
  <a href="https://github.com/teisun/tomcat-agent/blob/main/tomcat-vscode-ext/README.zh.md">简体中文</a>
</p>

Tomcat Agent Box connects its dedicated VS Code sidebar directly to Tomcat's per-Agent shared service over local IPC. It discovers or starts the service through `tomcat serve status` / `tomcat serve start`; windows share the service, not their session selection or control rights.

Standard ACP hosts use `tomcat acp`. The standalone `tomcat serve --stdio` entry remains available for legacy Tomcat-protocol clients; it is not the extension's default connection path or an ACP endpoint.

![Tomcat Agent Box screenshot](https://raw.githubusercontent.com/teisun/tomcat-agent/main/assets/tomcat-agent-box.png)

This extension is built for **VS Code only**.

## Install from VS Code Marketplace

Requires **VS Code 1.106.0 or newer**. In Extensions, search for the exact ID **`tomcat-agent.tomcat-vscode-ext`**, check the publisher **tomcat-agent**, then install. You can also run:

```bash
code --install-extension tomcat-agent.tomcat-vscode-ext
```

The Marketplace release targets **Apple Silicon macOS (`darwin-arm64`), Intel macOS (`darwin-x64`), Linux x64 (`linux-x64`), and Windows x64 (`win32-x64`)** with a matching CLI bundled inside each package. Linux packages use glibc. On Windows, the agent runs commands through Git Bash, so install [Git for Windows](https://git-scm.com/download/win) (`winget install --id Git.Git -e`) first. Alpine/musl, Linux ARM64, Windows ARM64, remote development and vscode.dev are not part of this release's support claim. Native release checks record the actual OS used; they do not establish compatibility with every Linux distribution.

## Offline installation / GitHub downloads

**0.1.90 release channel:** this update is published on GitHub only; automatic Marketplace upload remains disabled. Install its VSIX to receive the new first-time setup flow rather than assuming the Marketplace listing has already updated.

Use [GitHub Releases](https://github.com/teisun/tomcat-agent/releases) for platform-specific VSIX files, the CLI-only archives, or the pure extension package for existing CLI users. Choose the version from that release rather than an older filename in a tutorial. The pure package has **no bundled CLI** and is not published as a universal Marketplace fallback.

```bash
code --install-extension /absolute/path/to/downloaded-platform-package.vsix
```

On Windows, download `tomcat-vscode-ext-<version>-win32-x64.vsix` and pass its full path, for example in PowerShell: `code --install-extension "$env:USERPROFILE\Downloads\tomcat-vscode-ext-<version>-win32-x64.vsix"`.

Reload VS Code after installation. VS Code unpacks the bundle into its extension directory; the bundled CLI is **installation material**, not the default runtime executable.

## One default CLI for VS Code, Multica and terminals

```text
Platform VSIX ── automatic installation/update ──┐
Standalone or development installation ─────────┴─> ~/.local/bin/tomcat[.exe]
                                                        ↑
                                              VS Code / Multica / terminal
```

- Every activation of a platform package installs or aligns this user-level entry with its bundled program, including replacing a newer standalone/development build or a different build with the same version. Identical content is left unchanged. There is **no automatic-maintenance switch** in the UI or configuration.
- Activation makes the UI and logs available without waiting; the first runtime CLI operation waits for the installation attempt and executable selection. Maintenance has a 30-second timeout, does not ask for confirmation, show installation notifications, or open Output automatically.
- Installation copies the program and ensures the user PATH; it does not configure models, copy credentials/sessions, or restart running services. PATH failure is logged as a nonzero/partial result: VS Code may still use the absolute user-level path, but external discovery is not yet established.
- Open a fresh terminal or desktop application after PATH changes. Existing processes keep their old environment. Multica builds with native Tomcat support use their existing PATH/login-shell discovery, without an automatically injected `MULTICA_TOMCAT_PATH`.
- Closing VS Code or uninstalling the extension leaves the user-level CLI installed. A pure extension has no installation material and logs that maintenance was skipped; an existing CLI is still required.
- To keep using a development build, leave it in the build directory and explicitly set `tomcat.path` for VS Code or `MULTICA_TOMCAT_PATH` for Multica builds with native Tomcat support. These select a runtime; they do not disable maintenance of the standard entry. Different VS Code hosts should use matching extension versions, or each activation may replace the entry with that host's bundled build.

For installation diagnostics, open **Tomcat Settings → General → View Logs**, below the version information at the lower left (alongside versions in the narrow layout). This opens the existing **Tomcat** Output channel, even while installation is pending or the CLI/service is unavailable. It preserves raw CLI output and exit details; it does not add cross-restart log history.

**Updating the file does not update a running backend.** Existing connections are not deliberately interrupted, and incompatible service versions still fail the existing version check. Choose when to use `/restart` or **Restart Shared Service (Stops All Tasks)**; maintenance never does that for you.

## Multica on macOS and Windows x64

For stock Multica Desktop's built-in Kiro, sign in to Multica, configure a Tomcat model and check company policy first. Installation alone does not opt you in. On the computer running Multica, submit `/multica` by itself in a local VS Code Tomcat chat or run `tomcat multica` in a separate terminal. No confirmation or model request is needed.

**Windows**: your user setting survives a reboot. Before first use and after signing in again, open Tomcat in VS Code or run `tomcat serve start` in a separate PowerShell window. This starts the existing shared service without stopping running tasks. Open Multica from Start, not from an old terminal.

**If Multica was running when you switched** (unless macOS reports it is already active), follow these steps manually. If both Desktop and the local daemon (the background task runner) were stopped, just open Multica.

1. Pause dispatch and wait for local Multica tasks to finish. If only the daemon is running, open Multica first.
2. In the Windows system tray or macOS menu bar, click Multica → **Stop Local Daemon**. Wait for **Stopped**. Skip if already stopped.
3. Choose **Quit Multica**, then reopen it from Start on Windows or the usual icon on macOS. Choose **Start Local Daemon** if it did not start. Closing the window, restarting only the daemon or using Tomcat's `/restart` is not sufficient.

`tomcat multica status` checks the saved setting and launcher on Windows. On macOS it also checks the startup environment of running processes. Under Runtimes, select this computer's built-in Kiro, check the Tomcat models and verify execution with a non-sensitive test before dispatching work. Existing Kiro bindings may switch across workspaces under this login. Terminal `kiro-cli` is unchanged.

macOS may show a background item notification. The item restores `MULTICA_KIRO_PATH` at login and exits. Disabling it in Login Items prevents restoration. If macOS restores Multica first, Kiro may run instead or be unavailable. Check `status`, re-enable if needed and follow the prompt.

**To undo**, pause dispatch, finish tasks, check bindings and run `tomcat multica disable`; reopen if prompted. Uninstalling the extension does not undo this setting.

## Model services, costs and data

Configure a model through **Add Models...** and supply the credentials required by your provider. Model/API services may charge separately. Your messages, attached or selected context, and relevant tool results can be sent to that configured service. File changes and command execution are subject to Tomcat's permission gates; review requests before allowing them. This is not a promise that all processing stays local or that all model services are free. For support, use [GitHub Issues](https://github.com/teisun/tomcat-agent/issues).

**Known limitation with bundled CLI 0.1.73 and 0.1.74:** after reloading chat history, a permission-refused write may incorrectly display **Created** even though the file was not created. Permission denial is still enforced; check the tool result and actual file rather than treating that restored label as proof of success. This presentation fix is deferred to a later release.

## Open Tomcat Agent Box

1. Press `Cmd/Ctrl+Shift+P`.
2. Run `Tomcat: Focus Agent Box`.
3. VS Code reveals the Secondary Side Bar and focuses Tomcat Agent Box.

You can also open the Secondary Side Bar yourself and click the Tomcat Agent Box icon.

Open a project folder before starting a chat. With no working directory, the panel asks you to open a folder rather than using the background service's directory. The extension verifies the discovered service instance before sending environment variables and waits for `ready` before sending session requests.

## Web Search

Tomcat prepares its built-in search plugin at startup; there is no need to run `tomcat init`. In **Tomcat Settings → Tools → Web Search**, enter keys, enable the providers you want, and use the arrows to set their order. Enable one provider to use it exclusively, or several to try them in order. The first successful response stops the search, even when it contains no results. Saving a DeepSeek key does not enable it; DeepSeek Search API access and billing are separate from a chat subscription.

## First-time setup

1. Open Tomcat Agent Box. No `tomcat init` is needed.
2. When the panel says "Set up a model to start chatting", click **Configure model**.
3. Click **+ Connect provider**, choose a provider (or **Other address…** for a relay), enter its API key and check the models you want. The first model you save becomes the default, and you can chat right away without restarting. One card per key: a relay whose single key serves several protocols needs one connection, and a second key on the same address gets its own card. See the [user guide](https://github.com/teisun/tomcat-agent/blob/main/tomcat/docs/user-guide.md#tomcat-model---manage-models-and-keys-without-hand-editing-files) for details.

A model chosen for a single session, and the `TOMCAT__LLM__DEFAULT_MODEL` environment variable, take precedence over the default model.

Example first message:

```text
help me understand this repository
```

Tomcat Agent Box restores the active project session by default. Use the
session picker at the top of the panel to switch sessions or create a new one.
The model picker now also includes an `Add Models...` entry that opens the
dedicated settings center, so you can add custom OpenAI-compatible or
Anthropic-backed models without leaving VS Code.

When Tomcat asks a clarification question:

- it stays in a fixed **Needs your answer** area above the composer and has no timeout;
- unanswered questions in other sessions show a badge in the session picker;
- switching sessions or reloading the webview keeps your unsubmitted selection;
- answering, skipping the whole request, interrupting, or losing the host connection produces a distinct history card. A VS Code window / Extension Host restart is an irrecoverable disconnect, while a webview-only reload keeps the live question pending.

## Shared ACP sessions

```text
ACP host + VS Code -> one session in tomcat serve -> both connected views update
  Busy: Send queues a message; Send now steers; Stop cancels the current task
  Idle: send or change settings -> safely take control -> continue the same session
```

Open the host's project (or its exact worktree), then select its session in the ordinary picker. With a CLI advertising `shared_session_input`, the composer stays writable, including attachment preparation. Model/mode settings remain disabled while running. Once idle, you can quote a plan selection and ask for changes to the **same plan file and ID**, without starting implementation. Taking control changes the execution environment, private MCP tools and confirmation policy to this window's; it does not copy history or reuse the ended host task's credentials. Older services keep the read-only behavior.

Eligible failures seen live can be retried manually or by the existing cancellable **five-minute recovery countdown**, even when another client started the turn. A new turn cancels the countdown. Network failures also carry an ACP diagnostic for Multica's existing redispatch policy; this is not a guarantee that every failure will be retried.

**Multica is not a permanent subscriber:** it does not display the steering text itself, and closes its connection at the end of its turn. Stop marks its task aborted; later VS Code turns or successful retries do not change that Multica task's status or stream back to its UI. Its next task can load the same session, unless it is busy. Commands run after VS Code takes control use the local CLI login, not the ended Multica task's identity. See the [integration boundaries](https://github.com/teisun/tomcat-agent/blob/main/tomcat/docs/architecture/tomcat-acp-host-integrations/multica-tomcat-acp-integration/README.md#61-sharing-a-session-with-vs-code).

Deletion never takes control: another live controller blocks it even while idle; a disconnected ACP origin does not. Deleting a conversation keeps its plan file, but a later fresh Multica session does not automatically recover that plan association.

## Subagents and background commands

Click a task description on the dispatch card or in the **Subagents** dock to follow that child live. **Back** restores the parent conversation and its draft. The child conversation is read-only. Click **Explorer** or **Plan Reviewer** to open its model setting; a change applies to the next dispatch. The **Shell** dock is separate. Stop on either dock targets that row only and is available to the controller. The composer's Stop also cancels children from earlier turns, but not background commands. Disconnecting the controlling client stops both.

## Sessions, Settings and plan review

```text
Session picker -> pin/unpin | trash -> confirm -> permanent local deletion
Top gear       -> Settings -> General -> Language
New plan       -> saved file -> Review plan | Skip and open
```

### Pin or delete a session

The picker stays open while you select, pin/unpin, show more, or finish/cancel deletion. Click outside the panel and its trigger (including **+** or the gear), press Escape, or click the trigger again to close it. While the delete confirmation is open, that dialog owns Escape and focus; the underlying picker stays open.

Hover a session row, or reach its buttons with the keyboard, to see the pin and trash icons. Tooltips and accessible names describe each action. Pins are saved for this VS Code workspace; they do not change the session's last-active time or CLI ordering. A failed pin save is reported without automatic rollback; reload to check the persisted state. Pin saves do not block session deletion.

Deletion requires confirmation and does **not** stop a running task for you. Stop it first (including work still using that session in another process). Successful deletion removes that session's local transcript, owned sidecars and exclusive preheat cache, scratchpad, local file baselines, and the extension's draft/queue/pin. It does **not** undo workspace code, delete plan files, erase audit/debug trails, or promise deletion of shared caches/checkpoints or remote uploads. Shared attachments remain available to other sessions. Cleanup warnings mean the record was deleted but some owned files may remain. A lost reply is an **unknown result**: local state is retained until the same-scope disk list can confirm what happened.

### Language and Settings

The top gear opens **Settings → General**, even when a session is busy or a model lacks tool support. The old manual compact button is removed; automatic compaction and terminal `/compact` remain available.

Choose **Auto**, **简体中文**, or **English**. The shared preference is `ui.language = auto | zh-CN | en` in `~/.tomcat/tomcat.config.toml`:

- Auto follows VS Code in the extension and the system locale in a standalone CLI.
- Saving updates this window's Host, four webviews and Serve in place; other already-running windows/CLI processes read the preference on their next start.
- Draft text, unsaved form values and existing user/model content are retained. Already emitted timeline notices are not retroactively translated.
- VS Code's own command/menu contributions follow **VS Code's display language**, independently of the application setting.
- `TOMCAT__UI__LANGUAGE` overrides the stored preference; Settings shows when an environment override is active. From an independent terminal, `tomcat config set ui.language en` changes the same stored setting.

Technical terms such as Chat, Plan and model IDs may remain English. Model-facing tool guidance and developer diagnostics stay English; third-party descriptions and raw external diagnostics are preserved rather than machine-translated.
Descriptions explicitly stored in `models.toml` are displayed as saved. New initialization does not copy product descriptions into that file: built-ins without an explicit description use the UI catalog, even when their other settings have overrides. Existing user files are not migrated.
Saving uses the existing configuration writer: other values are retained, but comments and formatting may change.

### Choose whether to review a plan

After saving a new plan, Tomcat asks in the existing question card whether to review it. Review checks design, dependencies, missing acceptance criteria and over-engineering, and may improve that same saved plan. It **may take several minutes or longer and consumes additional model tokens**; this is not a completion-time guarantee.

**Skip and open** opens the saved plan without starting a reviewer. Leaving the question unanswered neither times out nor silently starts review. Stop or a host disconnect does not remove the saved plan. Skipping review does not mark a plan accepted or complete, and review itself does not begin execution.

### Start or resume a plan

```text
Explicit implementation request -> start_plan -> PLAN confirmation, if needed
  -> existing plan starts -> work / question -> answer -> continue
                                           -> Stop -> pending
```

When you ask to implement or resume a saved plan, the agent can start it in the same turn. In PLAN mode, **Start execution** / **Stay in plan mode** appear in the existing question panel, without a custom-answer field. Declining or skipping leaves the plan unchanged. Outside PLAN, no extra confirmation is shown. The existing **Build** button and `/plan build` still work; ordinary todo edits never implicitly start execution.

Questions remain available while a plan is executing. Answering resumes the current turn; Stop ends it and parks the plan.

## Files and task progress

The compact **Todos / Files** dock sits above the composer, below any pending question.

- **Files** accumulates files the agent changed since the last **Keep All** (or session start). Build, Resume, interruptions and follow-ups such as “continue” keep the list.
- **Keep All** accepts the current list by recording a time boundary; it does not copy or modify workspace files. The next native AI write captures its own pre-edit backup. Manual-only changes after Keep do not enter the list; a manual edit made before the next AI write becomes that write's baseline.
- Click a file to open one complete VS Code diff: the left side is the earliest pre-edit backup in the current Keep cycle, or the committed version when applicable; the right side is the real, editable file. Repeated AI edits are combined. Existing tool-card diff previews are unchanged.
- Hover or focus a row to reveal **×**. **Undo All** restores the restorable subset; confirmation states how many files will be skipped. These actions restore entire files (or delete files newly created since the current baseline), **overwrite later saved edits, and keep your chat**.
- Unsaved target documents and the current foreground AI/maintenance job block restore; Keep also requires an idle session. Background Bash and other sessions/worktrees are not stopped or waited for. Files you commit count as kept and leave the list; if they change again, the diff starts from the committed version. File-review Undo is no longer disabled just because HEAD moved; message rewind retains its separate Git safety check.
- Only native write/edit/hashline-edit backups are tracked. Shell/MCP-only changes are not discovered. Backups are kept while the session is in use and removed after it has been idle for `retention_days`; chat-only rollback and Retry do not discard them.
- Legacy file-backup records without the new `at` timestamp and old Keep snapshot directories are not recognized or migrated. Their old Files/backup-based undo history is unavailable; subsequent native AI writes create new records. Chat history and workspace files are not deleted. Use matching CLI and extension versions.

See [session-file-changes](https://github.com/teisun/tomcat-agent/blob/main/tomcat-vscode-ext/docs/architecture/session-file-changes.md) for scope and implementation details.

## Optional settings

Most users do **not** need to configure anything manually.

You only need these settings when you want to override the default behavior:

```json
{
  "tomcat.path": "/absolute/path/to/tomcat",
  "tomcat.session.defaultCwd": "/absolute/path/to/workspace",
  "tomcat.serve.extraArgs": [],
  "tomcat.layout.controlsInset": 15,
  "tomcat.layout.contentInset": 25
}
```

Sidebar spacing is configured in VS Code Settings: search `tomcat.layout` (User or Workspace settings), then **Developer: Reload Window**. Defaults are Controls Inset **15px** and Content Inset **25px**; explicit User/Workspace values are retained. Values are pixels from the sidebar edge, clamped to 0–40. Controls Inset sets the session bar/input border; Content Inset sets replies/cards/todos/attachments. Keep Content Inset greater than Controls Inset to align input text with replies; otherwise inner padding clamps to zero. The editor grows from one line up to 30% of webview height, then scrolls internally; attachments stay outside it.

Resolution order, in plain English:

- An explicitly configured, non-default `tomcat.path` wins; an invalid override reports an error rather than switching sources.
- Otherwise, use the standard user-level CLI (`user-bin`), not the bundled installation material.
- If that entry is absent, retain existing external `PATH` / login-shell / common-location discovery. There is no implicit bundled runtime fallback.

## Commands

The extension contributes these commands:

- `Tomcat: Focus Agent Box`
- `Tomcat: Open Settings`
- `Tomcat: Restart Shared Service (Stops All Tasks)`
- `Tomcat: Start New Session`
- `Tomcat: List Sessions`

### Resource commands in the composer

```text
Type / → choose a command (inserts text) → send → notice/error reply
```

- `/reload` rescans Skills and plugin tools without restarting the running session. After external CLI or manual resource changes, run it explicitly; it is not a configuration reload or MCP reconnect.
- `/restart` in the **main composer** invokes the existing host restart command and **stops all shared-service tasks**. Selecting it only completes the text; sending the exact plain-text command executes it without a model request or queue entry. Parameters, references, attachments and same-named resource chips keep the ordinary message route. Existing input restrictions remain; use the Command Palette when disconnected or otherwise unable to send. It is not offered in history/queue editors and does not require a server slash catalog.
- `/install './path with spaces' agent` and `/uninstall package-name agent` install/uninstall and synchronize automatically. Specify `current-project` (`scope`), `agent`, or `global`; missing arguments return usage.
- Uninstall uses the package name listed by `tomcat packages`, not a tool name. Only ledger-managed packages are uninstalled; manually placed directories must be removed from that layer's `plugins/` / `skills/`, then `/reload`.
- Suggestions open at the start, after whitespace, or on a new line, not inside paths/URLs. Terminal operations are hidden mid-message. Only leading shared operations in text-only drafts execute locally; references/attachments and unknown text remain normal prompts.
- Send and Build are disabled while a resource-command reply is pending. No fake user turn is added. Servers without a resource-command table keep the old resource-command routing; the local `/restart` entry is independent of that table.

### Project prompt commands, skills and rules

```text
/ menu → Skills / Commands / Terminal
Skills or Commands → yellow invocation chip → send → backend body snapshot
Terminal → ordinary slash text → local operation
```

Project `.cursor/commands/**/*.md` and `.agents/commands/**/*.md` appear in Commands; an optional frontmatter `description` is shown on the second line. Same names from different sources remain distinct. Each group shows three entries plus **Show N more** (four entries are shown directly). Invocation chips have no remove button: select them or place the caret adjacent and use Backspace/Delete. History displays the same chip; retry preserves the originally sent body. Ordinary file/selection references can be inserted repeatedly.

Rules under either directory's `rules/` (`.md` or `.mdc`) only apply with boolean `alwaysApply: true`; they enter **User Custom Instructions**, refresh at the next user turn, and do not activate Cursor globs/intelligent/manual triggers. `/reload` reports counts and skip reasons. Project instruction reads respect Deny but need no tool-path confirmation; agent tools still retain their permission gate. An older CLI shows Terminal only and refuses restored invocation chips without deleting the draft. New draft schema migrates older drafts; an older runtime cannot replay new command/skill history kinds. See [CLI usage and compatibility](https://github.com/teisun/tomcat-agent/blob/main/tomcat/docs/user-guide.md#project-commands-and-rules).

## Troubleshooting

If Tomcat Agent Box does not appear:

1. Run `Tomcat: Focus Agent Box` from the Command Palette.
2. If the right-side panel is hidden, show the Secondary Side Bar and try again.
3. Make sure the extension is installed and enabled.
4. Reload the VS Code window.
5. Confirm that your VS Code version is compatible with the extension.

If VS Code says the VSIX is not compatible:

1. Download the platform-specific bundled VSIX that matches your machine.
2. Other platforms are not part of this release's support claim. The GitHub pure extension requires a separately available, compatible CLI.

If the extension cannot find Tomcat:

1. Open **Tomcat Settings → General → View Logs** below the version information. It works without a CLI connection; read the `[cli-install]` steps and exit code.
2. Use the platform VSIX for automatic installation, or verify a separately installed CLI with `tomcat --version` in a fresh terminal.
3. Follow any manual PATH instructions in the log. Check an explicit `tomcat.path` override rather than expecting an invalid override to fall back.

If Tomcat was found but cannot connect:

1. Read the failure reason in the chat panel, or click **View Logs**.
2. After fixing it, click **Retry**.

If commands fail on Windows with "Running commands on Windows requires Git for Windows (Git Bash)":

1. Install Git for Windows: `winget install --id Git.Git -e`.
2. Restart VS Code so the extension sees the new `PATH`. WSL's `bash.exe` is not used.

Unsupported keys in `tomcat.config.toml` are ignored with a startup warning instead of preventing Serve from connecting. Known keys with invalid values still fail. Old connection fields are not automatically migrated; use the existing model setup flow if needed. Configuration compatibility does not change the executable selection order above.

If Tomcat exits during a conversation:

1. Any pending clarification question is recorded as **Disconnected**; it is not treated as a user skip.
2. Run `Tomcat: Restart Serve`.
3. Check the `Tomcat` output channel for startup and stderr details.

`ask_question.timeout_ms`, `TOMCAT_ASK_QUESTION_TIMEOUT_MS`, and
`TOMCAT__ASK_QUESTION__TIMEOUT_MS` were removed. Old values are ignored with a
migration warning and never create a question deadline.

## Running development checks

Run commands below from `tomcat-vscode-ext`, including directly from an Agent-hosted shell. Test fixtures own disposable HOME/workspace/profile directories and construct child CLI environments without the inherited `TOMCAT_AGENT_ACTIVE` marker; the outer shell and Tomcat tool Bash keep their protection. Tests use fixed local model replies. Updating `~/.local/bin`, restarting the user's shared service, or modifying the real HOME are not test steps.

```sh
npm run test:integration -- tests/serve_set_plan_mode.test.ts
npm run test:integration -- tests/serve_set_plan_mode.test.ts tests/serve_get_state_planstate.test.ts
# No positional paths means every tests/**/*.test.ts; an unmatched path fails.
# Standalone packaging smoke prepares its own build.
npm run test:integration -- tests/package_vsix_smoke.test.ts
npm run check:wire
npm run gate:full
```

`package:vsix` and standalone package smoke tests build by default. The smoke setup runs its build asynchronously with bounded process-group cleanup; `gate:full` owns one build and reuses it for sequential packaging. `--skip-build` validates a content-hash record and rejects missing, stale, or corrupt artifacts. Do not run builds/packages that share `out`/`gui/dist` concurrently.

GUI entry points clean known Electron window-mode variables only for the launch and restore them afterward. They retain unique launch logs under the printed artifact directory. Screenshots must show the **test window**, not the user's desktop; keep the matching accessibility and console records. A successful install is not visual acceptance. See [the remediation evidence ledger](https://github.com/teisun/tomcat-agent/blob/main/docs/reports/acceptance-remediation.md) for this run's successes, failures, and unfinished checks.

## Changelog

See [CHANGELOG.md](https://github.com/teisun/tomcat-agent/blob/main/tomcat-vscode-ext/CHANGELOG.md) for release notes.
