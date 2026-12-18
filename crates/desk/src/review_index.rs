//! Rebuildable local review index. Only public, filtered observations survive
//! the read. Long conversations have independent, resumable byte positions.
use super::*;
use crate::codex;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

const BUDGET: usize = 24;
const WINDOW: u64 = 2 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Coverage {
    pub checked: usize,
    pub pending: usize,
    pub unreadable: usize,
    pub partial: usize,
    pub summary_restricted: usize,
    pub summary_missing: usize,
    pub windows: usize,
    pub total_unknown: bool,
}
impl Coverage {
    pub(super) fn summary(&mut self, access: handoff::Access) {
        self.partial += 1;
        match access {
            handoff::Access::Restricted => self.summary_restricted += 1,
            handoff::Access::Missing => self.summary_missing += 1,
            _ => {}
        }
    }
}
#[derive(Default)]
struct Segment {
    source: String,
    start: u64,
    stamp: String,
    reset: bool,
    append: bool,
    boundary: Option<Boundary>,
    body: Vec<Value>,
}
pub(super) struct Updates {
    pub snapshots: BTreeMap<String, Vec<Value>>,
    pub budget: usize,
    segments: Vec<Segment>,
    active: Option<HashSet<String>>,
}
impl Default for Updates {
    fn default() -> Self {
        Self {
            snapshots: BTreeMap::new(),
            budget: BUDGET,
            segments: vec![],
            active: None,
        }
    }
}
fn tables(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS review_observations (
        source TEXT NOT NULL, segment INTEGER NOT NULL, body TEXT NOT NULL,
        PRIMARY KEY (source,segment));
        CREATE TABLE IF NOT EXISTS review_incoming (
        source TEXT NOT NULL, segment INTEGER NOT NULL, body TEXT NOT NULL,
        PRIMARY KEY(source,segment));
        CREATE TABLE IF NOT EXISTS review_boundaries (
        source TEXT PRIMARY KEY, size INTEGER NOT NULL, fingerprint INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS review_windows (
        source TEXT PRIMARY KEY, stamp TEXT NOT NULL, position INTEGER NOT NULL);",
    )?;
    Ok(())
}
impl Updates {
    pub fn commit(self, c: &Connection) -> Result<()> {
        tables(c)?;
        let mut put = c.prepare(
            "INSERT OR REPLACE INTO review_observations(source,segment,body) VALUES(?1,?2,?3)",
        )?;
        for (source, records) in self.snapshots {
            if records.is_empty() {
                c.execute(
                    "DELETE FROM review_observations WHERE source=?1 AND segment=-1",
                    [source],
                )?;
            } else {
                put.execute(rusqlite::params![
                    source,
                    -1,
                    serde_json::to_string(&records)?
                ])?;
            }
        }
        for row in self.segments {
            // Build the new generation beside the previous complete set.
            // An unreadable page or restart must not erase older open work.
            if row.reset {
                c.execute("DELETE FROM review_incoming WHERE source=?1", [&row.source])?;
                if let Some(boundary) = row.boundary {
                    c.execute(
                        "INSERT OR REPLACE INTO review_boundaries VALUES(?1,?2,?3)",
                        rusqlite::params![
                            row.source,
                            i64::try_from(boundary.size)?,
                            boundary.fingerprint as i64
                        ],
                    )?;
                } else {
                    c.execute(
                        "DELETE FROM review_boundaries WHERE source=?1",
                        [&row.source],
                    )?;
                }
            }
            if row.append {
                if !row.body.is_empty() {
                    put.execute(rusqlite::params![
                        row.source,
                        i64::try_from(row.start)?,
                        serde_json::to_string(&row.body)?
                    ])?;
                }
            } else if !row.body.is_empty() {
                c.execute(
                    "INSERT OR REPLACE INTO review_incoming VALUES(?1,?2,?3)",
                    rusqlite::params![
                        row.source,
                        i64::try_from(row.start)?,
                        serde_json::to_string(&row.body)?
                    ],
                )?;
            }
            if row.start == 0 && !row.stamp.starts_with("partial:") {
                c.execute(
                    "DELETE FROM review_observations WHERE source=?1 AND segment>=0",
                    [&row.source],
                )?;
                c.execute("INSERT OR REPLACE INTO review_observations SELECT * FROM review_incoming WHERE source=?1",[&row.source])?;
                c.execute("DELETE FROM review_incoming WHERE source=?1", [&row.source])?;
            }
            c.execute(
                "INSERT OR REPLACE INTO review_windows(source,stamp,position) VALUES(?1,?2,?3)",
                rusqlite::params![
                    row.source,
                    row.stamp,
                    if row.append {
                        0
                    } else {
                        i64::try_from(row.start)?
                    }
                ],
            )?;
        }
        // Only retire an archived conversation after a successful full index read.
        if let Some(active) = self.active {
            for id in positions(c)?.into_keys().filter(|id| !active.contains(id)) {
                c.execute("DELETE FROM review_observations WHERE source=?1", [&id])?;
                c.execute("DELETE FROM review_incoming WHERE source=?1", [&id])?;
                c.execute("DELETE FROM review_boundaries WHERE source=?1", [&id])?;
                c.execute("DELETE FROM review_windows WHERE source=?1", [&id])?;
            }
        }
        Ok(())
    }
}
// A completed, newline-aligned long rollout can accept an append. Store
// only the size and a fingerprint of bounded samples, never raw records.
// A new file, rewrite at an anchor, or incomplete last line falls back
// to the normal resumable scan. An explicit recheck always bypasses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Boundary {
    size: u64,
    fingerprint: u64,
}
impl Boundary {
    fn read(
        file: &mut (impl Read + Seek),
        size: u64,
        created: Option<std::time::SystemTime>,
    ) -> Result<Option<Self>> {
        if size <= WINDOW {
            return Ok(None);
        }
        let mut hasher = DefaultHasher::new();
        (size, created).hash(&mut hasher);
        let mut sample = [0; 4096];
        let tail = size - sample.len() as u64;
        for offset in [0, tail / 2, tail] {
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(&mut sample)?;
            hasher.write(&sample);
        }
        Ok((sample.last() == Some(&b'\n')).then(|| Self {
            size,
            fingerprint: hasher.finish(),
        }))
    }

