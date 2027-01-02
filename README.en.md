# Trellis v2

[中文](README.md) · [Desktop and MCP guide (Chinese)](docs/V2.md) · [Build guide](docs/BUILD.md)

> Do you remember how many files, projects and products you've made with AI?
> How much of your shared story do you still remember?
> When a task changed hands, how much was lost, and how many tokens were wasted?
> After round after round of changes, do you ever go back to the plan you first wrote?

Trellis brings work with different AI clients and computers into one Markdown Vault. Find the question and conclusion behind a session, keep proven practices, and clean up files and tools.

**Your data lives on your computer and in your private Git repository. Semantic analysis calls a model you choose, on demand.** Without a remote, the Vault stays on your computer. Scans, comparisons and basic reports work without a model. Session digests, experience extraction, in-depth reviews, document comparisons and stale-reference checks can use an authorized model. Review the destination and exact excerpts before each request.

## Download and try Trellis

<!-- trellis:downloads:start -->
[Trellis v2.0.1](https://github.com/Poy-Coder/Trellis/releases/tag/v2.0.1) · [What's new](CHANGELOG.md) · [SHA256SUMS.txt](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/SHA256SUMS.txt)

| Platform | Download |
| --- | --- |
| Windows x64 installer (recommended) | [Trellis-v2.0.1-windows-x64-setup.exe](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/Trellis-v2.0.1-windows-x64-setup.exe) |
| Windows x64 portable | [Trellis-v2.0.1-windows-x64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/Trellis-v2.0.1-windows-x64.zip) |
| macOS 14+ · Apple silicon | [Trellis-v2.0.1-macos-arm64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/Trellis-v2.0.1-macos-arm64.zip) |
| macOS 14+ · Intel | [Trellis-v2.0.1-macos-x86_64.zip](https://github.com/Poy-Coder/Trellis/releases/download/v2.0.1/Trellis-v2.0.1-macos-x86_64.zip) |
<!-- trellis:downloads:end -->

On Windows, run the installer or extract the entire portable ZIP and open `Trellis.exe`. On macOS, choose your architecture and drag `Trellis.app` into Applications. The Windows build is unsigned. The Mac build is locally signed and has not been notarized by Apple.

**Upgrading from v0.22?** Quit the desktop and Hub, back up the old data directory and keep it separate. The Windows installer supports in-place upgrades. After verification it removes the old program, verified upgrade snapshots and identified legacy databases. Extract portable builds into a new folder. On macOS, set aside the old `~/Library/Application Support/Trellis/data` before first launch. v2 starts with fresh data and MCP credentials. It does not import the old dashboard database. In Settings, select custom directories again, configure and authorize models, and issue a separate MCP configuration for each client you use.

### Try a source build

Build the matching desktop and Hub with Rust from the repository root.

```sh
cargo run --release --locked -p xtask -- build target/v2
```

Run `target\v2\Trellis.exe --demo` on Windows or `target/v2/Trellis --demo` on macOS. The isolated demo includes home and office records and reversible sample files. It skips real clients, remote repositories and model calls. Exit and launch without `--demo` for your own data.

On Windows, `.\run.ps1 -Demo` checks source freshness with Cargo and runs the matching pair in a separate `v2-demo` build folder. Exit other Trellis windows from the tray first.

## Four views

- **History and reviews** — Collect local records, filter by device and date, and browse sessions by project or time. Open the original session where supported, copy a CLI resume command or copy a reference for another machine. Read, edit and open Markdown in `vault/reviews/`. Click an active day in the heatmap to focus on it. Both local and in-depth reviews use the selected period and device. Text search only narrows the list.
- **Experience and memory** — Edit preferences and boundaries in `me.md` (about 200–300 characters). MCP reads this file at handshake without writing to private client memory. Write a draft or extract one from a session. Confirm it before it becomes available through MCP. Export one verified card or the filtered set to `AGENTS.md`, `CLAUDE.md` or `SKILL.md`. Inspect read-only memory and stale references. Project notes separate operational details from credential locations. Never put secret values in the Vault.
- **Cleanup** — Scan a workspace for drafts, duplicate versions, worktrees and dependencies. Inspect caches, Skills and MCP servers. Recycle or quarantine unowned items. For owned items, clean directly after review or send the original agent a checklist through `get_briefing` or the clipboard. Track acknowledgements per client. Restore quarantined files, Skills and worktrees in Trellis. MCP removal backs up the configuration first and refuses rollback over newer edits. Use the system bin for recycled items. Review ordinary quarantine entries older than 30 days before recycling. Optional project notices update only the existing rule files you approve, with up to ten entries from the last 14 days.
- **Settings** — Discover MyAgents, DSH, Codex, Claude Code, Gemini CLI, OpenCode, WorkBuddy, Doubao and [declarative clients](crates/local/agents-registry.json). Pick a data directory or enroll one in `vault/agents-registry.local.json`. Rename this device without changing its identity, rebuild the disposable index, or switch Vaults after previewing the contents. Configure and authorize models. Issue, copy, rotate or revoke a separate Bearer configuration per MCP client at `http://127.0.0.1:17873/mcp`. Doubao supports local reads only.

## Move or sync a Vault

Review the Vault contents before syncing. Keep the repository private. Keep the data directory, credentials, quarantine and unencrypted ZIPs private too.

Configure Git identity and authentication. Use a signed-in GitHub CLI to create a private repository or test and save your own Git URL, including a NAS or personal server. Sync commits, pulls and pushes without force. Offline commits stay on your machine. Resolve listed conflicts manually before retrying.

On another computer, clone the same repository into a new directory or import a ZIP to a directory that does not exist yet. In Settings, select the Vault, check its path and record counts, then confirm the switch. Choosing an existing empty folder creates a separate Vault. Import alone leaves the current Vault in place. Each device keeps its own `device-id`. Local recovery files stay on the original machine.

If an older memory mirror fails the privacy check, preview the affected files and explicitly export a redacted copy. This rewrites memory references only in the new archive. The original Vault and existing Git history remain unchanged. Other flagged documents require local review.

## Verify

```sh
cargo test --workspace
cargo build --release
cargo run --release --locked -p xtask -- dist target/v2-dist
python scripts/smoke_mcp.py --bin-dir target/v2-dist/bin --all-clients
```

Use a fresh destination for each package. The smoke command targets the Windows distribution. See the [engine integration tests](crates/local/tests/engines.rs).
