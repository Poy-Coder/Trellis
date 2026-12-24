//! Relate individual deliveries, not entire sessions. A later report can
//! supply a lead. Only an independently checked receipt supersedes an open
//! step, and even that never writes to the task or implies acceptance.
use super::{any, eligible, millis, Reading, MIB};
use crate::{file_cache, records::field};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Read,
    path::Path,
};
use trellis_local::{continuation::build_id, storage};

#[derive(Clone, Serialize)]
pub(super) struct Receipt {
    agent: String,
    session: String,
    at: i64,
    description: String,
    checked: bool,
}

fn normalize(s: &str) -> String {
    let path = s
        .trim()
        .trim_matches(['\x60', '"'])
        .trim_end_matches(['\\', '/'])
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    if path.get(1..3) == Some(":/") {
        path.to_lowercase()
    } else {
        path
    }
}

fn part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A build reference needs a full, versioned, workspace-relative output
/// directory. A bare version, a filename or a project name never suffice.
pub(super) fn reference(body: &str, workspace: &str) -> Option<(String, String)> {
    let root = normalize(workspace);
    if root.len() < 3 || crate::follow::folder(workspace).is_none() {
        return None;
    }
    let prefix = format!("{root}/");
    let mut builds = HashSet::new();
    for line in body.lines().take(256) {
        let path = normalize(line);
        let Some(tail) = path
            .strip_prefix(&prefix)
            .and_then(|p| p.strip_suffix("/public"))
        else {
            continue;
        };
        let pieces: Vec<_> = tail.split('/').collect();
        let id = *pieces.last()?;
        if (2..=5).contains(&pieces.len())
            && matches!(pieces[0], "target" | "dist" | "build" | "out")
            && pieces.iter().all(|s| part(s))
            && trellis_local::continuation::safe(&pieces[..pieces.len() - 1].join(" "))
            && build_id(id)
        {
            builds.insert((tail.to_owned(), id.to_owned()));
        }
    }
    if !builds.is_empty() {
        if builds.len() != 1 {
            return None;
        }
        let (dir, id) = builds.into_iter().next()?;
        return Some((format!("build/{dir}"), id));
    }
    // Compare full paths without retaining the absolute path or opening
    // anything. Only display relative names that pass the handoff filter.
    let files: HashSet<_> = crate::artifacts::paths(body)
        .iter()
        .map(|s| normalize(s))
        .filter(|p| p.starts_with(&prefix))
        .collect();
    if files.len() != 1 {
        return None;
    }
    let path = files.into_iter().next()?;
    let name = path.rsplit('/').next()?;
    let relative = path.strip_prefix(&prefix)?;
    if !part(name)
        || !crate::extract::public_message(name)
        || !trellis_local::continuation::artifact(name)
        || name.chars().count() > 72
        || !matches!(
            name.rsplit('.').next()?.to_ascii_lowercase().as_str(),
            "pdf"
                | "docx"
                | "xlsx"
                | "pptx"
                | "csv"
                | "odt"
                | "ods"
                | "zip"
                | "html"
                | "png"
                | "jpg"
                | "mp4"
        )
    {
        return None;
    }
    Some((
        format!("file/{:x}", Sha256::digest(path.as_bytes())),
        if trellis_local::continuation::artifact(relative) {
            relative
        } else {
            name
        }
        .to_owned(),
    ))
}

// Independently check that the user actually asked for a site delivery.
// This is never interpreted as permission for the reporting agent to upload.
pub(super) fn site_request(s: &str) -> bool {
    s.lines().any(|line| {
        !line.trim_start().starts_with(['>', '“', '「'])
            && any(line, &["官网", "网站", "站点", "网页"])
            && any(line, &["上传", "部署", "上线", "发布", "构建", "更新"])
            && !any(
                line,
                &[
                    "举例", "如果", "比如", "假设", "？", "?", "清理", "备份", "清掉",
                ],
            )
    })
}

