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

## 今天，Trellis 能做什么？

| 你想少操的心 | Trellis 能帮上的忙 |
| --- | --- |
| 追进度、找文件 | 从 Codex、Claude Code 等 **8 种客户端**只读汇总本机记录。按[项目](docs/FOCUS.md#项目跟进)查看决定、未落实的约定和进展，回到原会话找交付文件。日常整理无需模型。 |
| 反复确认 | 把「等我决定」和「等待反馈」分开。能核实的重复提醒合并显示，执行失败和计划受阻仍然可查。 |
| 重讲背景 | 把决定和下一步写进[交接工单](docs/DESKTOP.md#用交接工单换-agent)。接入同一 Hub 的 Agent 可用 [MCP](docs/INTEGRATION.md#按任务取回上下文) 查授权任务和自己可见的已采纳记忆。上报 `done` 后仍由人验收。 |
| 从头找工具 | 有明确成功记录时，可按同类已完成任务[推荐技能或插件](docs/AGENT_CAPABILITIES.md#找回以前用过的能力)。换客户端后，按接手方实际可用的能力推荐。 |

> **一次真实回放**　我们用同一份工作区记录（6 个来源、527 个会话）对比[提醒和折叠规则](docs/FOCUS.md#哪些信息值得占用注意力)调整前后的变化。「继续工作」默认展开的待确认卡片从 **21 张减到 15 张**。3 张重复记录被合并，另 3 张可以展开查看，66 条手动标记全部保留。这次测的是页面上要看多少张卡片，实际节省的精力还需长期验证。

![演示工作区里，预算口径已经确定，验收清单仍待提交](docs/screenshots/desk-project-thread.png)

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

**开发版实验**　在「技能与插件 → 工作方法 · 实验」点[开启随任务积累](docs/AGENT_CAPABILITIES.md#随任务积累)。接入 MCP 的 Agent 可以随交付留下核验过的做法。你照常验收，下次原客户端接手同项目的匹配任务就能试用。跨客户端共享仍由你确认。默认关闭，无需给 Trellis 配置模型。

## 下载与试用

[Trellis v0.18.0](https://github.com/Poy-Coder/Trellis/releases/tag/v0.18.0) 的改动见[更新记录](CHANGELOG.md)。请按系统和处理器选择下载文件，可用 [SHA256SUMS.txt](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/SHA256SUMS.txt) 核对文件。

| 电脑 | 下载文件 |
| --- | --- |
| Windows x64 安装与升级，推荐 | [Trellis-v0.18.0-windows-x64-setup.exe](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/Trellis-v0.18.0-windows-x64-setup.exe) |
| Windows x64 便携版 | [Trellis-v0.18.0-windows-x64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/Trellis-v0.18.0-windows-x64.zip) |
| Apple 芯片 Mac，macOS 14 或更新 | [Trellis-v0.18.0-macos-arm64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/Trellis-v0.18.0-macos-arm64.zip) |
| Intel Mac，macOS 14 或更新 | [Trellis-v0.18.0-macos-x86_64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/Trellis-v0.18.0-macos-x86_64.zip) |

**先试试交接。** Windows 在程序目录运行 `.\Trellis.exe --demo`，macOS 运行 `open -a Trellis --args --demo`。打开「任务看板」，点一条任务，选择「生成交接工单」。演示模式跳过真实客户端扫描。

**升级前**　工作台与 Hub 请成套更新。Windows 可用安装包选择旧目录原地升级。Windows 版未签名，Mac 版未经过 Apple 公证，请先核对校验值。[安装与恢复](docs/DESKTOP.md#安装与升级)

> **首次正式启动前请注意**　工作台会读取支持的本机会话索引和部分消息，Hub 默认关闭自动采集。手动采集或开启自动采集后，过滤过的记忆快照保存在 `data/` 中。旧快照及备份可能含原文。请在可信的个人电脑上使用，避免把该目录放在共享盘或提交到 Git。详见[数据与隐私](SECURITY.md)。

<details>
<summary>Windows 和 macOS 安装、升级与切换演示模式</summary>

**Windows 升级不用先删旧版。** 下载区有 `-setup.exe` 时，双击它，核对旧版所在文件夹，保存工作后点「升级并打开」。以前用 ZIP 解压的版本也可以原地升级。没有自动找到时，点「选择文件夹」，选择原来的 `Trellis.exe` 所在目录。原来的任务、设置和快捷方式会保留。[了解备份与恢复](docs/DESKTOP.md#安装与升级)

v0.12.0 及更早版本的 Windows 下载只提供 ZIP。手动升级请退出工作台并停止对应的 Hub，备份 `data/`，把新版程序和 DLL 一起解压覆盖到原目录，保留原来的 `data/`。从 0.9.0 之前的版本升级时，若旧的 JSON 上报使用 `workbuddy` 或 `doubao`，请按[接入说明](docs/INTEGRATION.md#workbuddy-和豆包工作)更换来源标识和文件名。

### macOS

解压后把 `Trellis.app` 拖到「应用程序」。升级时先退出工作台并停止对应的 Hub，拖入新版后选择「替换」。Mac 包使用本地签名，未经过 Apple 开发者签名和公证。打开前请核对来源与校验值，遇到安全提示时参阅 [Apple 的说明](https://support.apple.com/zh-cn/102445)，也可以[从源码构建](docs/BUILD.md)。

首次试用可在终端运行 `open -a Trellis --args --demo`。关闭窗口后工作台留在后台，点程序坞图标可唤回。按 `⌘Q` 退出工作台，再正常打开进入正式模式。数据保存在 `~/Library/Application Support/Trellis/data/`，密钥保存在钥匙串。

### Windows

1. 使用安装包时，如想先看演示，请取消勾选「完成后打开工作台」。使用 ZIP 时请完整解压到个人可写目录，保留同目录的程序和 DLL。Windows 版未签名，需要 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。
2. 在安装目录打开 PowerShell，运行 `.\Trellis.exe --demo`。演示库和正式库分开，演示模式跳过真实客户端扫描。
3. 进入「任务看板」，打开一条任务，再点「生成交接工单」。先查看精简版，按需补充下一步、记忆和产物路径。
4. 想接入自己的工作时，从系统托盘右键选择「退出 Trellis」，然后双击 `Trellis.exe`。直接关闭窗口会保留后台工作台。

安装时可以选择添加桌面或开始菜单快捷方式。使用便携包时，可在首次进入正式工作总览时选择。稍后也能在「接入设置」中创建，或[查看本机运行记录](docs/DESKTOP.md#排查意外退出)。

</details>

## 支持哪些 Agent

MyAgents、DeepSeek Harness（DSH）、Codex、Claude Code、Gemini CLI、OpenCode、WorkBuddy 和豆包工作均可只读接入。查看本机记录无需 MCP。其他客户端可以[映射本地文件](docs/DESKTOP.md#用接入助手添加其他客户端)或用 [JSON 上报](docs/SESSION_FEED.md)。支持本机 Streamable HTTP 的客户端还可以[注册独立 MCP 身份](docs/INTEGRATION.md#注册自定义-mcp-客户端)，认领授权任务、上报进度并为长任务续报会话状态。

<details>
<summary>每个客户端能读什么、怎么回到原会话</summary>

| 来源 | 接入方式 | 返回原会话 |
| --- | --- | --- |
| MyAgents | 读取本机索引、任务、周期计划和记忆 | 按会话标题搜索 |
| DeepSeek Harness（DSH） | 读取本机会话与任务记录 | 搜索主会话编号 |
| Codex | 读取本地索引、目标、计划和会话片段 | 调用已注册的会话链接 |
| Claude Code | 项目会话、同会话任务、项目记忆和全局指令 | 复制 `claude --resume` 命令 |
| Gemini CLI | 本地项目聊天、待办清单和全局指令 | 复制 `gemini --resume` 命令 |
| OpenCode | 本地 SQLite 会话、待办和全局指令 | 复制 `opencode -s` 命令 |
| WorkBuddy | 本地会话、任务清单、记忆和产物索引 | 请求 WorkBuddy 打开对应会话 |
| 豆包工作 | 独立客户端及豆包内工作模式的本地任务、记忆和交付文件 | 唤起对应客户端并提供原始搜索词 |
| 其他客户端 | 接入助手映射本地文件，或使用 [JSON 上报](docs/SESSION_FEED.md) | 按来源提供的标识手动定位 |
| 支持 MCP 的 Agent | [连接本机 Hub](docs/INTEGRATION.md)，主动上报进度和提交记忆建议 | 取决于执行客户端 |

八个内置来源均支持本地只读识别和离线图标。在「接入设置 → 接入说明」查看默认路径和可选 MCP 配置。使用[自定义数据目录](docs/INTEGRATION.md#自定义目录)时请一并重启桌面端和 Hub。命令行客户端请在原项目目录运行恢复命令。[WorkBuddy 和豆包工作接入说明](docs/INTEGRATION.md#workbuddy-和豆包工作)列出两种系统的目录、手动指定位置的方法和云端限制。

macOS 上，Codex 和 WorkBuddy 可请求打开原会话，MyAgents、DSH 和豆包工作会尝试唤起客户端，随后可复制搜索词手动定位。

自动识别有读取范围限制。没有本地副本的对话、长会话中未被抽取的片段和含糊指令可能遗漏。原会话定位受客户端版本和系统设置影响。长期维护汇总本机记录，不会连接服务器执行巡检。

</details>

## 常用入口

- [核对文档版本](docs/DESKTOP.md#核对文档版本) · [工作方法复用（实验性功能，默认关闭）](docs/AGENT_CAPABILITIES.md#工作方法实验)
- [项目跟进和提醒](docs/FOCUS.md) · [历史复盘](docs/DESKTOP.md#自动复盘) · [长期维护](docs/DESKTOP.md#单独跟进长期维护)
- [技能与插件](docs/AGENT_CAPABILITIES.md) · [产物与清理](docs/DESKTOP.md#把产物交给原会话或-agent) · [记忆快照与清理](docs/DESKTOP.md#快照与清理)

<details>
<summary>查看工作总览、任务看板、继续工作和交接工单</summary>

![工作总览](docs/screenshots/desk-overview.png)
![任务看板](docs/screenshots/desk-board.png)
![继续工作](docs/screenshots/desk-resume.png)
![交接工单](docs/screenshots/desk-handoff.png)

</details>

## 面向开发者

桌面端采用 Rust、winit、WebView2 或 WKWebView、React 和 TypeScript。`hubd` 提供本机 HTTP 与 MCP 服务，使用 SQLite 保存数据。在「管理助手 → 模型配置」添加和切换模型。Hub 核对服务地址、模型版本和授权后，问题和所选范围的工具查询结果会发送给该服务。升级旧共享配置时需重新填写密钥并授权。在「接入设置 → 接入说明」复制对应客户端的 MCP 配置。

- [构建与测试](docs/BUILD.md) · [接入指南](docs/INTEGRATION.md) · [上报字段](docs/SESSION_FEED.md)
- [贡献指南](CONTRIBUTING.md) · [发布记录](CHANGELOG.md)

Trellis 按 [MIT 协议](LICENSE)开源。[第三方依赖](THIRD_PARTY_NOTICES.md)沿用各自许可证。Trellis 是独立项目，与所列客户端的开发方没有隶属关系。

## 联系作者

欢迎分享你使用 Trellis 的场景。合作交流或不方便公开的反馈，可以通过以下方式联系我。

- **邮箱**　[912523538@qq.com](mailto:912523538@qq.com)
- **微信**　`PrimeY111`。添加微信时请备注来源，例如「GitHub · Trellis」。

使用问题和功能建议请提交到 [GitHub Issues](https://github.com/Poy-Coder/Trellis/issues)，方便大家跟进处理进度。涉及隐私或安全时，请先阅读[反馈说明](SECURITY.md#负责任地报告问题)。
