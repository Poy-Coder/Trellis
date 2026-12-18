//! OpenCode v1 and v2 store different session projections in opencode.db.
//! Read fixed fields locally without starting the service or invoking its CLI.
use crate::{
    extract::{ordinary_request, request_titles},
    Extracted, Session,
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection, OpenFlags};
use std::{
    collections::HashSet,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Component, Path, PathBuf},
    time::Duration,
};

type Work = (Vec<Session>, Vec<Extracted>);

pub fn scan() -> Result<Work> {
    let filename = env::var_os("OPENCODE_DB")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "opencode.db".into());
    if filename == ":memory:" {
        return Ok(Work::default());
    }
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".local/share")))
        .context("找不到 OpenCode 数据目录")?;
    read_at(&base.join("opencode").join(filename)).map_err(|_| {
        anyhow::anyhow!("无法只读打开 OpenCode 会话库，请检查路径、访问权限或数据库版本")
    })
}

fn regular(path: &Path, directory: bool) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(meta.file_attributes() & 0x400 == 0, "不支持重解析点");
            }
            ensure!(
                if directory {
                    meta.is_dir()
                } else {
                    meta.is_file()
                },
                "不是常规路径"
            );
            Ok(true)
        }
    }
}

fn read_at(path: &Path) -> Result<Work> {
    match open_local(path)? {
        Some(db) => read(&db),
        None => Ok(Work::default()),
    }
}

/// Read an existing local SQLite snapshot without creating files in the client.
pub(crate) fn open_local(path: &Path) -> Result<Option<Connection>> {
    ensure!(
        path.is_absolute() && !path.components().any(|p| p == Component::ParentDir),
        "无效路径"
    );
    let file = path.to_str().context("无效路径")?;
    #[cfg(windows)]
    let file = file.replace('\\', "/");
    ensure!(!file.starts_with("//"), "只支持本机路径");
    for parent in path
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .filter(|p| p.is_absolute())
    {
        if !regular(parent, true)? {
            return Ok(None);
        }
    }
    if !regular(path, false)? {
        return Ok(None);
    }
    let sidecar = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        regular(Path::new(&name), false)
    };
    let wal = sidecar("-wal")?;
    let shm = sidecar("-shm")?;
    sidecar("-journal")?;
    // Follow committed WAL rows only when SQLite's files already exist.
    // Without them immutable mode prevents a reader from creating sidecars.
    let mode = if wal && shm {
        "mode=ro"
    } else {
        "mode=ro&immutable=1"
    };
    let encoded = file
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    let db = Connection::open_with_flags(
        format!("file:{encoded}?{mode}"),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(200))?;
    db.execute_batch(
        "PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; BEGIN;",
    )?;
    Ok(Some(db))
}

