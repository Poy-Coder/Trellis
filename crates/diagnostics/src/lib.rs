//! Local lifecycle evidence for the desktop and Hub. Only fixed event names,
//! numeric codes and build locations enter the log. Never format errors, panic
//! payloads, command lines, URLs, data paths or anything read from a client.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
#[cfg(windows)]
mod upgrade;
#[cfg(windows)]
pub use upgrade::{upgrade_event_name,UpgradeExit};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const MAX_BYTES: u64 = 256 * 1024;
const INTERVAL: Duration = Duration::from_secs(60);
static JOURNAL: Mutex<Option<Journal>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
pub struct LastSeen {
    pub pid: u32,
    pub utc: DateTime<Utc>,
}

#[derive(Serialize)]
struct Entry {
    #[serde(flatten)]
    seen: LastSeen,
    component: &'static str,
    version: &'static str,
    event: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous: Option<LastSeen>,
}

struct Journal {
    // Separate lease so readers can inspect the log while it is in use and
    // a second startup can never pronounce a running instance dead.
    _lease: File,
    path: PathBuf,
    component: &'static str,
    version: &'static str,
    next: Instant,
    previous: Option<LastSeen>,
    writable: bool,
}

fn regular(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => Err(io::Error::other("not a regular file")),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn last_run(path: &Path) -> io::Result<Option<LastSeen>> {
    #[derive(Deserialize)]
    struct Tail {
        #[serde(flatten)]
        seen: LastSeen,
        event: String,
    }
    let mut file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    file.seek(SeekFrom::Start(file.metadata()?.len().saturating_sub(4096)))?;
    let mut bytes = Vec::new();
    file.take(4096).read_to_end(&mut bytes)?;
    // A termination can interrupt the last append. Use the last complete row.
    Ok(bytes
        .rsplit(|b| *b == b'\n')
        .find_map(|row| serde_json::from_slice::<Tail>(row).ok())
        .filter(|entry| entry.event != "stopped")
        .map(|entry| entry.seen))
}

impl Journal {
    fn open(
        dir: &Path,
        component: &'static str,
        port: u16,
        version: &'static str,
    ) -> io::Result<Self> {
        let logs = dir.join("diagnostics");
        fs::create_dir_all(&logs)?;
        if !fs::symlink_metadata(&logs)?.is_dir() {
            return Err(io::Error::other("invalid diagnostics directory"));
        }
        let path = logs.join(format!("{component}-{port}.jsonl"));
        let lock = path.with_extension("lock");
        regular(&lock)?;
        let lease = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock)?;
        lease.try_lock().map_err(io::Error::from)?;
        regular(&path)?;
        let previous = last_run(&path)?;
        let journal = Self {
            _lease: lease,
            path,
            component,
            version,
            previous,
            next: Instant::now() + INTERVAL,
            writable: true,
        };
        journal.append("started", None, None, previous)?;
        if previous.is_some() {
            journal.append("previous_exit_unconfirmed", None, None, previous)?;
        }
        Ok(journal)
    }

    fn append(
        &self,
        event: &'static str,
        code: Option<i32>,
        source: Option<String>,
        previous: Option<LastSeen>,
    ) -> io::Result<()> {
        let record = Entry {
            seen: LastSeen {
                pid: std::process::id(),
                utc: Utc::now(),
            },
            component: self.component,
            version: self.version,
            event,
            code,
            source,
            previous,
        };
        let mut bytes = serde_json::to_vec(&record)?;
        bytes.push(b'\n');
        regular(&self.path)?;
        let size = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if size + bytes.len() as u64 > MAX_BYTES {
            let old = self.path.with_extension("previous.jsonl");
            regular(&old)?;
            fs::rename(&self.path, &old)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        // Keep new entries readable even if a previous write was torn.
        if event == "started" && size > 0 && file.metadata()?.len() > 0 {
            let mut tail = File::open(&self.path)?;
            tail.seek(SeekFrom::End(-1))?;
            let mut end = [0];
            tail.read_exact(&mut end)?;
            if end[0] != b'\n' {
                file.write_all(b"\n")?;
            }
        }
        file.write_all(&bytes)?;
        if event != "heartbeat" {
            file.sync_data()?;
        }
        Ok(())
    }

    fn record(&mut self, event: &'static str, code: Option<i32>, source: Option<String>) {
        self.writable = self.append(event, code, source, None).is_ok();
    }
}

/// Logging failures must never prevent the app from opening.
pub fn start(dir: &Path, component: &'static str, port: u16, version: &'static str) {
    let Ok(journal) = Journal::open(dir, component, port, version) else {
        return;
    };
    let Ok(mut guard) = JOURNAL.lock() else {
        return;
    };
    *guard = Some(journal);
    drop(guard);
    let original = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Never wait if a panic happened inside the logger itself.
        if let Ok(mut guard) = JOURNAL.try_lock() {
            if let Some(journal) = guard.as_mut() {
                let source = info.location().and_then(|loc| {
                    let file = Path::new(loc.file()).file_name()?.to_str()?;
                    Some(format!("{file}:{}", loc.line()))
                });
                journal.record("panic", None, source);
            }
        }
        original(info);
    }));
}

