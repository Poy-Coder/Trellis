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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Startup {
    #[default]
    Unasked,
    Auto,
    Manual,
}
impl Startup {
    pub fn load(c: &Connection) -> Result<Self> {
        use rusqlite::OptionalExtension;
        let value: Option<String> = c
            .query_row(
                "SELECT value FROM desktop_preferences WHERE name='startup_scan'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match value.as_deref() {
            None => Self::Unasked,
            Some("auto") => Self::Auto,
            _ => Self::Manual,
        })
    }
    pub fn save(c: &Connection, auto: bool) -> Result<Self> {
        c.execute(
            "INSERT OR REPLACE INTO desktop_preferences(name,value) VALUES('startup_scan',?1)",
            [if auto { "auto" } else { "manual" }],
        )?;
        Self::load(c)
    }
    pub fn prompt(self, demo: bool, empty: bool) -> bool {
        !demo && empty && self == Self::Unasked
    }
    pub fn due(self, demo: bool, elapsed: std::time::Duration) -> bool {
        !demo && self == Self::Auto && elapsed >= std::time::Duration::from_millis(800)
    }
}
#[test]
fn startup_scan_consent_and_delay() -> Result<()> {
    use std::time::Duration;
    let c = Connection::open_in_memory()?;
    init(&c)?;
    let first = Startup::load(&c)?;
    assert!(first.prompt(false, true));
    assert!(
        !first.prompt(true, true)
            && !first.prompt(false, false)
            && !first.due(false, Duration::MAX)
    );
    Startup::save(&c, false)?;
    let manual = Startup::load(&c)?;
    assert!(!manual.prompt(false, true) && !manual.due(false, Duration::MAX));
    Startup::save(&c, true)?;
    let auto = Startup::load(&c)?;
    assert!(!auto.prompt(false, true) && !auto.due(true, Duration::MAX));
    assert!(!auto.due(false, Duration::from_millis(799)));
    assert!(auto.due(false, Duration::from_millis(800)));
    Ok(())
}
