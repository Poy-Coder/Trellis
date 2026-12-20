//! Shared test fixture for desktop client databases. macOS can retain its
//! own WAL files on close. Test both the writer's layout and a standalone
//! database with no journal files, irrespective of the system default.
use rusqlite::Connection;
use std::{fs, path::Path};

pub fn check_closed(writer: Connection, file: &Path, check: impl Fn()) {
    // The fixture is a private database under the test's temp directory.
    assert!(file
        .canonicalize()
        .unwrap()
        .starts_with(std::env::temp_dir().canonicalize().unwrap()));
    let busy: i64 = writer
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        .unwrap();
    assert_eq!(busy, 0);
    writer.close().unwrap();
    let [wal, shm] = ["-wal", "-shm"].map(|suffix| {
        let mut p = file.as_os_str().to_owned();
        p.push(suffix);
        std::path::PathBuf::from(p)
    });
    let contents = fs::read(file).unwrap();
    let layout = || [file, &wal, &shm].map(|p| fs::metadata(p).ok().map(|m| m.len()));
    let original = layout();
    println!("closed fixture before read (db, wal, shm): {original:?}");
    check();
    assert_eq!(layout(), original);
    assert_eq!(fs::read(file).unwrap(), contents);
    // Only the test writer can have left these files. After a successful
    // TRUNCATE checkpoint the WAL is empty and no writer is left.
    if let Some(len) = original[1] {
        assert_eq!(len, 0);
        fs::remove_file(&wal).unwrap();
    }
    if original[2].is_some() {
        fs::remove_file(&shm).unwrap();
    }
    check();
    assert_eq!(fs::read(file).unwrap(), contents);
    assert!(!wal.exists() && !shm.exists());
}
