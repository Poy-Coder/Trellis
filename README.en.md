<p align="center"><img src="crates/desk/icon.png" width="72" height="72" alt="Trellis logo"></p>

<h1 align="center">Trellis</h1>

**Keep work moving across AI tools, even a month later.**

[简体中文](README.md) · [Download for Windows and macOS](https://github.com/Poy-Coder/Trellis/releases/latest) · [Brief for agents](AGENTS.md) · [MIT license](LICENSE)

**You may have forgotten last month’s task. Trellis remembers.**

You settled the budget rules with Claude Code and had Codex build the spreadsheet. A month later, the client asks for an update. All you remember is that something changed.

Open the project in Trellis. There’s the decision to **keep the original currencies**, the revised file and the **acceptance checklist** you still owe. Give the next agent those details and it can carry on. If the numbers run over budget, it can bring you the options and ask which investment to protect.

Trellis is a local-first desktop app for working with AI agents. **People set priorities, make trade-offs and judge the result. Agents check the facts, do the work and verify the outcome.** You can set a project aside without keeping it all in your head.

## What Trellis can do today

Trellis runs on Windows and macOS. Its interface is in Simplified Chinese. Use 工作 to follow tasks and resume paused work, 积累 to find reusable methods, and 清理 to review duplicate files, aging rules and unused tools.

| Spend less time on | How Trellis helps |
| --- | --- |
| Chasing updates and files | Read local records from **eight clients** including Codex and Claude Code. [Follow a project](docs/FOCUS.md#项目跟进) to see progress, decisions, open commitments and deliverables. Everyday tracking works offline without a model. |
| Sorting through alerts | Open 助手 to see pending decisions, replies and reviews. Repeated background runs and forwarded messages are grouped under 已整理. Press `Ctrl+J` or `⌘J` to ask a question. |
| Repeating yourself | Put the decision and next step into an [editable handoff](docs/DESKTOP.md#用交接工单换-agent). Agents can use [MCP](docs/INTEGRATION.md#按任务取回上下文) to check authorized tasks and accepted notes they can access. You review the result when an agent reports `done`. |
| Finding tools again | Trellis can [recommend skills and plugins](docs/AGENT_CAPABILITIES.md#找回以前用过的能力) that succeeded on similar completed tasks. Handoff suggestions reflect the receiving client's own capabilities. |

**Keep track of moved records and deliverables.** For migrated Codex history, explicitly select its actual local directory. Trellis can resolve known old index paths using the session ID without following directory links. Save an optional file fingerprint, then look for a moved deliverable only within a file or bounded folder you choose. Ambiguous matches and missing strong evidence require manual review; files are never deleted automatically.

**Track authorized remote summaries.** Use the [session feed protocol](docs/SESSION_FEED.md) to report a work summary under a stable session ID and review its project association. This does not synchronize all cloud conversations or automatically complete existing tasks.

## Our ultimate goal

**Help people get better results with agents while spending less mental energy.**

**Reduce both manual steps and the need to keep track of them.** You set the direction, make trade-offs and review results. Trellis and the agents you authorize should find the evidence and reuse past lessons even if you never maintain a knowledge base.

Whether you take a month off or switch between several AI tools, you should be able to pick up where you left off, see why a decision was made and know what comes next.

**A new agent should benefit from what worked on earlier tasks.** For example, check subtotals by currency before investigating exchange rates and rounding. Pass on a method only once repeated trials show it saves substantial time or reduces rework. Private memories stay separate.

Open a project to review the timeline, dependencies, decisions and next steps. You can link related sessions and keep the reasons behind a decision on your computer. Optional model suggestions are off by default. External services require separate consent. Historical excerpts need your review before sending. See [Project tracking](docs/FOCUS.md#项目跟进).

Trellis is still growing. Today it can surface tools used in the past and tell agents to check existing decisions before asking. Automatically discovering, testing and teaching effective methods is still a goal. Missing local records and mistaken matches between similar tasks remain limitations.

## Change AI tools and keep what you learned

When you deliver a budget, the spreadsheet is only part of what you gained. You caught errors, made trade-offs and worked out how to check the figures. You should be able to use those lessons next month, whichever agent builds the next spreadsheet.

**Our goal as a neutral platform is to keep you in control.** You should be able to trace a decision to its source, correct it, choose what to share with each agent and take your records with you. They should remain useful even if you stop using Trellis.

**Without this record, what would you or your agent have to do again, or risk getting wrong?** That's our starting point for [deciding what to keep and when to reuse it (in Chinese)](docs/REUSE.md).

**Optional experiment.** Under 工作方法, enable 开启执行端复盘 to let a connected agent suggest checks it used. Once accepted, they can inform later tasks for that client and project. You decide whether to share them with other clients.

## Download and try the demo

[Trellis v0.22.0](https://github.com/Poy-Coder/Trellis/releases/tag/v0.22.0) · [What's new](CHANGELOG.md). Verify your download against [SHA256SUMS.txt](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/SHA256SUMS.txt).

| Platform | Download |
| --- | --- |
| Windows x64 installer, recommended | [Trellis-v0.22.0-windows-x64-setup.exe](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/Trellis-v0.22.0-windows-x64-setup.exe) |
| Windows x64 portable | [Trellis-v0.22.0-windows-x64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/Trellis-v0.22.0-windows-x64.zip) |
| Apple Silicon, macOS 14 or later | [Trellis-v0.22.0-macos-arm64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/Trellis-v0.22.0-macos-arm64.zip) |
| Intel, macOS 14 or later | [Trellis-v0.22.0-macos-x86_64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.22.0/Trellis-v0.22.0-macos-x86_64.zip) |

[Native overview](docs/screenshots/desk-overview.png) · [Task board](docs/screenshots/desk-board.png) · [Assistant](docs/screenshots/desk-assistant.png) · [Dark mode](docs/screenshots/desk-dark.png) · [Local clients](docs/screenshots/desk-clients.png)

The desktop, local Hub and Windows installer are written in Rust. Trellis uses system SQLite and graphics libraries. Update Windows before installing. Windows binaries are unsigned. Mac builds are ad hoc signed and have no Apple notarization.

- **Windows** — Save your work, run the installer and verify the destination. Choose No to select an existing installation. In-place upgrades support complete v0.13 through v0.17 releases and native releases with intact checksums from v0.18 onward. For a portable installation, extract the entire ZIP into a writable folder.
- **macOS** — Drag `Trellis.app` into Applications. Quit both the desktop and the matching Hub and back up your data before replacing an older copy.
- **Try the demo first** — Quit any running desktop instance. Run `.\Trellis.exe --demo` on Windows or `open -a Trellis --args --demo` on macOS. From the overview, choose 助手 → 待我验收 to see tasks waiting for your review. Demo mode uses separate databases and skips real client scans.

**Missing Claude Code or Doubao Work sessions on Mac?** In 接入来源, choose 选择本地目录 under the affected client. For Claude Desktop select `~/Library/Application Support/Claude/claude-code-sessions`. For work mode inside Doubao select `~/Library/Application Support/Doubao`. Use `⌘⇧G` to enter a hidden path. [Directory guide](docs/INTEGRATION.md#自定义目录)

The desktop reads local indexes and selected message fragments. Automatic Hub collection is off by default. Keep your data directory, snapshots and backups private. [Security](SECURITY.md)

## Supported clients

Trellis reads local records from MyAgents, DeepSeek Harness, Codex, Claude Code, Gemini CLI, OpenCode, WorkBuddy and Doubao Work. See [local directory overrides](docs/INTEGRATION.md#自定义目录) for non-default profiles. For the three CLI adapters, copy the session resume command and run it from the original project directory.

Open WorkBuddy session links, configure optional MCP reporting or follow local tasks from Doubao Work and Doubao desktop. For custom data folders, set `TRELLIS_WORKBUDDY_HOME` to the directory containing `workbuddy.db` or `TRELLIS_DOUBAO_HOME` to the work mode's `workspace` or `.sessions` directory. Restart Trellis after changing these. Ordinary Doubao chats, cloud-only sessions and Feishu data are outside this reader's scope.

## Explore Trellis

[Compare document versions](docs/DESKTOP.md#核对文档版本) · [Reuse working methods (experimental, off by default)](docs/AGENT_CAPABILITIES.md#工作方法实验)

[Project tracking](docs/FOCUS.md) · [Artifacts and cleanup](docs/DESKTOP.md#把产物交给原会话或-agent) · [Skills and plugins](docs/AGENT_CAPABILITIES.md) · [Memory snapshots](docs/DESKTOP.md#快照与清理) · [Custom feeds](docs/SESSION_FEED.md)

## Build

Use stable Rust with the system development tools. On macOS run `bash scripts/build-macos.sh --test`. On Windows run `.\scripts\build-desk.ps1` and `.\run.ps1 -Demo`. To run the Rust tests on either platform use `cargo run --locked --release -p xtask -- test`.

[Build and tests](docs/BUILD.md) · [Desktop guide](docs/DESKTOP.md) · [Agent integration](docs/INTEGRATION.md) · [Security](SECURITY.md) · [Third-party notices](THIRD_PARTY_NOTICES.md). Detailed guides are in Chinese.

## Contact the author

I'd love to hear how you use Trellis. For collaboration or private feedback, you can reach me by email or WeChat.

- **Email**  [912523538@qq.com](mailto:912523538@qq.com)
- **WeChat**  `PrimeY111`. When adding me, please mention where you found me, for example “Trellis on GitHub”.

Please post questions, bug reports and feature requests on [GitHub Issues](https://github.com/Poy-Coder/Trellis/issues) so others can follow along. For privacy or security concerns, see the [reporting guidelines](SECURITY.md#负责任地报告问题).
