# Trellis

[简体中文](README.md) · [Windows x64 download](https://github.com/Poy-Coder/Trellis/releases/latest) · [MIT license](LICENSE)

Trellis is a local-first Windows desktop app for tracking work across AI agents. Find a half-written article, pick up a monthly report, track a server maintenance plan, or hand off a task without pasting an entire chat. The user interface is currently in Simplified Chinese.

![Trellis dashboard with sample data](docs/screenshots/desk-overview.png)

## Try the demo

1. Extract the Windows x64 ZIP into a writable, private directory. Keep the executables and DLL together. You need the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Open PowerShell there and run `.\Trellis.exe --demo`. Demo mode skips scanning your real clients.
3. Exit Trellis from the system tray before switching modes. Closing the window keeps the app running. Double-click `Trellis.exe` for normal use.

**Privacy**　Normal mode reads supported local session indexes and selected conversation fragments. The Hub stores collected memory snapshots in `data/`. Keep this directory private. The local management API trusts other programs on your machine. Do not expose its ports. Local queries require no model. Review every optional model request and handoff before sharing.

## What you can do

- Follow separate tasks within a single session. Review unclear requests, blocked work and pending decisions.
- Pause work with a next step, a date and relevant files. Find outputs, logs and scripts referenced in local records.
- Track ongoing projects, websites, servers and processes independently of individual tasks. Review dates and reported job status are separate from live service health.
- Prepare an editable handoff for another agent or use an MCP resume packet on the same Hub.
- Read local records from MyAgents, DeepSeek Harness and Codex. For other tools, map supported local files or use a JSON feed or MCP. Session navigation depends on the client and version.

## Build

Use Windows x64, stable Rust with Visual Studio C++ Build Tools and the Windows SDK, and Node.js 24. From the repository root run `.\scripts\build-desk.ps1 -RebuildWeb`, then `.\run.ps1 -Demo`. The Rust executable embeds the React frontend.

[Build and tests](docs/BUILD.md) · [Desktop guide](docs/DESKTOP.md) · [Agent integration](docs/INTEGRATION.md) · [Security](SECURITY.md) · [Third-party notices](THIRD_PARTY_NOTICES.md). Detailed guides are in Chinese.
