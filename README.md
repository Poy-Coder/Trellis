<p align="center"><img src="crates/desk/icon.png" width="72" height="72" alt="Trellis 标志"></p>

<h1 align="center">Trellis</h1>

<p align="center"><strong>让分散在不同 AI 中的工作保持连续。</strong></p>

<p align="center">
  <a href="https://github.com/Poy-Coder/Trellis/releases/latest">下载 Windows 和 macOS 版</a> ·
  <a href="AGENTS.md">给 Agent 的速读版</a> ·
  <a href="docs/DESKTOP.md">使用手册</a> ·
  <a href="docs/INTEGRATION.md">接入 Agent</a> ·
  <a href="README.en.md">English</a>
</p>

**一个月前的任务，你可能已经忘了。Trellis 还记得。**

上个月，你和 Claude Code 定了预算口径，又让 Codex 做了表。今天客户来催，你只记得一句「上次好像改过」。

打开 Trellis，从项目里找回当时的决定、改过的文件和没做完的事。原来，**保留原币种**早就定了，**验收清单**还没交。换一个 Agent，也能带着这两条接着做。等到预算超了、必须取舍时，再带着方案来找你。

Trellis 是一个本地优先的人机协作工作台。**人做人的工作，Agent 做 Agent 的工作。** 人定方向、做取舍、验收结果，Agent 查证、执行、自检。你可以暂时放下一件事，不必一直把它记在脑子里。

