use anyhow::{bail, Context, Result};
use chrono::Utc;
use hub_core::{InboxItem, MemoryDoc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES_PER_SOURCE: usize = 1200;

#[derive(Debug, Clone)]
pub struct ScanSummary {
    pub new_docs: usize,
    pub workspaces: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryPack {
    pub format: String,
    pub version: u32,
    pub exported_at: String,
    pub documents: Vec<PackDocument>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackDocument {
    pub source_id: String,
    pub workspace: String,
    pub rel_path: String,
    pub title: String,
    pub layer: String,
    pub topic: String,
    pub excerpt: String,
    pub content: String,
    pub sha256: String,
    pub captured_at: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ImportSummary {
    pub documents: usize,
    pub new_docs: usize,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct RestoreSummary {
    pub written: usize,
    pub backed_up: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub files: Vec<String>,
    pub target: String,
}

/// Build a portable pack from the newest snapshot of every memory item.
/// The pack stores complete text content plus SHA-256 checksums; it never
/// carries derived tags/summaries as substitutes for the original content.
pub fn pack_from_docs(docs: &[MemoryDoc]) -> MemoryPack {
    MemoryPack {
        format: "trellis-memory-pack".into(),
        version: 1,
        exported_at: crate::db::now_iso(),
        documents: docs
            .iter()
            .map(|doc| PackDocument {
                source_id: doc.source_id.clone(),
                workspace: doc.workspace.clone(),
                rel_path: doc.rel_path.clone(),
                title: doc.title.clone(),
                layer: doc.layer.clone(),
                topic: doc.topic.clone(),
                excerpt: doc.excerpt.clone(),
                content: doc.content.clone(),
                sha256: doc.sha256.clone(),
                captured_at: doc.captured_at.clone(),
                tags: doc.tags.clone(),
            })
            .collect(),
    }
}

/// Import a pack into the vault as immutable snapshots. Unknown sources are
/// skipped, every SHA-256 is verified, and unchanged content is not
/// duplicated. The caller's existing source files are never touched.
pub fn import_pack_file(conn: &mut Connection, path: &Path) -> Result<ImportSummary> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("无法读取记忆包：{}", path.display()))?;
    let pack: MemoryPack = serde_json::from_str(&text)
        .with_context(|| "记忆包不是有效的 Trellis JSON 文件")?;
    if pack.format != "trellis-memory-pack" {
        bail!("不是 Trellis 记忆包（format 不匹配）");
    }
    if pack.version != 1 {
        bail!("不支持的记忆包版本：{}", pack.version);
    }
    let known_sources: HashSet<String> = conn
        .prepare("SELECT id FROM memory_sources")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut new_docs = 0usize;
    for document in &pack.documents {
        if !known_sources.contains(&document.source_id) || document.rel_path.trim().is_empty() {
            continue;
        }
        let digest = Sha256::digest(document.content.as_bytes());
        let actual_sha = format!("{digest:x}");
        if !document.sha256.is_empty() && !document.sha256.eq_ignore_ascii_case(&actual_sha) {
            bail!("记忆包校验失败：{}", document.title);
        }
        let candidate = Candidate {
            workspace: if document.workspace.is_empty() {
                "记忆包".into()
            } else {
                document.workspace.clone()
            },
            rel_path: document.rel_path.clone(),
            title: if document.title.is_empty() {
                "未命名记忆".into()
            } else {
                document.title.clone()
            },
            layer: if document.layer.is_empty() {
                "导入".into()
            } else {
                document.layer.clone()
            },
            topic: document.topic.clone(),
            excerpt: document.excerpt.clone(),
            content: document.content.clone(),
            tags: document.tags.clone(),
        };
        if ingest_candidate(conn, &document.source_id, &candidate)? {
            new_docs += 1;
        }
    }
    refresh_counts(conn)?;
    let documents = pack.documents.len();
    conn.execute(
        "INSERT INTO events (at, actor, kind, subject, detail) VALUES (?1, 'hub', 'memory.import', 'memory', ?2)",
        params![
            crate::db::now_iso(),
            format!("{documents} in pack, {new_docs} new snapshots")
        ],
    )?;
    let message = if new_docs == 0 {
        format!("记忆包已读取：{documents} 条，均已在仓库中")
    } else {
        format!("已从记忆包导入 {new_docs} 条新快照（共 {documents} 条）")
    };
    Ok(ImportSummary {
        documents,
        new_docs,
        message,
    })
}

pub(crate) fn refresh_counts(conn: &Connection) -> Result<()> {
    for source_id in ["myagents", "dsh", "codex", "assistant", "claude-code", "gemini-cli", "opencode", "workbuddy"] {
        let count = latest_count(conn, source_id)?;
        conn.execute(
            "UPDATE memory_sources SET snapshot_count = ?1 WHERE id = ?2",
            params![count, source_id],
        )?;
    }
    Ok(())
}

/// Materialize an accepted `submit_memory` inbox item as a new immutable
/// derived memory snapshot. This is the built-in client path for memories
/// that arrive through MCP rather than from memory files on disk.
pub fn ingest_inbox_memory(conn: &Connection, item: &InboxItem) -> Result<bool> {
    let (source_id, agent_name) = match item.agent_id.as_str() {
        "myagents" | "dsh" | "codex" | "claude-code" | "gemini-cli" | "opencode" | "workbuddy" => {
            let name: Option<String> = conn
                .query_row(
                    "SELECT name FROM agents WHERE id = ?1",
                    params![item.agent_id],
                    |row| row.get(0),
                )
                .optional()?;
            (
                item.agent_id.clone(),
                name.unwrap_or_else(|| item.agent_id.clone()),
            )
        }
        "assistant" => {
            conn.execute(
                "INSERT OR IGNORE INTO memory_sources
                    (id, name, kind, workspace, accent, snapshot_count, note, ord)
                 VALUES ('assistant', '内嵌助手', '助手提议', 'Hub 收件箱', '#D86A46', 0,
                         '模型建议 · 采纳后入仓', 3)",
                [],
            )?;
            ("assistant".to_string(), "内嵌助手".to_string())
        }
        _ => ("dsh".to_string(), item.agent_id.clone()),
    };
    let mut content = format!("# {}\n\n{}\n", item.title, item.summary);
    if let Some(detail) = &item.detail {
        if !detail.trim().is_empty() {
            content.push_str(&format!("\n{}\n", detail.trim()));
        }
    }
    if !item.evidence.is_empty() {
        content.push_str("\n## 证据\n\n");
        for evidence in &item.evidence {
            content.push_str(&format!("- {evidence}\n"));
        }
    }
    let confidence = item
        .confidence
        .map(|value| format!("{:.0}%", value * 100.0))
        .unwrap_or_else(|| "未标注".to_string());
    content.push_str(&format!(
        "\n---\n来源：{agent_name} · Hub 收件箱 · {} · 置信度 {confidence}\n",
        item.created_at
    ));
    let candidate = Candidate {
        workspace: "Hub 收件箱".into(),
        rel_path: format!("hub-inbox/{}.md", item.id),
        title: item.title.clone(),
        layer: "长期记忆".into(),
        topic: format!("{agent_name} 提交"),
        excerpt: truncate_chars(&clean_excerpt(&item.summary), 120),
        content,
        tags: vec![agent_name, "Hub 收件箱".into()],
    };
    let inserted = ingest_candidate(conn, &source_id, &candidate)?;
    if source_id == "dsh" {
        conn.execute(
            "UPDATE memory_sources SET workspace = 'DSH 记忆收件箱', note = 'Agent 提交记忆 · 只读派生快照' WHERE id = 'dsh'",
            [],
        )?;
    }
    refresh_counts(conn)?;
    Ok(inserted)
}

pub fn ensure_sources(conn: &Connection) -> Result<()> {
    let defaults = [
        (
            "myagents",
            "MyAgents",
            "工作区文件记忆",
            "尚未发现",
            "#E3A03C",
            "尚未采集工作区记忆",
            0,
        ),
        (
            "dsh",
            "DSH",
            "会话与本地记录",
            "本机 DSH",
            "#5D7CDB",
            "尚未接入文件型记忆",
            1,
        ),
        (
            "codex",
            "Codex",
            "原生记忆库",
            "Codex 本地存储",
            "#2F3E38",
            "尚未发现原生记忆",
            2,
        ),
    ];
    for (id, name, kind, workspace, accent, note, ord) in defaults {
        conn.execute(
            "INSERT OR IGNORE INTO memory_sources (id, name, kind, workspace, accent, snapshot_count, note, ord)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
            params![id, name, kind, workspace, accent, note, ord],
        )?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO memory_sources (id, name, kind, workspace, accent, snapshot_count, note, ord)
         SELECT id, name, 'MCP 提交', 'Hub 收件箱', accent, 0, '采纳后保存记忆快照', ord + 1
         FROM agents WHERE id IN ('claude-code','gemini-cli','opencode','workbuddy')",
        [],
    )?;
    Ok(())
}

/// Scan every supported local source and append immutable snapshots for any
/// memory item whose content changed. Existing source files are only read.
pub fn scan(conn: &mut Connection) -> Result<ScanSummary> {
    let mut new_docs = 0usize;
    let myagents = scan_myagents(conn, &mut new_docs)?;
    scan_codex(conn, &mut new_docs)?;

    if myagents.workspaces > 0 {
        let doc_count = latest_count(conn, "myagents")?;
        let workspace_label = if myagents.workspace_names.len() == 1 {
            myagents.workspace_names[0].clone()
        } else {
            format!("{} 个工作区", myagents.workspaces)
        };
        let note = if doc_count > 0 {
            format!("{} 份记忆文件 · 只读快照", doc_count)
        } else {
            "发现工作区，但未找到 USER / MEMORY 等记忆文件".to_string()
        };
        conn.execute(
            "UPDATE memory_sources SET workspace = ?1, snapshot_count = ?2, note = ?3 WHERE id = 'myagents'",
            params![workspace_label, doc_count, note],
        )?;
    } else {
        conn.execute(
            "UPDATE memory_sources SET workspace = '尚未发现', snapshot_count = 0, note = '未找到 MyAgents 工作区' WHERE id = 'myagents'",
            [],
        )?;
    }

    let now = crate::db::now_iso();
    let detail = format!(
        "{} new snapshots, {} workspaces",
        new_docs, myagents.workspaces
    );
    conn.execute(
        "INSERT INTO events (at, actor, kind, subject, detail) VALUES (?1, 'hub', 'memory.scan', 'memory', ?2)",
        params![now, detail],
    )?;
    let message = if new_docs == 0 {
        "记忆扫描完成：没有发现新内容".to_string()
    } else {
        format!("记忆扫描完成：新增 {new_docs} 条只读快照")
    };
    Ok(ScanSummary {
        new_docs,
        workspaces: myagents.workspaces,
        message,
    })
}

struct MyAgentsScan {
    workspaces: usize,
    workspace_names: Vec<String>,
}

fn scan_myagents(conn: &Connection, new_docs: &mut usize) -> Result<MyAgentsScan> {
    let home = env_home("MYAGENTS_HOME", ".myagents");
    let mut workspaces: BTreeSet<PathBuf> = BTreeSet::new();

    // We only read workspacePath fields. Parse errors are deliberately
    // swallowed without printing the config content: the file contains
    // credentials and may be rewritten while MyAgents is running.
    if let Ok(text) = fs::read_to_string(home.join("config.json")) {
        if let Ok(value) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
            if let Some(agents) = value.get("agents").and_then(Value::as_array) {
                for agent in agents {
                    if let Some(path) = agent.get("workspacePath").and_then(Value::as_str) {
                        let path = PathBuf::from(path);
                        if path.is_dir() {
                            workspaces.insert(path);
                        }
                    }
                }
            }
        }
    }
    if let Ok(entries) = fs::read_dir(home.join("projects")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                workspaces.insert(path);
            }
        }
    }

    let mut workspace_names = Vec::new();
    let mut workspaces_with_memory = 0usize;
    for workspace in &workspaces {
        let workspace_name = workspace
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("workspace")
            .to_string();
        let files = myagents_memory_files(workspace);
        if files.is_empty() {
            continue;
        }
        workspaces_with_memory += 1;
        if !workspace_names.contains(&workspace_name) {
            workspace_names.push(workspace_name.clone());
        }
        for path in files {
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let Ok(content) = String::from_utf8(bytes) else {
                continue;
            };
            if content.trim().is_empty() {
                continue;
            }
            let rel_path = path
                .strip_prefix(workspace)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let candidate = myagents_candidate(&workspace_name, &rel_path, content);
            if ingest_candidate(conn, "myagents", &candidate)? {
                *new_docs += 1;
            }
        }
    }
    Ok(MyAgentsScan {
        workspaces: workspaces_with_memory,
        workspace_names,
    })
}

