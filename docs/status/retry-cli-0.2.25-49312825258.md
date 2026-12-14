| Owner | Update Time | State | Branch | Cov% |
| :--- | :--- | :--- | :--- | :--- |
| Tomcat Agent | 2026-12-14 23:29 +0800 | ACTIVE | retry-cli-0.2.25-49312825258 | - |

### 重试 CLI 0.2.25 的 macOS ARM64 构建

- **DONE**：原发布任务 49312825258 的 Windows、Linux 和 macOS x64 产物已生成。独立恢复标签仅请求重试未分配到机器的任务 151734695186 和原有下游发布步骤。
- **INTERFACE**：只通过 GitHub Actions 重试原任务；固定首次失败的运行 ID、工作流和原提交，不移动正式标签，不更新发行分支。
- **BLOCKED**：Apple Silicon 托管机器容量不足。CLI 发布资产齐全前不推送扩展标签。
