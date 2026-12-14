# Multica v0.13.0 适配文件清单

共 **89 个目标**。A 表示新增，M 表示对现有文件打补丁；目标路径相对 Multica 根目录。覆盖前先比对公司定制。

- 基线 `v0.13.0`：`35b54a3742bb51bdf5ffa688655367ec98044862`。
- [PR #10660](https://github.com/multica-ai/multica/pull/10660)：取 `afa432a5f0659184f76dbbaba8fd2383f46f01bf` → `30412b029a687edd2145772a13317e1cb269f5b8` 的差异，不合并新版宿主。
- 迁移按 755 之后的 756 编号；同时改迁移测试。沿用该版的执行环境测试表和六种文档语言，不导入其它版本的页面。
- 另保留 `ed429c7c73b1f66110c0a9a3e0a0c729a329c703` 的 `e2e/tomcat-model-discovery.spec.ts`，仅作显式启用的浏览器场景。
- 每项交付哈希、原始文件哈希（M）、补丁及许可校验值见 [manifest.json](manifest.json)。

## 运行时与数据库 · 17 项

| 类型 | 宿主目标 | 包内来源 |
| --- | --- | --- |
| M | `packages/core/agents/mcp-support.ts` | [`existing-files.patch`](existing-files.patch) |
| M | `packages/core/types/agent.ts` | [`existing-files.patch`](existing-files.patch) |
| M | `server/internal/daemon/agents_probe.go` | [`existing-files.patch`](existing-files.patch) |
| M | `server/internal/daemon/config.go` | [`existing-files.patch`](existing-files.patch) |
| M | `server/internal/daemon/daemon.go` | [`existing-files.patch`](existing-files.patch) |
| M | `server/internal/daemon/execenv/context.go` | [`existing-files.patch`](existing-files.patch) |
| M | `server/internal/daemon/execenv/runtime_config.go` | [`existing-files.patch`](existing-files.patch) |
| M | `server/internal/metrics/labels.go` | [`existing-files.patch`](existing-files.patch) |
| A | `server/migrations/756_runtime_profile_add_tomcat.down.sql` | [`new-files/server/migrations/756_runtime_profile_add_tomcat.down.sql`](new-files/server/migrations/756_runtime_profile_add_tomcat.down.sql) |
| A | `server/migrations/756_runtime_profile_add_tomcat.up.sql` | [`new-files/server/migrations/756_runtime_profile_add_tomcat.up.sql`](new-files/server/migrations/756_runtime_profile_add_tomcat.up.sql) |
| M | `server/pkg/agent/agent.go` | [`existing-files.patch`](existing-files.patch) |
| M | `server/pkg/agent/launch.go` | [`existing-files.patch`](existing-files.patch) |
| M | `server/pkg/agent/models.go` | [`existing-files.patch`](existing-files.patch) |
| M | `server/pkg/agent/thinking.go` | [`existing-files.patch`](existing-files.patch) |
| A | `server/pkg/agent/tomcat.go` | [`new-files/server/pkg/agent/tomcat.go`](new-files/server/pkg/agent/tomcat.go) |
| A | `server/pkg/agent/tomcat_models.go` | [`new-files/server/pkg/agent/tomcat_models.go`](new-files/server/pkg/agent/tomcat_models.go) |
| M | `server/pkg/agent/version.go` | [`existing-files.patch`](existing-files.patch) |

## 测试与协议样本 · 21 项

| 类型 | 宿主目标 | 包内来源 |
| --- | --- | --- |
| A | `e2e/tomcat-model-discovery.spec.ts` | [`tests/new-files/e2e/tomcat-model-discovery.spec.ts`](tests/new-files/e2e/tomcat-model-discovery.spec.ts) |
| M | `packages/core/agents/mcp-support.test.ts` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| M | `packages/views/runtimes/components/runtime-profile-catalog.test.ts` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| M | `packages/views/runtimes/components/runtime-profiles-dialog.test.tsx` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| M | `scripts/agent-cli-command-names.txt` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| M | `server/internal/daemon/config_test.go` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| M | `server/internal/daemon/execenv/runtime_config_test.go` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| M | `server/internal/daemon/execenv/sidecar_manifest_test.go` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| A | `server/internal/daemon/execenv/tomcat_test.go` | [`tests/new-files/server/internal/daemon/execenv/tomcat_test.go`](tests/new-files/server/internal/daemon/execenv/tomcat_test.go) |
| M | `server/internal/daemon/model_list_binary_test.go` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| M | `server/internal/daemon/thinking_level_warning_test.go` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| A | `server/internal/daemon/tomcat_models_test.go` | [`tests/new-files/server/internal/daemon/tomcat_models_test.go`](tests/new-files/server/internal/daemon/tomcat_models_test.go) |
| A | `server/internal/daemon/tomcat_test.go` | [`tests/new-files/server/internal/daemon/tomcat_test.go`](tests/new-files/server/internal/daemon/tomcat_test.go) |
| M | `server/internal/metrics/labels_test.go` | [`tests/existing-files.patch`](tests/existing-files.patch) |
| A | `server/internal/migrations/tomcat_migration_test.go` | [`tests/new-files/server/internal/migrations/tomcat_migration_test.go`](tests/new-files/server/internal/migrations/tomcat_migration_test.go) |
| A | `server/pkg/agent/testdata/tomcat-0.1.97-protocol.md` | [`tests/new-files/server/pkg/agent/testdata/tomcat-0.1.97-protocol.md`](tests/new-files/server/pkg/agent/testdata/tomcat-0.1.97-protocol.md) |
| A | `server/pkg/agent/tomcat_fixture_test.go` | [`tests/new-files/server/pkg/agent/tomcat_fixture_test.go`](tests/new-files/server/pkg/agent/tomcat_fixture_test.go) |
| A | `server/pkg/agent/tomcat_integration_test.go` | [`tests/new-files/server/pkg/agent/tomcat_integration_test.go`](tests/new-files/server/pkg/agent/tomcat_integration_test.go) |
| A | `server/pkg/agent/tomcat_models_test.go` | [`tests/new-files/server/pkg/agent/tomcat_models_test.go`](tests/new-files/server/pkg/agent/tomcat_models_test.go) |
| A | `server/pkg/agent/tomcat_test.go` | [`tests/new-files/server/pkg/agent/tomcat_test.go`](tests/new-files/server/pkg/agent/tomcat_test.go) |
| M | `server/pkg/agent/version_test.go` | [`tests/existing-files.patch`](tests/existing-files.patch) |

## 文档与公开页面文案（独立补丁） · 51 项

| 类型 | 宿主目标 | 包内来源 |
| --- | --- | --- |
| M | `CLI_AND_DAEMON.md` | [`docs.patch`](docs.patch) |
| M | `README.ja.md` | [`docs.patch`](docs.patch) |
| M | `README.md` | [`docs.patch`](docs.patch) |
| M | `README.zh.md` | [`docs.patch`](docs.patch) |
| M | `SELF_HOSTING.md` | [`docs.patch`](docs.patch) |
| M | `apps/docs/components/demos/provider-picker-tools.ts` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/linear-jira.fr.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/linear-jira.ja.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/linear-jira.ko.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/linear-jira.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/linear-jira.zh-Hant.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/linear-jira.zh.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/openhands-devin-factory.fr.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/openhands-devin-factory.ja.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/openhands-devin-factory.ko.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/openhands-devin-factory.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/openhands-devin-factory.zh-Hant.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/openhands-devin-factory.zh.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/worktree-managers.fr.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/worktree-managers.ja.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/worktree-managers.ko.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/worktree-managers.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/worktree-managers.zh-Hant.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/compare/worktree-managers.zh.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/environment-variables.fr.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/environment-variables.ja.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/environment-variables.ko.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/environment-variables.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/environment-variables.zh-Hant.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/environment-variables.zh.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/install-agent-runtime.fr.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/install-agent-runtime.ja.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/install-agent-runtime.ko.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/install-agent-runtime.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/install-agent-runtime.zh-Hant.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/install-agent-runtime.zh.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/providers.fr.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/providers.ja.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/providers.ko.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/providers.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/providers.zh-Hant.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/docs/content/docs/providers.zh.mdx` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/i18n/en.ts` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/i18n/ja.ts` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/i18n/ko.ts` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/i18n/site-en.ts` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/i18n/site-ja.ts` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/i18n/site-ko.ts` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/i18n/site-zh.ts` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/i18n/zh.ts` | [`docs.patch`](docs.patch) |
| M | `apps/web/features/landing/site/cloud-page.tsx` | [`docs.patch`](docs.patch) |