打开后从三个入口开始。**工作**收拢要决定和验收的事项，自动心跳按组查看。做到一半的任务可以搁置或放弃，随时找回。**积累**找回用过的技能和有依据的检查方法。**清理**按会话盘点产物，集中核对过期规则和重复内容。详见[桌面使用说明](docs/DESKTOP.md#每天从哪里看起)。

**从项目接着做**　Trellis 按工作目录和实际操作归组，遇到多个目标会提醒你核对。打开[项目详情](docs/FOCUS.md#项目跟进)，回看历程和决定，沿着路线图找下一步。可选的[智能项目理解](docs/FOCUS.md#智能项目理解)默认关闭。使用外部服务需要单独授权，模型只提供待核对的建议。

[![原生工作总览，使用演示数据](docs/screenshots/desk-overview.png)](docs/DESKTOP.md#每天从哪里看起)

[任务看板](docs/screenshots/desk-board.png) · [管理助手](docs/DESKTOP.md#用管理助手查进度整理任务) · [深色外观](docs/screenshots/desk-dark.png) · [接入来源](docs/screenshots/desk-clients.png)

## 今天，Trellis 能做什么？

| 你想少操的心 | Trellis 能帮上的忙 |
| --- | --- |
| 追进度、找文件 | 从 Codex、Claude Code 等 **8 种客户端**只读汇总本机记录。按[项目](docs/FOCUS.md#项目跟进)查看决定、未落实的约定和进展，回到原会话找交付文件。日常整理无需模型。 |
| 反复确认 | 点「助手」看需要你决定、回复或验收的事项，按 `Ctrl+J` 直接提问。自动心跳和重复转发归组显示，可在「已整理」查看。 |
| 重讲背景 | 把决定和下一步写进[交接工单](docs/DESKTOP.md#用交接工单换-agent)。接入同一 Hub 的 Agent 可用 [MCP](docs/INTEGRATION.md#按任务取回上下文) 查授权任务和自己可见的已采纳记忆。上报 `done` 后仍由人验收。 |
| 从头找工具 | 有明确成功记录时，可按同类已完成任务[推荐技能或插件](docs/AGENT_CAPABILITIES.md#找回以前用过的能力)。换客户端后，按接手方实际可用的能力推荐。 |

**记录换了地方，也能有据可查。** Codex 的历史目录迁移后，可以在接入来源显式选择实际本机目录。对已知旧目录和匹配会话编号，Trellis 会安全定位索引所指向的新位置，不跟随目录联接。交付文件可保存定位指纹，搬移后仅在你指定的文件或有限目录内找匹配；没有强证据或有歧义时，需要人工核对，不自动删除。

**远程 Agent 也可以上报进展。** 通过[会话上报协议](docs/SESSION_FEED.md)接入经授权的工作摘要，刷新同一稳定会话编号，并核对它的项目归属。只读取已上报的记录，不会自动同步云端全部聊天，也不会凭摘要擅自完成原任务。

## 我们的终极目标

**让人用更少的精力，和 Agent 一起把事情做得更好。**

**尽量少操作，也尽量少操心。** 你定方向、做取舍、验收成果。找回依据、接上进度、记住上次踩过的坑，应该由 Trellis 和你授权的 Agent 在工作过程中完成。即使你从不整理知识库，也应该能用上自己的积累。

一件事可以隔一个月再做，也可以换好几个 AI 来做。只要记录还在，你就能找到上次停在哪里、为什么这么做、下一步该做什么。

**新来的 Agent，也应该少踩一次同样的坑。** 比如核对预算时，先按币种核对小计，再查汇率和舍入差异。这样的做法，只有反复验证能明显省时或减少返工，才值得传给做同类工作的 Agent。各自的私人记忆仍然分开。

Trellis 还在成长。它能找回用过的工具，也能让 Agent 按共同的协作规则先查再问。它还不能自动判断哪套做法更有效，再把它教给新 Agent。本机记录不全时，也可能漏掉进展或关联错任务。

## AI 可以更换，你的积累始终属于你

一份预算表交付了，你花时间纠正过的错误、取舍的理由、最后用来验收的几个步骤，也值得留下。下个月换一个 AI 做表，你应该能用上这些经验，省去再教一遍的工夫。

**作为中立平台，Trellis 的目标是让你自己掌握这些积累。** 你应该能核对出处、纠正和带走记录，决定哪些只留给自己，哪些可以交给指定的 Agent。即使以后不用 Trellis，也能读懂并继续使用它们。

**如果下次少了这条记录，你或你的 Agent 会重复哪一步，或做错哪个决定？** 我们从这个问题出发，判断[哪些经验值得留下，什么时候用得上](docs/REUSE.md)。

**让 Agent 互相请教**　在支持[经验问答](docs/DESKTOP.md#让-agent-互相请教)的工作台和 Hub 中，你可以只放行一个问题，也可以提前指定谁能向谁请教、限哪项任务。回答只需说明做法、依据和适用范围，各端私人记忆仍然分开。

**工作方法实验**　在「工作方法」中按需开启执行端复盘。Agent 可以随交付提交核验过的做法。验收后，同项目原执行端可以按授权试用。跨客户端共享仍由你确认。[了解复用范围](docs/AGENT_CAPABILITIES.md#随任务积累)

## 下载与试用

[Trellis v0.22.0](https://github.com/Poy-Coder/Trellis/releases/tag/v0.22.0) 的改动见[更新记录](CHANGELOG.md)。请按系统和处理器选择下载文件，可用 [SHA256SUMS.txt](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/SHA256SUMS.txt) 核对文件。

| 电脑 | 下载文件 |
| --- | --- |
| Windows x64 安装与升级，推荐 | [Trellis-v0.22.0-windows-x64-setup.exe](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/Trellis-v0.22.0-windows-x64-setup.exe) |
| Windows x64 便携版 | [Trellis-v0.22.0-windows-x64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/Trellis-v0.22.0-windows-x64.zip) |
| Apple 芯片 Mac，macOS 14 或更新 | [Trellis-v0.22.0-macos-arm64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/Trellis-v0.22.0-macos-arm64.zip) |
| Intel Mac，macOS 14 或更新 | [Trellis-v0.22.0-macos-x86_64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/Trellis-v0.22.0-macos-x86_64.zip) |

**本机运行。** 原生桌面、Hub 和 Windows 安装器均用 Rust 编写。系统提供 SQLite 和图形接口。Windows 请先安装系统更新。Windows 程序未签名，Mac 包使用本地签名，未经过 Apple 公证。

- **Windows**　双击安装包。升级 v0.13 至 v0.17 的完整发行包或 v0.18 起带校验清单的原生版时，请先保存工作，确认原程序目录。目录不对时选「否」重新指定。便携版请完整解压到个人可写目录。
- **macOS**　解压后将 `Trellis.app` 拖到「应用程序」。升级前先退出工作台和对应的 Hub，备份数据，再替换应用。[安装与恢复](docs/DESKTOP.md#安装与升级)
- **先用演示数据**　退出已打开的工作台后，Windows 在程序目录运行 `.\Trellis.exe --demo`，Mac 运行 `open -a Trellis --args --demo`。在总览点「助手 → 待我验收」，看板会筛出等你检查的任务。演示模式使用独立数据库，跳过真实客户端扫描。

**Mac 上没有读到 Claude Code 或豆包工作？** 在「接入来源」找到对应客户端，点「选择本地目录」。Claude 桌面版选 `~/Library/Application Support/Claude/claude-code-sessions`，豆包内置工作模式选 `~/Library/Application Support/Doubao`。文件选择框中按 `⌘⇧G` 可输入路径。[自定义目录与读取范围](docs/INTEGRATION.md#自定义目录)

正式模式只读访问本机索引和部分消息。Hub 默认关闭自动采集。开启采集后，经过过滤的快照保存在 `data/`。请勿共享数据目录、旧快照和备份。[数据与隐私](SECURITY.md)

## 支持哪些 Agent

MyAgents、DeepSeek Harness（DSH）、Codex、Claude Code、Gemini CLI、OpenCode、WorkBuddy 和豆包工作均可只读接入。查看本机记录无需 MCP。其他客户端可以[映射本地文件](docs/DESKTOP.md#用接入助手添加其他客户端)或用 [JSON 上报](docs/SESSION_FEED.md)。支持本机 Streamable HTTP 的客户端还可以[注册独立 MCP 身份](docs/INTEGRATION.md#注册自定义-mcp-客户端)，认领授权任务、上报进度并为长任务续报会话状态。

<details>
<summary>每个客户端能读什么、怎么回到原会话</summary>

| 来源 | 接入方式 | 返回原会话 |
| --- | --- | --- |
| MyAgents | 读取本机索引、任务、周期计划和记忆 | 按会话标题搜索 |
| DeepSeek Harness（DSH） | 读取本机会话与任务记录 | 搜索主会话编号 |
| Codex | 读取本地索引、目标、计划和会话片段 | 调用已注册的会话链接 |
| Claude Code | 项目会话、同会话任务、项目记忆和全局指令 | 请求桌面版打开或复制 `claude --resume` 命令 |
| Gemini CLI | 本地项目聊天、待办清单和全局指令 | 复制 `gemini --resume` 命令 |
| OpenCode | 本地 SQLite 会话、待办和全局指令 | 复制 `opencode -s` 命令 |
| WorkBuddy | 本地会话、任务清单、记忆和产物索引 | 请求 WorkBuddy 打开对应会话 |
| 豆包工作 | 独立客户端及豆包内工作模式的本地任务、记忆和交付文件 | 唤起对应客户端并提供原始搜索词 |
| 其他客户端 | 接入助手映射本地文件，或使用 [JSON 上报](docs/SESSION_FEED.md) | 按来源提供的标识手动定位 |
| 支持 MCP 的 Agent | [连接本机 Hub](docs/INTEGRATION.md)，主动上报进度和提交记忆建议 | 取决于执行客户端 |

在「接入来源」查看识别结果。命令行客户端请在原项目目录运行恢复命令。详见[自定义目录](docs/INTEGRATION.md#自定义目录)和[WorkBuddy 与豆包工作](docs/INTEGRATION.md#workbuddy-和豆包工作)。

macOS 上，Codex 和 WorkBuddy 可请求打开原会话，MyAgents、DSH 和豆包工作会尝试唤起客户端，随后可复制搜索词手动定位。

自动识别有读取范围限制。没有本地副本的对话、长会话中未被抽取的片段和含糊指令可能遗漏。原会话定位受客户端版本和系统设置影响。长期维护汇总本机记录，不会连接服务器执行巡检。

</details>

## 常用入口

- [核对文档版本](docs/DESKTOP.md#核对文档版本) · [工作方法复用（实验性功能，默认关闭）](docs/AGENT_CAPABILITIES.md#工作方法实验)
- [项目跟进和提醒](docs/FOCUS.md) · [历史复盘](docs/DESKTOP.md#自动复盘) · [长期维护](docs/DESKTOP.md#单独跟进长期维护)
- [技能与插件](docs/AGENT_CAPABILITIES.md) · [产物与清理](docs/DESKTOP.md#把产物交给原会话或-agent) · [记忆快照与清理](docs/DESKTOP.md#快照与清理)

## 面向开发者

桌面端采用 Rust、eframe 和 egui。`hubd` 提供本机 HTTP 与 MCP 服务。日常汇总无需模型。管理助手和工作经验助手按授权将所选材料发给配置的模型服务。请先核对服务地址和使用范围。

- [构建与测试](docs/BUILD.md) · [接入指南](docs/INTEGRATION.md) · [上报字段](docs/SESSION_FEED.md)
- [贡献指南](CONTRIBUTING.md) · [发布记录](CHANGELOG.md)

Trellis 按 [MIT 协议](LICENSE)开源。[第三方依赖](THIRD_PARTY_NOTICES.md)沿用各自许可证。Trellis 是独立项目，与所列客户端的开发方没有隶属关系。

## 联系作者

欢迎分享你使用 Trellis 的场景。合作交流或不方便公开的反馈，可以通过以下方式联系我。

- **邮箱**　[912523538@qq.com](mailto:912523538@qq.com)
- **微信**　`PrimeY111`。添加微信时请备注来源，例如「GitHub · Trellis」。

使用问题和功能建议请提交到 [GitHub Issues](https://github.com/Poy-Coder/Trellis/issues)，方便大家跟进处理进度。涉及隐私或安全时，请先阅读[反馈说明](SECURITY.md#负责任地报告问题)。
