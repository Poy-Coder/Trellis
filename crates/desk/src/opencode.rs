//! OpenCode v1 and v2 store different session projections in opencode.db.
//! Read fixed fields locally without starting the service or invoking its CLI.
use crate::source_db::{millis, stamp, Columns};
use crate::{
    extract::{ordinary_request, request_titles},
    Extracted, Session,
};
use anyhow::Result;
use chrono::Utc;
use rusqlite::{params, Connection};
use std::{env, path::Path};

type Work = (Vec<Session>, Vec<Extracted>);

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
    let separate = modern
        && supports(
            "session_part",
            &["message_id", "session_id", "type", "ordinal", "data"],
        )?;
    let legacy = !v2
        && supports("message", &["id", "session_id", "time_created", "data"])?
        && supports("part", &["id", "session_id", "message_id", "data"])?;
    let todos = !v2
        && supports(
            "todo",
            &[
                "session_id",
                "content",
                "status",
                "time_updated",
                "position",
            ],
        )?;
    let mut q = db.prepare(&sql)?;
    let mut list = q.query([])?;
    let (mut sessions, mut tasks) = Work::default();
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
            .filter(|t| ordinary_request(t))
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
            let mut task_list = Tasks {
                session: &mut s,
                rows: Vec::new(),
            };
            if modern {
                task_list.modern(db, revert.as_deref(), separate)?;
            } else if !v2 {
                if legacy {
                    task_list.legacy(db, revert.as_deref())?;
                }
                // v1's mutable todo table has no link to the message that wrote it.
                if todos && revert.is_none() {
                    let mut todos = db.prepare_cached("SELECT content,status,time_updated FROM todo
                        WHERE session_id=?1 AND length(content) BETWEEN 1 AND 512 ORDER BY position LIMIT 64")?;
                    let mut entries = todos.query([&task_list.session.id])?;
                    while let Some(t) = entries.next()? {
                        if let (Ok(text), Ok(status), Ok(at)) = (t.get(0), t.get(1), t.get(2)) {
                            task_list.todo(text, status, at);
                        }
                    }
                }
            }
            tasks.extend(task_list.rows);
        }
        sessions.push(s);
    }
    Ok((sessions, tasks))
}

struct Tasks<'a> {
    session: &'a mut Session,
    rows: Vec<Extracted>,
}

