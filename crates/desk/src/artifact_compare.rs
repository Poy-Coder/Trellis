//! Local comparisons of verified documents. Return opaque ID sets or structural counts.
//! The request cannot supply a path, expected digest, or bytes to compare.
use super::{check, field, metadata, rows};
use crate::delegation::hash;
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io::Read,
    time::SystemTime,
};

const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_READ: u64 = 256 * 1024 * 1024;
const CHANGED: &str = "文档、引用或保留条件已变化，请重新核对";

#[path = "artifact_diff.rs"]
mod diff;

fn check_handle(file: &File, row: &Value) -> Result<SystemTime> {
    let path = field(row, "path");
    let (identity, linked) = check::opened_identity(file).context(CHANGED)?;
    ensure!(!linked, "存在硬链接，不读取文档内容");
    let info = file.metadata().context(CHANGED)?;
    let changed = info.modified().context(CHANGED)?;
    let at = DateTime::<Utc>::from(changed).to_rfc3339_opts(SecondsFormat::Millis, true);
    ensure!(
        info.is_file()
            && info.len() <= MAX_FILE
            && metadata(path) == Some((info.len(), Some(at.clone())))
            && check::identity(path) == Some((identity.clone(), false))
            && row["stamp"]
                == hash(json!([
                    row["id"],
                    identity,
                    info.len(),
                    at,
                    row["group_ref"],
                    row["policy"]
                ])),
        CHANGED
    );
    Ok(changed)
}
fn open(row: &Value) -> Result<(File, SystemTime)> {
    let path = field(row, "path");
    ensure!(metadata(path).is_some(), CHANGED);
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .share_mode(1);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .context("有文件正被占用或不可读，未完成比对")?;
    let time = check_handle(&file, row)?;
    Ok((file, time))
}

fn common_type<'a>(files: &[&'a Value]) -> Result<&'a str> {
    let first = files.first().context("请先选择文档")?;
    let ext = field(&first["document"], "ext");
    for row in files {
        let doc = &row["document"];
        let kind =
            trellis_local::documents::extension(field(row, "name")).context("只支持本机文档")?;
        ensure!(
            doc["ext"] == kind && doc["guard"] != "incomplete",
            "缺少文档信息，未比对"
        );
        ensure!(kind == ext, "请选择相同格式的文档");
        ensure!(row["size"].is_u64(), CHANGED);
    }
    Ok(ext)
}

pub(crate) fn comparison_options(files: &[&Value]) -> (bool, bool) {
    if !(2..=32).contains(&files.len()) {
        return (false, false);
    }
    let Ok(ext) = common_type(files) else {
        return (false, false);
    };
    let differences = files.len() == 2
        && diff::limit(ext).is_some_and(|max| {
            files
                .iter()
                .all(|f| f["size"].as_u64().is_some_and(|n| n <= max))
        });
    (true, differences)
}

fn verified<'a>(snapshot: &'a Value, p: &Value) -> Result<Vec<&'a Value>> {
    let refs = rows(&p["files"]);
    ensure!(
        p.as_object().is_some_and(|obj| obj.len() == 1) && (2..=32).contains(&refs.len()),
        "一次仅可比对 2 至 32 份已核实的文档"
    );
    let mut ids = BTreeSet::new();
    let mut verified = Vec::with_capacity(refs.len());
    for pick in refs {
        let id = field(pick, "id");
        ensure!(
            !id.is_empty() && ids.insert(id) && pick.as_object().is_some_and(|obj| obj.len() == 3),
            "请勿重复选择文档"
        );
        let mut hits = rows(&snapshot["items"])
            .iter()
            .filter(|row| row["id"] == id);
        let row = hits.next().context(CHANGED)?;
        let doc = &row["document"];
        ensure!(
            hits.next().is_none()
                && row["stamp"].is_string()
                && pick["stamp"] == row["stamp"]
                && doc["revision"].is_string()
                && pick["revision"] == doc["revision"],
            CHANGED
        );
        verified.push(row);
    }
    common_type(&verified)?;
    Ok(verified)
}

