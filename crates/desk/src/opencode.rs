//! OpenCode v1 and v2 store different session projections in opencode.db.
//! Read fixed fields locally without starting the service or invoking its CLI.
use crate::source_db::{millis, stamp, Columns};
use crate::Session;
use anyhow::Result;
use chrono::Utc;
use rusqlite::{params, Connection};
use std::{env, path::Path};

type Work = Vec<Session>;

pub fn scan() -> Result<Work> {
    let filename = env::var_os("OPENCODE_DB")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "opencode.db".into());
    if filename == ":memory:" {
        return Ok(Work::default());
    }
    let base = trellis_local::client_paths::opencode_data()?;
    read_at(&base.join(filename)).map_err(|_| {
        anyhow::anyhow!("无法只读打开 OpenCode 会话库，请检查路径、访问权限或数据库版本")
    })
}

pub(crate) use trellis_local::storage::open_local;

fn read_at(path: &Path) -> Result<Work> {
    match open_local(path)? {
        Some(db) => read(&db),
        None => Ok(Work::default()),
    }
}

fn execution(busy: Option<i64>, idle: Option<i64>, outcome: &str) -> (&'static str, &'static str) {
    if let Some(start) = busy.filter(|b| idle.is_none_or(|i| *b > i)) {
        if trellis_local::recent_activity(Utc::now().timestamp_millis(), start) {
            return ("active", "本轮已启动");
        }
        return ("unknown", "未收到近期执行状态");
    }
    match (idle, outcome) {
        (Some(_), "succeeded") => ("done", "本轮已结束"),
        (Some(_), "failed") => ("failed", "本轮执行失败"),
        (Some(_), "interrupted") => ("idle", "本轮已中断"),
        _ => ("unknown", "本地会话记录"),
    }
}

fn read(db: &Connection) -> Result<Work> {
    // A migrated database can retain stale v1 rows, including since-deleted sessions.
    let mut fields = Columns::read(db, "session_v2")?;
    let v2 = !fields.is_empty();
    let table = if v2 {
        "session_v2"
    } else {
        fields = Columns::read(db, "session")?;
        "session"
    };
    fields.require(&["id", "time_updated", "parent_id", "time_archived"])?;
    let visible = fields.visible();
    let updated = millis("time_updated");
    let busy = millis(fields.optional("time_busy"));
    let idle = millis(fields.optional("time_idle"));
    let title = fields.optional("title");
    let directory = fields.optional("directory");
    let outcome = fields.optional("idle_outcome");
    let revert = fields.optional("revert");
    // A damaged revert boundary must not expose rewound turns. Keep the
    // session itself visible, but omit its messages and mutable todo list.
    let sql = format!(
        "SELECT id, substr({title},1,256), substr({directory},1,1024),
        {updated} AS modified_ms, {busy}, {idle}, {outcome},
        CASE WHEN {revert} IS NULL THEN NULL WHEN json_valid({revert}) THEN
             coalesce(json_extract({revert},'$.messageID'),json_extract({revert},'$.messageId'),'')
             ELSE '' END
        FROM {table} WHERE {visible} AND parent_id IS NULL AND length(id) BETWEEN 5 AND 128
        ORDER BY modified_ms DESC, id LIMIT 200"
    );
    let supports = |table, names: &[&str]| -> Result<bool> {
        Ok(Columns::read(db, table)?.contains_all(names))
    };
    let modern = v2
        && supports(
            "session_message",
            &["id", "session_id", "type", "seq", "time_created", "data"],
        )?;
    let legacy = !v2 && supports("message", &["id", "session_id", "time_created", "data"])?;
    let has_parts = legacy && supports("part", &["id", "session_id", "message_id", "data"])?;
    let mut q = db.prepare(&sql)?;
    let mut list = q.query([])?;
    let mut sessions = Work::default();
    while let Some(row) = list.next()? {
        let Ok(id) = row.get::<_, String>(0) else {
            continue;
        };
        if !id.starts_with("ses_")
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            continue;
        }
        let Some(updated_at) = row.get::<_, i64>(3).ok().and_then(stamp) else {
            continue;
        };
        let title = row
            .get::<_, String>(1)
            .ok()
            .filter(|t| crate::extract::ordinary_request(t))
            .map(|t| {
                t.split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(120)
                    .collect()
            })
            .unwrap_or_else(|| format!("OpenCode 会话 · {}", &id[id.len().saturating_sub(6)..]));
        let (state, detail) = execution(
            row.get(4)?,
            row.get(5)?,
            &row.get::<_, String>(6).unwrap_or_default(),
        );
        let mut s = Session {
            agent: "opencode".into(),
            id,
            title,
            state: state.into(),
            detail: detail.into(),
            workspace: row.get(2).unwrap_or_default(),
            updated_at,
            messages: None,
            hints: Default::default(),
        };
        if sessions.len() < 50 {
            let revert = row
                .get::<_, Option<String>>(7)
                .unwrap_or_else(|_| Some(String::new()));
            if revert
                .as_deref()
                .is_some_and(|id| id.trim().is_empty() || id.len() > 256)
            {
                sessions.push(s);
                continue;
            }
            let mut reader = Transcript { session: &mut s };
            if modern {
                reader.modern(db, revert.as_deref())?;
            } else if legacy {
                reader.legacy(db, revert.as_deref(), has_parts)?;
            }
        }
        sessions.push(s);
    }
    Ok(sessions)
}

