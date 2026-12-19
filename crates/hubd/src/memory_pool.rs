//! Keep snapshot identity, provenance and ordering apart from the immutable
//! text. The digest chooses candidates. Binary equality decides reuse.
use super::*;

// The old content column stays available to the seed/import writers. A trigger
// moves text into the pool in the same statement as the new snapshot. The
// upgrade uses the same path as future inserts, so it is atomic and restartable.
pub(super) fn migrate(db: &Connection) -> Result<()> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('memory_docs') WHERE name='body_id')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        db.execute_batch("
            CREATE TABLE memory_bodies(id INTEGER PRIMARY KEY, sha256 TEXT NOT NULL,content TEXT NOT NULL);
            CREATE INDEX idx_memory_digest ON memory_bodies(sha256);
            ALTER TABLE memory_docs ADD COLUMN body_id INTEGER REFERENCES memory_bodies(id);
            CREATE INDEX idx_memory_body ON memory_docs(body_id);
            CREATE VIEW memory_values AS SELECT
                d.id,d.source_id,d.workspace,d.rel_path,d.title,d.layer,d.topic,d.excerpt,
                COALESCE(b.content,d.content) AS content,d.sha256,d.size_bytes,d.snapshot_id,
                d.snapshot_label,d.captured_at,d.immutable,d.tags_json,d.privacy_version,d.rowid AS rid
                FROM memory_docs d LEFT JOIN memory_bodies b ON b.id=d.body_id;
            CREATE TRIGGER collect_memory_body AFTER DELETE ON memory_docs WHEN OLD.body_id IS NOT NULL
            BEGIN
                DELETE FROM memory_bodies WHERE id=OLD.body_id
                   AND NOT EXISTS(SELECT 1 FROM memory_docs WHERE body_id=OLD.body_id);
            END;
        ")?;
        for (label, event) in [("new", "INSERT"), ("legacy", "UPDATE OF sha256")] {
            db.execute_batch(&format!("
                CREATE TRIGGER pool_{label} AFTER {event} ON memory_docs WHEN NEW.body_id IS NULL
                BEGIN
                    INSERT OR IGNORE INTO settings(key,value) VALUES('memory.pending_dedup','1');
                    INSERT INTO memory_bodies(sha256,content)
                        SELECT NEW.sha256,NEW.content WHERE NOT EXISTS(
                            SELECT 1 FROM memory_bodies WHERE sha256=NEW.sha256 AND content=NEW.content COLLATE BINARY);
                    UPDATE memory_docs SET body_id=(
                        SELECT id FROM memory_bodies WHERE sha256=NEW.sha256 AND content=NEW.content COLLATE BINARY LIMIT 1
                    ),content='' WHERE rowid=NEW.rowid;
                    SELECT CASE WHEN (SELECT body_id FROM memory_docs WHERE rowid=NEW.rowid) IS NULL
                        THEN RAISE(ABORT,'无法核实记忆正文') END;
                END;
            "))?;
        }
        db.execute_batch(
            "UPDATE memory_docs SET sha256=sha256 WHERE body_id IS NULL;
            DROP TRIGGER pool_legacy;",
        )?;
    }
    Ok(())
}

// Only collapse consecutive identical versions of the SAME logical document.
// A -> B -> A retains all three snapshots. A metadata change is a real edit.
pub(super) fn compact(db: &Connection) -> Result<usize> {
    if get_setting(db, "memory.pending_dedup")?.is_none() {
        return Ok(0);
    }
    let count=db.execute("
        WITH pairs AS (
            SELECT rowid AS rid,LEAD(rowid) OVER (
                PARTITION BY source_id,workspace,rel_path ORDER BY captured_at,rowid
            ) AS newer FROM memory_docs
        )
        DELETE FROM memory_docs WHERE rowid IN (
            SELECT p.rid FROM pairs p
            JOIN memory_docs a ON a.rowid=p.rid JOIN memory_docs b ON b.rowid=p.newer
            WHERE a.body_id=b.body_id AND a.sha256=b.sha256 AND a.title=b.title
              AND a.layer=b.layer AND a.topic=b.topic AND a.excerpt=b.excerpt
              AND a.tags_json=b.tags_json AND a.immutable=b.immutable AND a.privacy_version=b.privacy_version
        )",[])?;
    if count > 0 {
        db.execute(
            "INSERT INTO settings(key,value) VALUES('memory.deduplicated',?1)
            ON CONFLICT(key) DO UPDATE SET value=CAST(value AS INTEGER)+excluded.value",
            [count as i64],
        )?;
    }
    db.execute("DELETE FROM settings WHERE key='memory.pending_dedup'", [])?;
    Ok(count)
}

pub(super) fn stats(db: &Connection) -> Result<serde_json::Value> {
    // Use snapshot metadata only. Reading every body to render the controls
    // would undo the savings from loading just the latest versions.
    let (snapshots,bodies,stored,saved) = db.query_row(
        "SELECT COALESCE(SUM(uses),0),COUNT(*),COALESCE(SUM(bytes),0),COALESCE(SUM((uses-1)*bytes),0)
        FROM (SELECT body_id,COUNT(*) AS uses,MAX(size_bytes) AS bytes FROM memory_docs
              WHERE body_id IS NOT NULL GROUP BY body_id)",
        [],
        |r| Ok((r.get::<_, i64>(0)?,r.get::<_, i64>(1)?,r.get::<_, i64>(2)?,r.get::<_, i64>(3)?)),
    )?;
    // The freelist belongs to the entire Hub database. It is not part of
    // the body savings and cannot be added to them to estimate disk space.
    let reusable: i64 = db.query_row(
        "SELECT page_size * freelist_count FROM pragma_page_size, pragma_freelist_count",
        [],
        |row| row.get(0),
    )?;
    let removed = get_setting(db, "memory.deduplicated")?
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or_default();
    Ok(
        serde_json::json!({"snapshots":snapshots, "bodies":bodies, "stored_bytes":stored, "shared":snapshots-bodies,
        "saved_bytes":saved, "deduplicated":removed, "reusable_bytes":reusable}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn pool_reuses_text_without_merging_projects_and_preserves_reverts() -> Result<()> {
        let store = Store::open(Path::new(":memory:"), false)?;
        let add = |id: &str, project: &str, text: &str, title: &str| {
            // One deliberately equal digest verifies that bytes are compared.
            store.lock().execute("INSERT INTO memory_docs VALUES(?1,'codex',?2,'a.md',?4,'','','',?3,'equal',length(?3),'s','','2026-12-01T00:00:00Z',1,'[]',1,NULL)",
                params![id,project,text,title])
        };
        add("a1", "A", "first", "one")?;
        add("a2", "A", "first", "one")?;
        add("a3", "A", "other", "one")?;
        add("a4", "A", "first", "one")?;
        add("a5", "A", "first", "renamed")?;
        add("b1", "B", "first", "one")?;
        let count = || {
            store
                .lock()
                .query_row("SELECT COUNT(*) FROM memory_bodies", [], |r| {
                    r.get::<_, i64>(0)
                })
        };
        assert_eq!(count()?, 2);
        assert_eq!(store.review_memory(true)?["deduplicated"], 1);
        assert_eq!(store.review_memory(true)?["deduplicated"], 0);
        let a = store.memory_doc_history("a2")?;
        assert_eq!(
            a.iter().map(|d| d.content.as_str()).collect::<Vec<_>>(),
            vec!["first", "first", "other", "first"]
        );
        assert_eq!(store.memory_doc_history("b1")?.len(), 1);
        let status = store.memory_policy(&json!({"action":"query"}))?;
        assert_eq!(status["stats"]["saved_bytes"], 15);
        assert_eq!(status["stats"]["snapshots"], 5);
        assert_eq!(status["stats"]["bodies"], 2);
        assert_eq!(status["stats"]["stored_bytes"], 10);
        assert_eq!(status["stats"]["shared"], 3);
        assert!(status["stats"]["reusable_bytes"].is_u64());
        assert_eq!(status["stats"]["deduplicated"], 1);
        store
            .lock()
            .execute("DELETE FROM memory_docs WHERE workspace='A'", [])?;
        assert_eq!(count()?, 1);
        assert_eq!(store.memory_doc_history("b1")?[0].content, "first");
        Ok(())
    }
    #[test]
    fn storage_report_separates_reusable_pages_from_live_snapshot_bytes() -> Result<()> {
        let store = Store::open(Path::new(":memory:"), false)?;
        let db = store.lock();
        let start = stats(&db)?["reusable_bytes"].as_i64().unwrap();
        db.execute_batch(
            "CREATE TABLE sample_pages (body BLOB);
            INSERT INTO sample_pages VALUES (zeroblob(1048576));
            DROP TABLE sample_pages;",
        )?;
        let current = stats(&db)?;
        assert!(current["reusable_bytes"].as_i64().unwrap() > start);
        assert_eq!(current["stored_bytes"], 0);
        assert_eq!(current["saved_bytes"], 0);
        assert_eq!(current["snapshots"], 0);
        Ok(())
    }
    #[test]
    fn legacy_bodies_migrate_once_and_stay_filtered_on_read() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(SCHEMA)?;
        db.execute("INSERT INTO memory_docs VALUES ('a','codex','A','a.md','','','','','password=example','sha',16,'s','','2020-01-01T00:00:00Z',1,'[]')",[])?;
        db.execute("INSERT INTO memory_docs SELECT 'b',source_id,workspace,rel_path,title,layer,topic,excerpt,
            content,sha256,size_bytes,'s2','',captured_at,immutable,tags_json FROM memory_docs WHERE id='a'", [])?;
        crate::memory::migrate(&db)?;
        migrate(&db)?;
        migrate(&db)?;
        memory_policy::finish_upgrade(&mut db)?;
        memory_policy::finish_upgrade(&mut db)?;
        assert_eq!(stats(&db)?["deduplicated"], 1);
        let doc = db.query_row("SELECT * FROM memory_values", [], map_memory_doc)?;
        assert_eq!(doc.id, "b");
        assert_eq!(doc.content, trellis_local::privacy::HIDDEN);
        let original: String =
            db.query_row("SELECT content FROM memory_bodies", [], |r| r.get(0))?;
        assert_eq!(original, "password=example");
        Ok(())
    }
}
