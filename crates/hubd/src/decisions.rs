//! Local decision contract v1. A transport must obtain a fresh server-side
//! grant before every call, including retries. No network route or pairing.
use anyhow::{ensure, Result};
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(super) fn init(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS order_decisions_v1(
        principal TEXT NOT NULL, request_id TEXT NOT NULL, digest TEXT NOT NULL,
        result TEXT NOT NULL, recorded_at INTEGER NOT NULL,
        PRIMARY KEY(principal,request_id));
        CREATE INDEX IF NOT EXISTS order_decisions_time ON order_decisions_v1(recorded_at)",
    )?;
    Ok(())
}

// A valid retry must never lose its idempotency record. Fresh requests live
// for at most a day. Keep the last 4096 decisions up to 30 days as well.
pub(super) fn prune(db: &rusqlite::Connection, now: i64) -> Result<()> {
    db.execute(
        "DELETE FROM order_decisions_v1 WHERE recorded_at<?1 OR
        (recorded_at<?2 AND rowid IN (SELECT rowid FROM order_decisions_v1
        ORDER BY recorded_at DESC,rowid DESC LIMIT -1 OFFSET 4096))",
        params![now - 30 * 86400, now - 86400],
    )?;
    Ok(())
}

pub(super) struct Grant<'a> {
    pub principal: &'a str,
    pub scope: &'a str,
    pub action: &'a str,
    pub valid_until: i64,
}

