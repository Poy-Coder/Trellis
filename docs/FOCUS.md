# 找回进度和下一步

「工作总览」把需要核对的回报和当前任务放在一起。先核对已交付的内容，再决定要验收、继续还是移交。标题只用于显示和搜索。

## 项目跟进

在「项目与收件箱」点「进入项目任务」，或在「任务看板」按项目筛选。任务卡显示标题、进度、执行端和已有的下一步。展开「关联与回报」核对前置任务、关联会话及回报。

### 关联依据

用户确认的关系优先。会话里的相似用词、同一工作区和曾经提到的文件都只是线索。不同任务共用一个会话时，先按用户的具体请求、时间和交付物区分。

### 执行近况与核验回报

原端清单按已勾选、未结和阻塞汇总。最近一天的回报可提供核验线索。执行端报告核验成功不代表用户已验收。需要补证据时，复制核对要求，先从本地结果和后续记录查证。

### 什么变化会提醒

工作台关注有明确依据的中断、近期回报缺口和未结清单。超过一段时间没有新记录只说明需要核实。先检查客户端是否仍在执行，避免重复派单。

## 试一次中途切换

1. 在「任务看板」找到当前任务，点「更多 → 暂存」，写下接续日或下一步。
2. 回来后按「已暂存」筛选，核对任务和关联记录，再点「恢复任务」。
3. 要换执行端时，可先看「交接草稿」，按需另行授权。完整流程见[使用手册](DESKTOP.md#用交接工单换-agent)。

## 哪些信息值得占用注意力

「建议先看」每次显示一项，按受阻、待验收、进行中和待办排序，同一状态下优先显示最近更新的任务。已暂存、隐藏和完成的任务可在完整列表查找。首页直接复用任务列表的状态与操作。

「全部会话」会折叠部分后台子会话。搜索仍覆盖未展开的记录。来源页的数字只统计实际读到的本地会话，MCP 引用保留在会话列表中。

## 怎样把记忆放回正确的任务

先核对任务关联、决定来源和当前适用范围。只有同名、缺少来源或信息冲突时保留为线索。共享已验证的方法时去掉项目金额、账号和私人内容。详见[经验复用](REUSE.md)和[检索范围](INTEGRATION.md#主动检索与查询足迹)。

## 研究和社区实践如何影响设计

| 发现或参考 | 在 Trellis 中的取舍 |
| --- | --- |
| [Leroy 与 Glomb 的四项研究](https://www.washington.edu/news/2018/01/16/task-interrupted-a-plan-for-returning-helps-you-move-on/)讨论了返回计划对打断后注意力残留的影响。[Trafton 等人的实验](https://www.sciencedirect.com/science/article/pii/S1071581903000235)研究了中断前准备与任务恢复。 | 把当前进度、下一步和返回入口放在一起。有现成记录就复用，需要补充时才手写。 |
| [编程任务的恢复线索研究](https://www.microsoft.com/en-us/research/publication/evaluating-cues-for-resuming-interrupted-programming-tasks/)比较了不同恢复线索。[cmux](https://github.com/manaflow-ai/cmux/blob/main/docs/notifications.md)提供从提醒回到对应工作位置的路径。 | 让问题直接通往原会话、产物或决定，减少从时间线反推来龙去脉的步骤。 |
| [Fitz 等人对手机通知分批投递的研究](https://www.sciencedirect.com/science/article/pii/S0747563219302596)提供了减少打断的线索。[Linear](https://linear.app/changelog/2021-06-17-inbox-snooze-and-easier-issue-merge)支持稍后提醒及活动后返回，[GitHub](https://docs.github.com/en/subscriptions-and-notifications/how-tos/viewing-and-triaging-notifications/managing-notifications-from-your-inbox)区分留待处理和完成。 | 让用户决定何时安静、何时再看。推迟提醒不改变工作状态。手机研究无法确定本项目最适合的时长。 |
| [Beads](https://github.com/gastownhall/beads)按未完成依赖筛选可做工作。 | 复用 Hub 的依赖关系，先排除做不了的工作，再看哪些任务能带动后续工作。 |
| [Lost in the Middle](https://arxiv.org/abs/2307.03172)观察到部分长上下文任务对信息位置敏感。[MemGPT](https://arxiv.org/abs/2310.08560)探索分层管理上下文。[Claude-Mem](https://github.com/thedotmack/claude-mem/blob/main/docs/public/usage/search-tools.mdx)提供逐步展开检索。 | 先交付任务现状和下一步，随后提供少量带来源的摘要，仅在需要时读取原文。 |
| [LongMemEval](https://arxiv.org/abs/2410.10813)考察时间推理、知识更新与证据不足时的回答。[Graphiti](https://github.com/getzep/graphiti)关注随时间变化的事实及来源。 | 先排除旧快照和错误归属，再检查候选，拒绝在冲突时替用户选答案。沿用已有 SQLite 和明确的任务关系，未引入新的在线服务。 |

## 怎样判断升级是否有用

自动测试覆盖状态排序、手动隐藏、暂存、标题与任务状态的区分、交接与授权。要评估实际收益，可以选两组难度相近的真实工作，交替用原流程和新版，各记录几次中断。手工记录从回来，到找对原会话并说出下一步所需的时间、期间打开的页面数、无效提醒和错过的关键问题。比较各组中位数，同时逐条复核漏报和错误引用。若出现漏报或错误引用，先查关联规则，再考虑缩短清单。未添加后台行为采集。
