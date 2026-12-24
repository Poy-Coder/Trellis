use anyhow::{anyhow, bail, Context, Result};
use chrono::{Duration, SecondsFormat, Utc};
use hub_core::*;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use trellis_local::clients::{Client, BUILTINS};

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
CREATE TABLE IF NOT EXISTS myagents_workspaces (
    root_digest TEXT PRIMARY KEY,
    label TEXT UNIQUE NOT NULL
);
CREATE VIEW IF NOT EXISTS memory_versions AS SELECT rowid AS rid,id,source_id,captured_at,
    ROW_NUMBER() OVER (
        PARTITION BY source_id,workspace,rel_path ORDER BY captured_at DESC,rowid DESC
    ) AS n FROM memory_docs;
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

#[path = "access.rs"]
mod access;
#[path = "activity.rs"]
mod activity;
#[path = "discovery.rs"]
mod discovery;
#[path = "experience.rs"]
mod experience;
#[path = "memory_policy.rs"]
mod memory_policy;
#[path = "memory_pool.rs"]
mod memory_pool;
#[path = "profiles.rs"]
mod profiles;
#[path = "work_methods.rs"]
mod work_methods;
use crate::memory::map_memory_doc;
use access::Need;
use trellis_local::storage;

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

fn insert_agent_if_missing(conn: &Connection, seed: &Client, ord: i64) -> Result<()> {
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
            seed.id,
            seed.tagline,
            seed.description,
            seed.accent,
            serde_json::to_string(&seed.capabilities)?,
            seed.model_hint,
            if seed.mcp { "HTTP MCP" } else { "本机只读" },
            access::disabled(),
            ord
        ],
    )?;
    Ok(())
}