fn publication(s: &str) -> bool {
    any(
        s,
        &["上传", "上线", "部署", "发布到", "发到官网", "官网发布"],
    ) && !any(
        s,
        &[
            "不要", "无需", "不用", "不能", "禁止", "取消", "放弃", "暂停", "先别", "不再", "暂不",
        ],
    )
}

pub(super) fn link(sessions: &[Value], readings: &mut HashMap<usize, Reading>) {
    let mut checks = Vec::new();
    let mut reports = Vec::new();
    for (&i, r) in readings.iter() {
        for (j, w) in r
            .work
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.identity.is_empty())
        {
            if let Some(dir) = w.identity.strip_prefix("build/") {
                if (site_request(&w.request) || w.context.iter().any(|s| site_request(s)))
                    && publication(&w.pending)
                    && !w.answer.is_empty()
                    && w.reported > 0
                {
                    checks.push((i, j, w.reported, dir.to_owned()));
                }
            }
            reports.push((
                i,
                j,
                w.reported,
                w.identity.clone(),
                w.answer.clone(),
                w.pending.clone(),
            ));
        }
    }
    // Keep competing assignments independent. A second mention is evidence
    // of a report about this object, not evidence that the old ask was met.
    for (i, j, at, key, _, pending) in &reports {
        if pending.is_empty() {
            continue;
        }
        let mut later = reports
            .iter()
            .filter(|(k, _, t, id, a, _)| k != i && t > at && key == id && !a.is_empty());
        let Some((k, _, t, _, a, _)) = later.next() else {
            continue;
        };
        if later.next().is_some() {
            continue;
        }
        readings.get_mut(i).unwrap().work[*j].later = Some(Receipt {
            agent: field(&sessions[*k], "agent").to_owned(),
            session: field(&sessions[*k], "id").to_owned(),
            at: *t,
            description: a.clone(),
            checked: false,
        });
    }
    if checks.is_empty() {
        return;
    }
    let since = checks.iter().map(|c| c.2).min().unwrap();
    let candidates = verifications(sessions, since);
    let mut budget = 512 * MIB;
    checks.sort_by_key(|c| std::cmp::Reverse(c.2));
    for (i, j, at, dir) in checks.into_iter().take(12) {
        let workspace = field(&sessions[i], "workspace").trim_start_matches(r"\\?\");
        let base = Path::new(workspace).join(&dir);
        let key = normalize(base.to_str().unwrap_or_default());
        let hits: Vec<_> = candidates
            .iter()
            .filter(|(_, c)| c.at > at && c.directory == key)
            .collect();
        let Some((agent_id, check)) = hits.first().copied() else {
            continue;
        };
        if hits
            .iter()
            .any(|(id, c)| id != agent_id || c.files != check.files)
        {
            continue;
        }
        if verify(&base, check, &mut budget).is_none() {
            continue;
        }
        readings.get_mut(&i).unwrap().work[j].later = Some(Receipt {
            agent: "myagents".into(),
            session: agent_id.clone(),
            at: check.at,
            description: format!(
                "当时从公网下载的 {} 个文件与本机构建和清单逐项一致",
                check.files.len()
            ),
            checked: true,
        });
    }
}

#[derive(Clone, Serialize)]
struct Check {
    at: i64,
    directory: String,
    sample: String,
    files: BTreeSet<String>,
}

