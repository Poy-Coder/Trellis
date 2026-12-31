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
    if !p.is_absolute() {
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
pub fn record(
    data: &Path,
    native: &Value,
    files: &Value,
    usage: &Value,
) -> Result<(usize, trellis_local::radar::Report)> {
    let v = Vault::open(data)?;
    let radar = Radar::local()?;
    let mut rules = Radar::rules(&v)?;
    for rule in &mut rules {
        let configured = match rule.id.as_str() {
            "codex" => crate::codex::codex_home().ok(),
            "claude-code" => crate::client_dirs::claude_roots()?.projects_home,
            "myagents" => trellis_local::client_paths::myagents().ok(),
            "dsh" => trellis_local::client_paths::dsh().ok(),
            "workbuddy" => trellis_local::client_paths::workbuddy().ok(),
            "gemini-cli" => trellis_local::client_paths::gemini().ok(),
            _ => None,
        };
        if let Some(p) = configured {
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
    let report = radar.scan(&rules, rows(&usage["events"]));
    let mut batch = report.batch.clone();
    let extra = batch.sessions.len();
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
        let references = rows(&usage["events"])
            .iter()
            .filter(|e| e["agent"] == agent && e["session"] == id)
            .map(|e| field(e, "name").to_owned())
            .collect::<BTreeSet<_>>();
        let remote = origins
            .entry(workspace)
            .or_insert_with(|| origin(workspace))
            .clone();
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
        });
    }
    for f in rows(&files["items"]) {
        let p = Path::new(field(f, "path"));
        let signature = if f["size"].as_u64().is_some_and(|n| n <= 8 * 1024 * 1024) {
            storage::read_limited(p, 8 * 1024 * 1024)
                .ok()
                .map(|b| {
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
    v.record(batch)?;
    v.rebuild()?;
    Ok((extra, report))
}
