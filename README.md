<p align="center"><img src="crates/desk/icon.png" width="78" alt=""></p>

<h1 align="center">Trellis</h1>

<p align="center"><strong>把散在不同 AI 会话里的任务、进度和文件放到同一个桌面。</strong></p>

<p align="center">
  <a href="https://github.com/Poy-Coder/Trellis/releases/latest"><img alt="下载 Windows 和 macOS 版" src="https://img.shields.io/github/v/release/Poy-Coder/Trellis?label=Windows%20%2B%20macOS&color=635bdf"></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-178260"></a>
  <a href="docs/BUILD.md"><img alt="Rust and TypeScript" src="https://img.shields.io/badge/Rust%20%2B%20TypeScript-2d3955"></a>
</p>

<p align="center">
  <a href="https://github.com/Poy-Coder/Trellis/releases/latest">下载 Windows 和 macOS 版</a> ·
  <a href="docs/DESKTOP.md">使用手册</a> ·
  <a href="docs/INTEGRATION.md">接入 Agent</a> ·
  <a href="docs/BUILD.md">从源码构建</a> ·
  <a href="README.en.md">English</a>
</p>

你让一个 Agent 写文章，另一个做月报，还让第三个长期维护个人网站。几天后，哪份稿子在等你确认？报表放在哪个目录？网站上次检查是什么时候？

Trellis 是一个本地优先的 Windows 和 macOS 工作台。打开「待处理」就能查看需要你介入的事项，再从任务回到对应会话、记忆或文件。日常整理可以离线使用，无需先配置模型。

