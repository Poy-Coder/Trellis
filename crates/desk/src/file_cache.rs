//! Process-local cache of bounded, parsed display records. No raw transcript,
//! file handle or source content is retained. Manual refresh clears all layers.
use serde::Serialize;
use std::{
    any::Any,
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

const MAX_COUNT: usize = 2048;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(PartialEq, Eq, Hash)]
struct Key(&'static str, PathBuf);
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Stamp(u64, SystemTime, Option<SystemTime>);

pub(crate) fn stamp(path: &Path) -> Option<Stamp> {
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    Some(Stamp(m.len(), m.modified().ok()?, m.created().ok()))
}

struct Item {
    signature: (Stamp, u64),
    bytes: usize,
    last: u64,
    expires: Option<Instant>,
    value: Box<dyn Any + Send>,
}
#[derive(Default)]
struct Cache {
    entries: HashMap<Key, Item>,
    size: usize,
    tick: u64,
    epoch: u64,
}
impl Cache {
    fn evict(&mut self, key: &Key) {
        if let Some(v) = self.entries.remove(key) {
            self.size = self.size.saturating_sub(v.bytes)
        }
    }
    fn insert(&mut self, key: Key, item: Item, limit: usize, budget: usize) {
        self.evict(&key);
        if item.bytes > budget || limit == 0 {
            return;
        }
        while self.entries.len() >= limit || self.size + item.bytes > budget {
            let Some((old, _)) = self.entries.iter().min_by_key(|(_, v)| v.last) else {
                break;
            };
            self.evict(&Key(old.0, old.1.clone()));
        }
        self.size += item.bytes;
        self.entries.insert(key, item);
    }
}

static RECORDS: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
fn records() -> std::sync::MutexGuard<'static, Cache> {
    RECORDS.lock().unwrap_or_else(|e| e.into_inner())
}
pub(crate) fn reset() {
    let mut db = records();
    *db = Cache {
        epoch: db.epoch.wrapping_add(1),
        ..Default::default()
    };
}

pub(crate) fn fingerprint(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// Reuse a parsed snapshot only if the same regular source is unchanged.
pub(crate) fn cached<T: Clone + Send + 'static>(
    path: &Path,
    kind: &'static str,
    context: impl Hash,
) -> Option<T> {
    let before = stamp(path)?;
    let signature = (before, fingerprint(context));
    let mut db = records();
    db.tick = db.tick.wrapping_add(1);
    let tick = db.tick;
    let old = db.entries.get_mut(&Key(kind, path.to_path_buf()))?;
    if old.signature != signature || old.expires.is_some_and(|e| e <= Instant::now()) {
        return None;
    }
    let value = old.value.downcast_ref::<T>()?.clone();
    old.last = tick;
    Some(value)
}

pub(crate) fn discard(path: &Path, kind: &'static str) {
    records().evict(&Key(kind, path.to_path_buf()));
}

pub(crate) fn read<T: Clone + Send + Serialize + 'static>(
    path: &Path,
    kind: &'static str,
    context: impl Hash,
    load: impl FnOnce() -> Option<T>,
) -> Option<T> {
    timed(path, kind, context, load, |_| None)
}

pub(crate) fn timed<T: Clone + Send + Serialize + 'static>(
    path: &Path,
    kind: &'static str,
    context: impl Hash,
    load: impl FnOnce() -> Option<T>,
    lifetime: impl FnOnce(&T) -> Option<Duration>,
) -> Option<T> {
    let key = Key(kind, path.to_path_buf());
    let before = stamp(path)?;
    let signature = (before, fingerprint(context));
    let (tick, epoch) = {
        let mut db = records();
        db.tick = db.tick.wrapping_add(1);
        let tick = db.tick;
        if let Some(old) = db.entries.get_mut(&key) {
            if old.signature == signature && old.expires.is_none_or(|e| e > Instant::now()) {
                if let Some(value) = old.value.downcast_ref::<T>() {
                    old.last = tick;
                    return Some(value.clone());
                }
            }
        }
        db.evict(&key);
        (tick, db.epoch)
    };
    // Keep file IO, parsing and nested cache calls outside the shared lock.
    let value = load()?;
    if stamp(path) == Some(before) {
        let bytes = serde_json::to_vec(&value)
            .map(|v| v.len())
            .unwrap_or(MAX_BYTES)
            + path.as_os_str().len() * 2
            + std::mem::size_of::<T>()
            + 128;
        let expires = lifetime(&value).map(|d| Instant::now() + d);
        let mut db = records();
        if epoch == db.epoch
            && bytes < MAX_BYTES / 4
            && !db.entries.get(&key).is_some_and(|v| v.last > tick)
        {
            db.insert(
                key,
                Item {
                    signature,
                    bytes,
                    last: tick,
                    expires,
                    value: Box::new(value.clone()),
                },
                MAX_COUNT,
                MAX_BYTES,
            );
        }
    }
    Some(value)
}

pub(crate) fn session_lifetime(s: &crate::Session) -> Option<Duration> {
    matches!(s.state.as_str(), "active" | "running").then(|| Duration::from_secs(15))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unchanged_files_reuse_display_results_but_edits_and_limits_invalidate() {
        let file = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::write(&file, "one").unwrap();
        let reads = std::cell::Cell::new(0);
        let run = |n| {
            read(&file, "test", n, || {
                reads.set(reads.get() + 1);
                Some(n)
            })
        };
        assert_eq!(run(1), Some(1));
        assert_eq!(run(1), Some(1));
        assert_eq!(reads.get(), 1);
        assert_eq!(run(2), Some(2));
        std::fs::write(&file, "changed").unwrap();
        assert_eq!(run(2), Some(2));
        assert_eq!(reads.get(), 3);
        std::fs::remove_file(&file).unwrap();
        assert!(run(2).is_none());
    }
    #[test]
    fn entry_and_byte_limits_evict_least_recent() {
        let mut db = Cache::default();
        for n in 0..12 {
            let entry = Item {
                signature: (Stamp(0, SystemTime::UNIX_EPOCH, None), 0),
                bytes: if n < 10 { 1 } else { 6 },
                last: n,
                expires: None,
                value: Box::new(n),
            };
            db.insert(Key("test", n.to_string().into()), entry, 3, 10);
            assert!(db.entries.len() <= 3 && db.size <= 10);
        }
        assert_eq!(db.entries.len(), 1);
        assert!(db.entries.contains_key(&Key("test", "11".into())));
    }
}
