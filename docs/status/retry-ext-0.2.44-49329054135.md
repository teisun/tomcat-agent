| Owner | Update Time | State | Branch | Cov% |
| :--- | :--- | :--- | :--- | :--- |
| Tomcat Agent | 2026-12-15 00:37 +0800 | ACTIVE | retry-ext-0.2.44-49329054135 | - |

### 重试扩展 0.2.44 的 macOS ARM64 验收

- **DONE**：原工作流已产出 VSIX 与三个平台的验收记录。首次重试仍未获得机器。第二次仅重试未分配机器的任务 151808556495 及其原有下游步骤。
- **INTERFACE**：固定运行 ID、原提交、工作流和失败轮次，不重建 VSIX，不修改正式标签或分支。
- **BLOCKED**：GitHub macOS ARM64 托管机器容量不足，等待原工作流完成验收与发布。