fn myagents_memory_files(workspace: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(workspace) {
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_file() || file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if !has_markdown_ext(&path) {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            if ["USER", "MEMORY", "SOUL", "IDENTITY", "UPDATE_MEMORY"]
                .iter()
                .any(|marker| name.contains(marker))
            {
                files.push(path);
            }
        }
    }
    let memory_dir = workspace.join("memory");
    if memory_dir.is_dir() {
        collect_markdown_files(&memory_dir, &mut files, 0);
    }
    files.sort();
    files.dedup();
    files.truncate(MAX_FILES_PER_SOURCE);
    files
}

fn scan_codex(conn: &Connection, new_docs: &mut usize) -> Result<()> {
    let home = env_home("CODEX_HOME", ".codex");

    let db_path = home.join("memories_1.sqlite");
    if db_path.is_file() {
        if let Err(error) = scan_codex_sqlite(conn, &db_path, new_docs) {
            eprintln!("memory: Codex SQLite store was skipped: {error}");
        }
    }

    for directory_name in ["memories", "memories_v2"] {
        let directory = home.join(directory_name);
        if !directory.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_markdown_files(&directory, &mut files, 0);
        files.sort();
        files.dedup();
        files.truncate(MAX_FILES_PER_SOURCE);
        for path in files {
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if metadata.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let Ok(content) = String::from_utf8(bytes) else {
                continue;
            };
            if content.trim().is_empty() {
                continue;
            }
            let rel_path = format!(
                "{}/{}",
                directory_name,
                path.strip_prefix(&directory)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/")
            );
            let candidate = Candidate {
                workspace: "Codex 本地存储".into(),
                rel_path,
                title: extract_title(&content)
                    .or_else(|| {
                        path.file_stem()
                            .and_then(|stem| stem.to_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| "Codex 记忆".into()),
                layer: "长期记忆".into(),
                topic: "Codex 原生记忆".into(),
                excerpt: extract_excerpt(&content),
                content,
                tags: vec!["Codex".into(), "只读快照".into()],
            };
            if ingest_candidate(conn, "codex", &candidate)? {
                *new_docs += 1;
            }
        }
    }

    let count = latest_count(conn, "codex")?;
    let note = if count > 0 {
        format!("{count} 条原生记忆 · 只读快照")
    } else {
        "尚未发现原生记忆".to_string()
    };
    conn.execute(
        "UPDATE memory_sources SET workspace = 'Codex 本地存储', snapshot_count = ?1, note = ?2 WHERE id = 'codex'",
        params![count, note],
    )?;
    Ok(())
}

fn scan_codex_sqlite(conn: &Connection, path: &Path, new_docs: &mut usize) -> Result<()> {
    let readonly = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("opening read-only Codex memory store {}", path.display()))?;
    let readonly = readonly;
    let has_table: i64 = readonly
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'stage1_outputs'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0);
    if has_table == 0 {
        return Ok(());
    }
    let mut statement = readonly.prepare(
        "SELECT thread_id, COALESCE(raw_memory, ''), COALESCE(rollout_summary, ''), COALESCE(rollout_slug, '')
         FROM stage1_outputs",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (thread_id, raw_memory, rollout_summary, rollout_slug) = row?;
        if raw_memory.trim().is_empty() && rollout_summary.trim().is_empty() {
            continue;
        }
        let content = if raw_memory.trim().is_empty() {
            rollout_summary.clone()
        } else {
            raw_memory
        };
        let title = if rollout_slug.trim().is_empty() {
            format!(
                "Codex 记忆 · {}",
                thread_id.chars().take(8).collect::<String>()
            )
        } else {
            rollout_slug
        };
        let excerpt = if rollout_summary.trim().is_empty() {
            extract_excerpt(&content)
        } else {
            clean_excerpt(&rollout_summary)
        };
        let candidate = Candidate {
            workspace: "Codex 本地存储".into(),
            rel_path: format!("memories_1.sqlite#stage1/{thread_id}"),
            title,
            layer: "长期记忆".into(),
            topic: "Codex 原生记忆".into(),
            excerpt,
            content,
            tags: vec!["Codex".into(), "只读快照".into()],
        };
        if ingest_candidate(conn, "codex", &candidate)? {
            *new_docs += 1;
        }
    }
    Ok(())
}

