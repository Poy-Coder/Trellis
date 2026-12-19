//! A rebuildable, bounded cache of public observations. An item is one
//! observation, not one arbitrary-length JSON array or one file. Keep the
//! archive changes in the same transaction as their byte cursors.
use super::*;
use rusqlite::params;

const MAX_ITEMS: usize = 8192;
const MAX_BYTES: usize = 8 * 1024 * 1024;
pub(in crate::review) const PER_SOURCE: usize = 256;
pub(in crate::review) const DAYS: i64 = 180;
const MAX_ITEM: usize = 24 * 1024;
const REQUESTS: usize = 32;

pub(in crate::review) fn tables(c: &Connection) -> Result<()> {
    c.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS review_records (
          source TEXT NOT NULL, staged INTEGER NOT NULL, segment INTEGER NOT NULL,
          ordinal INTEGER NOT NULL, kind TEXT NOT NULL, saved INTEGER NOT NULL,
          stamp TEXT NOT NULL, bytes INTEGER NOT NULL, body TEXT NOT NULL,
          PRIMARY KEY(source,staged,segment,ordinal));
        CREATE INDEX IF NOT EXISTS review_age ON review_records(saved);
        CREATE INDEX IF NOT EXISTS review_kind ON review_records(kind);
        CREATE INDEX IF NOT EXISTS review_limits ON review_records(
            source,staged,stamp DESC,saved DESC,segment DESC,ordinal DESC,kind,bytes);
        CREATE TABLE IF NOT EXISTS review_boundaries (
          source TEXT PRIMARY KEY, size INTEGER NOT NULL, fingerprint INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS review_windows (
          source TEXT PRIMARY KEY, stamp TEXT NOT NULL, position INTEGER NOT NULL);
    ",
    )?;
    Ok(())
}

// Workspace roots are for joining local records, not message history. Only
// the live desktop can resolve a reference through its current source list.
pub(in crate::review) fn protect(e: &mut Value) -> bool {
    let workspace = field(e, "workspace");
    if !workspace.is_empty() {
        if !workspace_allowed(workspace) {
            e.as_object_mut().unwrap().remove("workspace");
        } else if absolute(workspace) {
            let tag = identity::source(workspace);
            e.as_object_mut().unwrap().remove("workspace");
            e["workspace_ref"] = json!(tag);
        }
    }
    for field_name in ["text", "context", "request"] {
        if let Some(s) = e[field_name].as_str() {
            if s.chars().count() > 160 || !trellis_local::privacy::safe_text(s) {
                if field_name == "text" {
                    return false;
                }
                e.as_object_mut().unwrap().remove(field_name);
            }
        }
    }
    if let Some(paths) = e["files"].as_array_mut() {
        paths.retain(|p| p.as_str().is_some_and(workspace_allowed));
        paths.truncate(64);
    }
    true
}

fn absolute(value: &str) -> bool {
    Path::new(value).is_absolute()
        || value.starts_with('/')
        || value.as_bytes().get(1) == Some(&b':')
}
fn workspace_allowed(value: &str) -> bool {
    value.len() <= 2048
        && !value.contains("://")
        && !value.starts_with(r"\\")
        && !value.chars().any(char::is_control)
        && trellis_local::privacy::safe_text(value)
}

pub(in crate::review) fn remember(roots: &mut BTreeMap<String, String>, workspace: &str) {
    if absolute(workspace) && workspace_allowed(workspace) && roots.len() < 16384 {
        roots.insert(identity::source(workspace), workspace.to_owned());
    }
}

pub(in crate::review) fn hydrate(e: &mut Value, roots: &BTreeMap<String, String>) {
    if let Some(tag) = e.as_object_mut().and_then(|v| v.remove("workspace_ref")) {
        if let Some(root) = tag.as_str().and_then(|s| roots.get(s)) {
            e["workspace"] = json!(root);
        }
    }
}

pub(in crate::review) fn key(e: &Value) -> u64 {
    // Standalone file events have no session ID. Their basenames and
    // modification times can match when two folders are copied together.
    let kind = field(e, "kind");
    let path = if kind == "file" {
        e["files"][0].as_str().unwrap_or_default()
    } else {
        ""
    };
    identity::stamp([
        field(e, "source"),
        kind,
        field(e, "text"),
        field(e, "request"),
        field(e, "at"),
        field(e, "role"),
        field(e, "request_at"),
        path,
    ])
}

