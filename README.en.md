# Trellis v2

[中文](README.md) · [Build guide](docs/BUILD.md)

Trellis brings work with different AI clients and computers into one Markdown Vault. Find the question and conclusion behind a session, keep proven practices, and clean up files and tools.

**Your data lives on your computer and in your private Git repository. Semantic analysis calls a model you choose, on demand.** Without a remote, the Vault stays on your computer. Scans, comparisons and basic reports work without a model. Review the destination and excerpts before sending an annual review or experience request.

## Try the native desktop

Build the matching desktop and Hub from this branch with Rust on Windows or macOS.

```sh
cargo run --release --locked -p xtask -- build target/v2
```

Run `target\v2\Trellis.exe --demo` on Windows or `target/v2/Trellis --demo` on macOS. The isolated demo includes home and office records and reversible sample files. It skips real clients, remote repositories and model calls. Exit and launch without `--demo` for your own data.

## Four views

- **History and reviews** — Collect local records, filter by device and date, and browse sessions by project or time. Open the original session where supported, copy a CLI resume command or copy a reference for another machine. Read, edit and open Markdown in `vault/reviews/`. Annual reviews cover the year containing the selected end date.
- **Experience and memory** — Edit preferences and boundaries in `me.md` (about 200–300 characters). MCP reads this file at handshake without writing to private client memory. Confirm drafts before publishing them as verified cards. Export to `AGENTS.md`, `CLAUDE.md` or `SKILL.md`. Inspect read-only memory and stale references. Project notes separate operational details from credential locations. Never put secret values in the Vault.
- **Cleanup** — Scan a workspace for drafts, duplicate versions, worktrees and dependencies. Inspect caches, Skills and MCP servers. Recycle or quarantine unowned items. For owned items, clean directly after review or send the original agent a checklist through `get_briefing` or the clipboard. Track acknowledgements per client. Restore quarantined files, Skills and worktrees in Trellis. MCP removal backs up the configuration first and refuses rollback over newer edits. Use the system bin for recycled items.
- **Settings** — Discover MyAgents, DSH, Codex, Claude Code, Gemini CLI, OpenCode, WorkBuddy, Doubao and [declarative clients](crates/local/agents-registry.json). Pick a data directory or enroll one in `vault/agents-registry.local.json`. Configure and authorize models. Issue, copy, rotate or revoke a separate Bearer configuration per MCP client at `http://127.0.0.1:17873/mcp`. Doubao supports local reads only.

## Move or sync a Vault

Review the Vault contents before syncing. Keep the repository private. Keep the data directory, credentials, quarantine and unencrypted ZIPs private too.

Configure Git identity and authentication. Use a signed-in GitHub CLI to create a private repository or test and save your own Git URL, including a NAS or personal server. Sync commits, pulls and pushes without force. Offline commits stay on your machine. Resolve listed conflicts manually before retrying.

On a second computer, clone the same repository into an empty Vault directory before first use, or import a ZIP into a new directory. Import leaves the current Vault in place. To switch, quit the desktop and Hub, put the absolute path in `vault-path.txt` in the data directory and restart. Keep each device’s own `device-id`.

## Verify

```sh
cargo test --workspace
cargo build --release
cargo run --release --locked -p xtask -- dist target/v2-dist
python scripts/smoke_mcp.py --bin-dir target/v2-dist/bin --all-clients
```

Use a fresh destination for each package. The smoke command targets the Windows distribution. See the [engine integration tests](crates/local/tests/engines.rs).
