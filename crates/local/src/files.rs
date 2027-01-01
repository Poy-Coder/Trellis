//! Shared filesystem boundary for local writes, including Windows junctions.
use crate::storage;
use anyhow::{ensure, Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Write,
    path::{Component, Path, PathBuf},
};
pub fn hash(s: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(s.as_ref()))
}
pub fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
pub fn name(s: &str) -> Result<&str> {
    ensure!(
        !s.is_empty()
            && s.len() <= 192
            && !s.starts_with(['.', '-'])
            && !s.ends_with(['.', ' '])
            && s.chars().all(|c| c.is_alphanumeric() || " -_.".contains(c)),
        "无效名称 {s:?}"
    );
    let stem = s.split('.').next().unwrap().trim().to_ascii_uppercase();
    ensure!(
        !matches!(stem.as_str(), "CON" | "NUL" | "AUX" | "PRN")
            && !(stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))),
        "保留名称"
    );
    Ok(s)
}
pub fn path(root: &Path, rel: &Path) -> Result<PathBuf> {
    ensure!(
        root.is_absolute()
            && !rel.as_os_str().is_empty()
            && rel.components().all(|p| matches!(p, Component::Normal(_))),
        "路径必须在授权目录内"
    );
    for c in rel.components() {
        let s = c.as_os_str().to_str().context("路径编码")?;
        ensure!(
            !s.contains([':', '\\', '\0'])
                && !s.ends_with(['.', ' '])
                && !s.chars().any(char::is_control),
            "不安全的路径"
        );
    }
    let p = root.join(rel);
    check(&p)?;
    Ok(p)
}
pub fn check(p: &Path) -> Result<()> {
    ensure!(
        p.is_absolute() && !p.components().any(|c| matches!(c, Component::ParentDir)),
        "需要绝对路径且不能回退"
    );
    let parent = p.parent().context("不接受磁盘根目录")?;
    if storage::directory(parent)? {
        match fs::symlink_metadata(p) {
            Ok(meta) => {
                storage::regular(p, meta.is_dir())?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
pub fn dir(p: &Path) -> Result<()> {
    if !storage::directory(p)? {
        fs::create_dir_all(p)?;
        ensure!(storage::directory(p)?, "目录不可用");
    }
    Ok(())
}
pub fn atomic(p: &Path, bytes: impl AsRef<[u8]>) -> Result<()> {
    stage(p, bytes)?.persist(p)?;
    Ok(())
}
pub fn stage(p: &Path, bytes: impl AsRef<[u8]>) -> Result<tempfile::NamedTempFile> {
    check(p)?;
    let parent = p.parent().unwrap();
    dir(parent)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".trellis-")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    tmp.write_all(bytes.as_ref())?;
    tmp.as_file().sync_all()?;
    if p.try_exists()? {
        ensure!(storage::regular(p, false)?, "不能替换目录");
        tmp.as_file()
            .set_permissions(fs::metadata(p)?.permissions())?;
    }
    Ok(tmp)
}
pub fn save(p: &Path, value: &impl Serialize) -> Result<()> {
    atomic(p, serde_json::to_vec_pretty(value)?)
}
pub fn text(p: &Path) -> Result<String> {
    check(p)?;
    storage::read_text(p, 64 * 1024 * 1024)
}
pub fn load<T: DeserializeOwned>(p: &Path) -> Result<T> {
    Ok(serde_json::from_str(&text(p)?)?)
}
pub fn lines<T: DeserializeOwned>(p: &Path) -> Result<Vec<T>> {
    check(p)?;
    if !p.try_exists()? {
        return Ok(vec![]);
    }
    text(p)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|s| Ok(serde_json::from_str(s)?))
        .collect()
}
pub fn jsonl<T: Serialize>(p: &Path, rows: &[T]) -> Result<()> {
    stage_jsonl(p, rows)?.persist(p)?;
    Ok(())
}
pub fn stage_jsonl<T: Serialize>(p: &Path, rows: &[T]) -> Result<tempfile::NamedTempFile> {
    let mut bytes = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut bytes, row)?;
        bytes.push(b'\n');
    }
    stage(p, bytes)
}
pub fn children(dir: &Path) -> Result<Vec<PathBuf>> {
    if !storage::directory(dir)? {
        return Ok(vec![]);
    }
    let mut list = Vec::new();
    for item in fs::read_dir(dir)? {
        let p = item?.path();
        check(&p)?;
        list.push(p);
    }
    list.sort();
    Ok(list)
}
pub fn lock(p: &Path) -> Result<File> {
    check(p)?;
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(p)?;
    f.lock()?;
    Ok(f)
}
pub fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
pub fn clean(s: &str, n: usize) -> String {
    let s = crate::privacy::scrub(s);
    clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), n)
}
pub fn plain(s: &str) -> Result<()> {
    ensure!(
        !crate::privacy::sensitive(s)
            && !s.contains('\0')
            && !(s.contains("://") && s.contains('@')),
        "请移除凭据、密钥或带身份信息的 URL"
    );
    Ok(())
}
