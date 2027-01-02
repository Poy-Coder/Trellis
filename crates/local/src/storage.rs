//! Shared source database policy and ordered migrations for our own databases.
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::{Component, Path},
    time::Duration,
};

/// Check the SQL primitives before either process touches a workspace.
pub fn check_runtime() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let available: bool = db
        .query_row("SELECT unixepoch() > 0 AND json_valid('[]')", [], |r| {
            r.get(0)
        })
        .with_context(|| {
            format!(
                "系统 SQLite {} 缺少时间或 JSON 支持，请先更新系统",
                rusqlite::version()
            )
        })?;
    ensure!(available, "系统 SQLite 不支持本地数据库");
    Ok(())
}

pub fn regular(path: &Path, directory: bool) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(meta.file_attributes() & 0x400 == 0, "不支持重解析点");
            }
            ensure!(
                if directory {
                    meta.is_dir()
                } else {
                    meta.is_file()
                },
                "不是常规路径"
            );
            Ok(true)
        }
    }
}

/// Reject device/UNC prefixes before even querying file attributes.
pub fn local_disk(path: &Path) -> Result<()> {
    check_disk(path, true)
}

#[cfg(windows)]
fn supported_drive(kind: u32, fixed: bool) -> bool {
    kind == 3 || (!fixed && matches!(kind, 2 | 5 | 6))
}
#[cfg(windows)]
#[test]
fn discovery_requires_fixed_drive_even_with_a_drive_letter() {
    for kind in 0..=6 {
        assert_eq!(supported_drive(kind, true), kind == 3);
    }
    assert!(!supported_drive(4, false));
}
fn check_disk(path: &Path, _fixed: bool) -> Result<()> {
    ensure!(
        path.is_absolute() && !path.components().any(|p| p == Component::ParentDir),
        "需要本机绝对路径"
    );
    #[cfg(windows)]
    {
        use std::path::Prefix;
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            anyhow::bail!("只支持本机磁盘")
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            anyhow::bail!("不支持 UNC 或设备路径")
        };
        let drive = [letter as u16, 58, 92, 0];
        // SAFETY: a NUL-terminated drive root; no file on the volume is opened.
        let kind =
            unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(drive.as_ptr()) };
        ensure!(supported_drive(kind, _fixed), "不支持网络盘或非本机磁盘");
    }
    #[cfg(unix)]
    ensure!(
        !path.as_os_str().as_encoded_bytes().starts_with(b"//")
            && !["/Network", "/net", "/dev"]
                .iter()
                .any(|s| path.starts_with(s)),
        "不访问网络或设备路径"
    );
    Ok(())
}

/// Every component must be a real local directory. Never follow intermediate
/// links, including Windows junctions. Portable Vaults can use removable media.
pub fn directory(path: &Path) -> Result<bool> {
    check_disk(path, false)?;
    for parent in path
        .ancestors()
        .filter(|p| p.is_absolute())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if !regular(parent, true)? {
            return Ok(false);
        }
        #[cfg(target_os = "macos")]
        {
            use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
            let p = CString::new(parent.as_os_str().as_bytes())?;
            let mut stat = MaybeUninit::<libc::statfs>::uninit();
            // statfs fills the output only on success. The component is already link-free.
            ensure!(
                unsafe {
                    libc::statfs(p.as_ptr(), stat.as_mut_ptr()) == 0
                        && stat.assume_init().f_flags & libc::MNT_LOCAL as u32 != 0
                },
                "不访问网络磁盘"
            );
        }
    }
    Ok(true)
}

/// A missing optional directory is normal. Unreadable or linked sources must
/// be surfaced so a partial review cannot retire their last good cursors.
pub fn entries(path: &Path, limit: usize, unreadable: &mut usize) -> Vec<fs::DirEntry> {
    let result = directory(path).and_then(|ok| {
        if ok {
            Ok(Some(fs::read_dir(path)?))
        } else {
            Ok(None)
        }
    });
    match result {
        Ok(None) => Vec::new(),
        Ok(Some(files)) => files
            .take(limit)
            .filter_map(|item| match item {
                Ok(entry) => Some(entry),
                Err(_) => {
                    *unreadable += 1;
                    None
                }
            })
            .collect(),
        Err(_) => {
            *unreadable += 1;
            Vec::new()
        }
    }
}

pub fn private_file(path: &Path) -> Result<fs::File> {
    let mut opt = fs::OpenOptions::new();
    opt.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opt.mode(0o600);
    }
    Ok(opt.open(path)?)
}

pub fn open_regular(path: &Path) -> Result<fs::File> {
    ensure!(
        directory(path.parent().context("文件路径无效")?)? && regular(path, false)?,
        "文件不存在"
    );
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "需要常规文件");
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns a live handle and info is a writable output structure.
        ensure!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
                && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
                && info.nNumberOfLinks == 1,
            "无法读取链接文件"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(meta.nlink() == 1, "不支持硬链接");
    }
    Ok(file)
}

// Keep original bytes and same-handle metadata together. Version comparisons
// and content hashes need the exact file, including a possible UTF-8 BOM.
fn read_file(path: &Path, limit: u64) -> Result<(Vec<u8>, fs::Metadata)> {
    use std::io::Read;
    let file = open_regular(path)?;
    let meta = file.metadata()?;
    ensure!(meta.len() <= limit, "文件超过大小上限");
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "文件读取时超过大小上限");
    Ok((bytes, meta))
}

pub fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    Ok(read_file(path, limit)?.0)
}

pub fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

