| Owner | Update Time | State | Branch | Cov% |
| :--- | :--- | :--- | :--- | :--- |
| tomcat | 2026-11-29 06:00 +0800 | DONE | feature/parallel-workers | - |

### DONE
- 计划只保留一个 Build 按钮。`write-plans` 恢复到 `5ce649bb`，不再负责派工；显式请求的 Worker 仍在独立工作树执行，使用该工作树的规则和技能。
- 移除同时进行的待办数量上限。搜索优先使用编辑器已有的 `rg`，兜底搜索沿用原权限和超时；Gemini 按模型能力处理 `xhigh`。
- Worker 搜索保留源仓禁读规则，不可读文件集中提示；无效 glob 在保存配置前报告。修正 Gemini 的密钥环境变量与默认上下文窗口。
- 子会话自动定位到最新消息，向上滚动加载历史；后台任务、设置和审批倒计时已在 VS Code 深色、浅色、高对比度主题下核对。
- CLI 与插件内置 CLI 从 0.2.4 升至 0.2.5，扩展从 0.2.23 升至 0.2.24。版本一致性检查通过。功能验收已在升版前完成；本次未重跑测试或测量覆盖率。

### INTERFACE
- 移除 Serve 的 `SetPlanBuildMode` 和计划待办的 `worker` 字段。旧计划仍可 Build，但不触发自动派工；`tomcat.plan.buildModel` 保留。
- `dispatch_agent` 的 Worker 任务单不再接受显示名参数；由运行时按界面语言命名，`resume_agent` 仍按子会话 ID 续跑，原名空闲时沿用。

### BLOCKED
- 无提交阻塞。七条历史查询在 release 下回放三轮：六条有效查询均未超时或截断，各自中位数 51–546 毫秒；缺目录直接报错。这不是整题 Build 耗时，详见[试跑分析](../../tomcat/docs/agents/worker-parallel-analysis.md)。
