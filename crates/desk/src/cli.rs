//! Read-only client integrations. Cache only bounded display data, never raw transcripts.
use crate::{myagents::regular_path, Extracted, Session};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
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
            let claude = root("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
            let gemini = root("GEMINI_CLI_HOME")
                .unwrap_or_else(|| home.clone())
                .join(".gemini");
            let opencode = root("XDG_CONFIG_HOME")
                .unwrap_or_else(|| home.join(".config"))
                .join("opencode");
            result.docs = memory(&claude, &gemini, &opencode);
        }
        result.docs.extend(crate::workbuddy::memory());
        result.docs.extend(crate::doubao::memory());
        self.0 = Some((Instant::now(), result.clone()));
        result
    }
}

pub(crate) fn directory(path: &Path) -> bool {
    use std::path::Component;
    #[cfg(windows)]
    if let Some(Component::Prefix(p)) = path.components().next() {
        use std::path::Prefix;
        if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
            return false;
        }
    }
    path.is_absolute()
        && !path.components().any(|c| c == Component::ParentDir)
        && path
            .ancestors()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .all(|p| regular_path(p, true))
}

// Only dedicated memory Markdown files and the three documented global
// context files. Never follow @imports, cwd values or paths inside messages.
fn memory(claude: &Path, gemini: &Path, opencode: &Path) -> Vec<Value> {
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
    let projects = claude.join("projects");
    if !directory(&projects) {
        return docs;
    }
    let mut paths = Vec::new();
    for project in fs::read_dir(projects)
        .into_iter()
        .flatten()
        .take(256)
        .flatten()
    {
        let folder = project.path().join("memory");
        if !directory(&folder) {
            continue;
        }
        for entry in fs::read_dir(folder)
            .into_iter()
            .flatten()
            .take(128)
            .flatten()
        {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "md") && regular_path(&path, false) {
                if let Ok(time) = entry.metadata().and_then(|m| m.modified()) {
                    paths.push((time, path));
                }
            }
        }
        if paths.len() >= 1024 {
            break;
        }
    }
    paths.sort_unstable_by(|a, b| b.cmp(a));
    docs.extend(
        paths
            .iter()
            .take(64)
            .filter_map(|(_, path)| read_doc("claude-code", path, "项目记忆")),
    );
    docs
}

pub(crate) fn read_doc(agent: &str, path: &Path, layer: &str) -> Option<Value> {
    const MAX: u64 = 64 * 1024;
    if !regular_path(path, false) {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX {
        return None;
    }
    let mut content = String::new();
    file.take(MAX + 1).read_to_string(&mut content).ok()?;
    let file_name = path.file_name()?.to_str()?;
    if content.len() as u64 > MAX
        || content.trim().is_empty()
        || content.contains('\0')
        || !crate::extract::safe_text(file_name)
        || !crate::extract::safe_text(&content)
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
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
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
        "id":format!("cli:{agent}:{:016x}", hash.finish()), "source_id":agent,
        "title":heading.chars().take(96).collect::<String>(), "content":content,
        "kind":"feed", "workspace":workspace, "layer":layer, "rel_path":file_name,
        "captured_at":captured,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let files: usize = sessions.iter().take(12).map(|s| {
                if id == "workbuddy" {
                    crate::workbuddy::artifacts(&s.id).len()
                } else {
                    crate::doubao::artifacts(&s.id).len()
                }
            }).sum();
            assert!(tasks.iter().all(|t| t.agent == id && sessions.iter().any(|s| s.id == t.session)));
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
        );
        assert_eq!(docs.len(), 3);
        assert!(docs.iter().any(|d| d["title"] == "项目备忘"));
        assert!(docs
            .iter()
            .all(|d| is_native(d["source_id"].as_str().unwrap())));
        fs::remove_dir_all(tmp).unwrap();
    }
}