[项目跟进](docs/FOCUS.md#项目跟进)把不同会话中的任务、决定和未落实的约定放在一起，需要确认、复查或核对交付时会提醒你。切换工作前可以记下决定，回来后打开「接续简报」查看变化和下一步。

![Trellis 工作总览，使用演示数据](docs/screenshots/desk-overview.png)

## 下载与试用

[Trellis v0.14.0](https://github.com/Poy-Coder/Trellis/releases/tag/v0.14.0) 的改动见[更新记录](CHANGELOG.md)。请按系统和处理器选择下载文件，可用 [SHA256SUMS.txt](https://github.com/Poy-Coder/Trellis/releases/download/v0.14.0/SHA256SUMS.txt) 核对文件。

| 电脑 | 下载文件 |
| --- | --- |
| Windows x64 安装与升级，推荐 | [Trellis-v0.14.0-windows-x64-setup.exe](https://github.com/Poy-Coder/Trellis/releases/download/v0.14.0/Trellis-v0.14.0-windows-x64-setup.exe) |
| Windows x64 便携版 | [Trellis-v0.14.0-windows-x64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.14.0/Trellis-v0.14.0-windows-x64.zip) |
| Apple 芯片 Mac，macOS 14 或更新 | [Trellis-v0.14.0-macos-arm64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.14.0/Trellis-v0.14.0-macos-arm64.zip) |
| Intel Mac，macOS 14 或更新 | [Trellis-v0.14.0-macos-x86_64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.14.0/Trellis-v0.14.0-macos-x86_64.zip) |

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

> **首次正式启动前请注意**　工作台会读取支持的本机会话索引和部分消息，Hub 会在 `data/` 中保存采集到的记忆原文。请在可信的个人电脑上使用，避免把该目录放在共享盘或提交到 Git。详见[数据与隐私](SECURITY.md)。

## 按工作场景使用

| 你想知道 | 去哪里看 |
| --- | --- |
| 上次写到哪了？ | 在「继续工作」查看暂存备注、下次继续日期和产物。到期后「待处理」会提醒你。 |
| 不同会话里还有什么没做？ | 打开「项目跟进」，或问管理助手“哪些约定还没落实”。在接续简报里记下决定和下一步，后续可回到原文核对。 |
| 哪些旧任务还要继续？ | 「继续工作 → 自动接续」汇总会话和项目记忆里明确的下一步。工作台会[定期复盘](docs/DESKTOP.md#自动复盘)，有明确完成依据时自动更新本地进度，保留手动标记。 |
| 怎样快速改状态？ | 在「任务看板」把卡片拖到目标列或顶部状态区，也可以点状态标签选择。按 `Esc` 取消拖动。自动识别的任务可在手动标记后 8 秒内点「撤销」。 |
| 同一会话里交代的三件事都做完了吗？ | 「任务看板」分开显示会话任务、中枢任务、客户端计划和待确认请求。完成一轮对话不会自动判定所有工作完成。 |
| 哪些项目需要长期维护？ | 「长期维护」根据多次修复、迭代和发布记录推荐项目。纳入后自动关联新任务、会话、记忆和产物，单次交付完成后仍可持续跟进。 |
| 交给另一位 Agent，需要复制整段聊天吗？ | 「交接工单」生成可编辑的精简文本。接入同一 Hub 的 Agent 还可用 MCP 短指令按需取回上下文。 |
| 上次用过哪个技能？插件该不该更新？ | [技能与插件](docs/AGENT_CAPABILITIES.md)按用途找回能力、查看调用依据和上下文影响。点「派发」把更新、清理或优化交给原 Agent，再核对回报。 |
| 文档、脚本和日志落在哪了？ | 「产物与清理」按会话展开文件，核对占用和保留建议，可[派回原会话或 Agent 核对](docs/DESKTOP.md#把产物交给原会话或-agent)，实际清理需另行授权。 |
| 哪些任务还在等我？ | 「管理助手」支持本机查询，结果可点回来源。任务变更需要确认，交接内容由你决定何时发给谁。 |

![长期维护中的网站、服务、进程和待确认建议，使用演示数据](docs/screenshots/desk-upkeep.png)

<details>
<summary>查看更多界面，包括任务看板、继续工作和交接工单</summary>

![任务看板](docs/screenshots/desk-board.png)
![继续工作](docs/screenshots/desk-resume.png)
![交接工单](docs/screenshots/desk-handoff.png)

</details>

## 支持哪些 Agent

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

八个内置来源均支持本地只读识别和离线图标。在「接入设置 → 接入说明」查看默认路径和可选 MCP 配置。命令行客户端请在原项目目录运行恢复命令。[WorkBuddy 和豆包工作接入说明](docs/INTEGRATION.md#workbuddy-和豆包工作)列出两种系统的目录、手动指定位置的方法和云端限制。

macOS 上，Codex 和 WorkBuddy 可请求打开原会话，MyAgents、DSH 和豆包工作会尝试唤起客户端，随后可复制搜索词手动定位。

自动识别有读取范围限制。没有本地副本的对话、长会话中未被抽取的片段和含糊指令可能遗漏。原会话定位受客户端版本和系统设置影响。长期维护汇总本机记录，不会连接服务器执行巡检。

## 联系作者

欢迎分享你使用 Trellis 的场景。合作交流或不方便公开的反馈，可以通过以下方式联系我。

- **邮箱**　[912523538@qq.com](mailto:912523538@qq.com)
- **微信**　`PrimeY111`。添加微信时请备注来源，例如「GitHub · Trellis」。

使用问题和功能建议请提交到 [GitHub Issues](https://github.com/Poy-Coder/Trellis/issues)，方便大家跟进处理进度。涉及隐私或安全时，请先阅读[反馈说明](SECURITY.md#负责任地报告问题)。

## 面向开发者

桌面端采用 Rust、winit、WebView2 或 WKWebView、React 和 TypeScript。`hubd` 提供本机 HTTP 与 MCP 服务，使用 SQLite 保存数据。在「管理助手 → 模型配置」添加和切换模型。首次授权后，问题和所选范围的工具查询结果会自动发送给该服务。在「接入设置 → 接入说明」复制对应客户端的 MCP 配置。

- [构建与测试](docs/BUILD.md) · [接入指南](docs/INTEGRATION.md) · [上报字段](docs/SESSION_FEED.md)
- [贡献指南](CONTRIBUTING.md) · [发布记录](CHANGELOG.md)

Trellis 按 [MIT 协议](LICENSE)开源。[第三方依赖](THIRD_PARTY_NOTICES.md)沿用各自许可证。Trellis 是独立项目，与所列客户端的开发方没有隶属关系。