pub(super) fn difference(snapshot: &Value, p: &Value) -> Result<Value> {
    let rows = verified(snapshot, p)?;
    ensure!(rows.len() == 2, "请选择两份文档查看差异");
    let ext = field(&rows[0]["document"], "ext");
    let max = diff::limit(ext).context("此格式仅支持逐字节比对")?;
    ensure!(
        rows.iter().all(|r| r["size"].as_u64().unwrap() <= max),
        "文件过大，差异提示仅支持每份 4 MiB 以内的文本或 16 MiB 以内的 Office 文档"
    );
    let mut files = Vec::new();
    let mut content = Vec::new();
    for row in &rows {
        let (mut file, time) = open(row)?;
        let size = row["size"].as_u64().unwrap();
        let mut bytes = Vec::with_capacity(size as usize);
        let read = (&mut file)
            .take(size + 1)
            .read_to_end(&mut bytes)
            .context("文档读取失败")?;
        ensure!(read as u64 == size, CHANGED);
        files.push((row, file, time));
        content.push(bytes);
    }
    let result = diff::summary(ext, &content[0], &content[1])?;
    for (row, file, time) in &files {
        ensure!(check_handle(file, row)? == *time, CHANGED);
    }
    Ok(result)
}

pub(super) fn documents(snapshot: &Value, p: &Value) -> Result<Value> {
    let mut sizes = BTreeMap::<u64, Vec<&Value>>::new();
    for row in verified(snapshot, p)? {
        sizes
            .entry(row["size"].as_u64().unwrap())
            .or_default()
            .push(row);
    }
    sizes.retain(|_, v| v.len() > 1);
    ensure!(
        sizes.keys().all(|n| *n <= MAX_FILE)
            && sizes.iter().map(|(n, v)| *n * v.len() as u64).sum::<u64>() <= MAX_READ,
        "单份最多 64 MB，每次最多读取 256 MB，请分批比对"
    );
    let mut handles = Vec::new();
    let mut same = BTreeMap::<[u8; 32], Vec<&str>>::new();
    for (size, files) in sizes {
        for row in files {
            let (mut file, time) = open(row)?;
            let mut digest = Sha256::new();
            let mut limited = (&mut file).take(size + 1);
            let n = std::io::copy(&mut limited, &mut digest).context("文档读取失败，未完成比对")?;
            ensure!(n == size, CHANGED);
            same.entry(digest.finalize().into())
                .or_default()
                .push(field(row, "id"));
            handles.push((row, file, time));
        }
    }
    for (row, file, time) in &handles {
        ensure!(check_handle(file, row)? == *time, CHANGED);
    }
    let mut sets: Vec<_> = same.into_values().filter(|group| group.len() > 1).collect();
    sets.sort();
    Ok(json!({"sets":sets,"read":handles.len()}))
}

