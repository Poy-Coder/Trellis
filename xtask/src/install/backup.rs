//! Closed SQLite files plus their recovery journals form one local backup.
//! Leave foreign, modified or incomplete backups alone.
use super::*;
use std::io::{Seek, SeekFrom};

const MARKER: &str = ".trellis-upgrade-v2.sha256";
fn names() -> Vec<String> {
    let mut files = Vec::new();
    for db in ["trellis.db", "desk.db", "demo.db", "desk-demo.db"] {
        for suffix in ["", "-wal", "-journal"] {
            files.push(format!("{db}{suffix}"));
        }
    }
    files.extend(["history-review.json".into(), "review-roots.json".into()]);
    files
}
fn digest(input: &mut fs::File, name: &str) -> Result<String> {
    input.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    std::io::copy(input, &mut hash)?;
    Ok(format!("{:x}  {name}\n", hash.finalize()))
}
fn open(file: &Path) -> Result<fs::File> {
    regular(file, false)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // No competing writer while taking the snapshot.
    }
    options
        .open(file)
        .context("请先退出工作台与 Hub，再备份数据")
}
fn verified(folder: &Path) -> Result<Vec<PathBuf>> {
    regular(folder, true)?;
    let marker = folder.join(MARKER);
    regular(&marker, false)?;
    let mut sum = String::new();
    let mut entries = vec![];
    for name in names() {
        let src = folder.join(&name);
        if present(&src)? {
            sum.push_str(&digest(&mut open(&src)?, &name)?);
            entries.push(src);
        }
    }
    ensure!(
        !entries.is_empty()
            && fs::read_dir(folder)?.count() == entries.len() + 1
            && fs::metadata(&marker)?.len() == sum.len() as u64
            && fs::read(&marker)? == sum.as_bytes(),
        "保留未能验证的备份"
    );
    entries.push(marker);
    Ok(entries)
}
pub(super) fn create(root: &Path) -> Result<Option<PathBuf>> {
    #[cfg(windows)]
    let root = trellis_windows_shell::workspace_root(root);
    let data = root.join("data");
    if !present(&data)? {
        return Ok(None);
    }
    regular(&data, true)?;
    let mut files = vec![];
    for name in names() {
        let file = data.join(&name);
        if present(&file)? {
            files.push((name, open(&file)?));
        }
    }
    if files.is_empty() {
        return Ok(None);
    }
    let parent = data.join("backups");
    if !present(&parent)? {
        fs::create_dir(&parent)?
    }
    regular(&parent, true)?;
    let folder = parent.join(format!("upgrade-rust-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&folder)?;
    let mut sums = String::new();
    for (name, input) in &mut files {
        let mut dest = fs::File::create_new(folder.join(&*name))?;
        std::io::copy(input, &mut dest)?;
        dest.sync_all()?;
        sums.push_str(&digest(input, name)?);
    }
    fresh(&folder.join(MARKER), sums.as_bytes())?;
    verified(&folder).context("数据备份校验失败，未替换程序")?;
    Ok(Some(folder))
}

// SQLite may create/change shared memory even on a read-only WAL connection.
// Inspect a private copy of the verified snapshot, never open live files in SQLite.
fn old_schema(folder: &Path, name: &str, legacy: bool) -> Result<bool> {
    use rusqlite::{Connection, OpenFlags};
    let scratch = tempfile::tempdir_in(folder.parent().context("缺少备份目录")?)?;
    for suffix in ["", "-wal", "-journal"] {
        let file = format!("{name}{suffix}");
        let src = folder.join(&file);
        if present(&src)? {
            std::io::copy(
                &mut open(&src)?,
                &mut fs::File::create_new(scratch.path().join(file))?,
            )?;
        }
    }
    let db = Connection::open_with_flags(
        scratch.path().join(name),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")?;
    let (generic, specific): (i64, i64) = db.query_row(
        "SELECT count(*) FILTER(WHERE name IN ('tasks','branches')),
                count(*) FILTER(WHERE name IN ('task_dependencies','work_methods_v1','task_cards_v1','task_meta','note_tasks'))
         FROM pragma_table_list WHERE schema='main' AND type='table'", [],
        |r| Ok((r.get(0)?,r.get(1)?)))?;
    // A lone generic name in an unidentified workspace is ambiguous.
    Ok(specific > 0 || generic == 2 || legacy && generic == 1)
}

fn remove_old_db(data: &Path, folder: &Path, name: &str, legacy: bool) -> Result<bool> {
    if !present(&folder.join(name))? || !old_schema(folder, name, legacy).unwrap_or(false) {
        return Ok(false);
    }
    // Re-check the whole family before removing any member. Never use a db* glob.
    let mut paths = Vec::new();
    for suffix in ["", "-wal", "-journal", "-shm"] {
        let file = format!("{name}{suffix}");
        let src = data.join(&file);
        let copy = folder.join(&file);
        if suffix != "-shm" {
            ensure!(present(&src)? == present(&copy)?, "日志已变化");
        }
        if present(&src)? {
            let mut input = open(&src)?;
            if suffix != "-shm" {
                ensure!(
                    digest(&mut input, &file)? == digest(&mut open(&copy)?, &file)?,
                    "数据库已变化"
                );
            }
            paths.push((src, input));
        }
    }
    for (path, input) in paths {
        drop(input);
        regular(&path, false)?;
        fs::remove_file(path)?;
    }
    Ok(true)
}

fn state_file(name: &str) -> bool {
    ["demo.db", "desk-demo.db"].iter().any(|db| {
        matches!(
            name.strip_prefix(db),
            Some("" | "-wal" | "-shm" | "-journal")
        )
    }) || matches!(name, "history-review.json" | "review-roots.json")
        || [
            ("project-comparison-", ".json"),
            ("hubd-demo.", ".log"),
            (".hub-live-", ".session"),
        ]
        .iter()
        .any(|(a, b)| {
            name.strip_prefix(a)
                .and_then(|s| s.strip_suffix(b))
                .is_some_and(|s| !s.is_empty())
        })
}

pub(super) fn retire(root: &Path, legacy: bool, snapshot: Option<&Path>) -> Result<()> {
    let data = root.join("data");
    regular(&data, true)?;
    let parent = data.join("backups");
    let mut old = legacy;
    if let Some(folder) = snapshot {
        // A source checkout can back up its parent workspace, never prune it.
        ensure!(folder.parent() == Some(&parent), "保留安装目录外的数据");
        regular(&parent, true)?;
        verified(folder)?;
        for name in ["trellis.db", "desk.db"] {
            old |= remove_old_db(&data, folder, name, legacy)?;
        }
    }
    if old {
        for e in fs::read_dir(&data)?.flatten() {
            if e.file_name().to_str().is_some_and(state_file) && regular(&e.path(), false).is_ok() {
                fs::remove_file(e.path())?;
            }
        }
        let _ = remove_cache(&data.join("demo-feeds"));
    }
    if present(&parent)? {
        regular(&parent, true)?;
        for e in fs::read_dir(&parent)?.flatten() {
            let path = e.path();
            if !e.file_name().to_string_lossy().starts_with("upgrade-rust-") {
                continue;
            }
            if let Ok(files) = verified(&path) {
                for file in files {
                    regular(&file, false)?;
                    fs::remove_file(file)?;
                }
                fs::remove_dir(path)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn legacy_upgrade_only_retires_identified_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("app");
        install(&example(b"old", b"hub"), &root)?;
        let data = root.join("data");
        fs::create_dir_all(data.join("backups/upgrade-rust-manual"))?;
        fs::write(data.join("backups/upgrade-rust-manual/mine.txt"), b"keep")?;
        fs::write(data.join("desk.db.bak"), b"keep")?;
        fs::write(data.join("history-review.json"), b"{}")?;
        Connection::open(data.join("trellis.db"))?
            .execute_batch("CREATE TABLE tasks(id);CREATE TABLE branches(id);")?;
        Connection::open(data.join("desk.db"))?.execute_batch("CREATE TABLE task_cards_v1(id);")?;
        let earlier = create(&root)?.unwrap();
        change(&root, "--upgrade", &example(b"new", b"new hub"))?;
        for file in ["trellis.db", "desk.db", "history-review.json"] {
            assert!(!data.join(file).exists());
        }
        assert!(!earlier.exists() && !root.join(PREVIOUS).exists());
        for file in ["desk.db.bak", "backups/upgrade-rust-manual/mine.txt"] {
            assert_eq!(fs::read(data.join(file))?, b"keep");
        }
        Ok(())
    }

    #[test]
    fn current_unknown_corrupt_and_view_only_databases_survive() -> Result<()> {
        for sql in [
            "CREATE TABLE desktop_preferences(name);",
            "CREATE TABLE tasks(id);",
            "CREATE VIEW work_methods_v1 AS SELECT 1;",
            "",
        ] {
            let temp = tempfile::tempdir()?;
            let root = temp.path().join("app");
            install(&example(b"current", b"hub"), &root)?;
            let data = root.join("data");
            fs::create_dir(&data)?;
            let path = data.join("desk.db");
            if sql.is_empty() {
                fs::write(&path, b"unknown")?;
            } else {
                Connection::open(&path)?.execute_batch(sql)?;
            }
            let original = fs::read(&path)?;
            change(&root, "--upgrade", &example(b"next", b"next hub"))?;
            assert_eq!(fs::read(&path)?, original);
        }
        Ok(())
    }
}
