//! The index reads metadata only. A bounded local comparison can check
//! verified local documents by reference. No file contents leave this module.
use crate::records::{field, rows};
use crate::{discovery::private, public_text};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
};

#[path = "artifact_check.rs"]
mod check;
#[path = "artifact_compare.rs"]
pub(crate) mod compare;
pub(crate) use compare::similar_documents;
pub(crate) fn file_pick(f: &Value) -> Value {
    json!({"id":f["id"],"stamp":f["stamp"],"revision":f["document"]["revision"]})
}
#[path = "artifact_roots.rs"]
mod roots;
use sha2::{Digest, Sha256};
pub(crate) fn hash(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
pub(crate) fn thread(agent: &str, session: &str) -> String {
    if session.is_empty() || agent.is_empty() {
        String::new()
    } else {
        hash(json!([agent, session]))
    }
}
pub(crate) use trellis_local::privacy::order_field as shareable;
pub(crate) fn workspace_label(workspace: &str) -> &str {
    workspace
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|v| shareable(v, 64) && !v.ends_with(':'))
        .unwrap_or("本机项目")
}
const PATH_LIMIT: usize = 2048;
const FILE_LIMIT: usize = 8192;
const SOURCE_LIMIT: usize = 32;
const TEXT_LIMIT: usize = 16 * 1024 * 1024;
const FIELD_LIMIT: usize = 1024;

