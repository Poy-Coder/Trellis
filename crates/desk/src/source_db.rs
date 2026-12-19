//! Read-only projections of the client-owned indexes. All SQL identifiers
//! come from fixed literals in an adapter, never from a database row.
use crate::source_time::{MS_MAX, SEC_MAX, SEC_MIN};
use anyhow::{ensure, Result};
use chrono::{DateTime, SecondsFormat};
use rusqlite::Connection;
use std::collections::HashSet;

pub(crate) struct Columns(HashSet<String>);

impl Columns {
    pub fn read(db: &Connection, table: &'static str) -> Result<Self> {
        let mut query = db.prepare_cached(
            "SELECT lower(name) FROM pragma_table_info(?1,'main')
             WHERE EXISTS(SELECT 1 FROM pragma_table_list
                          WHERE schema='main' AND type='table' AND name=?1 COLLATE NOCASE)",
        )?;
        let fields = query
            .query_map([table], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self(fields))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn has(&self, field: &str) -> bool {
        self.0.contains(field)
    }

    pub fn contains_all(&self, fields: &[&str]) -> bool {
        fields.iter().all(|name| self.has(name))
    }

    pub fn optional(&self, name: &'static str) -> &'static str {
        if self.has(name) {
            name
        } else {
            "NULL"
        }
    }

    /// Keep soft-deleted and archived rows out of the adapter's scan budget.
    pub fn visible(&self) -> String {
        let mut tests = vec!["1".to_owned()];
        for name in ["archived_at", "time_archived", "deleted_at", "time_deleted"] {
            if self.has(name) {
                tests.push(format!("{name} IS NULL"));
            }
        }
        for name in ["archived", "deleted", "is_archived", "is_deleted"] {
            if self.has(name) {
                tests.push(format!("({name}=0 OR lower({name}) IN ('0','false'))"));
            }
        }
        tests.join(" AND ")
    }

    pub fn require(&self, fields: &[&str]) -> Result<()> {
        ensure!(self.contains_all(fields), "会话索引缺少必要字段");
        Ok(())
    }
}

/// Normalise *before* sorting and applying the session limit. These indexes
/// may hold old seconds and newer milliseconds together. Reject malformed
/// strings (SQLite would otherwise silently cast them to 0 or accept 'now').
pub(crate) fn millis(field: &'static str) -> String {
    timestamp(field, Unit::Mixed)
}

pub(crate) enum Unit {
    Mixed,
    Seconds,
    Millis,
}

pub(crate) fn timestamp(field: &'static str, unit: Unit) -> String {
    if field == "NULL" {
        return field.into();
    }
    let n = format!("CAST({field} AS INTEGER)");
    let numeric = match unit {
        Unit::Seconds => format!("CASE WHEN {n} BETWEEN 0 AND {SEC_MAX} THEN {n}*1000 END"),
        Unit::Millis => format!("CASE WHEN {n} BETWEEN 0 AND {MS_MAX} THEN {n} END"),
        Unit::Mixed => format!(
            "CASE WHEN {n} BETWEEN {SEC_MIN} AND {SEC_MAX}
            THEN {n}*1000 WHEN {n} BETWEEN 0 AND {MS_MAX} THEN {n} END"
        ),
    };
    let fraction = match unit {
        Unit::Millis => String::new(),
        _ => format!(
            "WHEN typeof({field})='real' AND {n} BETWEEN {SEC_MIN} AND {SEC_MAX}
            THEN CAST(round({field}*1000) AS INTEGER)"
        ),
    };
    format!("CASE
        WHEN typeof({field})='integer' OR (typeof({field})='real' AND {field}={n})
          OR (typeof({field})='text' AND length({field}) BETWEEN 1 AND 13 AND {field} NOT GLOB '*[^0-9]*')
        THEN {numeric}
        {fraction}
        WHEN {field} GLOB '????-??-??[T ]??:??:??*'
        THEN CAST(round(unixepoch({field},'subsec')*1000) AS INTEGER) END")
}

pub(crate) fn stamp(ms: i64) -> Option<String> {
    Some(DateTime::from_timestamp_millis(ms)?.to_rfc3339_opts(SecondsFormat::Millis, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_projects_tables_and_recognised_timestamps() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE T(At); CREATE VIEW v AS SELECT at FROM t;")
            .unwrap();
        assert!(!Columns::read(&db, "v").unwrap().has("at"));
        let c = Columns::read(&db, "t").unwrap();
        assert!(c.has("at"));
        assert_eq!(c.optional("no_such_column"), "NULL");
        let sql = format!("SELECT {} FROM (SELECT ? AS at)", millis(c.optional("at")));
        for value in ["1700000000", "1700000000000", "2023-11-15T06:13:20+08:00"] {
            assert_eq!(
                db.query_row(&sql, [value], |r| r.get::<_, i64>(0)).unwrap(),
                1_700_000_000_000
            );
        }
        assert_eq!(
            db.query_row(&sql, [1_700_000_000.0], |r| r.get::<_, i64>(0))
                .unwrap(),
            1_700_000_000_000
        );
        let fraction = 1_700_000_000.125;
        assert_eq!(
            db.query_row(&sql, [fraction], |r| r.get::<_, i64>(0))
                .unwrap(),
            1_700_000_000_125
        );
        let ms_sql = format!(
            "SELECT {} FROM (SELECT ? AS at)",
            timestamp("at", Unit::Millis)
        );
        assert_eq!(
            db.query_row(&ms_sql, [fraction], |r| r.get::<_, Option<i64>>(0))
                .unwrap(),
            None
        );
        assert_eq!(
            db.query_row(&sql, [1.5], |r| r.get::<_, Option<i64>>(0))
                .unwrap(),
            None
        );
        for value in ["", "now", "123abc", "2025-03-01", "-1"] {
            assert_eq!(
                db.query_row(&sql, [value], |r| r.get::<_, Option<i64>>(0))
                    .unwrap(),
                None
            );
        }
    }
}
