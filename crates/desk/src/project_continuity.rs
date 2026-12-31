//! Evidence of one handoff between two sessions. Only native, paired receipts
//! reach this module. Raw requests, file names and note bodies stay in adapters.
use crate::{
    artifacts::published_file, identity::hint, project_scope::folder, project_scope::Evidence,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

const MINUTE: i64 = 60_000;
const WEEK: i64 = 7 * 24 * 60 * MINUTE;
const LIMIT: usize = 192;

// The same path or version has the same key only in this running desktop.
fn key(domain: &str, s: &str) -> String {
    static SALT: LazyLock<uuid::Uuid> = LazyLock::new(uuid::Uuid::new_v4);
    format!(
        "{:x}",
        Sha256::new()
            .chain_update(SALT.as_bytes())
            .chain_update(domain)
            .chain_update([0])
            .chain_update(s.as_bytes())
            .finalize()
    )
}

pub(crate) fn note(path: &str) -> bool {
    path.rsplit(['/', '\\']).next().is_some_and(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "memory.md" | "handoff.md" | "交接.md"
        )
    })
}

pub(crate) fn version(text: &str) -> Option<String> {
    if text.len() > 65536 || text.contains('\0') {
        return None;
    }
    let normalized = text.replace("\r\n", "\n");
    let body = normalized.strip_suffix('\n').unwrap_or(&normalized);
    (body.trim().len() >= 64).then(|| key("note", body))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Trace {
    first: i64,
    last: i64,
    resume: i64,
    handoff: i64,
    blocked: bool,
    started: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    refs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<File>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct File {
    at: i64,
    path: String,
    folder: Option<String>,
    write: bool,
    note: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
}

fn normalize(raw: &str) -> Option<String> {
    let path = published_file(raw)?;
    Some(if path.starts_with('/') {
        path
    } else {
        path.replace('\\', "/").to_lowercase()
    })
}

fn work_file(path: &str) -> bool {
    // A tool, shared runtime, scratch space or set of instructions routinely
    // appears in unrelated sessions. Never use that overlap to transfer work.
    let Some((dir, name)) = path.rsplit_once('/') else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    if name.starts_with('.')
        || matches!(
            name.as_str(),
            "agents.md"
                | "claude.md"
                | "skill.md"
                | "gemini.md"
                | "settings.json"
                | "config.json"
                | "package-lock.json"
                | "cargo.lock"
        )
        || !name.contains('.')
        || name.ends_with(".log")
        || name.ends_with(".tmp")
    {
        return false;
    }
    !dir.split('/').any(|s| {
        s.starts_with('.')
            || matches!(
                s.to_ascii_lowercase().as_str(),
                "skills"
                    | "memory"
                    | "logs"
                    | "temp"
                    | "tmp"
                    | "node_modules"
                    | "target"
                    | "cache"
                    | "dist"
                    | "build"
                    | "appdata"
                    | "windows"
                    | "downloads"
                    | "attachments"
                    | "backups"
                    | "backup"
                    | "output"
                    | "outputs"
                    | "下载"
                    | "备份"
                    | "附件"
                    | "临时"
                    | "输出"
            )
    })
}

fn request_ids(text: &str) -> Vec<String> {
    if !text.contains("会话") && !text.to_ascii_lowercase().contains("session") {
        return vec![];
    }
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter_map(|s| {
            let raw = s.strip_prefix("session-").unwrap_or(s);
            if raw.len() != 36 || uuid::Uuid::try_parse(raw).is_err() {
                return None;
            }
            Some(key("id", &s.to_ascii_lowercase()))
        })
        .take(3)
        .collect()
}

impl Trace {
    pub(crate) fn empty(&self) -> bool {
        self.first == 0 && self.files.is_empty() && self.refs.is_empty()
    }

    pub(crate) fn user(&mut self, text: &str, at: i64) {
        let t = text.trim();
        if t.is_empty() || t.starts_with(['<', '[', '{', '#', '>']) || at <= 0 {
            return;
        }
        if self.first == 0 {
            self.first = at
        }
        if at < self.last {
            self.blocked = true;
        }
        self.last = self.last.max(at);
        self.handoff = 0;
        if t.len() > 1024
            || !trellis_local::privacy::safe_text(t)
            || t.contains(['\n', '\r', '\u{60}'])
        {
            self.started = true;
            return;
        }
        for id in request_ids(t) {
            if self.refs.len() < 3 && !self.refs.contains(&id) {
                self.refs.push(id);
            }
        }
        // Empty launcher placeholders do not own the next real user turn.
        if t.chars().count() == 1 && t.chars().all(|c| c.is_ascii_digit()) {
            return;
        }
        let opening = !self.started;
        self.started = true;
        let t = t.replace(' ', "");
        let any = |terms: &[&str]| terms.iter().any(|p| t.contains(p));
        if any(&[
            "不要继续",
            "不用继续",
            "不继续",
            "取消接续",
            "停止",
            "换个项目",
            "另一个项目",
            "改做",
            "换个任务",
            "从头开始",
            "重新开始",
            "新任务",
            "不是上个",
            "别继续",
            "取消",
            "不用了",
            "先停",
            "别做",
            "不做了",
            "不是这个",
            "不要做",
        ]) {
            self.blocked = true;
            return;
        }
        if t.len() > 320
            || t.contains(['?', '？', '「', '」', '"', '“', '”'])
            || any(&[
                "例如",
                "参考",
                "举例",
                "示例",
                "引用",
                "历史记录",
                "为什么",
                "怎么",
                "故障",
                "报错",
                "卡住",
                "诊断",
                "不要",
                "不再",
                "不能",
                "无法",
                "别人",
                "他说",
                "找回",
                "找一下",
                "查看记录",
            ])
        {
            return;
        }
        let t = t.strip_prefix("请").unwrap_or(&t);
        let t = t.strip_prefix("帮我").unwrap_or(t);
        if opening
            && [
                "继续上个会话",
                "继续上一个会话",
                "继续上一段会话",
                "接着上个会话",
                "接着上一个会话",
                "接着上次",
                "继续上次",
                "延续上个会话",
                "继续之前的工作",
                "继续之前的任务",
                "继续上次的工作",
                "继续上一轮",
                "接着之前",
                "接手上个会话",
                "继续上个对话",
                "继续上一个对话",
                "继续上一段对话",
            ]
            .iter()
            .any(|prefix| t.starts_with(prefix))
        {
            self.resume = at;
        }
        if any(&[
            "新开会话",
            "新开一个会话",
            "新会话",
            "下个会话",
            "下一个会话",
            "新对话",
            "下次继续",
            "换个会话",
            "开新会话",
        ]) && any(&[
            "保存记忆",
            "更新记忆",
            "写入记忆",
            "记录进度",
            "保存进度",
            "写交接",
            "更新交接",
            "保存交接",
            "整理交接",
            "交接文档",
            "交接文件",
            "生成交接",
        ]) {
            self.handoff = at;
        }
    }

    pub(crate) fn file(&mut self, raw: &str, write: bool, at: i64, version: Option<String>) {
        if at <= 0 || self.first == 0 || at < self.first {
            if write {
                self.blocked = true
            }
            return;
        }
        self.last = self.last.max(at);
        let Some(file) = normalize(raw) else { return };
        let is_note = note(&file);
        if !is_note && !work_file(&file) {
            return;
        }
        if self.files.len() >= LIMIT {
            self.blocked = true;
            return;
        }
        let parent = file
            .rsplit_once('/')
            .and_then(|(dir, _)| folder(dir))
            .map(|d| hint(&["folder", &d]));
        self.files.push(File {
            at,
            path: key("file", &file),
            folder: parent,
            write,
            note: is_note,
            version: if is_note { version } else { None },
        });
    }
}

fn recent(t: i64, since: i64, window: i64) -> bool {
    since > 0 && t > since && t - since <= window
}

// A directory match only selects a bounded peer for verification. It does
// not count as evidence that a session actually worked on the same artifact.
pub(crate) fn needs_peer(
    e: &Evidence,
    workspace: &str,
    session_id: &str,
    updated_at: &str,
) -> bool {
    let t = &e.trace;
    if t.blocked || t.resume == 0 {
        return false;
    }
    let at = chrono::DateTime::parse_from_rfc3339(updated_at).map_or(0, |d| d.timestamp_millis());
    if !recent(t.resume, at, WEEK) {
        return false;
    }
    if !t.refs.is_empty() {
        return t
            .refs
            .contains(&key("id", &session_id.to_ascii_lowercase()));
    }
    let Some(dir) = folder(workspace) else {
        return false;
    };
    let folder = hint(&["folder", &dir]);
    t.files
        .iter()
        .any(|f| f.at >= t.resume && f.folder.as_ref() == Some(&folder))
}