fn drive(s: &str) -> bool {
    matches!(s.as_bytes(), [d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic())
}

fn unix_root(s: &str) -> bool {
    s.starts_with('/') && !s.starts_with("//")
}

fn rooted(s: &str) -> bool {
    drive(s) || unix_root(s)
}

// A structured file entry has exactly one path. Do not split on punctuation
// or search its contents for additional file names as we do for prose.
pub(crate) fn published_file(raw: &str) -> Option<String> {
    if raw.len() > PATH_LIMIT || raw.chars().any(char::is_control) {
        return None;
    }
    let path = if let Some(tail) = raw.strip_prefix("file:///") {
        if tail.starts_with('/') || tail.contains(['#', '?', '\\']) {
            return None;
        }
        let decoded = decode(tail)?;
        if drive(&decoded) {
            decoded
        } else {
            format!("/{decoded}")
        }
    } else {
        raw.to_string()
    };
    if !rooted(&path) || !crate::extract::safe_text(&path) {
        return None;
    }
    resolve(&path, "", None)
}

fn decode(s: &str) -> Option<String> {
    let mut bytes = s.bytes();
    let mut out = Vec::with_capacity(s.len());
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

fn component(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name.contains([':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(c,
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && !matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !((base.starts_with("COM") || base.starts_with("LPT")) && base.chars().count() == 4)
        && !private(name)
}

// Keep the path syntax of the source. Only native paths pass the metadata
// check later, so a copied Windows reference cannot target a file on a Mac.
fn resolve(reference: &str, workspace: &str, demo: Option<&str>) -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Some(tail) = reference.strip_prefix("~/").filter(|s| !s.starts_with('/')) {
        if demo.is_some() {
            return None;
        }
        let home = std::env::home_dir()?;
        if !home.is_absolute() {
            return None;
        }
        return resolve(home.join(tail).to_str()?, "", None);
    }
    if unix_root(reference) || (unix_root(workspace) && !drive(reference)) {
        if reference.starts_with("//") || reference.contains('\\') || reference.starts_with('~') {
            return None;
        }
        let value = if unix_root(reference) {
            reference.to_owned()
        } else {
            let root = workspace.trim_end_matches('/');
            let tail = reference.strip_prefix("./").unwrap_or(reference);
            format!("{root}/{tail}")
        };
        if value.len() > PATH_LIMIT
            || value.contains('\\')
            || !value[1..].split('/').all(component)
            || demo.is_some_and(|base| {
                !unix_root(base) || !value.starts_with(&format!("{}/", base.trim_end_matches('/')))
            })
        {
            return None;
        }
        return Some(value);
    }
    let mut value = if drive(reference) && reference[2..].starts_with(r"\\") {
        reference.replace(r"\\", r"\")
    } else {
        reference.replace('/', r"\")
    };
    if !drive(&value) {
        if !drive(workspace) || value.starts_with('\\') {
            return None;
        }
        let root = workspace.trim_end_matches(['/', '\\']).replace('/', r"\");
        value = format!(r"{root}\{}", value.strip_prefix(r".\").unwrap_or(&value));
    }
    if value.len() > PATH_LIMIT || !value[3..].split('\\').all(component) {
        return None;
    }
    if let Some(root) = demo {
        let root = root.strip_prefix(r"\\?\").unwrap_or(root);
        let root = root.trim_end_matches(['/', '\\']).replace('/', r"\");
        if !value.starts_with(&format!(r"{root}\")) {
            return None;
        }
    }
    Some(value)
}

fn kind(name: &str) -> (&'static str, &'static str) {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "ods" | "odt" | "odp" | "pdf"
        | "rtf" | "md" | "txt" | "csv" | "tsv" | "html" | "htm" | "epub" | "png" | "jpg"
        | "jpeg" | "webp" | "svg" | "gif" | "bmp" | "psd" | "ai" | "wav" | "mp3" | "mp4"
        | "mov" | "webm" | "mkv" | "zip" | "7z" | "rar" | "pages" | "numbers" => {
            ("output", "文档、媒体或归档文件，请核对交付与留存需求。")
        }
        "ps1" | "psm1" | "py" | "pyw" | "sh" | "bat" | "cmd" | "js" | "jsx" | "cjs" | "mjs"
        | "ts" | "tsx" | "vbs" | "lua" | "rb" | "sql" | "ipynb" | "command" | "scpt" | "zsh" => {
            ("script", "脚本可能仍被任务使用，请核对依赖关系。")
        }
        "log" | "trace" => (
            "log",
            "日志扩展名，可能仍用于排错或审计，请先确认留存需求。",
        ),
        "tmp" | "temp" | "part" | "crdownload" => {
            ("temp", "临时或未完成下载的文件，请先确认没有程序在使用。")
        }
        _ if trellis_local::documents::extension(name).is_some() => {
            ("output", "文档或备份，请按版本核对用途。")
        }
        _ => ("other", "有明确的文件引用，用途尚未确定。"),
    }
}

// A reference may contain spaces, parentheses and Chinese text. Stop at
// the first complete extension, not at the first space in the directory.
fn reference(s: &str, linked: bool) -> Option<(String, &str)> {
    let s = s.trim().trim_start_matches(['(', '（']);
    let n = s.len().min(PATH_LIMIT);
    let prefix = s.get(..n).unwrap_or_else(|| &s[..s.floor_char_boundary(n)]);
    let lower = prefix.to_ascii_lowercase();
    let is_uri = lower.starts_with("file:///");
    let mut raw = if is_uri {
        let path = &s[7..];
        if drive(&path[1..]) {
            &path[1..]
        } else {
            path
        }
    } else if linked && s.starts_with('/') && drive(&s[1..]) {
        &s[1..]
    } else if lower.contains("://") || s.starts_with('\\') || s.starts_with("//") {
        return None;
    } else {
        s
    };
    if !rooted(raw) && !linked {
        // An embedded drive may follow prose, but never a device, URI
        // or network prefix. Do not salvage suffixes of rejected inputs.
        if let Some(i) = prefix
            .char_indices()
            .find_map(|(i, _)| drive(&prefix[i..]).then_some(i))
        {
            let lead = &prefix[..i];
            if lead.contains(['/', '\\'])
                || (lead.contains(':') && !lead.ends_with(": "))
                || lead.ends_with(|c: char| c.is_ascii_alphanumeric())
            {
                return None;
            }
            raw = &s[i..];
        } else if let Some((_, tail)) = raw.split_once(" ./").or_else(|| raw.split_once(r" .\")) {
            raw = tail;
        } else if let Some(i) = prefix.find('/').filter(|i| {
            let lead = &prefix[..*i];
            !lead.contains(['/', '\\'])
                && (!lead.contains(':') || lead.ends_with(": "))
                && (lead.ends_with(' ')
                    || (lead.ends_with(|c: char| !c.is_ascii())
                        && ["/Users/", "/Volumes/", "/private/"]
                            .iter()
                            .any(|p| prefix[*i..].starts_with(p))))
        }) {
            raw = &s[i..];
        } else if let Some((before, after)) = raw.split_once(' ') {
            if !before.contains(['/', '\\', '.']) && after.contains(['/', '\\']) {
                raw = after.trim_start();
            }
        }
    }
    if raw.starts_with('\\') || raw.starts_with("//") || raw.is_empty() {
        return None;
    }
    let end = raw
        .match_indices('.')
        .take_while(|(i, _)| *i < PATH_LIMIT)
        .find_map(|(i, _)| {
            let rest = &raw[i + 1..];
            let len = rest
                .bytes()
                .take(13)
                .take_while(|b| b.is_ascii_alphanumeric())
                .count();
            let ext = &rest[..len];
            let suffix = &rest[len..];
            if i == 0 || !(1..=12).contains(&len) || !ext.bytes().any(|b| b.is_ascii_alphabetic()) {
                return None;
            }
            let boundary = suffix.is_empty()
                || suffix.starts_with(char::is_whitespace)
                || suffix.starts_with([')', '）', '。', '，', '；', ',', ';', '!', '！', '、'])
                || suffix == "."
                || suffix.starts_with("#L")
                || suffix
                    .strip_prefix(':')
                    .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()));
            boundary.then_some(i + 1 + len)
        })?;
    if end > PATH_LIMIT {
        return None;
    }
    let (raw, tail) = raw.split_at(end);
    let value = if is_uri || linked {
        decode(raw)?
    } else {
        raw.to_owned()
    };
    if !drive(&value) && value.contains(':') {
        return None;
    }
    if !linked && !value.contains(['/', '\\']) && kind(&value).0 == "other" {
        return None;
    }
    Some((value, tail))
}

pub(crate) fn paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in text.split([
        '\n', '\r', '\t', '"', '\x60', '\'', '“', '”', '‘', '’', '「', '」', '《', '》', '|', '，',
        '。', '；', '：', '、', '！', '？', ',', ';', '<', '>', '*',
    ]) {
        if out.len() >= FIELD_LIMIT {
            break;
        }
        if !part.contains('.') {
            continue;
        }
        let mut parts = part.split("](");
        if let Some(plain) = parts.next() {
            // Markdown display labels alone are never proof of a file.
            let plain = plain.split('[').next().unwrap_or_default();
            let plain = plain.find("file:///").map_or(plain, |i| {
                if !plain[..i].contains("://") {
                    &plain[i..]
                } else {
                    plain
                }
            });
            let mut next = plain;
            while let Some((v, tail)) = reference(next, false) {
                out.push(v);
                next = tail.trim_start();
                if out.len() >= FIELD_LIMIT
                    || !(rooted(next)
                        || next.starts_with("./")
                        || next.starts_with(r".\")
                        || next.starts_with("file:///"))
                {
                    break;
                }
            }
        }
        for target in parts {
            if out.len() >= FIELD_LIMIT {
                break;
            }
            if let Some((v, _)) = reference(target, true) {
                out.push(v);
            }
        }
    }
    out
}

#[derive(Clone, Default, PartialEq, Serialize)]
struct Source {
    kind: &'static str,
    id: String,
    title: String,
    agent: String,
    session: String,
}

impl Source {
    fn new(kind: &'static str, row: &Value, agent: &str, session: &str) -> Self {
        Self {
            kind,
            id: field(row, "id").into(),
            title: field(row, "title").chars().take(180).collect(),
            agent: agent.into(),
            session: session.into(),
        }
    }
}

#[derive(Default)]
struct Index<'a> {
    digests: Vec<Value>,
    demo: Option<&'a str>,
    workspaces: HashMap<(&'a str, &'a str), &'a str>,
    myagents_roots: HashMap<&'a str, Option<&'a str>>,
    files: BTreeMap<String, (String, Vec<Source>)>,
    bytes: usize,
    partial: BTreeSet<&'static str>,
}

impl<'a> Index<'a> {
    fn references(&mut self, source: &Source, workspace: &str, refs: Vec<String>) {
        if refs.len() >= FIELD_LIMIT {
            self.partial.insert("单条记录的路径");
        }
        let workspace = if rooted(workspace) {
            workspace
        } else if source.kind == "memory" && source.agent == "myagents" && source.session.is_empty()
        {
            self.myagents_roots
                .get(workspace)
                .copied()
                .flatten()
                .unwrap_or("")
        } else {
            self.workspaces
                .get(&(source.agent.as_str(), source.session.as_str()))
                .copied()
                .unwrap_or("")
        };
        for item in refs {
            let Some(path) = resolve(&item, workspace, self.demo) else {
                continue;
            };
            if crate::deep::excluded(Path::new(&path)) {
                continue;
            }
            let key = if drive(&path) {
                path.to_lowercase()
            } else {
                path.clone()
            };
            if (self.files.len() >= FILE_LIMIT && !self.files.contains_key(&key))
                || source.id.len() > 4096
                || source.agent.len() > 256
                || source.session.len() > 1024
            {
                self.partial.insert("路径数量或标识长度");
                continue;
            }
            let (_, sources) = self.files.entry(key).or_insert_with(|| (path, Vec::new()));
            if sources.contains(source) {
                continue;
            }
            if sources.len() >= SOURCE_LIMIT {
                self.partial.insert("同一文件的引用来源");
            } else {
                sources.push(source.clone());
            }
        }
    }

    fn add(&mut self, source: &Source, row: &Value, fields: &[&str]) {
        for name in fields {
            let text = field(row, name);
            if text.is_empty() {
                continue;
            }
            if text.len() > TEXT_LIMIT - self.bytes {
                self.partial.insert("记录文本总量");
                continue;
            }
            self.bytes += text.len();
            self.references(source, field(row, "workspace"), paths(text));
        }
    }

    fn collect(state: &'a Value, demo: Option<&'a str>) -> Self {
        let hub = &state["hub"];
        let sessions = rows(&state["sessions"]);
        let mut index = Self {
            demo,
            ..Self::default()
        };
        for s in sessions {
            if trellis_local::budget::expired() {
                break;
            }
            let agent = field(s, "agent");
            let id = field(s, "id");
            index.workspaces.insert((agent, id), field(s, "workspace"));
            // Hub's MyAgents snapshots store only the final folder name.
            // Resolve that name only when the native index has one match.
            let root = field(s, "workspace").trim_end_matches(['/', '\\']);
            if agent == "myagents" && rooted(root) {
                if let Some(name) = root.rsplit(['/', '\\']).next() {
                    index
                        .myagents_roots
                        .entry(name)
                        .and_modify(|prior| {
                            if *prior != Some(root) {
                                *prior = None;
                            }
                        })
                        .or_insert(Some(root));
                }
            }
            index.add(
                &Source::new("session", s, agent, id),
                s,
                &["title", "detail"],
            );
        }
        for docs in [&state["memories"], &hub["memory_docs"]] {
            for doc in rows(docs) {
                if trellis_local::budget::expired() {
                    break;
                }
                let source = Source::new(
                    "memory",
                    doc,
                    field(doc, "source_id"),
                    field(doc, "session"),
                );
                index.add(&source, doc, &["title", "content", "excerpt"]);
            }
        }
        if demo.is_none() {
            let mut office: Vec<_> = sessions
                .iter()
                .filter(|s| matches!(field(s, "agent"), "workbuddy" | "doubao"))
                .collect();
            office.sort_by_key(|s| std::cmp::Reverse(field(s, "updated_at")));
            // These clients record actual exports. Keep their I/O budget
            // separate from the older readers' recent-reply sampling.
            if office.len() > 128 {
                index.partial.insert("工作会话产物");
            }
            for session in office.into_iter().take(128) {
                if trellis_local::budget::expired() {
                    break;
                }
                let agent = field(session, "agent");
                let id = field(session, "id");
                let files = if agent == "workbuddy" {
                    crate::workbuddy::artifacts(id)
                } else {
                    crate::doubao::artifacts(id)
                };
                let mut source = Source::new("session", session, agent, id);
                source.title = format!("会话产物 · {}", source.title);
                let paths = files.iter().filter_map(|s| published_file(s)).collect();
                index.references(&source, field(session, "workspace"), paths);
            }
            let mut native: Vec<_> = sessions
                .iter()
                .filter(|s| {
                    matches!(field(s, "agent"), "codex" | "dsh" | "myagents")
                        && s["child"] != true
                        && !s["routine"].is_string()
                })
                .collect();
            native.sort_by_key(|s| std::cmp::Reverse(field(s, "updated_at")));
            let truncated = public_text::artifact_paths(&native, |s, paths, digest| {
                index
                    .digests
                    .push(json!({"agent":s["agent"],"id":s["id"],"digest":digest}));
                let mut source = Source::new("session", s, field(s, "agent"), field(s, "id"));
                source.title = format!("最近答复 · {}", source.title);
                index.references(&source, field(s, "workspace"), paths);
            });
            if truncated {
                index.partial.insert("近期会话片段");
            }
        }
        index
    }

    fn snapshot(self, metadata: impl Fn(&str) -> Option<(u64, Option<String>)>) -> Value {
        let mut items = Vec::new();
        let checked = self.files.len();
        for (key, (path, sources)) in self.files {
            if trellis_local::budget::expired() {
                break;
            }
            let observed = metadata(&path);
            let exists = observed.is_some();
            let (size, modified) = observed
                .map(|(size, time)| (Some(size), time))
                .unwrap_or((None, None));
            let name = path.rsplit(['/', '\\']).next().unwrap_or("");
            let (mut kind, mut reason) = kind(name);
            if !exists
                && !(kind == "output"
                    && sources
                        .iter()
                        .any(|s| !s.agent.is_empty() && (!s.session.is_empty())))
            {
                continue;
            }
            if !exists {
                reason = "旧交付引用无法安全核实，保留收据。";
            }
            if kind == "other"
                && sources.iter().any(|s| s.kind == "cache")
                && matches!(
                    name.rsplit('.')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .as_str(),
                    "obj" | "o" | "rmeta" | "pch" | "ilk" | "cache" | "pyc" | "d" | "class"
                )
            {
                kind = "cache";
                reason = "来自指定构建目录的中间文件，需核对是否仍被本次构建使用。";
            }
            items.push(json!({
                "id": format!("file-{:016x}",crate::identity::text(&key)),
                "path": path, "name": name, "kind":kind, "reason":reason,
                "candidate":matches!(kind,"log"|"temp"|"cache"), "size":size, "exists":exists,
                "modified_at":modified,"sources":sources
            }));
        }
        json!({"digests":self.digests,"items":items,"truncated":!self.partial.is_empty(),"partial":self.partial,"checked":checked})
    }
}

#[cfg(windows)]
fn metadata(path: &str) -> Option<(u64, Option<String>)> {
    use std::os::windows::fs::MetadataExt;
    use windows::{core::HSTRING, Win32::Storage::FileSystem::GetDriveTypeW};
    if !drive(path)
        || !matches!(
            unsafe { GetDriveTypeW(&HSTRING::from(&path[..3])) },
            2 | 3 | 6
        )
    {
        return None;
    }
    // Check every component from the drive down, before traversing it.
    // Exclude junctions, symlinks and offline/cloud placeholders.
    let file = Path::new(path);
    for part in file
        .ancestors()
        .filter(|p| p.file_name().is_some())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let m = fs::symlink_metadata(part).ok()?;
        if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
            return None;
        }
        if part == file {
            if !m.is_file() {
                return None;
            }
            let modified = m
                .modified()
                .ok()
                .map(|t| DateTime::<Utc>::from(t).to_rfc3339_opts(SecondsFormat::Millis, true));
            return Some((m.len(), modified));
        }
        if !m.is_dir() {
            return None;
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn metadata(path: &str) -> Option<(u64, Option<String>)> {
    if !unix_root(path) {
        return None;
    }
    // Discovery applies local-volume, private-name, symlink and cloud
    // placeholder checks to every component before we use the path.
    let file = crate::discovery::local(Path::new(path)).ok()?;
    let meta = fs::symlink_metadata(file).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified = meta
        .modified()
        .ok()
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339_opts(SecondsFormat::Millis, true));
    Some((meta.len(), modified))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn metadata(_: &str) -> Option<(u64, Option<String>)> {
    None
}

pub(crate) fn inventory(dir: &Path, data: &Value) -> Value {
    let mut index = Index::collect(data, None);
    if roots::add(dir, &mut index).is_err() {
        index.partial.insert("项目目录配置");
    }
    let mut snapshot = index.snapshot(metadata);
    check::enrich(&mut snapshot, data);
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_office_files_are_single_local_references() {
        assert_eq!(
            published_file("file:///D:/demo/Q1%20final%2C%20Q2.pdf").as_deref(),
            Some(r"D:\demo\Q1 final, Q2.pdf")
        );
        assert_eq!(
            published_file("file:///Users/demo/文档%20A.pdf").as_deref(),
            Some("/Users/demo/文档 A.pdf")
        );
        assert_eq!(
            published_file("D:/demo/导出.pptx").as_deref(),
            Some(r"D:\demo\导出.pptx")
        );
        for entry in [
            "https://other/hello.pdf",
            "file://host/secret.txt",
            "file:////host/docs",
            "file:///D:/demo/%2e%2e/report.pdf",
            "file:///Users/demo/.ssh/id_rsa",
            "../test.csv",
            "file:///D:/demo/test#1",
            "file:///D:/demo/%00.png",
        ] {
            assert!(published_file(entry).is_none(), "{entry}");
        }
    }

    #[test]
    fn mac_paths_support_workspaces_markdown_and_finder_uris() {
        let input = concat!(
            "已保存在/Users/mei/季度 报告.pages。\n",
            "[图表](/Users/mei/My%20Work/图表.numbers) ",
            "[摘要](file:///Users/mei/文档/报告%20A.pdf#L1)\n",
            "输出目录 /Volumes/Public/Project/logs/run.log；",
            "资料/工作表.csv；./运行.command"
        );
        assert_eq!(
            paths(input),
            [
                "/Users/mei/季度 报告.pages",
                "/Users/mei/My Work/图表.numbers",
                "/Users/mei/文档/报告 A.pdf",
                "/Volumes/Public/Project/logs/run.log",
                "资料/工作表.csv",
                "./运行.command",
            ]
        );
        let root = "/Users/mei/demo";
        let state = json!({
            "sessions":[{"agent":"myagents","id":"s","workspace":root}],
            "hub":{"memory_docs":[{"id":"doc","source_id":"myagents","workspace":"demo",
                "content":"./工作表.numbers\n./运行.command\n/Users/mei/demo/run.log\n./Run.log"}]}
        });
        let snap = Index::collect(&state, Some(root)).snapshot(|path| {
            assert!(path.starts_with("/Users/mei/demo/"));
            Some((1, None))
        });
        let items = rows(&snap["items"]);
        assert_eq!(items.len(), 4);
        assert!(items
            .iter()
            .any(|v| v["name"] == "运行.command" && v["kind"] == "script"));
        assert!(items
            .iter()
            .any(|v| v["name"] == "工作表.numbers" && v["kind"] == "output"));
    }

    #[test]
    fn mac_paths_do_not_escape_or_read_sensitive_files() {
        let root = "/Users/mei/demo";
        for reference in [
            "//server/share/file.pdf",
            "[external](file://server/share/test.pdf)",
            "[encoded](file:///Users/mei/demo/%2E%2e/file.pdf)",
            "[encoded](file:///Users/mei/demo/%00file.pdf)",
            "/Users/mei/Library/Keychains/safe.keychain-db",
            "/Users/mei/.ssh/id_ed25519.txt",
            "./../run.log",
            r"..\run.log",
            "/Users/mei/demo//file.pdf",
            "/Users/mei/demo/.env.txt",
        ] {
            assert!(
                paths(reference)
                    .iter()
                    .all(|v| resolve(v, root, None).is_none()),
                "{reference}"
            );
        }
        assert!(resolve("/Users/mei/demo-other/work.pdf", root, Some(root)).is_none());
        assert!(resolve("relative.pdf", "", None).is_none());
        assert!(resolve("/Users/mei/demo/work.pdf", root, Some(root)).is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_metadata_only_accepts_regular_local_files() -> anyhow::Result<()> {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir()
            .canonicalize()?
            .join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir)?;
        let report = dir.join("工作 文档.pdf");
        let link = dir.join("link.pdf");
        fs::write(&report, b"test")?;
        symlink(&report, &link)?;
        assert_eq!(metadata(report.to_str().unwrap()).map(|v| v.0), Some(4));
        assert!(metadata(link.to_str().unwrap()).is_none());
        assert!(metadata(dir.to_str().unwrap()).is_none());
        assert!(metadata("D:/text/other.pdf").is_none());
        fs::remove_file(link)?;
        fs::remove_file(report)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn extracts_markdown_windows_chinese_and_relative_references() {
        let input = concat!(
            r#"完成于D:\成果 文件\图表 (终稿).xlsx。输出：'D:/资料/示例 视频.mp4' "#,
            "[文件名.txt](file:///D:/%E6%88%90%E6%9E%9C%20A/report%201.pdf) ",
            "[脚本](/D:/repo/test.py:31) [文档](./docs/版本%20A.md#L9)\n",
            "日志：logs/run.log；临时文件：.\\文件 A.tmp。\n",
            "output: C:\\My work\\demo.pptx",
        );
        assert_eq!(
            paths(input),
            [
                r"D:\成果 文件\图表 (终稿).xlsx",
                "D:/资料/示例 视频.mp4",
                "D:/成果 A/report 1.pdf",
                "D:/repo/test.py",
                "./docs/版本 A.md",
                "logs/run.log",
                r".\文件 A.tmp",
                r"C:\My work\demo.pptx"
            ]
        );
        assert_eq!(
            paths(r"D:\a b.pdf D:\中文\B.py ./log/run.log"),
            [r"D:\a b.pdf", r"D:\中文\B.py", "./log/run.log"]
        );
        assert_eq!(
            resolve(r"D:\\成果\\测试.pdf", "", None).as_deref(),
            Some(r"D:\成果\测试.pdf")
        );
    }

    #[test]
    fn rejects_escapes_network_credentials_devices_and_ambiguous_paths() {
        for reference in [
            r"\\server\doc\report.pdf",
            r"\\?\D:\demo\work.pdf",
            r"\\.\D:\demo\file.tmp",
            "https://example.com/C:/test.pdf",
            "[a](file://server/share/a.md)",
            "[b](file:///D:/demo/%2E%2e/secret.pdf)",
            "[c](file:///D:/demo/%00bad.png)",
            "D:/demo/file.docx:stream.txt",
            "D:/demo/../foo.md",
            "D:/demo/.env.txt",
            r"C:\work\.ssh\example.md",
            r"D:\demo\NUL.txt",
            r"D:\demo\com1.py",
            r"D:\demo\project.\demo.log",
            r"D:\demo \demo.log",
            r"D:\demo\private.key",
            "D:/demo/\u{202e}demo.txt",
            "file:///D:/demo/%XX.txt",
            "D:report.pdf",
        ] {
            assert!(
                paths(reference)
                    .iter()
                    .all(|p| resolve(p, r"D:\demo", None).is_none()),
                "unexpected reference: {reference:?}"
            );
        }
        assert_eq!(resolve("test.pdf", "", None), None);
        assert_eq!(resolve("../test.pdf", r"D:\demo", None), None);
        assert_eq!(
            resolve("D:/demo-is-not/demo.pdf", "", Some(r"D:\demo")),
            None
        );
        assert_eq!(
            resolve(r"D:\demo\report.txt", "", Some(r"D:\demo")),
            Some(r"D:\demo\report.txt".into())
        );
    }

    #[test]
    fn myagents_memory_needs_one_exact_native_workspace_match() {
        let mut state = json!({
            "sessions":[{"agent":"myagents","id":"x","workspace":"D:/demo/A/报告"}],
            "hub":{"memory_docs":[{"id":"m","source_id":"myagents","workspace":"报告","content":"./资产.xlsx"}]}
        });
        let snapshot = |s: &Value| Index::collect(s, Some("D:/demo")).snapshot(|_| Some((1, None)));
        assert_eq!(
            snapshot(&state)["items"][0]["path"],
            r"D:\demo\A\报告\资产.xlsx"
        );
        state["sessions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"agent":"myagents","id":"y","workspace":"D:/demo/B/报告"}));
        assert!(rows(&snapshot(&state)["items"]).is_empty());
    }
}

// Rebuild from local evidence. Callers select stamped IDs and cannot supply paths.
pub(crate) fn compare_selected(
    dir: &Path,
    state: &Value,
    op: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    let mut snapshot = inventory(dir, state);
    if p["folder"].is_object() {
        roots::supplement(&mut snapshot, state, &p["folder"], None)?;
    }
    let selected = json!({"files":p["files"]});
    let files: Vec<_> = rows(&snapshot["items"])
        .iter()
        .filter(|file| {
            rows(&selected["files"])
                .iter()
                .any(|f| f["id"] == file["id"])
        })
        .collect();
    let (comparable, diff) = compare::comparison_options(&files);
    match op {
        "artifact-diff" if diff => compare::difference(&snapshot, &selected),
        "artifact-compare" if comparable => compare::documents(&snapshot, &selected),
        _ => anyhow::bail!("所选文档不支持此比对方式"),
    }
}
