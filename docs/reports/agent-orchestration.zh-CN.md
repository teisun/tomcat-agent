# 谁来接活，谁能说「做完了」？八种 Agent 编排系统拆解

**Grok Bot · ChatGPT Dot × Codex · Multica · T3 Code · Mira · Orca · Tutti · Divisi**

调研日期：2026-12-17 ｜ 面向想用好 Agent、也想知道背后怎么运转的开发者

```text
你：每天盯着客户反馈。发现重复扣款就复现、修复、验证，给我看，别自行上线。
 │
 ├─ 明天谁还记得这件事，谁有权替我行动？      Grok Bot / Dot
 ├─ 问题归谁，卡在哪一步，换人怎样接？        Multica
 ├─ 谁把一句话拆成几件事，只在关键处问我？    Mira
 ├─ 换一种编程助手，哪段对话能跟过去？        T3 Code
 ├─ 几个人同时改代码，谁在哪份目录上干活？    Orca
 ├─ 从领卡到预览、检查、合并，怎么串起来？    Tutti
 ├─ 不离开 Codex，怎样把一小块交给别家做？    Divisi
 └─ 真正读代码、改文件、跑测试的循环在哪？    例如 Codex 运行时
```

图里是各家的**着力点**，不是一套必经工序，也不是说某项功能只有一家能做。日常使用通常只要其中一两层。

**最值得记住的结论：一个系统能派出多少 Agent，和它能可靠地收回多少份工作，是两件事。** 你本地的 Multica 就是个好例子：它可以让多个 Agent 协作，却默认尝试关闭托管任务里 Codex 自己再开子 Agent 的能力。原因不是模型不会分工，而是外层只跟踪父线程，未必知道里面还有谁在干活。下文会把这条链从两份源码接起来。

## 1. 八家优劣势：省下哪一步，又多了哪一步？

```text
最费时间的是……
├─ 反复交代 → 固定岗位反复做同一流程：Grok Bot ｜ 同一个目标持续跟进：Dot
├─ 反复协调 → 团队换班、查责任和进度：Multica  ｜ 自己少盯会话、少分派：Mira
├─ 反复切换 → 同一件事换工具接着做：T3 Code   ｜ 同一份代码分几路试：Orca
└─ 反复派活 → 每张卡都要配环境、走审查：Tutti ｜ 留在 Codex 里找外援：Divisi
```

以下按最能体现差别的场景比较。每行末尾是查证该项机制的章节。

| 产品 | 优势：省下什么 | 劣势：代价在哪里 | 什么情况下不优先选 |
|---|---|---|---|
| **Grok Bot** | 多个固定角色复用已登录的云电脑。把做法存成技能，再按时间或事件触发，电脑合盖也能跑 | 同一成员的个人 Bots 共享文件和浏览器登录。方便交接的机制也扩大了误操作范围 | 采集员能读客户资料、外包审稿员绝不能读，且你打算只靠分角色隔离（§4.1） |
| **ChatGPT Dot** | 从已有 ChatGPT 背景出发，持续跟进目标，把明确的工程任务交给 Codex，减少自己催进度的次数 | 独立任务各有对话；变更要求不一定自动传到每个任务，暂停 Dot 也未必停掉它们 | 要求在一个入口撤销全部下游工作，或频繁改变执行约束（§4.2） |
| **Multica** | 用工单留住责任人、依赖和运行记录。跨天换人也能追查，领取失败与回执丢失有不同恢复办法 | 要维护执行机并在外部做权限隔离。你这版普通改派不停止旧运行，交接时要核对谁仍能写 | 一个人做短任务，只需要看两份补丁；此时队列和工单的管理成本难以摊薄（§3、§7.4） |
| **T3 Code** | 同一条工作线能换编程工具继续，还能单独接管 T3 委派的子线程、处理审批 | 跨厂商只带部分历史，不复制旧附件及原始工具状态。底层工具原生派出的子线程在 T3 中只读 | 必须原样保留调试现场，尤其是依赖旧截图、运行中进程或工具内部状态（§5.1） |
| **Mira** | 协调助手按职责派活，集中展示待答问题；目标空间能沿验收条件查证据，减少逐个会话巡查 | 助手提问要原派活者回答，容易卡在一个人身上；本机定时任务错过不补跑，主产品闭源 | 轮班时必须由当班同事接答，或要求离线期间的本地定时工作必定补跑（§5.3） |
| **Orca** | 多套方案各用独立工作副本，可对比补丁。受监督编排还区分每次派发，能识别迟到或冲突的回报 | 工作副本不隔离端口、数据库和凭证。多开几路也多出环境准备与合并工作；受监督编排仍属实验性 | 所有改动都依赖同一份可变测试数据，或下一步必须等上一步的结果（§5.2、§7.1） |
| **Tutti** | 负责人拆卡，每个工作会话各有分支、端口和预览；交回报告后可沿卡片追到合并 | 要维护项目环境配置。自定义终端接入不等于原生会话，运行自动化规则需付费方案 | 只想在现有 Codex 中偶尔找个帮手，或需要任意 CLI 都能逐项结构化审批（§5.4） |
| **Divisi** | Codex 通过插件把独立小任务交给其他 CLI；换会话后仍可查本机作业、日志和分支 | 省略隔离参数就原地执行；执行成功只看进程退出码，成果仍要复查 | 想让平台统一管团队排班、跨机接管，或要求每次工具调用都由外层批准（§5.5） |

