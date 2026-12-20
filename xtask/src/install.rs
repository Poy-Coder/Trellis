//! Transactional program replacement. Only known files are moved and only
//! verified backups can be retired. User data never participates in rollback.
use super::*;
mod backup;
const PREVIOUS: &str = ".trellis-previous";
const LEGACY: [&str; 8] = [
    NAMES[0],
    NAMES[1],
    NAMES[2],
    NAMES[3],
    NAMES[4],
    "WebView2Loader.dll",
    "Microsoft-WebView2-LICENSE.txt",
    "Microsoft-WebView2-NOTICE.txt",
];
// SHA256 of the ordered file receipts of the eight original ZIP members.
// No execution, external lookups, or overwrites of partially matching copies.
const LEGACY_SUMS: [&str; 5] = [
    "725b470ba5a46656bcc28178411b3ee1d47de54305dcad2d8aa5e6ddeca681e5", // 0.13.0
    "fcc01ecbc4221cabcf21f7e79eb54d861b9cce4d480b950380641445dbcbaf35", // 0.14.0
    "f75c5b09d62ad6c8fca7fb16e6dea20b042eb8d89bcca140e335204f76721227", // 0.15.0
    "9b678d125dd4f32bdcf4b15122975c40bf70bd97bba1af0209ff023f99272858", // 0.16.0
    "d3628d94eb979634f0c1c39c074a72e30655d4d90003e8205bd99abf870479b9", // 0.17.0
];
fn regular(path: &Path, dir: bool) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        if dir { meta.is_dir() } else { meta.is_file() },
        "目录或文件类型错误"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(meta.file_attributes() & 0x400 == 0, "拒绝在重解析点操作");
    }
    Ok(())
}
fn verify(dir: &Path) -> Result<&'static [&'static str]> {
    regular(dir, true)?;
    let native = dir.join(RECEIPT).try_exists()?;
    let names: &[&str] = if native { &NAMES } else { &LEGACY };
    let mut actual = vec![];
    for name in names {
        let path = dir.join(name);
        regular(&path, false).with_context(|| format!("请检查安装目录中的 {name}"))?;
        ensure!(fs::metadata(&path)?.len() <= MAX_BYTES, "程序文件过大");
        actual.extend(receipt([(*name, fs::read(path)?.as_slice())]));
    }
    if native {
        let path = dir.join(RECEIPT);
        regular(&path, false)?;
        ensure!(
            fs::metadata(&path)?.len() == actual.len() as u64 && fs::read(path)? == actual,
            "程序完整性校验失败，已保留现有文件"
        );
        Ok(&FILES)
    } else {
        let digest = format!("{:x}", Sha256::digest(&actual));
        ensure!(
            LEGACY_SUMS.contains(&digest.as_str()),
            "无法确认旧版来源，已保留现有文件"
        );
        Ok(&LEGACY)
    }
}
pub fn check_install(dir: &Path) -> Result<()> {
    verify(dir).map(drop)
}
fn cleanup(dir: &Path) -> Result<()> {
    for name in verify(dir)? {
        fs::remove_file(dir.join(name))?;
    }
    fs::remove_dir(dir)?;
    Ok(())
}
fn transfer(src: &Path, dst: &Path) -> Result<()> {
    let files = verify(src)?;
    for name in files {
        ensure!(!dst.join(name).try_exists()?, "目标文件已存在")
    }
    let mut moved = Vec::new();
    let result = (|| -> Result<()> {
        for name in files {
            fs::rename(src.join(name), dst.join(name))
                .with_context(|| format!("请退出桌面和 Hub 后重试 · {name}"))?;
            moved.push(name);
        }
        check_install(dst)
    })();
    if result.is_err() {
        for name in moved.into_iter().rev() {
            fs::rename(dst.join(name), src.join(name))
                .context("恢复时遇到文件占用，请保留本目录")?;
        }
    }
    result
}
fn unused(root: &Path) -> PathBuf {
    root.join(format!(".trellis-stage-{}", uuid::Uuid::new_v4()))
}
pub fn change(root: &Path, op: &str, archive: &[u8]) -> Result<()> {
    let root = std::path::absolute(root)?;
    regular(&root, true)?;
    let lock_path = root.join(".trellis-install.lock");
    let lock = fs::File::create_new(&lock_path).context("安装锁已存在，请检查其他安装过程")?;
    let result = replace(&root, op, archive);
    drop(lock);
    fs::remove_file(lock_path)?;
    result
}
fn replace(root: &Path, op: &str, bytes: &[u8]) -> Result<()> {
    let previous = root.join(PREVIOUS);
    let had_previous = previous.try_exists()?;
    if had_previous {
        let files = verify(&previous)?;
        ensure!(
            fs::read_dir(&previous)?.count() == files.len(),
            "旧版备份中存在其他文件，请核对"
        );
    }
    if op == "--rollback" && !root.join(NAMES[0]).try_exists()? {
        transfer(&previous, root)?;
        fs::remove_dir(previous)?;
        return Ok(());
    }
    verify(root)?;
    if op == "--upgrade" || op == "--rollback" {
        backup::create(root)?;
    }
    let staged = unused(root);
    let source = match op {
        "--upgrade" => {
            install(bytes, &staged)?;
            Some(staged.as_path())
        }
        "--rollback" => {
            verify(&previous)?;
            Some(previous.as_path())
        }
        "--uninstall" => None,
        _ => bail!("未知操作"),
    };
    let old = unused(root);
    fs::create_dir(&old)?;
    if let Err(err) = transfer(root, &old) {
        let _ = fs::remove_dir(&old);
        if op == "--upgrade" {
            let _ = cleanup(&staged);
        }
        return Err(err);
    }
    let retired = unused(root);
    let mut put = false;
    let mut backed_up = false;
    let result = (|| -> Result<()> {
        if let Some(source) = source {
            transfer(source, root)?;
            put = true;
        }
        if had_previous {
            fs::rename(&previous, &retired)?;
            backed_up = true;
        }
        fs::rename(&old, &previous)?;
        Ok(())
    })();
    if result.is_err() {
        if backed_up {
            fs::rename(&retired, &previous)?;
        }
        if let Some(source) = source.filter(|_| put) {
            transfer(root, source)?
        }
        transfer(&old, root)?;
        fs::remove_dir(old)?;
        if op == "--upgrade" {
            cleanup(&staged)?
        }
        return result;
    }
    if op == "--upgrade" {
        fs::remove_dir(staged)?
    }
    if had_previous {
        if op == "--rollback" {
            fs::remove_dir(&retired)?
        } else {
            cleanup(&retired)?
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_restore_remove_and_reinstall_keep_work() -> Result<()> {
        let dir = unused(&env::temp_dir());
        let a = example(b"old", b"old-hub");
        let b = example(b"new", b"new-hub");
        install(&a, &dir)?;
        fs::create_dir(dir.join("data"))?;
        let work = dir.join("data/work.db");
        fs::write(&work, b"notes")?;
        change(&dir, "--upgrade", &b)?;
        assert_eq!(fs::read(dir.join(NAMES[1]))?, b"new-hub");
        change(&dir, "--rollback", &b)?;
        assert_eq!(fs::read(dir.join(NAMES[0]))?, b"old");
        change(&dir, "--upgrade", &b)?;
        change(&dir, "--uninstall", &b)?;
        assert!(!dir.join(NAMES[0]).exists());
        change(&dir, "--rollback", &b)?;
        assert_eq!(fs::read(&work)?, b"notes");
        assert_eq!(fs::read(dir.join(NAMES[0]))?, b"new");
        fs::write(dir.join(NAMES[0]), b"changed")?;
        assert!(change(&dir, "--upgrade", &a).is_err());
        assert_eq!(fs::read(dir.join(NAMES[0]))?, b"changed");
        fs::write(dir.join(NAMES[0]), b"new")?;
        fs::remove_file(work)?;
        fs::remove_dir(dir.join("data"))?;
        cleanup(&dir)
    }
}
