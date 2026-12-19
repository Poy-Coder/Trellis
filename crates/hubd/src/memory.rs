use anyhow::{bail, Context, Result};
#[path = "memory_io.rs"]
pub(crate) mod transfer;
use hub_core::{InboxItem, MemoryDoc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use trellis_local::{
    privacy::{self, scrub},
    storage,
};

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES_PER_SOURCE: usize = 1200;

#[derive(Debug, Clone)]
pub struct ScanSummary {
    pub new_docs: usize,
    pub unreadable: usize,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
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

/// Only validated documents reach the write lock. One failed row rolls back the batch.
pub fn import_pack(db: &mut Connection, pack: &MemoryPack) -> Result<ImportSummary> {
    let tx = db.transaction()?;
    let conn = &*tx;
    let known_sources: HashSet<String> = conn
        .prepare("SELECT id FROM memory_sources")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut new_docs = 0usize;
    for document in &pack.documents {
        if !known_sources.contains(&document.source_id) {
            bail!("记忆包包含未登记的来源");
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
        if ingest_candidate(conn, &document.source_id, candidate)? {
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
    tx.commit()?;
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

fn registered_sources(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT id FROM agents WHERE kind=id")?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids
        .into_iter()
        .filter(|id| trellis_local::supports_mcp(id))
        .collect())
}

pub(crate) fn refresh_counts(conn: &Connection) -> Result<()> {
    for source_id in registered_sources(conn)?
        .iter()
        .map(String::as_str)
        .chain(["assistant"])
    {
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
        id if trellis_local::supports_mcp(id) => {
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
        _ => bail!("未登记的记忆来源，无法采纳"),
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
    let inserted = ingest_candidate(conn, &source_id, candidate)?;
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
    for id in registered_sources(conn)? {
        conn.execute(
            "INSERT OR IGNORE INTO memory_sources (id, name, kind, workspace, accent, snapshot_count, note, ord)
             SELECT id, name, 'MCP 提交', 'Hub 收件箱', accent, 0, '采纳后保存记忆快照', ord + 1
             FROM agents WHERE id=?1", [id],
        )?;
    }
    Ok(())
}

/// Scan every supported local source and append immutable snapshots for any
/// memory item whose content changed. Existing source files are only read.
pub fn scan(conn: &mut Connection) -> Result<ScanSummary> {
    let mut new_docs = 0usize;
    let mut unreadable = 0;
    let myagents = scan_myagents(conn, &mut new_docs, &mut unreadable).unwrap_or_else(|_| {
        unreadable += 1;
        MyAgentsScan {
            workspaces: 0,
            workspace_names: vec![],
        }
    });
    if scan_codex(conn, &mut new_docs, &mut unreadable).is_err() {
        unreadable += 1;
    }
    refresh_counts(conn)?;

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
            params![identifier(&workspace_label), doc_count, note],
        )?;
    } else if unreadable == 0 && latest_count(conn, "myagents")? == 0 {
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
    let message = if unreadable > 0 {
        format!("{message}，有 {unreadable} 处来源未能读取，将重试")
    } else {
        message
    };
    Ok(ScanSummary {
        unreadable,
        new_docs,
        workspaces: myagents.workspaces,
        message,
    })
}

struct MyAgentsScan {
    workspaces: usize,
    workspace_names: Vec<String>,
}

// Two physical roots with the same folder name must not share a version
// chain. Only persist an opaque root digest and the public, stable label.
// Leave ambiguous pre-upgrade records separate instead of guessing a root.
fn workspace_label(conn: &Connection, root: &Path, name: &str, ambiguous: bool) -> Result<String> {
    let hash = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
    if let Some(label) = conn
        .query_row(
            "SELECT label FROM myagents_workspaces WHERE root_digest=?1",
            [&hash],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(label);
    }
    let name = identifier(name);
    let used: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM myagents_workspaces WHERE label=?1)",
        [&name],
        |r| r.get(0),
    )?;
    let label = if ambiguous || used {
        format!("{name} · {}", &hash[..12])
    } else {
        name
    };
    conn.execute(
        "INSERT INTO myagents_workspaces(root_digest,label) VALUES(?1,?2)",
        params![hash, label],
    )?;
    Ok(label)
}

fn scan_myagents(
    conn: &Connection,
    new_docs: &mut usize,
    unreadable: &mut usize,
) -> Result<MyAgentsScan> {
    let home = env_home("MYAGENTS_HOME", ".myagents");
    let mut workspaces: BTreeSet<PathBuf> = BTreeSet::new();

    // Deserialize only the workspace references. Never report config contents.
    #[derive(Deserialize)]
    struct Local {
        #[serde(default)]
        agents: Vec<LocalAgent>,
    }
    #[derive(Deserialize)]
    struct LocalAgent {
        #[serde(rename = "workspacePath")]
        path: Option<PathBuf>,
    }
    if storage::directory(&home)? {
        let config = home.join("config.json");
        if storage::regular(&config, false).unwrap_or_else(|_| {
            *unreadable += 1;
            false
        }) {
            let settings = storage::read_limited(&config, MAX_FILE_BYTES)
                .ok()
                .and_then(|b| {
                    serde_json::from_slice::<Local>(b.strip_prefix(&[239, 187, 191]).unwrap_or(&b))
                        .ok()
                });
            if let Some(local) = settings {
                for path in local.agents.into_iter().filter_map(|a| a.path).take(256) {
                    match storage::directory(&path) {
                        Ok(true) => {
                            workspaces.insert(path);
                        }
                        Ok(false) => {}
                        Err(_) => *unreadable += 1,
                    }
                }
            } else {
                *unreadable += 1
            }
        }
        for entry in storage::entries(&home.join("projects"), 256, unreadable) {
            if entry.file_type().is_ok_and(|m| m.is_dir()) {
                let path = entry.path();
                if storage::directory(&path).unwrap_or_else(|_| {
                    *unreadable += 1;
                    false
                }) {
                    workspaces.insert(path);
                }
            }
        }
    }
    let mut names = std::collections::HashMap::new();
    let mut candidates = Vec::new();
    let mut canonical = BTreeSet::new();
    for path in workspaces {
        let Ok(workspace) = path.canonicalize() else {
            *unreadable += 1;
            continue;
        };
        if !canonical.insert(workspace.clone()) {
            continue;
        }
        let files = myagents_memory_files(&workspace, unreadable);
        if files.is_empty() {
            continue;
        }
        let name = workspace
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("workspace")
            .to_owned();
        *names.entry(name.clone()).or_insert(0usize) += 1;
        candidates.push((workspace, name, files));
    }
    let mut workspace_names = Vec::new();
    let mut workspaces_with_memory = 0usize;
    for (workspace, name, files) in candidates {
        let workspace_name = workspace_label(conn, &workspace, &name, names[&name] > 1)?;
        workspaces_with_memory += 1;
        if !workspace_names.contains(&workspace_name) {
            workspace_names.push(workspace_name.clone());
        }
        for path in files {
            let Some(content) = read_markdown(&path, unreadable) else {
                continue;
            };
            let rel_path = path
                .strip_prefix(&workspace)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let candidate = myagents_candidate(&workspace_name, &rel_path, content);
            if ingest_candidate(conn, "myagents", candidate)? {
                *new_docs += 1;
            }
        }
    }
    Ok(MyAgentsScan {
        workspaces: workspaces_with_memory,
        workspace_names,
    })
}

fn read_markdown(path: &Path, unreadable: &mut usize) -> Option<String> {
    match storage::read_limited(path, MAX_FILE_BYTES)
        .ok()
        .and_then(|v| String::from_utf8(v).ok())
    {
        Some(text) if text.trim().is_empty() => None,
        Some(text) => Some(text),
        None => {
            *unreadable += 1;
            None
        }
    }
}

fn myagents_memory_files(workspace: &Path, unreadable: &mut usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    {
        for entry in storage::entries(workspace, MAX_FILES_PER_SOURCE, unreadable) {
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
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(transfer::restorable)
            {
                files.push(path);
            }
        }
    }
    let memory_dir = workspace.join("memory");
    collect_markdown_files(&memory_dir, &mut files, 0, unreadable);
    files.sort();
    files.dedup();
    files.truncate(MAX_FILES_PER_SOURCE);
    files
}

fn scan_codex(conn: &Connection, new_docs: &mut usize, unreadable: &mut usize) -> Result<()> {
    let home = env_home("CODEX_HOME", ".codex");

    let db_path = home.join("memories_1.sqlite");
    if !storage::directory(&home)? {
        return Ok(());
    }
    if storage::regular(&db_path, false).unwrap_or_else(|_| {
        *unreadable += 1;
        false
    }) && scan_codex_sqlite(conn, &db_path, new_docs).is_err()
    {
        *unreadable += 1;
    }

    for directory_name in ["memories", "memories_v2"] {
        let directory = home.join(directory_name);
        let mut files = Vec::new();
        collect_markdown_files(&directory, &mut files, 0, unreadable);
        files.sort();
        files.dedup();
        files.truncate(MAX_FILES_PER_SOURCE);
        for path in files {
            let Some(content) = read_markdown(&path, unreadable) else {
                continue;
            };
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
            if ingest_candidate(conn, "codex", candidate)? {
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
    let readonly = trellis_local::storage::open_local(path)?.context("未找到本机记忆数据库")?;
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
         FROM stage1_outputs WHERE coalesce(length(CAST(raw_memory AS BLOB)),0)<=2097152
            AND coalesce(length(CAST(rollout_summary AS BLOB)),0)<=2097152
            AND coalesce(length(rollout_slug),0)<=4096 LIMIT 1200",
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
        if ingest_candidate(conn, "codex", candidate)? {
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

pub(crate) fn migrate(conn: &Connection) -> Result<()> {
    if !conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('memory_docs') WHERE name='privacy_version')",[],|r|r.get::<_,bool>(0))?{
        conn.execute_batch("ALTER TABLE memory_docs ADD COLUMN privacy_version INTEGER NOT NULL DEFAULT 0")?;
    }
    Ok(())
}

fn identifier(name: &str) -> String {
    if privacy::safe_text(name) {
        name.to_owned()
    } else {
        let hash = format!("{:x}", Sha256::digest(name.as_bytes()));
        format!("已隐藏名称-{}", &hash[..12])
    }
}

impl Candidate {
    fn filtered(mut self) -> Self {
        let text = scrub(&self.content);
        if text != self.content {
            // Old excerpts and headings could quote the interior of a removed block.
            self.title = extract_title(&text).unwrap_or_else(|| "已过滤的记忆".into());
            self.excerpt = extract_excerpt(&text);
            self.content = text;
        }
        self.workspace = identifier(&self.workspace);
        self.rel_path = identifier(&self.rel_path);
        for field in [
            &mut self.title,
            &mut self.layer,
            &mut self.topic,
            &mut self.excerpt,
        ] {
            *field = scrub(field);
        }
        self.tags.retain(|t| privacy::safe_text(t));
        self
    }
}

// Older snapshots stay on disk unchanged. Do not expose their unfiltered
// fields, including derived previews, to a client, a tool, or a portable pack.
pub(crate) fn map_memory_doc(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryDoc> {
    let tags: String = row.get(15)?;
    let mut c = Candidate {
        workspace: row.get(2)?,
        rel_path: row.get(3)?,
        title: row.get(4)?,
        layer: row.get(5)?,
        topic: row.get(6)?,
        excerpt: row.get(7)?,
        content: row.get(8)?,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
    };
    let sha256 = if row.get::<_, i64>(16)? < 1 {
        c = c.filtered();
        format!("{:x}", Sha256::digest(c.content.as_bytes()))
    } else {
        row.get(9)?
    };
    Ok(MemoryDoc {
        id: row.get(0)?,
        source_id: row.get(1)?,
        task_ids: vec![],
        workspace: c.workspace,
        rel_path: c.rel_path,
        title: c.title,
        layer: c.layer,
        topic: c.topic,
        excerpt: c.excerpt,
        size_bytes: c.content.len() as u64,
        content: c.content,
        sha256,
        snapshot_id: row.get(11)?,
        snapshot_label: row.get(12)?,
        captured_at: row.get(13)?,
        immutable: row.get::<_, i64>(14)? != 0,
        tags: c.tags,
    })
}

pub(crate) const INSERT_SNAPSHOT:&str=
    "INSERT INTO memory_docs (id,source_id,workspace,rel_path,title,layer,topic,excerpt,
       content,sha256,size_bytes,snapshot_id,snapshot_label,captured_at,immutable,tags_json,privacy_version)
     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,1,?15,?16)";

fn ingest_candidate(conn: &Connection, source_id: &str, candidate: Candidate) -> Result<bool> {
    let candidate = candidate.filtered();
    anyhow::ensure!(
        candidate.content.len() <= MAX_FILE_BYTES as usize,
        "记忆文档超过大小限制"
    );
    let digest = Sha256::digest(candidate.content.as_bytes());
    let sha256 = format!("{digest:x}");
    let tags = serde_json::to_string(&candidate.tags)?;
    // The digest is a lookup hint only. The last document must match in full.
    let existing: Option<(bool, String)> = conn
        .query_row(
            "SELECT CASE WHEN sha256=?4 THEN content=?5 COLLATE BINARY AND title=?6 AND layer=?7
            AND topic=?8 AND excerpt=?9 AND tags_json=?10 ELSE 0 END,snapshot_label
         FROM memory_values WHERE source_id=?1 AND workspace=?2 AND rel_path=?3
         ORDER BY captured_at DESC,rid DESC LIMIT 1",
            params![
                source_id,
                candidate.workspace,
                candidate.rel_path,
                sha256,
                candidate.content,
                candidate.title,
                candidate.layer,
                candidate.topic,
                candidate.excerpt,
                tags
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if matches!(existing, Some((true, _))) {
        return Ok(false);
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
        .map(|number| number.saturating_add(1))
        .unwrap_or(count as u32 + 1);
    let snapshot_label = format!("快照 {next_number:02}");
    let id = format!("doc-{}", uuid::Uuid::new_v4().simple());
    let snapshot_id = format!("snap-{}", uuid::Uuid::new_v4().simple());
    let captured_at = crate::db::now_iso();
    conn.execute(
        INSERT_SNAPSHOT,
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
            tags,
            1,
        ],
    )?;
    Ok(true)
}

fn latest_count(conn: &Connection, source_id: &str) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM (SELECT workspace,rel_path FROM memory_docs WHERE source_id=?1 GROUP BY workspace,rel_path)",[source_id],|r|r.get(0))?)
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

fn collect_markdown_files(
    directory: &Path,
    out: &mut Vec<PathBuf>,
    depth: usize,
    unreadable: &mut usize,
) {
    if depth > 6 || out.len() >= MAX_FILES_PER_SOURCE {
        return;
    }
    for entry in storage::entries(directory, MAX_FILES_PER_SOURCE, unreadable) {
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
            collect_markdown_files(&path, out, depth + 1, unreadable);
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

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(max_chars).collect();
    truncated.push('…');
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roots_with_the_same_name_keep_distinct_histories_after_repeated_scans() -> Result<()> {
        let c = crate::db::Store::fixture_connection()?;
        let a = Path::new("private-a/dashboard");
        let b = Path::new("private-b/dashboard");
        let one = workspace_label(&c, a, "dashboard", true)?;
        let two = workspace_label(&c, b, "dashboard", true)?;
        assert_ne!(one, two);
        assert!(!one.contains("private-a"));
        assert_eq!(one, workspace_label(&c, a, "dashboard", false)?);
        assert_eq!(two, workspace_label(&c, b, "dashboard", false)?);
        for name in [&one, &two] {
            let entry = || myagents_candidate(name, "MEMORY.md", "工作进度".into());
            assert!(ingest_candidate(&c, "myagents", entry())?);
            assert!(!ingest_candidate(&c, "myagents", entry())?);
        }
        assert_eq!(latest_count(&c, "myagents")?, 2);
        assert_eq!(
            c.query_row("SELECT count(*) FROM memory_bodies", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        assert_eq!(workspace_label(&c, b, "dashboard", false)?, two);
        assert_eq!(workspace_label(&c, a, "dashboard", false)?, one);
        Ok(())
    }
}