// Adapter for public HTTPS verification receipts. Only parse the structured
// result of a completed tool, never user text or command arguments.
fn public_check(output: &str) -> Option<Check> {
    let mut lines = output.lines().skip_while(|l| *l == "== check-public");
    let path = normalize(
        lines
            .next()?
            .strip_prefix("Public verification directory: ")?,
    );
    let (dir, sample) = path.rsplit_once('/')?;
    if !build_id(dir.rsplit('/').next()?) || !sample.starts_with("live-") || !part(sample) {
        return None;
    }
    let mut files = BTreeSet::new();
    let mut count = 0;
    while let Some(line) = lines.next() {
        if line == format!("Public HTTPS SHA256 verified for all {count} assets")
            && count != 0
            && files.len() == count
        {
            // A command may run other checks after this one. Reject
            // contradictory, repeated or unframed tails of this check.
            let mut tail = lines.filter(|s| !s.trim().is_empty());
            if let Some(next) = tail.next() {
                if !next.starts_with("== ")
                    || next == "== check-public"
                    || tail.any(|l| {
                        l.starts_with("Public verification directory:")
                            || l.starts_with("Public HTTPS SHA256")
                            || l.starts_with("== check-public")
                    })
                {
                    return None;
                }
            }
            return Some(Check {
                at: 0,
                directory: dir.into(),
                sample: sample.into(),
                files,
            });
        }
        let mut parts = line.split_whitespace();
        if parts.next()? != "OK" {
            return None;
        }
        let (nth, n) = parts.next()?.split_once('/')?;
        let n = n.parse::<usize>().ok()?;
        if !(1..=128).contains(&n)
            || (count != 0 && count != n)
            || nth.parse::<usize>().ok()? != files.len() + 1
        {
            return None;
        }
        count = n;
        let path = parts.next()?;
        if path.len() > 256 || !path.split('/').all(part) || parts.next()? != "200" {
            return None;
        }
        // The transfer length can be compressed. Match the file names,
        // then compare the actual bytes with the SHA-256 manifest below.
        let wire = parts.next()?.parse::<u64>().ok()?;
        if wire == 0 || parts.next()? != "bytes" || !files.insert(path.to_owned()) {
            return None;
        }
        if let Some(time) = parts.next() {
            let seconds = time.strip_suffix('s')?.parse::<f64>().ok()?;
            if !seconds.is_finite() || seconds < 0. || parts.next().is_some() {
                return None;
            }
        }
    }
    None
}

fn verify(base: &Path, check: &Check, budget: &mut u64) -> Option<()> {
    if !storage::directory(base).ok()? {
        return None;
    }
    let manifest: BTreeMap<String, String> =
        storage::read_json(&base.join("manifest.json"), 64 * 1024).ok()?;
    if manifest.is_empty() || manifest.len() != check.files.len() {
        return None;
    }
    for name in &check.files {
        let expected = manifest.get(name)?;
        if expected.len() != 64
            || !expected.bytes().all(|c| c.is_ascii_hexdigit())
            || !name.split('/').all(part)
        {
            return None;
        }
        for dir in ["public", check.sample.as_str()] {
            let path = base.join(dir).join(name);
            if !storage::directory(path.parent()?).ok()? {
                return None;
            }
            let size = path.symlink_metadata().ok()?.len();
            *budget = budget.checked_sub(size)?;
            let before = file_cache::stamp(&path)?;
            let digest = file_cache::read(&path, "project-delivery", size, || {
                let mut hasher = Sha256::new();
                let mut file = storage::open_regular(&path).ok()?.take(size + 1);
                if std::io::copy(&mut file, &mut hasher).ok()? != size {
                    return None;
                }
                Some(format!("{:x}", hasher.finalize()))
            })?;
            if file_cache::stamp(&path) != Some(before) || &digest != expected {
                return None;
            }
        }
    }
    Some(())
}

