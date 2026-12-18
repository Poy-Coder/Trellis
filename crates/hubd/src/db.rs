use anyhow::{anyhow, bail, Context, Result};
use chrono::{Duration, SecondsFormat, Utc};
use hub_core::*;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

#[path = "capability_orders.rs"]
pub(crate) mod capability_orders;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    accent TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS branches (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    color TEXT NOT NULL,
    ord INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    branch_id TEXT NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL,
    progress INTEGER NOT NULL DEFAULT 0,
    priority TEXT NOT NULL DEFAULT 'medium',
    next_action TEXT,
    blocked INTEGER NOT NULL DEFAULT 0,
    blocked_reason TEXT,
    waiting_on TEXT,
    driver_agent TEXT,
    session_ref TEXT,
    labels_json TEXT NOT NULL DEFAULT '[]',
    due TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    lane_order INTEGER NOT NULL DEFAULT 0,
    provenance TEXT
);
CREATE INDEX IF NOT EXISTS idx_tasks_branch ON tasks(branch_id);
CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
CREATE TABLE IF NOT EXISTS task_dependencies (
    task_id TEXT NOT NULL,
    depends_on_task_id TEXT NOT NULL,
    PRIMARY KEY (task_id, depends_on_task_id)
);
CREATE INDEX IF NOT EXISTS idx_task_dependencies_depends_on
    ON task_dependencies(depends_on_task_id);
CREATE TABLE IF NOT EXISTS agents (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    tagline TEXT NOT NULL,
    description TEXT NOT NULL,
    accent TEXT NOT NULL,
    status TEXT NOT NULL,
    last_seen TEXT,
    capabilities_json TEXT NOT NULL DEFAULT '[]',
    model_hint TEXT,
    transport TEXT NOT NULL,
    token TEXT NOT NULL UNIQUE,
    ord INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS inbox (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    detail TEXT,
    evidence_json TEXT NOT NULL DEFAULT '[]',
    task_id TEXT,
    status TEXT NOT NULL,
    created_at TEXT NOT NULL,
    confidence REAL
);
CREATE INDEX IF NOT EXISTS idx_inbox_status ON inbox(status);
CREATE TABLE IF NOT EXISTS memory_sources (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    workspace TEXT NOT NULL,
    accent TEXT NOT NULL,
    snapshot_count INTEGER NOT NULL DEFAULT 0,
    note TEXT NOT NULL,
    ord INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS memory_docs (
    id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL,
    workspace TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    title TEXT NOT NULL,
    layer TEXT NOT NULL,
    topic TEXT NOT NULL,
    excerpt TEXT NOT NULL,
    content TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    snapshot_id TEXT NOT NULL,
    snapshot_label TEXT NOT NULL,
    captured_at TEXT NOT NULL,
    immutable INTEGER NOT NULL DEFAULT 1,
    tags_json TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS profile (
    id TEXT PRIMARY KEY,
    version TEXT NOT NULL,
    summary TEXT NOT NULL,
    sections_json TEXT NOT NULL,
    generated_at TEXT NOT NULL,
    model TEXT,
    source_count INTEGER NOT NULL DEFAULT 0,
    tags_json TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    actor TEXT NOT NULL,
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    detail TEXT
);
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS assistant_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    created_at TEXT NOT NULL
);
"#;

pub fn now_iso() -> String {
    iso(Utc::now())
}

pub fn iso(dt: chrono::DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn minutes_ago(minutes: i64) -> String {
    iso(Utc::now() - Duration::minutes(minutes))
}

fn short_id() -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    id[..8].to_string()
}

fn new_token() -> String {
    format!(
        "th_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub struct Store {
    conn: Mutex<Connection>,
    pub demo: bool,
    data_dir: std::path::PathBuf,
}

#[path = "profiles.rs"]
mod profiles;

/// Exact values shown in the confirmation, never used as replacement fields.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskSnapshot {
    id: String,
    updated_at: String,
    title: String,
    status: String,
    priority: String,
    labels: Vec<String>,
}

pub(crate) enum ConfirmedEdit {
    Status(TaskStatus),
    Priority(Priority),
    Labels(Vec<String>),
}

struct AgentSeed<'a> {
    id: &'a str,
    name: &'a str,
    kind: &'a str,
    tagline: &'a str,
    description: &'a str,
    accent: &'a str,
    capabilities: &'a [&'a str],
    model_hint: &'a str,
    transport: &'a str,
    ord: i64,
}

fn insert_agent_if_missing(conn: &Connection, seed: &AgentSeed<'_>) -> Result<()> {
    let exists: Option<String> = conn
        .query_row(
            "SELECT id FROM agents WHERE id = ?1",
            params![seed.id],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_some() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO agents (id, name, kind, tagline, description, accent, status, last_seen,
            capabilities_json, model_hint, transport, token, ord)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', NULL, ?7, ?8, ?9, ?10, ?11)",
        params![
            seed.id,
            seed.name,
            seed.kind,
            seed.tagline,
            seed.description,
            seed.accent,
            serde_json::to_string(seed.capabilities)?,
            seed.model_hint,
            seed.transport,
            new_token(),
            seed.ord
        ],
    )?;
    Ok(())
}

fn ensure_agents(conn: &Connection) -> Result<()> {
    let seeds = [
        AgentSeed {
            id: "myagents",
            name: "MyAgents",
            kind: "myagents",
            tagline: "桌面 Agent 工作台",
            description: "多 Runtime 的本地工作台，负责记忆整理、日常协作与任务执行。",
            accent: "#E3A03C",
            capabilities: &["工作区记忆", "多 Runtime", "MCP 工具", "任务执行"],
            model_hint: "多模型 · Runtime 可切换",
            transport: "HTTP MCP",
            ord: 0,
        },
        AgentSeed {
            id: "dsh",
            name: "DSH",
            kind: "dsh",
            tagline: "DeepSeek Harness",
            description: "长程任务的执行中枢，擅长通过 MCP 调用工具并保持工作连续性。",
            accent: "#5D7CDB",
            capabilities: &["MCP 工具", "长程执行", "会话记忆", "可编程"],
            model_hint: "DeepSeek Harness",
            transport: "HTTP MCP",
            ord: 1,
        },
        AgentSeed {
            id: "codex",
            name: "Codex",
            kind: "codex",
            tagline: "OpenAI Codex",
            description: "编码执行与原生长期记忆，适合实现、验证与代码库内的连续工作。",
            accent: "#2F3E38",
            capabilities: &["代码执行", "原生记忆", "MCP 工具", "任务拆解"],
            model_hint: "OpenAI Codex",
            transport: "HTTP MCP",
            ord: 2,
        },
        AgentSeed {
            id: "claude-code",
            name: "Claude Code",
            kind: "claude-code",
            tagline: "Anthropic Claude Code",
            description: "按项目跟进本地会话、任务清单与项目记忆。",
            accent: "#CE674B",
            capabilities: &["会话记录", "任务清单", "项目记忆", "MCP 工具"],
            model_hint: "Claude Code",
            transport: "HTTP MCP",
            ord: 3,
        },
        AgentSeed {
            id: "gemini-cli",
            name: "Gemini CLI",
            kind: "gemini-cli",
            tagline: "Google Gemini CLI",
            description: "查看各工作区的会话、用户请求与执行清单。",
            accent: "#4279E7",
            capabilities: &["会话记录", "任务清单", "MCP 工具"],
            model_hint: "Gemini CLI",
            transport: "HTTP MCP",
            ord: 4,
        },
        AgentSeed {
            id: "opencode",
            name: "OpenCode",
            kind: "opencode",
            tagline: "OpenCode",
            description: "从本地会话库跟进多模型任务和待办状态。",
            accent: "#4D5265",
            capabilities: &["会话记录", "任务清单", "MCP 工具"],
            model_hint: "OpenCode",
            transport: "HTTP MCP",
            ord: 5,
        },
        AgentSeed {
            id: "workbuddy",
            name: "WorkBuddy",
            kind: "workbuddy",
            tagline: "腾讯 WorkBuddy",
            description: "跟进本机工作会话、任务清单、产物和记忆。",
            accent: "#129B82",
            capabilities: &["工作会话", "任务清单", "产物", "记忆", "MCP 工具"],
            model_hint: "WorkBuddy",
            transport: "HTTP MCP",
            ord: 6,
        },
        AgentSeed {
            id: "doubao",
            name: "豆包工作",
            kind: "doubao",
            tagline: "豆包工作",
            description: "只读查看本机工作任务、交付文件和任务记忆。",
            accent: "#3377DB",
            capabilities: &["工作会话", "任务清单", "产物", "任务记忆"],
            model_hint: "豆包工作",
            transport: "本机只读",
            ord: 7,
        },
    ];
    for seed in &seeds {
        insert_agent_if_missing(conn, seed)?;
    }
    Ok(())
}