// Flatten one legacy segment at a time. Only drop the rebuildable old
// tables after every segment has been converted successfully.
pub(in crate::review) fn migrate(c: &Connection) -> Result<()> {
    tables(c)?;
    for (table, staged) in [("review_observations", false), ("review_incoming", true)] {
        if !c.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [table],
            |r| r.get::<_, bool>(0),
        )? {
            continue;
        }
        {
            let mut s = c.prepare(&format!(
                "SELECT source,segment,body FROM {table} ORDER BY rowid"
            ))?;
            let mut rows = s.query([])?;
            let mut batch = 0;
            while let Some(row) = rows.next()? {
                let items = serde_json::from_str::<Vec<Value>>(&row.get::<_, String>(2)?)?;
                insert(c, &row.get::<_, String>(0)?, staged, row.get(1)?, items)?;
                batch += 1;
                if batch % 64 == 0 {
                    trim(c, true)?;
                }
            }
        }
        c.execute_batch(&format!("DROP TABLE {table}"))?;
    }
    trim(c, true)?;
    Ok(())
}

pub(in crate::review) fn insert(
    c: &Connection,
    source: &str,
    staged: bool,
    segment: i64,
    items: Vec<Value>,
) -> Result<usize> {
    let mut put=c.prepare_cached("INSERT OR REPLACE INTO review_records
        (source,staged,segment,ordinal,kind,saved,stamp,bytes,body) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)")?;
    let now = Utc::now().timestamp();
    let mut n = 0;
    let mut requests = 0;
    let mut seen = HashSet::new();
    for (ordinal, mut e) in items.into_iter().enumerate().rev() {
        if !e.is_object() || !protect(&mut e) || !seen.insert(key(&e)) {
            continue;
        }
        let kind = field(&e, "kind");
        if kind == "request" {
            if requests >= REQUESTS {
                continue;
            }
            requests += 1;
        }
        let saved = field(&e, "seen")
            .parse::<DateTime<Utc>>()
            .map(|t| t.timestamp().min(now))
            .unwrap_or(now);
        if saved < now - DAYS * 86400 {
            continue;
        }
        let encoded = serde_json::to_string(&e)?;
        if encoded.len() > MAX_ITEM {
            continue;
        }
        n += put.execute(params![
            source,
            staged,
            segment,
            ordinal as i64,
            kind,
            saved,
            field(&e, "at"),
            encoded.len() as i64,
            encoded
        ])?;
        if n >= PER_SOURCE {
            break;
        }
    }
    Ok(n)
}

pub(in crate::review) fn trim(c: &Connection, changed: bool) -> Result<bool> {
    let expired = c.execute(
        "DELETE FROM review_records WHERE saved<?1",
        [Utc::now().timestamp() - DAYS * 86400],
    )?;
    if !changed {
        return Ok(expired > 0);
    }
    // Metadata only. Prefer the newest event in a long rollout even though
    // windows are read backwards. Bound requests separately from receipts.
    c.execute(
        "DELETE FROM review_records WHERE rowid IN (
        SELECT rid FROM (SELECT rowid rid,kind,
            row_number() OVER w AS n, sum(kind='request') OVER w AS requests
         FROM review_records WINDOW w AS (
            PARTITION BY source ORDER BY stamp DESC,saved DESC,segment DESC,ordinal DESC,rowid DESC
            ROWS UNBOUNDED PRECEDING))
        WHERE n>?1 OR (kind='request' AND requests>?2))",
        params![PER_SOURCE as i64, REQUESTS as i64],
    )?;
    c.execute(
        "DELETE FROM review_records WHERE rowid IN (
        SELECT rid FROM (SELECT rowid rid,row_number() OVER w AS n,sum(bytes) OVER w AS total
          FROM review_records WINDOW w AS (
              ORDER BY saved DESC,stamp DESC,rowid DESC ROWS UNBOUNDED PRECEDING))
        WHERE n>?1 OR total>?2)",
        params![MAX_ITEMS as i64, MAX_BYTES as i64],
    )?;
    Ok(true)
}

pub(in crate::review) fn count(c: &Connection) -> Result<usize> {
    Ok(c.query_row("SELECT COUNT(*) FROM review_records", [], |r| {
        r.get::<_, i64>(0)
    })? as usize)
}

