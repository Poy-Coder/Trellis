//! A disposable read cache for immutable Markdown objects. Device indexes and
//! editable notes are always read from the Vault, never from this database.
use super::*;
use rusqlite::{params, Connection, OpenFlags};

fn stamp(meta: &fs::Metadata) -> Option<i64> {
    meta.modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos()
        .try_into()
        .ok()
}

impl Vault {
    // Event files, unlike immutable memory bodies, may be replaced on every scan.
    pub(super) fn events(
        &self,
        device: &str,
        issues: Option<&mut Vec<String>>,
    ) -> Result<Vec<TimelineEvent>> {
        events::read(&self.slot(device)?, issues)
    }

    pub(crate) fn migrate_local_events(&self) -> Result<()> {
        events::migrate(&self.slot(&self.device)?)
    }

    fn cache(&self) -> Option<Connection> {
        let file = self.state().join("index.db");
        storage::open_regular(&file).ok()?;
        let db = Connection::open_with_flags(
            file,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        db.busy_timeout(std::time::Duration::ZERO).ok()?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
            .ok()?;
        Some(db)
    }

    pub(super) fn memories(
        &self,
        device: &str,
        include: impl Fn(&Memory) -> bool,
    ) -> Result<Vec<Memory>> {
        let dir = self.slot(device)?.join("memories");
        let rows = lines::<Memory>(&dir.join("index.jsonl"))?;
        self.load_memories(device, rows.into_iter().filter(include), None)
    }
    pub(super) fn load_memories(
        &self,
        device: &str,
        rows: impl IntoIterator<Item = Memory>,
        mut issues: Option<&mut Vec<String>>,
    ) -> Result<Vec<Memory>> {
        let dir = self.slot(device)?.join("memories");
        let db = self.cache();
        let mut query = db.as_ref().and_then(|db| {
            db.prepare("SELECT body FROM documents WHERE path=?1 AND bytes=?2 AND modified_ns=?3")
                .ok()
        });
        let mut bodies = BTreeMap::new();
        let mut out = Vec::new();
        for mut m in rows {
            let digest = std::mem::take(&mut m.text);
            if let Some(body) = bodies.get(&digest) {
                m.text = String::clone(body);
            } else {
                let body = (|| -> Result<String> {
                    ensure!(crate::is_sha256(&digest), "记忆索引损坏");
                    let file = dir.join(format!("{digest}.md"));
                    let handle = storage::open_regular(&file)
                        .with_context(|| format!("记忆原文不可用 · {device}"))?;
                    let meta = handle.metadata()?;
                    let cached = query.as_mut().and_then(|q| {
                        let rel = format!("devices/{device}/memories/{digest}.md");
                        let body: String = q
                            .query_row(
                                params![rel, i64::try_from(meta.len()).ok()?, stamp(&meta)?],
                                |row| row.get(0),
                            )
                            .ok()?;
                        (hash(&body) == digest).then_some(body)
                    });
                    let body = if let Some(body) = cached {
                        body
                    } else {
                        const MAX: u64 = 64 * 1024 * 1024;
                        ensure!(meta.len() <= MAX, "记忆文件过大");
                        let mut raw = Vec::new();
                        handle.take(MAX + 1).read_to_end(&mut raw)?;
                        ensure!(raw.len() as u64 <= MAX, "记忆文件过大");
                        std::str::from_utf8(storage::without_bom(&raw))?.to_owned()
                    };
                    Ok(privacy::scrub(&body))
                })();
                m.text = match (body, issues.as_deref_mut()) {
                    (Ok(body), _) => body,
                    (Err(_), Some(issues)) => {
                        issues.push(format!(
                            "{device} · 记忆原文不可用 · {}",
                            clip(&m.path, 150)
                        ));
                        continue;
                    }
                    (Err(e), None) => return Err(e),
                };
                bodies.insert(digest, m.text.clone());
            }
            out.push(m);
        }
        Ok(super::merge_memories(out))
    }

    pub fn rebuild(&self) -> Result<usize> {
        self.rebuild_with(|_, _| Ok(()))
    }
    pub fn rebuild_with(
        &self,
        mut progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        let _guard = self.guard()?;
        let dest = self.state().join("index.db");
        check(&dest)?;
        // Build separately so a corrupt cache can be replaced, and on cancel
        // or any source read error the last complete index remains available.
        let temp = tempfile::Builder::new()
            .prefix(".trellis-index-")
            .suffix(".tmp")
            .tempfile_in(self.state())?
            .into_temp_path();
        let mut db = Connection::open(&temp)?;
        db.execute_batch("PRAGMA journal_mode=MEMORY;")?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE documents(
            path TEXT PRIMARY KEY, kind TEXT, body TEXT NOT NULL, bytes INTEGER, modified_ns INTEGER
        ); CREATE INDEX idx_kind ON documents(kind);",
        )?;
        let files = self.files()?;
        {
            let mut insert = tx.prepare("INSERT INTO documents VALUES(?1,?2,?3,?4,?5)")?;
            for (index, rel) in files.iter().enumerate() {
                progress(index, files.len())?;
                let file = path(&self.root, Path::new(rel))?;
                let meta = fs::metadata(&file)?;
                let body = String::from_utf8(storage::read_limited(&file, 64 * 1024 * 1024)?)?;
                insert.execute(params![
                    rel,
                    rel.split('/').next(),
                    body,
                    i64::try_from(meta.len())?,
                    stamp(&meta)
                ])?;
            }
        }
        progress(files.len(), files.len())?;
        tx.commit()?;
        db.close().map_err(|(_, err)| err)?;
        for suffix in ["-wal", "-shm", "-journal"] {
            ensure!(
                !self
                    .state()
                    .join(format!("index.db{suffix}"))
                    .try_exists()?,
                "索引有未收尾的数据库文件，请关闭占用后重试"
            );
        }
        temp.persist(&dest)?;
        Ok(files.len())
    }
}
