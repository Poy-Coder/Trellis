<p align="center"><img src="crates/desk/icon.png" width="72" height="72" alt="Trellis logo"></p>

<h1 align="center">Trellis</h1>

**Keep work moving across AI tools, even a month later.**

[简体中文](README.md) · [Download for Windows and macOS](https://github.com/Poy-Coder/Trellis/releases/latest) · [Brief for agents](AGENTS.md) · [MIT license](LICENSE)

**You may have forgotten last month’s task. Trellis remembers.**

You settled the budget rules with Claude Code and had Codex build the spreadsheet. A month later, the client asks for an update. All you remember is that something changed.

Open the project in Trellis. There’s the decision to **keep the original currencies**, the revised file and the **acceptance checklist** you still owe. Give the next agent those details and it can carry on. If the numbers run over budget, it can bring you the options and ask which investment to protect.

Trellis is a local-first desktop app for working with AI agents. **People set priorities, make trade-offs and judge the result. Agents check the facts, do the work and verify the outcome.** You can set a project aside without keeping it all in your head.

## What Trellis can do today

Trellis runs on Windows and macOS. Its interface is in Simplified Chinese.

| Spend less time on | How Trellis helps |
| --- | --- |
| Chasing updates and files | Read local records from **eight clients** including Codex and Claude Code. [Follow a project](docs/FOCUS.md#项目跟进) to see progress, decisions, open commitments and deliverables. Everyday tracking works offline without a model. |
| Sorting through alerts | See decisions that need you under 等我决定 and replies you're waiting for under 等待反馈. Trellis groups verified duplicates and keeps failed runs and blocked plans visible. |
| Repeating yourself | Put the decision and next step into an [editable handoff](docs/DESKTOP.md#用交接工单换-agent). Agents can use [MCP](docs/INTEGRATION.md#按任务取回上下文) to check authorized tasks and accepted notes they can access. You review the result when an agent reports `done`. |
| Finding tools again | Trellis can [recommend skills and plugins](docs/AGENT_CAPABILITIES.md#找回以前用过的能力) that succeeded on similar completed tasks. Handoff suggestions reflect the receiving client's own capabilities. |

> **One real workspace.** We replayed 527 sessions from six sources before and after updating the [grouping rules](docs/FOCUS.md#哪些信息值得占用注意力). The default view in 继续工作 showed **15 pending cards, down from 21**. Three were duplicates and three were folded into an expandable thread. All 66 manual labels stayed intact. We measured visible cards. We still need longer-term evidence of time and attention saved.

![A settled reporting rule and an outstanding checklist in the demo workspace](docs/screenshots/desk-project-thread.png)

## Our ultimate goal

**Help people get better results with agents while spending less mental energy.**

**Reduce both manual steps and the need to keep track of them.** You set the direction, make trade-offs and review results. Trellis and the agents you authorize should find the evidence and reuse past lessons even if you never maintain a knowledge base.

Whether you take a month off or switch between several AI tools, you should be able to pick up where you left off, see why a decision was made and know what comes next.

**A new agent should benefit from what worked on earlier tasks.** For example, check subtotals by currency before investigating exchange rates and rounding. Pass on a method only once repeated trials show it saves substantial time or reduces rework. Private memories stay separate.

Trellis is still growing. Today it can surface tools used in the past and tell agents to check existing decisions before asking. Automatically discovering, testing and teaching effective methods is still a goal. Missing local records and mistaken matches between similar tasks remain limitations.

## Change AI tools and keep what you learned

When you deliver a budget, the spreadsheet is only part of what you gained. You caught errors, made trade-offs and worked out how to check the figures. You should be able to use those lessons next month, whichever agent builds the next spreadsheet.

**Our goal as a neutral platform is to keep you in control.** You should be able to trace a decision to its source, correct it, choose what to share with each agent and take your records with you. They should remain useful even if you stop using Trellis.

**Without this record, what would you or your agent have to do again, or risk getting wrong?** That's our starting point for [deciding what to keep and when to reuse it (in Chinese)](docs/REUSE.md).

**Development build, opt-in experiment.** Under 技能与插件 → 工作方法 · 实验, choose [开启随任务积累](docs/AGENT_CAPABILITIES.md#随任务积累). Your MCP agent can submit a method it checked as part of delivery. Accept the task as usual and the same client can try that method on matching tasks in the same project. Sharing across clients still requires your approval. Trellis needs no model configuration.

## Download and try the demo

[Trellis v0.18.0](https://github.com/Poy-Coder/Trellis/releases/tag/v0.18.0) · [What's new](CHANGELOG.md). Verify your download against [SHA256SUMS.txt](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/SHA256SUMS.txt).

| Platform | Download |
| --- | --- |
| Windows x64 installer, recommended | [Trellis-v0.18.0-windows-x64-setup.exe](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/Trellis-v0.18.0-windows-x64-setup.exe) |
| Windows x64 portable | [Trellis-v0.18.0-windows-x64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/Trellis-v0.18.0-windows-x64.zip) |
| Apple Silicon, macOS 14 or later | [Trellis-v0.18.0-macos-arm64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/Trellis-v0.18.0-macos-arm64.zip) |
| Intel, macOS 14 or later | [Trellis-v0.18.0-macos-x86_64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.18.0/Trellis-v0.18.0-macos-x86_64.zip) |

**Try a handoff.** Run `.\Trellis.exe --demo` in the application folder on Windows or `open -a Trellis --args --demo` on macOS. Open 任务看板, choose a task and select 生成交接工单. Demo mode skips real client data.

**Before upgrading** update the desktop app and the Hub together. The Windows installer can upgrade an existing folder. Windows builds are unsigned and macOS builds are ad-hoc signed without Apple notarization. Verify the checksum first.

**Privacy**　The desktop reads supported local session indexes and selected conversation fragments. Automatic Hub memory collection is off by default. Collected snapshots are filtered, but old snapshots and backups can contain original text. Keep `data/` private. Exact duplicates share storage, and consecutive identical versions of the same document are compacted by default. Deleting distinct older versions is opt-in.

Other local agents that support Streamable HTTP and custom headers can [register a separate MCP identity](docs/INTEGRATION.md#注册自定义-mcp-客户端) in 接入设置 → 接入 Agent, claim authorized tasks, and report progress. During long runs, send `report_session` with the same session ID every five minutes. Activity expires after 15 minutes without a new signal.

Keep the desktop and Hub together when upgrading. The desktop verifies the local Hub before sending data. Each MCP client needs a separate token and explicit task access. Local queries need no model. Re-enter the key for legacy shared model settings and approve the service in 管理助手 → 模型配置. After approval, questions and scoped results can be sent to that model. Prior chat is opt-in. Task edits require confirmation.

<details>
<summary>Installation, upgrades and switching out of demo mode</summary>

**Windows upgrades keep your current folder.** When the download list includes a file ending in `-setup.exe`, run it and confirm the folder that contains your existing `Trellis.exe`. This also works with an extracted ZIP. If the installer can't find it, click “选择文件夹” to locate it. Save your work and choose “升级并打开” to upgrade and reopen Trellis. Your data and existing shortcuts stay in place.

Windows releases through v0.12.0 shipped as ZIPs only. For manual upgrades, quit Trellis and its Hub, back up `data/`, then replace the application files together in the original folder. Keep `data/` there. If upgrading from before 0.9.0, rename any custom JSON feeds using `workbuddy` or `doubao`, including both the source ID and the file name. See the [integration guide](docs/INTEGRATION.md#workbuddy-和豆包工作).

**macOS 14 or later** — Choose the `macos-arm64` archive for Apple Silicon or `macos-x86_64` for Intel. Verify the checksum in the release and drag `Trellis.app` to Applications. The bundles are ad-hoc signed and have no Apple notarization. See [Apple’s guide](https://support.apple.com/102445) or build from source.

Run `open -a Trellis --args --demo` to try it. Closing the window keeps the app in the Dock. Quit with ⌘Q before switching modes. Local data lives in `~/Library/Application Support/Trellis/data/`. Model keys use Keychain. Session links can open Codex directly. For MyAgents and DSH, copy the suggested search term into the client.

**Windows x64**

1. To try the demo first, uncheck “完成后打开工作台” in the installer. If using a ZIP, extract it into a writable, private directory. Keep the executables and DLL together. Windows builds are unsigned and require the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Open PowerShell there and run `.\Trellis.exe --demo`. Demo mode skips scanning your real clients.
3. Exit Trellis from the system tray before switching modes. Closing the window keeps the app running. Double-click `Trellis.exe` for normal use.

On first launch in normal mode, you can add a desktop or Start menu shortcut. Settings also lets you create shortcuts and open local diagnostic logs. After an interrupted run, the next launch records the last known time and process ID.

</details>

## Supported clients

Trellis reads local records from MyAgents, DeepSeek Harness, Codex, Claude Code, Gemini CLI, OpenCode, WorkBuddy and Doubao Work. Built-in icons work offline. See [local directory overrides](docs/INTEGRATION.md#自定义目录) for non-default profiles. For the three CLI adapters, copy the session resume command and run it from the original project directory.

Open WorkBuddy session links, configure optional MCP reporting or follow local tasks from Doubao Work and Doubao desktop. For custom data folders, set `TRELLIS_WORKBUDDY_HOME` to the directory containing `workbuddy.db` or `TRELLIS_DOUBAO_HOME` to the work mode's `workspace` or `.sessions` directory. Restart Trellis after changing these. Ordinary Doubao chats, cloud-only sessions and Feishu data are outside this reader's scope.

## Explore Trellis

[Compare document versions](docs/DESKTOP.md#核对文档版本) · [Reuse working methods (experimental, off by default)](docs/AGENT_CAPABILITIES.md#工作方法实验)

[Project tracking](docs/FOCUS.md) · [Artifacts and cleanup](docs/DESKTOP.md#把产物交给原会话或-agent) · [Skills and plugins](docs/AGENT_CAPABILITIES.md) · [Memory snapshots](docs/DESKTOP.md#快照与清理) · [Custom feeds](docs/SESSION_FEED.md)

## Build

On macOS, install Xcode Command Line Tools, stable Rust, Python 3.11+ and Node.js 24, then run `bash scripts/build-macos.sh --test`. The native archive is written to `target/macos/`.

For Windows x64, use stable Rust with Visual Studio C++ Build Tools and the Windows SDK, and Node.js 24. From the repository root run `.\scripts\build-desk.ps1 -RebuildWeb`, then `.\run.ps1 -Demo`. The Rust executable embeds the React frontend.

[Build and tests](docs/BUILD.md) · [Desktop guide](docs/DESKTOP.md) · [Agent integration](docs/INTEGRATION.md) · [Security](SECURITY.md) · [Third-party notices](THIRD_PARTY_NOTICES.md). Detailed guides are in Chinese.

## Contact the author

I'd love to hear how you use Trellis. For collaboration or private feedback, you can reach me by email or WeChat.

- **Email**  [912523538@qq.com](mailto:912523538@qq.com)
- **WeChat**  `PrimeY111`. When adding me, please mention where you found me, for example “Trellis on GitHub”.

Please post questions, bug reports and feature requests on [GitHub Issues](https://github.com/Poy-Coder/Trellis/issues) so others can follow along. For privacy or security concerns, see the [reporting guidelines](SECURITY.md#负责任地报告问题).
