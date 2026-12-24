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
        if src.try_exists()? {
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
fn prune(parent: &Path, current: &Path) -> Result<()> {
    let mut earlier = Vec::new();
    for entry in fs::read_dir(parent)?.flatten() {
        let path = entry.path();
        if path == current
            || !entry
                .file_name()
                .to_string_lossy()
                .starts_with("upgrade-rust-")
        {
            continue;
        }
        if regular(&path, true).is_ok() && regular(&path.join(MARKER), false).is_ok() {
            earlier.push((entry.metadata()?.modified()?, path));
        }
    }
    earlier.sort_unstable_by(|a, b| b.cmp(a));
    let mut kept = 0;
    for (_, folder) in earlier {
        if let Ok(entries) = verified(&folder) {
            if kept < 2 {
                kept += 1;
                continue;
            }
            for path in entries {
                fs::remove_file(path)?;
            }
            fs::remove_dir(folder)?;
        }
    }
    Ok(())
}
pub(super) fn create(root: &Path) -> Result<()> {
    #[cfg(windows)]
    let root = trellis_windows_shell::workspace_root(root);
    let data = root.join("data");
    if !data.try_exists()? {
        return Ok(());
    }
    regular(&data, true)?;
    let mut files = vec![];
    for name in names() {
        let file = data.join(&name);
        if file.try_exists()? {
            files.push((name, open(&file)?));
        }
    }
    if files.is_empty() {
        return Ok(());
    }
    let parent = data.join("backups");
    if !parent.try_exists()? {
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
    // A failed retirement must never prevent a verified upgrade.
    let _ = prune(&parent, &folder);
    Ok(())
}
#[test]
fn retain_three_verified_snapshots_and_unrelated_files() -> Result<()> {
    let root = unused(&env::temp_dir());
    let parent = root.join("data/backups");
    let other = parent.join("upgrade-rust-manual");
    fs::create_dir_all(&other)?;
    fs::write(other.join("mine.txt"), b"private")?;
    for value in 0..5 {
        fs::write(root.join("data/desk.db"), [value])?;
        create(&root)?;
    }
    assert_eq!(fs::read(other.join("mine.txt"))?, b"private");
    assert_eq!(fs::read_dir(&parent)?.count(), 4);
    for entry in fs::read_dir(&parent)?.flatten() {
        let path = entry.path();
        if path == other {
            continue;
        }
        for file in verified(&path)? {
            fs::remove_file(file)?
        }
        fs::remove_dir(path)?;
    }
    fs::remove_file(other.join("mine.txt"))?;
    fs::remove_dir(other)?;
    fs::remove_dir(parent)?;
    fs::remove_file(root.join("data/desk.db"))?;
    fs::remove_dir(root.join("data"))?;
    fs::remove_dir(root)?;
    Ok(())
}
