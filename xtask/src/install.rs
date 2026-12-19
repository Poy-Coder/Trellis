//! Only the two signed-by-digest payloads and our receipt participate in
//! replacement. No directory tree is copied, traversed or deleted.
use super::*;
pub const RECEIPT: &str = ".trellis-native.sha256";
const PREVIOUS: &str = ".trellis-previous";
const FILES: [&str; 3] = [NAMES[0], NAMES[1], RECEIPT];
pub fn receipt(programs: [&[u8]; 2]) -> Vec<u8> {
    programs
        .into_iter()
        .zip(NAMES)
        .map(|(data, name)| format!("{:x}  {name}\n", Sha256::digest(data)))
        .collect::<String>()
        .into_bytes()
}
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
fn verify(dir: &Path) -> Result<()> {
    regular(dir, true)?;
    for name in FILES {
        regular(&dir.join(name), false)?;
    }
    let bytes = receipt([
        &fs::read(dir.join(NAMES[0]))?,
        &fs::read(dir.join(NAMES[1]))?,
    ]);
    ensure!(
        bytes == fs::read(dir.join(RECEIPT))?,
        "程序完整性校验失败，保留现有文件"
    );
    Ok(())
}
fn cleanup(dir: &Path) -> Result<()> {
    verify(dir)?;
    for name in FILES {
        fs::remove_file(dir.join(name))?;
    }
    fs::remove_dir(dir)?;
    Ok(())
}
fn transfer(src: &Path, dst: &Path) -> Result<()> {
    verify(src)?;
    for name in FILES {
        ensure!(!dst.join(name).try_exists()?, "目标文件已存在")
    }
    let mut moved = Vec::new();
    let result = (|| -> Result<()> {
        for name in FILES {
            fs::rename(src.join(name), dst.join(name))
                .with_context(|| format!("请退出桌面和 Hub 后重试 · {name}"))?;
            moved.push(name);
        }
        verify(dst)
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
        verify(&previous)?;
        ensure!(
            fs::read_dir(&previous)?.count() == FILES.len(),
            "旧版备份中存在其他文件，请核对"
        );
    }
    if op == "--rollback" && !root.join(RECEIPT).try_exists()? {
        transfer(&previous, root)?;
        fs::remove_dir(previous)?;
        return Ok(());
    }
    verify(root)?;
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
        let a = bundle(vec![], [b"old", b"old-hub"]);
        let b = bundle(vec![], [b"new", b"new-hub"]);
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