struct Candidate {
    workspace: String,
    rel_path: String,
    title: String,
    layer: String,
    topic: String,
    excerpt: String,
    content: String,
    tags: Vec<String>,
}

fn myagents_candidate(workspace: &str, rel_path: &str, content: String) -> Candidate {
    let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let upper = file_name.to_ascii_uppercase();
    let stem = file_name
        .strip_suffix(".md")
        .or_else(|| file_name.strip_suffix(".MD"))
        .unwrap_or(file_name);
    let (layer, topic) = if let Some(rest) = rel_path.strip_prefix("memory/") {
        if rest.starts_with("topics/") {
            ("主题", stem.to_string())
        } else if rest.starts_with("gardener/") {
            ("日常记录", "gardener".to_string())
        } else if rest.starts_with("molts/") {
            ("日常记录", "molt".to_string())
        } else {
            ("日常记录", "daily".to_string())
        }
    } else if upper.contains("IDENTITY") || upper.contains("SOUL") {
        ("身份", "协作边界".to_string())
    } else if upper.contains("USER") {
        ("用户", "用户偏好".to_string())
    } else if upper.contains("UPDATE_MEMORY") {
        ("日常记录", "增量记忆".to_string())
    } else if upper.contains("MEMORY") {
        ("长期记忆", "长期记忆".to_string())
    } else {
        ("主题", stem.to_string())
    };
    let title = extract_title(&content).unwrap_or_else(|| stem.to_string());
    Candidate {
        workspace: workspace.to_string(),
        rel_path: rel_path.to_string(),
        title,
        layer: layer.to_string(),
        topic,
        excerpt: extract_excerpt(&content),
        content,
        tags: vec![workspace.to_string(), "只读快照".into()],
    }
}

