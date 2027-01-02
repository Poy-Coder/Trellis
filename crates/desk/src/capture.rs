//! Convert native projections to the portable allowlist. Never serialize a raw
//! client record, an invocation payload or model credentials into the Vault.
use crate::records::{field, rows};
use anyhow::Result;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use trellis_local::{
    radar::{digest, Radar},
    storage,
    vault::{Artifact, Capability, Memory, Session, Vault},
};

fn origin(workspace: &str) -> String {
    let p = Path::new(workspace);
    if crate::deep::excluded(p) || !p.is_absolute() {
        return String::new();
    }
    for base in p.ancestors().take(6) {
        let Ok(config) = storage::read_text(&base.join(".git/config"), 128 * 1024) else {
            continue;
        };
        let mut found = false;
        for line in config.lines().map(str::trim) {
            if line.starts_with('[') {
                found = line == "[remote \"origin\"]";
            }
            if found {
                if let Some((key, url)) = line.split_once('=') {
                    if key.trim() == "url" {
                        return trellis_local::vault::normalize_remote(url.trim());
                    }
                }
            }
        }
    }
    String::new()
}
pub fn rules(v: &Vault, usage: &Value) -> Result<Vec<trellis_local::radar::Rule>> {
    let mut rules = Radar::rules(v)?;
    for rule in &mut rules {
        let configured = match rule.id.as_str() {
            "codex" => crate::codex::codex_home().ok(),
            "claude-code" => crate::client_dirs::claude_roots()?.projects_home,
            "myagents" => crate::client_dirs::myagents().ok(),
            "dsh" => crate::client_dirs::dsh().ok(),
            "antigravity" => crate::client_dirs::antigravity().ok(),
            "hermes" => crate::client_dirs::hermes().ok(),
            "workbuddy" => crate::client_dirs::workbuddy().ok(),
            "gemini-cli" => crate::client_dirs::gemini().ok(),
            "doubao" => trellis_local::client_paths::variable("TRELLIS_DOUBAO_HOME")
                .and_then(|p| trellis_local::client_paths::expand_home(Path::new(&p)).ok()),
            _ => None,
        };
        if rule.id == "workbuddy" {
            rule.data_roots = crate::workbuddy::roots()
                .iter()
                .map(|p| p.display().to_string())
                .collect();
        } else if rule.id == "opencode" {
            rule.data_roots = crate::client_discovery::active("opencode")
                .iter()
                .map(|p| p.display().to_string())
                .collect();
        } else if let Some(p) = crate::client_dirs::selected(&rule.id).or(configured) {
            rule.data_roots = vec![p.display().to_string()];
        }
        if let Some(roots) = usage["roots"].as_object() {
            let sub = match rule.id.as_str() {
                "codex" => ".codex",
                "claude-code" => ".claude",
                "shared" => ".agents",
                _ => continue,
            };
            for root in roots.values().filter_map(Value::as_str) {
                rule.data_roots
                    .push(Path::new(root).join(sub).display().to_string());
            }
        }
    }
    Ok(rules)
}
pub fn project(
    native: &Value,
    files: &Value,
    usage: &Value,
    full: bool,
) -> trellis_local::vault::Batch {
    let mut batch = trellis_local::vault::Batch::default();
    let mut by_session = BTreeMap::new();
    for event in rows(&usage["events"]) {
        by_session
            .entry((field(event, "agent"), field(event, "session")))
            .or_insert_with(BTreeSet::new)
            .insert(field(event, "name").to_owned());
    }
    let mut digests = BTreeMap::new();
    for row in rows(&files["digests"]) {
        digests.insert(
            (field(row, "agent"), field(row, "id")),
            field(row, "digest"),
        );
    }
    let mut origins = BTreeMap::new();
    for row in rows(&native["sessions"]) {
        let agent = field(row, "agent");
        let id = field(row, "id");
        let workspace = field(row, "workspace");
        let summary = digests
            .get(&(agent, id))
            .copied()
            .unwrap_or_else(|| field(row, "digest"));
        let references = by_session.remove(&(agent, id)).unwrap_or_default();
        let remote = if full {
            origins
                .entry(workspace)
                .or_insert_with(|| origin(workspace))
                .clone()
        } else {
            String::new()
        };
        batch.sessions.push(Session {
            session_id: id.into(),
            agent: agent.into(),
            title: field(row, "title").into(),
            date: field(row, "updated_at").into(),
            workspace: workspace.into(),
            remote,
            digest: if summary.is_empty() {
                digest(field(row, "title"), "")
            } else {
                summary.into()
            },
            references: references.into_iter().collect(),
            tokens: serde_json::from_value(row["tokens"].clone()).ok(),
            child: matches!(agent, "codex" | "dsh" | "hermes" | "antigravity")
                .then_some(row["child"] == true),
            ..Default::default()
        });
    }
    for doc in rows(&native["memories"]) {
        let file = field(doc, "rel_path");
        let path = if file.is_empty() {
            field(doc, "id").to_owned()
        } else {
            format!("{}/{}", field(doc, "id"), file)
        };
        batch.memories.push(Memory {
            agent: field(doc, "source_id").into(),
            path: path.into(),
            session_id: field(doc, "session").into(),
            date: field(doc, "captured_at").into(),
            project: field(doc, "workspace").into(),
            text: field(doc, "content").into(),
            ..Default::default()
        });
    }
    let mut remaining = 128 * 1024 * 1024u64;
    for f in rows(&files["items"]) {
        if trellis_local::budget::expired() {
            break;
        }
        let p = Path::new(field(f, "path"));
        let signature = if full
            && f["size"]
                .as_u64()
                .is_some_and(|n| n <= (8 * 1024 * 1024).min(remaining))
        {
            storage::read_limited(p, 8 * 1024 * 1024)
                .ok()
                .map(|b| {
                    remaining = remaining.saturating_sub(b.len() as u64);
                    use sha2::{Digest, Sha256};
                    format!("{:x}", Sha256::digest(b))
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        for source in rows(&f["sources"]) {
            let agent = field(source, "agent");
            if agent.is_empty() {
                continue;
            }
            batch.artifacts.push(Artifact {
                agent: agent.into(),
                session_id: field(source, "session").into(),
                date: field(f, "modified_at").into(),
                project: field(f, "project").into(),
                path: p.display().to_string(),
                size: f["size"].as_u64().unwrap_or_default(),
                hash: signature.clone(),
                kind: field(f, "kind").into(),
                status: if f["kept"] == true {
                    "kept"
                } else {
                    field(f, "policy")
                }
                .into(),
            });
        }
    }
    for item in rows(&usage["items"]) {
        if !matches!(field(item, "kind"), "skill" | "mcp") {
            continue;
        }
        let agent = field(item, "agent");
        let name = field(item, "name");
        if !batch
            .capabilities
            .iter()
            .any(|c| c.agent == agent && c.name == name && c.kind == field(item, "kind"))
        {
            batch.capabilities.push(Capability {
                agent: agent.into(),
                kind: field(item, "kind").into(),
                name: name.into(),
                bytes: item["bytes"].as_u64().unwrap_or_default(),
                path: field(item, "origin").into(),
                ..Default::default()
            });
        }
    }
    batch
}
