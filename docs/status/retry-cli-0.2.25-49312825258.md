| Owner | Update Time | State | Branch | Cov% |
| :--- | :--- | :--- | :--- | :--- |
| Tomcat Agent | 2026-12-14 23:46 +0800 | ACTIVE | retry-cli-0.2.25-49312825258 | - |

### 重试 CLI 0.2.25 的 macOS ARM64 构建

- **DONE**：原发布任务 49312825258 的 Windows、Linux 和 macOS x64 产物已生成。首次重试已由 GitHub 接受，排队 15 分钟后仍未获得机器。第二次仅重试任务 151769093319 与原下游发布步骤。
- **INTERFACE**：只通过 GitHub Actions 重试原任务；固定运行 ID、第二次执行、工作流和原提交，不移动正式标签，不更新发行分支。
- **BLOCKED**：Apple Silicon 托管机器容量不足。CLI 发布资产齐全前不推送扩展标签。