fn ingest_candidate(conn: &Connection, source_id: &str, candidate: &Candidate) -> Result<bool> {
    let digest = Sha256::digest(candidate.content.as_bytes());
    let sha256 = format!("{digest:x}");
    let existing: Option<(String, String)> = conn
        .query_row(
            "SELECT sha256, snapshot_label FROM memory_docs
             WHERE source_id = ?1 AND workspace = ?2 AND rel_path = ?3
             ORDER BY captured_at DESC, rowid DESC LIMIT 1",
            params![source_id, candidate.workspace, candidate.rel_path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((previous_sha, _)) = &existing {
        if previous_sha == &sha256 {
            return Ok(false);
        }
    }
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM memory_docs WHERE source_id = ?1 AND workspace = ?2 AND rel_path = ?3",
        params![source_id, candidate.workspace, candidate.rel_path],
        |row| row.get(0),
    )?;
    let next_number = existing
        .as_ref()
        .and_then(|(_, label)| label.strip_prefix("快照 "))
        .and_then(|number| number.trim().parse::<u32>().ok())
        .map(|number| number + 1)
        .unwrap_or(count as u32 + 1);
    let snapshot_label = format!("快照 {next_number:02}");
    let id = format!("doc-{}", short_id());
    let snapshot_id = format!("snap-{}", short_id());
    let captured_at = crate::db::now_iso();
    conn.execute(
        "INSERT INTO memory_docs (id, source_id, workspace, rel_path, title, layer, topic, excerpt,
            content, sha256, size_bytes, snapshot_id, snapshot_label, captured_at, immutable,
            tags_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 1, ?15)",
        params![
            id,
            source_id,
            candidate.workspace,
            candidate.rel_path,
            candidate.title,
            candidate.layer,
            candidate.topic,
            candidate.excerpt,
            candidate.content,
            sha256,
            candidate.content.len() as i64,
            snapshot_id,
            snapshot_label,
            captured_at,
            serde_json::to_string(&candidate.tags)?,
        ],
    )?;
    Ok(true)
}

