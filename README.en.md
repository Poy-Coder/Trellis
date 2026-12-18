# Trellis

[简体中文](README.md) · [Windows and macOS downloads](https://github.com/Poy-Coder/Trellis/releases/latest) · [MIT license](LICENSE)

Trellis is a local-first desktop app for Windows and macOS for tracking work across AI agents. Find a half-written article, pick up a monthly report, track a server maintenance plan, or hand off a task without pasting an entire chat. The user interface is currently in Simplified Chinese.

[Project tracking](docs/FOCUS.md) groups work across sessions, tracks open commitments and flags new questions, review dates and possible deliveries for you to check. Start a focus timer, record a decision or pick up where you left off with a brief summary of what changed.

[Artifacts and cleanup](docs/DESKTOP.md#把产物交给原会话或-agent) groups files by conversation. Expand a group to see what to keep, what needs review and what might be safe to clean up. Ask the original agent to review the selected files, then check the results for each file. Trellis does not delete your files.

![Trellis dashboard with sample data](docs/screenshots/desk-overview.png)

## Download and try the demo

[Trellis v0.13.0](https://github.com/Poy-Coder/Trellis/releases/tag/v0.13.0) · [What's new](CHANGELOG.md). Verify your download against [SHA256SUMS.txt](https://github.com/Poy-Coder/Trellis/releases/download/v0.13.0/SHA256SUMS.txt).

| Platform | Download |
| --- | --- |
| Windows x64 installer, recommended | [Trellis-v0.13.0-windows-x64-setup.exe](https://github.com/Poy-Coder/Trellis/releases/download/v0.13.0/Trellis-v0.13.0-windows-x64-setup.exe) |
| Windows x64 portable | [Trellis-v0.13.0-windows-x64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.13.0/Trellis-v0.13.0-windows-x64.zip) |
| Apple Silicon, macOS 14 or later | [Trellis-v0.13.0-macos-arm64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.13.0/Trellis-v0.13.0-macos-arm64.zip) |
| Intel, macOS 14 or later | [Trellis-v0.13.0-macos-x86_64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v0.13.0/Trellis-v0.13.0-macos-x86_64.zip) |

**Windows upgrades keep your current folder.** When the download list includes a file ending in `-setup.exe`, run it and confirm the folder that contains your existing `Trellis.exe`. This also works with an extracted ZIP. If the installer can't find it, click “选择文件夹” to locate it. Save your work and choose “升级并打开” to upgrade and reopen Trellis. Your data and existing shortcuts stay in place.

Windows releases through v0.12.0 shipped as ZIPs only. For manual upgrades, quit Trellis and its Hub, back up `data/`, then replace the application files together in the original folder. Keep `data/` there. If upgrading from before 0.9.0, rename any custom JSON feeds using `workbuddy` or `doubao`, including both the source ID and the file name. See the [integration guide](docs/INTEGRATION.md#workbuddy-和豆包工作).

**macOS 14 or later** — Choose the `macos-arm64` archive for Apple Silicon or `macos-x86_64` for Intel. Verify the checksum in the release and drag `Trellis.app` to Applications. The bundles are ad-hoc signed and have no Apple notarization. See [Apple’s guide](https://support.apple.com/102445) or build from source.

Run `open -a Trellis --args --demo` to try it. Closing the window keeps the app in the Dock. Quit with ⌘Q before switching modes. Local data lives in `~/Library/Application Support/Trellis/data/`. Model keys use Keychain. Session links can open Codex directly. For MyAgents and DSH, copy the suggested search term into the client.

**Windows x64**

1. To try the demo first, uncheck “完成后打开工作台” in the installer. If using a ZIP, extract it into a writable, private directory. Keep the executables and DLL together. Windows builds are unsigned and require the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Open PowerShell there and run `.\Trellis.exe --demo`. Demo mode skips scanning your real clients.
3. Exit Trellis from the system tray before switching modes. Closing the window keeps the app running. Double-click `Trellis.exe` for normal use.

On first launch in normal mode, you can add a desktop or Start menu shortcut. Settings also lets you create shortcuts and open local diagnostic logs. After an interrupted run, the next launch records the last known time and process ID.

**Privacy**　Normal mode reads supported local session indexes and selected conversation fragments. The Hub stores collected memory snapshots in `data/`. Keep this directory private. The local management API trusts other programs on your machine. Do not expose its ports. Local queries require no model. Use 管理助手 → 模型配置 to add or switch models. After one-time approval for a configuration, questions and scoped tool results are sent automatically to that model. Prior chat is opt-in. Task changes still require confirmation.

## What you can do

- Drag a task to a column or to the status bar that appears during a drag. Press Esc to cancel. You have eight seconds to undo a local status change on an automatically detected task.
- Pick up next steps from sessions and project notes. Trellis periodically checks for new evidence of completion, preserves manual decisions and leaves unclear requests for review.
- Pause work with a next step, a date and relevant files. Find outputs, logs and scripts referenced in local records.
- Track ongoing projects, websites, servers and processes independently of individual tasks. Trellis links new sessions, tasks, notes and output files to the projects you follow.
- Prepare an editable handoff for another agent or use an MCP resume packet on the same Hub.
- Find skills and plugins by purpose, compare observed context across sessions and [delegate maintenance to the original agent](docs/AGENT_CAPABILITIES.md). Trellis tracks the request and its outcome without changing client settings.
- Read local records from MyAgents, DeepSeek Harness, Codex, Claude Code, Gemini CLI, OpenCode, WorkBuddy and Doubao Work. Built-in icons work offline. For the three CLI adapters, copy the session resume command and run it from the original project directory.
- Open WorkBuddy session links, configure optional MCP reporting or follow local tasks from Doubao Work and Doubao desktop. For custom data folders, set `TRELLIS_WORKBUDDY_HOME` to the directory containing `workbuddy.db` or `TRELLIS_DOUBAO_HOME` to the work mode's `workspace` or `.sessions` directory. Restart Trellis after changing these. Ordinary Doubao chats, cloud-only sessions and Feishu data are outside this reader's scope.

## Contact the author

I'd love to hear how you use Trellis. For collaboration or private feedback, you can reach me by email or WeChat.

- **Email**  [912523538@qq.com](mailto:912523538@qq.com)
- **WeChat**  `PrimeY111`. When adding me, please mention where you found me, for example “Trellis on GitHub”.

Please post questions, bug reports and feature requests on [GitHub Issues](https://github.com/Poy-Coder/Trellis/issues) so others can follow along. For privacy or security concerns, see the [reporting guidelines](SECURITY.md#负责任地报告问题).

## Build

On macOS, install Xcode Command Line Tools, stable Rust, Python 3.11+ and Node.js 24, then run `bash scripts/build-macos.sh --test`. The native archive is written to `target/macos/`.

For Windows x64, use stable Rust with Visual Studio C++ Build Tools and the Windows SDK, and Node.js 24. From the repository root run `.\scripts\build-desk.ps1 -RebuildWeb`, then `.\run.ps1 -Demo`. The Rust executable embeds the React frontend.

[Build and tests](docs/BUILD.md) · [Desktop guide](docs/DESKTOP.md) · [Agent integration](docs/INTEGRATION.md) · [Security](SECURITY.md) · [Third-party notices](THIRD_PARTY_NOTICES.md). Detailed guides are in Chinese.
