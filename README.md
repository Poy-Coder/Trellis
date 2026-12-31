<p align="center"><img src="crates/desk/icon.png" width="72" height="72" alt="Trellis 标志"></p>

<h1 align="center">Trellis</h1>

<p align="center"><strong>属于你的跨 AI 个人资产层与现场清理工具。</strong></p>

> **当前状态**　Trellis 正在 `refactor/v2-slim` 分支进行 v2 瘦身重构，从多 Agent 任务看板转向跨 AI 记忆资产库与清理工具。下文介绍 v2 的设计目标，桌面界面仍在重构中。[正式安装包](#下载与试用)仍为旧版 `v0.22.0`。

**AI 会换，设备会换，但人是同一个人。**

在多台电脑上使用多个 AI Agent 一段时间后，通常会遇到两个现实问题。

1. **现场越来越乱**。过程废稿、重复文档、残留的 `git worktree`、沉睡的依赖目录、数 GB 的客户端旧日志、长期不用的 Skill 和失效的 MCP 配置散落各处。清理之后，原 Agent 往往还在引用已经移走的文件。
2. **积累留不下来**。你和不同 AI 共同验证过的经验、排查记录、运维配置位置和个人偏好，散落在家里和单位的电脑上。到了年底，很难回顾这一年和 AI 一起做成了什么。换台电脑或接入一个新 AI，又得从头磨合。

Trellis 不托管你的数据，也不做重型任务看板。扫描和去重在本机完成，同步由本机 Git 连接你指定的仓库。需要语义理解时，Trellis 按需调用你选择的模型接口，发送前可预览内容。

## 大扫除，有主和无主分开处理

- **先看清现场**。扫描本机 AI 产物、残留的 `git worktree`、重型依赖目录、客户端缓存、Skill 和 MCP 配置。列出路径、大小、最后修改时间、Git 跟踪状态、重复关系和归属依据。
- **无主项和你能直接确认的废稿**可一键移入系统回收站或可还原的本机隔离箱。Trellis 记录清理结果，反查仍在引用旧路径的记忆，并通过 MCP 告知受影响的 Agent。
- **拿不准的有主项**可生成轻量清理清单，列出目标、理由和可能替代它的终稿，一键交回原 Agent 核对并清理。原 Agent 回报后，Trellis 在本机复核文件状态。未接入 MCP 时，可复制清单并跳回原会话。

## 跨设备个人 Markdown Vault

- **自己掌握数据**。以可直接阅读的 Markdown 文件为准，通过你自己的 **GitHub 私有仓库、家庭 NAS 或个人云服务器上的 Git 仓库**同步多台设备。
- **找回跨设备的工作历程**。汇总个人说明书（`me.md`）、会话中的问题与结论、年度总结、已验证经验卡和各端原生记忆。项目档案分别记录运维配置和凭据位置，标明哪些设备或 Agent 引用过凭据，不保存明文密钥。
- **让新 AI 接上已有经验**。通过极简 MCP 按需读取个人说明、经验标题、摘要与全文，也可将已验证的经验一键导出为 `AGENTS.md`、`CLAUDE.md` 或 `SKILL.md`。Trellis 不会把个人说明写入第三方客户端的私有记忆文件。

## 下载与试用

**v2 正在 `refactor/v2-slim` 分支重构中，桌面界面尚未完成，暂不提供 v2 安装包。** 现在可下载的是上一版 v0.22.0（多 Agent 任务看板版），功能与上文 v2 设计不同，仅供下载和安装旧版使用。

<details>
<summary>旧版 v0.22.0 下载与使用说明（点击展开）</summary>

以下说明对应旧版 v0.22.0：[桌面使用手册](docs/DESKTOP.md) · [接入 Agent](docs/INTEGRATION.md) · [English](README.en.md)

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

</details>

## 面向开发者

v2 桌面端采用 Rust、eframe 和 egui。`hubd` 提供本机 HTTP 与 MCP 服务。内置适配器支持 MyAgents、DeepSeek Harness（DSH）、Codex、Claude Code、Gemini CLI、OpenCode、WorkBuddy 和豆包工作。其他客户端可通过[声明式注册表](crates/local/agents-registry.json)和 `vault/agents-registry.local.json` 扩展。

- [构建与测试](docs/BUILD.md) · [引擎集成测试](crates/local/tests/engines.rs) · [MCP 冒烟测试](scripts/smoke_mcp.py)
- [贡献指南](CONTRIBUTING.md) · [发布记录](CHANGELOG.md)

Trellis 按 [MIT 协议](LICENSE)开源。[第三方依赖](THIRD_PARTY_NOTICES.md)沿用各自许可证。Trellis 是独立项目，与所列客户端的开发方没有隶属关系。

## 联系作者

欢迎分享你使用 Trellis 的场景。合作交流或不方便公开的反馈，可以通过以下方式联系我。

- **邮箱**　[912523538@qq.com](mailto:912523538@qq.com)
- **微信**　`PrimeY111`。添加微信时请备注来源，例如「GitHub · Trellis」。

使用问题和功能建议请提交到 [GitHub Issues](https://github.com/Poy-Coder/Trellis/issues)，方便大家跟进处理进度。涉及隐私或安全时，请先阅读[反馈说明](SECURITY.md#负责任地报告问题)。
