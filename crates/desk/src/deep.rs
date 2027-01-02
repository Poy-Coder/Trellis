//! Bounded native transcript readers. The scanner receives only public message projections.
use crate::{
    client_dirs,
    source_db::Columns,
    timeline::{slices, Turn},
    Session,
};
use anyhow::{ensure, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read},
    path::Path,
};
use trellis_local::{radar::Gap, storage, vault::TimelineEvent};

#[derive(Default)]
pub struct Data {
    pub events: Vec<TimelineEvent>,
    pub gaps: Vec<Gap>,
}
pub fn gap(gaps: &mut Vec<Gap>, agent: &str, path: &Path, reason: &str) {
    if !gaps
        .iter()
        .any(|g| g.path == path && g.agent == agent && g.reason == reason)
    {
        gaps.push(Gap {
            agent: agent.into(),
            path: path.into(),
            reason: reason.into(),
        });
    }
}
impl Data {
    pub fn warn(&mut self, agent: &str, p: &Path, reason: &str) {
        gap(&mut self.gaps, agent, p, reason)
    }
    pub fn add(&mut self, s: &Session, p: &Path, rows: Vec<Turn>) {
        if rows.is_empty() {
            self.warn(
                &s.agent,
                p,
                "没有可定位的公开消息 · 空记录、时间缺失或 schema 未识别",
            );
            return;
        }
        let source = p.file_name().unwrap_or_default().to_string_lossy();
        let start = self.events.len();
        self.events.extend(slices(&s.agent, &s.id, &source, rows));
        if start == self.events.len() {
            self.warn(&s.agent, p, "无可用脱敏事件");
        }
    }
}
pub fn visible(content: &Value) -> String {
    if let Some(t) = content.as_str() {
        return t.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| {
            matches!(
                p["type"].as_str(),
                Some("text" | "input_text" | "output_text")
            )
        })
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn lines(p: &Path, mut visit: impl FnMut(u64, &[u8]) -> Result<()>) -> Result<()> {
    use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
    let file = storage::open_regular(p)?;
    const M: u64 = 1024 * 1024;
    ensure!(file.metadata()?.len() <= 512 * M, "历史文件超过 512 MiB");
    let mut input = BufReader::new(file);
    let mut total = 0;
    let mut n = 0;
    let mut buf = Vec::new();
    let mut consume = |reader: &mut dyn BufRead| -> Result<()> {
        loop {
            ensure!(!trellis_local::budget::expired(), "读取预算已用完");
            let start = buf.len();
            let size = reader.take(32 * M + 1).read_until(b'\n', &mut buf)?;
            if size == 0 {
                break;
            }
            total += buf.len() - start;
            ensure!(
                buf.len() <= 32 * M as usize && total <= 512 * M as usize,
                "单行或解压后体积超限"
            );
            if buf.ends_with(b"\n") {
                n += 1;
                if !buf.iter().all(u8::is_ascii_whitespace) {
                    visit(n, &buf)?;
                }
                buf.clear();
            }
        }
        Ok(())
    };
    if matches!(p.extension().and_then(|e| e.to_str()), Some("zst" | "zstd")) {
        let mut decoder = FrameDecoder::new();
        decoder.set_max_window_size(64 * M);
        let mut frames = 0;
        while !input.fill_buf()?.is_empty() {
            frames += 1;
            ensure!(frames <= 65536, "压缩帧数量超限");
            let stream = StreamingDecoder::new_with_decoder(&mut input, &mut decoder)
                .map_err(|_| anyhow::anyhow!("Zstd 帧无法解压"))?;
            consume(&mut BufReader::new(stream))
                .map_err(|e| anyhow::anyhow!("Zstd 读取失败 · {e}"))?;
            ensure!(
                decoder.is_finished()
                    && decoder
                        .get_checksum_from_data()
                        .is_none_or(|v| decoder.get_calculated_checksum() == Some(v)),
                "Zstd 帧损坏或截断"
            );
        }
        ensure!(frames > 0, "Zstd 文件为空");
    } else {
        consume(&mut input)?;
    }
    if !buf.is_empty() {
        visit(n + 1, &buf)?
    }
    Ok(())
}

pub(crate) fn session(agent: &str, id: &str, workspace: &str, turns: &[Turn]) -> Session {
    let title = turns
        .iter()
        .find(|t| t.user)
        .map(|t| crate::timeline::excerpt(&t.text))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{agent} · {id}"));
    Session {
        agent: agent.into(),
        id: id.into(),
        title: title.chars().take(100).collect(),
        workspace: workspace.into(),
        updated_at: turns
            .iter()
            .map(|t| &t.date)
            .max()
            .cloned()
            .unwrap_or_default(),
        state: "unknown".into(),
        detail: "原生会话".into(),
        messages: Some(turns.len() as u64),
        hints: Default::default(),
    }
}
fn workspace(uris: &str) -> Option<String> {
    let uris: Vec<String> = serde_json::from_str(uris).ok()?;
    let mut s = uris.first()?.strip_prefix("file:///")?;
    let mut bytes = vec![];
    while !s.is_empty() {
        if s.starts_with('%') {
            bytes.push(u8::from_str_radix(s.get(1..3)?, 16).ok()?);
            s = &s[3..]
        } else {
            let c = s.chars().next()?;
            bytes.extend_from_slice(&s.as_bytes()[..c.len_utf8()]);
            s = &s[c.len_utf8()..]
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    let p = if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        format!("/{path}")
    };
    trellis_local::client_paths::data_path(Path::new(&p)).ok()?;
    Some(p)
}
fn ag_meta(root: &Path) -> Result<HashMap<String, (String, bool)>> {
    let mut out = HashMap::new();
    if let Some(db) = storage::open_local(&root.join("conversation_summaries.db"))? {
        let cols = Columns::read(&db, "conversation_summaries")?;
        cols.require(&["conversation_id", "workspace_uris"])?;
        let mut q=db.prepare(&format!("SELECT conversation_id,substr(workspace_uris,1,8192),coalesce({},0) FROM conversation_summaries LIMIT 10000",cols.optional("nesting_depth")))?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            out.insert(
                row.get(0)?,
                (
                    workspace(&row.get::<_, String>(1)?).unwrap_or_default(),
                    row.get::<_, i64>(2)? > 0,
                ),
            );
        }
    }
    Ok(out)
}
fn ag_turns(p: &Path) -> Result<Vec<Turn>> {
    let mut turns = vec![];
    lines(p, |n, raw| {
        let a: Value = serde_json::from_slice(raw)?;
        let user = a["type"] == "USER_INPUT" && a["source"] == "USER_EXPLICIT";
        if !user && !(a["type"] == "PLANNER_RESPONSE" && a["source"] == "MODEL") {
            return Ok(());
        }
        let Some(mut text) = a["content"].as_str() else {
            return Ok(());
        };
        if user {
            if let Some((_, body)) = text.split_once("<USER_REQUEST>") {
                text = body.split("</USER_REQUEST>").next().unwrap_or("")
            }
            text = text.split("<ADDITIONAL_METADATA>").next().unwrap_or("");
        }
        if let Some(t) = Turn::new(n, a["created_at"].as_str().unwrap_or(""), user, text) {
            turns.push(t)
        }
        Ok(())
    })?;
    ensure!(!turns.is_empty(), "未识别 transcript schema 或没有公开消息");
    Ok(turns)
}
pub fn antigravity(root: &Path, out: &mut Data) -> Result<Vec<Session>> {
    let agent = "antigravity";
    let dir = root.join("brain");
    if !storage::directory(&dir)? {
        return Ok(vec![]);
    }
    let meta = ag_meta(root).unwrap_or_else(|_| {
        out.warn(
            agent,
            &root.join("conversation_summaries.db"),
            "工作区索引不可读或格式未知",
        );
        HashMap::new()
    });
    let mut sessions = vec![];
    for entry in fs::read_dir(&dir)?.take(10000) {
        let path = entry?.path();
        if client_dirs::linked_root(&path) {
            out.warn(agent, &path, "跳过目录联接");
            continue;
        }
        if !path.is_dir() || path.ends_with("tempmediaStorage") {
            continue;
        }
        let id = path.file_name().unwrap().to_string_lossy();
        let logs = path.join(".system_generated/logs");
        if !storage::directory(&logs).unwrap_or(false) {
            out.warn(agent, &logs, "日志目录缺失、不可读或为联接");
            continue;
        }
        let mut found = false;
        for name in ["transcript_full.jsonl", "transcript.jsonl"] {
            let p = logs.join(name);
            if !p.exists() {
                continue;
            }
            found = true;
            match ag_turns(&p) {
                Ok(rows) => {
                    let (cwd, child) = meta.get(id.as_ref()).cloned().unwrap_or_default();
                    let mut s = session(agent, &id, &cwd, &rows);
                    s.hints.child = child;
                    if !child {
                        out.add(&s, &p, rows)
                    }
                    sessions.push(s);
                    break;
                }
                Err(e) => out.warn(agent, &p, &e.to_string()),
            }
        }
        if !found {
            out.warn(agent, &logs, "缺少 transcript 日志")
        }
    }
    Ok(sessions)
}

fn stamp(epoch: f64) -> Option<String> {
    if !epoch.is_finite() || epoch < 0.0 {
        return None;
    }
    DateTime::<Utc>::from_timestamp_millis((epoch * 1000.) as i64)
        .map(|d| d.to_rfc3339_opts(SecondsFormat::Millis, true))
}
// Hermes SessionDB and rescue transcripts. Never guess missing turn clocks.
fn hermes_db(p: &Path, out: &mut Data) -> Result<Vec<Session>> {
    let Some(db) = storage::open_local(p)? else {
        return Ok(vec![]);
    };
    let cols = Columns::read(&db, "sessions")?;
    cols.require(&["id", "started_at"])?;
    Columns::read(&db, "messages")?.require(&[
        "id",
        "session_id",
        "role",
        "content",
        "timestamp",
    ])?;
    let mut q = db.prepare(&format!(
        "SELECT id,started_at,{},{} FROM sessions WHERE {} ORDER BY started_at DESC LIMIT 5000",
        cols.optional("cwd"),
        cols.optional("title"),
        cols.visible()
    ))?;
    let mut messages=db.prepare("SELECT id,role,content,timestamp FROM messages WHERE session_id=?1 AND role IN ('user','assistant') AND length(content)<=1048576 ORDER BY id LIMIT 20000")?;
    let mut sessions = vec![];
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let mut turns = vec![];
        let mut msgs = messages.query([&id])?;
        while let Some(m) = msgs.next()? {
            let Some(at) = m.get::<_, f64>(3).ok().and_then(stamp) else {
                out.warn("hermes", p, "部分消息缺少可验证时间");
                continue;
            };
            let text = m.get::<_, String>(2).unwrap_or_default();
            let text = if let Some(body) = text.strip_prefix("\0json:") {
                visible(&serde_json::from_str(body)?)
            } else {
                text
            };
            if let Some(t) = Turn::new(
                m.get::<_, i64>(0)?.try_into()?,
                &at,
                m.get::<_, String>(1)? == "user",
                &text,
            ) {
                turns.push(t)
            }
        }
        let mut s = session(
            "hermes",
            &id,
            &r.get::<_, String>(2).unwrap_or_default(),
            &turns,
        );
        if let Ok(title) = r.get::<_, String>(3) {
            if !title.trim().is_empty() {
                s.title = title;
            }
        }
        if s.updated_at.is_empty() {
            s.updated_at = stamp(r.get(1)?).unwrap_or_default()
        }
        out.add(&s, p, turns);
        sessions.push(s)
    }
    Ok(sessions)
}
pub fn hermes(root: &Path, out: &mut Data) -> Result<Vec<Session>> {
    let p = root.join("state.db");
    let mut sessions = hermes_db(&p, out).unwrap_or_else(|_| {
        out.warn("hermes", &p, "无法读取 state.db 或 schema 未识别");
        vec![]
    });
    let dir = root.join("sessions");
    if storage::directory(&dir)? {
        for entry in fs::read_dir(&dir)?.take(5000) {
            let file = entry?.path();
            let name = file.file_name().unwrap().to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            if !name.ends_with(".jsonl") {
                if name.ends_with(".json") {
                    out.warn(
                        "hermes",
                        &file,
                        "未证实的历史 JSON schema，仅支持带时间的 JSONL",
                    );
                }
                continue;
            }
            let id = name.trim_end_matches(".jsonl");
            let mut turns = vec![];
            let result = lines(&file, |n, raw| {
                let v: Value = serde_json::from_slice(raw)?;
                if !matches!(v["role"].as_str(), Some("user" | "assistant")) {
                    return Ok(());
                }
                let date = v["timestamp"]
                    .as_f64()
                    .and_then(stamp)
                    .or_else(|| v["timestamp"].as_str().map(String::from))
                    .unwrap_or_default();
                if let Some(t) = Turn::new(n, &date, v["role"] == "user", &visible(&v["content"])) {
                    turns.push(t)
                }
                Ok(())
            });
            if result.is_err() || turns.is_empty() {
                out.warn("hermes", &file, "JSONL 结构未知或缺少逐轮时间");
                continue;
            }
            let s = session("hermes", id, "", &turns);
            if let Some(existing) = sessions.iter_mut().find(|s| s.id == id) {
                existing.updated_at = existing.updated_at.clone().max(s.updated_at.clone());
                turns.retain(|t| {
                    !out.events.iter().any(|e| {
                        e.session_id == id
                            && e.date == t.date
                            && e.digest == crate::timeline::excerpt(&t.text)
                    })
                });
                if !turns.is_empty() {
                    out.add(&s, &file, turns)
                }
            } else {
                out.add(&s, &file, turns);
                sessions.push(s)
            }
        }
    }
    Ok(sessions)
}

