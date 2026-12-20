//! Claude Desktop stores Code-tab entries under account / organization.
//! Do not inspect general chat, Cowork, credentials, configuration or paths
//! embedded in records. An index can identify a session, never a task.
use super::*;
use serde::Serialize;
use std::{path::PathBuf, time::SystemTime};
use trellis_local::storage;

const MAX_FILE: u64 = 4 * 1024 * 1024;
const BUDGET: u64 = 64 * 1024 * 1024;
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Metadata {
    session_id: Option<String>,
    cli_session_id: Option<String>,
    title: Option<String>,
    #[serde(deserialize_with = "crate::source_time::optional")]
    last_activity_at: Option<DateTime<Utc>>,
    #[serde(deserialize_with = "crate::source_time::optional")]
    created_at: Option<DateTime<Utc>>,
    is_archived: Option<bool>,
    is_deleted: Option<bool>,
}
#[derive(Clone, Serialize)]
pub(super) struct Entry {
    pub session: Session,
    pub local_id: String,
}

fn local_id(path: &Path) -> Option<&str> {
    let id = path.file_name()?.to_str()?.strip_suffix(".json")?;
    let suffix = id.strip_prefix("local_")?;
    (suffix.len() == 36 && uuid::Uuid::try_parse(suffix).is_ok()).then_some(id)
}

fn parse(path: &Path, modified: SystemTime) -> Option<Entry> {
    let local_id = local_id(path)?;
    let row = storage::read_json::<Metadata>(path, MAX_FILE).ok()?;
    if row.is_archived == Some(true)
        || row.is_deleted == Some(true)
        || row
            .session_id
            .as_ref()
            .is_some_and(|s| !s.eq_ignore_ascii_case(local_id))
    {
        return None;
    }
    let id = match row.cli_session_id.as_deref() {
        Some(id) if id.len() == 36 => uuid::Uuid::try_parse(id).ok()?.to_string(),
        None | Some("") if row.session_id.is_some() && row.title.is_some() => local_id.to_owned(),
        _ => return None,
    };
    let title = row
        .title
        .as_deref()
        .and_then(label)
        .unwrap_or_else(|| format!("Claude Code 会话 · {}", &local_id[6..14]));
    let at = row
        .last_activity_at
        .or(row.created_at)
        .unwrap_or_else(|| modified.into());
    let session = Session {
        agent: AGENT.into(),
        id,
        title,
        workspace: String::new(),
        state: "unknown".into(),
        detail: "Claude 桌面版 · 仅会话索引".into(),
        messages: None,
        hints: Default::default(),
        updated_at: stamp(at),
    };
    Some(Entry {
        session,
        local_id: local_id.into(),
    })
}

fn profiles(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = vec![];
    for entry in fs::read_dir(dir)?.take(128).flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if (1..=128).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            && regular_path(&entry.path(), true)
        {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

pub(super) fn read(root: Option<&Path>) -> Result<Vec<Entry>> {
    let Some(root) = root else { return Ok(vec![]) };
    if !storage::directory(root).context("无法读取 Claude 桌面版会话索引")? {
        return Ok(vec![]);
    }
    let mut files = Vec::new();
    let mut blocked = false;
    let mut remaining = 4096;
    let mut folders = 0;
    'accounts: for account in profiles(root).context("请核对 Claude 桌面版目录权限")? {
        let Ok(orgs) = profiles(&account) else {
            blocked = true;
            continue;
        };
        for dir in orgs {
            folders += 1;
            if folders > 128 || remaining == 0 {
                break 'accounts;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                blocked = true;
                continue;
            };
            for f in entries.take(remaining).flatten() {
                remaining -= 1;
                let path = f.path();
                if local_id(&path).is_none() || !regular_path(&path, false) {
                    continue;
                }
                if let Ok(m) = f.metadata() {
                    if let Ok(at) = m.modified() {
                        files.push((at, path, m.len()));
                    }
                }
            }
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    let mut budget = BUDGET;
    let mut out = vec![];
    for (modified, path, size) in files.into_iter().take(512) {
        if size > MAX_FILE || size > budget {
            continue;
        }
        budget -= size;
        if let Some(row) =
            crate::file_cache::read(&path, "claude-desktop", (), || parse(&path, modified))
        {
            out.push(row);
        }
    }
    if out.is_empty() && blocked {
        anyhow::bail!("请核对 Claude 桌面版目录权限");
    }
    out.sort_by(|a, b| b.session.updated_at.cmp(&a.session.updated_at));
    let mut ids = HashSet::new();
    out.retain(|e| ids.insert(e.session.id.clone()));
    out.truncate(128);
    Ok(out)
}
