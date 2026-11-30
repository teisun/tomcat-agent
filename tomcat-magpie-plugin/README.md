# Tomcat AI Agent for Magpie

[中文](README.zh.md) · This is an **Agent** for Magpie, not a Tomcat plugin or a provider. It has no dependencies, install hook, proxy, watcher or account login. Local distribution only: no npm release or marketplace listing is implied.

## Connect and leave

1. Use a Tomcat CLI and extension built with this change. The stock 0.2.11 CLI supports manual routing but not `models.d`. Magpie's two-file `startup` contract requires **0.1.3008+**; tested with official **0.1.5183 on macOS 26.3.1 x86_64**, Tomcat CLI 0.2.11 (this change), extension 0.2.30 and VS Code 1.147.0.
2. Start Tomcat once (CLI **or** VS Code) so `~/.tomcat` exists. A same-named executable on PATH is not evidence of installation. Keep the plugin directory in place and run `magpie plugin add ./tomcat-magpie-plugin` from the repository root. Check it is enabled under Plugins. Installing it does not connect it.
3. Open **Agents → Tomcat AI Agent** and select a gateway model. The equivalent command is `magpie tomcat <gateway-model-id>` (do not add the local `magpie/` prefix). The plugin gives Tomcat the full catalog, including routing groups, and Magpie sets `llm.default_model`. No edits to `models.toml` or `assets/.env` are needed.
4. Start a new CLI conversation following the default. A running Serve rereads the default and catalog on `list_models`. Reopen **Tomcat Settings → Models** to request a refresh; `tomcat serve models` only inspects saved configuration offline. Opening a chat tab is not a refresh guarantee. Never restart a service with active tasks to switch models.
5. Choose the Agent's default/disconnect option (`magpie tomcat default`), or turn off/remove the plugin in Plugins. In the CLI use `magpie plugin off <installed-spec>` / `magpie plugin rm <installed-spec>` (spec from `magpie plugins`). Magpie owns restoration, not a Tomcat cleanup job. A user pick outside `magpie/` is kept. If you changed to another managed model inside Tomcat, restoration of the previous default is by value, not necessarily identical TOML formatting. Refresh again.

**Scope:** same-machine loopback only. Magpie can write a LAN credential into a 0644 file; do not use this setup for LAN, WSL or remote gateways. `TOMCAT__LLM__DEFAULT_MODEL` still overrides the file. Explicit session/utility/vision/compaction/role choices are not rewritten. If they reference a removed entry, choose a different model; disconnect does not erase those settings. A custom `storage.work_dir` is not automatically supported: keep the default or, after inspecting both directories, link `<work_dir>/models.d` to `~/.tomcat/models.d` without replacing existing data.

## What is written

Only Magpie writes `~/.tomcat/models.d/magpie.json` and the startup key. For example (credential redacted):

```json
{"provider":"magpie","api":"openai","base_url":"http://127.0.0.1:3425/v1","api_key":"[redacted]","models":[{"id":"magpie/fixture-a/vendor/alpha","model_name":"fixture-a/vendor/alpha"}]}
```

An empty `{}` after disconnect contributes no entries. For any external producer Tomcat reads sorted `<work_dir>/models.d/*.json` after built-ins and `models.toml`; duplicates lose, malformed fragments/rows produce diagnostics, and keys stay out of model views. Do not put connection fields in individual rows. `model_name` is the **gateway ID**, not the provider's final wire name. A model's upstream must support streaming/tools for those features to work.

## Manual alternative (stock Tomcat)

Read the full ID from **your** gateway's `/v1/models` and substitute it and the loopback port below. Keep the local ID outside `magpie/`:

```sh
tomcat model add magpie-manual-demo --api openai --provider magpie --model-name fixture-a/vendor/alpha --base-url http://127.0.0.1:3425/v1 --api-key-env MAGPIE_API_KEY
tomcat model key set magpie magpie-tomcat
```

In an interactive conversation use `/model use magpie-manual-demo`. `magpie-tomcat` is an attribution tag accepted by the loopback gateway, not an account secret. In the original-CLI baseline, Magpie Usage recorded `tomcat` requesting `fixture-a/vendor/alpha`; the upstream received `vendor/alpha` at `/v1/chat/completions`, including the second streaming request with a tool result. This does not, by itself, verify plugin discovery or an installed VS Code extension.

## Review and test

`node --test` and `npm pack --dry-run` in this directory need no dependencies. The source checkout contains `tomcat-magpie-plugin/ACCEPTANCE.md` (reproduction steps) and `tomcat-magpie-plugin/community/` (proposed registry entry). Publishing, community review and upstream built-in support are separate decisions.
