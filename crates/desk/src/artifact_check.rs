//! Work with verified file metadata only. Attribution is computed before any
//! UI filter so hiding a second source cannot turn shared work into private work.
use super::{field, rows};
use crate::delegation::{hash, shareable, supported, thread, workspace_label};
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

#[cfg(windows)]
pub(super) fn identity(path: &str) -> Option<(String, bool)> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES};
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .share_mode(7)
        .open(path)
        .ok()?;
    opened_identity(&file)
}
#[cfg(windows)]
pub(super) fn opened_identity(file: &std::fs::File) -> Option<(String, bool)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    if info.dwFileAttributes & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0
        || (info.nFileIndexLow == 0 && info.nFileIndexHigh == 0)
    {
        return None;
    }
    Some((
        format!(
            "{}:{}:{}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        ),
        info.nNumberOfLinks > 1,
    ))
}
#[cfg(target_os = "macos")]
pub(super) fn identity(path: &str) -> Option<(String, bool)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(path).ok()?;
    if !m.is_file() {
        return None;
    }
    Some((format!("{}:{}", m.dev(), m.ino()), m.nlink() > 1))
}
#[cfg(target_os = "macos")]
pub(super) fn opened_identity(file: &std::fs::File) -> Option<(String, bool)> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().ok()?;
    m.is_file()
        .then(|| (format!("{}:{}", m.dev(), m.ino()), m.nlink() > 1))
}
#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn identity(_: &str) -> Option<(String, bool)> {
    None
}
#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn opened_identity(_: &std::fs::File) -> Option<(String, bool)> {
    None
}