/// Strip one encoding marker only when decoding an individual file or
/// complete JSONL row. Do not shift file offsets or change embedded text.
pub fn decode_json<'a, T: serde::Deserialize<'a>>(bytes: &'a [u8]) -> serde_json::Result<T> {
    serde_json::from_slice(without_bom(bytes))
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path, limit: u64) -> Result<T> {
    Ok(decode_json(&read_limited(path, limit)?)?)
}

pub fn read_document(path: &Path, limit: u64) -> Result<(String, fs::Metadata)> {
    let (mut bytes, meta) = read_file(path, limit)?;
    let skip = bytes.len() - without_bom(&bytes).len();
    if skip != 0 {
        bytes.drain(..skip);
    }
    Ok((String::from_utf8(bytes)?, meta))
}

pub fn read_text(path: &Path, limit: u64) -> Result<String> {
    Ok(read_document(path, limit)?.0)
}

/// Read an existing local SQLite snapshot without creating files in the client.
pub fn open_local(path: &Path) -> Result<Option<Connection>> {
    if !directory(path.parent().context("数据库路径无效")?)? {
        return Ok(None);
    }
    let file = path.to_str().context("无效路径")?;
    #[cfg(windows)]
    let file = file.replace('\\', "/");
    #[cfg(windows)]
    let file = file.strip_prefix("//?/").unwrap_or(&file);
    if !regular(path, false)? {
        return Ok(None);
    }
    let sidecar = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        regular(Path::new(&name), false)
    };
    let wal = sidecar("-wal")?;
    let shm = sidecar("-shm")?;
    sidecar("-journal")?;
    // Follow committed WAL rows only when SQLite's files already exist.
    // Without them immutable mode prevents a reader from creating sidecars.
    let mode = if wal && shm {
        "mode=ro"
    } else {
        "mode=ro&immutable=1"
    };
    let encoded = file
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    let db = Connection::open_with_flags(
        format!("file:{encoded}?{mode}"),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(200))?;
    db.execute_batch(
        "PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; BEGIN;",
    )?;
    Ok(Some(db))
}

// user_version=0 is the unversioned schema shipped before this change.
// Callers check compatibility before even creating missing tables.
pub type Migration = fn(&Connection) -> Result<()>;
pub fn compatible(db: &Connection, steps: &[Migration]) -> Result<usize> {
    let version =
        usize::try_from(db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?)?;
    ensure!(
        version <= steps.len(),
        "数据库来自较新版本，请更新工作台及 Hub 后再打开"
    );
    Ok(version)
}
pub fn migrate(db: &Connection, steps: &[Migration]) -> Result<()> {
    let version = compatible(db, steps)?;
    for (index, step) in steps.iter().enumerate().skip(version) {
        let tx = db.unchecked_transaction()?;
        step(&tx)?;
        tx.pragma_update(None, "user_version", i32::try_from(index + 1)?)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_documents_accept_a_single_bom_without_changing_file_or_offsets() -> Result<()> {
        let root = std::env::temp_dir().canonicalize()?;
        let path = root.join(format!("trellis-{}.json", uuid::Uuid::new_v4()));
        let text = "\"进度\u{feff}与交接\"";
        for prefix in ["", "\u{feff}"] {
            let raw = format!("{prefix}{text}");
            let n = raw.len() as u64;
            fs::write(&path, &raw)?;
            let borrowed: &str = decode_json(raw.as_bytes())?;
            assert_eq!(borrowed, "进度\u{feff}与交接");
            assert_eq!(read_json::<String>(&path, n)?, borrowed);
            let (doc, meta) = read_document(&path, n)?;
            assert_eq!(doc, text);
            assert_eq!(meta.len(), n);
            assert!(read_text(&path, n - 1).is_err());
            assert_eq!(read_limited(&path, n)?, raw.as_bytes());
            assert_eq!(fs::read(&path)?, raw.as_bytes());
        }
        fs::write(&path, b"\xffinvalid")?;
        assert!(read_text(&path, 512).is_err());
        assert!(decode_json::<String>(b"\xef\xbb\xbf\xef\xbb\xbf\"x\"").is_err());
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn failed_upgrade_rolls_back_and_newer_schema_is_not_downgraded() -> Result<()> {
        let db = Connection::open_in_memory()?;
        let one: Migration = |c| {
            c.execute("CREATE TABLE v1(a)", [])?;
            Ok(())
        };
        let bad: Migration = |c| {
            c.execute("CREATE TABLE interrupted(a)", [])?;
            anyhow::bail!("interrupted")
        };
        assert!(migrate(&db, &[one, bad]).is_err());
        assert!(!db.table_exists(None, "interrupted")?);
        assert_eq!(compatible(&db, &[one])?, 1);
        migrate(&db, &[one])?;
        assert!(migrate(&db, &[]).is_err());
        Ok(())
    }
    #[test]
    fn closed_wal_has_no_side_effects() -> Result<()> {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root)?;
        #[cfg(unix)]
        let root = root.canonicalize()?;
        let file = root.join("a # name.sqlite");
        let db = Connection::open(&file)?;
        db.execute_batch("PRAGMA journal_mode=WAL;CREATE TABLE x(v);INSERT INTO x VALUES(10);")?;
        let check = || {
            let view = open_local(&file).unwrap().unwrap();
            assert_eq!(
                view.query_row("SELECT v FROM x", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                10
            );
            assert!(view.execute("INSERT INTO x VALUES (1)", []).is_err());
        };
        check();
        crate::wal_test::check_closed(db, &file, check);
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        fs::remove_file(file)?;
        fs::remove_dir(root)?;
        Ok(())
    }
}