pub(in crate::review) fn events(c: &Connection, events: &mut Vec<Value>) -> Result<()> {
    let mut q=c.prepare("SELECT body FROM review_records WHERE kind!='reference' ORDER BY source,segment,ordinal,staged")?;
    let mut rows = q.query([])?;
    let mut seen: HashSet<_> = events.iter().map(key).collect();
    while let Some(row) = rows.next()? {
        let mut e: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
        if seen.insert(key(&e)) {
            e["historical"] = json!(true);
            events.push(e);
        }
    }
    Ok(())
}

pub(in crate::review) fn links(c: &Connection, roots: &BTreeMap<String, String>) -> Result<Value> {
    let mut q = c.prepare(
        "SELECT body FROM review_records WHERE kind='reference' ORDER BY source,segment DESC",
    )?;
    let mut rows = q.query([])?;
    let mut refs = BTreeMap::<String, Value>::new();
    while let Some(row) = rows.next()? {
        let mut event: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
        let source = field(&event, "source").to_owned();
        if refs.len() >= 4096 && !refs.contains_key(&source) {
            continue;
        }
        let paths = event["files"].take();
        let entry = refs.entry(source).or_insert_with(|| {
            hydrate(&mut event, roots);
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
    Ok(Value::Array(refs.into_values().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_entries_are_deduplicated_filtered_and_cursors_remain_usable() -> Result<()> {
        let c = Connection::open_in_memory()?;
        c.execute_batch(
            "CREATE TABLE review_observations(source TEXT,segment INTEGER,body TEXT);
            CREATE TABLE review_incoming(source TEXT,segment INTEGER,body TEXT);",
        )?;
        let item = json!({"source":"one","kind":"todo","text":"复核排版","workspace":"/local/example/office","session":"a"});
        let hidden = json!({"kind":"todo","text":"password=sample"});
        let old = json!({"kind":"done","text":"已归档","seen":"2001-01-01T00:00:00Z"});
        let incoming =
            json!({"source":"one","kind":"open","text":"继续核对","workspace":"token=sample"});
        c.execute(
            "INSERT INTO review_observations VALUES('one',0,?1)",
            [json!([item, item, hidden, old]).to_string()],
        )?;
        c.execute(
            "INSERT INTO review_incoming VALUES('one',10,?1)",
            [json!([incoming]).to_string()],
        )?;
        migrate(&c)?;
        migrate(&c)?;
        assert_eq!(count(&c)?, 2);
        let mut items = Vec::new();
        events(&c, &mut items)?;
        let body = serde_json::to_string(&items)?;
        assert!(!body.contains("/local/example") && !body.contains("sample"));
        let mut roots = BTreeMap::new();
        remember(&mut roots, "/local/example/office");
        for e in &mut items {
            hydrate(e, &roots)
        }
        assert_eq!(items[0]["workspace"], "/local/example/office");
        assert!(items[1].get("workspace").is_none());
        assert!(!trim(&c, false)?);
        c.execute("UPDATE review_records SET saved=0", [])?;
        assert!(trim(&c, false)?);
        assert_eq!(count(&c)?, 0);
        Ok(())
    }

    #[test]
    fn row_byte_and_per_source_limits_cover_both_generations() -> Result<()> {
        let c = Connection::open_in_memory()?;
        tables(&c)?;
        let records = |k: &str, n: usize| {
            (0..n)
                .map(|i| json!({"kind":k,"text":format!("工作 {i}"),"at":format!("{i:04}")}))
                .collect()
        };
        insert(&c, "a", true, 3, records("request", 300))?;
        assert_eq!(count(&c)?, REQUESTS);
        insert(&c, "a", false, 0, records("decision", 300))?;
        trim(&c, true)?;
        assert_eq!(count(&c)?, PER_SOURCE);
        let mut rows = vec![];
        events(&c, &mut rows)?;
        assert!(rows.iter().any(|e| e["text"] == "工作 299"));
        for i in 0..34 {
            insert(
                &c,
                &i.to_string(),
                i % 2 == 1,
                0,
                records("todo", PER_SOURCE),
            )?;
        }
        trim(&c, true)?;
        assert_eq!(count(&c)?, MAX_ITEMS);
        c.execute("UPDATE review_records SET bytes=2048", [])?;
        trim(&c, true)?;
        assert_eq!(count(&c)?, MAX_BYTES / 2048);
        Ok(())
    }
}