fn dsh_turns(path: &Path, id: &str, version: u8) -> Result<Vec<Turn>> {
    let mut rows = vec![];
    let mut allowed = false;
    lines(path, |n, line| {
        let a: Value = serde_json::from_slice(line)?;
        if n == 1 {
            ensure!(
                a["type"] == "session"
                    && a["version"] == version
                    && a["id"] == id
                    && a["isSeeded"] == false
                    && a["delegationDepth"] == 0,
                "DSH 来源、版本或派生标志不匹配"
            );
            return Ok(());
        }
        let d = &a["data"];
        let user = a["type"] == "user/message";
        let message = if user {
            if d["role"] != "user"
                || d["source"]["kind"] != "user"
                || !d["source"]["callId"].is_null()
            {
                return Ok(());
            }
            allowed = true;
            d
        } else if a["type"] == "assistant/message" && d["message"]["role"] == "assistant" {
            &d["message"]
        } else {
            if a["type"] == "turn/end" {
                allowed = false
            }
            return Ok(());
        };
        if allowed {
            if let Some(t) = Turn::new(
                n,
                &a["time"].to_string(),
                user,
                &visible(&message["content"]),
            ) {
                rows.push(t)
            }
        }
        Ok(())
    })?;
    Ok(rows)
}
impl Data {
    pub fn collect(&mut self, id: &str, sessions: &[Session]) -> Result<()> {
        let main = || sessions.iter().filter(|s| !s.hints.child);
        match id {
            "myagents" => {
                let root = client_dirs::myagents()?.join("sessions-v2");
                if storage::directory(&root)? {
                    for s in main() {
                        if let Some(p) = crate::myagents::v2_path(&root, &s.id) {
                            match storage::read_limited(&p, 64 * 1024 * 1024) {
                                Ok(data) => {
                                    let turns = crate::public_text::my_turns(&data);
                                    self.add(s, &p, turns)
                                }
                                Err(_) => self.warn(id, &p, "增量日志不可读或超限"),
                            }
                        }
                    }
                }
            }
            "workbuddy" => {
                let mut files = HashMap::new();
                for root in crate::workbuddy::roots() {
                    for (key, p) in crate::workbuddy::transcripts(&root) {
                        files.entry(key).or_insert(p);
                    }
                }
                for s in main() {
                    if let Some(path) = files.get(&s.id) {
                        match crate::workbuddy::turns(path, &s.id) {
                            Ok(turns)
                                if turns.is_empty()
                                    && modified(path).is_some()
                                    && fs::symlink_metadata(path)?.len() == 0 =>
                            {
                                self.warn(id, path, "会话日志为空（0 字节）")
                            }
                            Ok(turns) => self.add(s, path, turns),
                            Err(_) => self.warn(id, path, "历史文件不可读或超限"),
                        }
                    }
                }
            }
            "dsh" => {
                let root = client_dirs::dsh()?.join("sessions");
                let by_id: HashMap<_, _> = main().map(|s| (s.id.clone(), s)).collect();
                let ids = by_id.keys().cloned().collect();
                if let Some(dirs) = crate::dsh_evidence::selected(&root, &ids) {
                    for (sid, dir) in dirs {
                        if let Some((p, v)) = crate::dsh_evidence::session_file(&dir) {
                            match dsh_turns(&p, &sid, v) {
                                Ok(turns) => self.add(by_id[&sid], &p, turns),
                                Err(e) => self.warn(id, &p, &e.to_string()),
                            }
                        } else {
                            self.warn(id, &dir, "无法确认 DSH 原始文件版本或存在联接")
                        }
                    }
                } else if !by_id.is_empty() {
                    self.warn(id, &root, "原始目录不可读或联接被跳过")
                }
            }
            _ => (),
        }
        Ok(())
    }
}

