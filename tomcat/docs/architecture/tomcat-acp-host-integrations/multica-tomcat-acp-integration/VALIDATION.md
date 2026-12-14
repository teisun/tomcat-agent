# Multica v0.13.0 适配包验证记录

```text
官方 v0.13.0 (35b54a374) + PR #10660 的 Tomcat 改动
                            ↓ 独立提取并按旧版接口调整
运行时 17 项 + 测试 21 项 + 独立文档 51 项
                            ↓ 干净基线重放、核对文件及源码树
Go / PostgreSQL / Windows、Linux 交叉编译 / 前端与文档测试
```

## 本次范围

验证对象为原版 Multica `35b54a3742bb51bdf5ffa688655367ec98044862` 加本包，不是公司二开分支，也不是 PR 当前使用的新版宿主。PR 来源和逐文件校验值见 [manifest.json](manifest.json)。Tomcat CLI 0.1.97 是协议参考及最低版本，不是本次实机部署记录。旧基线的历史报告随旧版 ZIP 留存，不计入本次通过项。

## 本地结果

环境：macOS x86_64、Go 1.26.9、PostgreSQL 17、Node 24.18.0、pnpm 10.28.2。具体重放和测试命令见 [README.md](README.md)。

| 检查 | 结果 |
| --- | --- |
| 干净副本 | 3 份补丁逐一 `git apply --check --whitespace=error` 并应用；75 个既有文件和 14 个新增文件的交付 SHA-256 一致。`LICENSE`、`NOTICE` 与官方基线一致。 |
| 源码一致性 | 提取副本与重放副本的 `git write-tree` 均为 `fadbaf152d4413bdd005f512e0db0f3552e3103e`。未把依赖、环境文件或本地产物加入源码树。 |
| Go | 经 `go-test-with-agent-cli-guard.sh` 执行 agent、daemon、execenv、metrics 四包聚焦测试，31 个顶层用例通过；包含 Windows 隐藏环境项、模型选择、恢复、取消和清理。四包 `go vet`、交付 Go 文件格式检查及 `git diff --cached --check` 通过。 |
| 构建 | 本机 `go build ./cmd/multica ./cmd/server` 通过。`CGO_ENABLED=0` 的 `windows/amd64`、`linux/amd64` CLI 分别生成 PE 和 ELF 文件；未将交叉编译算作目标平台实机运行。 |
| 数据库 | 独立临时 PostgreSQL 实例仅开放私有 Unix socket。空库执行至 756，`./cmd/migrate`、`./internal/migrations` 测试通过。`TestTomcatProtocolFamilyMigration` 实际执行了临时表的升级、回退和再升级，校验旧类型和历史行。编号检查使用以 v0.13.0 为父提交的隔离测试提交；`make sqlc` 无生成代码差异。 |
| 客户端 | MCP 配置能力 2 项、运行时目录与配置弹窗 27 项通过；`@multica/core` 类型检查通过。 |
| 文档与脚本 | 完整应用 `docs.patch` 后文档 1150 项、`pnpm test:scripts` 183 项通过。公司定制官网如单独合并，须按公司版本重新检查工具数量和环境变量文档。 |
| 选测脚本 | 仅安装部分工作区时，Playwright 首次列举缺少 `dotenv`。隔离副本补齐本地 17.4.1 依赖后，`pnpm exec playwright test --list e2e/tomcat-model-discovery.spec.ts` 发现 1 个场景；仅列举，未执行。 |

## 交付复核与边界

- ZIP 的 SHA-256 放在同目录的 `.zip.sha256` 文件中。解压后核对 `host.patches`、`host.licenses`，再按 README 重放。原版 LF 检出才适合按 `host.files` 的 `sha256_before_integration` / `sha256_after_integration` 做逐字节比较；公司自有改动要人工确认，不能为匹配哈希覆盖代码。
- 本版未跑全仓套件、真实 Tomcat CLI 或付费模型、浏览器交互和界面截图、公司服务及网关验收。显式测试须使用隔离账号、目录、数据库和本地模型服务，不能直接复用生产 daemon。部署检查见 [ACCEPTANCE.md](ACCEPTANCE.md)。
- 无需把 PR 分支的 819 迁移复制到公司库；也不要在已接入旧包的库中重写迁移历史。合入前以公司迁移记录和当前 `runtime_profile` 约束为准。
