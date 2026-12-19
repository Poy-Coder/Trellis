//! Explicit, local comparisons. Return opaque ID sets or structural counts.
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

fn verified<'a>(snapshot: &'a Value, p: &Value) -> Result<Vec<&'a Value>> {
    let refs = rows(&p["files"]);
    ensure!(
        p.as_object().is_some_and(|obj| obj.len() == 1) && (2..=32).contains(&refs.len()),
        "一次仅可比对 2 至 32 份已核实的文档"
    );
    let mut ids = BTreeSet::new();
    let mut types = BTreeSet::new();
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
        let ext =
            trellis_local::documents::extension(field(row, "name")).context("只支持本机文档")?;
        ensure!(
            doc["ext"] == ext && doc["guard"] != "incomplete",
            "缺少文档信息，未比对"
        );
        types.insert(ext);
        ensure!(row["size"].is_u64(), CHANGED);
        verified.push(row);
    }
    ensure!(types.len() == 1, "请选择相同格式的文档");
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

#[cfg(test)]
mod tests {
    use super::*;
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
