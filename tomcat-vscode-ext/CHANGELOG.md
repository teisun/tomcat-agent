# Changelog

## 0.2.56

- Multica and other ACP clients can resume long chats faster, especially those with many tool calls. When you scroll back in VS Code, Tomcat keeps tool calls with their results across page breaks without rescanning the chat from the start.
- When you reopen a chat in an ACP client, Tomcat skips retracted messages and replaced tool results. Tagged background notifications and automatic reminders no longer appear as your messages. Your input from a failed turn stays visible. Older chats without message tags may still show system prompts.
- Platform-specific packages bundle CLI 0.2.36. If you use the pure extension, update your external CLI to 0.2.36 for these fixes. Let active tasks finish before restarting the shared service to pick up the new CLI.

## 0.2.55

- If a Multica task or another chat you were watching finishes while you’re away, switching back now clears the running indicator and restores the Send button. You can send your next message without reloading the window.
- If Tomcat missed the result of that turn, messages you had queued stay paused for review. A delayed session refresh can no longer hide a newer turn or bring back the progress dots for a finished one.
- Platform-specific packages bundle CLI 0.2.35. The fix is in the extension. If you use the pure extension with CLI 0.2.34, you can keep that CLI.

## 0.2.54

Includes the changes prepared for the unpublished 0.2.53 extension release.

- Right-click a saved file’s editor tab or its contents and choose **Add File to Tomcat Chat** to insert a file reference.
- Follow Multica and other tasks in linked Git worktrees from the main checkout. Hover over the `worktree` badge in the session list or the selected chat to see the task directory. `tomcat session list` and `tomcat session search` also show the worktree path. Each checkout keeps its own current session.
- Relative links and images resolve from the session’s directory. Click an image outside the chat panel’s allowed folders to open it in VS Code.
- If a worktree is removed, you can still read the history, stop a running task you control and delete queued messages. Drafts and edits stay visible. Chat and plan preview explain why input is disabled.
- If a worktree disappears before Tomcat can process a child task’s report, Multica now receives a failure result and you can delete the session. The Stop button stays visible even in a narrow sidebar.
- Older sessions keep their original visibility and receive no badge. Separate clones, submodules and directories outside Git keep their own session lists.
- Platform-specific packages bundle CLI 0.2.34. If you use the pure extension, update your external CLI to 0.2.34 for worktree support. Let active tasks finish before restarting the shared service to pick up the new CLI.

## 0.2.52

- Keeping several chats open no longer uses up slots for Explorers and reviewers. The shared service can keep 64 chats open by default, up from 16. Explorers and other non-Worker subagents share 128 slots, with up to 8 per parent. Worker limits are unchanged.
- An existing `serve.max_sessions = 16` still limits open chats. To follow the new default, remove `max_sessions` from `[serve]` in `tomcat.config.toml` and restart the shared service.
- Chats in the same project can keep using a shared MCP server when one chat closes. Tomcat stops the local server once the last chat or settings connection releases it and pending calls finish.
- On macOS and Linux, scripts keep their executable permissions when Tomcat edits them.
- On first setup, `tomcat init` saves only your model choice in `tomcat.config.toml`. Other settings follow the installed version’s defaults. Use `tomcat config set` to add a setting even if its section is missing.
- Platform-specific packages bundle CLI 0.2.33. If you use the pure extension, update your external CLI to 0.2.33. Let active tasks finish before restarting the shared service to pick up the new CLI.

## 0.2.51

- In Plan mode, ask Tomcat to save a plan as `docs/login.plan.md` or give it a folder such as `docs/plans/` to choose a filename. Creating a plan never overwrites an existing file. To revise or resume it in another chat, give Tomcat the file path. Relative paths start in the session directory, and normal write permissions apply.
- Ask Tomcat to switch between Chat and Plan. It asks for confirmation by default. Switching to Chat does not start a plan. ACP hosts can use `--mode-switch=auto` to skip just the mode-switch confirmation.
- While a plan is running, you can edit other plans without changing which one is active. The running plan stays protected from direct edits. On macOS and Linux, saving plan progress preserves the file’s existing read and write permissions.
- When a configuration key differs only in capitalization or separators, Tomcat suggests the correct spelling if there is a single match. It does not apply the suggestion automatically.
- Platform-specific packages bundle CLI 0.2.32. If you use the pure extension, update your external CLI to 0.2.32. Let active tasks finish before restarting a shared service that still uses an older CLI.

## 0.2.50

- On macOS, Multica Desktop can find Tomcat after a daemon restart even if Desktop started before the old login item. To migrate, run `/multica` or `tomcat multica` once after upgrading. Allow about two minutes for discovery or restart the idle daemon. Check the original chat before resending a queued message.
- Setup creates `~/.local/bin/kiro-cli` for this account, so terminals and other apps can use it too. Setup stops if it finds another Kiro or cannot rule out a conflict. Upgrading alone does not enable it, but existing scripts that run `tomcat multica` do. Check with `tomcat multica status` and run `tomcat multica disable` before installing Kiro.
- Platform-specific packages bundle CLI 0.2.31. If you use the pure extension, update your external CLI to 0.2.31 before migrating.

## 0.2.49

- Click **Ctx** to see the session’s average cache hit rate instead of raw cache read and write counts. The rate is weighted by input tokens and includes only requests with valid cache read data. A reported zero counts; missing data does not. The line stays hidden until there is data to show. Existing token totals are preserved, but earlier requests are not backfilled.
- Switching chats no longer prevents a scheduled retry or resume from running in the background after five minutes. Cancel the countdown in the original chat to prevent the automatic request.
- Platform-specific packages bundle CLI 0.2.30. If you use the pure extension, update your external CLI to 0.2.30 for the cache hit rate. Let active tasks finish before restarting a shared service that still uses an older CLI.

## 0.2.48

