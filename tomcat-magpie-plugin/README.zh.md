# Magpie 的 Tomcat AI Agent 插件

[English](README.md)。这是装在 Magpie 里的 **Agent**，不是 Provider，也不是 Tomcat 插件。不登录账号、不启动代理、没有文件监听或安装钩子。本仓库里的插件可直接本地安装，不依赖市场收录。

## 安装、切换、退出

1. 使用 **Tomcat CLI 0.2.12 或更新版本**；在 VS Code 中使用时，扩展需为 **0.2.31 或更新版本**。两文件 `startup` 声明需要 **Magpie 0.1.3008 或更新版本**。发版前在 macOS 26.3.1 x86_64、Magpie 0.1.5183 和 VS Code 1.147.0 验收。不支持 `models.d` 的旧版 Tomcat 可参考下方手配示例。
2. 先启动一次 Tomcat CLI 或 VS Code 扩展以生成 `~/.tomcat`。仅 PATH 有同名程序不会出现卡片。任选一种安装方式：
   - **浏览器（npm）**：在地址栏粘贴 `magpie://plugin?name=tomcat-magpie-agent`，允许浏览器打开 Magpie，然后在插件详情页点 **Install**。链接不会自动安装。
   - **终端（npm）**：运行 `magpie plugin add tomcat-magpie-agent`。
   - **本地源码**：在仓库根目录运行 `magpie plugin add ./tomcat-magpie-plugin`，并保留插件目录。

   在 **Plugins** 确认插件已启用。仅安装不会切换 Tomcat 的默认模型。
3. 在 **Agents → Tomcat AI Agent** 选模型，或运行 `magpie tomcat <网关完整模型ID>`（不加本地 `magpie/` 前缀）。Magpie 将全量模型写入 `~/.tomcat/models.d/magpie.json`，并将 `llm.default_model` 写入原 `tomcat.config.toml`；不动用户 `models.toml` 和 `assets/.env`。
4. 在 CLI 或 VS Code **新建 Tomcat 会话**即可使用所选模型，无需打开设置页刷新或重启服务。
5. 在 Agents 断开（`magpie tomcat default`），或在 Plugins 禁用/移除（`magpie plugin off <已安装条目>` / `magpie plugin rm <已安装条目>`，名称见 `magpie plugins`）。新建会话即可使用恢复的默认模型。Magpie 暂存、还原默认值，清单只剩 `{}`；Tomcat 不参与备份。若在 Tomcat 内改选自己的模型，会保留该选择；改选其它受管模型后，恢复原值但不保证 TOML 排版相同。

**范围与排错：**仅同机回环。LAN 下 Magpie 可能将共享密钥写进 0644 文件，勿用于跨机/WSL。`TOMCAT__LLM__DEFAULT_MODEL` 仍优先；已固定的会话与标题、视觉、压缩、角色的显式选模不变。断开后若这些引用指向已消失的条目，须手动改选。自定义 `storage.work_dir` 不会自动接入；可用默认目录，或检查已有内容后将 `<work_dir>/models.d` 链接到 `~/.tomcat/models.d`，不要覆盖原文件。

**清单：**Tomcat 在内置、用户条目后按文件名读取 `<work_dir>/models.d/*.json`，重复 ID 以先加载者为准，坏片段/条目只产生诊断；断开后的 `{}` 不添加模型，也不产生警告。每个文件的顶层 `provider/api/base_url/api_key` 供本文件的 `models[]` 共用；不要把连接字段放进单条模型。Key 不会进入模型视图。例（脱敏）：

```json
{"provider":"magpie","api":"openai","base_url":"http://127.0.0.1:3425/v1","api_key":"[redacted]","models":[{"id":"magpie/fixture-a/vendor/alpha","model_name":"fixture-a/vendor/alpha"}]}
```

对每个尺寸有效的 Magpie 模型，插件把尺寸同时写入 `context_window` 和 `max_input_tokens`，已知输出上限单独保留。支持新字段的 Tomcat 按输入上限留 10% 余量（最多 32,000 tokens），不再扣全局输出预留。例如 300K 的本地输入预算为 270K，不代表上游保证接受这个长度。旧 Tomcat 忽略新键；旧插件、未提供尺寸的模型沿用旧算法。两端都更新并重新同步模型清单后，新预算才会生效。

## 不装插件的手配示例

请将端口与 `--model-name` 换成本机网关 `/v1/models` 给出的实际值。手配本地 ID 不占用 `magpie/` 前缀：

```sh
tomcat model add magpie-manual-demo --api openai --provider magpie --model-name fixture-a/vendor/alpha --base-url http://127.0.0.1:3425/v1 --api-key-env MAGPIE_API_KEY
tomcat model key set magpie magpie-tomcat
```

交互会话用 `/model use magpie-manual-demo`。`magpie-tomcat` 是网关回环归属标记，不是个人密钥。原版 CLI 实测：Usage 的 agent 为 `tomcat`，请求模型为 `fixture-a/vendor/alpha`；上游实际收到 `vendor/alpha`，路径 `/v1/chat/completions`，第二个流式请求含工具返回值。此基线并非 VS Code 或插件端到端验收。

本目录执行 `node --test`、`npm pack --dry-run`。源码仓库中的 `tomcat-magpie-plugin/ACCEPTANCE.md` 提供复验步骤，`tomcat-magpie-plugin/community/` 提供社区收录材料。发布、向社区申请、市场实际可装、Magpie 主程序内置分别处理。

**维护者发布**（在本插件目录）：先确认 `package.json` 版本尚未发布。运行 `npm run release:npm -- --dry-run` 可测试并预览包而不上传；登录 npm 官方仓库后运行 `npm run release:npm`，测试通过才会公开发布为 `latest`。脚本不自动改版本、不打 Git 标签。