fn stamp(ms: i64) -> Option<String> {
    Some(DateTime::from_timestamp_millis(ms)?.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn execution(busy: Option<i64>, idle: Option<i64>, outcome: &str) -> (&'static str, &'static str) {
    if let Some(start) = busy.filter(|b| idle.is_none_or(|i| *b > i)) {
        if (0..=300_000).contains(&Utc::now().timestamp_millis().saturating_sub(start)) {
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
    let tables = db.prepare("SELECT name FROM pragma_table_list WHERE schema='main' AND type='table'
        AND name IN ('session_v2','session_message','session_part','session','message','part','todo')")?
        .query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<HashSet<_>>>()?;
    // A migrated database can retain stale v1 rows, including since-deleted sessions.
    let v2 = tables.contains("session_v2");
    let table = if v2 { "session_v2" } else { "session" };
    ensure!(tables.contains(table), "未识别的会话库");
    let fields = db
        .prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let optional = |name: &'static str| if fields.contains(name) { name } else { "NULL" };
    let sql = format!("SELECT id, substr(title,1,256), substr(directory,1,1024), time_updated,
        {}, {}, {}, CASE WHEN json_valid({3}) THEN json_extract({3},'$.messageID') END
        FROM {table} WHERE parent_id IS NULL AND time_archived IS NULL AND length(id) BETWEEN 5 AND 128
        ORDER BY time_updated DESC, id LIMIT 200", optional("time_busy"), optional("time_idle"),
        optional("idle_outcome"), optional("revert"));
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
        let s = Session {
            agent: "opencode".into(),
            id,
            title,
            state: state.into(),
            detail: detail.into(),
            workspace: row.get(2).unwrap_or_default(),
            updated_at,
            messages: None,
        };
        if sessions.len() < 50 {
            let revert = row.get::<_, Option<String>>(7)?;
            let mut task_list = Tasks {
                session: &s,
                rows: Vec::new(),
            };
            if v2 && tables.contains("session_message") {
                task_list.modern(db, revert.as_deref(), tables.contains("session_part"))?;
            } else if !v2 {
                if tables.contains("message") && tables.contains("part") {
                    task_list.legacy(db, revert.as_deref())?;
                }
                // v1's mutable todo table has no link to the message that wrote it.
                if tables.contains("todo") && revert.is_none() {
                    let mut todos = db.prepare_cached("SELECT content,status,time_updated FROM todo
                        WHERE session_id=?1 AND length(content) BETWEEN 1 AND 512 ORDER BY position LIMIT 64")?;
                    let mut entries = todos.query([&s.id])?;
                    while let Some(t) = entries.next()? {
                        task_list.todo(t.get(0)?, t.get(1)?, t.get(2)?);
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
    session: &'a Session,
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
        let mut h = DefaultHasher::new();
        title.hash(&mut h);
        self.rows.push(Extracted {
            agent: "opencode".into(),
            session: self.session.id.clone(),
            key: format!("item-{:016x}", h.finish()),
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

    fn request(&mut self, text: &str, at: i64, order: u64) {
        if text.len() <= 4096 {
            for title in request_titles(text) {
                if self.rows.len() >= 48 {
                    break;
                }
                self.add(title, "", at, order);
            }
        }
    }

    fn todo(&mut self, text: String, status: String, at: i64) {
        let status = match status.as_str() {
            "pending" => "todo",
            "in_progress" => "doing",
            "completed" => "done",
            _ => return,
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
              SELECT id,time_created,CASE WHEN octet_length(data)<=65536 THEN data END AS data
              FROM message WHERE session_id=?1 AND (?2 IS NULL OR id < ?2)
              ORDER BY time_created DESC, id DESC LIMIT 256),
             recent AS MATERIALIZED (
              SELECT id,time_created FROM tail WHERE CASE WHEN json_valid(data) THEN json_extract(data,'$.role')='user' END
              ORDER BY time_created DESC, id DESC LIMIT 64)
             SELECT m.id,m.time_created,json_extract(p.data,'$.text')
             FROM recent m CROSS JOIN part p ON p.message_id=m.id AND p.session_id=?1
             WHERE CASE WHEN octet_length(p.data)<=16384 AND json_valid(p.data)
               THEN json_extract(p.data,'$.type')='text'
                AND json_type(p.data,'$.text')='text' AND coalesce(json_extract(p.data,'$.synthetic'),0)=0
                AND coalesce(json_extract(p.data,'$.ignored'),0)=0 END
             ORDER BY m.time_created DESC, m.id DESC, p.id LIMIT 128")?;
        let mut rows = q.query(params![self.session.id, revert])?;
        let mut current = String::new();
        let mut input = String::new();
        let mut created = 0;
        let mut order = 65;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if current != id {
                self.request(&input, created, order);
                order -= 1;
                current = id;
                created = row.get(1)?;
                input.clear();
            }
            if input.len() <= 4096 {
                input.push_str(&row.get::<_, String>(2)?)
            }
        }
        self.request(&input, created, order);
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
            "SELECT time_created, CASE WHEN octet_length(data)<=65536 AND json_valid(data)
              THEN json_extract(data,'$.text') END,seq FROM session_message
             WHERE session_id=?1 AND type='user' AND seq<?2 ORDER BY seq DESC LIMIT 64",
        )?;
        let mut rows = q.query(params![self.session.id, end])?;
        while let Some(row) = rows.next()? {
            if let Ok(text) = row.get::<_, String>(1) {
                self.request(&text, row.get(0)?, row.get::<_, i64>(2)?.max(0) as u64 + 1);
            }
        }
        // Mirror OpenCode's TUI: only the last completed todowrite before
        // the revert boundary is authoritative. Older v2 stored parts inline.
        let separate = if parts {
            "UNION ALL SELECT m.seq,p.ordinal,m.time_created,p.data
             FROM recent m CROSS JOIN session_part p ON p.message_id=m.id AND p.session_id=?1
             WHERE p.type='tool' AND octet_length(p.data)<=131072"
        } else {
            ""
        };
        let sql = format!(
            "WITH recent AS MATERIALIZED (
                SELECT id,seq,time_created, CASE WHEN octet_length(data)<=131072 AND json_valid(data)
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
            let at = row.get(0)?;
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
    use super::*;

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
    fn v1_user_text_and_todos_keep_separate_progress() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(V1).unwrap();
        let (sessions, tasks) = read(&db).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "采购讨论");
        assert_eq!(tasks.len(), 2);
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
        let sidecar = |suffix: &str| PathBuf::from(format!("{}{suffix}", path.display()));
        assert!(read_at(&path).unwrap().0.is_empty());
        assert!(!path.exists());
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
            db.execute_batch(V2).unwrap();
            assert_eq!(read_at(&path).unwrap().1.len(), 2);
        }
        let before = fs::read(&path).unwrap();
        assert_eq!(read_at(&path).unwrap().1.len(), 2);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!sidecar("-shm").exists());
        assert!(!sidecar("-wal").exists());
        fs::remove_file(path).unwrap();
    }
}