pub(super) fn pin_ref(path: &str) -> String {
    hash(json!([
        "keep",
        if super::drive(path) {
            path.to_lowercase()
        } else {
            path.to_owned()
        }
    ]))
}
pub(super) fn enrich(snapshot: &mut Value, state: &Value) {
    enrich_with(snapshot, state, identity)
}
fn enrich_with(
    snapshot: &mut Value,
    state: &Value,
    identify: impl Fn(&str) -> Option<(String, bool)>,
) {
    let mut unique: Vec<(Value, Option<String>, bool)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let sessions: HashMap<_, _> = rows(&state["sessions"])
        .iter()
        .map(|s| ((field(s, "agent"), field(s, "id")), s))
        .collect();
    let manual: HashSet<_> = rows(&state["local"]["kept_files"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut protected = HashSet::new();
    let mut keep_sessions = HashSet::new();
    let mut keep_roots = HashSet::new();
    // An idle client is not evidence that a particular document was accepted.
    // Keep explicit completion separate from the ordinary file retention policy.
    let mut finished = HashSet::new();
    for task in rows(&state["hub"]["tasks"])
        .iter()
        .filter(|t| t["status"] == "done")
    {
        finished.insert(field(task, "id").to_owned());
    }
    for (list, reviewed) in [
        (&state["review"]["items"], true),
        (&state["extracted"], false),
    ] {
        for t in rows(list) {
            let session = if reviewed { "" } else { field(t, "session") };
            let id = format!("auto:{}", json!([t["agent"], session, t["key"]]));
            let status = state["local"]["flags"][&id]
                .as_str()
                .filter(|s| *s != "hidden")
                .unwrap_or_else(|| field(t, "status"));
            if status == "done" {
                finished.insert(id);
            } else if !field(t, "session").is_empty() {
                keep_sessions.insert((field(t, "agent"), field(t, "session")));
            }
        }
    }
    finished.remove("");
    for item in rows(&state["local"]["upkeep"])
        .iter()
        .filter(|x| matches!(field(x, "state"), "active" | "paused"))
    {
        for r in rows(&item["refs"]) {
            let key = field(r, "id");
            if !key.is_empty() {
                protected.insert(key);
            }
            if r["kind"] == "session" {
                keep_sessions.insert((field(r, "agent"), key));
            }
            if let Some(v) = r["workspace"].as_str().filter(|s| !s.is_empty()) {
                keep_roots.insert(v);
            }
        }
    }
    for t in rows(&state["hub"]["tasks"])
        .iter()
        .filter(|t| t["status"] != "done")
    {
        protected.insert(field(t, "id"));
        if !field(t, "session_ref").is_empty() {
            keep_sessions.insert((field(t, "driver_agent"), field(t, "session_ref")));
        }
    }
    for link in rows(&state["local"]["links"]) {
        if protected.contains(field(link, "task")) {
            keep_sessions.insert((field(link, "agent"), field(link, "session")));
        }
    }
    for t in state["local"]["pauses"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
    {
        keep_sessions.insert((field(t, "agent"), field(t, "session")));
    }
    protected.remove("");
    for mut f in snapshot["items"]
        .take()
        .as_array_mut()
        .into_iter()
        .flatten()
        .map(Value::take)
    {
        if let Some((key, linked)) = identify(field(&f, "path")) {
            if let Some(&index) = seen.get(&key) {
                let (first, _, shared) = &mut unique[index];
                *shared = true;
                if let Some(all) = first["sources"].as_array_mut() {
                    for s in rows(&f["sources"]) {
                        if !all.contains(s) && all.len() < super::SOURCE_LIMIT {
                            all.push(s.clone())
                        }
                    }
                }
                continue;
            }
            seen.insert(key.clone(), unique.len());
            unique.push((f, Some(key), linked));
        } else {
            unique.push((f.take(), None, false))
        }
    }
    let system = std::env::var("SystemDrive").ok().unwrap_or_default();
    let mut result = vec![];
    for (mut f, identity, linked) in unique {
        let sources = rows(&f["sources"]);
        let owners: BTreeSet<_> = sources.iter().map(|s| field(s, "agent")).collect();
        let owner = if owners.len() == 1 {
            *owners.first().unwrap()
        } else {
            ""
        };
        let keys: BTreeSet<_> = sources
            .iter()
            .filter_map(|s| {
                s["session"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|id| (field(s, "agent"), id))
            })
            .collect();
        let single = keys.len() == 1 && !owner.is_empty();
        let session = if single {
            sessions.get(keys.first().unwrap()).copied()
        } else {
            None
        };
        let sid = if single { keys.first().unwrap().1 } else { "" };
        let thread_id = thread(owner, sid);
        let shared = keys.len() > 1 || owners.len() > 1 || linked;
        let root = session.map(|s| field(s, "workspace")).unwrap_or_default();
        let directory = sources
            .iter()
            .find(|s| matches!(field(s, "kind"), "cache" | "output"));
        let project = if shared && !single {
            "多处引用"
        } else if root.is_empty() {
            directory
                .and_then(|s| field(s, "title").split(" · ").next())
                .filter(|s| shareable(s, 64))
                .unwrap_or("本机项目")
        } else {
            workspace_label(root)
        };
        let group = if single {
            thread_id.clone()
        } else if shared {
            hash(json!(["shared", keys, owners]))
        } else {
            hash(json!([
                "source",
                owner,
                sources.first().map(|s| (field(s, "kind"), field(s, "id")))
            ]))
        };
        let incomplete = sources.len() >= super::SOURCE_LIMIT
            || rows(&snapshot["partial"]).iter().any(|v| {
                matches!(
                    v.as_str(),
                    Some("路径数量或标识长度" | "单条记录的路径" | "记录文本总量")
                )
            });
        let protected = sources
            .iter()
            .any(|s| protected.contains(field(s, "task")) || protected.contains(field(s, "id")))
            || keys.iter().any(|key| keep_sessions.contains(key))
            || keep_roots.contains(root)
            || session.is_some_and(|s| {
                matches!(
                    field(s, "state"),
                    "running" | "doing" | "active" | "busy" | "waiting"
                )
            });
        let path = field(&f, "path");
        let lower = path.replace('\\', "/").to_lowercase();
        let disk = if super::drive(path) {
            path[..2].to_ascii_uppercase()
        } else if lower.starts_with("/volumes/") {
            path.split('/').nth(2).unwrap_or("本机卷").to_owned()
        } else {
            "本机卷".to_string()
        };
        let backup = [
            "backup",
            "备份",
            "恢复点",
            ".bak",
            ".old",
            "/backups/",
            "/shared/",
            "/共享/",
            "/node_modules/",
            "/toolchains/",
            "/.git/",
            "/交付/",
            "/客户/",
        ]
        .iter()
        .any(|s| lower.contains(s));
        let pin = pin_ref(path);
        let kept = manual.contains(pin.as_str());
        let (policy, reason) = if kept {
            ("keep", "已手动保留此位置，后续盘点也会保留。")
        } else if shared {
            ("keep", "同一文件存在多处来源或硬链接，保留并核对其他用途。")
        } else if protected {
            ("keep", "仍关联未结任务、活跃会话或长期维护，请保留。")
        } else if backup {
            ("keep", "备份、共享依赖或交付位置，需核对用途和留存策略。")
        } else if f["kind"] == "output" {
            ("keep", "正式产物或交付副本，默认保留。")
        } else if f["kind"] == "script" {
            ("keep", "脚本可能仍被任务引用，保留并核对依赖。")
        } else if identity.is_none()
            || !f["modified_at"].is_string()
            || owner.is_empty()
            || incomplete
        {
            ("unknown", "文件标识、日期或来源不完整，仅供手动核实。")
        } else if lower.ends_with(".part") || lower.ends_with(".crdownload") {
            ("unknown", "下载可能尚未结束，请先确认。")
        } else if f["candidate"] == true {
            (
                "candidate",
                "临时文件、日志或构建中间文件，请原端核对清理条件。",
            )
        } else {
            ("unknown", "用途或保留条件未确认，请先核对。")
        };
        let stamp = hash(json!([
            f["id"],
            identity,
            f["size"],
            f["modified_at"],
            group,
            policy
        ]));
        let share_name = shareable(field(&f, "name"), 120);
        let allowed = identity.is_some()
            && supported(owner)
            && !linked
            && !incomplete
            && share_name
            && f["modified_at"].is_string();
        let mut extra = json!({"owner":owner,"thread":thread_id,"group_ref":group,"project":project,"disk":disk,
            "kept":kept,"system":!system.is_empty() && disk.eq_ignore_ascii_case(&system),"policy":policy,"candidate":policy=="candidate",
            "assessment":reason,"shared":shared,"share_name":share_name,"dispatchable":allowed,"stamp":stamp});
        if let Some(ext) = trellis_local::documents::extension(field(&f, "name")) {
            let mut tasks = sources
                .iter()
                .map(|s| field(s, "task"))
                .filter(|s| !s.is_empty())
                .peekable();
            let completed = tasks.peek().is_some() && tasks.all(|t| finished.contains(t));
            let state = if protected {
                "active"
            } else if completed {
                "completed"
            } else if session.is_some_and(|s| s["state"] == "done") {
                "ended"
            } else {
                "unknown"
            };
            let reserved = [
                "/shared/",
                "/共享/",
                "/node_modules/",
                "/toolchains/",
                "/.git/",
                "/交付/",
                "/客户/",
                "/恢复点/",
            ]
            .iter()
            .any(|s| lower.contains(s));
            let guard = if kept {
                "kept"
            } else if shared {
                "shared"
            } else if protected {
                "active"
            } else if incomplete || identity.is_none() || !f["modified_at"].is_string() {
                "incomplete"
            } else if reserved {
                "reserved"
            } else {
                ""
            };
            let revision = hash(json!([stamp, state, guard, ext, owner, allowed]));
            extra["document"] = json!({"ext":ext,"state":state,"guard":guard,"revision":revision});
        }
        f.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        result.push(f);
    }
    snapshot["items"] = json!(result);
    snapshot["checked_at"] = json!(Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn document_completion_requires_a_link_and_yields_to_current_use() {
        let task = format!("auto:{}", json!(["codex", "s", "receipt"]));
        let item = json!({"id":"doc","name":"旧稿.docx","path":"旧稿.docx",
            "kind":"output","size":11,"modified_at":"2026-12-10T10:00:00Z",
            "sources":[{"agent":"codex","id":task,"task":task,"session":"s"}]});
        let mut state = json!({"sessions":[{"agent":"codex","id":"s","state":"done"}],
            "extracted":[{"agent":"codex","session":"s","key":"receipt","status":"doing"}]});
        let get = |state: &Value, item: &Value| {
            let mut snap = json!({"items":[item]});
            enrich_with(&mut snap, state, |_| Some(("fileid".into(), false)));
            snap["items"][0]["document"].clone()
        };
        let active = get(&state, &item);
        assert_eq!(active["guard"], "active");
        state["local"]["flags"][&task] = json!("done");
        let done = get(&state, &item);
        assert_eq!(done["state"], "completed");
        assert_eq!(done["guard"], "");
        assert_ne!(done["revision"], active["revision"]);
        let mut no_link = item.clone();
        no_link["sources"][0]["task"] = json!("");
        assert_eq!(get(&state, &no_link)["state"], "ended");
        state["sessions"][0]["state"] = json!("running");
        assert_eq!(get(&state, &item)["guard"], "active");
        state["local"]["kept_files"] = json!([pin_ref("旧稿.docx")]);
        let held = get(&state, &item);
        assert_eq!(held["guard"], "kept");
        assert_ne!(held["revision"], done["revision"]);
        state["local"]["kept_files"] = json!([]);
        state["sessions"][0]["state"] = json!("done");
        state["local"]["upkeep"] =
            json!([{"state":"paused","refs":[{"kind":"session","agent":"codex","id":"s"}]}]);
        assert_eq!(get(&state, &item)["state"], "active");
    }
    #[test]
    fn identity_shared_maintenance_unreadable_and_keep_reasons() {
        let item = |name: &str, sid: &str| {
            json!({"id":name,"path":name,"name":name,"kind":"log","candidate":true,"size":11,
            "modified_at":"2026-12-10T10:00:00Z","sources":[{"agent":"codex","id":sid,"session":sid}]})
        };
        let mut snapshot = json!({"items":[item("a.log","one"),item("a-link.log","two"),item("build.log","active"),
            item("备份.log","one"),item("blocked.log","one"),item("unit.log","one"),item("open.tmp","task_live"),item("file@example.tmp","one")]});
        let state = json!({"hub":{"tasks":[{"id":"t","driver_agent":"codex","session_ref":"task_live","status":"todo"}]},"local":{"upkeep":[{"state":"active","refs":[{"kind":"session","agent":"codex","id":"active"}]}]}});
        enrich_with(&mut snapshot, &state, |s| match s {
            "a.log" | "a-link.log" => Some(("same".into(), true)),
            "blocked.log" => None,
            _ => Some((s.to_owned(), false)),
        });
        let items = rows(&snapshot["items"]);
        assert_eq!(items.len(), 7);
        assert_eq!(items.iter().filter(|f| f["candidate"] == true).count(), 2);
        assert_eq!(items[0]["shared"], true);
        assert_eq!(items[0]["dispatchable"], false);
        assert_eq!(items[1]["policy"], "keep");
        assert_eq!(items[2]["policy"], "keep");
        assert_eq!(items[3]["policy"], "unknown");
        assert_eq!(items[4]["dispatchable"], true);
        assert_eq!(items[5]["policy"], "keep");
        assert_eq!(items[6]["share_name"], false);
        assert_eq!(items[6]["dispatchable"], false);
    }
}