- On macOS and Windows x64, use Tomcat with stock Multica Desktop’s built-in Kiro runtime. Submit `/multica` by itself in a local VS Code chat or run `tomcat multica`. This opt-in setting can affect existing Kiro bindings across workspaces under your login. It does not replace `kiro-cli`. Check it with `tomcat multica status` or undo it with `tomcat multica disable`. Follow any prompts to stop the local daemon and fully quit and reopen Multica.
- The setting persists across sign-ins. On Windows, before first use and after signing in again, open Tomcat in VS Code or run `tomcat serve start` in a separate PowerShell window before opening Multica from Start. On macOS, keep the Tomcat login item enabled.
- Click **Ctx** in chat or enter `/usage` in the interactive CLI to compare main-model tokens for the last turn and the session. Observers see the same totals. Cache reads and writes are already included in input. Multica’s Kiro runtime receives only the current turn’s usage, so continuing a conversation does not count earlier turns again.
- Opening, quoting and refreshing a plan now resolve home-directory paths such as `~/` and `$HOME/` to the same plan file instead of looking under the workspace.
- Platform-specific packages bundle CLI 0.2.29. If you use the pure extension, update your external CLI to 0.2.29. Let active tasks finish before restarting a shared service that still uses an older CLI.

## 0.2.44

- If setup of the built-in Playwright connector was interrupted, choose **Reload** in **Settings → Connectors**. Tomcat now verifies a private installation before using it, so you don’t need to clear the `npx` cache or edit the default command. **Preparing…** has a separate 120-second allowance. Setup and repair require Node.js 20+ and npm and may need network access. You still need a browser. Custom MCP commands are unchanged.
- Set `startupTimeoutMs` and `callTimeoutMs` on individual servers in `mcp.json`, then choose **Reload**. Previously ignored values now apply and must be positive integers in milliseconds. Omit either field to inherit the corresponding global timeout (30 seconds for startup and 120 seconds for tool calls by default).
- Saving Subagent settings no longer leaves a banner on the Connectors page. Switching pages or losing the connection no longer leaves save or delete controls stuck waiting for a response.
- Platform-specific packages bundle CLI 0.2.25. If you use the pure extension, update your external CLI to 0.2.25 for the connector fixes. Let active tasks finish before restarting a shared service that still uses an older CLI.

## 0.2.43

- In **Settings → Models**, choose separate models and reasoning levels for utility tasks and compaction. Where supported, titles and command descriptions default to **Low**, and compaction defaults to **Medium**. In **Settings → Subagents**, set reasoning effort for Explorer, Plan Reviewer, and Worker independently. Changes apply to future tasks, not ones already running.
- Edit a model’s context window and maximum output under **Advanced** to preview how much space remains for input. **Fetch from provider** offers suggested limits without changing the model until you apply and save them. Choosing a maximum output reserves that amount instead of the global minimum; **Default** restores the global rule. A failed model-list refresh no longer discards edits or unlocks settings controlled by the environment.
- If mid-turn compaction fails, Tomcat can retry once with the conversation model even when the two providers use the same model name. It does not retry the same catalog entry.
- In chat, Tomcat can look up 129 individual settings and ask for confirmation before changing any of the 60 writable ones. Adding a workspace directory or a path or command rule preserves comments and unrelated settings. The configured file-read limit and plan lock timeout now apply in chat.
- The default `llm.max_concurrent_requests` is now 16. Upgrading preserves existing settings, but rerunning `tomcat init` changes a saved value of 4 to 16. If you intentionally limited requests to 4, set it back after initialization.
- Platform-specific packages bundle CLI 0.2.24. If you use the pure extension, update your external CLI to 0.2.24 for the new controls. Let active tasks finish before restarting a shared service that still uses an older CLI.

## 0.2.42

- This release carries the changes prepared for 0.2.40 and 0.2.41, neither of which shipped as a VSIX. In Plan mode, the main session can create and edit planning files under `.agents/other/`, but cannot delete them. The updated Worker guide directs the main agent to apply verified changes without staging or committing them.
- Platform-specific packages bundle CLI 0.2.23. If you use the pure extension, update your external CLI to 0.2.23. Let active tasks finish before restarting a shared service that still uses an older CLI.

## 0.2.41

- In Plan mode, the main session can now save and edit notes, mockups, and other planning files under the current project's `.agents/other/`, including in new subdirectories. This does not grant deletion rights or let subagents write there. Project source files remain off limits in Plan mode.
- This release also includes the Worker integration guidance described under 0.2.40: the main agent applies verified changes to your working tree without staging or committing them.
- Platform-specific packages bundle CLI 0.2.22. If you use the pure extension, update your external CLI to 0.2.22. Let active tasks finish before restarting a shared service that is still running the older CLI.

## 0.2.40

- Updated the built-in Worker guide: the main agent applies each verified result to your working tree as it arrives, resolves ordinary conflicts while preserving your edits, and checks the combined result after all changes are in place. It no longer creates merge commits on your development branch or stages, commits, or pushes the applied changes.
- Platform-specific packages bundle CLI 0.2.21. If you use the pure extension, update your external CLI to 0.2.21 for the revised Worker guide.

## 0.2.39

- Web fetch no longer blows up on pages laid out with nested tables. Newspaper pages that previously produced tens of megabytes of padding spaces, or ran out of memory, now convert to a few dozen kilobytes with all text and links kept. Markdown output differs slightly in style: headings use `#`, and table cells are no longer padded for alignment.
- The composer's model control shows the full model ID whenever there is room, and only shortens it when space runs out. Hover the control for the full name; in the model menu, long IDs wrap so that models differing only in their suffix can be told apart.
- In Plan mode, the main session can now create and edit investigation scripts under the current project's `.agents/scripts/`. It still cannot delete them, sub-agents still cannot write there, and running a script still requires the usual command approval.
- Platform-specific packages bundle CLI 0.2.20. If you use the pure extension, update your external CLI to 0.2.20 for the web fetch and Plan changes.

## 0.2.38

