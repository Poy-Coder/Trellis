//! Human-maintained project decisions, next steps and corrections. These live
//! in desk.db only. Never mine this book for model context or MCP permissions.
use super::{digest, ensure, json, params, Connection, Context, Result, Value};
use crate::records::{field, rows};

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_book(
       id TEXT PRIMARY KEY, project TEXT NOT NULL, kind TEXT NOT NULL, note TEXT NOT NULL,
       reason TEXT NOT NULL, source TEXT NOT NULL, created INTEGER NOT NULL,
       replaces TEXT NOT NULL, retired INTEGER NOT NULL DEFAULT 0);
       CREATE INDEX IF NOT EXISTS book_by_project ON project_book(project,created);
       CREATE TABLE IF NOT EXISTS project_edges(
       current TEXT PRIMARY KEY, earlier TEXT NOT NULL, saved INTEGER NOT NULL);
       CREATE TABLE IF NOT EXISTS project_dismissals(
       evidence TEXT PRIMARY KEY, saved INTEGER NOT NULL);",
    )?;
    Ok(())
}
pub(super) fn read(db: &Connection) -> Result<Value> {
    if !db.table_exists(None, "project_book")? {
        return Ok(json!({}));
    }
    let mut q=db.prepare("SELECT id,project,kind,note,reason,source,created,replaces,retired FROM project_book ORDER BY created DESC,rowid DESC")?;
    let mut books = serde_json::Map::new();
    for record in q.query_map([],|r|Ok((r.get::<_,String>(1)?,json!({
        "id":r.get::<_,String>(0)?,"kind":r.get::<_,String>(2)?,"note":r.get::<_,String>(3)?,
        "reason":r.get::<_,String>(4)?,"source":r.get::<_,String>(5)?,"created":r.get::<_,i64>(6)?,
        "replaces":r.get::<_,String>(7)?,"retired":r.get::<_,i64>(8)?
    }))))?{
        let (key,v)=record?;
        books.entry(key).or_insert_with(||json!([])).as_array_mut().unwrap().push(v);
    }
    let map = |sql| -> Result<Value> {
        let mut q = db.prepare(sql)?;
        let values = q
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, Value::String(r.get(1)?)))
            })?
            .collect::<rusqlite::Result<serde_json::Map<_, _>>>()?;
        Ok(Value::Object(values))
    };
    let edges = map("SELECT current,earlier FROM project_edges")?;
    let dismissed = map("SELECT evidence,'skip' FROM project_dismissals")?;
    Ok(json!({"books":books,"edges":edges,"dismissed":dismissed}))
}

pub(super) fn edit(tx: &Connection, p: &Value, now: i64) -> Result<()> {
    let get = |k: &str| field(p, k).trim();
    let act = get("action");
    if act == "dismiss" {
        ensure!(trellis_local::is_sha256(get("evidence")), "请刷新候选依据");
        tx.execute(
            "INSERT OR REPLACE INTO project_dismissals VALUES(?1,?2)",
            params![get("evidence"), now],
        )?;
        return Ok(());
    }
    if act == "restore-hints" {
        tx.execute("DELETE FROM project_dismissals", [])?;
        return Ok(());
    }
    if act == "edge" {
        let (current, earlier) = (get("current"), get("earlier"));
        ensure!(
            digest(current) && (earlier.is_empty() || digest(earlier)) && current != earlier,
            "会话关联无效"
        );
        if earlier.is_empty() {
            tx.execute("DELETE FROM project_edges WHERE current=?1", [current])?;
        } else {
            let cycle: bool = tx.query_row(
                "WITH RECURSIVE chain(k) AS (
                VALUES(?1) UNION SELECT earlier FROM project_edges JOIN chain ON current=k)
                SELECT EXISTS(SELECT 1 FROM chain WHERE k=?2)",
                params![earlier, current],
                |r| r.get(0),
            )?;
            ensure!(!cycle, "这条关联会形成循环，请重新选择");
            tx.execute(
                "INSERT OR REPLACE INTO project_edges VALUES(?1,?2,?3)",
                params![current, earlier, now],
            )?;
        }
        return Ok(());
    }
    let project = get("project");
    ensure!(
        digest(project) && project != crate::identity::hint(&["unassigned"]),
        "请先选择具体项目"
    );
    let id = get("entry");
    if act == "forget" || act == "retire" {
        let sql = if act == "forget" {
            "DELETE FROM project_book WHERE project=?1 AND id=?2"
        } else {
            "UPDATE project_book SET retired=?3 WHERE project=?1 AND id=?2 AND retired=0"
        };
        let params = [project, id, &now.to_string()];
        ensure!(
            tx.execute(
                sql,
                rusqlite::params_from_iter(params.iter().take(if act == "forget" { 2 } else { 3 }))
            )? == 1,
            "这条记录已变更"
        );
        return Ok(());
    }
    let (kind, note, why, src) = (get("kind"), get("note"), get("reason"), get("source"));
    ensure!(
        matches!(kind, "decision" | "memo" | "plan")
            && !note.is_empty()
            && (src.is_empty() || digest(src)),
        "请填写决定、记忆或下一步"
    );
    for s in [note, why] {
        ensure!(
            s.chars().count() <= 480
                && !s.chars().any(|c| c.is_control() && c != '\n')
                && trellis_local::privacy::safe_text(s),
            "请去掉凭据和控制字符，每栏最多 480 字"
        );
    }
    if !id.is_empty() {
        ensure!(tx.execute("UPDATE project_book SET retired=?1 WHERE project=?2 AND id=?3 AND retired=0 AND kind=?4",params![now,project,id,kind])?==1,"原记录已变更，未覆盖");
    }
    let uuid = uuid::Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO project_book(id,project,kind,note,reason,source,created,replaces)
       VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![uuid, project, kind, note, why, src, now, id],
    )
    .context("本机保存失败")?;
    Ok(())
}