fn verifications(sessions: &[Value], since: i64) -> Vec<(String, Check)> {
    let mut results = Vec::new();
    let Some(root) = crate::myagents::home_dir().map(|h| h.join("sessions-v2")) else {
        return results;
    };
    if !storage::directory(&root).unwrap_or_default() {
        return results;
    }
    let Some(allowed) = root.parent().and_then(crate::myagents::receipt_sources) else {
        return results;
    };
    let mut seen = HashSet::new();
    let mut ambiguous = HashSet::new();
    for s in sessions.iter().filter(|s| s["agent"] == "myagents") {
        if !seen.insert(field(s, "id")) {
            ambiguous.insert(field(s, "id"));
        }
    }
    let mut budget = 128 * MIB;
    for s in sessions
        .iter()
        .filter(|s| {
            s["agent"] == "myagents"
                && eligible(s)
                && allowed.contains(field(s, "id"))
                && crate::follow::stamp(&s["updated_at"]) > since
        })
        .take(64)
    {
        let id = field(s, "id");
        if ambiguous.contains(id) || id.len() != 36 || uuid::Uuid::parse_str(id).is_err() {
            continue;
        }
        let path = root.join(format!("{id}.jsonl"));
        let Some(before) = file_cache::stamp(&path) else {
            continue;
        };
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if meta.len() > (16 * MIB).min(budget) {
            continue;
        }
        budget -= meta.len();
        let checks = file_cache::read(&path, "delivery-receipts", id, || {
            let file = crate::myagents::open_v2(&root, id)?;
            checks(file.take(meta.len()), id)
        });
        if file_cache::stamp(&path) == Some(before) {
            for check in checks.unwrap_or_default() {
                results.push((id.to_owned(), check));
            }
        }
    }
    results.sort_by_key(|(_, c)| std::cmp::Reverse(c.at));
    results
}