- The planning guide now asks authors to skip prose that repeats a diagram and to use the accompanying text only for constraints the diagram leaves unclear.
- Platform-specific packages bundle CLI 0.2.19. If you use the pure extension, update your external CLI to 0.2.19 for this guidance.

## 0.2.37

- The planning guide now favors ASCII or Mermaid diagrams for solution flows, with brief text where the diagram needs explanation. It keeps root-cause analysis for reported problems and UI mockups for changes that need them.
- Platform-specific packages bundle CLI 0.2.18. If you use the pure extension, update your external CLI to 0.2.18 for the revised planning guide.

## 0.2.36

- Set concurrent Worker limits in **Settings → Subagents → Worker** or with `tomcat config set`. The defaults are 16 per main session and 80 across CLI and Serve processes that share the same Worker directory and total limit. Workers no longer use Explorer or Reviewer capacity. Saving does not stop running Workers; restart the affected CLI and Serve processes to apply the new limits.
- The planning guide now asks for a plain-language summary before collapsible implementation details, so readers can review the outcome without opening the technical notes.
- Platform-specific packages bundle CLI 0.2.17. If you use the pure extension, update your external CLI to 0.2.17 to see the new settings; older backends keep the controls hidden.

## 0.2.35

- Right-click a `.plan.md` editor tab and choose **Add File to Tomcat Chat** to add that file to the current draft without sending it. This works in both the plan preview and the Markdown editor.
- In ordinary chats that use a checklist, the agent is now instructed to mark each task when it starts and when it finishes, even if other tasks are still running. Formal plan checklists are unchanged.
- Platform-specific packages bundle CLI 0.2.16. If you use the pure extension, update your external CLI to 0.2.16 for the new checklist guidance. Let active tasks finish before restarting a shared service running the old CLI.

## 0.2.34

- Workers can search and fetch the web and call shared MCP servers when those tools are enabled in the main session. Each Worker keeps its own downloads; stopping one Worker leaves its siblings’ connections intact. Controller-private MCP servers and uncommitted project skills are not inherited. To share a project skill, commit it locally before dispatching the Worker; no push is needed.
- For managed models that declare an input limit, Tomcat leaves 10% of the input ceiling (up to 32,000 tokens) as headroom before compaction instead of subtracting an output allowance again. Models without a declared input limit keep the previous behavior. For Magpie, update to a plugin that writes `max_input_tokens` and resync the catalog to use the new budget.
- Platform-specific packages bundle CLI 0.2.15. If you use the pure extension, update your external CLI to 0.2.15. Let active tasks finish before restarting a shared service still running the old CLI.

## 0.2.33

- Open a Worker conversation to see its own checklist and active shell commands in a read-only dock. After the Worker finishes, you can reopen its saved checklist. Its completion evidence stays with the checklist items; the private working draft is not included in these updates.
- Workers assigned to a plan keep the original plan when their conversation is compacted or resumed. A standalone Worker follows its own task brief. **Build** does not automatically dispatch Workers.
- Worker, Explorer, and Plan Reviewer conversations show the model used for that run and its reasoning level when applicable. Workers follow the main conversation’s reasoning level by default; choose a different level under **Settings → Subagents** for future Worker runs.
- Platform-specific packages bundle CLI 0.2.14. If you use the pure extension, update your external CLI to 0.2.14. Let active tasks finish before restarting a shared service still running the old CLI.

## 0.2.31

