use anyhow::{anyhow, bail, Context, Result};
use hub_core::*;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use trellis_local::clients::{Client, BUILTINS};
#[path = "profiles.rs"]
mod profiles;

// Keep the existing credential schema. No board tables are created or migrated.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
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
";
pub(super) fn disabled() -> String {
    format!("off:{}", uuid::Uuid::new_v4())
}

pub(super) fn digest(token: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(token.as_bytes()))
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
            disabled(),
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

        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA)?;
        ensure_agents(&tx)?;
        profiles::init(&tx)?;
        tx.commit()?;
        Ok(Self {
            conn: Mutex::new(conn),
            demo,
        })
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn agents(&self) -> Result<Vec<Agent>> {
        query_agents(&self.lock())
    }
    pub fn revoke_agent(&self, id: &str) -> Result<Value> {
        anyhow::ensure!(
            trellis_local::supports_mcp(id)
                && self.lock().execute(
                    "UPDATE agents SET token=?1,status='pending',last_seen=NULL WHERE id=?2",
                    params![disabled(), id]
                )? == 1,
            "未知客户端"
        );
        Ok(serde_json::json!({"revoked":true}))
    }
    pub fn authenticate(&self, token: &str) -> Result<Agent> {
        let agent = self.lock().query_row(
            "SELECT id,name FROM agents WHERE token=?1 AND kind=id",
            [digest(token)],
            map_agent,
        )?;
        anyhow::ensure!(
            trellis_local::supports_mcp(&agent.id),
            "invalid agent token"
        );
        Ok(agent)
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
                description: "通过本机 MCP 查询历程与经验".into(),
                accent: "#398675".into(),
                capabilities: vec!["会话状态".into(), "经验查询".into()],
                model_hint: "自定义".into(),
                mcp: true,
            },
            100 + count as i64,
        )?;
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
                    "name": "Trellis",
                    "type": "http",
                    "url": endpoint,
                    "headers": {
                        "Accept": "application/json, text/event-stream",
                        "Authorization": format!("Bearer {token}")
                    },
                    "description": "Trellis 历程与经验库"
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
                    "工具会以 mcp__trellis__get_briefing、mcp__trellis__search_experiences 等名称出现。".into(),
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
                    "启用后，新会话可以发现 Trellis 工具。保留客户端的审批设置，先用 get_briefing 核对连接。".into(),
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
            params![digest(&token),agent_id,previous])?==1,"接入已变更，请刷新");
        conn.commit()?;
        Ok(Some(AgentSetup {
            agent_id: agent_id.to_string(),
            display_name: name,
            format: format.to_string(),
            snippet,
            instructions,
        }))
    }
}
fn map_agent(row: &Row<'_>) -> rusqlite::Result<Agent> {
    Ok(Agent {
        id: row.get(0)?,
        name: row.get(1)?,
    })
}
fn query_agents(conn: &Connection) -> Result<Vec<Agent>> {
    let mut q = conn.prepare("SELECT id,name FROM agents ORDER BY ord,rowid")?;
    let agents = q
        .query_map([], map_agent)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(agents)
}
fn get_setting(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .optional()
}