fn modified(path: &Path) -> Option<std::time::SystemTime> {
    fs::symlink_metadata(path).ok()?.modified().ok()
}
fn inspect(agent: &str, root: &Path, gaps: &mut Vec<Gap>, count: usize, changed: bool) {
    use std::time::{Duration, SystemTime};
    if client_dirs::linked_root(root) {
        gap(gaps, agent, root, "跳过目录联接，请指定真实目录");
        return;
    }
    if !storage::directory(root).unwrap_or(false) {
        return;
    }
    let mut latest = None;
    let mut logs = None;
    let mut stack = vec![(root.to_path_buf(), 0)];
    let mut budget = 12000usize;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            gap(gaps, agent, &dir, "目录不可读");
            continue;
        };
        for entry in entries.flatten().take(budget) {
            budget -= 1;
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with(".env") {
                continue;
            }
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            #[cfg(windows)]
            let linked = {
                use std::os::windows::fs::MetadataExt;
                m.file_attributes() & 0x400 != 0
            };
            #[cfg(not(windows))]
            let linked = m.is_symlink();
            if linked {
                gap(gaps, agent, &p, "已跳过目录联接或符号链接");
                continue;
            }
            if m.is_dir() {
                if depth < 6
                    && (depth > 0
                        || matches!(
                            name.as_str(),
                            "sessions"
                                | "sessions.sqlite"
                                | "sessions-v2"
                                | "logs"
                                | "brain"
                                | "projects"
                                | "tmp"
                                | "storages"
                                | "history"
                        ))
                {
                    stack.push((p, depth + 1));
                }
                continue;
            }
            latest = latest.max(m.modified().ok());
            if p.starts_with(root.join("sessions-v2"))
                || p.starts_with(root.join("sessions.sqlite"))
                || p.starts_with(root.join("sessions"))
            {
                logs = logs.max(m.modified().ok());
            }
        }
    }
    if latest.is_some_and(|t| {
        SystemTime::now().duration_since(t).unwrap_or_default() < Duration::from_secs(7 * 86400)
    }) && !changed
    {
        gap(
            gaps,
            agent,
            root,
            if count == 0 {
                "近 7 天有文件更新，解析出 0 条会话"
            } else {
                "近 7 天有文件更新，本次 0 条新增或更新记录"
            },
        );
    }
    for name in ["sessions.json", "session_index.jsonl"] {
        let file = root.join(name);
        if let (Some(at), Some(new)) = (modified(&file), logs) {
            let delta = new.duration_since(at).unwrap_or_default().as_secs() / 3600;
            if delta >= 24 {
                gap(
                    gaps,
                    agent,
                    &file,
                    &format!("旧索引落后活跃会话日志或数据库 {delta} 小时"),
                );
            }
        }
    }
}
pub fn detect(
    vault: &trellis_local::vault::Vault,
    b: &trellis_local::vault::Batch,
    report: &mut trellis_local::radar::Report,
) -> Result<()> {
    let old = vault.activity(&vault.device)?;
    let known: HashMap<_, _> = old
        .sessions
        .iter()
        .map(|s| ((&s.agent, &s.session_id), &s.date))
        .collect();
    let events: std::collections::HashSet<_> = old
        .events
        .iter()
        .map(|e| (&e.agent, &e.session_id, e.line, &e.digest))
        .collect();
    for id in [
        "codex",
        "myagents",
        "dsh",
        "workbuddy",
        "claude-code",
        "gemini-cli",
        "opencode",
        "doubao",
        "antigravity",
        "hermes",
    ] {
        for p in crate::client_discovery::active(id) {
            if client_dirs::linked_root(&p) {
                gap(&mut report.gaps, id, &p, "跳过目录联接，请指定真实目录")
            }
        }
    }
    for f in &report.found {
        if f.id == "shared" {
            continue;
        }
        let count = b.sessions.iter().filter(|s| s.agent == f.id).count();
        let changed = b.sessions.iter().any(|s| {
            s.agent == f.id
                && known
                    .get(&(&s.agent, &s.session_id))
                    .is_none_or(|t| *t < &s.date)
        }) || b.events.iter().any(|e| {
            e.agent == f.id && !events.contains(&(&e.agent, &e.session_id, e.line, &e.digest))
        });
        for root in &f.roots {
            inspect(&f.id, root, &mut report.gaps, count, changed)
        }
    }
    Ok(())
}