- Choose a model in Magpie for new Tomcat conversations. With the Magpie Agent plugin installed, pick a model under **Agents → Tomcat AI Agent** and start a new session in VS Code or the CLI. No separate Tomcat model setup, API key entry, or Settings refresh is needed. Disconnecting restores your previous default for new sessions without changing existing conversations.
- **Settings → Models** marks Magpie’s catalog as externally managed and keeps it read-only. `tomcat doctor` recognizes externally supplied keys, and `tomcat init` does not prompt for them.
- Reopen Tomcat plan previews and Settings after a VS Code extension host restart. Settings returns to its original editor group.
- Platform-specific packages bundle CLI 0.2.12. If you use the pure extension, update your external CLI to 0.2.12. Let active tasks finish before restarting a shared service that is still running the old CLI. See the [Magpie Agent guide](https://github.com/teisun/tomcat-agent/tree/ext-v0.2.31/tomcat-magpie-plugin) for local installation and same-machine gateway requirements.

## 0.2.30

- In subagent model settings, **Inherit main conversation model** is now the main label of a searchable option. Selecting it still clears the role’s model override.
- Refine the look of settings fields and model pickers. When a link opens a subagent settings section, the title indicates keyboard focus instead of outlining the whole section.
- Platform-specific packages bundle CLI 0.2.11. This CLI patch has no functional changes. If you use the pure extension, update your external CLI to 0.2.11. Let active tasks finish before restarting the shared service.

## 0.2.29

- The plan’s **Build** button stays readable while disabled: a spinner marks a running plan and a checkmark marks a completed one. The spinner stays still if you prefer reduced motion. Build and Resume work as before.
- Platform-specific packages bundle CLI 0.2.10. This CLI patch has no functional changes. If you use the pure extension, update your external CLI to 0.2.10. Let active tasks finish before restarting the shared service.

## 0.2.28

- Keep a plan tab open across a reconnect or an edit and resend in chat. **Add to Tomcat Chat** puts the selected lines in the current session’s draft without sending them. If the sidebar is still loading, Tomcat won’t add the selection to an old draft.
- **Resume** no longer queues a disconnected click for later. If the session is busy, Tomcat tells you to try again; if deletion starts during confirmation, it won’t switch models or start the plan.
- Subagents can do other work while a shell command runs. They wait for their own background commands before reporting completion, without spending model turns on the wait. The subagent view shows when one is waiting; stopping it also cleans up its shell processes.
- Platform-specific packages bundle CLI 0.2.9. If you use the pure extension, update your external CLI to 0.2.9. Let active tasks finish before restarting the shared service to use the new executable.

## 0.2.27

- Long conversations use less extension memory. Switching back opens the latest page; scroll up to load earlier messages. New activity no longer replaces the page you are reading while you are scrolled up. Your saved history is unchanged.
- Fix the conversation going blank if a background task finishes just as you switch to it. If a history refresh fails, you can retry loading earlier messages without switching away and back.
- For integrations that read tool output, use `tool_execution_end.result`: `turn_end` no longer sends a second copy in `toolResults`. Updating a turn title no longer rewrites the saved conversation.
- Platform-specific packages bundle CLI 0.2.8. If you use the pure extension, update your external CLI to 0.2.8. Let active tasks finish before restarting the shared service to use the new executable.

## 0.2.26

- Run coding Workers in separate Git worktrees, follow or resume them from the main conversation, and choose a dedicated Worker model. This release includes the changes listed under 0.2.25, which was not published.
- Fix a Worker slot briefly appearing busy after its Worker finished when another process still held a copy of the lock handle. The next Worker can reuse that slot immediately.
- Platform-specific packages bundle CLI 0.2.7. If you use the pure extension, update your external CLI to 0.2.7. Let active tasks finish before restarting the shared service to pick up the new executable.

## 0.2.25

- Ask Tomcat to split implementation across Workers. Each Worker develops, tests and commits on its own Git branch and worktree. The main agent reviews and integrates the results. **Build** still starts the saved plan without automatically dispatching Workers.
- Follow Workers in the **Subagents** dock, stop one without stopping its siblings, or ask the main agent to resume it. Set a separate Worker model under **Settings → Subagents**. Queued messages stay queued when a Worker report arrives first.
- Scroll up to read earlier messages in the main or child conversation. If there is too little history to scroll, use **Load earlier messages**. For questions with timed recommendations, cancel automatic selection to keep the question open and answer it yourself.
- File search can use VS Code's bundled `rg` when it is not on your PATH. Searches in Worker worktrees respect the source repository's denied paths, including when `rg` is unavailable.
- Choose the Gemini 4 Carbon and Neon presets with `GEMINI_API_KEY`. Carbon supports reasoning effort up to `high`; Neon also supports `xhigh`.
- Platform-specific packages bundle CLI 0.2.6. For the pure extension, update your external CLI to 0.2.6. Let active tasks finish before restarting a shared service to pick up the new executable; restarting stops its tasks.

## 0.2.22

- Run read-only Explorer investigations in parallel. Background investigations report back automatically, so the main conversation can continue without polling. Reports are delivered in full, and late reports cannot reopen a stopped turn even if cleanup times out.
- Follow a child conversation live from its dispatch card or the **Subagents** dock. The view is read-only, and returning to the main conversation preserves your draft. The controller can stop an individual investigation without stopping the rest of its batch.
- Choose separate models for **Explorer** and **Plan Reviewer** under **Settings → Subagents**, or let each inherit the main conversation's model. Changes apply to new tasks, not ones already running.
- Fix terminal input on Linux stalling after the first character when a whole line arrives at once. Preflight notices still appear on stderr.
- Platform-specific packages bundle CLI 0.2.3. If you use the pure extension, update your external CLI to 0.2.3. Let active tasks finish before restarting an already running shared service to pick up the new executable; restarting stops all its tasks.

## 0.2.21

- This release carries the changes prepared for 0.2.20, which was not published: long conversations show **Compacting context** only when the next request must wait. Prompts and background notifications keep their saved order. See the entries below for web search settings, session Todos, plan recovery, image previews and the search plugin migration since 0.2.16.
- Platform-specific packages bundle CLI 0.2.2. If you use the pure extension, update your external CLI to 0.2.2. Let active tasks finish before restarting a shared service to pick up the new executable.

## 0.2.20

- Long conversations no longer wait for a background summary when the next request fits. If compaction is necessary, Tomcat reuses an available summary before starting another. The progress row shows **Compacting context** only while the turn is waiting on compaction; Stop ends that turn without discarding a background summary in progress.
- Keep prompts and background-task notifications in their saved order when sending or summarizing a conversation. When a summary request is too large, automatic compaction and `/compact` omit tool results from that request without removing them from the saved conversation.
- Since the last published extension (0.2.16), this release also includes the web search settings, session Todos, plan recovery and image preview fixes described under 0.2.19. In **Settings → Tools → Web Search**, failed providers fall through in your chosen order. OpenAI search uses `OPENAI_API_KEY`; if a model at a different address uses that key name, give the model its own key name in **Models**.
- For custom REST search plugins, declare the receiving HTTPS host and a named secret, and use `{{secret:NAME}}` in the request header instead of `{{host_key}}`.
- Platform-specific packages bundle CLI 0.2.2. For the pure extension, update your external CLI to 0.2.2. An already running shared service keeps its old executable: let active tasks finish before restarting it, because a restart stops them all.

## 0.2.19

Includes the changes prepared in 0.2.17 and 0.2.18.

- Manage web search providers, order and keys in Tomcat Settings → Tools. Built-in DeepSeek and OpenAI search backends are available alongside the existing providers. The shared service makes built-in search plugins available without a separate `tomcat init`.
- Save session Todos with a title, Markdown notes and completion evidence. Keep the completed plan attached to its session, and restore the same plan after a restart. Context summaries no longer list a completed plan's checklist; they show the session's Todos only if the Todos file is newer than that plan.
- Fix blank image thumbnails in the shared service. If a thumbnail cannot be shown, display “Preview unavailable” and still let users open the original when available.
- Simplify the Tools settings page and remove unwanted scrollbars without breaking keyboard access, scrolling or text wrapping.
- Bundle CLI 0.2.1 in platform-specific packages. Pure-extension users must update their external CLI to receive the service fixes. Updating the executable does not update a running shared service; check active tasks before explicitly restarting it, because restarting stops all of them.

## 0.2.16

- Refine built-in plan-writing guidance: favor diagrams with concise, plain-language explanations, keep over-design checks and reasoning internal, and limit each key-decisions section to one six-column table. Optional UI mockups remain supported.
- Simplify plan-review guidance and align review findings as `issues` or `suggestion`; retain risk checks for acceptance criteria, dependencies, todo size, execution readiness and over-design.
- Bundle CLI 0.1.98 in platform-specific packages. Pure-extension users must update their external CLI to receive the planning and review guidance changes. Updating the executable does not update a running shared service; check active tasks before explicitly restarting it, because restarting stops all of them.

## 0.2.15

Includes the changes prepared for the unpublished extension versions since 0.2.9, including 0.2.13 and 0.2.14.

- Add the native Google Gemini protocol (`google-gemini`) and Google provider preset. Preserve ordered response parts and thought signatures for same-route conversation replay; when Gemini rejects a thought signature, retry that request once using visible history without rewriting the saved transcript.
- Allow shared input on same-project ACP sessions: queue, steer, stop and prepare attachments while another host runs, then take control when idle. Show the current host name, retain eligible error-recovery actions, and keep older servers read-only. Ordinary ACP continuation prompts now appear live in the open VS Code transcript without duplicating messages or changing drafts; history-window rebuild behavior is unchanged.
- Support per-session reasoning effort through ACP, independently of the model default. Refresh the VS Code session and plan preview from the current session's model and effective effort when work starts. Default clears the session override rather than disabling reasoning. Multica hosts need the matching adapter integration to send this setting.
- Bundle CLI 0.1.97 in platform-specific packages. CLI and extension must both include these changes; pure-extension users must update their external CLI. Updating the executable does not update a running shared service; check active tasks before explicitly restarting it, because restarting stops all of them.

## 0.2.14

- Fix ordinary ACP continuation prompts missing from the open VS Code transcript: publish saved user input through the existing event stream and display it once by message ID, without reloading history or changing drafts. CLI and extension must both include this fix; history-window rebuild behavior is unchanged.
- Bundle CLI 0.1.96 in platform-specific packages. Use this release instead of the same-version 0.2.13 ACP live-prompt rebuild. Updating the executable does not update a running shared service; check active tasks before explicitly restarting it, because restarting stops all of them.

## 0.2.13

- Allow shared input on same-project ACP sessions: queue, steer, stop and prepare attachments while another host runs; idle writes take control. Show the current host name when busy; old servers stay read-only.
- Reuse the existing recoverable-error actions and five-minute countdown for eligible failures from other clients; a new turn cancels recovery. Deletion never takes control.
- Attach English network diagnostics only to ACP transport interruptions, and classify in-stream OpenAI-compatible provider errors (auth, quota, …) as themselves instead of network disconnects.
- Bundle CLI 0.1.95 in platform-specific packages. Pure-extension users need a matching external CLI for shared session input. Updating the executable does not update a running shared service; check active tasks before explicitly restarting it, because restarting stops all of them.

## 0.2.9

- Simplify built-in plan-writing guidance: give each issue or requirement its own top-level section, remove redundant wrapper sections, and keep chapter titles and table headers in the plan's language. The runtime-managed `Goal`, `Plan` and `Todos Board` headings remain in English. Plans may use ASCII or Mermaid diagrams, with shorter, more direct explanations.
- Bundle CLI 0.1.91 in platform-specific packages. Pure-extension users must update their external CLI to receive the planning-guidance changes. Updating the CLI file does not update a running shared service; check its active tasks before explicitly restarting it, because restarting stops all of them.

## 0.2.8

Includes the changes prepared for the unpublished 0.2.4–0.2.7 extension versions.

- Use one standard CLI for VS Code, Multica and terminals: every activation of a platform package installs or aligns `~/.local/bin/tomcat` (`tomcat.exe` on Windows) with its bundled program and ensures the user PATH. This can replace a newer or same-version standalone or development build, and there is no switch to turn it off; to keep using a development build, leave it in its build directory and set `tomcat.path` (VS Code) or `MULTICA_TOMCAT_PATH` (Multica). Installation does not configure models, copy credentials or restart running services. Open a new terminal or application after PATH changes; `tomcat self-install --add-to-path` performs the same step manually.
- Change executable selection: an explicitly configured, non-default `tomcat.path` still wins, and an invalid override now reports an error instead of switching sources. Otherwise the user-level entry is used; if it is absent, existing PATH, login-shell and common-location discovery remain. The bundled file is no longer a runtime fallback, and pure-extension installs skip automatic installation and still need an installed CLI.
- Automatic PATH maintenance now removes only lines that Tomcat marked as its own, preserving unmarked PATH entries that point to Tomcat build directories.
- Add **View Logs** below the version information in Tomcat Settings → General. It opens the Tomcat Output channel, including `[cli-install]` steps and exit codes, even while installation is pending or the CLI or service is unavailable.
- Retry transient model request failures up to 10 attempts by default in every session mode and for sub-agents, with backoff capped at 30 seconds and honoring `Retry-After`. Explicitly saved retry budgets stay in effect; non-transient failures keep the previous four-attempt limit. While retrying, the progress row shows the current request attempt.
- Fix Retry and Resume disappearing from error cards in long sessions whose history is loaded in pages.
- Add `tomcat acp` options `--mode`, `--plan-review`, `--question-policy` and `--plan-start`, so Paperclip/Multica hosts can set the starting mode, plan review, ordinary question answers and plan-start confirmation through their existing custom arguments, and hand a plan from planning to development by its original plan ID instead of copying it. Automatic answers never grant development or tool permissions, and a review skipped by policy is labeled as not independently reviewed. Planning sessions may run host-assigned delivery commands, such as uploading the saved plan, under normal permissions without gaining permission to implement, install, commit or publish.
- Let VS Code observers of a Paperclip/Multica session in the same project answer its pending question. Observers still cannot send tasks, stop execution or approve tools; the shared service accepts only one answer, and Skip in an observer view skips the questions without cancelling the host's task.
- Add `tomcat serve models`, which lists the shared service's saved model catalog as JSON without starting or connecting to the service. Models without saved credentials are hidden, catalog errors are reported explicitly, and unrelated model settings in the caller's environment no longer block discovery.
- Root command help now points to ACP, and `tomcat acp --help` explains its stdio usage, options and the permission limits of automatic policies in English and Chinese.
- Fix plan review failing before it starts with providers that limit prompt cache keys to 64 characters. Overlong keys are replaced with a stable hash; session identity is unchanged.
- Save plans as written: the plan saver no longer reorders sections or trims code fences, whitespace, valid headings or first-line Markdown indentation. Plan previews style all six heading levels distinctly, and built-in plan-writing and review guidance is clarified.
- Fix an intermittent "session in use" error right after a session was released while another command or MCP process was being started.
- Bundle CLI 0.1.90 in platform-specific packages. Pure-extension users must update their external CLI to receive these changes. Updating the CLI file does not update a running shared service; check its active tasks before explicitly restarting it, because restarting stops all of them.

## 0.2.3

- Fix a shared-service startup race after concurrent launches: wait for losing startup children to exit before reporting success, so a late child from a completed start request cannot bring the service back after an explicit stop. Keep startup time limits, instance checks, locking and confirmed task cleanup unchanged.
- Bundle CLI 0.1.85 in platform-specific packages. Pure-extension users must update their external CLI to receive the startup fix. To upgrade an already-running shared service, check its active tasks before explicitly restarting it; restarting stops all of them.

## 0.2.2

Includes the changes prepared for the unpublished 0.2.1 extension release.

- Guide empty VS Code windows to open a project folder instead of reporting a session or connection failure. Keep Settings available and show the shared service as connected while a project folder is required.
- Create the default Playwright MCP configuration on normal startup without requiring `tomcat init`, while preserving every existing `mcp.json`, including empty, invalid and customized files. Playwright requires Node.js 20+, `npx` on the service's PATH and a usable browser; browsers are not installed automatically. Deleting the whole configuration file restores the default on the next startup; disable the source in Settings to keep it off.
- Make connector Reload reread configuration from disk, reconnect the selected source and start other sources changed or added in the same edit, while keeping unchanged healthy connections. Invalid JSON and removed or disabled targets now return explicit errors; an accepted reload request does not yet mean the source is ready.
- Give actionable MCP startup errors for missing programs, permission failures and processes exiting before initialization. Report JSON error category, line and column without echoing sensitive configuration values. After changing PATH, explicitly restart the shared service; Reload does not refresh its environment, and restarting stops all active tasks.
- Refresh the model connection on the next Retry, Resume or new message after a final local connection failure, so a running service can pick up current proxy settings after a proxy or VPN change. Preserve history, tool results and existing retry limits; HTTP errors such as 401, 429 and 503 do not trigger this refresh.
- Clarify built-in plan-writing guidance with separate problem and requirement sections, explicit decision tables and test cases.
- Bundle CLI 0.1.84 in platform-specific packages. Pure-extension users must update their external CLI to receive the backend fixes. To use the new CLI with an already-running shared service, explicitly restart it after checking active tasks; restarting stops all of them.

## 0.1.99

Includes the changes prepared for the unpublished 0.1.98 extension release.

- Connect VS Code windows and Paperclip/Multica to one local Tomcat background service instead of starting a private server for each window. Closing a window leaves the service running, but still cancels tasks controlled by that window.
- Shared-service model API keys now come from Tomcat Settings, not environment-variable fallbacks. If your key exists only in shell exports or in a Paperclip/Multica agent's environment settings, save it once in Tomcat Settings after upgrading. Already-saved keys need no migration; terminal chat and legacy stdio keep their existing behavior.
- Shared-service HTTP requests now use saved `llm.proxy` configuration or the operating system proxy, not proxy variables from VS Code windows or ACP hosts. If you relied only on shell exports, configure one of those shared sources. Remote MCP HTTP/OAuth keeps its existing system-proxy scope (not `llm.proxy`); localhost stays direct. Bash/MCP subprocess environments and standalone CLI/legacy stdio behavior are unchanged. Window proxy conversion is available only through the opt-in, isolated VS Code test launcher—not a product mode.
- The folder-level permission approval now saves that folder in Tomcat's workspace permissions across sessions, matching the CLI, instead of granting access only for the current VS Code session.
- Add an explicit shared-service restart command and a restart button when the extension's CLI version differs from the running service. Restarting stops every task on that service; a version mismatch now stops connection retries immediately rather than offering an ineffective retry.
- Fix shared-service restarts on macOS that failed with connection-closed errors during startup. Briefly retry only read-only status checks; do not repeat stop requests, bypass identity checks or accept unconfirmed cleanup.
- Handle both socket and readline handshake errors so a lost connection does not escape as an uncaught extension-host error.
- Build Linux CLI bundles on Ubuntu 22.04 to preserve the native acceptance baseline instead of inheriting newer system-library requirements from a moving build runner.
- Observe Paperclip/Multica sessions read-only through the existing session picker when the window is open on the same project. Other projects remain hidden; for a separate worktree, open that worktree. Closing an observer view does not stop the host's task.
- Recover unresponsive chat panels automatically. Fix request-level retries and add a cancellable five-minute countdown before retrying or resuming eligible failed turns, without switching away from the session you are viewing.
- Preserve read-only observer sessions when the panel is rebuilt, avoid duplicated historical text from late streaming events, and cancel obsolete automatic recovery when restoring a checkpoint.
- Fix attachment selection on Windows and Linux by choosing files or folders before opening the native picker. Preserve complete filesystem paths for references from multi-root workspaces while keeping their displayed labels short.
- Verify the advertised shared-service instance before forwarding the controller's environment. On Windows, probe Git only after command permission approval and bound probe duration.
- Improve built-in planning and review guidance to check execution prerequisites and request foreseeable risk authorization during planning. Avoid redundant confirmation within approved boundaries without weakening tool permissions.
- Install the standalone CLI as an independent copy on macOS and other Unix systems, so cleaning a developer build directory no longer breaks the installed command. Re-run installation to update that copy; building alone no longer updates it.
- Bundle CLI 0.1.83 in platform-specific packages. Pure-extension users must update their external CLI to use the new shared-service protocol and these fixes. If an older background service is still running, use the explicit restart command after checking its active tasks; restarting stops all of them.

## 0.1.96

- Fix configuring relay endpoints that use IP addresses: automatically derived API key environment-variable names starting with a digit now receive a `PROVIDER_` prefix in both Settings and the CLI. Keep strict environment-variable validation, provider labels, model IDs, and key-slot collision numbering unchanged.
- If a numeric-start provider previously used an implicit default key slot, re-save its API key after upgrading or rename the launcher-injected variable to `PROVIDER_<NORMALIZED_PROVIDER>_API_KEY`. Existing valid explicit key slots are unchanged; old default names are not automatically migrated or used as a fallback.
- Bundle CLI 0.1.80 in platform-specific packages. Pure-extension users must update their external CLI to receive the default-key-slot fix.

## 0.1.95

- Publish the Windows x64 support prepared for 0.1.94, with a bundled `tomcat.exe`, background Serve startup without a console window, Windows-aware `@` folder references, and process-tree cleanup for background commands and MCP servers. Install Git for Windows first: commands use Git Bash, never WSL. Windows ARM64 remains unsupported.
- Fix HOME expansion on macOS and other Unix systems so a backslash in a filename is preserved rather than silently pointing to a different file.
- Keep newly written credential files readable by their owner under restrictive Unix `umask` settings while retaining private permissions before any credential bytes are written. Existing credential files are not automatically repaired; Windows private access-list enforcement is unchanged.
- Reduce Git process overhead and polling delays during checkpoint creation when editing or resending earlier messages. On macOS, stopping an already-exited process group no longer reports a spurious permission error.
- Bundle CLI 0.1.79 in platform-specific packages. Pure-extension users must update their external CLI to receive these fixes.

## 0.1.94

- Add Windows x64 (`win32-x64`): the Marketplace, OpenVSX and GitHub packages bundle `tomcat.exe` (CLI 0.1.78). Commands run through Git Bash from Git for Windows, which must be installed; WSL's `bash.exe` is never used. When Git Bash is missing, the command fails with installation instructions instead of falling back.
- Start the Serve process without a console window, and resolve `@` folder references from Windows paths.
- On Windows, a background command still running when the CLI exits is stopped together with its process tree instead of blocking the exit, and processes detached by commands no longer hold the CLI's output pipes open.
- On Windows, MCP stdio servers launched through `npx` (such as the default Playwright server) are stopped with their whole process tree when the CLI exits or the connection closes, so exiting no longer waits for a browser call in progress.
- Show Windows paths in `tomcat init` and `tomcat doctor` with `\` separators only, instead of mixing `/` and `\`.
- On Windows, restrict `.env` and MCP OAuth token files to the current user by replacing their whole access list, so access granted to other accounts earlier is removed as well.
- Windows ARM64 and other platforms remain outside the support claim.

## 0.1.93

- Bring the default-model and utility-model selectors together at the top of Settings. Fix dropdown-arrow clicks and close the selector on Tab or Shift+Tab without disrupting keyboard navigation.
- Fix reopening the wrong session after switching back to an already-open conversation and reloading VS Code. Persist the latest explicit session selection for the current agent/project scope; separate windows still share that scope's saved selection.
- Close the session picker after choosing a session, including the current one, or when focus leaves the chat Webview. Return focus to the trigger after a selection without stealing focus on outside clicks. Keep pinning, list expansion and delete-confirmation operations open for continuous management.
- Bundle CLI 0.1.77 in platform-specific packages. Pure-extension users need to update their external CLI to receive the session-restore fix.

## 0.1.92

- Organize Settings into provider cards with one card per API key slot. Add **Connect provider**, remote model discovery, per-model protocol selection, and provider-level key replacement and deletion. Select the first configured model as the default only when no default is already set.
- Add a configurable utility model for session titles, turn titles and command descriptions. Refresh the built-in model catalog while preserving existing user model entries.
- Simplify model speed choices to Standard and Fast, including Anthropic Fast requests where supported. Read saved Ultrafast preferences as Standard without rewriting the user's files.
- Start or resume saved plans from an explicit implementation request, with confirmation in PLAN mode. Allow necessary questions during execution and continue the same turn after an answer; preserve the active plan binding while working with other plans.
- Keep permission-denied writes labelled as failed after history reload. Show older records without a stored outcome neutrally instead of claiming a file was created; this fixes the denied-write presentation issue documented in 0.1.90 for newly recorded results.
- Give selected question answers a distinct highlight, separate from hover, including high-contrast themes.
- Keep the session picker open during pin/unpin, list expansion and delete-confirmation operations.
- Bundle CLI 0.1.76 with a leaner built-in skill payload that excludes development dependencies. Unknown or removed configuration keys now produce a startup warning instead of blocking connection; invalid values for supported keys still fail validation.
- Publish platform-specific bundles to VS Code Marketplace for macOS Apple Silicon, macOS Intel and Linux x64, while retaining a CLI-free VSIX on GitHub.

## 0.1.90

- Keep Serve, history and Settings available without model credentials. Guide first-time users in the chat panel and enable sending after configuring a model, without a terminal initialization flow or Serve restart.
- Add default-model indicators and shortcuts, preserve form input on partial saves, and show concise inline connection errors with retry. Bundle CLI 0.1.74, including compaction fallback to the current main model.
- Publish this version to GitHub only. Marketplace publishing is independent and requires explicit opt-in after its OIDC configuration is ready; a GitHub release does not imply a Marketplace update.
- The release owner explicitly retained the known CLI 0.1.74 presentation issue: permission-refused writes may display Created after history reload even though no file was created. Native acceptance must still prove actual denial and file absence; the exception does not cover missing history status or future CLI versions.

## 0.1.89

- Change the extension display name from Tomcat to Tomcat AI Agent after Marketplace rejected the original display name as taken. Keep the extension ID `tomcat-agent.tomcat-vscode-ext`, commands, settings and Agent Box branding unchanged.
- Keep CLI 0.1.73 and the previously disclosed denied-write history-label limitation unchanged. Prepare new packages without replacing the published GitHub 0.1.88 assets; Marketplace availability remains subject to upload validation.

## 0.1.88

- Correct the minimum VS Code version to 1.106.0, where Secondary Side Bar view containers are supported by the stable extension API; older VS Code versions must be upgraded.
- Open the lowercase README shipped by vsce in the existing guide action, while retaining source-checkout support and reporting file-access failures.
- Prepare the extension's Marketplace identity as `tomcat-agent.tomcat-vscode-ext`; align installed-extension tests with the publisher.
- Update English and Chinese installation instructions, screenshot/documentation links, and model-service cost/data guidance. Retain GitHub VSIX downloads for offline installation.
- Keep the bundled Tomcat CLI pinned to 0.1.73. Marketplace targets are darwin-arm64, darwin-x64 and linux-x64; the pure extension remains a GitHub download, not a universal Marketplace fallback.
- Known issue retained with bundled CLI 0.1.73: permission-refused writes can be incorrectly labelled Created after history reload. The write remains refused and the file is not created. The release owner deferred this presentation repair; native acceptance reports it explicitly rather than claiming it was fixed.

## 0.1.87

- Pin or delete chats in the session picker, choose English or Simplified Chinese in **Settings → General**, and track tasks and changed files in the **Todos / Files** panel.
- Answer pending questions above the composer. After saving a plan, choose whether to run a review or open it immediately.
- Platform-specific packages bundle CLI 0.1.73.

## 0.1.16

- Platform-specific packages bundle CLI 0.1.13, which shortens the built-in instructions and tool descriptions sent with model requests.

## 0.1.15

- Preview `.plan.md` files in VS Code, send selected lines to chat, and start a build from the preview.
- Use **Restore Checkpoint** in the transcript to return workspace files to a checkpoint from the current session. Tomcat rejects checkpoints from other sessions.
- Platform-specific packages bundle CLI 0.1.12.

## 0.1.14

- Fix the newly sent prompt drifting back down instead of staying pinned to the top ("reveal-to-top") in the real webview. The true trigger was a viewport-height change: when `busy` flips true the composer grows, so the stream container's `clientHeight` increases mid-reveal. The reveal spacer was sized for the old (smaller) viewport and never recomputed, so the scroll clamped to the bottom and the resulting scroll event flipped the mode into bottom-follow — abandoning the pin. The reveal now survives `clientHeight` changes: the `ResizeObserver` re-pins (recomputing/growing the spacer) on any viewport resize while revealing, and a resize-induced clamp to the bottom re-pins instead of falling into bottom-follow as long as the latest turn still fits. This path was invisible to jsdom tests, which mock `clientHeight` as a constant; new regression tests drive a changing viewport height.

## 0.1.13

- Fix the newly sent prompt not scrolling to the top of the transcript ("reveal-to-top") in the real webview. The reveal trigger and the session-reset handler previously lived in two `useLayoutEffect`s that shared the same tracking ref, so a `resetKey` change landing in the same commit as a new user message could silently eat the reveal — a timing race invisible to jsdom unit tests. Both are now merged into a single deterministic effect keyed on `resetKey / latestUserMessageId / oldestItemKey / userMessageCount`, so a session load/switch is authoritative (lands at the bottom) while an in-conversation send always reveals to the top.

## 0.1.11

- Type `@` in the composer to search for files and folders and add them to your message.
- Inspect edits inline in the transcript or open **View diff** for a side-by-side comparison in VS Code.
- Platform-specific packages bundle CLI 0.1.11.

## 0.1.5

- Fix **Add Model** official presets after `tomcat init`: seeded factory models now stay classified as built-in by the embedded preset list instead of being misread as user-only, so the official `Provider` picker is populated again in both the GUI and CLI `source` output.
- Replace the add-model segmented control with accessible tabs, default the empty-preset case to `Relay / custom endpoint`, show a reason beside disabled saves, and keep official edit backfill working even when a saved model overrides `base_url`.
- Seeded official models that live in `models.toml` now hide the GUI `Delete` button because they are correctly marked as built-in again; deleting those file-backed overrides still falls back to the factory preset behavior underneath.
- Change relay `thinking_format = Auto` to follow the selected API wire instead of guessing from `model_name`; older user-defined models without an explicit thinking format now use the wire-native encoding, with no migration required.

## 0.1.4

- Add the in-product **Add Models** flow: the composer model picker can open a dedicated settings center, and the extension now contributes `Tomcat: Open Settings`.
- Add model-management support across `tomcat serve --stdio`, the VS Code host, and the React webviews, including secure API key writes that stay in `.env` instead of being echoed back to the UI.
- Expand the built-in preset catalog and add Anthropic Messages support so OpenAI, DeepSeek, MiMo, GLM, Kimi, and Claude Opus presets can be configured from the same model-management surface.

## 0.1.3

- Refresh the README install examples and release filenames for the `0.1.3` VSIX line.
- Add bilingual extension documentation links so GitHub and bundled VSIX users can switch between English and Simplified Chinese.
- Clarify that the primary entry point is Tomcat Agent Box in the VS Code sidebar.

## 0.1.2

- Add platform-specific bundled VSIX packages that include the matching Tomcat CLI.
- Keep a pure extension VSIX for users who already have the CLI on their PATH.
- Improve first-run setup guidance so VS Code can guide users into `tomcat init`.
- Accept one known release risk: the Intel macOS (`darwin-x64`) bundle is cross-built in CI but not executed on an Intel mac during CI, so a manual Intel Mac spot-check is still recommended before broad rollout.
