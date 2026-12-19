//! Read-only client integrations. Cache only bounded display data, never raw transcripts.
use crate::{myagents::regular_path, Extracted, Session};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use std::{
    env,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type Reader = fn() -> anyhow::Result<(Vec<Session>, Vec<Extracted>)>;
pub const CLIENTS: [(&str, &str, Reader); 5] = [
    ("claude-code", "Claude Code", crate::claude::scan),
    ("gemini-cli", "Gemini CLI", crate::gemini::scan),
    ("opencode", "OpenCode", crate::opencode::scan),
    ("workbuddy", "WorkBuddy", crate::workbuddy::scan),
    ("doubao", "豆包工作", crate::doubao::scan),
];

pub fn is_native(id: &str) -> bool {
    CLIENTS.iter().any(|c| c.0 == id)
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub sessions: Vec<Session>,
    pub tasks: Vec<Extracted>,
    pub docs: Vec<Value>,
    pub errors: Vec<Value>,
}

#[derive(Default)]
pub struct Cache(Option<(Instant, Snapshot)>);

impl Cache {
    pub fn read(&mut self) -> Snapshot {
        // Several local UI operations can fetch the same state in one poll.
        if let Some((at, cached)) = &self.0 {
            if at.elapsed() < Duration::from_secs(12) {
                return cached.clone();
            }
        }
        let mut result = Snapshot::default();
        for (id, _, read) in CLIENTS {
            match read() {
                Ok((mut sessions, mut tasks)) => {
                    result.sessions.append(&mut sessions);
                    result.tasks.append(&mut tasks);
                }
                Err(e) => result.errors.push(json!({"id":id,"error":e.to_string()})),
            }
        }
        if let Some(home) = env::home_dir() {
            let root = |key: &str| {
                env::var_os(key)
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
            };
            let claude = claude_home().unwrap_or_else(|| home.join(".claude"));
            let gemini = root("GEMINI_CLI_HOME")
                .unwrap_or_else(|| home.clone())
                .join(".gemini");
            let opencode = root("XDG_CONFIG_HOME")
                .unwrap_or_else(|| home.join(".config"))
                .join("opencode");
            result.docs = memory(&claude, &gemini, &opencode, &mut result.errors);
        }
        result.docs.extend(crate::workbuddy::memory());
        result.docs.extend(crate::doubao::memory());
        self.0 = Some((Instant::now(), result.clone()));
        result
    }
}

pub(crate) fn claude_home() -> Option<PathBuf> {
    env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join(".claude")))
}

// Both clients store one JSONL per session under projects/<project>.
// Their ID allowlists and rules for choosing the latest copy differ.
pub(crate) fn project_transcripts(
    root: &Path,
    valid: fn(&str) -> bool,
) -> anyhow::Result<Vec<(std::time::SystemTime, String, PathBuf)>> {
    let mut files = vec![];
    if !trellis_local::storage::directory(root)? {
        return Ok(files);
    }
    let mut remaining = 8192;
    for project in std::fs::read_dir(root)?.take(1024).flatten() {
        if remaining == 0 {
            break;
        }
        if !regular_path(&project.path(), true) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(project.path()) else {
            continue;
        };
        for entry in entries.take(remaining).flatten() {
            remaining -= 1;
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_suffix(".jsonl"))
            else {
                continue;
            };
            if !valid(id) || !regular_path(&path, false) {
                continue;
            }
            if let Ok(at) = entry.metadata().and_then(|m| m.modified()) {
                files.push((at, id.to_owned(), path));
            }
        }
    }
    Ok(files)
}

pub(crate) fn directory(path: &Path) -> bool {
    trellis_local::storage::directory(path).unwrap_or(false)
}

// Only dedicated memory Markdown files and the three documented global
// context files. Never follow @imports, cwd values or paths inside messages.
#[derive(Default, serde::Deserialize, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeSettings {
    auto_memory_directory: Option<String>,
    auto_memory_enabled: Option<bool>,
}

fn custom_folder(setting: &str) -> Option<PathBuf> {
    let folder = if let Some(rest) = setting.strip_prefix("~/") {
        let rel = Path::new(rest);
        if rel
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return None;
        }
        env::home_dir()?.join(rel)
    } else {
        PathBuf::from(setting)
    };
    if folder.parent().is_none() || env::home_dir().as_ref() == Some(&folder) || !directory(&folder)
    {
        return None;
    }
    Some(folder)
}

