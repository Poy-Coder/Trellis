//! Read the native stores formerly scanned by the Hub, without a writable
//! database or any import, restore or sharing path.
use anyhow::{Context, Result};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use trellis_local::storage;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES_PER_SOURCE: usize = 1200;

pub(crate) fn collect(docs: &mut Vec<Value>, errors: &mut Vec<Value>) {
    for id in ["myagents", "codex", "dsh", "workbuddy"] {
        collect_for(id, docs, errors);
    }
}
pub(crate) fn collect_for(which: &str, docs: &mut Vec<Value>, errors: &mut Vec<Value>) {
    docs.extend(global_rules(which));
    for (id, reader) in [("myagents", myagents as Reader), ("codex", codex)] {
        if id != which {
            continue;
        }
        let mut missed = 0;
        match reader(docs, &mut missed) {
            Err(e) => errors.push(json!({"id":id,"error":e.to_string()})),
            Ok(()) if missed > 0 => {
                errors.push(json!({"id":id,"error":format!("{missed} 处原生记忆不可读")}))
            }
            _ => {}
        }
    }
}
fn global_rules(which: &str) -> Vec<Value> {
    let mut out = vec![];
    use crate::client_dirs as client_paths;
    for (agent, root, names) in [
        ("dsh", client_paths::dsh(), ["AGENTS.md", "MEMORY.md"]),
        (
            "codex",
            crate::codex::codex_home(),
            ["AGENTS.md", "AGENTS.override.md"],
        ),
        (
            "workbuddy",
            client_paths::workbuddy(),
            ["AGENTS.md", "WORKBUDDY.md"],
        ),
    ] {
        if agent != which {
            continue;
        }
        let Ok(root) = root else { continue };
        if !crate::cli::directory(&root) {
            continue;
        }
        for file in names {
            if let Some(v) = crate::cli::read_doc(agent, &root.join(file), "全局指令") {
                out.push(v)
            }
        }
    }
    out
}
// The desktop caches display copies. Bound the combined size as well as each input.
const PREVIEW_BUDGET: usize = 32 * 1024 * 1024;
fn debit(budget: &mut usize, doc: &Value) -> Result<()> {
    let bytes = ["content", "excerpt"]
        .iter()
        .map(|k| crate::records::field(doc, k).len())
        .sum();
    *budget = budget
        .checked_sub(bytes)
        .context("记忆预览已达到本机读取上限")?;
    Ok(())
}
type Reader = fn(&mut Vec<Value>, &mut usize) -> Result<()>;
fn myagents(docs: &mut Vec<Value>, unreadable: &mut usize) -> Result<()> {
    let home = crate::client_dirs::myagents()?;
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
            let settings = storage::read_json::<Local>(&config, MAX_FILE_BYTES).ok();
            if let Some(local) = settings {
                for path in local.agents.into_iter().filter_map(|a| a.path).take(256) {
                    match trellis_local::client_paths::data_path(&path)
                        .and_then(|_| storage::directory(&path))
                    {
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

    let start = docs.len();
    let mut budget = PREVIEW_BUDGET;
    for root in workspaces {
        if !root.is_absolute() {
            continue;
        }
        for file in myagents_memory_files(&root, unreadable) {
            if let Some(mut doc) = crate::cli::read_doc("myagents", &file, "工作区记忆") {
                doc["workspace"] = json!(root.file_name().unwrap_or_default().to_string_lossy());
                debit(&mut budget, &doc)?;
                docs.push(doc);
                if docs.len() - start >= MAX_FILES_PER_SOURCE {
                    return Ok(());
                }
            } else {
                *unreadable += 1;
            }
        }
    }
    Ok(())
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
                .is_some_and(|name| {
                    matches!(
                        name.to_ascii_uppercase().as_str(),
                        "USER.MD" | "MEMORY.MD" | "SOUL.MD" | "IDENTITY.MD" | "UPDATE_MEMORY.MD"
                    )
                })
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

fn codex(docs: &mut Vec<Value>, unreadable: &mut usize) -> Result<()> {
    let home = crate::codex::codex_home()?;
    if !storage::directory(&home)? {
        return Ok(());
    }
    let db = home.join("memories_1.sqlite");
    if storage::regular(&db, false).unwrap_or(false) && sqlite(&db, docs).is_err() {
        *unreadable += 1;
    }
    let mut files = vec![];
    for dir in ["memories", "memories_v2"] {
        collect_markdown_files(&home.join(dir), &mut files, 0, unreadable);
    }
    let mut budget = PREVIEW_BUDGET;
    for file in files {
        if let Some(doc) = crate::cli::read_doc("codex", &file, "长期记忆") {
            debit(&mut budget, &doc)?;
            docs.push(doc)
        } else {
            *unreadable += 1;
        }
    }
    Ok(())
}
fn sqlite(path: &Path, docs: &mut Vec<Value>) -> Result<()> {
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
    let mut budget = PREVIEW_BUDGET;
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

        let doc = json!({
            "id":format!("codex:stage1:{thread_id}"),
            "source_id":"codex",
            "session":thread_id,
            "title":trellis_local::privacy::scrub(&title),
            "content":trellis_local::privacy::scrub(&content),
            "excerpt":trellis_local::privacy::scrub(&rollout_summary),
            "layer":"长期记忆"
        });
        debit(&mut budget, &doc)?;
        docs.push(doc);
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_memory_is_scoped_and_read_only() -> Result<()> {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(root.join("memory"))?;
        for name in ["USER.md", "private.md", "memory/tip.md"] {
            std::fs::write(root.join(name), "# Example")?;
        }
        let files = myagents_memory_files(&root, &mut 0);
        assert_eq!(files.len(), 2);
        assert!(!files.contains(&root.join("private.md")));
        let path = root.join("memories_1.sqlite");
        rusqlite::Connection::open(&path)?.execute_batch("CREATE TABLE stage1_outputs(thread_id,raw_memory,rollout_summary,rollout_slug); INSERT INTO stage1_outputs VALUES('s','note','summary','title');")?;
        let before = std::fs::read(&path)?;
        let mut docs = vec![];
        sqlite(&path, &mut docs)?;
        assert_eq!(docs[0]["session"], "s");
        assert_eq!(docs[0]["content"], "note");
        assert_eq!(before, std::fs::read(&path)?);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