fn latest_count(conn: &Connection, source_id: &str) -> Result<i64> {
    let mut statement = conn.prepare(
        "SELECT workspace, rel_path FROM memory_docs WHERE source_id = ?1
         ORDER BY captured_at DESC, rowid DESC",
    )?;
    let rows = statement.query_map(params![source_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut seen = HashSet::new();
    for row in rows {
        let (workspace, rel_path) = row?;
        seen.insert((workspace, rel_path));
    }
    Ok(seen.len() as i64)
}

fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

fn env_home(variable: &str, default_folder: &str) -> PathBuf {
    if let Some(value) = std::env::var_os(variable).filter(|v| !v.is_empty()) {
        return PathBuf::from(value);
    }
    let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
    home.join(default_folder)
}

fn has_markdown_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

fn collect_markdown_files(directory: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 || out.len() >= MAX_FILES_PER_SOURCE {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES_PER_SOURCE {
            return;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if file_type.is_dir() {
            collect_markdown_files(&path, out, depth + 1);
        } else if file_type.is_file() && has_markdown_ext(&path) {
            out.push(path);
        }
    }
}

fn extract_title(content: &str) -> Option<String> {
    for line in content.trim_start_matches('\u{feff}').lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').trim();
            if !heading.is_empty() {
                return Some(heading.to_string());
            }
        }
    }
    None
}

fn extract_excerpt(content: &str) -> String {
    let content = content.trim_start_matches('\u{feff}');
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("<!--") {
            continue;
        }
        let candidate = clean_excerpt(trimmed);
        if !candidate.is_empty() {
            return truncate_chars(&candidate, 120);
        }
    }
    truncate_chars(&clean_excerpt(content), 120)
}