impl Store {
    /// Compatibility only. A running older Hub owns setup, migration and scanning.
    /// Never create a database or seed data in this short-lived connection.
    pub(crate) fn manager_connection(path: &Path, demo: bool, write: bool) -> Result<Self> {
        let flags = if write {
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        let conn = Connection::open_with_flags(path, flags)?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")?;
        Ok(Self {
            conn: Mutex::new(conn),
            demo,
            data_dir: path.parent().context("缺少数据目录")?.to_owned(),
        })
    }

    pub fn open(path: &Path, demo: bool) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating data directory {}", parent.display()))?;
            }
        }
        let mut conn = Connection::open(path)
            .with_context(|| format!("opening hub database {}", path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.execute_batch(SCHEMA)?;
        capability_orders::init(&conn)?;
        ensure_agents(&conn)?;
        crate::memory::ensure_sources(&conn)?;
        if !demo {
            ensure_live_workspace(&conn)?;
        }
        if demo {
            crate::seed::seed_demo(&mut conn)?;
        }
        let data_dir = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        Ok(Self {
            conn: Mutex::new(conn),
            demo,
            data_dir,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().expect("database lock poisoned")
    }

    pub fn scan_memory(&self) -> Result<crate::memory::ScanSummary> {
        let mut conn = self.lock();
        crate::memory::scan(&mut conn)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn import_memory_pack(&self, path: &Path) -> Result<crate::memory::ImportSummary> {
        let mut conn = self.lock();
        crate::memory::import_pack_file(&mut conn, path)
    }

    pub fn save_profile(
        &self,
        summary: String,
        sections: Vec<ProfileSection>,
        model: String,
        source_count: u32,
        tags: Vec<String>,
    ) -> Result<Profile> {
        let conn = self.lock();
        let previous: Option<String> = conn
            .query_row(
                "SELECT version FROM profile WHERE id = 'current'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let next_version = previous
            .as_deref()
            .and_then(|version| version.strip_prefix('v'))
            .and_then(|number| number.parse::<u32>().ok())
            .unwrap_or(0)
            + 1;
        let version = format!("v{next_version}");
        let generated_at = now_iso();
        let sections_json = serde_json::to_string(&sections)?;
        let tags_json = serde_json::to_string(&tags)?;
        conn.execute(
            "INSERT INTO profile (id, version, summary, sections_json, generated_at, model, source_count, tags_json)
             VALUES ('current', ?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                version = excluded.version,
                summary = excluded.summary,
                sections_json = excluded.sections_json,
                generated_at = excluded.generated_at,
                model = excluded.model,
                source_count = excluded.source_count,
                tags_json = excluded.tags_json",
            params![
                version,
                summary,
                sections_json,
                generated_at,
                Some(model),
                source_count,
                tags_json
            ],
        )?;
        let event_detail = format!("new profile from {source_count} memory snapshots");
        append_event(
            &conn,
            "assistant",
            "profile.generate",
            "profile",
            Some(event_detail.as_str()),
        )?;
        let profile = conn.query_row(
            "SELECT id, version, summary, sections_json, generated_at, model, source_count, tags_json
             FROM profile WHERE id = 'current'",
            [],
            map_profile,
        )?;
        Ok(profile)
    }

    pub fn model_settings(&self) -> Result<ModelSettings> {
        let conn = self.lock();
        Ok(ModelSettings {
            protocol: get_setting(&conn, "model.protocol")?.unwrap_or_else(|| "openai".into()),
            base_url: get_setting(&conn, "model.base_url")?.unwrap_or_default(),
            model: get_setting(&conn, "model.model")?.unwrap_or_default(),
            has_key: false,
        })
    }

    pub fn save_model_settings(&self, protocol: &str, base_url: &str, model: &str) -> Result<()> {
        let conn = self.lock();
        for (key, value) in [
            ("model.protocol", protocol),
            ("model.base_url", base_url),
            ("model.model", model),
        ] {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
        }
        Ok(())
    }

    pub fn memory_doc_history(&self, doc_id: &str) -> Result<Vec<MemoryDoc>> {
        let conn = self.lock();
        let key: Option<(String, String, String)> = conn
            .query_row(
                "SELECT source_id, workspace, rel_path FROM memory_docs WHERE id = ?1",
                params![doc_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((source_id, workspace, rel_path)) = key else {
            bail!("找不到记忆文档：{doc_id}");
        };
        let docs = conn
            .prepare(
                "SELECT id, source_id, workspace, rel_path, title, layer, topic, excerpt,
                        content, sha256, size_bytes, snapshot_id, snapshot_label, captured_at,
                        immutable, tags_json
                 FROM memory_docs
                 WHERE source_id = ?1 AND workspace = ?2 AND rel_path = ?3
                 ORDER BY captured_at DESC, rowid DESC",
            )?
            .query_map(params![source_id, workspace, rel_path], map_memory_doc)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(docs)
    }

    pub fn get_state(&self, server: &ServerInfo) -> Result<AppState> {
        let conn = self.lock();
        let projects = conn
            .prepare("SELECT id, name, description, accent FROM projects ORDER BY rowid")?
            .query_map([], map_project)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let branches = conn
            .prepare(
                "SELECT id, project_id, name, description, color, ord
                 FROM branches ORDER BY ord, rowid",
            )?
            .query_map([], map_branch)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let tasks = conn
            .prepare(
                "SELECT id, project_id, branch_id, title, summary, status, progress, priority,
                        next_action, blocked, blocked_reason, waiting_on, driver_agent,
                        session_ref, labels_json, due, created_at, updated_at, lane_order,
                        provenance
                 FROM tasks ORDER BY lane_order ASC, updated_at DESC",
            )?
            .query_map([], map_task)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let agents = query_agents(&conn)?;
        let inbox = conn
            .prepare(
                "SELECT id, agent_id, kind, title, summary, detail, evidence_json, task_id,
                        status, created_at, confidence
                 FROM inbox WHERE status = 'pending' ORDER BY created_at DESC",
            )?
            .query_map([], map_inbox)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let memory_sources = conn
            .prepare(
                "SELECT id, name, kind, workspace, accent, snapshot_count, note, ord
                 FROM memory_sources ORDER BY ord, rowid",
            )?
            .query_map([], map_memory_source)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let all_memory_docs = conn
            .prepare(
                "SELECT id, source_id, workspace, rel_path, title, layer, topic, excerpt,
                        content, sha256, size_bytes, snapshot_id, snapshot_label, captured_at,
                        immutable, tags_json
                 FROM memory_docs ORDER BY captured_at DESC, rowid DESC",
            )?
            .query_map([], map_memory_doc)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // The vault keeps every snapshot immutably. The UI and memory tools
        // work with the newest snapshot for each source/workspace/path.
        let mut seen_latest = HashSet::new();
        let mut memory_docs: Vec<_> = all_memory_docs
            .into_iter()
            .filter(|doc| {
                seen_latest.insert((
                    doc.source_id.clone(),
                    doc.workspace.clone(),
                    doc.rel_path.clone(),
                ))
            })
            .collect();
        // Join only confirmed inbox snapshots. Matching a title or a bare file
        // name would attach unrelated decisions to the next agent's packet.
        let live: HashSet<_> = tasks.iter().map(|t| t.id.as_str()).collect();
        let mut accepted = conn.prepare(
            "SELECT id, agent_id, task_id, detail FROM inbox WHERE kind='memory' AND status='accepted'",
        )?;
        let mut records = accepted.query([])?;
        let mut by_path = std::collections::HashMap::new();
        while let Some(row) = records.next()? {
            let id: String = row.get(0)?;
            let owner: String = row.get(1)?;
            let detail: Option<String> = row.get(3)?;
            let mut links = memory_tasks(row.get(2)?, detail.as_deref());
            links.retain(|id| live.contains(id.as_str()));
            if !links.is_empty() {
                by_path.insert(format!("hub-inbox/{id}.md"), (owner, links));
            }
        }
        for doc in &mut memory_docs {
            if doc.workspace == "Hub 收件箱" {
                if let Some((owner, links)) = by_path.get(&doc.rel_path) {
                    if owner == &doc.source_id {
                        doc.task_ids.clone_from(links);
                    }
                }
            }
        }
        let profile = conn
            .query_row(
                "SELECT id, version, summary, sections_json, generated_at, model, source_count,
                        tags_json
                 FROM profile WHERE id = 'current'",
                [],
                map_profile,
            )
            .optional()?;
        let task_events = conn
            .prepare(
                "SELECT at, actor, kind, subject, detail
                 FROM (
                     SELECT events.id AS id, events.at AS at, events.actor AS actor,
                            events.kind AS kind, events.subject AS subject,
                            events.detail AS detail,
                            ROW_NUMBER() OVER (
                                PARTITION BY tasks.project_id
                                ORDER BY events.id DESC
                            ) AS project_rank
                     FROM events
                     JOIN tasks ON tasks.id = events.subject
                     WHERE events.kind IN ('task.create', 'task.move', 'task.update',
                                           'task.release', 'task.dependency.add',
                                           'task.dependency.remove', 'task.dependency.update',
                                           'mcp.claim_task', 'mcp.release_task',
                                           'mcp.report_progress')
                 )
                 WHERE project_rank <= 300
                 ORDER BY id DESC",
            )?
            .query_map([], |row| {
                Ok(TaskEvent {
                    at: row.get(0)?,
                    actor: row.get(1)?,
                    kind: row.get(2)?,
                    subject: row.get(3)?,
                    detail: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let task_dependencies = conn
            .prepare(
                "SELECT task_id, depends_on_task_id FROM task_dependencies
                 ORDER BY task_id, depends_on_task_id",
            )?
            .query_map([], |row| {
                Ok(TaskDependency {
                    task_id: row.get(0)?,
                    depends_on_task_id: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(AppState {
            server: server.clone(),
            projects,
            branches,
            tasks,
            agents,
            inbox,
            memory_sources,
            memory_docs,
            profile,
            task_events,
            task_dependencies,
        })
    }

    pub fn append_assistant_exchange(
        &self,
        user_content: &str,
        assistant_content: &str,
    ) -> Result<()> {
        let conn = self.lock();
        let now = now_iso();
        conn.execute(
            "INSERT INTO assistant_messages (role, content, created_at) VALUES ('user', ?1, ?2)",
            params![user_content, now],
        )?;
        conn.execute(
            "INSERT INTO assistant_messages (role, content, created_at) VALUES ('assistant', ?1, ?2)",
            params![assistant_content, now],
        )?;
        conn.execute(
            "DELETE FROM assistant_messages
             WHERE id NOT IN (SELECT id FROM assistant_messages ORDER BY id DESC LIMIT 500)",
            [],
        )?;
        Ok(())
    }

    pub fn assistant_history(&self, limit: usize) -> Result<Vec<ChatMessage>> {
        let conn = self.lock();
        let mut statement =
            conn.prepare("SELECT role, content FROM assistant_messages ORDER BY id DESC LIMIT ?1")?;
        let mut messages = statement
            .query_map(params![limit.clamp(1, 500) as i64], |row| {
                Ok(ChatMessage {
                    role: row.get(0)?,
                    content: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        messages.reverse();
        Ok(messages)
    }

    pub fn clear_assistant_history(&self) -> Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM assistant_messages", [])?;
        Ok(())
    }

    pub fn authenticate(&self, token: &str) -> Result<Agent> {
        let conn = self.lock();
        let agent = conn
            .query_row(
                "SELECT id, name, kind, tagline, description, accent, status, last_seen,
                        capabilities_json, model_hint, transport
                 FROM agents WHERE token = ?1 AND kind != 'doubao'",
                params![token],
                map_agent,
            )
            .optional()?
            .ok_or_else(|| anyhow!("invalid agent token"))?;
        let seen = now_iso();
        conn.execute(
            "UPDATE agents SET status = 'online', last_seen = ?1 WHERE id = ?2",
            params![seen, agent.id],
        )?;
        let mut updated = agent;
        updated.status = AgentStatus::Online;
        updated.last_seen = Some(seen);
        Ok(updated)
    }

    pub fn agent_setup(&self, agent_id: &str, endpoint: &str) -> Result<AgentSetup> {
        let conn = self.lock();
        let row: Option<(String, String, String)> = conn
            .query_row(
                "SELECT name, kind, token FROM agents WHERE id = ?1",
                params![agent_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let (name, kind, token) = row.ok_or_else(|| anyhow!("unknown agent: {agent_id}"))?;

        let (format, snippet, instructions): (&str, String, Vec<String>) = match kind.as_str() {
            "myagents" => (
                "json",
                serde_json::to_string_pretty(&serde_json::json!({
                    "id": "trellis",
                    "name": "Trellis 任务与记忆中枢",
                    "type": "http",
                    "url": endpoint,
                    "headers": {
                        "Accept": "application/json, text/event-stream",
                        "Authorization": format!("Bearer {token}")
                    },
                    "description": "Trellis 本地任务、交接与记忆仓库"
                }))?,
                vec![
                    "打开 MyAgents → 设置 → MCP / 工具，新建 HTTP 类型服务：ID 填 trellis，并按左侧字段填写名称、URL 与 Headers。Trellis 不会自动写入 MyAgents 配置。".into(),
                    "在 MyAgents 中启用 trellis：全局 MCP 开关只决定可用集合，每个 Agent 的工具选择决定实际挂载哪些服务；因此请在全局和要使用它的 Agent 两处都勾选 trellis。".into(),
                    "更新 Agent 的 MCP 列表时保留其他已启用的服务，不要覆盖成只有 trellis；如果列表里还没出现，重启对应的 Agent 会话。".into(),
                    "保持 hubd 在后台运行；Agent 调用工具时会以 mcp__trellis__ 开头出现。".into(),
                    "令牌相当于该 Agent 的写入凭据，请不要粘贴到聊天或仓库里。".into(),
                ],
            ),
            "dsh" => (
                "yaml",
                format!(
                    r#"# 文件 1：cordis.patch.yml（配置型 DSH 插件包）
- insert:
    - id: mcp-trellis
      name: '@deepseek-ai/dsh-mcp-client'
      config:
        serverName: trellis
        transport: streamable-http
        url: {endpoint}
        headers:
          Authorization: 'Bearer {token}'
        failOnStartupError: false

# 文件 2：package.json
{{
  "name": "@local/trellis-mcp",
  "version": "1.0.0",
  "private": true,
  "type": "module",
  "dsh": {{ "bundle": {{ "patch": "./cordis.patch.yml" }} }}
}}"#
                ),
                vec![
                    "这是 DSH 的配置型 MCP 插件包：新建目录，写入左侧两个文件，再用 DSH 插件管理安装并启用；Trellis 不会自动修改 profile。".into(),
                    "令牌已内联在 Authorization Header 中；请保护配置文件，不要分享。也可以用 !!js 引用环境变量，但必须确保启动 DSH 的环境里存在对应变量。".into(),
                    "工具会以 mcp__trellis__report_progress、mcp__trellis__submit_memory 等名称出现。".into(),
                    "如果连接失败，先确认 hubd 正在运行且本机端口未被占用。".into(),
                ],
            ),
            "codex" => (
                "toml",
                format!(
                    "# 加入 Codex 的 MCP 配置：\n[mcp_servers.trellis]\nurl = \"{endpoint}\"\nhttp_headers = {{ Authorization = \"Bearer {token}\" }}\nenabled = true"
                ),
                vec![
                    "把左侧 [mcp_servers.trellis] 片段加入 Codex 的配置。".into(),
                    "令牌已内联在 http_headers 中；请保护配置文件，不要分享。Codex 也支持 bearer_token_env_var，但需要启动环境中存在对应变量。".into(),
                    "启用后，新会话可以发现 Trellis 工具。保留客户端的审批设置，先用 get_context 核对连接。".into(),
                ],
            ),
            "claude-code" | "gemini-cli" | "opencode" | "workbuddy" => {
                let headers = serde_json::json!({"Authorization":format!("Bearer {token}")});
                let (config, hint) = match kind.as_str() {
                    "workbuddy" => (
                        serde_json::json!({"mcpServers":{"trellis":{"type":"streamableHttp","url":endpoint,"headers":headers}}}),
                        "在 WorkBuddy 的连接器管理中添加自定义 MCP，保留其他连接器，仅合并 trellis 条目。请使用能连接本机 Hub 的本地任务。",
                    ),
                    "claude-code" => (
                        serde_json::json!({"mcpServers":{"trellis":{"type":"http","url":endpoint,"headers":headers}}}),
                        "合并到用户级 ~/.claude.json 的 mcpServers。进入 Claude Code 后用 /mcp 核对连接。",
                    ),
                    "gemini-cli" => (
                        serde_json::json!({"mcpServers":{"trellis":{"httpUrl":endpoint,"headers":headers}}}),
                        "合并到 ~/.gemini/settings.json 的 mcpServers。进入 Gemini CLI 后用 /mcp list 核对连接。",
                    ),
                    _ => (
                        serde_json::json!({"mcp":{"trellis":{"type":"remote","url":endpoint,"headers":headers,"enabled":true}}}),
                        "合并到用户级 ~/.config/opencode/opencode.json 的 mcp。用 opencode mcp list 核对连接。",
                    ),
                };
                ("json", serde_json::to_string_pretty(&config)?, vec![
                    hint.into(),
                    "仅添加 trellis 条目，保留其他设置。配置含本机专用凭据，请勿上传或发到聊天中。".into(),
                ])
            }
            other => bail!("unsupported agent kind: {other}"),
        };
        Ok(AgentSetup {
            agent_id: agent_id.to_string(),
            display_name: name,
            format: format.to_string(),
            snippet,
            instructions,
        })
    }

    fn next_lane_order(conn: &Connection, project_id: &str, status: TaskStatus) -> Result<i64> {
        let next: i64 = conn.query_row(
            "SELECT COALESCE(MAX(lane_order), -1) + 1 FROM tasks
             WHERE project_id = ?1 AND status = ?2",
            params![project_id, status.as_str()],
            |row| row.get(0),
        )?;
        Ok(next)
    }

    fn create_task_conn(
        &self,
        conn: &Connection,
        req: &CreateTaskRequest,
        actor: &str,
        provenance: &str,
        detail: &str,
    ) -> Result<Task> {
        let title = req.title.trim();
        if title.is_empty() {
            bail!("任务标题不能为空");
        }
        let project_id: String = match &req.project_id {
            Some(id) => {
                let exists: Option<String> = conn
                    .query_row(
                        "SELECT id FROM projects WHERE id = ?1",
                        params![id],
                        |row| row.get(0),
                    )
                    .optional()?;
                exists.ok_or_else(|| anyhow!("未知项目：{id}"))?
            }
            None => conn
                .query_row(
                    "SELECT id FROM projects ORDER BY rowid LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| anyhow!("还没有项目，请先通过 Agent 或演示数据创建一个工作区"))?,
        };
        let branch_id: String = match &req.branch_id {
            Some(id) => {
                let exists: Option<String> = conn
                    .query_row(
                        "SELECT id FROM branches WHERE id = ?1 AND project_id = ?2",
                        params![id, project_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                exists.ok_or_else(|| anyhow!("未知工作线：{id}"))?
            }
            None => conn
                .query_row(
                    "SELECT id FROM branches WHERE project_id = ?1 ORDER BY ord LIMIT 1",
                    params![project_id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| anyhow!("项目下还没有工作线"))?,
        };
        let status = req.status.unwrap_or(TaskStatus::Todo);
        let priority = req.priority.unwrap_or(Priority::Medium);
        let progress = match status {
            TaskStatus::Todo => 0,
            TaskStatus::Doing => 10,
            TaskStatus::Review => 90,
            TaskStatus::Done => 100,
        };
        let lane_order = Self::next_lane_order(conn, &project_id, status)?;
        let now = now_iso();
        let id = format!("t-{}", short_id());
        let labels = req.labels.clone().unwrap_or_default();
        conn.execute(
            "INSERT INTO tasks (id, project_id, branch_id, title, summary, status, progress, priority,
                next_action, blocked, blocked_reason, waiting_on, driver_agent, session_ref,
                labels_json, due, created_at, updated_at, lane_order, provenance)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, NULL, NULL, NULL, NULL, ?10, ?11, ?12, ?12, ?13, ?14)",
            params![
                id,
                project_id,
                branch_id,
                title,
                req.summary.clone().unwrap_or_default(),
                status.as_str(),
                progress as i64,
                priority.as_str(),
                req.next_action.clone(),
                serde_json::to_string(&labels)?,
                req.due.clone(),
                now,
                lane_order,
                provenance
            ],
        )?;
        append_event(conn, actor, "task.create", &id, Some(detail))?;
        load_task_conn(conn, &id)
    }

    pub fn create_project(&self, name: &str, description: &str) -> Result<Project> {
        let conn = self.lock();
        let name = name.trim();
        if name.is_empty() {
            bail!("工作区名称不能为空");
        }
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))?;
        let accents = ["#6F4E37", "#D86A46", "#5B7CD3", "#C49135", "#6F8F77"];
        let accent = accents[count as usize % accents.len()];
        let id = format!("p-{}", short_id());
        let branch_id = format!("b-{}", short_id());
        conn.execute(
            "INSERT INTO projects (id, name, description, accent) VALUES (?1, ?2, ?3, ?4)",
            params![id, name, description.trim(), accent],
        )?;
        conn.execute(
            "INSERT INTO branches (id, project_id, name, description, color, ord)
             VALUES (?1, ?2, '主线', '持续推进的主工作线', '#D86A46', 0)",
            params![branch_id, id],
        )?;
        append_event(
            &conn,
            "user",
            "project.create",
            &id,
            Some(&format!("创建工作区：{name}")),
        )?;
        Ok(Project {
            id,
            name: name.to_string(),
            description: description.trim().to_string(),
            accent: accent.to_string(),
        })
    }

    pub fn update_project(
        &self,
        project_id: &str,
        name: &str,
        description: &str,
    ) -> Result<Project> {
        let conn = self.lock();
        let name = name.trim();
        if name.is_empty() {
            bail!("工作区名称不能为空");
        }
        let exists: Option<String> = conn
            .query_row(
                "SELECT id FROM projects WHERE id = ?1",
                params![project_id],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            bail!("未知工作区：{project_id}");
        }
        let description = description.trim();
        conn.execute(
            "UPDATE projects SET name = ?1, description = ?2 WHERE id = ?3",
            params![name, description, project_id],
        )?;
        append_event(
            &conn,
            "user",
            "project.update",
            project_id,
            Some(&format!("更新工作区：{name}")),
        )?;
        let project = conn.query_row(
            "SELECT id, name, description, accent FROM projects WHERE id = ?1",
            params![project_id],
            map_project,
        )?;
        Ok(project)
    }

    pub fn delete_project(&self, project_id: &str) -> Result<Project> {
        let mut conn = self.lock();
        let project = conn
            .query_row(
                "SELECT id, name, description, accent FROM projects WHERE id = ?1",
                params![project_id],
                map_project,
            )
            .optional()?
            .ok_or_else(|| anyhow!("未知工作区：{project_id}"))?;
        let task_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE project_id = ?1",
            params![project_id],
            |row| row.get(0),
        )?;
        if task_count > 0 {
            bail!("工作区还有 {task_count} 个任务，先删除或迁移任务后再删除工作区");
        }
        let project_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))?;
        if project_count <= 1 {
            bail!("至少保留一个工作区");
        }
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM branches WHERE project_id = ?1",
            params![project_id],
        )?;
        tx.execute("DELETE FROM projects WHERE id = ?1", params![project_id])?;
        append_event(
            &tx,
            "user",
            "project.delete",
            project_id,
            Some(&format!("删除工作区：{}", project.name)),
        )?;
        tx.commit()?;
        Ok(project)
    }

    pub fn update_branch(
        &self,
        branch_id: &str,
        name: &str,
        description: &str,
        color: Option<&str>,
    ) -> Result<Branch> {
        let conn = self.lock();
        let name = name.trim();
        if name.is_empty() {
            bail!("工作线名称不能为空");
        }
        let current_color: Option<String> = conn
            .query_row(
                "SELECT color FROM branches WHERE id = ?1",
                params![branch_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(current_color) = current_color else {
            bail!("未知工作线：{branch_id}");
        };
        let color = match color {
            Some(color) => {
                let color = color.trim();
                if color.len() != 7
                    || !color.starts_with('#')
                    || !color[1..]
                        .chars()
                        .all(|character| character.is_ascii_hexdigit())
                {
                    bail!("工作线颜色必须是 #RRGGBB 格式");
                }
                color.to_string()
            }
            None => current_color,
        };
        conn.execute(
            "UPDATE branches SET name = ?1, description = ?2, color = ?3 WHERE id = ?4",
            params![name, description.trim(), color, branch_id],
        )?;
        append_event(
            &conn,
            "user",
            "branch.update",
            branch_id,
            Some(&format!("编辑工作线：{name}")),
        )?;
        let branch = conn.query_row(
            "SELECT id, project_id, name, description, color, ord
             FROM branches WHERE id = ?1",
            params![branch_id],
            map_branch,
        )?;
        Ok(branch)
    }

    pub fn move_branch(&self, branch_id: &str, direction: &str) -> Result<Branch> {
        let conn = self.lock();
        let current: Option<(String, i64)> = conn
            .query_row(
                "SELECT project_id, ord FROM branches WHERE id = ?1",
                params![branch_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((project_id, ord)) = current else {
            bail!("未知工作线：{branch_id}");
        };
        let neighbor: Option<(String, i64)> = match direction {
            "up" => conn
                .query_row(
                    "SELECT id, ord FROM branches
                     WHERE project_id = ?1 AND ord < ?2
                     ORDER BY ord DESC, rowid DESC LIMIT 1",
                    params![project_id, ord],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?,
            "down" => conn
                .query_row(
                    "SELECT id, ord FROM branches
                     WHERE project_id = ?1 AND ord > ?2
                     ORDER BY ord ASC, rowid ASC LIMIT 1",
                    params![project_id, ord],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?,
            _ => bail!("方向只能是 up 或 down"),
        };
        let Some((neighbor_id, neighbor_ord)) = neighbor else {
            bail!(
                "这条工作线已经在{}",
                if direction == "up" {
                    "最前面"
                } else {
                    "最后面"
                }
            );
        };
        conn.execute(
            "UPDATE branches
             SET ord = CASE id WHEN ?1 THEN ?2 WHEN ?3 THEN ?4 END
             WHERE id IN (?1, ?3)",
            params![branch_id, neighbor_ord, neighbor_id, ord],
        )?;
        append_event(
            &conn,
            "user",
            "branch.move",
            branch_id,
            Some(if direction == "up" {
                "上移工作线"
            } else {
                "下移工作线"
            }),
        )?;
        let branch = conn.query_row(
            "SELECT id, project_id, name, description, color, ord
             FROM branches WHERE id = ?1",
            params![branch_id],
            map_branch,
        )?;
        Ok(branch)
    }

    pub fn delete_branch(&self, branch_id: &str) -> Result<Branch> {
        let conn = self.lock();
        let branch = conn
            .query_row(
                "SELECT id, project_id, name, description, color, ord
                 FROM branches WHERE id = ?1",
                params![branch_id],
                map_branch,
            )
            .optional()?
            .ok_or_else(|| anyhow!("未知工作线：{branch_id}"))?;
        let task_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE branch_id = ?1",
            params![branch_id],
            |row| row.get(0),
        )?;
        if task_count > 0 {
            bail!("这条工作线里还有 {task_count} 个任务，请先移动或删除任务");
        }
        let branch_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM branches WHERE project_id = ?1",
            params![branch.project_id],
            |row| row.get(0),
        )?;
        if branch_count <= 1 {
            bail!("至少需要保留一条工作线");
        }
        conn.execute("DELETE FROM branches WHERE id = ?1", params![branch_id])?;
        append_event(
            &conn,
            "user",
            "branch.delete",
            branch_id,
            Some(&format!("删除工作线：{}", branch.name)),
        )?;
        Ok(branch)
    }

    pub fn add_task_dependency(
        &self,
        task_id: &str,
        depends_on_task_id: &str,
    ) -> Result<TaskDependency> {
        let conn = self.lock();
        if task_id == depends_on_task_id {
            bail!("任务不能依赖自己");
        }
        let task = load_task_conn(&conn, task_id)?;
        let depends_on = load_task_conn(&conn, depends_on_task_id)?;
        if task.project_id != depends_on.project_id {
            bail!(
                "不能跨工作区添加任务依赖：任务「{}」和前置任务「{}」属于不同的工作区",
                task.title,
                depends_on.title
            );
        }
        let existing: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM task_dependencies WHERE task_id = ?1 AND depends_on_task_id = ?2",
                params![task_id, depends_on_task_id],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_some() {
            return Ok(TaskDependency {
                task_id: task_id.to_string(),
                depends_on_task_id: depends_on_task_id.to_string(),
            });
        }
        let edges: Vec<(String, String)> = conn
            .prepare("SELECT task_id, depends_on_task_id FROM task_dependencies")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut stack = vec![depends_on_task_id.to_string()];
        let mut seen = HashSet::new();
        while let Some(current) = stack.pop() {
            if current == task_id {
                bail!(
                    "添加这条依赖会形成循环：{} 已经在等待 {}",
                    depends_on.title,
                    task.title
                );
            }
            if !seen.insert(current.clone()) {
                continue;
            }
            for (from, to) in &edges {
                if from == &current {
                    stack.push(to.clone());
                }
            }
        }
        conn.execute(
            "INSERT INTO task_dependencies (task_id, depends_on_task_id) VALUES (?1, ?2)",
            params![task_id, depends_on_task_id],
        )?;
        append_event(
            &conn,
            "user",
            "task.dependency.add",
            task_id,
            Some(&format!("添加前置任务：{}", depends_on.title)),
        )?;
        Ok(TaskDependency {
            task_id: task_id.to_string(),
            depends_on_task_id: depends_on_task_id.to_string(),
        })
    }

    pub fn remove_task_dependency(&self, task_id: &str, depends_on_task_id: &str) -> Result<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "DELETE FROM task_dependencies WHERE task_id = ?1 AND depends_on_task_id = ?2",
            params![task_id, depends_on_task_id],
        )?;
        if changed > 0 {
            append_event(
                &conn,
                "user",
                "task.dependency.remove",
                task_id,
                Some("移除了一条前置任务依赖"),
            )?;
        }
        Ok(changed > 0)
    }

    pub fn delete_task(&self, task_id: &str) -> Result<Task> {
        let conn = self.lock();
        let task = load_task_conn(&conn, task_id)?;
        conn.execute(
            "DELETE FROM task_dependencies WHERE task_id = ?1 OR depends_on_task_id = ?1",
            params![task_id],
        )?;
        conn.execute(
            "UPDATE inbox SET task_id = NULL WHERE task_id = ?1",
            params![task_id],
        )?;
        conn.execute("DELETE FROM tasks WHERE id = ?1", params![task_id])?;
        append_event(
            &conn,
            "user",
            "task.delete",
            task_id,
            Some(&format!("删除任务：{}", task.title)),
        )?;
        Ok(task)
    }

    /// 以指定 actor 与事件明细更新任务；旧 `update_task` 委托到本方法，保持原有事件文本。
    pub fn update_task_as(
        &self,
        task_id: &str,
        request: &UpdateTaskRequest,
        actor: &str,
        detail: &str,
    ) -> Result<Task> {
        let conn = self.lock();
        let current = load_task_conn(&conn, task_id)?;
        let title = match request.title.as_deref() {
            Some(title) => {
                let title = title.trim();
                if title.is_empty() {
                    bail!("任务标题不能为空");
                }
                title.to_string()
            }
            None => current.title.clone(),
        };
        let summary = request
            .summary
            .clone()
            .unwrap_or_else(|| current.summary.clone());
        let next_action = match &request.next_action {
            Some(value) if value.trim().is_empty() => None,
            Some(value) => Some(value.trim().to_string()),
            None => current.next_action.clone(),
        };
        let due = match &request.due {
            Some(value) if value.trim().is_empty() => None,
            Some(value) => Some(value.trim().to_string()),
            None => current.due.clone(),
        };
        let priority = request.priority.unwrap_or(current.priority);
        if let Some(depends_on) = &request.depends_on {
            sync_task_dependencies(&conn, task_id, depends_on)?;
        }
        conn.execute(
            "UPDATE tasks
             SET title = ?1, summary = ?2, next_action = ?3, priority = ?4, due = ?5, updated_at = ?6
             WHERE id = ?7",
            params![
                title,
                summary,
                next_action,
                priority.as_str(),
                due,
                now_iso(),
                task_id
            ],
        )?;
        append_event(&conn, actor, "task.update", task_id, Some(detail))?;
        load_task_conn(&conn, task_id)
    }

    pub fn update_task(&self, task_id: &str, request: &UpdateTaskRequest) -> Result<Task> {
        self.update_task_as(task_id, request, "user", "编辑了任务内容")
    }

    pub fn create_branch(
        &self,
        project_id: Option<&str>,
        name: &str,
        description: &str,
    ) -> Result<Branch> {
        let conn = self.lock();
        let name = name.trim();
        if name.is_empty() {
            bail!("工作线名称不能为空");
        }
        let project_id: String = match project_id {
            Some(id) => conn
                .query_row(
                    "SELECT id FROM projects WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| anyhow!("未知项目：{id}"))?,
            None => conn
                .query_row(
                    "SELECT id FROM projects ORDER BY rowid LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| anyhow!("还没有项目，请先初始化工作区"))?,
        };
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM branches WHERE project_id = ?1",
            params![project_id],
            |row| row.get(0),
        )?;
        let ord: i64 = conn.query_row(
            "SELECT COALESCE(MAX(ord), -1) + 1 FROM branches WHERE project_id = ?1",
            params![project_id],
            |row| row.get(0),
        )?;
        let palette = ["#D86A46", "#C49135", "#5B7CD3", "#6F8F77", "#A37B5B"];
        let color = palette[count as usize % palette.len()];
        let description = if description.trim().is_empty() {
            "新工作线".to_string()
        } else {
            description.trim().to_string()
        };
        let id = format!("b-{}", short_id());
        conn.execute(
            "INSERT INTO branches (id, project_id, name, description, color, ord)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, project_id, name, description, color, ord],
        )?;
        append_event(
            &conn,
            "user",
            "branch.create",
            &id,
            Some(&format!("创建工作线：{name}")),
        )?;
        let branch = conn.query_row(
            "SELECT id, project_id, name, description, color, ord
             FROM branches WHERE id = ?1",
            params![id],
            map_branch,
        )?;
        Ok(branch)
    }

    pub fn create_task(&self, req: &CreateTaskRequest) -> Result<Task> {
        let detail = format!("创建任务：{}", req.title.trim());
        self.create_task_as(req, "user", "手动创建", &detail)
    }

    /// 以指定 actor / provenance / 事件明细创建任务；旧 `create_task` 委托到本方法。
    pub fn create_task_as(
        &self,
        req: &CreateTaskRequest,
        actor: &str,
        provenance: &str,
        detail: &str,
    ) -> Result<Task> {
        let conn = self.lock();
        self.create_task_conn(&conn, req, actor, provenance, detail)
    }

    pub fn move_task(&self, task_id: &str, status: TaskStatus) -> Result<Task> {
        let conn = self.lock();
        let current = load_task_conn(&conn, task_id)?;
        if current.status == status {
            return Ok(current);
        }
        let detail = format!("手动移动：{} → {}", current.status.label(), status.label());
        self.move_task_conn(&conn, current, task_id, status, "user", &detail)
    }

    /// 以指定 actor 与事件明细移动任务；旧 `move_task` 委托到本方法，保持原有事件文本。
    pub fn move_task_as(
        &self,
        task_id: &str,
        status: TaskStatus,
        actor: &str,
        detail: &str,
    ) -> Result<Task> {
        let conn = self.lock();
        let current = load_task_conn(&conn, task_id)?;
        if current.status == status {
            return Ok(current);
        }
        self.move_task_conn(&conn, current, task_id, status, actor, detail)
    }

    fn move_progress(conn: &Connection, current: &Task, status: TaskStatus) -> Result<u8> {
        if matches!(
            status,
            TaskStatus::Doing | TaskStatus::Review | TaskStatus::Done
        ) {
            let unmet: Vec<String> = conn
                .prepare(
                    "SELECT dependency.title
                     FROM task_dependencies edge
                     JOIN tasks dependency ON dependency.id = edge.depends_on_task_id
                     WHERE edge.task_id = ?1 AND dependency.status != 'done'
                     ORDER BY dependency.title",
                )?
                .query_map(params![current.id], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if !unmet.is_empty() {
                bail!(
                    "还有前置任务未完成：{}。先完成前置任务，或把本任务留在待办等待。",
                    unmet.join("、")
                );
            }
        }
        Ok(match status {
            TaskStatus::Todo => 0,
            TaskStatus::Doing => current.progress.clamp(10, 99),
            TaskStatus::Review => current.progress.clamp(85, 100),
            TaskStatus::Done => 100,
        })
    }

    /// Keep confirmation, dependency checks, the single edit and its event
    /// inside the same SQLite write transaction, including across Hub processes.
    pub(crate) fn apply_confirmed_edit(
        &self,
        old: TaskSnapshot,
        edit: ConfirmedEdit,
    ) -> Result<Task> {
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let labels: Option<String> = tx
            .query_row(
                "SELECT labels_json FROM tasks
                 WHERE id=?1 AND updated_at=?2 AND title=?3 AND status=?4 AND priority=?5",
                params![old.id, old.updated_at, old.title, old.status, old.priority],
                |row| row.get(0),
            )
            .optional()?;
        // Compare the stored list, not map_task's fallback for invalid JSON.
        let labels = labels.and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok());
        if labels.as_ref() != Some(&old.labels) {
            bail!("任务已变更或已删除，请刷新后重新确认");
        }
        let current = load_task_conn(&tx, &old.id)?;
        let stamp = Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true);
        let (count, kind, detail) = match edit {
            ConfirmedEdit::Status(next) => {
                if next == current.status {
                    bail!("任务状态没有变化");
                }
                // Unlike a direct board move, this operation is never allowed
                // to clear a block, release a claim or detach a session.
                if current.blocked
                    || current.blocked_reason.is_some()
                    || current.waiting_on.is_some()
                {
                    bail!("任务有阻塞或等待事项，请在任务看板中处理后再改状态");
                }
                if next == TaskStatus::Todo
                    && (current.driver_agent.is_some() || current.session_ref.is_some())
                {
                    bail!("退回待办涉及释放执行者或会话，请在任务看板中处理");
                }
                let progress = Self::move_progress(&tx, &current, next)?;
                let count = tx.execute(
                    "UPDATE tasks SET status=?1, progress=?2, updated_at=?3 WHERE id=?4",
                    params![next.as_str(), progress, stamp, old.id],
                )?;
                let detail = format!(
                    "确认更改状态：{} → {}，进度 {}%",
                    current.status.label(),
                    next.label(),
                    progress
                );
                (count, "task.move", detail)
            }
            ConfirmedEdit::Priority(next) => {
                if next == current.priority {
                    bail!("优先级没有变化");
                }
                let count = tx.execute(
                    "UPDATE tasks SET priority=?1, updated_at=?2 WHERE id=?3",
                    params![next.as_str(), stamp, old.id],
                )?;
                let detail = format!(
                    "确认更改优先级：{} → {}",
                    current.priority.label(),
                    next.label()
                );
                (count, "task.update", detail)
            }
            ConfirmedEdit::Labels(next) => {
                if next == old.labels {
                    bail!("分类标签没有变化");
                }
                let count = tx.execute(
                    "UPDATE tasks SET labels_json=?1, updated_at=?2 WHERE id=?3",
                    params![serde_json::to_string(&next)?, stamp, old.id],
                )?;
                let detail = format!(
                    "确认更改分类标签：{} 项 → {} 项",
                    old.labels.len(),
                    next.len()
                );
                (count, "task.update", detail)
            }
        };
        if count != 1 {
            bail!("未更新任务，请刷新后重新确认");
        }
        append_event(&tx, "user", kind, &old.id, Some(&detail))?;
        let updated = load_task_conn(&tx, &old.id)?;
        tx.commit()?;
        Ok(updated)
    }

    fn move_task_conn(
        &self,
        conn: &Connection,
        current: Task,
        task_id: &str,
        status: TaskStatus,
        actor: &str,
        detail: &str,
    ) -> Result<Task> {
        let progress = Self::move_progress(conn, &current, status)?;
        let lane_order = Self::next_lane_order(&conn, &current.project_id, status)?;
        let now = now_iso();
        let (driver_agent, session_ref) = if status == TaskStatus::Todo {
            (None, None)
        } else {
            (current.driver_agent.clone(), current.session_ref.clone())
        };
        conn.execute(
            "UPDATE tasks
             SET status = ?1, progress = ?2, blocked = 0, blocked_reason = NULL,
                 waiting_on = NULL, driver_agent = ?3, session_ref = ?4,
                 updated_at = ?5, lane_order = ?6
             WHERE id = ?7",
            params![
                status.as_str(),
                progress as i64,
                driver_agent,
                session_ref,
                now,
                lane_order,
                task_id
            ],
        )?;
        append_event(&conn, actor, "task.move", task_id, Some(detail))?;
        load_task_conn(&conn, task_id)
    }

    pub fn resolve_inbox(
        &self,
        inbox_id: &str,
        accepted: bool,
        fallback_project_id: Option<&str>,
    ) -> Result<InboxItem> {
        let conn = self.lock();
        let item = load_inbox_conn(&conn, inbox_id)?;
        if item.status != InboxStatus::Pending {
            return Ok(item);
        }
        if accepted && item.kind == InboxKind::Proposal {
            let task = self.create_task_from_proposal(&conn, &item, fallback_project_id)?;
            conn.execute(
                "UPDATE inbox SET task_id = ?1 WHERE id = ?2",
                params![task.id, inbox_id],
            )?;
        }
        if accepted && item.kind == InboxKind::Memory {
            crate::memory::ingest_inbox_memory(&conn, &item)?;
        }
        let status = if accepted {
            InboxStatus::Accepted
        } else {
            InboxStatus::Dismissed
        };
        conn.execute(
            "UPDATE inbox SET status = ?1 WHERE id = ?2",
            params![status.as_str(), inbox_id],
        )?;
        append_event(
            &conn,
            "user",
            "inbox.resolve",
            inbox_id,
            Some(if accepted { "已采纳" } else { "已忽略" }),
        )?;
        load_inbox_conn(&conn, inbox_id)
    }

    fn create_task_from_proposal(
        &self,
        conn: &Connection,
        item: &InboxItem,
        fallback_project_id: Option<&str>,
    ) -> Result<Task> {
        let detail: Value = item
            .detail
            .as_deref()
            .and_then(|detail| serde_json::from_str(detail).ok())
            .unwrap_or(Value::Null);
        let detail_str = |key: &str| -> Option<String> {
            detail
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let hint_project_id = detail_str("project_id");
        let hint_branch_id = detail_str("branch_id");
        let project_id = match hint_project_id {
            Some(project_id) if project_exists(conn, &project_id)? => project_id,
            _ => match fallback_project_id
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                Some(project_id) if project_exists(conn, project_id)? => project_id.to_string(),
                _ => conn
                    .query_row(
                        "SELECT id FROM projects ORDER BY rowid LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| anyhow!("还没有工作区，无法采纳任务建议"))?,
            },
        };
        let hint_branch = match hint_branch_id {
            Some(branch_id) => {
                let exists: Option<i64> = conn
                    .query_row(
                        "SELECT 1 FROM branches WHERE id = ?1 AND project_id = ?2",
                        params![branch_id, project_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                if exists.is_some() {
                    Some(branch_id)
                } else {
                    None
                }
            }
            None => None,
        };
        let branch_id = match hint_branch {
            Some(branch_id) => branch_id,
            None => conn
                .query_row(
                    "SELECT id FROM branches WHERE project_id = ?1
                     ORDER BY ord, rowid LIMIT 1",
                    params![project_id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| anyhow!("工作区下还没有工作线，无法采纳任务建议"))?,
        };
        let req = CreateTaskRequest {
            project_id: Some(project_id),
            branch_id: Some(branch_id),
            title: item.title.clone(),
            summary: Some(item.summary.clone()),
            next_action: detail_str("next_action"),
            labels: Some(vec!["来自 Agent 建议".into()]),
            ..Default::default()
        };
        let detail = format!("创建任务：{}", req.title.trim());
        self.create_task_conn(conn, &req, "user", "手动创建", &detail)
    }

    // ---------------------------------------------------------------------
    // Agent-facing tool operations
    // ---------------------------------------------------------------------

    pub fn claim_task(
        &self,
        agent: &Agent,
        task_id: &str,
        session_ref: Option<String>,
    ) -> Result<Task> {
        let conn = self.lock();
        let current = load_task_conn(&conn, task_id)?;
        if current.status == TaskStatus::Done {
            bail!("任务已完成，不能继续认领；请先在 Hub 里重新打开它");
        }
        if current.status != TaskStatus::Todo {
            if let Some(owner) = current.driver_agent.as_deref() {
                if owner != agent.id {
                    let owner_name: Option<String> = conn
                        .query_row(
                            "SELECT name FROM agents WHERE id = ?1",
                            params![owner],
                            |row| row.get(0),
                        )
                        .optional()?;
                    let owner_name = owner_name.unwrap_or_else(|| owner.to_string());
                    bail!(
                        "任务当前由 {owner_name}（{owner}）认领，状态为「{}」。如确需接手，请先让原执行者调用 release_task，或在 Hub 中把任务移回待办后再认领。",
                        current.status.label()
                    );
                }
            }
        }
        let unmet_dependencies: Vec<String> = conn
            .prepare(
                "SELECT dependency.title
                 FROM task_dependencies edge
                 JOIN tasks dependency ON dependency.id = edge.depends_on_task_id
                 WHERE edge.task_id = ?1 AND dependency.status != 'done'
                 ORDER BY dependency.title",
            )?
            .query_map(params![task_id], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !unmet_dependencies.is_empty() {
            bail!(
                "任务仍在等待前置任务完成：{}。完成后再认领。",
                unmet_dependencies.join("、")
            );
        }
        let new_status = if current.status == TaskStatus::Todo {
            TaskStatus::Doing
        } else {
            current.status
        };
        let progress = if new_status == TaskStatus::Doing && current.progress == 0 {
            10
        } else {
            current.progress
        };
        let lane_order = if new_status != current.status {
            Self::next_lane_order(&conn, &current.project_id, new_status)?
        } else {
            current.lane_order
        };
        let session = session_ref.or(current.session_ref.clone());
        let now = now_iso();
        conn.execute(
            "UPDATE tasks
             SET driver_agent = ?1, session_ref = ?2, status = ?3, progress = ?4,
                 updated_at = ?5, lane_order = ?6
             WHERE id = ?7",
            params![
                agent.id,
                session,
                new_status.as_str(),
                progress as i64,
                now,
                lane_order,
                task_id
            ],
        )?;
        append_event(
            &conn,
            &agent.id,
            "mcp.claim_task",
            task_id,
            Some(&format!("{} 认领任务", agent.name)),
        )?;
        load_task_conn(&conn, task_id)
    }

    pub fn release_task(&self, agent: &Agent, task_id: &str) -> Result<Task> {
        let conn = self.lock();
        let current = load_task_conn(&conn, task_id)?;
        if current.driver_agent.as_deref() != Some(agent.id.as_str()) {
            bail!("该任务当前不是由 {} 执行，无法释放", agent.name);
        }
        conn.execute(
            "UPDATE tasks SET driver_agent = NULL, session_ref = NULL, updated_at = ?1 WHERE id = ?2",
            params![now_iso(), task_id],
        )?;
        append_event(
            &conn,
            &agent.id,
            "mcp.release_task",
            task_id,
            Some(&format!("{} 释放任务", agent.name)),
        )?;
        load_task_conn(&conn, task_id)
    }

    pub fn release_task_driver(&self, task_id: &str) -> Result<Task> {
        let conn = self.lock();
        let current = load_task_conn(&conn, task_id)?;
        if current.driver_agent.is_none() {
            return Ok(current);
        }
        conn.execute(
            "UPDATE tasks SET driver_agent = NULL, session_ref = NULL, updated_at = ?1 WHERE id = ?2",
            params![now_iso(), task_id],
        )?;
        append_event(
            &conn,
            "user",
            "task.release",
            task_id,
            Some("用户释放了任务执行者"),
        )?;
        load_task_conn(&conn, task_id)
    }

    pub fn report_progress(&self, agent: &Agent, args: &Value) -> Result<Task> {
        let conn = self.lock();
        let task_id = arg_str(args, "task_id").ok_or_else(|| anyhow!("task_id 是必填项"))?;
        let current = load_task_conn(&conn, &task_id)?;
        if current.status == TaskStatus::Done {
            bail!("任务已完成；如要继续，请让用户在 Hub 里重新打开任务");
        }

        let status_arg = arg_str(args, "status").map(|s| s.to_ascii_lowercase());
        let blocked_arg = args.get("blocked").and_then(Value::as_bool);
        let requested_block = status_arg.as_deref() == Some("blocked") || blocked_arg == Some(true);
        let mut status = current.status;
        if let Some(ref raw) = status_arg {
            match raw.as_str() {
                "blocked" => {
                    if status == TaskStatus::Todo {
                        status = TaskStatus::Doing;
                    }
                }
                "done" | "complete" | "completed" => status = TaskStatus::Review,
                "review" => status = TaskStatus::Review,
                "doing" | "in_progress" | "working" | "active" => status = TaskStatus::Doing,
                "todo" => status = TaskStatus::Todo,
                other => {
                    if let Some(parsed) = TaskStatus::parse(other) {
                        status = parsed;
                    }
                }
            }
        }

        let progress_arg = args
            .get("progress")
            .and_then(Value::as_u64)
            .map(|n| n.min(100) as u8);
        let mut progress = progress_arg.unwrap_or(current.progress);
        if status_arg.is_none() {
            if progress >= 100 && status != TaskStatus::Review {
                status = TaskStatus::Review;
            } else if progress > 0 && status == TaskStatus::Todo {
                status = TaskStatus::Doing;
            }
        }
        match status {
            TaskStatus::Todo => {
                if progress_arg.is_none() {
                    progress = 0;
                }
            }
            TaskStatus::Doing => {
                if progress == 0 {
                    progress = 10;
                }
            }
            TaskStatus::Review => {
                if progress < 85 {
                    progress = if progress_arg.is_none() { 90 } else { 85 };
                }
            }
            TaskStatus::Done => progress = 100,
        }
        if status != TaskStatus::Todo && progress < current.progress {
            progress = current.progress;
        }
        // "done" always lands in review and needs a human confirmation.
        if status == TaskStatus::Done {
            status = TaskStatus::Review;
        }

        let blocked = if status == TaskStatus::Review || status == TaskStatus::Done {
            false
        } else if requested_block {
            true
        } else if status_arg.is_some() {
            false
        } else if let Some(value) = blocked_arg {
            value
        } else {
            current.blocked
        };

        let next_action = match opt_str_field(args, "next_action") {
            Some(value) => value,
            None => current.next_action.clone(),
        };
        let waiting_on = match opt_str_field(args, "waiting_on") {
            Some(value) => value,
            None if blocked => current.waiting_on.clone(),
            None if status_arg.is_some() || blocked_arg.is_some() => None,
            None => current.waiting_on.clone(),
        };
        let blocked_reason = if blocked {
            arg_str(args, "blocked_reason")
                .or_else(|| current.blocked_reason.clone())
                .or_else(|| Some("等待外部条件".to_string()))
        } else {
            None
        };
        let summary = arg_str(args, "summary")
            .or_else(|| arg_str(args, "message"))
            .or_else(|| arg_str(args, "evidence"));
        let evidence = collect_strings(args.get("evidence"));

        let lane_order = if status != current.status {
            Self::next_lane_order(&conn, &current.project_id, status)?
        } else {
            current.lane_order
        };
        let session = arg_str(args, "session_ref").or(current.session_ref.clone());
        let now = now_iso();
        conn.execute(
            "UPDATE tasks
             SET status = ?1, progress = ?2, next_action = ?3, blocked = ?4, blocked_reason = ?5,
                 waiting_on = ?6, session_ref = ?7, driver_agent = COALESCE(driver_agent, ?8),
                 updated_at = ?9, lane_order = ?10
             WHERE id = ?11",
            params![
                status.as_str(),
                progress as i64,
                next_action,
                if blocked { 1 } else { 0 },
                blocked_reason,
                waiting_on,
                session,
                agent.id,
                now,
                lane_order,
                task_id
            ],
        )?;
        let detail = serde_json::json!({
            "agent": agent.name,
            "status": status.as_str(),
            "progress": progress,
            "summary": summary,
            "next_action": next_action,
            "blocked": blocked,
            "evidence": evidence,
        });
        append_event(
            &conn,
            &agent.id,
            "mcp.report_progress",
            &task_id,
            Some(&detail.to_string()),
        )?;
        load_task_conn(&conn, &task_id)
    }

    pub fn submit_memory(&self, agent: &Agent, args: &Value) -> Result<InboxItem> {
        let summary = arg_str(args, "summary")
            .or_else(|| arg_str(args, "content"))
            .ok_or_else(|| anyhow!("summary 是必填项"))?;
        let title = arg_str(args, "title").unwrap_or_else(|| {
            let mut t: String = summary.chars().take(28).collect();
            if summary.chars().count() > 28 {
                t.push('…');
            }
            t
        });
        let kind = InboxKind::parse(&arg_str(args, "kind").unwrap_or_else(|| "memory".into()))
            .unwrap_or(InboxKind::Memory);
        let evidence = if args.get("evidence").is_some() {
            collect_strings(args.get("evidence"))
        } else {
            collect_strings(args.get("source_refs"))
        };
        let mut related = task_links(args);
        let primary = if related.is_empty() {
            arg_str(args, "task_id")
        } else {
            Some(related.remove(0))
        };
        let detail = serde_json::json!({
            "agent": agent.name,
            "additional_task_ids": related,
            "session_ref": arg_str(args, "session_ref"),
            "decisions": args.get("decisions").cloned().unwrap_or(Value::Null),
            "open_questions": args.get("open_questions").cloned().unwrap_or(Value::Null),
            "suggested_tasks": args.get("suggested_tasks").cloned().unwrap_or(Value::Null),
        });
        let id = format!("in-{}", short_id());
        let now = now_iso();
        let confidence = args
            .get("confidence")
            .and_then(Value::as_f64)
            .map(|v| v.clamp(0.0, 1.0) as f32);
        conn_insert_inbox(
            &self.lock(),
            &InboxItem {
                id: id.clone(),
                agent_id: agent.id.clone(),
                kind,
                title,
                summary,
                detail: Some(detail.to_string()),
                evidence,
                task_id: primary,
                status: InboxStatus::Pending,
                created_at: now,
                confidence,
            },
        )?;
        let conn = self.lock();
        append_event(
            &conn,
            &agent.id,
            "mcp.submit_memory",
            &id,
            Some("记忆已进入收件箱"),
        )?;
        load_inbox_conn(&conn, &id)
    }

    pub fn propose_task(&self, agent: &Agent, args: &Value) -> Result<InboxItem> {
        let title = arg_str(args, "title").ok_or_else(|| anyhow!("title 是必填项"))?;
        let summary = arg_str(args, "objective")
            .or_else(|| arg_str(args, "reason"))
            .or_else(|| arg_str(args, "summary"))
            .unwrap_or_else(|| "来自 Agent 的新任务建议".into());
        let detail = serde_json::json!({
            "agent": agent.name,
            "objective": arg_str(args, "objective"),
            "next_action": arg_str(args, "next_action"),
            "project_id": arg_str(args, "project_id"),
            "branch_id": arg_str(args, "branch_id"),
            "session_ref": arg_str(args, "session_ref"),
            "reason": arg_str(args, "reason"),
        });
        let id = format!("in-{}", short_id());
        let confidence = args
            .get("confidence")
            .and_then(Value::as_f64)
            .map(|v| v.clamp(0.0, 1.0) as f32);
        let item = InboxItem {
            id: id.clone(),
            agent_id: agent.id.clone(),
            kind: InboxKind::Proposal,
            title,
            summary,
            detail: Some(detail.to_string()),
            evidence: collect_strings(args.get("evidence")),
            task_id: None,
            status: InboxStatus::Pending,
            created_at: now_iso(),
            confidence,
        };
        {
            let conn = self.lock();
            conn_insert_inbox(&conn, &item)?;
            append_event(
                &conn,
                &agent.id,
                "mcp.propose_task",
                &id,
                Some("任务建议已进入收件箱"),
            )?;
        }
        Ok(item)
    }
}

// -------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------

fn ensure_live_workspace(conn: &Connection) -> Result<()> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))?;
    if count == 0 {
        conn.execute(
            "INSERT INTO projects (id, name, description, accent) VALUES (?1, ?2, ?3, ?4)",
            params![
                "p-local",
                "我的工作区",
                "本地任务与记忆在这里汇合",
                "#6F4E37"
            ],
        )?;
        conn.execute(
            "INSERT INTO branches (id, project_id, name, description, color, ord)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)",
            params!["b-main", "p-local", "主线", "持续推进的主工作线", "#D86A46"],
        )?;
    }
    Ok(())
}

fn get_setting(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .optional()
}

fn append_event(
    conn: &Connection,
    actor: &str,
    kind: &str,
    subject: &str,
    detail: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO events (at, actor, kind, subject, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now_iso(), actor, kind, subject, detail],
    )?;
    Ok(())
}

fn task_links(args: &Value) -> Vec<String> {
    let mut links = Vec::new();
    if let Some(ids) = args["related_task_ids"].as_array() {
        for id in ids.iter().filter_map(Value::as_str).map(str::trim) {
            if !id.is_empty() && id.len() <= 256 && !links.iter().any(|v| v == id) {
                links.push(id.to_owned());
                if links.len() == 32 {
                    break;
                }
            }
        }
    }
    links
}

pub(crate) fn memory_tasks(primary: Option<String>, detail: Option<&str>) -> Vec<String> {
    let mut ids: Vec<_> = primary.into_iter().collect();
    if let Some(value) = detail.and_then(|s| serde_json::from_str::<Value>(s).ok()) {
        if let Some(extra) = value["additional_task_ids"].as_array() {
            ids.extend(
                extra
                    .iter()
                    .take(31)
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
    }
    ids
}

fn conn_insert_inbox(conn: &Connection, item: &InboxItem) -> Result<()> {
    conn.execute(
        "INSERT INTO inbox (id, agent_id, kind, title, summary, detail, evidence_json, task_id,
            status, created_at, confidence)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            item.id,
            item.agent_id,
            item.kind.as_str(),
            item.title,
            item.summary,
            item.detail,
            serde_json::to_string(&item.evidence)?,
            item.task_id,
            item.status.as_str(),
            item.created_at,
            item.confidence
        ],
    )?;
    Ok(())
}

fn project_exists(conn: &Connection, project_id: &str) -> Result<bool> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM projects WHERE id = ?1",
            params![project_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

pub(crate) fn load_task_conn(conn: &Connection, id: &str) -> Result<Task> {
    conn.query_row(
        "SELECT id, project_id, branch_id, title, summary, status, progress, priority,
                next_action, blocked, blocked_reason, waiting_on, driver_agent, session_ref,
                labels_json, due, created_at, updated_at, lane_order, provenance
         FROM tasks WHERE id = ?1",
        params![id],
        map_task,
    )
    .optional()?
    .ok_or_else(|| anyhow!("找不到任务：{id}"))
}

fn load_inbox_conn(conn: &Connection, id: &str) -> Result<InboxItem> {
    conn.query_row(
        "SELECT id, agent_id, kind, title, summary, detail, evidence_json, task_id, status,
                created_at, confidence
         FROM inbox WHERE id = ?1",
        params![id],
        map_inbox,
    )
    .optional()?
    .ok_or_else(|| anyhow!("找不到收件箱条目：{id}"))
}

fn query_agents(conn: &Connection) -> Result<Vec<Agent>> {
    let agents = conn
        .prepare(
            "SELECT id, name, kind, tagline, description, accent, status, last_seen,
                    capabilities_json, model_hint, transport
             FROM agents ORDER BY ord, rowid",
        )?
        .query_map([], map_agent)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(agents)
}

fn map_project(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        accent: row.get(3)?,
    })
}

fn map_branch(row: &Row<'_>) -> rusqlite::Result<Branch> {
    Ok(Branch {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        description: row.get(3)?,
        color: row.get(4)?,
        ord: row.get(5)?,
    })
}

fn sync_task_dependencies(conn: &Connection, task_id: &str, target_ids: &[String]) -> Result<()> {
    let mut target = Vec::new();
    for id in target_ids {
        let id = id.trim();
        if !id.is_empty() && !target.iter().any(|existing| existing == id) {
            target.push(id.to_string());
        }
    }
    if target.iter().any(|id| id == task_id) {
        bail!("任务不能依赖自己");
    }
    let task = load_task_conn(conn, task_id)?;
    for id in &target {
        let dependency =
            load_task_conn(conn, id).with_context(|| format!("前置任务不存在：{id}"))?;
        if dependency.project_id != task.project_id {
            bail!(
                "不能跨工作区添加任务依赖：任务「{}」和前置任务「{}」属于不同的工作区",
                task.title,
                dependency.title
            );
        }
    }
    let current: Vec<String> = conn
        .prepare("SELECT depends_on_task_id FROM task_dependencies WHERE task_id = ?1")?
        .query_map(params![task_id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let target_set: HashSet<String> = target.iter().cloned().collect();
    let current_set: HashSet<String> = current.iter().cloned().collect();
    let added: Vec<String> = target
        .iter()
        .filter(|id| !current_set.contains(*id))
        .cloned()
        .collect();
    let removed: Vec<String> = current
        .iter()
        .filter(|id| !target_set.contains(*id))
        .cloned()
        .collect();
    if added.is_empty() && removed.is_empty() {
        return Ok(());
    }
    let mut edges: Vec<(String, String)> = conn
        .prepare("SELECT task_id, depends_on_task_id FROM task_dependencies")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    edges.retain(|(from, _)| from != task_id);
    for dependency in &target {
        edges.push((task_id.to_string(), dependency.clone()));
    }
    for dependency in &added {
        let mut stack = vec![dependency.clone()];
        let mut seen = HashSet::new();
        while let Some(current) = stack.pop() {
            if current == task_id {
                bail!("添加这条依赖会形成循环：任务不能直接或间接等待自己");
            }
            if !seen.insert(current.clone()) {
                continue;
            }
            for (from, to) in &edges {
                if from == &current {
                    stack.push(to.clone());
                }
            }
        }
    }
    for dependency in &removed {
        conn.execute(
            "DELETE FROM task_dependencies WHERE task_id = ?1 AND depends_on_task_id = ?2",
            params![task_id, dependency],
        )?;
    }
    for dependency in &target {
        conn.execute(
            "INSERT OR IGNORE INTO task_dependencies (task_id, depends_on_task_id) VALUES (?1, ?2)",
            params![task_id, dependency],
        )?;
    }
    append_event(
        conn,
        "user",
        "task.dependency.update",
        task_id,
        Some("更新了任务依赖"),
    )?;
    Ok(())
}

fn map_task(row: &Row<'_>) -> rusqlite::Result<Task> {
    let status: String = row.get(5)?;
    let priority: String = row.get(7)?;
    let labels_json: String = row.get(14)?;
    Ok(Task {
        id: row.get(0)?,
        project_id: row.get(1)?,
        branch_id: row.get(2)?,
        title: row.get(3)?,
        summary: row.get(4)?,
        status: TaskStatus::parse(&status).unwrap_or(TaskStatus::Todo),
        progress: row.get::<_, i64>(6)?.clamp(0, 100) as u8,
        priority: Priority::parse(&priority).unwrap_or(Priority::Medium),
        next_action: row.get(8)?,
        blocked: row.get::<_, i64>(9)? != 0,
        blocked_reason: row.get(10)?,
        waiting_on: row.get(11)?,
        driver_agent: row.get(12)?,
        session_ref: row.get(13)?,
        labels: serde_json::from_str(&labels_json).unwrap_or_default(),
        due: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
        lane_order: row.get(18)?,
        provenance: row.get(19)?,
    })
}

fn map_agent(row: &Row<'_>) -> rusqlite::Result<Agent> {
    let status: String = row.get(6)?;
    let caps_json: String = row.get(8)?;
    Ok(Agent {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        tagline: row.get(3)?,
        description: row.get(4)?,
        accent: row.get(5)?,
        status: AgentStatus::parse(&status).unwrap_or(AgentStatus::Offline),
        last_seen: row.get(7)?,
        capabilities: serde_json::from_str(&caps_json).unwrap_or_default(),
        model_hint: row.get(9)?,
        transport: row.get(10)?,
    })
}

fn map_inbox(row: &Row<'_>) -> rusqlite::Result<InboxItem> {
    let kind: String = row.get(2)?;
    let evidence_json: String = row.get(6)?;
    let status: String = row.get(8)?;
    Ok(InboxItem {
        id: row.get(0)?,
        agent_id: row.get(1)?,
        kind: InboxKind::parse(&kind).unwrap_or(InboxKind::Memory),
        title: row.get(3)?,
        summary: row.get(4)?,
        detail: row.get(5)?,
        evidence: serde_json::from_str(&evidence_json).unwrap_or_default(),
        task_id: row.get(7)?,
        status: InboxStatus::parse(&status).unwrap_or(InboxStatus::Pending),
        created_at: row.get(9)?,
        confidence: row.get(10)?,
    })
}

fn map_memory_source(row: &Row<'_>) -> rusqlite::Result<MemorySource> {
    Ok(MemorySource {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        workspace: row.get(3)?,
        accent: row.get(4)?,
        snapshot_count: row.get::<_, i64>(5)?.max(0) as u32,
        note: row.get(6)?,
        ord: row.get(7)?,
    })
}

fn map_memory_doc(row: &Row<'_>) -> rusqlite::Result<MemoryDoc> {
    let tags_json: String = row.get(15)?;
    Ok(MemoryDoc {
        id: row.get(0)?,
        task_ids: vec![],
        source_id: row.get(1)?,
        workspace: row.get(2)?,
        rel_path: row.get(3)?,
        title: row.get(4)?,
        layer: row.get(5)?,
        topic: row.get(6)?,
        excerpt: row.get(7)?,
        content: row.get(8)?,
        sha256: row.get(9)?,
        size_bytes: row.get::<_, i64>(10)?.max(0) as u64,
        snapshot_id: row.get(11)?,
        snapshot_label: row.get(12)?,
        captured_at: row.get(13)?,
        immutable: row.get::<_, i64>(14)? != 0,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
    })
}

fn map_profile(row: &Row<'_>) -> rusqlite::Result<Profile> {
    let sections_json: String = row.get(3)?;
    let tags_json: String = row.get(7)?;
    Ok(Profile {
        id: row.get(0)?,
        version: row.get(1)?,
        summary: row.get(2)?,
        sections: serde_json::from_str(&sections_json).unwrap_or_default(),
        generated_at: row.get(4)?,
        model: row.get(5)?,
        source_count: row.get::<_, i64>(6)?.max(0) as u32,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
    })
}

fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn opt_str_field(args: &Value, key: &str) -> Option<Option<String>> {
    match args.get(key) {
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            Some(if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            })
        }
        _ => None,
    }
}

fn collect_strings(value: Option<&Value>) -> Vec<String> {
    fn walk(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(s) => {
                if !s.trim().is_empty() {
                    out.push(s.trim().to_string());
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, out);
                }
            }
            Value::Object(map) => {
                for key in ["title", "text", "summary", "ref", "path", "id", "url"] {
                    if let Some(Value::String(s)) = map.get(key) {
                        if !s.trim().is_empty() && !out.contains(s) {
                            out.push(s.trim().to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(value) = value {
        walk(value, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snapshot(t: &Task) -> TaskSnapshot {
        TaskSnapshot {
            id: t.id.clone(),
            updated_at: t.updated_at.clone(),
            title: t.title.clone(),
            status: t.status.as_str().into(),
            priority: t.priority.as_str().into(),
            labels: t.labels.clone(),
        }
    }

    #[test]
    fn accepted_memory_follows_the_original_task_even_for_legacy_details() {
        let db = Store::open(Path::new(":memory:"), true).unwrap();
        let mut agent = test_agent();
        agent.id = "codex".into();
        let new_task = || {
            db.create_task(&CreateTaskRequest {
                title: "同名的两份草稿".into(),
                ..Default::default()
            })
            .unwrap()
        };
        let task = new_task();
        let other = new_task();
        let memory = db
            .submit_memory(
                &agent,
                &json!({
                    "summary":"按自然月归档",
                    "related_task_ids":[task.id]
                }),
            )
            .unwrap();
        db.lock()
            .execute(
                "UPDATE inbox SET detail='旧版记录' WHERE id=?1",
                [&memory.id],
            )
            .unwrap();
        let find = || {
            db.get_state(&test_server())
                .unwrap()
                .memory_docs
                .into_iter()
                .find(|m| m.rel_path == format!("hub-inbox/{}.md", memory.id))
        };
        assert!(find().is_none());
        db.resolve_inbox(&memory.id, true, None).unwrap();
        let doc = find().unwrap();
        assert_eq!(doc.task_ids, vec![task.id.clone()]);
        assert!(!doc.task_ids.contains(&other.id));
        db.delete_task(&task.id).unwrap();
        let unlinked = find().unwrap();
        assert!(unlinked.task_ids.is_empty());
        assert_eq!(doc.content, unlinked.content);
        assert_eq!(doc.sha256, unlinked.sha256);
    }

    #[test]
    fn manager_change_preserves_claim_block_and_dependencies() {
        let db = Store::open(Path::new(":memory:"), true).unwrap();
        let new_task = |title: &str| {
            db.create_task(&CreateTaskRequest {
                title: title.into(),
                ..Default::default()
            })
            .unwrap()
        };
        let first = new_task("依赖");
        let task = new_task("验收");
        db.add_task_dependency(&task.id, &first.id).unwrap();
        let status =
            |t: &Task, next| db.apply_confirmed_edit(snapshot(t), ConfirmedEdit::Status(next));
        assert!(status(&task, TaskStatus::Done).is_err());
        db.move_task(&first.id, TaskStatus::Done).unwrap();
        let claimed = db
            .claim_task(&test_agent(), &task.id, Some("s".into()))
            .unwrap();
        assert!(status(&claimed, TaskStatus::Todo).is_err());
        let review = status(&claimed, TaskStatus::Review).unwrap();
        assert_eq!(review.driver_agent, claimed.driver_agent);
        assert_eq!(review.session_ref, claimed.session_ref);
        // A block set after the preview must be honored even if the original
        // update timestamp has only second precision and did not change.
        db.lock().execute(
            "UPDATE tasks SET blocked=1, blocked_reason='确认范围', waiting_on='user' WHERE id=?1",
            params![task.id],
        ).unwrap();
        assert!(status(&review, TaskStatus::Done).is_err());
        let before = load_task_conn(&db.lock(), &task.id).unwrap();
        let mut after = db
            .apply_confirmed_edit(snapshot(&before), ConfirmedEdit::Priority(Priority::High))
            .unwrap();
        assert_eq!(after.priority, Priority::High);
        after.priority = before.priority;
        after.updated_at = before.updated_at.clone();
        assert_eq!(json!(after), json!(before));
    }

    #[test]
    fn manager_change_requires_a_committed_user_event() {
        let db = Store::open(Path::new(":memory:"), true).unwrap();
        let task = db
            .create_task(&CreateTaskRequest {
                title: "原子修改".into(),
                ..Default::default()
            })
            .unwrap();
        let edit =
            || db.apply_confirmed_edit(snapshot(&task), ConfirmedEdit::Labels(vec!["重点".into()]));
        db.lock()
            .execute_batch(
                "CREATE TEMP TRIGGER fail_event BEFORE INSERT ON events
             BEGIN SELECT RAISE(ABORT, 'cannot append event'); END;",
            )
            .unwrap();
        assert!(edit().is_err());
        assert_eq!(
            json!(load_task_conn(&db.lock(), &task.id).unwrap()),
            json!(task)
        );
        db.lock().execute_batch("DROP TRIGGER fail_event").unwrap();
        edit().unwrap();
        assert!(edit().is_err());
        let count: i64 = db.lock().query_row(
            "SELECT count(*) FROM events WHERE actor='user' AND kind='task.update' AND subject=?1",
            params![task.id], |row| row.get(0),
        ).unwrap();
        assert_eq!(count, 1);
    }

    fn test_store() -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "trellis-hubd-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("hub.db"), false).unwrap();
        (store, dir)
    }

    #[test]
    fn cli_setup_and_inbox_are_isolated_on_upgrade() {
        let (db, dir) = test_store();
        let endpoint = "http://127.0.0.1:9412/mcp";
        let existing = db.agent_setup("codex", endpoint).unwrap().snippet;
        // Simulate a Hub last opened before the three CLI readers shipped.
        db.lock()
            .execute_batch(
                "DELETE FROM agents WHERE ord >= 3; DELETE FROM memory_sources WHERE ord >= 4;",
            )
            .unwrap();
        drop(db);
        let db = Store::open(&dir.join("hub.db"), false).unwrap();
        assert!(db.agent_setup("codex", endpoint).unwrap().snippet == existing);
        assert!(db.agent_setup("doubao", endpoint).is_err());
        let local: String = db
            .lock()
            .query_row("SELECT token FROM agents WHERE id='doubao'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(db.authenticate(&local).is_err());
        for id in ["claude-code", "gemini-cli", "opencode", "workbuddy"] {
            let setup = db.agent_setup(id, endpoint).unwrap();
            let cfg: Value = serde_json::from_str(&setup.snippet).unwrap();
            let key = if id == "opencode" {
                "mcp"
            } else {
                "mcpServers"
            };
            let item = &cfg[key]["trellis"];
            if id == "workbuddy" {
                assert_eq!(item["type"], "streamableHttp");
            }
            let url = if id == "gemini-cli" { "httpUrl" } else { "url" };
            assert_eq!(item[url], endpoint);
            let token = item["headers"]["Authorization"]
                .as_str()
                .unwrap()
                .strip_prefix("Bearer ")
                .unwrap();
            let agent = db.authenticate(token).unwrap();
            assert_eq!(agent.id, id);
            let memory = db
                .submit_memory(&agent, &json!({"summary": "每周复核进度"}))
                .unwrap();
            db.resolve_inbox(&memory.id, true, None).unwrap();
            let count: i64 = db
                .lock()
                .query_row(
                    "SELECT snapshot_count FROM memory_sources WHERE id=?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1);
        }
        cleanup(db, dir);
    }

    fn cleanup(store: Store, dir: std::path::PathBuf) {
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn test_agent() -> Agent {
        Agent {
            id: "agent-test".into(),
            name: "测试 Agent".into(),
            kind: "dsh".into(),
            tagline: String::new(),
            description: String::new(),
            accent: "#000000".into(),
            status: AgentStatus::Idle,
            last_seen: None,
            capabilities: vec![],
            model_hint: None,
            transport: "test".into(),
        }
    }

    fn test_server() -> ServerInfo {
        ServerInfo {
            name: "trellis-test".into(),
            version: "0.1.0".into(),
            port: 0,
            endpoint: "http://127.0.0.1:0".into(),
            demo: false,
        }
    }

    #[test]
    fn proposal_acceptance_honors_project_and_branch_hints() {
        let (store, dir) = test_store();
        let project_a = store.create_project("工作区 A", "测试 A").unwrap();
        let project_b = store.create_project("工作区 B", "测试 B").unwrap();
        let extra_branch = store
            .create_branch(Some(&project_b.id), "B 的额外工作线", "")
            .unwrap();
        let agent = test_agent();
        let proposal = store
            .propose_task(
                &agent,
                &json!({
                    "title": "只属于 B 的任务",
                    "objective": "验证工作区提示",
                    "next_action": "检查任务归属",
                    "project_id": project_b.id,
                    "branch_id": extra_branch.id
                }),
            )
            .unwrap();
        let resolved = store
            .resolve_inbox(&proposal.id, true, Some(&project_a.id))
            .unwrap();
        assert_eq!(resolved.status, InboxStatus::Accepted);
        let task_id = resolved
            .task_id
            .expect("accepted proposal should be linked to a task");
        let state = store.get_state(&test_server()).unwrap();
        let task = state
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .expect("proposal task should exist");
        assert_eq!(task.project_id, project_b.id);
        assert_eq!(task.branch_id, extra_branch.id);
        assert_eq!(task.next_action.as_deref(), Some("检查任务归属"));
        assert!(!state
            .tasks
            .iter()
            .any(|task| task.project_id == project_a.id && task.title == "只属于 B 的任务"));
        cleanup(store, dir);
    }

    #[test]
    fn proposal_without_or_invalid_hint_uses_fallback_project() {
        let (store, dir) = test_store();
        let first_project_id = store
            .get_state(&test_server())
            .unwrap()
            .projects
            .first()
            .unwrap()
            .id
            .clone();
        let _project_a = store.create_project("工作区 A", "").unwrap();
        let project_b = store.create_project("工作区 B", "").unwrap();
        let agent = test_agent();
        let cases = [
            json!({ "title": "无提示任务" }),
            json!({
                "title": "失效提示任务",
                "project_id": "p-missing",
                "branch_id": "b-missing"
            }),
        ];
        for args in cases {
            let title = args["title"].as_str().unwrap().to_string();
            let proposal = store.propose_task(&agent, &args).unwrap();
            let resolved = store
                .resolve_inbox(&proposal.id, true, Some(&project_b.id))
                .unwrap();
            let task_id = resolved
                .task_id
                .expect("fallback proposal should create a task");
            let conn = store.lock();
            let task = load_task_conn(&conn, &task_id).unwrap();
            assert_eq!(task.title, title);
            assert_eq!(task.project_id, project_b.id);
            let branch_project: String = conn
                .query_row(
                    "SELECT project_id FROM branches WHERE id = ?1",
                    params![task.branch_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(branch_project, project_b.id);
            drop(conn);
        }
        let fallback_proposal = store
            .propose_task(&agent, &json!({ "title": "无回退时进入第一个工作区" }))
            .unwrap();
        let resolved = store
            .resolve_inbox(&fallback_proposal.id, true, None)
            .unwrap();
        let task_id = resolved.task_id.unwrap();
        let conn = store.lock();
        let task = load_task_conn(&conn, &task_id).unwrap();
        assert_eq!(task.project_id, first_project_id);
        drop(conn);
        cleanup(store, dir);
    }

    #[test]
    fn cross_project_dependencies_are_rejected() {
        let (store, dir) = test_store();
        let project_a = store.create_project("工作区 A", "").unwrap();
        let project_b = store.create_project("工作区 B", "").unwrap();
        let task_a = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_a.id.clone()),
                title: "A 任务".into(),
                ..Default::default()
            })
            .unwrap();
        let task_a2 = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_a.id.clone()),
                title: "A 任务 2".into(),
                ..Default::default()
            })
            .unwrap();
        let task_b = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_b.id.clone()),
                title: "B 任务".into(),
                ..Default::default()
            })
            .unwrap();

        let error = store
            .add_task_dependency(&task_a.id, &task_b.id)
            .unwrap_err()
            .to_string();
        assert!(error.contains("跨工作区"), "unexpected error: {error}");

        let error = store
            .update_task(
                &task_a.id,
                &UpdateTaskRequest {
                    depends_on: Some(vec![task_b.id.clone()]),
                    ..Default::default()
                },
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("跨工作区"), "unexpected error: {error}");

        let state = store.get_state(&test_server()).unwrap();
        assert!(!state.task_dependencies.iter().any(|dependency| {
            (dependency.task_id == task_a.id && dependency.depends_on_task_id == task_b.id)
                || (dependency.task_id == task_b.id && dependency.depends_on_task_id == task_a.id)
        }));

        let dependency = store.add_task_dependency(&task_a2.id, &task_a.id).unwrap();
        assert_eq!(dependency.task_id, task_a2.id);
        assert_eq!(dependency.depends_on_task_id, task_a.id);
        cleanup(store, dir);
    }

    #[test]
    fn task_events_are_capped_per_project() {
        let (store, dir) = test_store();
        let project_a = store.create_project("工作区 A", "").unwrap();
        let project_b = store.create_project("工作区 B", "").unwrap();
        let task_a = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_a.id.clone()),
                title: "A 任务".into(),
                ..Default::default()
            })
            .unwrap();
        let task_b = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_b.id.clone()),
                title: "B 任务".into(),
                ..Default::default()
            })
            .unwrap();
        {
            let conn = store.lock();
            append_event(
                &conn,
                "user",
                "task.update",
                &task_a.id,
                Some("A 的关键事件"),
            )
            .unwrap();
            for index in 0..305 {
                append_event(
                    &conn,
                    "user",
                    "task.update",
                    &task_b.id,
                    Some(&format!("B 事件 {index}")),
                )
                .unwrap();
            }
            append_event(
                &conn,
                "user",
                "task.update",
                "t-missing",
                Some("已删除任务的事件"),
            )
            .unwrap();
        }
        let state = store.get_state(&test_server()).unwrap();
        let a_events: Vec<_> = state
            .task_events
            .iter()
            .filter(|event| event.subject == task_a.id)
            .collect();
        let b_events: Vec<_> = state
            .task_events
            .iter()
            .filter(|event| event.subject == task_b.id)
            .collect();
        assert!(a_events
            .iter()
            .any(|event| event.detail.as_deref() == Some("A 的关键事件")));
        assert!(a_events.len() <= 300);
        assert_eq!(b_events.len(), 300);
        assert!(b_events
            .iter()
            .any(|event| event.detail.as_deref() == Some("B 事件 304")));
        assert!(!b_events
            .iter()
            .any(|event| event.detail.as_deref() == Some("B 事件 0")));
        assert!(!state
            .task_events
            .iter()
            .any(|event| event.subject == "t-missing"));
        assert_eq!(state.task_events.len(), a_events.len() + b_events.len());
        cleanup(store, dir);
    }

    #[test]
    fn lane_order_is_scoped_to_project() {
        let (store, dir) = test_store();
        let project_a = store.create_project("工作区 A", "").unwrap();
        let project_b = store.create_project("工作区 B", "").unwrap();
        let task_a1 = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_a.id.clone()),
                title: "A1".into(),
                ..Default::default()
            })
            .unwrap();
        let task_a2 = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_a.id.clone()),
                title: "A2".into(),
                ..Default::default()
            })
            .unwrap();
        let task_b1 = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_b.id.clone()),
                title: "B1".into(),
                ..Default::default()
            })
            .unwrap();
        let task_b2 = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_b.id.clone()),
                title: "B2".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(task_a1.lane_order, 0);
        assert_eq!(task_a2.lane_order, 1);
        assert_eq!(task_b1.lane_order, 0);
        assert_eq!(task_b2.lane_order, 1);
        let moved_b2 = store.move_task(&task_b2.id, TaskStatus::Doing).unwrap();
        assert_eq!(moved_b2.lane_order, 0);
        let task_a3 = store
            .create_task(&CreateTaskRequest {
                project_id: Some(project_a.id.clone()),
                title: "A3".into(),
                status: Some(TaskStatus::Doing),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(task_a3.lane_order, 0);
        cleanup(store, dir);
    }
}
