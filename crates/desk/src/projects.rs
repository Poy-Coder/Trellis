//! Project follow-up is a local projection. A scan may store opaque digests
//! and timestamps only. It cannot edit tasks, write notes, or act for the user.
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};

#[path = "project_book.rs"]
pub(crate) mod book;

pub fn init(db: &Connection) -> Result<()> {
    book::init(db)?;
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS project_clock(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), revision INTEGER NOT NULL, since INTEGER NOT NULL);
        INSERT OR IGNORE INTO project_clock VALUES(1,0,0);
        CREATE TABLE IF NOT EXISTS project_rules(
            id TEXT PRIMARY KEY, state TEXT NOT NULL, target TEXT NOT NULL, name TEXT NOT NULL, due TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS project_reads(
            id TEXT PRIMARY KEY, seen INTEGER NOT NULL, hashes TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS project_samples(
            id TEXT PRIMARY KEY, progress TEXT NOT NULL, reason TEXT NOT NULL, pending INTEGER NOT NULL, changed INTEGER NOT NULL);")?;
    Ok(())
}

pub fn read(db: &Connection) -> Result<Value> {
    let (revision, since) = db.query_row(
        "SELECT revision,since FROM project_clock WHERE singleton=1",
        [],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )?;
    let mut rules = db.prepare("SELECT id,state,target,name,due FROM project_rules ORDER BY id")?;
    let rules = rules.query_map([], |r| Ok(json!({
        "id":r.get::<_,String>(0)?, "state":r.get::<_,String>(1)?, "target":r.get::<_,String>(2)?,
        "name":r.get::<_,String>(3)?, "due":r.get::<_,String>(4)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut samples =
        db.prepare("SELECT id,progress,reason,pending,changed FROM project_samples ORDER BY id")?;
    let samples = samples.query_map([], |r| Ok(json!({
        "id":r.get::<_,String>(0)?, "progress":r.get::<_,String>(1)?, "reason":r.get::<_,String>(2)?,
        "pending":r.get::<_,bool>(3)?, "changed":r.get::<_,i64>(4)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut q =
        db.prepare("SELECT id,seen,hashes FROM project_reads ORDER BY seen DESC LIMIT 1024")?;
    let views = q
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .map(|row| -> Result<_> {
            let (id, at, hashes) = row?;
            Ok((
                id,
                json!({"at":at,"hashes":serde_json::from_str::<Value>(&hashes)?}),
            ))
        })
        .collect::<Result<serde_json::Map<_, _>>>()?;
    Ok(
        json!({"revision":revision, "since":since, "rules":rules,"book":book::read(db)?, "samples":samples,"views":views}),
    )
}

fn digest(v: &str) -> bool {
    v.strip_prefix("hint:")
        .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    id: String,
    progress: String,
    reason: String,
    // Only prompts first observed after tracking started may raise a new
    // alert without a prior sample (e.g. a newly requested approval).
    observed: i64,
    // The same confirmation is already handled by an explicit task or
    // client alert. Do not replay it when the user marks that alert as seen.
    #[serde(default)]
    covered: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    id: String,
    state: String,
    target: String,
    name: String,
    due: String,
}

// Changing a view must preserve the prior tracking state, deadline and
// unread evidence. Only explicit edits reach this function, never a scan.
fn assign(tx: &rusqlite::Transaction<'_>, p: &Value) -> Result<()> {
    let field = |k: &str| p[k].as_str().unwrap_or_default().trim();
    let id = field("id");
    ensure!(digest(id), "归属记录已变化，请重新打开");
    let mut name = field("name");
    let new_key;
    let target = match field("target") {
        "auto" => "",
        "solo" => "solo",
        "new" => {
            ensure!(
                !name.contains(['/', '\\']),
                "请填写项目名，不要填写目录路径"
            );
            new_key = crate::identity::hint(&["custom", &uuid::Uuid::new_v4().to_string()]);
            &new_key
        }
        key if digest(key) => key,
        _ => anyhow::bail!("请选择归属"),
    };
    if digest(target) {
        ensure!(
            !name.is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control),
            "请输入 1 至 80 个字符的项目名称"
        );
        let cycle: bool = tx.query_row(
            "WITH RECURSIVE chain(k) AS (
                VALUES(?1) UNION SELECT target FROM project_rules JOIN chain ON id=k
             ) SELECT EXISTS(SELECT 1 FROM chain WHERE k=?2)",
            params![target, id],
            |r| r.get(0),
        )?;
        ensure!(!cycle, "这两个项目已有关联，请先恢复自动归组");
    } else {
        name = "";
    }
    tx.execute(
        "INSERT INTO project_rules(id,state,target,name,due) VALUES(?1,'auto',?2,?3,'')
         ON CONFLICT(id) DO UPDATE SET target=excluded.target,name=excluded.name",
        params![id, target, name],
    )?;
    tx.execute(
        "DELETE FROM project_rules WHERE id=?1 AND target='' AND state='auto' AND due=''",
        [id],
    )?;
    Ok(())
}

pub fn update(db: &mut Connection, p: &Value) -> Result<Value> {
    let now = chrono::Utc::now().timestamp_millis();
    let tx = db.transaction()?;
    let (revision, since) = tx.query_row(
        "SELECT revision,since FROM project_clock WHERE singleton=1",
        [],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )?;
    // Scans, snoozes and acknowledgements can race, including across windows.
    // A stale scan must never put an acknowledged question back in the inbox.
    if p["revision"].as_i64() != Some(revision) {
        ensure!(p["action"] == "scan", "跟进记录已变化，请刷新后重试");
        return read(&tx);
    }
    match p["action"].as_str() {
        Some("assign") => assign(&tx, p)?,
        Some("remember" | "retire" | "forget" | "edge" | "dismiss" | "restore-hints") => {
            book::edit(&tx, p, now)?
        }
        Some("scan") => {
            let samples: Vec<Sample> =
                serde::Deserialize::deserialize(&p["samples"]).context("跟进变化格式有误")?;
            ensure!(samples.len() <= 2048, "跟进批次过大");
            let mut ids = std::collections::HashSet::new();
            for sample in &samples {
                ensure!(
                    digest(&sample.id)
                        && digest(&sample.progress)
                        && (sample.reason.is_empty() || digest(&sample.reason))
                        && ids.insert(&sample.id),
                    "跟进标记无效或重复"
                );
                let is_new = since > 0
                    && !sample.covered
                    && !sample.reason.is_empty()
                    && sample.observed > since
                    && sample.observed <= now + 60_000;
                // No text is retained. Keep the original acknowledgement if
                // only ordinary progress changed under the same question.
                tx.execute("INSERT INTO project_samples VALUES(?1,?2,?3,?4,?5)
                    ON CONFLICT(id) DO UPDATE SET progress=excluded.progress, reason=excluded.reason,
                    pending=CASE WHEN ?7 THEN 0 WHEN reason=excluded.reason THEN pending ELSE excluded.reason<>'' END,
                    changed=?6 WHERE progress<>excluded.progress OR reason<>excluded.reason OR (?7 AND pending=1)",
                    params![sample.id,sample.progress,sample.reason,is_new,if is_new {now} else {0},now,sample.covered])?;
            }
            if since == 0 {
                tx.execute("UPDATE project_clock SET since=?1 WHERE singleton=1", [now])?;
            }
        }
        Some("view") => {
            let id = p["id"].as_str().unwrap_or_default();
            let seen = p["hashes"].as_object().context("接续简报格式无效")?;
            ensure!(
                digest(id)
                    && seen.len() <= 4096
                    && seen
                        .iter()
                        .all(|(key, v)| digest(key) && v.as_str().is_some_and(digest)),
                "只能保存简报的变化标识"
            );
            tx.execute(
                "INSERT OR REPLACE INTO project_reads(id,seen,hashes) VALUES(?1,?2,?3)",
                params![id, now, p["hashes"].to_string()],
            )?;
        }
        Some("ack") => {
            let id = p["id"].as_str().unwrap_or_default();
            let reason = p["reason"].as_str().unwrap_or_default();
            ensure!(digest(id) && digest(reason) &&
                tx.execute("UPDATE project_samples SET pending=0 WHERE id=?1 AND reason=?2 AND pending=1", [id,reason])? == 1,
                "这条变化已处理或已更新");
        }
        Some("rule") => {
            let r: Rule =
                serde::Deserialize::deserialize(&p["rule"]).context("跟进设置格式有误")?;
            ensure!(
                digest(&r.id) && matches!(r.state.as_str(), "auto" | "muted" | "closed"),
                "跟进状态无效"
            );
            ensure!(
                (matches!(r.target.as_str(), "" | "solo") && r.name.is_empty())
                    || (digest(&r.target)
                        && !r.name.trim().is_empty()
                        && r.name.chars().count() <= 80
                        && !r.name.chars().any(char::is_control)),
                "项目名称或关联无效"
            );
            ensure!(
                r.due.is_empty()
                    || (r.due.len() == 10
                        && chrono::NaiveDate::parse_from_str(&r.due, "%Y-%m-%d")
                            .is_ok_and(|d| d.to_string() == r.due)),
                "跟进日期无效"
            );
            if r.state == "auto" && r.target.is_empty() && r.due.is_empty() {
                tx.execute("DELETE FROM project_rules WHERE id=?1", [&r.id])?;
            } else {
                tx.execute(
                    "INSERT OR REPLACE INTO project_rules VALUES(?1,?2,?3,?4,?5)",
                    params![r.id, r.state, r.target, r.name, r.due],
                )?;
            }
            // Re-grouping a task must never acknowledge a pending decision.
            if r.state != "auto" {
                tx.execute("UPDATE project_samples SET pending=0 WHERE id=?1", [r.id])?;
            }
        }
        _ => anyhow::bail!("未知的跟进操作"),
    }
    tx.execute(
        "UPDATE project_clock SET revision=revision+1 WHERE singleton=1",
        [],
    )?;
    tx.commit()?;
    read(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "hint:0123456789abcdef";
    const NEXT: &str = "hint:abcdef0123456789";
    #[test]
    fn assignment_survives_reopen_and_restore_keeps_reminders() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        update(
            &mut db,
            &json!({"action":"rule","revision":0,"rule":{
                "id":ID,"state":"muted","target":"","name":"","due":"2028-02-29"
            }}),
        )?;
        let edit = json!({"action":"assign","id":ID,"target":"new","name":"客户交付","revision":1});
        let saved = update(&mut db, &edit)?;
        assert!(digest(saved["rules"][0]["target"].as_str().unwrap()));
        assert_eq!(saved["rules"][0]["name"], "客户交付");
        init(&db)?;
        assert_eq!(read(&db)?, saved);
        assert!(update(&mut db, &edit).is_err());
        let reset = update(
            &mut db,
            &json!({"action":"assign","id":ID,"target":"auto","revision":2}),
        )?;
        assert_eq!(
            reset["rules"][0],
            json!({"id":ID,"state":"muted","target":"","name":"","due":"2028-02-29"})
        );
        assert_eq!(reset["samples"], json!([]));
        Ok(())
    }
    #[test]
    fn alias_cycles_and_invalid_names_leave_the_previous_assignment_intact() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let saved = update(
            &mut db,
            &json!({"action":"assign","id":ID,"target":NEXT,"name":"预算","revision":0}),
        )?;
        for (target, name) in [
            (ID, "别名"),
            (NEXT, "自身"),
            ("new", " "),
            ("new", "/data/path"),
            ("garbage", "错误"),
        ] {
            assert!(update(
                &mut db,
                &json!({"action":"assign","id":NEXT,"target":target,"name":name,"revision":1})
            )
            .is_err());
            assert_eq!(read(&db)?, saved);
        }
        let restored = update(
            &mut db,
            &json!({"action":"assign","id":ID,"target":"auto","revision":1}),
        )?;
        assert_eq!(restored["rules"], json!([]));
        Ok(())
    }
    #[test]
    fn reading_brief_does_not_acknowledge_or_accept_work() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let id = "hint:0000000000000001";
        let key = "hint:1111111111111111";
        let mut p = json!({"action":"view","id":id,"hashes":{key:id},"revision":0});
        let state = update(&mut db, &p)?;
        assert_eq!(state["views"][id]["hashes"][key], id);
        assert_eq!(state["samples"], json!([]));
        assert!(update(&mut db, &p).is_err());
        p["revision"] = json!(1);
        p["hashes"][key] = json!("raw content");
        assert!(update(&mut db, &p).is_err());
        Ok(())
    }
    fn scan(revision: i64, reason: &str) -> Value {
        json!({"action":"scan","revision":revision,
         "samples":[{"id":ID,"progress":ID,"reason":reason,"observed":0}]})
    }
    #[test]
    fn baseline_reinit_acknowledgement_and_resolved_then_reopened() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let a = update(&mut db, &scan(0, ID))?;
        assert_eq!(a["samples"][0]["pending"], false);
        assert_eq!(a["samples"][0]["changed"], 0);
        let b = update(&mut db, &scan(1, NEXT))?;
        assert_eq!(b["samples"][0]["pending"], true);
        init(&db)?;
        assert_eq!(read(&db)?, b);
        let mut ack = json!({"action":"ack","revision":2,"id":ID,"reason":ID});
        assert!(update(&mut db, &ack).is_err());
        ack["reason"] = json!(NEXT);
        let quiet = update(&mut db, &ack)?;
        assert_eq!(quiet["samples"][0]["pending"], false);
        assert_eq!(update(&mut db, &scan(2, ID))?, quiet);
        assert!(update(&mut db, &ack).is_err());
        let mut ordinary = scan(3, NEXT);
        ordinary["samples"][0]["progress"] = json!(NEXT);
        assert_eq!(update(&mut db, &ordinary)?["samples"][0]["pending"], false);
        assert_eq!(
            update(&mut db, &scan(4, ""))?["samples"][0]["pending"],
            false
        );
        assert_eq!(
            update(&mut db, &scan(5, NEXT))?["samples"][0]["pending"],
            true
        );
        Ok(())
    }
    #[test]
    fn covered_question_stays_quiet_and_new_requests_survive_refresh() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let initial = update(&mut db, &json!({"action":"scan","revision":0,"samples":[]}))?;
        let since = initial["since"].as_i64().unwrap();
        let mut event = scan(1, ID);
        event["samples"][0]["observed"] = json!(since + 1);
        assert_eq!(update(&mut db, &event)?["samples"][0]["pending"], true);
        event["revision"] = json!(2);
        event["samples"][0]["covered"] = json!(true);
        assert_eq!(update(&mut db, &event)?["samples"][0]["pending"], false);
        assert_eq!(
            update(&mut db, &scan(3, ID))?["samples"][0]["pending"],
            false
        );
        assert_eq!(
            update(&mut db, &scan(4, NEXT))?["samples"][0]["pending"],
            true
        );
        let regroup = json!({"action":"rule","revision":5,"rule":{"id":ID,"state":"auto","target":"solo","name":"","due":""}});
        assert_eq!(update(&mut db, &regroup)?["samples"][0]["pending"], true);
        Ok(())
    }
    #[test]
    fn invalid_batch_rolls_back_and_rules_are_local() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let mut batch = scan(0, "");
        batch["samples"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":NEXT,"reason":"private text","progress":ID,"observed":1}));
        assert!(update(&mut db, &batch).is_err());
        assert_eq!(read(&db)?["samples"], json!([]));
        let mut p = json!({"action":"rule","revision":0,"rule":{"id":ID,"state":"muted","target":"solo","name":"","due":"2027-02-29"}});
        assert!(update(&mut db, &p).is_err());
        p["rule"]["due"] = json!("2028-02-29");
        assert_eq!(update(&mut db, &p)?["rules"][0], p["rule"]);
        assert!(update(&mut db, &p).is_err());
        p["revision"] = json!(1);
        p["rule"]["state"] = json!("auto");
        p["rule"]["target"] = json!("");
        p["rule"]["due"] = json!("");
        assert_eq!(update(&mut db, &p)?["rules"], json!([]));
        Ok(())
    }
}