fn clean_excerpt(text: &str) -> String {
    let mut cleaned = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ");
    for token in ["**", "__", "`"] {
        cleaned = cleaned.replace(token, "");
    }
    let cleaned = cleaned
        .trim_start_matches(['-', '*', '>', ' '])
        .trim()
        .to_string();
    cleaned
}

/// Write the newest MyAgents workspace memory snapshots back to a target
/// workspace. Existing different files are copied to a timestamped backup
/// before being replaced; paths outside the memory layout are never touched.
pub fn restore_workspace(
    docs: &[MemoryDoc],
    source_workspace: &str,
    target_dir: &Path,
) -> Result<RestoreSummary> {
    if !target_dir.is_dir() {
        bail!("目标工作区不存在或不是目录：{}", target_dir.display());
    }
    let selected: Vec<&MemoryDoc> = docs
        .iter()
        .filter(|doc| doc.source_id == "myagents" && doc.workspace == source_workspace)
        .collect();
    if selected.is_empty() {
        bail!("记忆仓库中找不到 MyAgents 工作区「{source_workspace}」的记忆");
    }
    let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let mut written = 0usize;
    let mut backed_up = 0usize;
    let mut unchanged = 0usize;
    let mut skipped = 0usize;
    let mut files = Vec::new();
    for doc in selected {
        if !is_restorable_rel_path(&doc.rel_path) {
            skipped += 1;
            continue;
        }
        let destination = target_dir.join(&doc.rel_path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建目录失败：{}", parent.display()))?;
        }
        let new_content = doc.content.as_bytes();
        if destination.exists() {
            let existing = fs::read(&destination)
                .with_context(|| format!("读取目标文件失败：{}", destination.display()))?;
            if existing == new_content {
                unchanged += 1;
                continue;
            }
            let backup = backup_path(&destination, &stamp);
            fs::copy(&destination, &backup)
                .with_context(|| format!("备份目标文件失败：{}", destination.display()))?;
            backed_up += 1;
        }
        fs::write(&destination, new_content)
            .with_context(|| format!("写入目标文件失败：{}", destination.display()))?;
        written += 1;
        files.push(doc.rel_path.clone());
    }
    Ok(RestoreSummary {
        written,
        backed_up,
        unchanged,
        skipped,
        files,
        target: target_dir.to_string_lossy().to_string(),
    })
}

fn is_restorable_rel_path(rel_path: &str) -> bool {
    if rel_path.is_empty() || rel_path.contains('\\') || rel_path.starts_with('/') {
        return false;
    }
    if rel_path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == ".." || part.starts_with('.'))
    {
        return false;
    }
    if !rel_path.to_ascii_lowercase().ends_with(".md") {
        return false;
    }
    if let Some(rest) = rel_path.strip_prefix("memory/") {
        return !rest.is_empty();
    }
    let upper = rel_path.to_ascii_uppercase();
    ["USER", "MEMORY", "SOUL", "IDENTITY", "UPDATE_MEMORY"]
        .iter()
        .any(|marker| upper.contains(marker))
}

fn backup_path(destination: &Path, stamp: &str) -> PathBuf {
    let file_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("memory");
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let mut attempt = 1u32;
    loop {
        let suffix = if attempt == 1 {
            format!(".trellis-backup-{stamp}")
        } else {
            format!(".trellis-backup-{stamp}-{attempt}")
        };
        let candidate = parent.join(format!("{file_name}{suffix}"));
        if !candidate.exists() {
            return candidate;
        }
        attempt += 1;
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(max_chars).collect();
    truncated.push('…');
    truncated
}