/// A visit to Cleanup is a bounded, local check, not part of the 20s refresh.
/// Read only same-type, same-size, independently verified documents. Results
/// are advisory; neither paths, bytes nor hashes are made available to a model.
pub(crate) fn similar_documents(snapshot: &Value) -> Value {
    const BUDGET: u64 = 64 * 1024 * 1024;
    let mut buckets = BTreeMap::<(u64, &str, &str), Vec<&Value>>::new();
    let mut seen = BTreeSet::new();
    for row in rows(&snapshot["items"]) {
        let doc = &row["document"];
        let Some(n) = row["size"].as_u64().filter(|n| *n > 0) else {
            continue;
        };
        if doc["guard"] != ""
            || row["shared"] == true
            || row["kept"] == true
            || row["share_name"] != true
            || !doc["revision"].is_string()
            || field(row, "owner").is_empty()
            || field(row, "id").is_empty()
            || !seen.insert(field(row, "id"))
        {
            continue;
        }
        buckets
            .entry((n, field(doc, "ext"), field(row, "owner")))
            .or_default()
            .push(row);
    }
    let mut budget = BUDGET;
    let mut slots = 256;
    let mut sets = Vec::new();
    let mut skipped = 0;
    let mut read = 0;
    for ((size, _, _), files) in buckets.into_iter().filter(|(_, files)| files.len() > 1) {
        let cost = size.saturating_mul(files.len() as u64);
        if files.len() > 32 || files.len() > slots || cost > budget {
            skipped += files.len();
            continue;
        }
        slots -= files.len();
        budget -= cost;
        let refs: Vec<_> = files.iter().map(|f| super::file_pick(f)).collect();
        match documents(snapshot, &json!({"files":refs})) {
            Ok(v) => {
                sets.extend_from_slice(rows(&v["sets"]));
                read += files.len();
            }
            Err(_) => skipped += files.len(),
        }
    }
    json!({"sets":sets,"read":read,"skipped":skipped})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn cleanup_checks_bytes_only_for_eligible_peers_and_rejects_changed_files() -> Result<()> {
        use std::fs;
        let root = std::env::temp_dir();
        #[cfg(target_os = "macos")]
        let root = root.canonicalize()?;
        let dir = root.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir)?;
        let make = |id: &str, body: &[u8]| -> Result<Value> {
            let name = format!("{id}.md");
            let path = dir.join(&name);
            fs::write(&path, body)?;
            let local = path.to_str().context("temporary path")?;
            let (size, at) = metadata(local).context("test document")?;
            let (identity, linked) = check::identity(local).context("test identity")?;
            assert!(!linked);
            let stamp = hash(json!([id, identity, size, at, "g", "unknown"]));
            Ok(
                json!({"id":id,"owner":"codex","name":name,"path":local,"size":size,"stamp":stamp,
                "group_ref":"g","policy":"unknown","share_name":true,
                "document":{"revision":"r","guard":"","ext":"md"}}),
            )
        };
        let mut files = vec![make("a", b"one")?, make("b", b"one")?, make("c", b"two")?];
        for id in ["kept", "shared", "guarded", "other", "private"] {
            let mut row = make(id, b"one")?;
            match id {
                "kept" | "shared" => row[id] = json!(true),
                "guarded" => row["document"]["guard"] = json!("protected"),
                "other" => row["owner"] = json!("other"),
                _ => row["share_name"] = json!(false),
            }
            files.push(row);
        }
        let snap = json!({"items":files});
        let same = similar_documents(&snap);
        fs::write(dir.join("b.md"), b"changed")?;
        let changed = similar_documents(&snap);
        for f in &files {
            fs::remove_file(dir.join(field(f, "name")))?;
        }
        fs::remove_dir(dir)?;
        assert_eq!(same, json!({"sets":[["a","b"]],"read":3,"skipped":0}));
        assert_eq!(changed, json!({"sets":[],"read":0,"skipped":3}));
        Ok(())
    }

    #[test]
    fn only_verified_same_type_and_unchanged_references_are_accepted() {
        let row = |id: &str, ext: &str, size: u64| {
            json!({
                "id":id,"name":format!("{id}.{ext}"),"size":size,"stamp":"now",
                "document":{"revision":"r","guard":"","ext":ext}
            })
        };
        let a = json!({"id":"a","stamp":"now","revision":"r"});
        let b = json!({"id":"b","stamp":"now","revision":"r"});
        let snap = json!({"items":[row("a","md",9),row("b","md",10)]});
        let input = json!({"files":[a,b]});
        let md = row("a", "md", 9);
        let pdf = row("b", "pdf", 10);
        assert_eq!(
            comparison_options(&[&md, &row("b", "md", 10)]),
            (true, true)
        );
        assert_eq!(comparison_options(&[&md, &pdf]), (false, false));
        assert_eq!(
            comparison_options(&[&pdf, &row("c", "pdf", 9)]),
            (true, false)
        );
        // No file is opened to distinguish different sizes.
        assert_eq!(
            documents(&snap, &input).unwrap(),
            json!({"sets":[],"read":0})
        );
        for bad in [
            json!({"files":[a,b],"path":"elsewhere"}),
            json!({"files":[a,a]}),
            json!({"files":[b]}),
            json!({"files":[a,{"id":"b","stamp":"now","revision":"r","path":"elsewhere"}]}),
            json!({"files":[a,{"id":"b","stamp":"then","revision":"r"}]}),
            json!({"files":[a,{"id":"b","stamp":"now","revision":"old"}]}),
            json!({"files":[a,{"id":"c","stamp":"now","revision":"r"}]}),
        ] {
            assert!(verified(&snap, &bad).is_err());
        }
        for ext in ["exe", "docx"] {
            let other = json!({"items":[row("a","md",9),row("b",ext,10)]});
            assert!(verified(&other, &input).is_err());
        }
        let huge = json!({"items":[row("a","md",MAX_FILE+1),row("b","md",MAX_FILE+1)]});
        assert!(documents(&huge, &input)
            .unwrap_err()
            .to_string()
            .contains("64 MB"));
        assert!(difference(&huge, &input)
            .unwrap_err()
            .to_string()
            .contains("文件过大"));
    }
}
