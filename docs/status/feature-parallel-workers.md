| Owner | Update Time | State | Branch | Cov% |
| :--- | :--- | :--- | :--- | :--- |
| tomcat | 2026-11-28 22:24 +0800 | DONE | feature/parallel-workers | - |

### DONE
- 计划只保留一个 Build 按钮。`write-plans` 恢复到 `5ce649bb`，不再负责派工；显式请求的 Worker 仍在独立工作树执行，使用该工作树的规则和技能。
- 移除同时进行的待办数量上限。搜索优先使用编辑器已有的 `rg`，兜底搜索沿用原权限和超时；Gemini 按模型能力处理 `xhigh`。
- CLI 与插件内置 CLI 从 0.2.3 升至 0.2.4，扩展从 0.2.22 升至 0.2.23。版本一致性检查通过；本次提交按要求不重跑测试、不发布。

### INTERFACE
- 移除 Serve 的 `SetPlanBuildMode` 和计划待办的 `worker` 字段。旧计划仍可 Build，但不触发自动派工；`tomcat.plan.buildModel` 保留。
- `dispatch_agent` 的 Worker 任务单不再绑定计划待办；`resume_agent` 仍可按子会话 ID 续跑。

### BLOCKED
- 无提交阻塞。2A 同环境串行复测中，搜索累计从 197.669 秒降至 9.993 秒，整题却从 20:34.003 增至 22:43.435；不能据此宣称整体提速。原件与计时口径见[试跑分析](../../tomcat/docs/agents/worker-parallel-analysis.md)。