    fn extends(
        self,
        file: &mut (impl Read + Seek),
        next: Option<Self>,
        created: Option<std::time::SystemTime>,
    ) -> Result<bool> {
        if !next.is_some_and(|n| n.size > self.size && n.size - self.size <= WINDOW) {
            return Ok(false);
        }
        Ok(Self::read(file, self.size, created)? == Some(self))
    }
}
struct Saved {
    stamp: String,
    position: u64,
    boundary: Option<Boundary>,
}
fn positions(c: &Connection) -> Result<BTreeMap<String, Saved>> {
    tables(c)?;
    let mut q = c.prepare(
        "SELECT w.source,w.stamp,w.position,b.size,b.fingerprint
        FROM review_windows w LEFT JOIN review_boundaries b ON b.source=w.source",
    )?;
    let rows = q.query_map([], |r| {
        let size = r.get::<_, Option<i64>>(3)?;
        let fingerprint = r.get::<_, Option<i64>>(4)?;
        let boundary = size.zip(fingerprint).and_then(|(size, fingerprint)| {
            (size > 0).then_some(Boundary {
                size: size as u64,
                fingerprint: fingerprint as u64,
            })
        });
        Ok((
            r.get(0)?,
            Saved {
                stamp: r.get(1)?,
                position: r.get::<_, i64>(2)?.max(0) as u64,
                boundary,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// Each read owns records whose first byte lies within [start,end). Read
// through the last newline, skipping overlarge records without allocating
// an unbounded line. An interrupted read never consumes its cursor.
fn page(file: &mut (impl Read + Seek), end: u64, window: u64) -> Result<(u64, Vec<u8>)> {
    let start = end.saturating_sub(window);
    file.seek(SeekFrom::Start(start.saturating_sub(1)))?;
    let mut reader = BufReader::new(file);
    let mut pos = start.saturating_sub(1);
    let mut line = Vec::new();
    let mut out = Vec::new();
    let mut skip = start != 0;
    while pos < end {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        let size = bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |i| i + 1);
        let finished = bytes[size - 1] == b'\n';
        if !skip && line.len() + size <= 256 * 1024 {
            line.extend_from_slice(&bytes[..size]);
        } else {
            skip = true;
        }
        reader.consume(size);
        pos += size as u64;
        if finished {
            if !skip {
                out.append(&mut line);
            }
            line.clear();
            skip = false;
        }
        if pos >= end && !finished && !skip {
            reader
                .by_ref()
                .take((256 * 1024 - line.len()) as u64)
                .read_until(b'\n', &mut line)?;
            if line.ends_with(b"\n") || line.len() < 256 * 1024 {
                out.append(&mut line);
            }
        }
    }
    Ok((start, out))
}

impl Batch<'_> {
    pub(super) fn extend_codex(&mut self, app: &App, state: &Value) -> Result<()> {
        if app.demo || app.preview {
            return Ok(());
        }
        self.db.coverage.total_unknown = !rows(&state["errors"]).is_empty();
        let Ok(home) = codex::codex_home() else {
            return Ok(());
        };
        if !crate::myagents::regular_path(&home, true) {
            return Ok(());
        }
        let sessions = home.join("sessions");
        if !crate::myagents::regular_path(&sessions, true) {
            return Ok(());
        }
        let Some(conn) = codex::database(&home, "state_")? else {
            self.db.coverage.total_unknown = true;
            return Ok(());
        };
        let records = codex::indexed_sessions(&conn, -1)?;
        drop(conn);
        let saved = positions(&app.local.lock().unwrap())?;
        let mut active = HashSet::new();
        let mut queue = Vec::new();
        let visible: HashSet<_> = rows(&state["sessions"])
            .iter()
            .filter(|s| {
                s["agent"] == "codex"
                    && !field(s, "detail").starts_with("来自 MCP 任务引用")
                    && !field(s, "title").starts_with("子 Agent · ")
            })
            .map(|s| field(s, "id"))
            .collect();
        for (s, path) in records {
            if uuid::Uuid::parse_str(&s.id).is_err()
                || s.title.starts_with("子 Agent · ")
                || s.title.contains("Trellis 增量复盘")
                || path.is_empty()
            {
                continue;
            }
            let source = format!(
                "{:016x}",
                hash(json!(["session", "codex", s.id]).to_string())
            );
            active.insert(source.clone());
            let key = json!(["session", "codex", s.id]).to_string();
            let new_stamp = format!("{}:{}", s.updated_at, hash(&path));
            let prior = saved.get(&source);
            let same_path =
                prior.filter(|p| p.stamp.rsplit(':').next() == new_stamp.rsplit(':').next());
            let resume = same_path.is_some_and(|p| p.position > 0);
            let requested = self.requested.contains(&key);
            // Continue a specific generation even if new messages arrived
            // while backfilling it. Carry only the fact that a public turn
            // was readable, never the source body.
            let observed = resume && prior.is_some_and(|p| p.stamp.starts_with("read:"));
            let stamp = if resume {
                prior.unwrap().stamp.trim_start_matches("read:").to_owned()
            } else {
                new_stamp.clone()
            };
            let pos = prior
                .filter(|p| resume || !requested && p.stamp.trim_start_matches("partial:") == stamp)
                .map(|p| p.position);
            // Replace the short-window count with a single full-index count.
            if visible.contains(s.id.as_str()) && self.touched.contains(&key) {
                let n = match self.db.sources.get(&key) {
                    None => &mut self.db.coverage.pending,
                    Some(c) if c.partial => &mut self.db.coverage.partial,
                    Some(_) => &mut self.db.coverage.checked,
                };
                *n = n.saturating_sub(1)
            }
            if pos == Some(0) {
                if prior.is_some_and(|p| p.stamp.starts_with("partial:")) {
                    self.db.coverage.partial += 1;
                } else {
                    self.db.coverage.checked += 1;
                }
                continue;
            }
            let boundary = same_path
                .filter(|p| !requested && p.position == 0 && !p.stamp.starts_with("partial:"))
                .and_then(|p| p.boundary);
            queue.push((
                source, s, path, stamp, pos, requested, new_stamp, observed, boundary,
            ));
        }
        self.index.active = Some(active);
        // Rotate failed or very long sources behind the rest instead of
        // letting one unreadable file starve the queue.
        if !queue.is_empty() {
            let start = self.db.rotation % queue.len();
            queue.rotate_left(start);
        }
        queue.sort_by_key(|x| !x.5);
        self.db.rotation = self.db.rotation.wrapping_add(BUDGET);
        for (i, (source, s, path, stamp, pos, _, new_stamp, observed, prior_boundary)) in
            queue.into_iter().enumerate()
        {
            let coverage = &mut self.db.coverage;
            if i >= BUDGET {
                coverage.pending += 1;
                continue;
            }
            let Some(mut file) = codex::open_rollout(&sessions, &path, &s.id) else {
                coverage.unreadable += 1;
                continue;
            };
            let result = file.metadata().map_err(anyhow::Error::from).and_then(|m| {
                ensure!(m.len() > 0, "会话正文为空");
                let end = pos.filter(|n| *n <= m.len());
                let created = m.created().ok();
                let boundary = if end.is_none() {
                    Boundary::read(&mut file, m.len(), created)?
                } else {
                    None
                };
                let append_at = match prior_boundary {
                    Some(old) if old.extends(&mut file, boundary, created)? => Some(old.size),
                    _ => None,
                };
                let window = append_at.map_or(WINDOW, |at| m.len() - at);
                let (start, bytes) = page(&mut file, end.unwrap_or(m.len()), window)?;
                Ok((start, bytes, end.is_none(), boundary, append_at.is_some()))
            });
            let Ok((start, bytes, reset, boundary, append)) = result else {
                coverage.unreadable += 1;
                continue;
            };
            let (messages, paths) = handoff::review_codex_window(&bytes, &s.id);
            let evidence = Evidence::from_lines(&Value::Null, messages, paths);
            let readable =
                append || (observed && !reset) || !evidence.partial || !evidence.paths.is_empty();
            let mut references = Vec::new();
            for path in evidence.paths.iter().take(64) {
                if let Some(p) = artifacts::published_file(path).filter(|p| reviewable(p)) {
                    self.paths.insert(p.clone());
                    if references.len() < 8 {
                        references.push(p);
                    }
                }
            }
            let context = text(&s.title).unwrap_or_default();
            let mut body = Vec::new();
            let linked = evidence
                .paths
                .iter()
                .filter_map(|p| artifacts::published_file(p))
                .take(64)
                .collect::<Vec<_>>();
            if !linked.is_empty() {
                body.push(json!({"kind":"reference","source":source,"session":s.id,"agent":"codex","context":context,"workspace":s.workspace,"files":linked}))
            }
            for (i, mut part) in evidence.parts.into_iter().enumerate() {
                let Some(at) = part["at"].as_str().map(str::to_owned) else {
                    continue;
                };
                if at > self.now {
                    continue;
                }
                part["context"] = json!(&context);
                part["agent"] = json!("codex");
                part["session"] = json!(&s.id);
                part["workspace"] = json!(&s.workspace);
                part["historical"] = json!(true);
                part["files"] = json!(&references);
                part["source"] = json!(&source);
                part["seen"] = json!(&self.now);
                part["sequence"] = json!(start + i as u64);
                body.push(part);
            }
            let complete = start == 0 || append;
            if !complete || new_stamp != stamp {
                coverage.pending += 1;
            } else if readable {
                coverage.checked += 1;
            } else {
                coverage.partial += 1;
            }
            let stamp = match (complete, readable) {
                (true, false) => format!("partial:{stamp}"),
                (false, true) => format!("read:{stamp}"),
                _ => stamp,
            };
            coverage.windows += 1;
            self.index.segments.push(Segment {
                source,
                start,
                stamp,
                reset,
                append,
                boundary,
                body,
            });
        }
        Ok(())
    }
}

pub(super) fn attach(c: &Connection, view: &mut Value) -> Result<()> {
    tables(c)?;
    let mut q=c.prepare("SELECT body FROM (SELECT * FROM review_incoming UNION ALL SELECT * FROM review_observations) ORDER BY source,segment")?;
    let mut rows = q.query([])?;
    let mut refs = BTreeMap::<String, Value>::new();
    let events = view["events"].as_array_mut().expect("checkpoint events");
    let key = |e: &Value| {
        hash([
            field(e, "source"),
            field(e, "kind"),
            field(e, "text"),
            field(e, "request"),
            field(e, "at"),
            field(e, "role"),
            field(e, "request_at"),
        ])
    };
    let mut seen: HashSet<_> = events.iter().map(key).collect();
    while let Some(row) = rows.next()? {
        for mut event in serde_json::from_str::<Vec<Value>>(&row.get::<_, String>(0)?)? {
            if event["kind"] == "reference" {
                let source = field(&event, "source").to_owned();
                if refs.len() < 4096 || refs.contains_key(&source) {
                    let paths = event["files"].take();
                    let entry = refs.entry(source).or_insert_with(|| {
                        event["files"] = json!([]);
                        event
                    });
                    if let Some(files) = entry["files"].as_array_mut() {
                        for path in super::rows(&paths) {
                            if files.len() < 64 && !files.contains(path) {
                                files.push(path.clone())
                            }
                        }
                    }
                }
                continue;
            }
            if seen.insert(key(&event)) {
                event["historical"] = json!(true);
                events.push(event);
            }
        }
    }
    view["file_links"] = json!(refs.into_values().collect::<Vec<_>>());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unreadable_generation_does_not_erase_an_open_step() -> Result<()> {
        let db = Connection::open_in_memory()?;
        let mut ok = Updates::default();
        ok.segments.push(Segment {
            source: "a".into(),
            body: vec![json!({"kind":"todo","text":"继续核对"})],
            ..Default::default()
        });
        ok.commit(&db)?;
        let mut bad = Updates::default();
        bad.segments.push(Segment {
            source: "a".into(),
            stamp: "partial:updated".into(),
            reset: true,
            ..Default::default()
        });
        bad.commit(&db)?;
        let mut view = json!({"events":[]});
        attach(&db, &mut view)?;
        assert_eq!(view["events"][0]["text"], "继续核对");
        assert_eq!(positions(&db)?["a"].stamp, "partial:updated");
        Ok(())
    }
    #[test]
    fn replacement_is_resumable_and_missing_sources_are_not_replayed() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        let stage = |start: u64, text: &str, stamp: &str| {
            let mut u = Updates::default();
            u.segments.push(Segment {
                source: "s".into(),
                start,
                stamp: stamp.into(),
                reset: start > 0,
                body: vec![json!({"source":"s","kind":"todo","text":text})],
                ..Default::default()
            });
            u
        };
        let list = |db: &Connection| -> Result<Vec<String>> {
            let mut view = json!({"events":[]});
            attach(db, &mut view)?;
            Ok(rows(&view["events"])
                .iter()
                .map(|e| field(e, "text").to_owned())
                .collect())
        };
        stage(0, "first", "a").commit(&c)?;
        stage(100, "tail", "b").commit(&c)?;
        assert_eq!(positions(&c)?["s"].position, 100);
        assert_eq!(list(&c)?, ["first", "tail"]);
        let tx = c.transaction()?;
        stage(0, "new", "b").commit(&tx)?;
        tx.rollback()?;
        assert_eq!(list(&c)?, ["first", "tail"]);
        stage(0, "new", "b").commit(&c)?;
        assert_eq!(list(&c)?, ["new", "tail"]);
        assert_eq!(positions(&c)?["s"].position, 0);
        Updates {
            active: Some(HashSet::new()),
            ..Default::default()
        }
        .commit(&c)?;
        assert!(list(&c)?.is_empty());
        Ok(())
    }

    #[test]
    fn append_requires_stable_anchors_a_complete_line_and_a_bounded_delta() -> Result<()> {
        let mut bytes = vec![b'x'; WINDOW as usize + 31];
        bytes.push(b'\n');
        let old_size = bytes.len() as u64;
        let time = Some(std::time::UNIX_EPOCH);
        let mark = |bytes: &[u8]| {
            Boundary::read(&mut std::io::Cursor::new(bytes), bytes.len() as u64, time)
        };
        let old = mark(&bytes)?.unwrap();
        let ok = |bytes: &[u8]| old.extends(&mut std::io::Cursor::new(bytes), mark(bytes)?, time);
        assert!(!ok(&bytes)?);
        assert!(!ok(&bytes[..100])?);
        bytes.extend_from_slice("追加一条".as_bytes());
        assert!(!ok(&bytes)?);
        bytes.push(b'\n');
        assert!(ok(&bytes)?);
        assert!(!old.extends(&mut std::io::Cursor::new(&bytes), mark(&bytes)?, None)?);
        let size = bytes.len() as u64;
        let (start, chunk) = page(&mut std::io::Cursor::new(&bytes), size, size - old_size)?;
        assert_eq!(start, old_size);
        assert_eq!(chunk, "追加一条\n".as_bytes());
        for i in [0, old_size as usize / 2, old_size as usize - 2] {
            bytes[i] = b'y';
            assert!(!ok(&bytes)?);
            bytes[i] = b'x';
        }
        bytes.resize(bytes.len() + WINDOW as usize, b'\n');
        assert!(!ok(&bytes)?);
        Ok(())
    }

    #[test]
    fn appended_segments_preserve_completed_work_and_commit_with_the_cursor() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        let stage = |at: u64, size: u64, phrase: &str| {
            let mut u = Updates::default();
            u.segments.push(Segment {
                source: "s".into(),
                start: at,
                stamp: size.to_string(),
                reset: true,
                append: at > 0,
                boundary: Some(Boundary {
                    size,
                    fingerprint: u64::MAX,
                }),
                body: vec![json!({"source":"s","kind":"todo","text":phrase})],
            });
            u
        };
        stage(0, WINDOW + 1, "old").commit(&c)?;
        let tx = c.transaction()?;
        stage(WINDOW + 1, WINDOW + 444, "rollback").commit(&tx)?;
        tx.rollback()?;
        assert_eq!(positions(&c)?["s"].boundary.unwrap().size, WINDOW + 1);
        stage(WINDOW + 1, WINDOW + 5, "new").commit(&c)?;
        let saved = &positions(&c)?["s"];
        assert_eq!(saved.position, 0);
        assert_eq!(
            saved.boundary,
            Some(Boundary {
                size: WINDOW + 5,
                fingerprint: u64::MAX
            })
        );
        let mut view = json!({"events":[]});
        attach(&c, &mut view)?;
        assert_eq!(
            rows(&view["events"])
                .iter()
                .map(|e| field(e, "text"))
                .collect::<Vec<_>>(),
            ["old", "new"]
        );
        Updates {
            active: Some(HashSet::new()),
            ..Default::default()
        }
        .commit(&c)?;
        assert_eq!(
            c.query_row("SELECT count(*) FROM review_boundaries", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }

    #[test]
    fn boundaries_and_filtered_snapshots_survive_rollover() -> Result<()> {
        let original = "一二三\nfour\nfive\n六七八\nnine";
        for size in 1..=23 {
            let mut f = std::io::Cursor::new(original.as_bytes());
            let mut end = original.len() as u64;
            let mut pieces = vec![];
            while end > 0 {
                let (next, chunk) = page(&mut f, end, size)?;
                pieces.push(chunk);
                end = next;
            }
            pieces.reverse();
            assert_eq!(pieces.concat(), original.as_bytes(), "window {size}");
        }
        let c = Connection::open_in_memory()?;
        let mut updates = Updates::default();
        updates.snapshots.insert(
            "m".into(),
            vec![json!({"kind":"todo","text":"复核年度报表","source":"m"})],
        );
        updates.commit(&c)?;
        let mut view = json!({"events":[]});
        attach(&c, &mut view)?;
        attach(&c, &mut view)?;
        assert_eq!(rows(&view["events"]).len(), 1);
        assert_eq!(view["events"][0]["historical"], true);
        Ok(())
    }
}