pub fn status() -> (bool, Option<LastSeen>) {
    JOURNAL
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|j| (j.writable, j.previous)))
        .unwrap_or_default()
}

pub fn event(name: &'static str) {
    code(name, None);
}

pub fn code(name: &'static str, number: Option<i32>) {
    if let Ok(mut guard) = JOURNAL.lock() {
        if let Some(journal) = guard.as_mut() {
            journal.record(name, number, None);
        }
    }
}

// Called from the actual event loop, not a detached watchdog.
pub fn heartbeat() {
    if let Ok(mut guard) = JOURNAL.try_lock() {
        if let Some(journal) = guard.as_mut() {
            let now = Instant::now();
            if now >= journal.next {
                journal.next = now + INTERVAL;
                journal.record("heartbeat", None, None);
            }
        }
    }
}

pub fn finish(success: bool) {
    if let Ok(mut guard) = JOURNAL.lock() {
        if let Some(mut journal) = guard.take() {
            journal.record("stopped", Some(if success { 0 } else { 1 }), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let id = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            Self(std::env::temp_dir().join(format!(
                "trellis-test-{}-{id}-{:?}",
                std::process::id(),
                std::thread::current().id()
            )))
        }
        fn journal(&self) -> Journal {
            Journal::open(&self.0, "desktop", 1234, "1.2.3").unwrap()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn locked_or_completed_instances_are_never_reported_as_terminated() {
        let dir = Temp::new();
        {
            let mut journal = dir.journal();
            assert!(journal.previous.is_none());
            assert!(Journal::open(&dir.0, "desktop", 1234, "1").is_err());
            let other = Journal::open(&dir.0, "hub", 1234, "1").unwrap();
            assert!(other.previous.is_none());
            journal.record("stopped", Some(1), None);
        }
        assert!(dir.journal().previous.is_none());
    }

    #[test]
    fn interrupted_run_and_truncated_tail_report_last_complete_record() {
        let dir = Temp::new();
        let first = dir.journal();
        first.append("heartbeat", None, None, None).unwrap();
        let last = last_run(&first.path).unwrap().unwrap();
        OpenOptions::new()
            .append(true)
            .open(&first.path)
            .unwrap()
            .write_all(b"{\"utc\":")
            .unwrap();
        drop(first);
        let next = dir.journal();
        assert_eq!(next.previous, Some(last));
        let raw = fs::read_to_string(&next.path).unwrap();
        let entry: serde_json::Value = serde_json::from_str(raw.lines().last().unwrap()).unwrap();
        assert_eq!(entry["event"], "previous_exit_unconfirmed");
        assert_eq!(entry["previous"], serde_json::to_value(last).unwrap());
        assert!(!raw.contains(&dir.0.to_string_lossy().to_string()));
    }

    #[test]
    fn rotation_keeps_just_one_previous_file() {
        let dir = Temp::new();
        let journal = dir.journal();
        for _ in 0..2 {
            OpenOptions::new()
                .write(true)
                .open(&journal.path)
                .unwrap()
                .set_len(MAX_BYTES)
                .unwrap();
            journal.append("heartbeat", None, None, None).unwrap();
            assert!(journal.path.metadata().unwrap().len() < 1024);
            assert_eq!(
                journal
                    .path
                    .with_extension("previous.jsonl")
                    .metadata()
                    .unwrap()
                    .len(),
                MAX_BYTES
            );
        }
        assert_eq!(fs::read_dir(dir.0.join("diagnostics")).unwrap().count(), 3);
    }

    #[test]
    fn panic_reports_the_location_without_copying_the_payload() {
        const FLAG: &str = "TRELLIS_PANIC_TEST_DIR";
        if let Some(folder) = std::env::var_os(FLAG) {
            start(Path::new(&folder), "desktop", 1234, "test");
            panic!("sensitive test payload");
        }
        let dir = Temp::new();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .env(FLAG, &dir.0)
            .args([
                "--exact",
                "tests::panic_reports_the_location_without_copying_the_payload",
            ])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let log = fs::read_to_string(dir.0.join("diagnostics/desktop-1234.jsonl")).unwrap();
        let entry: serde_json::Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
        assert_eq!(entry["event"], "panic");
        assert!(entry["source"].as_str().unwrap().starts_with("lib.rs:"));
        assert!(!log.contains("sensitive test payload"));
        assert!(!log.contains(&dir.0.to_string_lossy().to_string()));
    }

    #[test]
    fn unusable_log_directory_is_nonfatal() {
        let dir = Temp::new();
        fs::create_dir_all(&dir.0).unwrap();
        fs::write(dir.0.join("diagnostics"), b"unrelated").unwrap();
        assert!(Journal::open(&dir.0, "hub", 1234, "1").is_err());
        assert_eq!(fs::read(dir.0.join("diagnostics")).unwrap(), b"unrelated");
    }
}