fn memory(claude: &Path, gemini: &Path, opencode: &Path, errors: &mut Vec<Value>) -> Vec<Value> {
    let mut docs = Vec::new();
    for (agent, root, file) in [
        ("claude-code", claude, "CLAUDE.md"),
        ("gemini-cli", gemini, "GEMINI.md"),
        ("opencode", opencode, "AGENTS.md"),
    ] {
        if directory(root) {
            if let Some(doc) = read_doc(agent, &root.join(file), "全局指令") {
                docs.push(doc);
            }
        }
    }
    if !directory(claude) {
        return docs;
    }
    let config = claude.join("settings.json");
    let settings = if regular_path(&config, false) {
        crate::file_cache::read(&config, "claude-settings", (), || {
            let bytes = trellis_local::storage::read_limited(&config, 1024 * 1024).ok()?;
            serde_json::from_slice::<ClaudeSettings>(
                bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes),
            )
            .ok()
        })
        .unwrap_or_else(|| {
            errors.push(
                json!({"id":"claude-code","error":"无法读取用户记忆目录设置，已保留默认项目目录"}),
            );
            ClaudeSettings::default()
        })
    } else {
        ClaudeSettings::default()
    };
    if settings.auto_memory_enabled == Some(false) {
        return docs;
    }
    let mut missed = 0;
    let mut folders = Vec::new();
    if let Some(configured) = settings.auto_memory_directory {
        if let Some(folder) = custom_folder(&configured) {
            folders.push((folder, "自定义记忆"));
        } else {
            errors.push(json!({"id":"claude-code","error":"无法读取自定义记忆目录，请在用户设置中指定实际的本机目录"}));
        }
    } else {
        for project in trellis_local::storage::entries(&claude.join("projects"), 256, &mut missed) {
            if regular_path(&project.path(), true) {
                folders.push((project.path().join("memory"), "项目记忆"))
            }
        }
    }
    let mut paths = Vec::new();
    for (folder, layer) in folders {
        for entry in trellis_local::storage::entries(&folder, 128, &mut missed) {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
                && regular_path(&path, false)
            {
                if let Ok(time) = entry.metadata().and_then(|m| m.modified()) {
                    paths.push((time, path, layer));
                }
            }
        }
        if paths.len() >= 1024 {
            break;
        }
    }
    paths.sort_unstable_by(|a, b| b.cmp(a));
    for (_, path, layer) in paths.iter().take(64) {
        if let Some(doc) = read_doc("claude-code", path, layer) {
            docs.push(doc)
        } else {
            missed += 1
        }
    }
    if missed > 0 {
        errors.push(json!({"id":"claude-code","error":format!("有 {missed} 处记忆来源无法读取或超过上限，已继续处理其他记录")}));
    }
    docs
}