struct Transcript<'a> {
    session: &'a mut Session,
}

impl Transcript<'_> {
    fn request(&mut self, text: &str, at: i64, complete: bool) {
        if text.len() <= 4096 {
            if complete && !text.is_empty() {
                if self.session.hints.digest.is_empty() {
                    self.session.hints.digest = trellis_local::radar::digest(text, "");
                }
                self.session.hints.scope.observe(text);
                self.session.hints.outline.see_at(text, at);
            }
        }
    }

    // Only the assistant message projection owns usage. Do not also sum
    // tool parts, step-finish events or the session rollup.
    fn usage(&mut self, rows: &mut rusqlite::Rows<'_>) -> Result<()> {
        let mut messages = std::collections::BTreeMap::new();
        while let Some(row) = rows.next()? {
            if let (Ok(id), Ok(raw)) = (row.get::<_, String>(0), row.get::<_, String>(1)) {
                if id.is_empty() {
                    continue;
                }
                if let Some(t) = serde_json::from_str(&raw)
                    .ok()
                    .as_ref()
                    .and_then(crate::token_usage::opencode)
                {
                    messages.entry(id).or_insert(t);
                }
            }
        }
        self.session.hints.tokens = messages
            .into_values()
            .reduce(trellis_local::vault::TokenUsage::combine);
        Ok(())
    }

    fn legacy(&mut self, db: &Connection, revert: Option<&str>, has_parts: bool) -> Result<()> {
        let mut usage = db.prepare_cached(
            "SELECT id,CASE WHEN length(CAST(data AS BLOB))<=65536 AND json_valid(data)
              THEN CASE WHEN json_extract(data,'$.role')='assistant' THEN json_extract(data,'$.tokens') END END
             FROM message WHERE session_id=?1 AND (?2 IS NULL OR id < ?2)
             ORDER BY time_created DESC,id DESC LIMIT 4096")?;
        self.usage(&mut usage.query(params![self.session.id, revert])?)?;
        if !has_parts {
            return Ok(());
        }
        // OpenCode v1 stores ascending message IDs and separate text parts.
        // Query only actual, visible user text; never promote a tool or attachment.
        let mut q = db.prepare_cached(
            "WITH tail AS MATERIALIZED (
              SELECT id,time_created,CASE WHEN length(CAST(data AS BLOB))<=65536 THEN data END AS data
              FROM message WHERE session_id=?1 AND (?2 IS NULL OR id < ?2)
              ORDER BY time_created DESC, id DESC LIMIT 256),
             recent AS MATERIALIZED (
              SELECT id,time_created,CASE WHEN json_valid(data) THEN
                coalesce(json_extract(data,'$.synthetic'),0)=0 AND coalesce(json_extract(data,'$.ignored'),0)=0
                END AS eligible FROM tail WHERE CASE WHEN json_valid(data) THEN json_extract(data,'$.role')='user' END
              ORDER BY time_created DESC, id DESC LIMIT 64)
             SELECT m.id,m.time_created,json_extract(p.data,'$.text'),m.eligible
             FROM recent m CROSS JOIN part p ON p.message_id=m.id AND p.session_id=?1
             WHERE CASE WHEN length(CAST(p.data AS BLOB))<=16384 AND json_valid(p.data)
               THEN json_extract(p.data,'$.type')='text'
                AND json_type(p.data,'$.text')='text' AND coalesce(json_extract(p.data,'$.synthetic'),0)=0
                AND coalesce(json_extract(p.data,'$.ignored'),0)=0 END
             ORDER BY m.time_created DESC, m.id DESC, p.id LIMIT 128")?;
        let mut rows = q.query(params![self.session.id, revert])?;
        let mut current = String::new();
        let mut input = String::new();
        let mut created = 0;
        let mut part_count = 0;
        let mut eligible = false;
        while let Some(row) = rows.next()? {
            part_count += 1;
            let (Ok(id), Ok(at)) = (row.get::<_, String>(0), row.get::<_, i64>(1)) else {
                continue;
            };
            if current != id {
                self.request(&input, created, eligible);
                current = id;
                created = at;
                eligible = row.get(3).unwrap_or(false);
                input.clear();
            }
            if input.len() <= 4096 {
                input.push_str(&row.get::<_, String>(2)?)
            }
        }
        // The v1 part limit can cut the oldest message in mid-directory.
        self.request(&input, created, eligible && part_count < 128);
        Ok(())
    }

    fn modern(&mut self, db: &Connection, revert: Option<&str>) -> Result<()> {
        let end = if let Some(id) = revert {
            db.query_row(
                "SELECT seq FROM session_message WHERE session_id=?1 AND id=?2",
                params![self.session.id, id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
        } else {
            i64::MAX
        };
        let mut usage = db.prepare_cached(
            "SELECT id,CASE WHEN length(CAST(data AS BLOB))<=65536 AND json_valid(data)
              THEN json_extract(data,'$.tokens') END
             FROM session_message WHERE session_id=?1 AND type='assistant' AND seq<?2
             ORDER BY seq DESC LIMIT 4096",
        )?;
        self.usage(&mut usage.query(params![self.session.id, end])?)?;
        let mut q = db.prepare_cached(
            "SELECT time_created, CASE WHEN length(CAST(data AS BLOB))<=65536 AND json_valid(data)
              THEN json_extract(data,'$.text') END,seq,
              CASE WHEN length(CAST(data AS BLOB))<=65536 AND json_valid(data) THEN
                coalesce(json_extract(data,'$.synthetic'),0)=0
                AND coalesce(json_extract(data,'$.ignored'),0)=0
                AND coalesce(json_extract(data,'$.role'),'user')='user' END
             FROM session_message
             WHERE session_id=?1 AND type='user' AND seq<?2 ORDER BY seq DESC LIMIT 64",
        )?;
        let mut rows = q.query(params![self.session.id, end])?;
        while let Some(row) = rows.next()? {
            if let (Ok(text), Ok(at), Ok(_seq)) =
                (row.get::<_, String>(1), row.get(0), row.get::<_, i64>(2))
            {
                self.request(&text, at, row.get(3).unwrap_or(false));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn busy_expires_unless_finished_first() {
        let now = chrono::Utc::now().timestamp_millis();
        assert_eq!(super::execution(Some(now - 600_000), None, "").0, "active");
        assert_eq!(super::execution(Some(now - 960_000), None, "").0, "unknown");
        assert_eq!(
            super::execution(Some(now - 600_000), Some(now), "succeeded").0,
            "done"
        );
    }
    use super::*;
    use std::fs;

    const V1: &str = r#"
        CREATE TABLE session(id TEXT, title TEXT, directory TEXT, time_updated INTEGER, parent_id TEXT, time_archived INTEGER);
        CREATE TABLE message(id TEXT, session_id TEXT, time_created INTEGER, data TEXT);
        CREATE TABLE part(id TEXT, session_id TEXT, message_id TEXT, data TEXT);
        CREATE TABLE todo(session_id TEXT, content TEXT, status TEXT, position INTEGER, time_updated INTEGER);
        INSERT INTO session VALUES ('ses_1','采购讨论','/work',1000,NULL,NULL),
            ('ses_child','子会话','/work',1100,'ses_1',NULL),
            ('ses_old','旧会话','/work',1100,NULL,1100);
        INSERT INTO message VALUES ('m1','ses_1',100,'{"role":"user"}'),('m2','ses_1',200,'{"role":"user"}'),
            ('m3','ses_1',300,'{"role":"assistant"}'),('m4','ses_1',400,'{"role":"user"}');
        INSERT INTO part VALUES ('p1','ses_1','m1','{"type":"text","text":"核对采购清单"}'),
            ('p2','ses_1','m2','{"type":"text","text":"接下来帮我"}'),
            ('p3','ses_1','m2','{"type":"text","text":"部署公司主页"}'),
            ('p4','ses_1','m3','{"type":"text","text":"整理工作记录"}'),
            ('p5','ses_1','m4','{"type":"text","text":"起草采访提纲","synthetic":true}'),
            ('p6','ses_1','m4','{"type":"text","text":"整理下个月的报表","ignored":true}'),
            ('p7','ses_1','m4','{"type":"tool","text":"重启网站服务"}'),
            ('p8','ses_other','m4','{"type":"text","text":"写会议纪要"}'),
            ('p9','ses_1','m4','{broken');
        INSERT INTO todo VALUES ('ses_1','核对采购清单','completed',0,900),
            ('ses_1','取消操作','cancelled',1,900),('ses_1','password=private','pending',2,900);
    "#;
    const V2: &str = r#"
        CREATE TABLE session_v2(id TEXT,title TEXT,directory TEXT,time_updated INTEGER,parent_id TEXT,time_archived INTEGER,
            time_busy INTEGER,time_idle INTEGER,idle_outcome TEXT,revert TEXT);
        CREATE TABLE session_message(id TEXT,session_id TEXT,type TEXT,seq INTEGER,time_created INTEGER,data TEXT);
        INSERT INTO session_v2 VALUES ('ses_2','文档讨论','/work',900,NULL,NULL,500,800,'succeeded','{"messageID":"m8"}');
        INSERT INTO session_message VALUES
            ('m1','ses_2','user',1,200,'{"text":"编制销售报表"}'),
            ('m2','ses_2','assistant',2,210,'{"content":[{"type":"tool","name":"todowrite","state":{"status":"completed","input":{"todos":[{"content":"编制销售报表","status":"in_progress"}]}}}]}'),
            ('m3','ses_2','user',3,200,'{"text":"另一个任务：起草会议纪要"}'),
            ('m4','ses_2','synthetic',4,220,'{"text":"创建内部工单"}'),
            ('m5','ses_2','user',5,230,'{"text":"继续"}'),
            ('m6','ses_2','assistant',6,300,'{"content":[]}'),
            ('m7','ses_2','user',7,310,'{"text":"写一篇文章；password=private"}'),
            ('m8','ses_2','user',8,320,'{"text":"分析季度销售数据"}'),
            ('m9','ses_2','assistant',9,330,'{"content":[{"type":"tool","name":"todowrite","state":{"status":"completed","input":{"todos":[]}}}]}');
    "#;

    #[test]
    fn assistant_usage_is_deduplicated_in_both_projections() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(V1).unwrap();
        assert!(read(&db).unwrap()[0].hints.tokens.is_none());
        let data = r#"{"role":"assistant","tokens":{"input":5,"output":2,"cache":{"read":7,"write":1},"reasoning":1}}"#;
        for _ in 0..2 {
            db.execute("INSERT INTO message VALUES('m5','ses_1',500,?1)", [data])
                .unwrap();
        }
        let t = read(&db).unwrap()[0].hints.tokens.unwrap();
        assert_eq!(
            (t.input, t.output, t.cache_read, t.cache_write, t.total),
            (13, 3, 7, 1, 16)
        );
        db.execute_batch(V2).unwrap();
        db.execute(
            "UPDATE session_message SET data=?1 WHERE id IN ('m1','m2','m9')",
            [data],
        )
        .unwrap();
        assert_eq!(read(&db).unwrap()[0].hints.tokens, Some(t));
    }
    #[test]
    fn older_index_retains_valid_sessions_and_ignores_broken_optional_tables() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE session(id, time_updated, parent_id, time_archived);
            CREATE TABLE part(id); CREATE TABLE message(id); CREATE TABLE todo(id);
            INSERT INTO session VALUES ('ses_old', 1700000000000, NULL, NULL),
              ('ses_new','1700000120',NULL,NULL), ('ses_bad','now',NULL,NULL),
              ('ses_private',1700000999000, NULL, 1), ('ses_child',1700000999000,'ses_new',NULL);",
        )
        .unwrap();
        let sessions = read(&db).unwrap();
        assert_eq!(
            sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["ses_new", "ses_old"]
        );
        assert_eq!(sessions[0].updated_at, "2023-11-14T22:15:20.000Z");
        db.execute_batch("CREATE TABLE session_v2(id);").unwrap();
        assert!(read(&db).is_err(), "never fall back to superseded sessions");
    }

    #[test]
    fn bad_rows_are_local_and_rewinds_never_promote_hidden_messages() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(V1).unwrap();
        db.execute_batch("INSERT INTO todo VALUES ('ses_1','异常条目',NULL,9,900);
            INSERT INTO message VALUES ('m5','ses_1',NULL,'{\"role\":\"user\"}');
            INSERT INTO part VALUES ('p11','ses_1','m5','{\"type\":\"text\",\"text\":\"无效日期\"}');").unwrap();
        assert_eq!(read(&db).unwrap()[0].id, "ses_1");
        db.execute_batch(V2).unwrap();
        db.execute("UPDATE session_v2 SET revert=?1", [r#"{"messageId":"m8"}"#])
            .unwrap();
        assert_eq!(read(&db).unwrap()[0].id, "ses_2");
        for val in ["{", "{}", r#"{"messageID":123}"#] {
            db.execute("UPDATE session_v2 SET revert=?1", [val])
                .unwrap();
            let sessions = read(&db).unwrap();
            assert_eq!(sessions.len(), 1);
        }
    }

    #[test]
    fn project_scope_uses_only_visible_user_requests_across_both_versions() {
        let db = Connection::open_in_memory().unwrap();
        let expected = crate::project_scope::Scope::Directory(crate::identity::hint(&[
            "folder",
            "d:/clients/lily",
        ]));
        db.execute_batch(V1).unwrap();
        db.execute_batch(r#"
            UPDATE part SET data='{"type":"text","text":"项目目录：D:/Clients/Other"}' WHERE id='p4';
            UPDATE part SET data='{"type":"text","text":"项目目录：D:/Clients/Lily"}' WHERE id='p1';
            UPDATE todo SET content='项目目录：D:/Clients/Other';"#).unwrap();
        assert_eq!(read(&db).unwrap()[0].hints.scope, expected);
        db.execute_batch(V2).unwrap();
        db.execute_batch(r#"
            UPDATE session_message SET data='{"text":"项目目录：D:/Clients/Lily"}' WHERE id='m3';
            UPDATE session_message SET data='{"text":"项目目录：D:/Clients/Other"}' WHERE id='m8';
            UPDATE session_message SET data='{"text":"项目目录：D:/Clients/Other","synthetic":true}' WHERE id='m7';"#).unwrap();
        assert_eq!(read(&db).unwrap()[0].hints.scope, expected);
        db.execute("UPDATE session_v2 SET revert=NULL", []).unwrap();
        assert!(matches!(
            read(&db).unwrap()[0].hints.scope,
            crate::project_scope::Scope::Multiple(_)
        ));
    }

    #[test]
    fn v1_reads_session_metadata() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(V1).unwrap();
        let sessions = read(&db).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "采购讨论");
    }

    #[test]
    fn v2_migration_and_revert() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(V1).unwrap();
        db.execute_batch(V2).unwrap();
        let sessions = read(&db).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "ses_2");
        assert_eq!(sessions[0].state, "done");
    }

    #[test]
    fn missing_database_live_wal_and_closed_files_are_read_only() {
        let base = std::env::temp_dir();
        #[cfg(not(windows))]
        let base = base.canonicalize().unwrap();
        let path = base.join(format!("opencode-#%-{}.db", uuid::Uuid::new_v4()));
        assert!(read_at(&path).unwrap().is_empty());
        assert!(!path.exists());
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        db.execute_batch(V2).unwrap();
        let check = || assert_eq!(read_at(&path).unwrap()[0].id, "ses_2");
        check();
        crate::wal_test::check_closed(db, &path, check);
        fs::remove_file(path).unwrap();
    }
}