impl Tasks<'_> {
    fn add(&mut self, title: String, status: &str, at: i64, topic_order: u64) {
        // Read newest first. Repeated mentions keep the newest chronology
        // and the same local key, including when a todo later confirms them.
        if let Some(existing) = self.rows.iter_mut().find(|r| r.title == title) {
            if !status.is_empty() {
                existing.source = "会话待办".into();
                existing.status = status.into();
                existing.updated_at = stamp(at).unwrap_or_else(|| self.session.updated_at.clone());
            }
            return;
        }
        self.rows.push(Extracted {
            agent: "opencode".into(),
            session: self.session.id.clone(),
            key: format!("item-{:016x}", crate::identity::text(&title)),
            title,
            status: status.into(),
            blocked: false,
            source: if status.is_empty() {
                "用户请求"
            } else {
                "会话待办"
            }
            .into(),
            updated_at: stamp(at).unwrap_or_else(|| self.session.updated_at.clone()),
            topic_order,
        });
    }

    fn request(&mut self, text: &str, at: i64, order: u64, complete: bool) {
        if text.len() <= 4096 {
            if complete && !text.is_empty() {
                self.session.hints.scope.observe(text);
                self.session.hints.outline.see_at(text, at);
            }
            for title in request_titles(text) {
                if self.rows.len() >= 48 {
                    break;
                }
                self.add(title, "", at, order);
            }
        }
    }

    fn todo(&mut self, text: String, status: String, at: i64) {
        let Some(status) = crate::extract::checklist_status(&status) else {
            return;
        };
        if text.chars().count() <= 512 && ordinary_request(&text) {
            self.add(text.trim().chars().take(120).collect(), status, at, 0);
        }
    }

    fn legacy(&mut self, db: &Connection, revert: Option<&str>) -> Result<()> {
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
        let mut order = 65;
        let mut part_count = 0;
        let mut eligible = false;
        while let Some(row) = rows.next()? {
            part_count += 1;
            let (Ok(id), Ok(at)) = (row.get::<_, String>(0), row.get::<_, i64>(1)) else {
                continue;
            };
            if current != id {
                self.request(&input, created, order, eligible);
                order -= 1;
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
        self.request(&input, created, order, eligible && part_count < 128);
        Ok(())
    }

    fn modern(&mut self, db: &Connection, revert: Option<&str>, parts: bool) -> Result<()> {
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
            if let (Ok(text), Ok(at), Ok(seq)) =
                (row.get::<_, String>(1), row.get(0), row.get::<_, i64>(2))
            {
                self.request(
                    &text,
                    at,
                    seq.max(0) as u64 + 1,
                    row.get(3).unwrap_or(false),
                );
            }
        }
        // Mirror OpenCode's TUI: only the last completed todowrite before
        // the revert boundary is authoritative. Older v2 stored parts inline.
        let separate = if parts {
            "UNION ALL SELECT m.seq,p.ordinal,m.time_created,p.data
             FROM recent m CROSS JOIN session_part p ON p.message_id=m.id AND p.session_id=?1
             WHERE p.type='tool' AND length(CAST(p.data AS BLOB))<=131072"
        } else {
            ""
        };
        let sql = format!(
            "WITH recent AS MATERIALIZED (
                SELECT id,seq,time_created, CASE WHEN length(CAST(data AS BLOB))<=131072 AND json_valid(data)
                    THEN CASE WHEN json_type(data,'$.content')='array' THEN json_extract(data,'$.content') END END AS content
                FROM session_message WHERE session_id=?1 AND type='assistant' AND seq<?2
                ORDER BY seq DESC LIMIT 96),
              calls(seq,ordinal,at,data) AS (
                SELECT m.seq,c.key,m.time_created,c.value FROM recent m,json_each(m.content) c WHERE c.type='object'
                {separate})
             SELECT at,json_extract(data,'$.state.input.todos') FROM calls
             WHERE CASE WHEN json_valid(data) THEN json_extract(data,'$.type')='tool'
                AND json_extract(data,'$.name')='todowrite' AND json_extract(data,'$.state.status')='completed' END
             ORDER BY seq DESC, ordinal DESC LIMIT 1");
        let mut q = db.prepare_cached(&sql)?;
        let mut rows = q.query(params![self.session.id, end])?;
        if let Some(row) = rows.next()? {
            let Ok(at) = row.get(0) else { return Ok(()) };
            if let Some(items) = row
                .get::<_, String>(1)
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(&s).ok())
            {
                for item in items.iter().take(64) {
                    if let (Some(name), Some(status)) =
                        (item["content"].as_str(), item["status"].as_str())
                    {
                        self.todo(name.into(), status.into(), at);
                    }
                }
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
        let (sessions, tasks) = read(&db).unwrap();
        assert_eq!(
            sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["ses_new", "ses_old"]
        );
        assert!(tasks.is_empty());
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
        assert_eq!(read(&db).unwrap().1.len(), 3);
        db.execute_batch(V2).unwrap();
        db.execute("UPDATE session_v2 SET revert=?1", [r#"{"messageId":"m8"}"#])
            .unwrap();
        assert_eq!(read(&db).unwrap().1.len(), 2);
        for val in ["{", "{}", r#"{"messageID":123}"#] {
            db.execute("UPDATE session_v2 SET revert=?1", [val])
                .unwrap();
            let (sessions, tasks) = read(&db).unwrap();
            assert_eq!(sessions.len(), 1);
            assert!(tasks.is_empty());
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
        assert_eq!(read(&db).unwrap().0[0].hints.scope, expected);
        db.execute_batch(V2).unwrap();
        db.execute_batch(r#"
            UPDATE session_message SET data='{"text":"项目目录：D:/Clients/Lily"}' WHERE id='m3';
            UPDATE session_message SET data='{"text":"项目目录：D:/Clients/Other"}' WHERE id='m8';
            UPDATE session_message SET data='{"text":"项目目录：D:/Clients/Other","synthetic":true}' WHERE id='m7';"#).unwrap();
        assert_eq!(read(&db).unwrap().0[0].hints.scope, expected);
        db.execute("UPDATE session_v2 SET revert=NULL", []).unwrap();
        assert!(matches!(
            read(&db).unwrap().0[0].hints.scope,
            crate::project_scope::Scope::Multiple(_)
        ));
    }

    #[test]
    fn v1_user_text_and_todos_keep_separate_progress() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(V1).unwrap();
        let (sessions, tasks) = read(&db).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "采购讨论");
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[2].title, "取消操作");
        assert_eq!(tasks[2].status, "abandoned");
        assert_eq!(tasks[0].title, "部署公司主页");
        assert!(tasks[0].status.is_empty());
        assert!(tasks[0].topic_order > tasks[1].topic_order);
        assert_eq!(tasks[1].status, "done");
        db.execute("DELETE FROM todo", []).unwrap();
        assert_eq!(read(&db).unwrap().1[1].key, tasks[1].key);
    }

    #[test]
    fn v2_migration_revert_and_todo_storage_variants() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(V1).unwrap();
        db.execute_batch(V2).unwrap();
        let (sessions, tasks) = read(&db).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "ses_2");
        assert_eq!(sessions[0].state, "done");
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].title, "起草会议纪要");
        assert!(tasks[0].status.is_empty());
        assert!(tasks[0].topic_order > tasks[1].topic_order);
        assert_eq!(tasks[1].status, "doing");
        db.execute_batch(r#"
            CREATE TABLE session_part(message_id TEXT, session_id TEXT, ordinal INTEGER, type TEXT, data TEXT);
            INSERT INTO session_part VALUES
                ('m6','ses_2',0,'tool','{"type":"tool","name":"todowrite","state":{"status":"completed","input":{"todos":[{"content":"编制销售报表","status":"completed"}]}}}'),
                ('m6','ses_2',1,'tool','{"type":"tool","name":"todowrite","state":{"status":"failed","input":{"todos":[]}}}'),
                ('m6','ses_2',2,'tool','{"type":"tool","name":"different","state":{"status":"completed","input":{"todos":[]}}}');
        "#).unwrap();
        let changed = read(&db).unwrap().1;
        assert_eq!(changed[1].key, tasks[1].key);
        assert_eq!(changed[1].status, "done");
        assert!(changed[0].status.is_empty());
    }

    #[test]
    fn missing_database_live_wal_and_closed_files_are_read_only() {
        let base = std::env::temp_dir();
        #[cfg(not(windows))]
        let base = base.canonicalize().unwrap();
        let path = base.join(format!("opencode-#%-{}.db", uuid::Uuid::new_v4()));
        assert!(read_at(&path).unwrap().0.is_empty());
        assert!(!path.exists());
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        db.execute_batch(V2).unwrap();
        let check = || assert_eq!(read_at(&path).unwrap().1.len(), 2);
        check();
        crate::wal_test::check_closed(db, &path, check);
        fs::remove_file(path).unwrap();
    }
}