// An explicit link is a navigational decision, never an automatic assignment.
// A link to a missing or duplicated source is suppressed until unambiguous.
pub(crate) fn key(row: &Value) -> String {
    crate::identity::hint(&["session", field(row, "agent"), field(row, "id")])
}
pub(crate) fn link(d: &mut Value) {
    let Some(edges) = d["local"]["tracking"]["book"]["edges"]
        .as_object()
        .filter(|m| !m.is_empty())
    else {
        return;
    };
    let sessions = rows(&d["sessions"]);
    let mut lookup = std::collections::HashMap::new();
    for (i, s) in sessions.iter().enumerate() {
        lookup
            .entry(key(s))
            .and_modify(|v| *v = None)
            .or_insert(Some(i));
    }
    let mut pairs = vec![];
    for (current, prev) in edges {
        let (Some(&Some(i)), Some(&Some(j))) =
            (lookup.get(current), lookup.get(prev.as_str().unwrap_or("")))
        else {
            continue;
        };
        if i != j {
            pairs.push((i, j));
        }
    }
    for (i, j) in pairs {
        d["sessions"][i]["view_user_previous"] = json!([j]);
        let list = &mut d["sessions"][j]["view_user_next"];
        if let Some(a) = list.as_array_mut() {
            a.push(json!(i))
        } else {
            *list = json!([i])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{init, update};
    const A: &str = "hint:aaaaaaaaaaaaaaaa";
    const B: &str = "hint:bbbbbbbbbbbbbbbb";
    #[test]
    fn book_history_is_project_bound_and_reversible() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let mut ask = json!({"action":"remember","revision":0,"project":A,"kind":"decision","note":"保持离线可用","reason":"出差时没有网络","source":B});
        let one = update(&mut db, &ask)?;
        let id = &one["book"]["books"][A][0]["id"];
        assert!(id.is_string());
        assert!(update(&mut db, &ask).is_err());
        ask["entry"] = id.clone();
        ask["revision"] = json!(1);
        ask["note"] = json!("离线时只运行本地规则");
        ask["project"] = json!(B);
        assert!(update(&mut db, &ask).is_err());
        ask["project"] = json!(A);
        let two = update(&mut db, &ask)?;
        let entries = &two["book"]["books"][A];
        assert_eq!(entries[0]["replaces"], *id);
        assert!(entries[1]["retired"].as_i64().unwrap() > 0);
        let gone = update(
            &mut db,
            &json!({"revision":2,"action":"forget","project":A,"entry":id}),
        )?;
        assert_eq!(rows(&gone["book"]["books"][A]).len(), 1);
        assert!(rows(&gone["rules"]).is_empty());
        Ok(())
    }
    #[test]
    fn cannot_link_a_cycle_or_change_membership() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        init(&db)?;
        let mut d = json!({"sessions":[{"id":"a","agent":"a"},{"id":"a","agent":"b"}]});
        let (a, b) = (key(&d["sessions"][0]), key(&d["sessions"][1]));
        d["local"]["tracking"] = update(
            &mut db,
            &json!({"revision":0,"action":"edge","current":b,"earlier":a}),
        )?;
        assert!(update(
            &mut db,
            &json!({"revision":1,"action":"edge","current":a,"earlier":b})
        )
        .is_err());
        link(&mut d);
        assert_eq!(d["sessions"][1]["view_user_previous"], json!([0]));
        assert_eq!(d["sessions"][0]["view_user_next"], json!([1]));
        assert!(d["sessions"][1]["view_project"].is_null());
        Ok(())
    }
}