fn ensure_agents(conn: &Connection) -> Result<()> {
    for (ord, client) in BUILTINS.iter().enumerate() {
        insert_agent_if_missing(conn, client, ord as i64)?;
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path, demo: bool) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating data directory {}", parent.display()))?;
            }
        }
        let mut conn = Connection::open(path)
            .with_context(|| format!("opening hub database {}", path.display()))?;
        let steps: &[storage::Migration] = &[
            access::migrate,
            profiles::init,
            crate::memory::migrate,
            memory_pool::migrate,
            capability_orders::upgrade,
            access::task_states,
        ];
        storage::compatible(&conn, steps)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.execute_batch(SCHEMA)?;
        capability_orders::init(&conn)?;
        storage::migrate(&conn, steps)?;
        access::init_briefs(&conn)?;
        capability_orders::maintain(&conn)?;
        ensure_agents(&conn)?;
        activity::init(&conn)?;
        discovery::init(&conn)?;
        experience::init(&conn)?;
        work_methods::protect_brief(&conn)?;
        work_methods::learning::init(&conn)?;
        profiles::project_model::init(&conn)?;
        crate::memory::ensure_sources(&conn)?;
        if !demo {
            ensure_live_workspace(&conn)?;
            memory_policy::finish_upgrade(&mut conn)?;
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

    #[cfg(test)]
    pub(crate) fn fixture_connection() -> Result<Connection> {
        Ok(Self::open(Path::new(":memory:"), false)?
            .conn
            .into_inner()
            .unwrap())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn import_memory_pack(&self, file: &str) -> Result<crate::memory::ImportSummary> {
        let pack = crate::memory::transfer::read_pack(self.data_dir(), file)?;
        crate::memory::import_pack(&mut self.lock(), &pack)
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
                "SELECT * FROM memory_values
                 WHERE source_id = ?1 AND workspace = ?2 AND rel_path = ?3
                 ORDER BY captured_at DESC,rid DESC",
            )?
            .query_map(params![source_id, workspace, rel_path], map_memory_doc)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(docs)
    }

    pub fn get_state(&self, server: &ServerInfo) -> Result<AppState> {
        self.scoped_state(server, None)
    }

    /// A desktop can reconcile a historical memory label with an already
    /// visible directory. Never enumerate old roots or add them to AppState.
    pub(crate) fn desk_project_roots(
        &self,
        desktop: crate::gateway::DesktopRequest,
        docs: &[MemoryDoc],
    ) -> Result<Vec<Value>> {
        let labels: std::collections::BTreeSet<_> = docs
            .iter()
            .filter(|doc| doc.source_id == "myagents")
            .map(|doc| doc.workspace.as_str())
            .collect();
        let conn = self.lock();
        if Utc::now().timestamp() > desktop.valid_until() {
            bail!("读取请求已过期，请刷新");
        }
        let mut query =
            conn.prepare("SELECT root_digest FROM myagents_workspaces WHERE label=?1")?;
        let mut roots = Vec::new();
        for label in labels {
            if !trellis_local::privacy::order_field(label, 512) {
                continue;
            }
            let digest = query
                .query_row([label], |row| row.get::<_, String>(0))
                .optional()?;
            if let Some(hash) = digest.filter(|s| trellis_local::is_sha256(s)) {
                roots.push(serde_json::json!({"label":label,"root_digest":hash}));
            }
        }
        Ok(roots)
    }

    pub fn agent_state(&self, server: &ServerInfo, agent: &Agent) -> Result<AppState> {
        self.scoped_state(server, Some(agent))
    }
    fn scoped_state(&self, server: &ServerInfo, viewer: Option<&Agent>) -> Result<AppState> {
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
        // Rank metadata first so only the current body of each visible file is decoded.
        let mut memory_docs = conn
            .prepare(
                "SELECT * FROM memory_values WHERE rid IN (
                SELECT rid FROM memory_versions WHERE n=1 AND (?1 IS NULL OR source_id=?1)
            ) ORDER BY captured_at DESC,rid DESC",
            )?
            .query_map([viewer.map(|a| a.id.as_str())], map_memory_doc)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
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

        let mut state = AppState {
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
        };
        if let Some(agent) = viewer {
            access::scope(&conn, agent, &mut state)?;
        }
        Ok(state)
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

    #[cfg(test)]
    pub fn authenticate(&self, token: &str) -> Result<Agent> {
        self.authenticate_with_stamp(token).map(|(agent, _)| agent)
    }

    pub(crate) fn authenticate_with_stamp(&self, token: &str) -> Result<(Agent, String)> {
        let stamp = access::digest(token);
        let conn = self.lock();
        let agent = conn
            .query_row(
                "SELECT id, name, kind, tagline, description, accent, status, last_seen,
                        capabilities_json, model_hint, transport
                 FROM agents WHERE token = ?1 AND kind=id",
                params![stamp],
                map_agent,
            )
            .optional()?
            .filter(|a| trellis_local::supports_mcp(&a.id))
            .ok_or_else(|| anyhow!("invalid agent token"))?;
        let seen = now_iso();
        conn.execute(
            "UPDATE agents SET status = 'online', last_seen = ?1 WHERE id = ?2",
            params![seen, agent.id],
        )?;
        let mut updated = agent;
        updated.status = AgentStatus::Online;
        updated.last_seen = Some(seen);
        Ok((updated, stamp))
    }

    pub fn register_agent(&self, name: &str) -> Result<Value> {
        anyhow::ensure!(!self.demo, "演示模式不注册客户端");
        let name = name.trim();
        anyhow::ensure!(
            (1..=48).contains(&name.chars().count())
                && !name.chars().any(|c| c.is_control()
                    || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
            "请输入 1 至 48 个字符的客户端名称"
        );
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let agents = query_agents(&tx)?;
        anyhow::ensure!(
            !agents
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case(name) || a.id.eq_ignore_ascii_case(name)),
            "客户端名称已存在，请选择已有客户端或更换名称"
        );
        let count = agents
            .iter()
            .filter(|a| trellis_local::custom_mcp(&a.id))
            .count();
        anyhow::ensure!(count < 64, "最多注册 64 个自定义客户端");
        let id = format!("mcp-{}", uuid::Uuid::new_v4().simple());
        insert_agent_if_missing(
            &tx,
            &Client {
                id: id.clone(),
                name: name.into(),
                tagline: "自定义 MCP 客户端".into(),
                description: "通过本机 MCP 上报会话并处理授权任务".into(),
                accent: "#398675".into(),
                capabilities: vec!["会话状态".into(), "授权任务".into()],
                model_hint: "自定义".into(),
                mcp: true,
            },
            100 + count as i64,
        )?;
        crate::memory::ensure_sources(&tx)?;
        tx.commit()?;
        Ok(serde_json::json!({"id":id,"name":name}))
    }

    pub fn issue_setup(
        &self,
        agent_id: &str,
        endpoint: &str,
        rotate: bool,
    ) -> Result<Option<AgentSetup>> {
        let mut guard = self.lock();
        let conn = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row: Option<(String, String, String)> = conn
            .query_row(
                "SELECT name, kind, token FROM agents WHERE id = ?1",
                params![agent_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let (name, kind, previous) = row.ok_or_else(|| anyhow!("未知客户端"))?;
        if agent_id != kind || !trellis_local::supports_mcp(agent_id) {
            bail!("此客户端只支持本机读取");
        }
        if !previous.starts_with("off:") && !rotate {
            return Ok(None);
        }
        let token = new_token();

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
            id if trellis_local::custom_mcp(id) => (
                "json",
                serde_json::to_string_pretty(&serde_json::json!({
                    "mcpServers":{"trellis":{"type":"http","url":endpoint,
                        "headers":{"Authorization":format!("Bearer {token}")}}}
                }))?,
                vec!["按客户端格式配置 Streamable HTTP 地址和 Authorization 请求头。请勿分享令牌。".into()],
            ),
            other => bail!("unsupported agent kind: {other}"),
        };
        anyhow::ensure!(conn.execute("UPDATE agents SET token=?1,status='pending',last_seen=NULL WHERE id=?2 AND token=?3",
            params![access::digest(&token),agent_id,previous])?==1,"接入已变更，请刷新");
        activity::clear(&conn, agent_id)?;
        conn.commit()?;
        Ok(Some(AgentSetup {
            agent_id: agent_id.to_string(),
            display_name: name,
            format: format.to_string(),
            snippet,
            instructions,
        }))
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
            TaskStatus::Shelved | TaskStatus::Abandoned => 0,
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
        load_branch_conn(&conn, branch_id)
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
        load_branch_conn(&conn, branch_id)
    }

    pub fn delete_branch(&self, branch_id: &str) -> Result<Branch> {
        let conn = self.lock();
        let branch = load_branch_conn(&conn, branch_id)?;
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
        let mut guard = self.lock();
        let conn = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let task = load_task_conn(&conn, task_id)?;
        if let Some(title) = add_dependency_conn(&conn, &task, depends_on_task_id)? {
            append_event(
                &conn,
                "user",
                "task.dependency.add",
                task_id,
                Some(&format!("添加前置任务：{title}")),
            )?;
        }
        conn.commit()?;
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
        let mut guard = self.lock();
        let conn = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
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
            sync_task_dependencies(&conn, &current, depends_on)?;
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
        let task = load_task_conn(&conn, task_id)?;
        conn.commit()?;
        Ok(task)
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
        load_branch_conn(&conn, &id)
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

    #[cfg(test)]
    pub fn move_task(&self, task_id: &str, status: TaskStatus) -> Result<Task> {
        self.move_checked(task_id, status, None)
    }

    pub fn move_checked(
        &self,
        task_id: &str,
        status: TaskStatus,
        expected: Option<TaskStatus>,
    ) -> Result<Task> {
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current = load_task_conn(&tx, task_id)?;
        anyhow::ensure!(
            expected.is_none_or(|v| v == current.status),
            "任务状态已改变，请刷新后核对"
        );
        if current.status == status {
            return Ok(current);
        }
        let detail = format!("手动移动：{} → {}", current.status.label(), status.label());
        let saved = self.move_task_conn(&tx, current, task_id, status, "user", &detail)?;
        tx.commit()?;
        Ok(saved)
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
            TaskStatus::Doing if current.status.is_stopped() && current.progress > 0 => {
                current.progress.min(99)
            }
            TaskStatus::Doing => current.progress.clamp(10, 99),
            TaskStatus::Review => current.progress.clamp(85, 100),
            TaskStatus::Done => 100,
            TaskStatus::Shelved | TaskStatus::Abandoned => current.progress,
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
        let lane_order = Self::next_lane_order(conn, &current.project_id, status)?;
        let now = now_iso();
        let (driver_agent, session_ref) = if status == TaskStatus::Todo {
            (None, None)
        } else {
            (current.driver_agent.clone(), current.session_ref.clone())
        };
        conn.execute(
            "UPDATE tasks
             SET status = ?1, progress = ?2, blocked = CASE WHEN ?8 THEN blocked ELSE 0 END,
                 blocked_reason = CASE WHEN ?8 THEN blocked_reason END,
                 waiting_on = CASE WHEN ?8 THEN waiting_on END, driver_agent = ?3, session_ref = ?4,
                 updated_at = ?5, lane_order = ?6
             WHERE id = ?7",
            params![
                status.as_str(),
                progress as i64,
                driver_agent,
                session_ref,
                now,
                lane_order,
                task_id,
                status.is_stopped()
            ],
        )?;
        append_event(conn, actor, "task.move", task_id, Some(detail))?;
        load_task_conn(conn, task_id)
    }

    pub fn resolve_inbox(
        &self,
        inbox_id: &str,
        accepted: bool,
        fallback_project_id: Option<&str>,
    ) -> Result<InboxItem> {
        let mut guard = self.lock();
        let conn = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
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
        let resolved = load_inbox_conn(&conn, inbox_id)?;
        conn.commit()?;
        Ok(resolved)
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
        let mut guard = self.lock();
        let conn = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        access::require(&conn, agent, task_id, Need::Claim)?;
        let current = load_task_conn(&conn, task_id)?;
        // Claim consumes the grant. Carry only its exact, approved brief
        // across that transition, in this same transaction.
        let approved = if current.driver_agent.is_none() {
            access::approved(&conn, task_id, &agent.id)?
        } else {
            None
        };
        if conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_dependencies edge
            JOIN tasks d ON d.id=edge.depends_on_task_id
            WHERE edge.task_id=?1 AND d.status!='done')",
            [task_id],
            |r| r.get::<_, bool>(0),
        )? {
            bail!("任务仍在等待前置任务完成，请稍后认领");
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
        let session = session_ref.or_else(|| {
            current
                .driver_agent
                .as_ref()
                .and(current.session_ref.clone())
        });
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
        if let Some((at, brief)) = approved {
            access::attach(&conn, task_id, &agent.id, &at, &brief)?;
        }
        append_event(
            &conn,
            &agent.id,
            "mcp.claim_task",
            task_id,
            Some(&format!("{} 认领任务", agent.name)),
        )?;
        let mut task = load_task_conn(&conn, task_id)?;
        activity::task_signal(&conn, &task)?;
        task.provenance = None;
        conn.commit()?;
        Ok(task)
    }

    pub fn release_task(&self, agent: &Agent, task_id: &str) -> Result<Task> {
        self.release_driver(task_id, Some(agent))
    }

    pub fn release_task_driver(&self, task_id: &str) -> Result<Task> {
        self.release_driver(task_id, None)
    }

    fn release_driver(&self, task_id: &str, agent: Option<&Agent>) -> Result<Task> {
        let mut guard = self.lock();
        let conn = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (actor, kind, detail) = if let Some(agent) = agent {
            access::require(&conn, agent, task_id, Need::Owner)?;
            (
                agent.id.as_str(),
                "mcp.release_task",
                format!("{} 释放任务", agent.name),
            )
        } else {
            let current = load_task_conn(&conn, task_id)?;
            if current.driver_agent.is_none() {
                return Ok(current);
            }
            ("user", "task.release", "用户释放了任务执行者".to_string())
        };
        conn.execute(
            "UPDATE tasks SET driver_agent = NULL, session_ref = NULL, updated_at = ?1 WHERE id = ?2",
            params![now_iso(), task_id],
        )?;
        append_event(&conn, actor, kind, task_id, Some(&detail))?;
        let mut task = load_task_conn(&conn, task_id)?;
        if agent.is_some() {
            task.provenance = None;
        }
        conn.commit()?;
        Ok(task)
    }

    pub fn report_progress(&self, agent: &Agent, args: &Value) -> Result<(Task, Option<Value>)> {
        let mut guard = self.lock();
        let mut conn = guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let task_id = arg_str(args, "task_id").ok_or_else(|| anyhow!("task_id 是必填项"))?;
        access::require(&conn, agent, &task_id, Need::Owner)?;
        let current = load_task_conn(&conn, &task_id)?;
        if !current.status.is_open() {
            bail!("任务已停止跟进，需由用户在工作台重新打开");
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
            TaskStatus::Shelved | TaskStatus::Abandoned => bail!("搁置和放弃任务需由用户决定"),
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

        if !self.demo && status == TaskStatus::Review && current.status != TaskStatus::Review {
            // One optional evidence check. A tool failure must not lose a delivery.
            let mut deferred = None;
            if let Ok(sp) = conn.savepoint() {
                if let Ok(out) = work_methods::learning::preflight::before_delivery(
                    &sp, &current, agent, &evidence, args,
                ) {
                    sp.commit()?;
                    deferred = out;
                }
            }
            if deferred.is_some() {
                conn.commit()?;
                return Ok((current, deferred));
            }
        }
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
                 waiting_on = ?6, session_ref = ?7, driver_agent = ?8,
                 updated_at = ?9, lane_order = ?10
             WHERE id = ?11 AND driver_agent=?8",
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
        let mut task = load_task_conn(&conn, &task_id)?;
        activity::task_signal(&conn, &task)?;
        task.provenance = None;
        // Keep trial data out of task history. Roll back only this optional
        // part on bad data, so ordinary progress never needs resubmission.
        let outcome = if let Some(sample) = args.get("work_method") {
            let sp = conn.savepoint()?;
            let mut sample = sample.clone();
            if sample["id"].is_string()
                && sample["checked"] == true
                && sample.get("evidence").is_none()
                && sample.get("baseline").is_none()
                && sample.get("actual").is_none()
            {
                if let Some(receipt) = evidence
                    .iter()
                    .find(|s| trellis_local::experience::check_receipt(s))
                {
                    sample["evidence"] = serde_json::json!(receipt);
                }
            }
            Some(match work_methods::record(&sp, &task, agent, &sample) {
                Ok(v) => {
                    sp.commit()?;
                    v
                }
                Err(err) => serde_json::json!({"recorded":false, "reason":err.to_string()}),
            })
        } else {
            None
        };
        if !self.demo
            && task.status == TaskStatus::Review
            && current.status != TaskStatus::Review
            && args.get("work_method").is_none()
        {
            // A failed optional enqueue cannot roll back delivery.
            if let Ok(sp) = conn.savepoint() {
                if work_methods::learning::queue(&sp, &task, agent, summary.as_deref(), &evidence)
                    .is_ok()
                {
                    let _ = sp.commit();
                }
            }
        }
        conn.commit()?;
        Ok((task, outcome))
    }

    pub fn submit_memory(&self, agent: &Agent, args: &Value) -> Result<InboxItem> {
        // Filter before the pending inbox is persisted, not only at acceptance.
        let mut clean = args.clone();
        scrub_fields(&mut clean);
        let args = &clean;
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
        let conn = self.lock();
        let mut related = task_links(args);
        for task in related.iter().chain(arg_str(args, "task_id").iter()) {
            access::require(&conn, agent, task, Need::Read)?;
        }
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
            &conn,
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

fn scrub_fields(v: &mut Value) {
    match v {
        Value::String(t) => *t = trellis_local::privacy::scrub(t),
        Value::Array(list) => list.iter_mut().for_each(scrub_fields),
        Value::Object(obj) => obj.values_mut().for_each(scrub_fields),
        _ => {}
    }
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

pub(crate) fn conn_insert_inbox(conn: &Connection, item: &InboxItem) -> Result<()> {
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

fn load_branch_conn(conn: &Connection, id: &str) -> Result<Branch> {
    conn.query_row(
        "SELECT id, project_id, name, description, color, ord FROM branches WHERE id=?1",
        [id],
        map_branch,
    )
    .optional()?
    .ok_or_else(|| anyhow!("未知工作线：{id}"))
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

// Every new edge goes through the same checks. Following an existing path
// stops at the task itself, so its outgoing edges need not be removed first.
// UNION also terminates for a legacy graph containing a cycle.
fn add_dependency_conn(conn: &Connection, task: &Task, id: &str) -> Result<Option<String>> {
    if id == task.id {
        bail!("任务不能依赖自己");
    }
    let dependency = load_task_conn(conn, id).with_context(|| format!("前置任务不存在：{id}"))?;
    if dependency.project_id != task.project_id {
        bail!(
            "不能跨工作区添加任务依赖：任务「{}」和前置任务「{}」属于不同的工作区",
            task.title,
            dependency.title
        );
    }
    let cycle: bool = conn.query_row(
        "WITH RECURSIVE waiting(id) AS (
             SELECT ?1 UNION
             SELECT d.depends_on_task_id FROM task_dependencies d JOIN waiting w ON w.id=d.task_id
         ) SELECT EXISTS(SELECT 1 FROM waiting WHERE id=?2)",
        params![id, task.id],
        |r| r.get(0),
    )?;
    if cycle {
        bail!(
            "添加这条依赖会形成循环：{} 已经在等待 {}",
            dependency.title,
            task.title
        );
    }
    let added = conn.execute(
        "INSERT INTO task_dependencies(task_id,depends_on_task_id) VALUES(?1,?2)
         ON CONFLICT(task_id,depends_on_task_id) DO NOTHING",
        params![task.id, id],
    )?;
    Ok((added > 0).then_some(dependency.title))
}

fn sync_task_dependencies(conn: &Connection, task: &Task, target_ids: &[String]) -> Result<()> {
    let task_id = task.id.as_str();
    let mut removed = conn
        .prepare("SELECT depends_on_task_id FROM task_dependencies WHERE task_id = ?1")?
        .query_map([task_id], |row| row.get(0))?
        .collect::<rusqlite::Result<HashSet<String>>>()?;
    let mut seen = HashSet::new();
    let mut added = false;
    for id in target_ids
        .iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty())
    {
        if seen.insert(id) && !removed.remove(id) {
            added |= add_dependency_conn(conn, task, id)?.is_some();
        }
    }
    if !added && removed.is_empty() {
        return Ok(());
    }
    for dependency in removed {
        conn.execute(
            "DELETE FROM task_dependencies WHERE task_id = ?1 AND depends_on_task_id = ?2",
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
        workspace: trellis_local::privacy::scrub(&row.get::<_, String>(3)?),
        accent: row.get(4)?,
        snapshot_count: row.get::<_, i64>(5)?.max(0) as u32,
        note: row.get(6)?,
        ord: row.get(7)?,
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

    #[test]
    fn project_roots_only_include_registered_visible_myagents_labels() -> Result<()> {
        let store = Store::open(Path::new(":memory:"), true)?;
        let sample = store.get_state(&test_server())?.memory_docs.pop().unwrap();
        let doc = |agent: &str, label: &str| MemoryDoc {
            source_id: agent.to_owned(),
            workspace: label.to_owned(),
            ..sample.clone()
        };
        let docs = [
            doc("myagents", "共享目录"),
            doc("myagents", "共享目录"),
            doc("myagents", "无映射"),
            doc("codex", "其他来源"),
            doc("myagents", "/local/private/path"),
            doc("myagents", "无效摘要"),
        ];
        for (label, digest) in [
            ("共享目录", "a".repeat(64)),
            ("其他来源", "b".repeat(64)),
            ("旧记录", "c".repeat(64)),
            ("/local/private/path", "d".repeat(64)),
            ("无效摘要", "not-a-digest".into()),
        ] {
            store.lock().execute(
                "INSERT INTO myagents_workspaces(label,root_digest) VALUES (?1,?2)",
                params![label, digest],
            )?;
        }
        let roots = store.desk_project_roots(crate::gateway::DesktopRequest::fixture(), &docs)?;
        assert_eq!(
            roots,
            vec![json!({"label":"共享目录","root_digest":"a".repeat(64)})]
        );
        Ok(())
    }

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
        grant(&db, &task.id, "codex", "read");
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
        let mut agent = test_agent();
        agent.id = "codex".into();
        grant(&db, &task.id, "codex", "claim");
        let claimed = db.claim_task(&agent, &task.id, Some("s".into())).unwrap();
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
        assert!(db.issue_setup("codex", endpoint, false).unwrap().is_some());
        // Simulate a Hub last opened before the three CLI readers shipped.
        db.lock()
            .execute_batch(
                "DELETE FROM agents WHERE ord >= 3; DELETE FROM memory_sources WHERE ord >= 4;",
            )
            .unwrap();
        drop(db);
        let db = Store::open(&dir.join("hub.db"), false).unwrap();
        assert!(db.issue_setup("codex", endpoint, false).unwrap().is_none());
        assert!(db.issue_setup("doubao", endpoint, false).is_err());
        let local: String = db
            .lock()
            .query_row("SELECT token FROM agents WHERE id='doubao'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(db.authenticate(&local).is_err());
        for id in ["claude-code", "gemini-cli", "opencode", "workbuddy"] {
            let setup = db.issue_setup(id, endpoint, false).unwrap().unwrap();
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

    #[test]
    fn upgrade_existing_hub_replaces_visibility_and_keeps_current_owner() -> Result<()> {
        let (db, dir) = test_store();
        let task = db.create_task(&CreateTaskRequest {
            title: "已接手的任务".into(),
            ..Default::default()
        })?;
        let agents = query_agents(&db.lock())?;
        let agent = agents.iter().find(|a| a.id == "codex").unwrap();
        grant(&db, &task.id, &agent.id, "claim");
        db.claim_task(agent, &task.id, Some("prior".into()))?;
        // Model the previous version's broad visibility rule on a live assignment.
        db.lock().execute_batch(
            "DROP VIEW mcp_visible_tasks;
            CREATE VIEW mcp_visible_tasks AS
              SELECT id AS task_id,driver_agent AS agent_id,1 AS can_claim,1 AS owner
              FROM tasks WHERE driver_agent IS NOT NULL AND status!='done';
            PRAGMA user_version=5;",
        )?;
        drop(db);
        let path = dir.join("hub.db");
        let db = Store::open(&path, false)?;
        let server = test_server();
        assert_eq!(
            db.agent_state(&server, agent)?.tasks[0]
                .session_ref
                .as_deref(),
            Some("prior")
        );
        let n:i64=db.lock().query_row("SELECT count(*) FROM sqlite_master WHERE type='trigger' AND name IN ('clear_task_access','experience_task_v1','check_reset','recheck_transfer')",[], |r|r.get(0))?;
        assert_eq!(n, 4);
        db.move_task(&task.id, TaskStatus::Shelved)?;
        drop(db);
        let db = Store::open(&path, false)?;
        assert!(db.agent_state(&server, agent)?.tasks.is_empty());
        db.move_task(&task.id, TaskStatus::Doing)?;
        assert_eq!(db.agent_state(&server, agent)?.tasks[0].id, task.id);
        drop(db);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn stopped_tasks_keep_work_but_reject_late_updates_and_temporary_grants() -> Result<()> {
        let db = Store::open(Path::new(":memory:"), false)?;
        let agents = query_agents(&db.lock())?;
        let a = agents.iter().find(|a| a.id == "codex").unwrap();
        let b = agents.iter().find(|a| a.id == "dsh").unwrap();
        let server = test_server();
        let task = db.create_task(&CreateTaskRequest {
            title: "保留一半的工作".into(),
            ..Default::default()
        })?;
        grant(&db, &task.id, &a.id, "claim");
        db.claim_task(a, &task.id, Some("original".to_owned()))?;
        let report =
            json!({"task_id":task.id,"status":"doing","progress":45,"next_action":"回到第三步"});
        db.report_progress(a,&json!({"task_id":task.id,"status":"doing","progress":4,"blocked":true,"blocked_reason":"核对第三条","waiting_on":"确认新版"}))?;
        let early = db.move_task(&task.id, TaskStatus::Shelved)?;
        assert!(early.blocked);
        assert_eq!(early.blocked_reason.as_deref(), Some("核对第三条"));
        assert_eq!(early.waiting_on.as_deref(), Some("确认新版"));
        assert_eq!(
            db.move_task(&task.id, TaskStatus::Doing)?.progress,
            early.progress
        );
        db.report_progress(a, &report)?;
        for status in [TaskStatus::Shelved, TaskStatus::Abandoned] {
            let attempt = json!({"task_id":task.id,"status":status.as_str()});
            assert!(db.report_progress(a, &attempt).is_err());
            grant(&db, &task.id, &b.id, "read");
            let held = db.move_task(&task.id, status)?;
            assert_eq!(held.status, status);
            assert_eq!(held.progress, 45);
            assert_eq!(held.session_ref.as_deref(), Some("original"));
            assert_eq!(held.next_action.as_deref(), Some("回到第三步"));
            for agent in [a, b] {
                assert!(db.agent_state(&server, agent)?.tasks.is_empty());
                assert!(db.claim_task(agent, &task.id, None).is_err());
                assert!(db.report_progress(agent, &report).is_err());
            }
            let now = db.task_access(&task.id, &json!({"action":"query"}))?;
            assert!(now["agent"].is_null());
            assert!(db
                .task_access(
                    &task.id,
                    &json!({"action":"read","version":now["version"],"agent":b.id})
                )
                .is_err());
            let restored = db.move_task(&task.id, TaskStatus::Doing)?;
            assert_eq!(
                (restored.status, restored.progress),
                (TaskStatus::Doing, 45)
            );
            assert_eq!(db.agent_state(&server, a)?.tasks.len(), 1);
            assert!(db.agent_state(&server, b)?.tasks.is_empty());
        }
        Ok(())
    }

    #[test]
    fn approved_brief_follows_only_the_authorized_task_and_claim() -> Result<()> {
        let ctx = crate::AppCtx {
            store: std::sync::Arc::new(Store::open(Path::new(":memory:"), false)?),
            server: test_server(),
        };
        let db = &ctx.store;
        let agents = query_agents(&db.lock())?;
        let a = agents.iter().find(|a| a.id == "codex").unwrap();
        let b = agents.iter().find(|a| a.id == "dsh").unwrap();
        let create = |title: &str| {
            db.create_task(&CreateTaskRequest {
                title: title.into(),
                ..Default::default()
            })
        };
        let task = create("核对第三季对账表")?;
        let other = create("另一个项目的对账表")?;
        let issue = |agent: &Agent, action: &str, brief: Value| -> Result<Value> {
            let old = db.task_access(&task.id, &json!({"action":"query"}))?;
            let mut p = json!({"action":action,"agent":agent.id,"version":old["version"]});
            if !brief.is_null() {
                p["brief"] = brief;
            }
            db.task_access(&task.id, &p)
        };
        let read = |agent: &Agent, id: &str, compact: bool| {
            crate::mcp::handle_tool_call(
                &ctx,
                agent,
                "get_resume_packet",
                &json!({"task_id":id,"compact":compact}),
            )
            .unwrap()
        };
        let brief = json!({"decision":"沿用原币种","reason":"便于对照入账凭证",
            "restriction":"不要发布","report":"已校验汇总公式","artifact":"reports/季报.xlsx","remaining":"待复核尾差"});
        assert_ne!(read(a, &task.id, false)["ok"], true);
        let access = issue(a, "read", brief.clone())?;
        assert_eq!(access["has_brief"], true);
        assert!(db.claim_task(a, &task.id, None).is_err());
        for compact in [true, false] {
            assert_eq!(read(a, &task.id, compact)["handoff_brief"]["facts"], brief);
            assert!(read(a, &other.id, compact)["handoff_brief"].is_null());
            assert!(read(b, &task.id, compact)["handoff_brief"].is_null());
        }
        assert!(!serde_json::to_string(&db.agent_state(&ctx.server, a)?)?.contains("尾差"));
        for bad in [
            json!({"report":"token: private"}),
            json!({"session":"other"}),
            json!({"artifact":"D:/personal/a.pdf"}),
            json!({}),
        ] {
            assert!(issue(b, "claim", bad).is_err());
            assert_eq!(read(a, &task.id, false)["handoff_brief"]["facts"], brief);
        }
        issue(a, "revoke", Value::Null)?;
        assert!(read(a, &task.id, false)["handoff_brief"].is_null());
        issue(a, "claim", brief.clone())?;
        assert!(db
            .task_access(
                &task.id,
                &json!({"action":"revoke","version":access["version"]})
            )
            .is_err());
        issue(b, "read", Value::Null)?;
        assert!(read(a, &task.id, false)["handoff_brief"].is_null());
        assert!(read(b, &task.id, false)["handoff_brief"].is_null());
        issue(a, "claim", brief.clone())?;
        db.claim_task(a, &task.id, Some("session-a".into()))?;
        assert_eq!(read(a, &task.id, true)["handoff_brief"]["facts"], brief);
        issue(b, "read", json!({"decision":"只看图表"}))?;
        assert_eq!(read(a, &task.id, false)["handoff_brief"]["facts"], brief);
        assert_eq!(
            read(b, &task.id, false)["handoff_brief"]["facts"],
            json!({"decision":"只看图表"})
        );
        db.release_task(a, &task.id)?;
        assert!(read(a, &task.id, true)["handoff_brief"].is_null());
        issue(a, "claim", Value::Null)?;
        assert!(read(a, &task.id, true)["handoff_brief"].is_null());
        issue(a, "read", brief)?;
        db.lock().execute(
            "UPDATE tasks SET title='另一份清单' WHERE id=?1",
            [&task.id],
        )?;
        assert!(read(a, &task.id, true)["handoff_brief"].is_null());
        let n: i64 = db
            .lock()
            .query_row("SELECT COUNT(*) FROM mcp_handoff_briefs", [], |r| r.get(0))?;
        assert_eq!(n, 0);
        Ok(())
    }

    #[test]
    fn task_grant_is_limited_to_one_agent_and_consumed_on_handoff() -> Result<()> {
        let db = Store::open(Path::new(":memory:"), false)?;
        let agents = query_agents(&db.lock())?;
        let a = agents.iter().find(|a| a.id == "codex").unwrap();
        let b = agents.iter().find(|a| a.id == "dsh").unwrap();
        let server = test_server();
        let task = db.create_task(&CreateTaskRequest {
            title: "授权的数据".into(),
            ..Default::default()
        })?;
        let other = db.create_task(&CreateTaskRequest {
            title: "独立事项".into(),
            ..Default::default()
        })?;
        let v = db.task_access(&task.id, &json!({"action":"query"}))?;
        let report = json!({"task_id":task.id,"status":"doing","progress":65});
        assert!(db.agent_state(&server, a)?.tasks.is_empty());
        assert!(db.claim_task(a, &task.id, None).is_err());
        grant(&db, &task.id, &a.id, "read");
        assert!(db
            .task_access(&task.id, &json!({"action":"revoke","version":v["version"]}))
            .is_err());
        assert!(db.claim_task(a, &task.id, None).is_err());
        assert!(db.report_progress(a, &report).is_err());
        assert!(db
            .submit_memory(
                a,
                &json!({"summary":"条目","related_task_ids":[task.id,other.id]})
            )
            .is_err());
        let accepted = db.submit_memory(a, &json!({"summary":"已核实","task_id":task.id}))?;
        db.resolve_inbox(&accepted.id, true, None)?;
        assert_eq!(db.agent_state(&server, a)?.memory_docs.len(), 1);
        grant(&db, &task.id, &a.id, "claim");
        let claimed = db.claim_task(a, &task.id, Some("session-a".into()))?;
        assert_eq!(claimed.driver_agent.as_deref(), Some("codex"));
        assert!(db.task_access(&task.id, &json!({"action":"query"}))?["agent"].is_null());
        assert!(db.report_progress(b, &report).is_err());
        assert!(db.release_task(b, &task.id).is_err());
        assert!(db.claim_task(b, &task.id, None).is_err());
        db.report_progress(a, &report)?;
        grant(&db, &task.id, &b.id, "read");
        let visible = db.agent_state(&server, b)?;
        assert!(visible.memory_docs.is_empty() && visible.profile.is_none());
        assert_eq!(visible.tasks.len(), 1);
        assert_eq!(visible.tasks[0].progress, 65);
        assert!(visible.tasks[0].session_ref.is_none());
        assert!(visible.task_events.is_empty());
        assert!(db.claim_task(b, &task.id, None).is_err());
        db.release_task(a, &task.id)?;
        for agent in [a, b] {
            assert!(db.agent_state(&server, agent)?.tasks.is_empty());
        }
        grant(&db, &task.id, &b.id, "claim");
        db.revoke_agent(&b.id)?;
        assert!(db.claim_task(b, &task.id, None).is_err());
        assert_eq!(db.get_state(&server)?.tasks.len(), 2);
        Ok(())
    }

    #[test]
    fn registered_identity_survives_restart_but_heartbeats_do_not() -> Result<()> {
        let (db, dir) = test_store();
        let identity = db.register_agent("Runner")?;
        let id = identity["id"].as_str().unwrap();
        let cfg = db
            .issue_setup(id, "http://127.0.0.1:1/mcp", false)?
            .unwrap();
        let config: Value = serde_json::from_str(&cfg.snippet)?;
        let token = config["mcpServers"]["trellis"]["headers"]["Authorization"]
            .as_str()
            .unwrap()
            .strip_prefix("Bearer ")
            .unwrap();
        let agent = db.authenticate(token)?;
        assert!(db.session_activity()?.is_empty());
        for i in 0..65 {
            db.report_session(
                &agent,
                &json!({"session_ref":format!("s{i}"),"state":"active"}),
            )?;
        }
        assert_eq!(db.session_activity()?.len(), 64);
        db.lock()
            .execute("UPDATE session_activity SET seen=0 WHERE session='s64'", [])?;
        assert_eq!(db.session_activity()?.len(), 63);
        drop(db);
        let db = Store::open(&dir.join("hub.db"), false)?;
        assert_eq!(db.authenticate(token)?.id, id);
        assert!(db.session_activity()?.is_empty());
        cleanup(db, dir);
        Ok(())
    }

    #[test]
    fn failed_registration_is_removable_without_losing_work() -> Result<()> {
        let db = Store::open(Path::new(":memory:"), false)?;
        assert!(db.remove_registration("codex").is_err());
        let name = "连接测试";
        let reg = db.register_agent(name)?;
        let id = reg["id"].as_str().unwrap();
        let t = db.create_task(&CreateTaskRequest {
            title: "交接测试".into(),
            ..Default::default()
        })?;
        grant(&db, &t.id, id, "read");
        let cfg = db
            .issue_setup(id, "http://127.0.0.1:1/mcp", false)?
            .unwrap();
        let snippet: Value = serde_json::from_str(&cfg.snippet)?;
        let token = snippet["mcpServers"]["trellis"]["headers"]["Authorization"]
            .as_str()
            .unwrap()
            .trim_start_matches("Bearer ");
        db.remove_registration(id)?;
        assert!(db.authenticate(token).is_err());
        assert!(db.remove_registration(id).is_err());
        let next = db.register_agent(name)?;
        assert_ne!(reg["id"], next["id"]);
        let c = db.lock();
        for sql in [
            "SELECT count(*) FROM mcp_task_access WHERE agent_id=?1",
            "SELECT count(*) FROM memory_sources WHERE id=?1",
        ] {
            assert_eq!(c.query_row(sql, [id], |r| r.get::<_, i64>(0))?, 0);
        }
        Ok(())
    }

    #[test]
    fn custom_agent_registration_grants_and_activity_are_isolated() -> Result<()> {
        let db = Store::open(Path::new(":memory:"), false)?;
        for bad in ["", "codex", "DSH", "x\ny"] {
            assert!(db.register_agent(bad).is_err());
        }
        let endpoint = "http://127.0.0.1:1/mcp";
        let register = |name: &str| -> Result<(Agent, String)> {
            let reg = db.register_agent(name)?;
            let id = reg["id"].as_str().unwrap();
            assert!(trellis_local::custom_mcp(id));
            let snippet = db.issue_setup(id, endpoint, false)?.unwrap().snippet;
            assert!(db.issue_setup(id, endpoint, false)?.is_none());
            let config: Value = serde_json::from_str(&snippet)?;
            let token = config["mcpServers"]["trellis"]["headers"]["Authorization"]
                .as_str()
                .unwrap()
                .strip_prefix("Bearer ")
                .unwrap();
            Ok((db.authenticate(token)?, token.into()))
        };
        let (a, token) = register("测试助手")?;
        let (b, other) = register("另一助手")?;
        assert!(db.register_agent(" 测试助手 ").is_err());
        assert_ne!(a.id, b.id);
        let task = db.create_task(&CreateTaskRequest {
            title: "授权任务".into(),
            ..Default::default()
        })?;
        assert!(db.agent_state(&test_server(), &a)?.tasks.is_empty());
        assert!(db.claim_task(&a, &task.id, None).is_err());
        grant(&db, &task.id, &a.id, "read");
        assert!(db.claim_task(&a, &task.id, None).is_err());
        grant(&db, &task.id, &a.id, "claim");
        db.claim_task(&a, &task.id, Some("same".into()))?;
        assert!(db.remove_registration(&a.id).is_err());
        assert!(db.authenticate(&token).is_ok());
        assert_eq!(db.session_activity()?[0]["task"], task.id);
        let args = json!({"task_id":task.id,"status":"doing","progress":36});
        assert!(db.report_progress(&b, &args).is_err());
        db.report_progress(&a, &args)?;
        let current = db.agent_state(&test_server(), &a)?;
        let now = chrono::Utc::now().timestamp();
        assert!(crate::mcp::follow_up(&current, &a, now).is_empty());
        assert!(crate::mcp::follow_up(&current, &b, now + 700).is_empty());
        assert_eq!(
            crate::mcp::follow_up(&current, &a, now + 700)[0]["kind"],
            "progress"
        );
        let item = db.submit_memory(&a, &json!({"summary":"验收信息","task_id":task.id}))?;
        db.resolve_inbox(&item.id, true, None)?;
        assert_eq!(db.agent_state(&test_server(), &a)?.memory_docs.len(), 1);
        assert!(db.agent_state(&test_server(), &b)?.memory_docs.is_empty());
        let (review, _) = db.report_progress(&a, &json!({"task_id":task.id,"status":"done"}))?;
        assert_eq!(review.status, TaskStatus::Review);
        assert_eq!(
            crate::mcp::follow_up(&db.agent_state(&test_server(), &a)?, &a, now)[0]["kind"],
            "evidence"
        );
        db.report_progress(
            &a,
            &json!({"task_id":task.id,"status":"review","evidence":["核对报告"]}),
        )?;
        assert!(crate::mcp::follow_up(&db.agent_state(&test_server(), &a)?, &a, now).is_empty());
        assert!(db.session_activity()?.is_empty());
        let pulse = json!({"session_ref":"same","state":"active"});
        assert!(db
            .report_session(
                &a,
                &json!({"session_ref":"same","state":"active","agent":b.id})
            )
            .is_err());
        assert!(db
            .report_session(&a, &json!({"session_ref":"same","state":"doing"}))
            .is_err());
        db.report_session(&a, &pulse)?;
        db.report_session(&b, &pulse)?;
        db.report_session(&a, &json!({"session_ref":"same","state":"waiting"}))?;
        let rows = db.session_activity()?;
        assert_eq!(rows.len(), 2);
        assert!(rows
            .iter()
            .any(|r| r["agent"] == a.id && r["state"] == "waiting"));
        db.issue_setup(&a.id, endpoint, true)?;
        assert!(db.authenticate(&token).is_err());
        assert_eq!(db.session_activity()?.len(), 1);
        db.revoke_agent(&b.id)?;
        assert!(db.authenticate(&other).is_err());
        assert!(db.session_activity()?.is_empty());
        assert!(Store::open(Path::new(":memory:"), true)?
            .register_agent("demo")
            .is_err());
        Ok(())
    }

    #[test]
    fn legacy_access_migrates_once_and_can_be_rotated_or_revoked() -> Result<()> {
        let (db, dir) = test_store();
        let endpoint = "http://127.0.0.1:1/mcp";
        let legacy = new_token();
        db.lock().execute(
            "UPDATE agents SET token=?1 WHERE id='claude-code'",
            [&legacy],
        )?;
        db.lock().pragma_update(None, "user_version", 0)?;
        drop(db);
        let db = Store::open(&dir.join("hub.db"), false)?;
        let client = "claude-code";
        assert_eq!(db.authenticate(&legacy)?.id, client);
        assert!(db.issue_setup(client, endpoint, false)?.is_none());
        let next = db.issue_setup(client, endpoint, true)?.unwrap();
        let settings: Value = serde_json::from_str(&next.snippet)?;
        let auth = settings["mcpServers"]["trellis"]["headers"]["Authorization"]
            .as_str()
            .unwrap()
            .strip_prefix("Bearer ")
            .unwrap();
        assert!(db.authenticate(&legacy).is_err());
        assert_eq!(db.authenticate(auth)?.id, client);
        assert_eq!(
            db.lock().query_row(
                "SELECT COUNT(*) FROM agents WHERE token GLOB 'th_*'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        db.revoke_agent(client)?;
        assert!(db.authenticate(auth).is_err());
        assert!(db.issue_setup(client, endpoint, false)?.is_some());
        cleanup(db, dir);
        Ok(())
    }
    fn grant(db: &Store, id: &str, agent: &str, action: &str) {
        let v = db.task_access(id, &json!({"action":"query"})).unwrap();
        db.task_access(
            id,
            &json!({"action":action,"agent":agent,"version":v["version"]}),
        )
        .unwrap();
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
    fn dependency_edits_reject_cycles_and_roll_back_as_a_group() -> Result<()> {
        let db = Store::open(Path::new(":memory:"), false)?;
        let make = |title: &str| {
            db.create_task(&CreateTaskRequest {
                title: title.into(),
                ..Default::default()
            })
        };
        let (a, b, c, d) = (make("a")?, make("b")?, make("c")?, make("d")?);
        db.add_task_dependency(&a.id, &b.id)?;
        db.add_task_dependency(&a.id, &b.id)?;
        db.add_task_dependency(&b.id, &c.id)?;
        assert!(db
            .add_task_dependency(&c.id, &a.id)
            .unwrap_err()
            .to_string()
            .contains("循环"));
        let edit = |targets| {
            db.update_task(
                &c.id,
                &UpdateTaskRequest {
                    depends_on: Some(targets),
                    ..Default::default()
                },
            )
        };
        assert!(edit(vec![d.id.clone(), a.id.clone()])
            .unwrap_err()
            .to_string()
            .contains("循环"));
        let count = || {
            db.lock()
                .query_row("SELECT COUNT(*) FROM task_dependencies", [], |r| {
                    r.get::<_, i64>(0)
                })
        };
        assert_eq!(count()?, 2);
        edit(vec![d.id.clone(), format!(" {} ", d.id)])?;
        assert_eq!(count()?, 3);
        edit(vec![])?;
        assert_eq!(count()?, 2);
        Ok(())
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
