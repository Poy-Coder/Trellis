//! Evidence of one handoff between two sessions. Only native, paired receipts
//! reach this module. Raw requests, file names and note bodies stay in adapters.
use crate::{
    artifacts::published_file, follow::folder, identity::hint, project_scope::Evidence,
    records::field,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    Reference,
    Handoff,
    SameFiles,
}

pub(crate) struct Peer<'a> {
    pub(crate) index: usize,
    pub(crate) row: &'a Value,
    pub(crate) root: Option<&'a str>,
    pub(crate) target: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) before: usize,
    pub(crate) after: usize,
    pub(crate) reason: Reason,
}

fn trace(peer: &Peer<'_>) -> Trace {
    peer.row
        .get("project_evidence")
        .and_then(|e| e.get("trace"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn project_action(t: &Trace, root: &str) -> bool {
    t.files
        .iter()
        .any(|f| !f.note && f.at >= t.handoff && f.folder.as_deref() == Some(root))
}

// One hop only. Build the writer map from memberships established *before*
// this pass. Unassigned writers can veto a match but can never propagate it.
pub(crate) fn find(peers: &[Peer<'_>]) -> Vec<Link> {
    let traces: Vec<_> = peers.iter().map(trace).collect();
    let mut ids = HashMap::new();
    let mut writers: HashMap<&str, Vec<(usize, &File)>> = HashMap::new();
    for (i, (p, t)) in peers.iter().zip(&traces).enumerate() {
        let row = p.row;
        let id = key("id", &field(row, "id").to_ascii_lowercase());
        ids.entry((field(row, "agent"), id))
            .and_modify(|v| *v = None)
            .or_insert(Some(i));
        for f in t.files.iter().filter(|f| f.write) {
            writers.entry(&f.path).or_default().push((i, f));
        }
    }
    let mut out = Vec::new();
    for (i, (p, t)) in peers
        .iter()
        .zip(&traces)
        .enumerate()
        .filter(|(_, (p, _))| p.target)
    {
        let agent = field(p.row, "agent");
        let mut references = Vec::new();
        for id in &t.refs {
            if let Some(Some(j)) = ids.get(&(agent, id.clone())) {
                if *j != i {
                    references.push(Link {
                        before: peers[*j].index,
                        after: p.index,
                        reason: Reason::Reference,
                    });
                }
            }
        }
        let mut matches: HashMap<usize, HashSet<&str>> = HashMap::new();
        let mut handoffs = HashSet::new();
        let mut ambiguous = false;
        if t.resume > 0 && !t.blocked && t.refs.len() == references.len() && references.len() <= 1 {
            for f in t.files.iter().filter(|f| f.at >= t.resume) {
                let Some(prior) = writers.get(f.path.as_str()) else {
                    continue;
                };
                let window = if f.note { 30 * MINUTE } else { WEEK };
                for &(j, earlier) in prior {
                    if i == j || !recent(t.resume, earlier.at, window) {
                        continue;
                    }
                    let other = &peers[j];
                    let src = &traces[j];
                    if f.note {
                        if f.write
                            || f.version.is_none()
                            || f.version != earlier.version
                            || !recent(f.at, earlier.at, window)
                            || t.files.iter().any(|read| {
                                read.note
                                    && read.at >= t.resume
                                    && (read.path != f.path || read.version != f.version)
                            })
                        {
                            continue;
                        }
                        if src.handoff == 0
                            || earlier.at < src.handoff
                            || field(other.row, "agent") != agent
                            || normalize(field(p.row, "workspace")).is_none()
                            || normalize(field(p.row, "workspace"))
                                != normalize(field(other.row, "workspace"))
                        {
                            continue;
                        }
                        // The same version cannot bridge a later intervening write.
                        if prior.iter().any(|&(n, v)| {
                            v.at >= earlier.at && v.at <= f.at && (n != j || v.at > earlier.at)
                        }) {
                            ambiguous = true;
                            continue;
                        }
                    }
                    let Some(root) = other.root else {
                        ambiguous = true;
                        continue;
                    };
                    if src.blocked
                        || src.first <= 0
                        || src.last >= t.resume
                        || src.first >= earlier.at
                        || references.first().is_some_and(|r| r.before != other.index)
                    {
                        ambiguous = true;
                        continue;
                    }
                    if f.note {
                        if project_action(src, root) {
                            handoffs.insert(j);
                        }
                    } else if f.folder.as_deref() == Some(root) && recent(f.at, earlier.at, WEEK) {
                        matches.entry(j).or_default().insert(&f.path);
                    }
                }
            }
        }
        let candidates: HashSet<_> = matches
            .keys()
            .copied()
            .chain(handoffs.iter().copied())
            .collect();
        if !ambiguous && candidates.len() == 1 {
            let j = *candidates.iter().next().unwrap();
            let root = peers[j].root;
            // Do not absorb a session that writes in another project, or
            // one with unaccounted-for changes (e.g. an agent configuration).
            let written = t.files.iter().filter(|f| f.write).collect::<Vec<_>>();
            let writes = p.row["project_evidence"]["writes"].as_u64().unwrap_or(0) as usize;
            let safe = writes == written.len()
                && written
                    .iter()
                    .all(|f| !f.note && f.at >= t.resume && f.folder.as_deref() == root);
            let why = if handoffs.contains(&j) {
                Some(Reason::Handoff)
            } else if matches.get(&j).is_some_and(|shared| {
                shared.len() >= 2 && written.iter().any(|f| shared.contains(f.path.as_str()))
            }) {
                Some(Reason::SameFiles)
            } else {
                None
            };
            if let Some(reason) = why.filter(|_| safe) {
                out.push(Link {
                    before: peers[j].index,
                    after: p.index,
                    reason,
                });
                continue;
            }
        }
        out.extend(references);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_scope::Activity;
    use serde_json::json;
    const NOTE: &str = "D:/dsh/MEMORY.md";
    const A: &str = "D:/projects/Lily/pricing.xlsx";
    const B: &str = "D:/projects/Lily/field-notes.md";
    const PREV: &str = "session-10101010-1111-4222-8333-444444444444";
    const DOC: &str =
        "交接说明\n本轮已完成分类和核对样本。继续整理结果前需要校对货币单位和旧表的格式。";
    fn prepare(user: &str) -> Activity {
        let mut a = Activity::default();
        a.user_at(user, 1000);
        a.file_at(A, true, 1, 2000, None);
        a.file_at(B, true, 1, 3000, None);
        a.file_at(NOTE, true, 1, 4000, version(DOC));
        a
    }
    fn fixture(src: Activity, dst: Activity) -> Vec<Value> {
        vec![
            json!({"agent":"dsh","id":PREV,"workspace":"D:/dsh","project_evidence":src.finish()}),
            json!({"agent":"dsh","id":"later","workspace":"d:\\DSH","project_evidence":dst.finish()}),
        ]
    }
    fn result(rows: &[Value]) -> Vec<Reason> {
        let root = hint(&["folder", "d:/projects/lily"]);
        let peers = rows
            .iter()
            .enumerate()
            .map(|(index, row)| Peer {
                index,
                row,
                target: index == 1,
                root: (index != 1).then_some(root.as_str()),
            })
            .collect::<Vec<_>>();
        find(&peers).into_iter().map(|l| l.reason).collect()
    }
    fn receiver(text: &str, at: i64) -> Activity {
        let mut a = Activity::default();
        a.user_at("1", 900);
        a.user_at(text, at);
        a.file_at(
            NOTE,
            false,
            2,
            at + 100,
            version(&DOC.replace('\n', "\r\n")),
        );
        a
    }
    #[test]
    fn note_requires_matching_complete_version_both_requests_and_time_order() {
        let source = || prepare("保存进度，我会新开会话");
        let dest = || receiver("继续上个会话的工作", 8000);
        let baseline = fixture(source(), dest());
        assert_eq!(result(&baseline), [Reason::Handoff]);
        for text in [
            "继续",
            "参考上个会话",
            "不要继续上个会话",
            "继续上个会话？",
            "继续上个会话的故障诊断",
            "请按下面操作\n继续上个会话",
        ] {
            assert!(result(&fixture(source(), receiver(text, 8000))).is_empty());
        }
        for at in [3900, 4000, 4000 + 31 * MINUTE] {
            assert!(result(&fixture(source(), receiver("继续上个会话", at))).is_empty());
        }
        assert!(result(&fixture(prepare("帮我查一下记忆"), dest())).is_empty());
        for (path, value) in [
            (
                "/1/project_evidence/trace/files/0/version",
                json!(version(&format!("{DOC}！"))),
            ),
            ("/1/project_evidence/trace/files/0/version", Value::Null),
            ("/1/project_evidence/trace/files/0/path", json!("other")),
            ("/1/workspace", json!("D:/other")),
        ] {
            let mut changed = json!(baseline);
            *changed.pointer_mut(path).unwrap() = value;
            assert!(result(changed.as_array().unwrap()).is_empty());
        }
        let mut inconsistent = dest();
        inconsistent.file_at(NOTE, false, 2, 8400, version(&format!("{DOC} changed")));
        assert!(result(&fixture(source(), inconsistent)).is_empty());
        let mut different = dest();
        different.user_at("换个项目", 9000);
        assert!(result(&fixture(source(), different)).is_empty());
        let mut intervening = baseline.clone();
        let mut edit = Activity::default();
        edit.user_at("修改说明", 5000);
        edit.file_at(NOTE, true, 1, 6000, None);
        intervening.push(json!({"agent":"dsh","id":"other","project_evidence":edit.finish()}));
        assert!(result(&intervening).is_empty());
        let data = baseline[0]["project_evidence"].to_string();
        for private in [
            DOC,
            "货币",
            "保存进度",
            "MEMORY.md",
            "pricing",
            "Lily",
            "projects",
        ] {
            assert!(!data.contains(private));
        }
    }

    #[test]
    fn identical_project_files_need_an_explicit_request_and_a_new_edit() {
        let source = || prepare("整理报告");
        let dest = |text: &str, edit: bool| {
            let mut a = Activity::default();
            a.user_at(text, 6000);
            a.file_at(B, false, 1, 6200, None);
            a.file_at("d:\\PROJECTS\\lily\\pricing.xlsx", edit, 1, 6400, None);
            a
        };
        let yes = || dest("请继续上次的工作", true);
        let rows = fixture(source(), yes());
        assert_eq!(result(&rows), [Reason::SameFiles]);
        assert!(result(&fixture(source(), dest("参考资料", true))).is_empty());
        assert!(result(&fixture(source(), dest("继续上次的工作", false))).is_empty());
        let mut a = yes();
        a.file_at("D:/projects/Other/file.txt", true, 1, 6600, None);
        assert!(result(&fixture(source(), a)).is_empty());
        let mut duplicate = rows.clone();
        duplicate.push(rows[0].clone());
        duplicate[2]["id"] = json!("another");
        assert!(result(&duplicate).is_empty());
        for f in [
            "D:/tmp/file.txt",
            "D:/shared/AGENTS.md",
            "D:/shared/.claude/settings.json",
            "D:/tools/skills/demo/app.py",
            "D:/data/logs/out.log",
        ] {
            assert!(!work_file(f));
        }
    }

    #[test]
    fn a_quoted_conversation_id_is_a_reference_not_project_membership() {
        let mut a = Activity::default();
        a.user_at(&format!("{PREV} 这个会话卡住了"), 5000);
        let mut rows = fixture(prepare("原始请求"), a);
        assert_eq!(result(&rows), [Reason::Reference]);
        assert!(!rows[1]["project_evidence"].to_string().contains(PREV));
        rows[1]["agent"] = json!("myagents");
        assert!(result(&rows).is_empty());
    }
}
