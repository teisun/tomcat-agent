# Tomcat AI Agent for Magpie

[中文](README.zh.md) · This is an **Agent** for Magpie, not a Tomcat plugin or a provider. It has no dependencies, install hook, proxy, watcher or account login. The repository copy can be installed locally; this does not require a marketplace listing.

## Install, connect, and disconnect

1. Use **Tomcat CLI 0.2.12 or later** and, for VS Code, **Tomcat extension 0.2.31 or later**. Magpie's two-file `startup` contract requires **Magpie 0.1.3008 or later**. The integration was tested before release on macOS 26.3.1 x86_64 with Magpie 0.1.5183 and VS Code 1.147.0. For older Tomcat versions without `models.d` support, see the manual alternative below.
2. Start Tomcat once (CLI **or** VS Code) so `~/.tomcat` exists. An executable on PATH alone will not make the agent appear. Choose one way to install:
   - **Browser (npm)**: Paste `magpie://plugin?name=tomcat-magpie-agent` into the address bar, allow the browser to open Magpie, then click **Install** on the plugin details page. The link does not install the plugin automatically.
   - **Terminal (npm)**: Run `magpie plugin add tomcat-magpie-agent`.
   - **Local checkout**: Run `magpie plugin add ./tomcat-magpie-plugin` from the repository root and keep the plugin directory in place.

   Check that the plugin is enabled under **Plugins**. Installing it does not change Tomcat's default model.
3. Open **Agents → Tomcat AI Agent** and select a gateway model. The equivalent command is `magpie tomcat <gateway-model-id>` (do not add the local `magpie/` prefix). The plugin gives Tomcat the full catalog, including routing groups, and Magpie sets `llm.default_model`. No edits to `models.toml` or `assets/.env` are needed.
4. Start a new Tomcat conversation in the CLI or VS Code to use the selected model. In VS Code, use **New Session**; no Settings refresh or service restart is needed.
5. Choose the Agent's default/disconnect option (`magpie tomcat default`), or turn off/remove the plugin in Plugins. In the CLI use `magpie plugin off <installed-spec>` / `magpie plugin rm <installed-spec>` (spec from `magpie plugins`). Magpie owns restoration, not a Tomcat cleanup job. A user pick outside `magpie/` is kept. If you changed to another managed model inside Tomcat, restoration of the previous default is by value, not necessarily identical TOML formatting. Start a new conversation to use the restored default.

**Scope:** same-machine loopback only. Magpie can write a LAN credential into a 0644 file; do not use this setup for LAN, WSL or remote gateways. `TOMCAT__LLM__DEFAULT_MODEL` still overrides the file. Explicit session/utility/vision/compaction/role choices are not rewritten. If they reference a removed entry, choose a different model; disconnect does not erase those settings. A custom `storage.work_dir` is not automatically supported: keep the default or, after inspecting both directories, link `<work_dir>/models.d` to `~/.tomcat/models.d` without replacing existing data.

## What is written

Only Magpie writes `~/.tomcat/models.d/magpie.json` and the startup key. For example (credential redacted):

```json
{"provider":"magpie","api":"openai","base_url":"http://127.0.0.1:3425/v1","api_key":"[redacted]","models":[{"id":"magpie/fixture-a/vendor/alpha","model_name":"fixture-a/vendor/alpha"}]}
```

An empty `{}` after disconnect contributes no entries and produces no warning. For any external producer Tomcat reads sorted `<work_dir>/models.d/*.json` after built-ins and `models.toml`; duplicates lose, malformed fragments/rows produce diagnostics, and keys stay out of model views. Do not put connection fields in individual rows. `model_name` is the **gateway ID**, not the provider's final wire name. A model's upstream must support streaming/tools for those features to work.

For every positive, valid Magpie context size the plugin writes both `context_window` and `max_input_tokens`; a known output limit remains separate. Tomcat versions that recognize the new field leave 10% of the input ceiling (up to 32,000 tokens) as headroom instead of subtracting the global output reserve. A 300K entry thus has a 270K local input budget, not a guarantee the upstream accepts every request of that size. Older Tomcat versions ignore the field; older plugins and rows without a size keep the previous behavior. Both components must be updated and the catalog resynced for the new budget to apply.

## Manual alternative (stock Tomcat)

Read the full ID from **your** gateway's `/v1/models` and substitute it and the loopback port below. Keep the local ID outside `magpie/`:

```sh
tomcat model add magpie-manual-demo --api openai --provider magpie --model-name fixture-a/vendor/alpha --base-url http://127.0.0.1:3425/v1 --api-key-env MAGPIE_API_KEY
tomcat model key set magpie magpie-tomcat
```

In an interactive conversation use `/model use magpie-manual-demo`. `magpie-tomcat` is an attribution tag accepted by the loopback gateway, not an account secret. In the original-CLI baseline, Magpie Usage recorded `tomcat` requesting `fixture-a/vendor/alpha`; the upstream received `vendor/alpha` at `/v1/chat/completions`, including the second streaming request with a tool result. This does not, by itself, verify plugin discovery or an installed VS Code extension.

## Review and test

`node --test` and `npm pack --dry-run` in this directory need no dependencies. The source checkout contains `tomcat-magpie-plugin/ACCEPTANCE.md` (reproduction steps) and `tomcat-magpie-plugin/community/` (proposed registry entry). Publishing, community review and upstream built-in support are separate decisions.
