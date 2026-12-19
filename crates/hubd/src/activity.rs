//! Ephemeral activity is separate from task history and MCP connectivity.
//! Only the desktop state endpoint reads these rows. Restarting the Hub
//! requires a fresh signal. Task-derived signals end with their task binding.
use super::*;
use anyhow::ensure;
use serde_json::json;

pub(super) fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        CREATE TEMP TABLE session_activity (
            agent TEXT NOT NULL, session TEXT NOT NULL, state TEXT NOT NULL,
            seen INTEGER NOT NULL, task TEXT, PRIMARY KEY(agent, session)
        );
        CREATE TEMP TRIGGER forget_task_activity AFTER UPDATE ON main.tasks
        WHEN NEW.driver_agent IS NOT OLD.driver_agent OR NEW.session_ref IS NOT OLD.session_ref
          OR NEW.status != 'doing' OR NEW.blocked
        BEGIN DELETE FROM session_activity WHERE task = OLD.id; END;
        CREATE TEMP TRIGGER delete_task_activity AFTER DELETE ON main.tasks
        BEGIN DELETE FROM session_activity WHERE task = OLD.id; END;
    ",
    )?;
    Ok(())
}

pub(super) fn clear(conn: &Connection, agent: &str) -> Result<()> {
    conn.execute("DELETE FROM session_activity WHERE agent=?1", [agent])?;
    Ok(())
}

fn valid_session(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.trim() == id && !id.chars().any(char::is_control)
}

fn signal(
    conn: &Connection,
    agent: &str,
    session: &str,
    state: &str,
    task: Option<&str>,
) -> Result<()> {
    let now = Utc::now().timestamp_millis();
    conn.execute(
        "INSERT OR REPLACE INTO session_activity(agent,session,state,seen,task)
        VALUES(?1,?2,?3,?4,?5)",
        params![agent, session, state, now, task],
    )?;
    conn.execute(
        "DELETE FROM session_activity WHERE agent=?1 AND rowid NOT IN
        (SELECT rowid FROM session_activity WHERE agent=?1 ORDER BY seen DESC,rowid DESC LIMIT 64)",
        [agent],
    )?;
    Ok(())
}

pub(super) fn task_signal(conn: &Connection, task: &Task) -> Result<()> {
    if let (Some(agent), Some(session)) = (&task.driver_agent, &task.session_ref) {
        if task.status == TaskStatus::Doing && !task.blocked && valid_session(session) {
            signal(conn, agent, session, "active", Some(&task.id))?;
        }
    }
    Ok(())
}

impl Store {
    pub fn report_session(&self, agent: &Agent, args: &Value) -> Result<Value> {
        let session = args["session_ref"].as_str().unwrap_or_default();
        let state = args["state"].as_str().unwrap_or_default();
        ensure!(
            args.as_object().is_some_and(|a| a.len() == 2) && valid_session(session),
            "请只传入有效的 session_ref 和 state"
        );
        ensure!(
            matches!(state, "active" | "waiting" | "done" | "failed" | "idle"),
            "无效的会话状态"
        );
        signal(&self.lock(), &agent.id, session, state, None)?;
        Ok(
            json!({"ok":true,"state":state,"expires_in_seconds":trellis_local::ACTIVITY_WINDOW_MS/1000}),
        )
    }

    pub fn session_activity(&self) -> Result<Vec<Value>> {
        let conn = self.lock();
        let now = Utc::now().timestamp_millis();
        let mut stmt = conn.prepare(
            "SELECT agent,session,state,seen,task FROM session_activity
            WHERE seen BETWEEN ?1 AND ?2",
        )?;
        let rows = stmt.query_map(params![now - trellis_local::ACTIVITY_WINDOW_MS, now], |r| {
            Ok(
                json!({"agent":r.get::<_,String>(0)?, "id":r.get::<_,String>(1)?,
                "state":r.get::<_,String>(2)?, "seen":r.get::<_,i64>(3)?,
                "task":r.get::<_,Option<String>>(4)?}),
            )
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