// V2 operations are deltas. Require a single uninterrupted sequence and
// completed, top-level tool blocks. A reset, removal, contradictory status
// or split payload invalidates its use here. No prompt or reply is decoded.
fn checks(reader: impl Read, id: &str) -> Option<Vec<Check>> {
    use serde_json::value::RawValue;
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Record<'a> {
        kind: Option<&'a str>,
        session_id: Option<&'a str>,
        version: Option<u64>,
        base_revision: Option<u64>,
        #[serde(borrow)]
        batch: Option<Batch<'a>>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Batch<'a> {
        from_revision: u64,
        revision: u64,
        mode: &'a str,
        operations: Vec<Op<'a>>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Op<'a> {
        kind: &'a str,
        message_id: Option<&'a str>,
        block_id: Option<&'a str>,
        field: Option<&'a str>,
        offset: Option<u64>,
        target: Option<&'a str>,
        subagent_tool_id: Option<&'a RawValue>,
        text: Option<&'a RawValue>,
        block: Option<&'a RawValue>,
        details: Option<&'a RawValue>,
        turn: Option<&'a RawValue>,
        message: Option<&'a RawValue>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Message<'a> {
        id: &'a str,
        role: &'a str,
        turn_id: Option<&'a str>,
    }
    #[derive(Deserialize)]
    struct Tool<'a> {
        name: &'a str,
        id: &'a str,
    }
    #[derive(Deserialize)]
    struct Block<'a> {
        id: &'a str,
        r#type: &'a str,
        tool: Option<Tool<'a>>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Turn<'a> {
        id: &'a str,
        started_at: &'a str,
        status: &'a str,
    }
    #[derive(Deserialize)]
    struct Output {
        stdout: String,
        interrupted: bool,
    }
    #[derive(Default)]
    struct Call {
        turn: String,
        result: Option<Check>,
        ready: bool,
        done: bool,
        written: bool,
        rejected: bool,
    }
    let mut rev = None;
    let mut turns = HashMap::new();
    let mut messages = HashMap::new();
    let mut calls = HashMap::new();
    let mut tools = HashSet::new();
    super::stream(reader, |line| {
        let r: Record = storage::decode_json(line).ok()?;
        let Some(last) = rev else {
            if r.kind != Some("session-transcript")
                || r.session_id != Some(id)
                || r.version != Some(2)
                || r.base_revision != Some(0)
                || r.batch.is_some()
            {
                return None;
            }
            rev = Some(0u64);
            return Some(());
        };
        let batch = r.batch?;
        if batch.mode != "delta"
            || last.checked_add(1) != Some(batch.from_revision)
            || batch.revision < batch.from_revision
        {
            return None;
        }
        rev = Some(batch.revision);
        for op in batch
            .operations
            .into_iter()
            .filter(|op| op.subagent_tool_id.is_none())
        {
            match op.kind {
                "turn-update" | "turn-start" => {
                    let t: Turn = serde_json::from_str(op.turn?.get()).ok()?;
                    let at = millis(Some(t.started_at));
                    if turns
                        .insert(t.id.to_owned(), (at, t.status == "complete"))
                        .is_some_and(|(old, _)| old != at)
                    {
                        return None;
                    }
                }
                "message-create" => {
                    let m: Message = serde_json::from_str(op.message?.get()).ok()?;
                    if m.role == "assistant"
                        && messages
                            .insert(m.id.to_owned(), m.turn_id?.to_owned())
                            .is_some()
                    {
                        return None;
                    }
                }
                "block-upsert" => {
                    let b: Block = serde_json::from_str(op.block?.get()).ok()?;
                    let Some(t) = b.tool.filter(|t| {
                        b.r#type == "tool_use" && matches!(t.name, "Bash" | "PowerShell")
                    }) else {
                        continue;
                    };
                    let Some(turn) = messages.get(op.message_id?) else {
                        continue;
                    };
                    let key = (op.message_id?.to_owned(), b.id.to_owned());
                    if !tools.insert(t.id.to_owned())
                        || calls.len() >= 4096
                        || calls
                            .insert(
                                key,
                                Call {
                                    turn: turn.clone(),
                                    ..Default::default()
                                },
                            )
                            .is_some()
                    {
                        return None;
                    }
                }
                "text-append" if op.field == Some("result") => {
                    let Some(c) = calls.get_mut(&(op.message_id?.into(), op.block_id?.into()))
                    else {
                        continue;
                    };
                    c.rejected |= !c.ready || c.written || op.offset != Some(0) || c.done;
                    c.written = true;
                    let raw = op.text?.get();
                    if !c.rejected
                        && raw.len() <= 64 * 1024
                        && raw.contains("Public HTTPS SHA256 verified for all")
                    {
                        let text: String = serde_json::from_str(raw).ok()?;
                        if let Ok(output) = serde_json::from_str::<Output>(&text) {
                            if !output.interrupted {
                                c.result = public_check(&output.stdout);
                            }
                        }
                    }
                }
                "block-update" if op.target == Some("tool") => {
                    let Some(c) = calls.get_mut(&(op.message_id?.into(), op.block_id?.into()))
                    else {
                        continue;
                    };
                    let d: Value = serde_json::from_str(op.details?.get()).ok()?;
                    c.ready |= d["inputComplete"] == true;
                    c.rejected |=
                        d["isError"] == true || d["error"].is_string() || d.get("result").is_some();
                    c.done |= d["isLoading"] == false && c.written;
                }
                "text-append" | "block-update" | "message-update" | "content-confirm" => {}
                _ => return None,
            }
        }
        Some(())
    })?;
    Some(
        calls
            .into_values()
            .filter_map(|c| {
                let &(at, done) = turns.get(&c.turn)?;
                if !done || !c.done || c.rejected || at <= 0 {
                    return None;
                }
                let mut check = c.result?;
                check.at = at;
                Some(check)
            })
            .take(64)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROOT: &str = "D:/Work/Orchid";
    const DIR: &str = "D:/Work/Orchid/out/site/v2.3.4-abcdef123456";
    #[test]
    fn titles_versions_and_ambiguous_paths_cannot_supply_a_build() {
        let good = format!("{DIR}/public/");
        assert_eq!(reference(&good, ROOT).unwrap().1, "v2.3.4-abcdef123456");
        for bad in [
            good.replace("Orchid", "OrchidTwo"),
            good.replace("site", "../other"),
            good.replace("site", ".ssh"),
            good.replace("-abcdef123456", ""),
            "v2.3.4-abcdef123456".to_owned(),
            format!("{good}\n{}", good.replace("site", "other")),
        ] {
            assert!(reference(&bad, ROOT).is_none(), "{bad}");
        }
    }
    #[test]
    fn only_complete_unique_successful_results_qualify() {
        let good=format!("Public verification directory: {DIR}/live-1\nOK 1/2 page.html 200 120 bytes\nOK 2/2 img/icon.png 200 90 bytes\nPublic HTTPS SHA256 verified for all 2 assets");
        assert_eq!(public_check(&good).unwrap().files.len(), 2);
        assert!(public_check(&format!("{good}\n== another check\n...")).is_some());
        for bad in [
            format!("{good}\nFAIL incomplete transfer"),
            format!("{good}\n== check-public\n{good}"),
            good.replace("120 bytes", "120 bytes ERROR"),
            good.replace("120 bytes", "0 bytes"),
            good.replace("1/2", "2/2"),
            good.replace("img/icon.png", "page.html"),
            good.replace("img/", "../"),
            good.replace("2 assets", "3 assets"),
            good.replace("200", "404"),
            good.replace("https", "FTP").replace("HTTPS", "FTP"),
            good.replace("live-1", "../tmp"),
        ] {
            assert!(public_check(&bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn matching_receipt_needs_both_real_file_copies_and_a_manifest() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("trellis-check-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let base = dir.canonicalize().unwrap();
        let src = base.join("public");
        let sample = base.join("live-1");
        let check = public_check(&format!("Public verification directory: {DIR}/live-1\nOK 1/1 page.html 200 2 bytes 0.12s\nPublic HTTPS SHA256 verified for all 1 assets")).unwrap();
        fs::create_dir(&src).unwrap();
        fs::create_dir(&sample).unwrap();
        let file = "page.html";
        let digest = format!("{:x}", Sha256::digest(b"approved"));
        fs::write(
            base.join("manifest.json"),
            format!(r#"{{"page.html":"{digest}"}}"#),
        )
        .unwrap();
        fs::write(src.join(file), "approved").unwrap();
        let matches = |mut limit| verify(&base, &check, &mut limit).is_some();
        assert!(!matches(100));
        fs::write(sample.join(file), "different").unwrap();
        assert!(!matches(100));
        fs::write(sample.join(file), "approved").unwrap();
        assert!(matches(100));
        assert!(!matches(15));
        fs::write(src.join(file), "changed").unwrap();
        assert!(!matches(100));
        fs::remove_dir_all(dir).unwrap();
        assert!(site_request("官网先在本机构建，之后由同事上线"));
        assert!(!site_request("比如网站已经上线"));
        assert!(!site_request("请检查本季度账单"));
    }
    #[test]
    fn same_document_across_clients_is_a_lead_not_approval() {
        let sessions = vec![
            serde_json::json!({"agent":"codex","id":"a"}),
            serde_json::json!({"agent":"workbuddy","id":"b"}),
        ];
        let mut records = HashMap::new();
        for (i, body) in [
            "季报已生成。尚未提交。\nD:/Work/Orchid/reports/预算.xlsx",
            "已提交季报。\nD:/Work/Orchid/reports/预算.xlsx",
        ]
        .iter()
        .enumerate()
        {
            let mut r = Reading::default();
            let key = r.request(10 + i as i64, "请处理本季度预算表格").unwrap();
            r.answer(key, 100 + i as i64, body, ROOT);
            records.insert(i, r);
        }
        link(&sessions, &mut records);
        let w = &records[&0].work[0];
        assert!(!w.pending.is_empty());
        assert_eq!(w.artifact, "reports/预算.xlsx");
        let later = w.later.as_ref().unwrap();
        assert!(!later.checked && later.agent == "workbuddy" && later.session == "b");
    }
}