pub(super) struct Intent<'a> {
    pub request_id: &'a str,
    pub scope: &'a str,
    pub subject: &'a str,
    pub action: &'a str,
    /// Immutable material generation. A→B→A must advance twice.
    pub round: u32,
    pub expires: i64,
    pub payload: &'a Value,
}
pub(super) fn submit(
    tx: &Transaction<'_>,
    now: i64,
    grant: Grant<'_>,
    intent: Intent<'_>,
    current: u32,
    decide: impl FnOnce() -> Result<Value>,
) -> Result<Value> {
    ensure!(
        !grant.principal.is_empty()
            && grant.scope == intent.scope
            && grant.action == intent.action
            && now < grant.valid_until,
        "当前权限已失效"
    );
    ensure!(
        (8..=96).contains(&intent.request_id.len())
            && intent
                .request_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
        "请求编号无效"
    );
    let body = json!([
        intent.scope,
        intent.subject,
        intent.action,
        intent.round,
        intent.expires,
        intent.payload
    ]);
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&body)?));
    let saved: Option<(String, String)> = tx
        .query_row(
            "SELECT digest,result FROM order_decisions_v1 WHERE principal=?1 AND request_id=?2",
            params![grant.principal, intent.request_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((old, result)) = saved {
        ensure!(old == digest, "同一请求编号的内容不一致，请核对原单");
        let mut result: Value = serde_json::from_str(&result)?;
        result["replayed"] = json!(true);
        return Ok(result);
    }
    ensure!(
        now < intent.expires && intent.expires <= now + 86400,
        "本次决定已过期或超出有效期，请重新查看"
    );
    ensure!(current == intent.round, "对象已更新，请核对新一轮内容");
    let result = decide()?;
    tx.execute(
        "INSERT INTO order_decisions_v1 VALUES(?1,?2,?3,?4,?5)",
        params![
            grant.principal,
            intent.request_id,
            digest,
            serde_json::to_string(&result)?,
            now
        ],
    )?;
    prune(tx, now)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    fn permutations(s: &mut [u8], index: usize, f: &mut impl FnMut(&[u8])) {
        if index == s.len() {
            f(s);
            return;
        }
        for i in index..s.len() {
            s.swap(i, index);
            permutations(s, index + 1, f);
            s.swap(i, index);
        }
    }
    #[test]
    fn retention_keeps_live_retry_windows_then_discards_expired_decisions() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init(&db)?;
        let now = 40 * 86400;
        db.execute(
            "WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<4100)
            INSERT INTO order_decisions_v1 SELECT 'desktop',n,'digest','{}',?1 FROM ids",
            [now],
        )?;
        let count = || {
            db.query_row("SELECT count(*) FROM order_decisions_v1", [], |r| {
                r.get::<_, i64>(0)
            })
        };
        prune(&db, now + 3600)?;
        assert_eq!(count()?, 4100);
        prune(&db, now + 2 * 86400)?;
        assert_eq!(count()?, 4096);
        prune(&db, now + 31 * 86400)?;
        assert_eq!(count()?, 0);
        Ok(())
    }

    #[test]
    fn duplicate_races_replacement_notes_and_rollback() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        for mut order in [b"MRPBN".to_vec(), b"MRPBNA".to_vec()] {
            let mut count = 0;
            permutations(&mut order, 0, &mut |steps| {
                let pos = |x| steps.iter().position(|&c| c == x).unwrap_or(99);
                if pos(b'A') < pos(b'B') {
                    return;
                }
                count += 1;
                let tx = db.transaction().unwrap();
                let mut round = 1;
                let mut winners = Vec::new();
                let mut accepted = false;
                let mut notes = 0;
                for &step in steps {
                    match step {
                        b'N' => {
                            notes += 1;
                            continue;
                        }
                        b'B' | b'A' => {
                            round += 1;
                            accepted = false;
                            continue;
                        }
                        _ => {}
                    }
                    let (who, action) = if step == b'P' {
                        ("desktop", "retry")
                    } else {
                        ("client", "accept")
                    };
                    let result = submit(
                        &tx,
                        10,
                        Grant {
                            principal: who,
                            scope: "p",
                            action,
                            valid_until: 25,
                        },
                        Intent {
                            request_id: "decision-1",
                            scope: "p",
                            subject: "build",
                            action,
                            round: 1,
                            expires: 20,
                            payload: &Value::Null,
                        },
                        round,
                        || {
                            winners.push((action, round));
                            accepted = action == "accept";
                            round += 1;
                            Ok(json!({"saved":true}))
                        },
                    );
                    if step != b'P' && winners.first() == Some(&("accept", 1)) {
                        assert_eq!(result.unwrap()["saved"], true)
                    }
                }
                assert_eq!(notes, 1);
                assert!(!accepted);
                let expected = match steps.iter().copied().find(|&v| v != b'N').unwrap() {
                    b'B' => vec![],
                    b'P' => vec![("retry", 1)],
                    _ => vec![("accept", 1)],
                };
                assert_eq!(winners, expected);
                tx.rollback().unwrap()
            });
            assert_eq!(count, if order.len() == 5 { 120 } else { 360 });
        }
    }
    #[test]
    fn committed_result_survives_lost_ack_but_not_revocation_or_changed_payload() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        let mut send = |now, expires, scope, payload: Value, round| {
            let tx = db.transaction().unwrap();
            let result = submit(
                &tx,
                now,
                Grant {
                    principal: "desktop",
                    scope,
                    action: "accept",
                    valid_until: 50,
                },
                Intent {
                    request_id: "request-a",
                    scope: "p",
                    subject: "s",
                    action: "accept",
                    round: 1,
                    expires,
                    payload: &payload,
                },
                round,
                || Ok(json!({"record":1})),
            )?;
            tx.commit()?;
            Ok::<_, anyhow::Error>(result)
        };
        assert!(send(20, 19, "p", json!("a"), 1).is_err());
        assert_eq!(send(20, 30, "p", json!("a"), 1).unwrap()["record"], 1);
        assert_eq!(send(34, 30, "p", json!("a"), 2).unwrap()["replayed"], true);
        assert!(send(34, 30, "p", json!("b"), 2).is_err());
        assert!(send(34, 30, "other", json!("a"), 2).is_err());
        assert!(send(50, 30, "p", json!("a"), 2).is_err());
    }
}