**名字先对齐。** 本文把「Codex Dot」理解为 [OpenAI 的 ChatGPT Dot](https://help.openai.com/en/articles/20001530-getting-started-with-your-dot) 及其与 Codex 的关系，另讲本地 Codex 的原生多 Agent。Mira 指 [Mira（原 Mirasim）](https://mira.pro/docs/zh/bots)，Orca 指 [stablyai/orca](https://github.com/stablyai/orca)，Grok Bot 指[能长期干活的云端 Bot](https://docs.grok.com/grok-bot/overview)，不是把 Grok 模型接到聊天群的通用机器人。

Tutti 指 [Upcode 的 Tutti](https://tutti.build/docs/)，Divisi 指 [EverNever 介绍的 Codex 插件](https://evernever.org/blog/my-code-has-developed-qualities) [Realevernever/Divisi](https://github.com/Realevernever/Divisi)。后者调的是 Grok Build 等编程 CLI，不是本文 §4.1 的 Grok Bot。

**证据怎么读。** 下文把「官方说明」「源码」「实测」和「判断」分开。Grok Bot、Dot、Mira、Tutti 主要依据一手文档；T3 Code、Orca、Divisi 另查了固定提交的关键代码；Codex、Multica 用你本地检出的版本，并运行了 Multica 的 8 个定向测试。本次没有让八款产品做同题跑分。表中的优劣是从机制推导的适用条件，不是实测速度或成功率排名。

### 四组最容易选错的场景

- **Grok Bot 和 Dot：流程稳定，还是目标稳定？** 每周五固定从三个系统取数、制表、复核，Grok Bot 的技能和岗位可以反复用。若你只知道「把客户流失原因查清」，下周要做什么得看这周的发现，Dot 的长期跟进更合适。两家都能定时，分界在于你想复用一套做法，还是延续一段项目背景。
- **Mira 和 Multica：你是想少管，还是让别人也能管？** 你一个人指挥多个助手，卡在判断先回复谁，先试 Mira。若周五接单、周一另一名同事接班，负责人、阻塞项、上次运行和交接说明就比消息排序更关键，先试 Multica。前者替你做部分协调判断，后者让团队查得到协调依据。
- **T3 Code 和 Orca：接力，还是赛跑？** Claude 读完代码交给 Codex 写，再让其他工具复核，优先看 T3 的线程交接。让三路助手从同一提交各写一版、用同一套测试择优，优先看 Orca 的工作副本和派发记录。两家都有委派和工作副本，区别在你最后要保住一条思路，还是比较几份独立结果。
- **Tutti 和 Divisi：要接管整个项目，还是只委派其中一步？** 每张工单都要有人拆分、起服务、看预览、等合并，Tutti 能把这些步骤连起来。你已在 Codex 中定位问题，只想让另一个工具补一条回归测试，Divisi 更轻。关键是你想回到哪儿收结果：项目看板，还是原来的 Codex 对话？

**也可以先不加外层。** 如果只想让同一仓库里的几个助手并行读代码、最后由一个人落笔，先试 Codex 原生子线程（§3.2）。它能省下一层部署和交接，却不会因为分了对话就自动分开目录。出现多路写入、跨厂商接力或跨班组交付时，再按上表补相应能力。

## 2. 从第一性原理看：为什么有了模型还需要编排？

### 2.1 模型会提议下一步，但工作发生在模型外面

```text
             ┌─────────────── 收到观察结果 ───────────────┐
目标 + 材料 → 模型提议下一步 → 运行时检查权限 → 工具执行 ─┘
                    │                            │
                    └→ 交付候选结果               └→ 文件、工单、邮件等真实变化
                              │
                              └→ 测试 / 人工验收 → 接受、返工或停止
```

模型可以说「应该查订单表」，真正连接数据库的是工具。决定给模型看什么、工具能否运行、结果如何回传的程序，叫 **Agent 运行时**，也常叫 harness。它让模型能一边做一边修正。一个 Codex 会话已经有这层能力。

再加第二个 Agent，立刻出现三个原来可以含糊的问题：它知道第一个人查到了什么吗？它能同时写同一个文件吗？它说做完了，谁把结果拼回去？再让任务过夜，又多出一个：明早机器重启，谁记得昨天做到哪一步？**编排就是把这些交接规则做成系统行为，而不是指望聊天双方记住约定。**

### 2.2 一件事至少有五种不同的记录

| 记录 | 用重复扣款举例 | 它能证明什么 |
|---|---|---|
| 目标 / 工单 | 订单重试不能多扣钱 | 业务要求和验收人是谁 |
| 任务 | 写一条能稳定复现问题的测试 | 某一份可独立交付的工作是什么 |
| 尝试 | 测试任务第一次超时，第二次重跑 | 本次结果属于哪一次派发 |
| 会话 / 轮次 | 对话保留，第二轮补充一段脱敏日志 | 执行者在当时知道什么、做过什么 |
| 产物 / 证据 | 补丁、提交号、修前失败与修后通过的测试记录 | 具体哪个版本满足了哪些条件 |

各家命名并不对齐。例如 Multica 的 `agent_task_queue` 行更接近一次运行，Orca 的 Task 则可以有多次 Dispatch。**不要因为都叫 task，就拿两家的完成率直接比较。**

把统计口径放回现实：客服工单可能开了三天，其间跑了五次 Agent、用了两个会话、产出一个补丁。第五次运行成功，只说明某次执行正常收尾。即便测试员成功复现了重复扣款，也不能说扣款问题修好了。

### 2.3 到底谁决定下一步？三种机制可以同时存在

```text
固定流程：  收到事件 → 脱敏 → 定位 → 验证 → 人确认     边界清楚，适合重复任务
动态委派：  协调者看情况 → 找合适的助手 → 汇总再决定   路径未知，适合调查问题
共享记录：  A 写入工单/文件 → B 读证据接手             人和机器不必同时在线
```

固定流程擅长保证「没批准就别发版」，模型擅长判断「这次更像客户端重试还是服务端竞态」。共享记录负责让明天接班的人看懂昨天的决定。三个机制分别解决**约束、判断、记忆**。实践中，最危险的做法是只在一句提示词里写「别上线」，却把生产发布密钥交给所有执行者。

## 3. 先看你本地的真例子：Multica 为什么主动收起 Codex 的一项能力？

### 3.1 从工单一直追到执行器

```text
团队在 Multica 指派工单
  │  是否在待分诊？有没有未解依赖？指派给个人还是小队？
  ▼
服务端把符合条件的运行写进 PostgreSQL 队列
  │  通知：有活了                   领取：我有空位，下一件给我
  └───────────────────────────────↔ daemon（执行机上的常驻程序）
                                        │  准备工作目录、配置、任务凭证
                                        ├─ Codex 适配器 → codex app-server
                                        │                 └─ thread → turn → item
                                        └─ Tomcat 适配器 → tomcat acp
                                                           （你这份分支）
运行结果 → daemon 回报 → 服务端记录运行状态 → 工单交接、审查与验收
```

**源码。** 这不是在网页点一下，就由网页在你的电脑上敲一句命令。服务端管派工记录，执行机上的 daemon 主动领取。通知让执行机早点来问，数据库决定活到底归谁。执行机领取后才按适配器选择具体工具。

| 在哪一层 | 实际做法 | 为什么这样设计 |
|---|---|---|
| 工单入口 | 更新时 `WillEnqueueRun` 检查指派变化、待分诊、阻塞依赖等。指派给小队时先叫队长，队长可以用评论点名成员 | 指派小队不是全员开机；遇到依赖也不必让模型空转 |
| 领取 | 机器先看本地空位，再批量领取；服务端检查执行机与 Agent 并发。SQL 在符合条件的任务里按优先级、创建时间取一条，锁住并标成已派发 | 多台领取者不会靠「谁先看到通知」决定归属；`SKIP LOCKED` 让领取者跳过别人已锁的行 |
| 并发 | 同一工单、同一 Agent 的活串行；不同 Agent 可在同一工单并行。若指定同一本地目录，还可能等目录锁 | 工单级并行许可与工作目录是否能同时使用，是两层限制 |
| 执行 | Codex 适配器通过标准输入输出发送 JSON-RPC 请求，可以新建或恢复线程、启动一轮、中途补充指令、请求中断 | 它识别的是带身份和状态的事件，不靠猜终端里最后一句是不是「完成」 |
| 回报 | 成功回报未获确认时可保留本地持久记录；服务端再处理完成、失败、重试和委派恢复 | 回执丢失不应把已完成的工作改判成失败，更不该首先重做外部操作 |

源码入口相对本报告所在目录：[触发判定](../../../multica/server/internal/service/issue_trigger.go#L115) · [小队协议](../../../multica/apps/docs/content/docs/squads.zh.mdx#L30) · [入队](../../../multica/server/internal/service/task.go#L1370) · [机器领取](../../../multica/server/internal/daemon/daemon.go#L5553) · [服务端领取](../../../multica/server/internal/service/task.go#L4378) · [领取 SQL](../../../multica/server/pkg/db/queries/agent.sql#L877) · [本地目录等待](../../../multica/server/pkg/db/queries/agent.sql#L1133) · [执行入口](../../../multica/server/internal/daemon/daemon.go#L10420) · [完成回报](../../../multica/server/internal/daemon/daemon.go#L6771) · [Tomcat 适配器](../../../multica/server/pkg/agent/tomcat.go#L29)。

### 3.2 往里看：Codex 自己就能编排

```text
Thread：一段可以继续的对话
  ├─ Turn 1：用户说「复现问题」
  │    ├─ Item：读取代码
  │    ├─ Item：派生一个子线程 ───→ 子 Thread：独立调查日志
  │    └─ Item：执行测试                    │
  └─ Turn 2：根据新证据改方案 ←───── 结果消息 ┘
```

**源码。** [Thread 和 Turn](../../../codex/codex-rs/app-server-protocol/src/protocol/v2/thread_data.rs#L204) 是对话和一轮执行，[Item](../../../codex/codex-rs/app-server-protocol/src/protocol/v2/item.rs#L236) 是这一轮里可观察的动作或内容。看本地 MultiAgent V2，有四个细节比「支持几个 Agent」更重要：

1. **派生时复制什么？** [fork_mode](../../../codex/codex-rs/core/src/tools/handlers/multi_agents_v2/spawn.rs#L273) 默认取全部对话历史，也能不带历史或只取最近 N 轮。复制历史能省解释，也会把父线程的错误假设一并带过去。让第二个人独立复核时，可以只交给它原始证据和待验证命题。
2. **副本到底隔离了什么？** [子线程配置](../../../codex/codex-rs/core/src/agent/child_config.rs#L167) 复制父轮次的工作目录、审批策略和权限快照。这里的 fork 是分出一段对话，不能据此推断它自动创建了新的 Git 工作副本。两位助手可以有不同想法，却仍改到同一个文件。
3. **容量满了怎么办？** 本地版本 V2 [默认每会话 4 个并发线程](../../../codex/codex-rs/core/src/config/mod.rs#L256)，[计算子线程容量时减去 1](../../../codex/codex-rs/core/src/config/mod.rs#L1624)，即默认给子线程留 3 个位置。[名额管理](../../../codex/codex-rs/core/src/agent/control/residency.rs#L102) 把正在申请的名额也计入；能腾位置就卸载可回收线程，否则报上限。不是说一个任务一辈子只能找三个助手。也别把 V1 的默认值套到 V2 上。
4. **等待到底等什么？** [wait_for_activity](../../../codex/codex-rs/core/src/tools/handlers/multi_agents_v2/wait.rs#L180) 等的是邮箱活动、插入的新指令或超时。[完成通知](../../../codex/codex-rs/core/src/agent/control/completion.rs#L90) 以消息回传，这条路径指定 `trigger_turn=false`。等到消息、所有孩子都完成、父线程开始下一轮，是三个不同事件。

还有一个容易看错的「完成」：[Codex 的协议测试](../../../codex/codex-rs/app-server/tests/suite/v2/turn_start.rs#L4467) 允许派生工具已经完成时，孩子仍是 `PendingInit` 或 `Running`。这像快递系统说「下单成功」，并没说「包裹送达」。

### 3.3 两层都能派工，为什么反而可能丢结果？

以下是 Multica 源码注释描述的风险时序，**不是本次用真实模型复现的事故**。

```text
时间 →    t0              t1                    t2               t3
外层      创建运行 ───────────────────────────── 看到父轮次结束 → 开始收尾
Codex 父  开工 ────────── 派生子线程 ─────────── 返回
Codex 子                  查并发日志 ───────────────────────────→ 发现真正根因
                                                    ↑
                              如果外层只追父线程，谁负责等这条证据？
```

两种对称的误判，恰好能把两份源码连起来：

- **子线程先结束。** 多条线程的通知能走同一条管道。若不核对 `threadId`，孩子说「完成」会让外层误以为父线程结束。Multica 的 [通知过滤](../../../multica/server/pkg/agent/codex.go#L3536) 排除其他线程，匹配当前线程的 [turn/completed](../../../multica/server/pkg/agent/codex.go#L3571) 才推动这一轮收尾，还会区分失败、中断等状态。
- **父线程先结束。** 正因为外层只追踪父线程，过滤正确也无法证明孩子都交卷了。Multica 的 [设计说明](../../../multica/server/internal/daemon/execenv/codex_multi_agent.go#L15) 明确指出提前完成风险。它选择在[准备任务级 Codex 配置](../../../multica/server/internal/daemon/execenv/codex_home.go#L312)时默认尝试关掉原生多 Agent，让外层能看见需要管理的分工。

**为什么只关一个开关还不够？** 本地 Codex 的 [版本选择逻辑](../../../codex/codex-rs/core/src/config/mod.rs#L1595) 先看显式 V2，再看 `agents.enabled`，再考虑模型目录与旧功能开关。只把旧的 `features.multi_agent` 设为 false，模型目录仍可能选中 V2。Multica [按探测到的版本](../../../multica/server/internal/daemon/execenv/codex_multi_agent.go#L133) 处理：识别为 0.145.0 及以上时还会处理 `agents.enabled` 与 V2 的 `enabled`；旧版或未知版本走兼容路径。

这里说的是**默认策略，不是强制保证**。[显式选择保留原生行为](../../../multica/server/internal/daemon/execenv/codex_multi_agent.go#L346)会跳过这段写入，并不等于强制启用；配置写入失败时调用点记警告。它改的是任务配置，不是你的全局配置。也不能从仓库版本推断你正在运行的二进制和环境变量。

**实测。** 在你本地 Multica 上，5 个配置测试、3 个通知测试全部通过。[版本测试](../../../multica/server/internal/daemon/execenv/codex_multi_agent_test.go#L757)用临时目录和 9 种版本字符串，核对新旧版本分支和共享配置保持原样；[模拟通知测试](../../../multica/server/pkg/agent/codex_test.go#L2271)把子线程和主线程的完成消息依次喂进去，完成回调计数先为 0，再为 1。它证明的是配置生成与事件归属，不能证明任意版本组合在生产上一定不丢结果。复现命令见末节。

**判断。** 如果下层能向上层承诺「必要子任务都已收齐，或已明确移交给另一个责任人」，两层编排完全可以共存。若下层只能提供「父轮次结束」，就优先让一层负责分工。什么时候可以放心再开一层？先验证四种情况：父线程先结束、子线程先结束、半途取消，以及断线重连后能否查清父线程、子线程与产物的状态。

### 3.4 Multica 最有价值的地方在断线和交接

```text
工单：     待办 ───────→ 处理中 ───────────────→ 待审 ──→ 已验收
                           │                       ↑
运行 A：   排队 → 被领走 → 正在跑 → 失败            │
运行 B：                         重试 → 成功 → 交付补丁
```

这是一个可能的业务流程，不是硬编码的一一映射。三个边界值得记住：

- **被领走，但尚未开工。** [准备租约和恢复窗口](../../../multica/server/internal/service/task.go#L188) 在这版分别是 45 秒、90 秒。租约像可续期的占位票。超过恢复窗口、尚未开始、租约已过期或缺失等条件满足后，[重领 SQL](../../../multica/server/pkg/db/queries/agent.sql#L1061) 才允许重新派发。启动时还要核对[任务、执行机和派发时间](../../../multica/server/pkg/db/queries/agent.sql#L1125)，避免迟到的旧票启动新活。**这不是说运行 90 秒就会被杀。** 已开始的执行有[另一条故障处理路径](../../../multica/server/pkg/db/queries/agent.sql#L1382)。
- **运行成功，但工单未完。** [普通本地 Agent 负责通过 CLI 更新工单](../../../multica/server/internal/service/task.go#L4939)，而 [Qoder 有受版本保护的专门逻辑](../../../multica/server/internal/service/qoder_issue_lifecycle.go#L23)。失败清理则先判断[能否重试或通知委派方](../../../multica/server/internal/service/task.go#L6700)。所以「运行完成」和「工单关了」不能画等号。
- **工单换人，但前任未停。** 这份分支[明确选择](../../../multica/server/internal/handler/issue.go#L4550)普通改派不隐式取消旧运行，工单改为 `cancelled` 也不自动停止在跑的任务；特定工作流交接可显式要求停止前任。否则一个 Agent 在运行中转交工单，反而会把自己或同一工单上的独立审查任务杀掉。[对应回归测试](../../../multica/server/internal/handler/issue_reassign_no_cancel_test.go#L128)也把这一点写成了约定。

**适用判断。** 多人、多天、多机器的工作，最需要这套分开的记录。若只是自己开两条分支比较方案，队列、凭证、运行机和工单规则可能比问题本身更重。

## 4. 同样是长期助手：Grok Bot 与 Dot 的差异

```text
Grok Bot（个人场景）                        ChatGPT Dot（个人场景）
采集 Bot ─┐                                  一个长期助手，持续跟进目标
分析 Bot ─┼─ 同一成员的云电脑、文件、登录          ├─ 云电脑 / 浏览器 / 已连接应用
复核 Bot ─┘  各有角色记忆，能相互交接              └─ 另建 Work / Codex 任务
```

### 4.1 Grok Bot：把熟练工和他的工作台一起保留下来

**官方说明。** Grok Bot 把「谁做」「怎么做」「何时做」分开。Bot 保存角色与长期偏好；Skill 保存做法、输入、判断规则、验证和交付格式；Routine 把某个 Bot 与时间或外部事件连起来。比如客服频道收到符合条件的消息，采集 Bot 把脱敏材料整理成文件，分析 Bot 接着处理，复核 Bot 把草稿交给你。云端 Routine 在笔记本合盖后仍能触发。**常驻的实际价值是工作环境和责任连续，并不需要假设模型一直在推理。**

**优势和代价来自同一机制。** 官方区分各 Bot 自己的记忆与少量共享个人信息；但同一成员的个人 Bots 共享一台 Firecracker 微虚机上的文件和浏览器登录。A 保存的材料，B 不用再登录就能接着用；反过来，取名叫「只读审计员」也不能让 B 自动失去读取同机文件的能力。团队 Bot 在群组场景另有电脑、连接器和审批规则，不能套用个人图。

Auto-review 会用第二个模型判断部分高风险动作。官方也提醒，像「先问我」这样的自然语言规则是对审查模型的指导，不是硬拦截。若要求「绝不联系客户」，优先不给发送能力，再用审批处理剩余动作。另一个很实用的提醒：Routine 的 **Test 会真的操作工具**，应该用安全样本。

来源：[概览与交接](https://docs.grok.com/grok-bot/overview) · [Bot 记忆](https://docs.grok.com/grok-bot/bots) · [技能与触发](https://docs.grok.com/grok-bot/skills-routines-and-automations) · [云电脑隔离](https://docs.grok.com/grok-bot/security/bot-computers) · [审批与 Team Bot 特例](https://docs.grok.com/grok-bot/security/approvals-and-auto-review)。

### 4.2 Dot：我交代的是一个长期目标，具体执行可以另开任务

**官方说明。** Dot 可以接收 ChatGPT 记忆，也能形成自己的记忆。它有云电脑和浏览器，可定期检查、主动跟进、在 Activity 里展示进展，也可以在已创建的 Codex 云环境中创建任务。本机访问另行授权，默认关闭。系统卡还说明它会委派子 Agent，使用自动审查和专门的确认策略。

**最重要的是委派边界。** 假设你对 Dot 说「刚才那件事先停」。帮助中心明确提醒：暂停 Dot 后，已分出去的独立 Work、Codex 任务和独立排程仍可能继续，要分别检查和停止。每项任务也有自己的对话，不自动收到你和 Dot 的全部交流。改了要求，最好把关键约束写进实际执行的任务，并检查状态。

**判断。** 已经把需求和背景放在 ChatGPT、希望有人持续跟进、必要时转给 Codex，优先试 Dot。若主要价值是多个固定角色轮流操作同一套已登录的业务工具，Grok Bot 的角色和共享电脑模型更直观。两者都有常驻、工具、审批和委派，差异在你怎样组织工作，而非「一家会自主，另一家不会」。

**证据边界。** 本地 Codex 的 [GitHub 问题分类](../../../codex/.github/workflows/issue-labeler.yml#L80) 明确提及 ChatGPT dots。UNVERIFIED：在本次本地检索中未找到可确认为 Dot 云端调度器的实现。上文 Codex V2 的容量和等待语义不能外推给 Dot。资料：[Dot 帮助中心，尤其是暂停、记忆与排障章节](https://help.openai.com/en/articles/20001530-getting-started-with-your-dot) · [OpenAI 系统卡，特别是 §5.2–5.3](https://deploymentsafety.openai.com/expanding-dots-to-chatgpt-plus)。

## 5. 编程助手如何协作：T3 Code、Orca、Mira、Tutti 与 Divisi

### 5.1 T3 Code：让同一条工作线穿过不同执行器

```text
电脑 / 浏览器 / 手机 → 拥有工作区的 T3 Server
                           │
                     决定本次命令产生哪些变化
                           ↓
       一次数据库提交：事件 + 当前状态 + 命令回执 + 待执行动作
                           ↓ 提交后
                 后台执行动作 → 编程助手 / Git → 回报新状态
```

**官方与源码。** T3 的线程是用户看见的工作线，底下可以对应不同厂商的原生会话。服务器掌管进程、项目文件、Git 和持久状态；前端远程控制它。`commitCommandEffect` 先用命令 ID 占位，重复命令可取回已有回执。把「准备叫某个助手干活」与当前状态一起入库，提交后才真的去调用它。这种待办清单叫 **outbox**。

为什么值得在意？手机发出开始命令后断网，重发同一个命令时，系统有依据判断它是否已经接收。**命令被接收、模型这一轮结束、Git 快照完成**仍是三个时刻。官方架构还明确说事件只保留有限回放窗口，已保存的当前状态才是依据；与已丢失进程绑定的动作不会一概重放。不能把它简化成「所有历史都能从零重演」。

它还区分两种「孩子」：

| 子任务来源 | 你能怎样干预 | 审批与停止 |
|---|---|---|
| Codex 等执行器自己派生 | 在 T3 中只读查看，通过父线程传话 | 审批冒到父线程并标出来源 |
| T3 的 `delegate_task` | 有自己的可交互线程，可选其他执行器、独立工作副本或关联机器 | 子线程处理审批，父线程可见；权限模式不超过父级；停父线程会停它委派的孩子 |

**优势。** 这正面回答了 Multica 案例里的问题：要让外层能接管孩子，就让外层认识这个孩子的身份、输入和审批。对于流程明确的重复工作，T3 另有 **Labs** 的 TypeScript Workflows，将步骤、触发器和人工决定串起来，完成的步骤存检查点，重启可续跑。它和让模型临场拆活是两种机制。

**代价。** 换厂商时转的是有预算的历史选段。原始需求、近期对话和关键动作结果优先；历史附件、原始工具状态和推理轨迹不随之复制。比如故障只在一张截图里，接手者可能知道「有人发了截图」，却看不到截图。解决方法是重附证据，或把关键条件写成可反复读取的测试与文件。

来源：[架构及恢复语义](https://github.com/pingdotgg/t3code/blob/ffe28430ab9dd5918e8648233f59c0caccb71c49/docs/internals/01_architecture.md) · [EventSink.ts：commitCommandEffect、writeIfRunCurrentEffect](https://github.com/pingdotgg/t3code/blob/ffe28430ab9dd5918e8648233f59c0caccb71c49/apps/server/src/orchestration-v2/EventSink.ts) · [两种子任务](https://t3.codes/docs/subagents) · [上下文交接](https://t3.codes/docs/portable-handoffs) · [Workflows](https://t3.codes/docs/workflows)。

### 5.2 Orca：给并行工作分工位，给每次尝试发一张不同的票

```text
一个代码仓库
 ├─ 工作副本 A：方案一，修改客户端重试
 └─ 工作副本 B：方案二，修改服务端幂等性

结构化编排（实验性）
 Run：这批工作的记录和协调者收件箱
 └─ Task：验证方案 B
      ├─ Dispatch 1：第一次派发，连接丢失 → 先核实是否仍在跑
      └─ Dispatch 2：确认可重试后重新派发 → 带任务号和派发号回报
```

**官方与源码。** Git worktree 可以让一个仓库同时检出多份工作目录。Orca 把工作副本、终端或结构化聊天、Agent、差异审查放在一起。不同方案可以并行，最后看 diff 和测试再决定保留哪个。也能选择在当前工作副本上跑；并非每个会话天生隔离。

进一步用受监督的编排时，Run 是持久的归组和收件箱，**不是自动调度器**。协调者决定拆什么任务、依赖谁、派到哪里。工作者报告 `worker_done` 或提问时，系统可唤醒协调者。只发消息与正式派发也不同：消息存进邮箱，不证明对方读过，更不证明接下了交付责任。

一个反直觉的例子：按 Orca 的 `worker_done` 契约，派去找问题的测试员完整跑完检查、发现了三个严重缺陷，仍应报 `succeeded`，把缺陷写进正文。拿不到仓库、根本无法完成检查才报 `failed`。协调者应当读检查结论，不能只看执行状态。

另外两个值得看源码的设计：

- **拒绝过期成绩。** [settleWorkerReportInTransaction](https://github.com/stablyai/orca/blob/e28abbea41d3c783cafb7c9104f0d104d2fd53f9/src/main/runtime/orchestration/db/dispatch-context/worker-report-settlement.ts) 核对任务和派发是否匹配，识别重复回报、失效派发和冲突尝试。旧工作者晚一分钟回来，不应只凭一句「完成」覆盖新尝试。它防的是错误结算，不会撤回旧进程已经写进外部系统的数据。
- **决定可以重传，但不能偷偷改口。** [决策门测试](https://github.com/stablyai/orca/blob/e28abbea41d3c783cafb7c9104f0d104d2fd53f9/src/main/runtime/orchestration/db/decision-gates/decision-gate-resolution.test.ts#L14) 规定首次答案保留，同一答案重传可接受，矛盾答案报冲突；即使一个问题答完了，其他依赖或决策门未满足也不能提前放行。

**代价。** worktree 分开的是工作目录，不是端口、数据库、账号或机器。配置的共享目录甚至可以用链接指回同一处。若两套方案都写同一测试数据库，工作副本再整齐也可能相互污染。此外 `lost` 不能证明进程已退出，`stop_unknown` 也不是停止成功。官方还把受监督编排标为实验性，文档提示部分面板和开关暂不可用，选型前要查目标版本。

来源：[工作副本及共享目录](https://orca.dev/docs/model/worktrees) · [官方编排契约，特别是 Core model 与 When a worker ends](https://orca.dev/docs/cli/orchestration)。

### 5.3 Mira：把「谁接、谁在等我、拿什么验收」放到聊天前面

```text
你交代一件事 → Mira Bot 按职责和手头工作分派
                ├─ 助手 A → 事项 + 工作会话 → 复现证据
                └─ 助手 B → 事项 + 工作会话 → 修复方案
                       ↓
              等你决定的事排前面；需要细看时再进入原会话
```

**官方说明。** Mira 把协调者、助手和会话分开。助手有名字、职责、底层编程工具和模型，还可以限定能叫哪些其他助手。Mira Bot 负责分配；对话不一定开工，真正接活才落到事项和可打开的会话。结果回到提问处。助手可通过空间里的记录和文件交接，跨会话也能用 `@` 引用、查看或传话，不必假定背后有一个全员共享的模型上下文。

它还有两套容易混淆的机制：普通 `/goal` 让支持的执行器围绕完成条件持续推进；**目标空间**则先从对话整理出范围、不做什么、验收标准和证据要求，用户确认版本，再按任务关系推进。在需要决定时，可以看这个问题挡住了多少个执行单元；验收时可以沿节点查产物和验证结果。

**优势。** 假设同时有三个问题：改按钮颜色、允许访问测试数据、确认是否兼容旧版接口。后者可能挡住前端、后端和测试三路人。按阻塞范围给人排队，比谁最后发消息谁排第一更有用。这个例子是对产品机制的解释，不是实测分诊准确率。

**代价。** 官方文档称，助手提问只能由派活的人回答；若他离线，团队里别人看得见也未必接得住。文档所述的本机自动化只在 Mira 运行时触发，错过不补跑。这与云端常驻助手差异很大。主产品[官网 FAQ 明确答复「不开源」](https://mira.pro/writing/zh/agent-orchestration-orca-t3-code-mira)；[单独公开的 Computer Use 工具](https://github.com/mirasim-ai/computer-use)不代表整个工作台开源。UNVERIFIED：公开材料不足以确认内部队列、重试去重和分诊算法。

来源：[Mira Bot、助手与事项](https://mira.pro/docs/zh/bots) · [自动化与目标空间](https://mira.pro/docs/zh/orchestrate)。Mira 的横评只用来核对它自己的产品声明，其他两家以上游资料为准。

### 5.4 Tutti：让一张卡带着能跑起来的开发环境去审查

```text
你说目标 → 负责人（CTO）追问、拆卡、指派         或者你自己排好 Ready
                                ↓
                   合适的空闲队员领取一张卡
                     ├─ 独立分支和目录 → 分配端口 → 按需启动服务、预览
                     ├─ 遇到选择 → 卡片标记 Needs you → 人在卡片上答复
                     └─ 交报告和改动 → Review → 退回修改 / 批准
                                                   ├─ 不走 PR：批准即 Done
                                                   └─ 走 PR：等合并才 Done
```

**官方说明。** Tutti 区分「谁来做」和「按什么顺序做」。项目的 AI 负责人按队员专长拆卡、指派，你也可以关掉自动接单，自己排优先级。每名 AI 队员一次只接一张卡。角色和专长可通过仓库里的 `tutti.toml` 共享，队员跨卡积累的笔记则默认留在本机，可查看、编辑和撤销。

重复流程另有自动化规则。程序从上到下取第一条匹配规则，按顺序执行步骤。比如支付缺陷卡先交后端队员，再跑项目检查，最后才开合并请求（PR）。规则能保证检查这一步排在开 PR 之前；要求队员「先写失败测试再修复」如果只写在任务描述里，审阅者仍要看测试证据。

**比只分工作目录多解决了什么？** 假设两条分支都要启动前端和支付模拟服务。即使文件完全分开，两套服务仍可能争同一个端口，或把订单写进同一张表。Tutti 为会话分配 `TUTTI_PORT` 等端口，项目启动命令要实际使用它们。项目还可用 `TUTTI_SESSION` 给测试库命名，在准备时建库、归档时清理。**端口由产品分配，数据库隔离要项目自己配。** 审阅者能直接试用对应预览，发现问题就在差异行上评论，批量发回给原助手。

**检查点、批准和合并是三件事。** 有文件变化的回合结束后，Tutti 用隐藏的 Git 引用保存检查点。恢复前应先中断写入；恢复只改工作副本文件，不倒退分支提交，更不能撤销数据库写入。普通本地流程默认由人批准；有 PR 的卡即使已获批，PR 未合并或直接关闭仍留在 Review。自动化可显式配置自动批准和合并，二者是不同设置。规则中的 `verify` 步骤失败会把输出末尾退给队员，至多退回两次，共尝试三次。这是特定步骤的返工限制，不能外推为所有任务的容错保证。

**适用边界。** 官方列出 macOS、Windows、Linux 桌面端。Claude Code 和 Codex 是原生聊天，团队功能需要其中之一；Gemini CLI、OpenCode、Aider 和自定义命令走终端。缺少状态钩子时，通用适配器可用提示符正则和静默时长推断是否在等人。一个安静编译了 30 秒的进程也可能仍在工作，所以这类信号适合提示人查看，不能拿来自动验收。

**成本与信任。** 个人方案可以看规则，运行自动化需 Team 或 Enterprise。自有执行机要开着 Tutti；本地定时规则错过后启动时补跑一次，与 §5.3 的 Mira 不同。另有可选 Tutti Cloud，能在其服务器临时克隆仓库处理符合条件的 GitHub Issue，不能把本地模式的隐私说明照搬过去。对仓库带入的启动命令，Tutti 按项目和内容记住批准，只采信主工作目录的配置，助手在自己分支里改配置不会直接生效。**判断：** 这能限制谁改启动流程，却不能把运行在本机的命令变成沙箱。

来源：[团队与记忆](https://tutti.build/docs/concepts/team/) · [负责人](https://tutti.build/docs/concepts/lead/) · [看板](https://tutti.build/docs/concepts/board/) · [工作副本和端口](https://tutti.build/docs/concepts/worktrees/) · [项目配置](https://tutti.build/docs/guides/tutti-toml/) · [会话与适配器](https://tutti.build/docs/concepts/conversations/) · [检查点与审查](https://tutti.build/docs/concepts/review/) · [规则、返工与合并](https://tutti.build/docs/guides/automations/) · [本机与托管执行](https://tutti.build/docs/guides/automated-team/) · [配置授权](https://tutti.build/docs/concepts/trust/) · [平台与账号](https://tutti.build/docs/faq/)。

### 5.5 Divisi：把「请外援」做成 Codex 的一组工具

```text
Codex 看分工指南，写清范围、交付物、检查办法和停手条件
  │ 通过 MCP 调用 delegate（MCP 在这里是调用工具的接口）
  ▼
Divisi 读 workers.json → 落盘保存作业 → 启动独立后台控制进程 → Worker CLI
  │                                                            │
  ├─ 等待期内结束：直接返回结果                                 │
  └─ 等待期满：先给 job_id，稍后查状态或取消       ← 写日志、退出状态和改动摘要
                            ↓
                Codex 看完整差异、重跑检查 → 接受、返工或换人
```

**源码。** 在 Divisi 里，Codex 仍是协调者，受托干活的外部命令行工具叫 Worker。给 Codex 读的 Markdown 技能讲「怎么分工」，插件负责「怎么调用」。比如技能建议能独立验证的小改动可交给 Grok，大范围、长上下文工作可考虑 Kimi；如果写委派说明比自己动手还慢，就别派。这是作者的路由建议，不是同题测得的模型排名。

**一个很小但实用的插件设计。** `list_workers` 给协调者看可选参数和允许值，隐藏各家启动语法。同样是 `effort=high`，随包配置给 Grok 传命令行参数，给 Kimi 设置进程环境变量；值不在允许列表内，启动前即拒绝。已有 `plain` 或约定的 `jsonl-events` 输出格式时，新 Worker 可以主要靠注册项和技能接入。能打印 JSON 不等于符合该事件格式，更不能由此推断支持中途追问、逐条审批或恢复原生会话。

**关掉窗口、等不及、要求停止，含义都不同。** `startDelegation` 先写本机作业记录，再启动独立的 `job-runner`。`wait_seconds` 只限定这次工具调用等多久，不是 Worker 的执行时限。原 MCP 服务退出后，新服务可在同一状态目录用 `job_list` 找回作业，`job_status` 查进程存活与近期输出，`job_result` 取结果。要停止正在执行的作业，调用 `job_cancel`；要清理已结束作业的工作副本，调用 `job_cleanup`。能重新找到仍在运行的进程，不等于机器断电后能从中断指令继续执行。

**为什么 `completed` 不等于通过验收？** `job-runner.ts` 在正常收尾路径按退出码写状态。`serve.test.mjs` 让模拟 Worker 打印 `FAILED marker` 却正常退出，期望 `completed`；另一个打印 `SUCCESS` 却以 7 退出，期望 `failed`。两者都保留原文。前者说明命令正常结束，不说明修复有效。是否合并由 Codex 和用户根据差异与复验决定，插件本身不代为合并。

**代价。** 技能建议长任务和并行任务用 `worktree`，但 `delegate` 省略 `isolation` 时实际默认是 `in_place`，直接在指定目录工作。选 `worktree` 则从已提交的版本创建独立分支，收尾时可把改动保存为快照提交。代价是主目录里尚未提交的复现脚本不会自动跟过去。另一个容易忽略的细节：随包 Grok 配置带 `--yolo`，注册表文档说明 Kimi 打印模式会自动批准工具。**能事后审查补丁，不代表事前拦得住外部操作。** 对敏感任务要另设低权限执行环境。

来源（固定到同一提交）：[分工技能](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/skills/delegating/SKILL.md) · [复验与返工指南](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/skills/delegating/references/workflow.md) · [随包 Worker](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/workers.json) · [注册表与输出契约](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/docs/worker-registry.md) · [MCP 入口及取消逻辑](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/src/cli.ts) · [后台运行器](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/src/job-runner.ts) · [退出码、跨会话、取消与隔离测试](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/test/serve.test.mjs)。

## 6. 用同一个事故检验八种设计

假设支持同学报告「同一订单点两次支付，账单可能扣两次」。下面是**选型推演**，不是八款产品各自默认会做的事。原始材料先脱敏，只用模拟支付环境，禁止真实扣款。

```text
脱敏样本 + 验收条件：同一订单并发重试，只产生一笔有效扣款
  ├─ A：分析日志，区分重复请求与重复扣款 ─┐
  └─ B：写一个修复前会失败的并发测试 ────┴→ C：一名写入者改代码
                                             ↓
                     独立验证同一提交：旧版失败、新版通过、正常支付不受影响
                                             ↓
                           人看证据与回滚方案；另行授权才允许发版
```

| 换一套入口 | 我会怎么组织这件事 | 专门制造一个意外，看它怎么处理 |
|---|---|---|
| Grok Bot | 让采集 Bot 根据支持事件准备材料，复核 Bot 检查证据，先只交草稿 | 给角色换名字后，共享浏览器是否还登录着敏感账号？依据共享电脑模型，不能把改名当隔离 |
| Dot | 让 Dot 持续跟进，把明确的复现条件交给单独的 Codex 任务 | 暂停 Dot，再查独立任务。若它还在跑，必须去任务本身停止 |
| Multica | 工单写清验收条件，分开调查、修复和审查，依赖解除后再唤醒负责人 | 中途改派；确认旧运行是否仍有写权限，不能只看头像已经换人 |
| T3 Code | 同一线程保留调查脉络；明确需要接管的复核用 T3 委派线程 | 换厂商，让接手者指出具体失败样本。只在旧附件里出现的证据应重新提供 |
| Orca | 两个工作副本尝试不同修法，统一用同一套测试选方案 | 让旧派发的报告迟到。核对派发号、实际进程与产物版本，而不只看绿色状态 |
| Mira | 把验收条件写进目标版本，按阻塞关系处理决策，再看各节点证据 | 派活者离线，或定时点关闭本机应用；确认谁能答、哪些检查需人工补做 |
| Tutti | 前端防双击、后端防重复扣款各开一卡，分配不同端口和测试库，在各自预览中复现，最后联测 | 批准后把 PR 关闭但不合并；卡应留在 Review。再检查恢复文件后，测试库里的模拟扣款是否仍在 |
| Divisi | 让 Codex 把并发测试交给独立 worktree 中的 Worker，自己检查幂等逻辑，取回测试后在修复前后各跑一次 | 等待期满只拿到作业号就关会话；新会话先查原作业，不重复派发。即使显示 `completed`，仍核对扣款笔数 |

**用「停」字就能测出五种语义。** 停未来排程、暂停协调者、改变业务状态、停止受管子任务、确认进程退出，分别作用在不同对象上。以上任何一种都不能自动撤回已经发出的邮件、已经合并的代码或已经发生的扣款。

## 7. 从这些系统里，最值得带走的五个判断

### 7.1 先画依赖，再数 Agent

假设日志分析 8 分钟、复现 12 分钟、修复 15 分钟、验证 5 分钟。前两项独立，后两项必须顺序完成。单人串行 `8+12+15+5=40` 分钟；理想并行 `max(8,12)+15+5=32` 分钟。若拆解、交接和合并多花 10 分钟，总耗时反而是 42 分钟。这是算例，不是产品基准。

因此并行最值得用在独立调查、不同假设对照和可分开验收的模块上。若要让三个人都改同一段支付状态机，先想清楚是要三套备选方案，还是想合并三份改动。前者适合隔离竞赛，后者通常先明确接口与写入者更划算。

### 7.2 聊天历史不能替代交接单

Codex 能裁剪历史，T3 跨厂商会取舍，Dot 的不同任务并不自动同步所有对话。比起塞给下一个模型几百条聊天记录，更可靠的交接可以只有六行：

```text
目标：同一订单并发重试只产生一次有效扣款。
范围：只改支付服务；不改客户数据，不发布。
基线：仓库、分支、提交号；复现脚本与脱敏样本位置。
发现：修复前的失败命令、日志、仍不确定的假设。
交付：补丁提交号、修复后同一测试和回归测试的结果。
交接：谁有写入权，谁验收，哪个决定还在等待谁。
```

### 7.3 任务重试成功，不代表外部动作只发生一次

```text
第一次：发送通知 → 外部服务已经接收 → 回执丢失
第二次：直接再发 → 客户可能收到两封
更稳妥：先查外部记录，或用同一个业务幂等键重试；查不清则请人决定
```

Multica 的领取凭据、T3 的命令回执、Orca 的派发号，都在保护各自管理的那一段状态。它们不能代替支付方或邮件服务的去重。**尝试编号**每次重试应不同，方便追查；同一笔业务动作的**幂等键**却应保持不变，让外部系统知道这是同一件事。若外部系统既不能去重也不能查询，超时后不要让 Agent 盲目再做一次。

### 7.4 一定要把「批准做动作」和「验收结果」分开

允许执行一次测试，不代表测试通过。人工审核补丁，也不代表此前的命令都由人批准。你本地 Multica 的 [Codex 适配器](../../../multica/server/pkg/agent/codex.go#L2978) 会自动接受命令执行、文件修改等审批请求；[安全说明](../../../multica/apps/docs/content/docs/security-model.zh.mdx#L10)明确建议在 daemon 外面建立隔离。该快照的 [macOS / Linux 策略](../../../multica/server/internal/daemon/execenv/codex_sandbox.go#L98)还要结合[版本阈值](../../../multica/server/internal/daemon/execenv/codex_sandbox.go#L34)和[判断函数](../../../multica/server/internal/daemon/execenv/codex_sandbox.go#L300)看：该提交里 macOS 修复版本阈值为空，判断函数返回 false；macOS 和 Linux 在这条默认策略路径都选 `danger-full-access`。这是源码默认值，不是对你当前进程的检测。

实际选择上，独立对话解决思路串扰，worktree 解决工作目录互踩，专用低权限用户或受限容器/虚机配合独立凭证才处理资源访问。三个层次各管一件事。尤其是无人值守场景，不要把个人主账号的全部权限交给一个自动接单的进程。

### 7.5 接入新 Agent 时，先问插件到底看得见什么

```text
Tutti 通用终端：一段时间没输出  → 可能在等人，先提示查看
Divisi 后台作业：程序以 0 退出  → 进程正常结束，交回结果
Tomcat ACP：收到本轮结束原因  → 这一轮已结束，核对结果与后台活动
项目验收：约定的检查通过      → 这份成果满足了哪些明确条件？
```

**对自研编排器的建议。** 这四条是不同证据，不能都翻译成一个绿色的「完成」。参考 Tutti，把项目如何启动、分配资源、验证和收尾写成可审查的配置；参考 Divisi，把通用参数如何翻译交给插件，把选人经验写成技能。以 Tomcat 为例，它的 [ACP 适配器](../../tomcat/src/api/acp/adapter.rs#L99)能区分结束和中断，而[实际工作在共享服务](../../tomcat/src/api/acp/forwarder.rs#L24)。既然能拿到结构化信号，就别退回去猜终端；只有终端信号时，明确标注「待确认」，不要替用户签收。

**再把 §3 和 Divisi 连起来看。** 假如外层托管 Codex，Codex 又通过 MCP 委派了一个后台作业，那么即使外层已关闭 Codex 的原生子线程功能，也不能据此断定没有其他写入者。这是两种不同的派活路径。对要求「停止全部」的任务，外层应能按作业号追踪、取消并核实这些外部作业；做不到时，就别开放这条委派路径。这里是组合推演，不是对本地 Multica 已启用 Divisi 的断言。

## 8. 怎么选、怎么继续读源码

**如果只是想自己用：** 以跨模型接力、手机接管为主，先试 T3 Code；以多分支试错、比较补丁为主，先试 Orca；更希望系统主动分工、按待决事项找你，先试 Mira。想把项目环境、卡片、预览和 PR 连起来，先试 Tutti；已经以 Codex 为主，只想把独立小块交给其他 CLI，先看 Divisi。工作本身跨天跨人、有负责人和审查历史，先试 Multica。需要的是离开电脑后持续跟进，则先从 Grok Bot 或 Dot 中选一个，再看是否还需要专门的工程工作台。

**如果想弄懂你手上这套实现：** 先读 [Multica 为什么关掉内层派生](../../../multica/server/internal/daemon/execenv/codex_multi_agent.go#L15)，再读 [Codex 如何选 V1/V2](../../../codex/codex-rs/core/src/config/mod.rs#L1595)，然后看 [Multica 如何过滤子线程通知](../../../multica/server/pkg/agent/codex_test.go#L2271)。最后对照 T3 的两类子任务、Orca 的派发回报检查。带着一个问题读就够了：**谁有资格宣布这件事已经完成，他手上有哪些证据？**

**若考虑二次开发，区分可读源码与使用许可。** 本地 [Codex](../../../codex/LICENSE) 为 Apache-2.0；[T3 Code](https://github.com/pingdotgg/t3code/blob/ffe28430ab9dd5918e8648233f59c0caccb71c49/README.md#license) 和 [Orca](https://github.com/stablyai/orca/blob/e28abbea41d3c783cafb7c9104f0d104d2fd53f9/LICENSE) 源码为 MIT，品牌权利另看条款。本地 [Multica License](../../../multica/LICENSE#L11) 在 Apache-2.0 之外有附加条件，单一组织内部使用、对外托管、嵌入商业产品、品牌与署名、企业版目录需分别看，不能当作纯 Apache-2.0。Mira 主产品按厂商声明闭源。[Tutti 最终用户许可](https://tutti.build/legal/eula/)明确其为专有软件，个人可免费使用不等于可改造、转售或替他人托管；[Divisi 的 MIT 许可](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/LICENSE)适用于插件本身，外部 CLI 和模型服务另看各自条款。这里是阅读提示，不是法律意见。

### 版本与复核记录

| 对象 | 取证范围 | 能支持的结论 |
|---|---|---|
| 本地 Codex | `a20fe6335f960a350483d0079db2ec281c68202c`，2026-10-02 | Rust 实现和协议测试定义；未运行 Codex 测试或真实模型 |
| 本地 Multica | `1dc707df00775ab8d7bca4c7d235047e3c102d62`，2026-11-30，`feat/tomcat-agent` | 本地集成分支的 Go、SQL、文档和下列单元测试；不等同于所有上游部署 |
| T3 Code / Orca | 本文链接固定到 `ffe28430ab9d` / `e28abbea41d3`；用户文档为访问时版本 | 静态检查选定的提交、回报路径与决策门测试定义，未运行应用 |
| Tutti | 调研时[官方文档](https://tutti.build/docs/)页头标注下载版 `0.2.7`；许可页更新于 2026-11-05 | 依据公开契约区分本机、公司执行机和可选托管模式；未运行桌面端，未审计内部调度实现 |
| Divisi | [插件版本 `0.1.2`](https://github.com/Realevernever/Divisi/blob/03436617d63080cf28b5c4b9b749bca31d6da237/package.json)，[提交 `03436617d630`](https://github.com/Realevernever/Divisi/commit/03436617d63080cf28b5c4b9b749bca31d6da237)，2026-07-21 | 静态核读技能、注册表、启动、收尾和上游测试断言；未执行该测试套件或调用真实 Worker |
| Grok Bot / Dot / Mira | 上述官方文档、厂商声明及 OpenAI 系统卡 | 产品公开行为。未进行云端黑盒实测；内部算法、部署拓扑不按类比推断 |

下面的命令在 Multica 的 `server/` 目录执行，使用本机 Go 工具链和已有依赖，不启动真实 Agent。结果：两个包均 `PASS`，退出码 0；只统计 8 个顶层测试，不把参数化子用例重复计数。工单改派、数据库重领和真实断线恢复是源码分析，不在这次测试覆盖内。

```bash
GOPROXY=off GOTOOLCHAIN=local go test -mod=readonly -count=1 -v \
  ./internal/daemon/execenv ./pkg/agent \
  -run '^Test(PrepareCodexHomeMultiAgentVersion|EnsureCodexMultiAgentConfigEmptyFileWritesAgentsDisabled|EnsureCodexMultiAgentConfigStructuredV2|CodexMultiAgentEnabledTruthy|CodexMultiAgentEnabledFalsy|CodexRawTurnCompletedFromSubagentIgnored|CodexTurnNotificationGateIgnoresSubagentTurnStarted|CodexRawItemAgentMessageFinalAnswerFromSubagentIgnored)$'
```

本地证据链接按 `tomcat-agent`、`codex`、`multica` 三个仓库同级的布局编写；§7.5 的 Tomcat ACP 引用基于 `tomcat-agent` 的 `3a3ac9df129e`。换版本后行号可能漂移，可按文中符号或测试名定位。