pub fn excluded(p: &Path) -> bool {
    static SKIP: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        std::env::var_os("TRELLIS_EXCLUDE_PATHS")
            .map(|v| {
                std::env::split_paths(&v)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.to_string_lossy().replace('\\', "/").to_lowercase())
                    .collect()
            })
            .unwrap_or_default()
    });
    let path = p.to_string_lossy().replace('\\', "/").to_lowercase();
    path.split('/').any(|part| part.starts_with(".env"))
        || SKIP.iter().any(|base| {
            path == *base
                || path
                    .strip_prefix(base)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Temp(std::path::PathBuf);
    impl Temp {
        fn new() -> Self {
            let p = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    const AT: &str = "2026-12-01T12:00:00Z";
    fn log(rows: Vec<Value>) -> String {
        rows.into_iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }
    #[test]
    fn antigravity_native_steps_and_fallback_exclude_metadata() -> Result<()> {
        let temp = Temp::new();
        let dir = temp.0.join("brain/abc/.system_generated/logs");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("transcript_full.jsonl"), "{}")?;
        fs::write(
            dir.join("transcript.jsonl"),
            log(vec![
                json!({"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":AT,"content":"<USER_REQUEST>打包</USER_REQUEST><ADDITIONAL_METADATA>hidden"}),
                json!({"source":"MODEL","type":"PLANNER_RESPONSE","created_at":AT,"content":"已发布 v1.3.0","thinking":"hidden"}),
            ]),
        )?;
        let mut out = Data::default();
        let s = antigravity(&temp.0, &mut out)?;
        assert_eq!(s[0].id, "abc");
        assert_eq!(out.events.len(), 2);
        assert_eq!(out.events[1].line, 2);
        assert_eq!(out.gaps.len(), 1);
        assert!(!serde_json::to_string(&out.events)?.contains("hidden"));
        Ok(())
    }
    #[test]
    fn hermes_typed_sqlite_and_rescue_log() -> Result<()> {
        let temp = Temp::new();
        let root = &temp.0;
        let db = rusqlite::Connection::open(root.join("state.db"))?;
        db.execute_batch("CREATE TABLE sessions(id,started_at,cwd,title);CREATE TABLE messages(id,session_id,role,content,timestamp);
            INSERT INTO sessions VALUES('a',1700000000,'','标题');
            INSERT INTO messages VALUES(8,'a','user','核查',1700000000.1),(9,'a','tool','hidden',1700000001);")?;
        drop(db);
        fs::create_dir(root.join("sessions"))?;
        fs::write(
            root.join("sessions/b.jsonl"),
            json!({"role":"assistant","timestamp":AT,"content":"答复"}).to_string(),
        )?;
        let mut out = Data::default();
        assert_eq!(hermes(root, &mut out)?.len(), 2);
        assert_eq!(out.events.len(), 2);
        assert_eq!(out.events[0].line, 8);
        assert!(out.events[0].date.ends_with(".100Z"));
        Ok(())
    }
    #[test]
    fn myagents_sqlite_wins_and_incremental_public_text_is_joined() -> Result<()> {
        let temp = Temp::new();
        let root = &temp.0;
        let id = uuid::Uuid::new_v4().to_string();
        let row = |name: &str, title: &str| json!({"id":name,"title":title,"createdAt":AT});
        fs::write(
            root.join("sessions.json"),
            json!([row(&id, "旧"), row("old", "保留")]).to_string(),
        )?;
        fs::create_dir(root.join("sessions.sqlite"))?;
        let db = rusqlite::Connection::open(root.join("sessions.sqlite/index.db"))?;
        db.execute_batch("CREATE TABLE sessions(id TEXT,body TEXT)")?;
        for key in [&id[..], "added"] {
            db.execute(
                "INSERT INTO sessions VALUES(?1,?2)",
                [key, &row(key, "新").to_string()],
            )?;
        }
        drop(db);
        let dir = root.join("sessions-v2");
        fs::create_dir(&dir)?;
        let data = log(vec![
            json!({"batch":{"operations":[{"kind":"message-create","message":{"id":"1","timestamp":AT,"role":"user","content":"","metadata":{"source":"feishu_private"}}},{"kind":"text-append","messageId":"1","field":"text","offset":0,"text":"部署"},{"kind":"content-confirm","messageId":"1","content":"hidden"}]}}),
            json!({"batch":{"operations":[{"kind":"message-create","message":{"id":"2","timestamp":AT,"role":"assistant","content":[]}},{"kind":"block-upsert","messageId":"2","block":{"type":"text","id":"b","text":"已","isComplete":false}}]}}),
            json!({"batch":{"operations":[{"kind":"text-append","messageId":"2","field":"thinking","blockId":"b","offset":1,"text":"hidden"},{"kind":"text-append","messageId":"2","field":"text","blockId":"b","offset":1,"text":"发布"},{"kind":"block-update","target":"block","messageId":"2","blockId":"b","details":{"isComplete":true}}]}}),
        ]);
        fs::write(dir.join(format!("{id}.jsonl")), data)?;
        let mut out = Data::default();
        let sessions = crate::myagents::scan_at(root, &mut out.gaps)?;
        assert_eq!(sessions.len(), 3);
        assert!(sessions.iter().any(|s| s.id == id && s.title == "新"));
        let rows = crate::public_text::my_turns(&storage::read_limited(
            &dir.join(format!("{id}.jsonl")),
            4096,
        )?);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (&rows[0].text[..], &rows[1].text[..], rows[1].line),
            ("部署", "已发布", 2)
        );
        Ok(())
    }
    #[test]
    fn gap_distinguishes_stale_index_and_unchanged_scan() -> Result<()> {
        let temp = Temp::new();
        let path = temp.0.join("sessions.json");
        fs::write(&path, "[]")?;
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(172800))?;
        fs::create_dir(temp.0.join("sessions-v2"))?;
        fs::write(temp.0.join("sessions-v2/a.jsonl"), "{}")?;
        let mut gaps = vec![];
        inspect("myagents", &temp.0, &mut gaps, 2, false);
        assert_eq!(gaps.len(), 2);
        assert!(gaps
            .iter()
            .any(|g| g.path == path && g.reason.contains("落后")));
        inspect("myagents", &temp.0, &mut gaps, 0, false);
        assert!(gaps.iter().any(|g| g.reason.contains("0 条会话")));
        Ok(())
    }
}
