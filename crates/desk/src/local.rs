use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;
pub(crate) fn automatic_updates(c: &Connection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM desktop_preferences WHERE name='no_update_checks')",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn set_automatic_updates(c: &Connection, enabled: bool) -> Result<()> {
    c.execute(
        if enabled {
            "DELETE FROM desktop_preferences WHERE name='no_update_checks'"
        } else {
            "INSERT OR IGNORE INTO desktop_preferences(name) VALUES('no_update_checks')"
        },
        [],
    )?;
    Ok(())
}

pub(crate) fn dark_mode(c: &Connection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM desktop_preferences WHERE name='dark_mode')",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn set_dark_mode(c: &Connection, enabled: bool) -> Result<()> {
    c.execute(
        if enabled {
            "INSERT OR IGNORE INTO desktop_preferences(name) VALUES('dark_mode')"
        } else {
            "DELETE FROM desktop_preferences WHERE name='dark_mode'"
        },
        [],
    )?;
    Ok(())
}
pub fn open(dir: &Path, demo: bool) -> Result<Connection> {
    let c = Connection::open(dir.join(if demo { "desk-demo.db" } else { "desk.db" }))?;
    c.busy_timeout(std::time::Duration::from_secs(3))?;
    init(&c)?;
    Ok(c)
}

fn init(c: &Connection) -> Result<()> {
    c.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS client_roots_v1(client TEXT PRIMARY KEY, root TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS codex_root_history_v1(root TEXT PRIMARY KEY, selected_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS desktop_preferences(name TEXT PRIMARY KEY, value TEXT NOT NULL DEFAULT '');
        CREATE TABLE IF NOT EXISTS kept_files_v1(reference TEXT PRIMARY KEY);
")?;
    crate::capabilities::init(c)
}