pub(crate) fn read_doc(agent: &str, path: &Path, layer: &str) -> Option<Value> {
    crate::file_cache::read(path, "memory-preview", (agent, layer), || {
        read_markdown(agent, path, layer)
    })
}
fn read_markdown(agent: &str, path: &Path, layer: &str) -> Option<Value> {
    const MAX: u64 = 64 * 1024;
    if !regular_path(path, false) {
        return None;
    }
    let file = trellis_local::storage::open_regular(path).ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() > MAX {
        return None;
    }
    let mut raw = String::new();
    file.take(MAX + 1).read_to_string(&mut raw).ok()?;
    if raw.len() as u64 > MAX {
        return None;
    }
    let content = trellis_local::privacy::scrub(&raw);
    let file_name = path.file_name()?.to_str()?;
    if content.len() as u64 > MAX
        || content.trim().is_empty()
        || content.contains('\0')
        || !crate::extract::safe_text(file_name)
    {
        return None;
    }
    let captured =
        DateTime::<Utc>::from(meta.modified().ok()?).to_rfc3339_opts(SecondsFormat::Millis, true);
    let heading = content
        .lines()
        .find_map(|line| line.trim().strip_prefix("# "))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(file_name);
    let workspace = if layer == "项目记忆" {
        let project = path.parent()?.parent()?.file_name()?.to_str()?;
        if !crate::extract::safe_text(project) {
            return None;
        }
        format!("项目记忆 · {project}")
    } else {
        layer.to_string()
    };
    Some(json!({
        "id":format!("cli:{agent}:{:016x}", crate::identity::text(&path.to_string_lossy())), "source_id":agent,
        "title":heading.chars().take(96).collect::<String>(), "content":content,
        "kind":"feed", "workspace":workspace, "layer":layer, "rel_path":file_name,
        "captured_at":captured,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    /// Optional on-device diagnostic. Never print titles, paths, account IDs,
    /// message text or memory contents, even if a source is unreadable.
    #[test]
    #[ignore = "explicit opt-in to scan the current user's local work clients"]
    fn local_office_counts() {
        for (id, _, scan) in CLIENTS {
            if !matches!(id, "workbuddy" | "doubao") {
                continue;
            }
            let start = Instant::now();
            let (sessions, tasks) = scan().expect("work client scan failed");
            let memory = if id == "workbuddy" {
                crate::workbuddy::memory()
            } else {
                crate::doubao::memory()
            };
            let elapsed = start.elapsed();
            let files: usize = sessions
                .iter()
                .take(12)
                .map(|s| {
                    if id == "workbuddy" {
                        crate::workbuddy::artifacts(&s.id).len()
                    } else {
                        crate::doubao::artifacts(&s.id).len()
                    }
                })
                .sum();
            assert!(tasks
                .iter()
                .all(|t| t.agent == id && sessions.iter().any(|s| s.id == t.session)));
            println!("{id}: {} sessions, {} requests, {} list items, {} memories, {} recent file references, scan {:?}",
                sessions.len(), tasks.iter().filter(|t| t.topic_order > 0).count(),
                tasks.iter().filter(|t| !t.status.is_empty()).count(), memory.len(), files, elapsed);
        }
    }

    #[test]
    fn memory_is_limited_to_known_roots_and_plain_markdown() {
        let tmp = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let claude = tmp.join("claude");
        let gemini = tmp.join("gemini");
        let opencode = tmp.join("opencode");
        let dir = claude.join("projects/p/memory");
        for folder in [&dir, &gemini, &opencode] {
            fs::create_dir_all(folder).unwrap();
        }
        let root = tmp.canonicalize().unwrap();
        fs::write(dir.join("MEMORY.md"), "# 项目备忘\n每周复盘").unwrap();
        fs::write(dir.join("large.md"), "x".repeat(65537)).unwrap();
        fs::write(dir.join("private.md"), "password=fixture").unwrap();
        fs::write(claude.join("other.md"), "outside").unwrap();
        fs::write(gemini.join("GEMINI.md"), "交付周报").unwrap();
        fs::write(opencode.join("AGENTS.md"), "发布前请验证").unwrap();
        let docs = memory(
            &root.join("claude"),
            &root.join("gemini"),
            &root.join("opencode"),
            &mut Vec::new(),
        );
        assert_eq!(docs.len(), 4);
        assert!(docs
            .iter()
            .any(|d| d["content"] == trellis_local::privacy::HIDDEN));
        assert!(!docs.iter().any(|d| d.to_string().contains("fixture")));
        assert!(docs.iter().any(|d| d["title"] == "项目备忘"));
        assert!(docs
            .iter()
            .all(|d| is_native(d["source_id"].as_str().unwrap())));
        let custom = root.join("dedicated");
        fs::create_dir(&custom).unwrap();
        fs::write(
            custom.join("MEMORY.md"),
            "# 自定义备忘\n第二行\n密码=example\n第三行",
        )
        .unwrap();
        fs::write(
            claude.join("settings.json"),
            json!({"autoMemoryDirectory":custom}).to_string(),
        )
        .unwrap();
        let mut errors = Vec::new();
        let docs = memory(&root.join("claude"), &gemini, &opencode, &mut errors);
        assert!(errors.is_empty());
        let text = docs.iter().find(|d| d["title"] == "自定义备忘").unwrap()["content"]
            .as_str()
            .unwrap();
        assert!(text.contains("第三行") && !text.contains("example"));
        assert!(!docs.iter().any(|d| d["title"] == "项目备忘"));
        fs::remove_dir_all(tmp).unwrap();
    }
}
