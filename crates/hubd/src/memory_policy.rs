//! Explicit Hub snapshot consent. Never remove the newest copy of a document.
use super::*;
use anyhow::ensure;
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(serde::Serialize, serde::Deserialize)]
struct Policy {
    auto_scan: bool,
    auto_dedup: bool,
    auto_prune: bool,
    days: i64,
    revision: String,
}

fn read(db: &Connection) -> Result<Policy> {
    let Some(value) = get_setting(db, "memory.policy")? else {
        return Ok(Policy {
            auto_scan: false,
            auto_dedup: true,
            auto_prune: false,
            days: 90,
            revision: "initial".into(),
        });
    };
    let opt: Policy = serde_json::from_str(&value)?;
    ensure!([30, 90, 180, 365].contains(&opt.days), "记忆保留期限无效");
    Ok(opt)
}

// Only metadata is touched. The same index and ordering also select the
// current version for the UI, export and the agent's memory tools.
fn selection(db: &Connection, policy: &Policy) -> Result<(Vec<i64>, String)> {
    let cutoff = iso(Utc::now() - Duration::days(policy.days));
    let mut hash = Sha256::new();
    hash.update(&policy.revision);
    let mut rows = db.prepare(
        "SELECT rid,id FROM memory_versions
         WHERE n>1 AND (n>10 OR captured_at<?1) ORDER BY rid",
    )?;
    let mut iter = rows.query([cutoff])?;
    let mut ids = Vec::new();
    while let Some(row) = iter.next()? {
        let id: i64 = row.get(0)?;
        ids.push(id);
        hash.update(id.to_le_bytes());
        hash.update(row.get::<_, String>(1)?);
    }
    Ok((ids, format!("{:x}", hash.finalize())))
}

fn remove(db: &Connection, ids: &[i64]) -> Result<usize> {
    let mut delete = db.prepare("DELETE FROM memory_docs WHERE rowid=?1")?;
    let mut deleted = 0;
    for id in ids {
        deleted += delete.execute([id])?;
    }
    Ok(deleted)
}

pub(super) fn finish_upgrade(db: &mut Connection) -> Result<()> {
    if get_setting(db, "memory.pending_dedup")?.is_some() && read(db)?.auto_dedup {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        memory_pool::compact(&tx)?;
        tx.commit()?;
    }
    Ok(())
}

impl Store {
    pub(crate) fn memory_policy(&self, request: &Value) -> Result<Value> {
        ensure!(!self.demo, "演示模式不修改记忆设置");
        let mut db = self.lock();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut p = read(&tx)?;
        let mut removed = 0usize;
        let action = request["action"].as_str().context("请指定记忆设置操作")?;
        if action != "query" {
            ensure!(request["revision"] == p.revision, "设置已变更，请重新查看");
        }
        match action {
            "query" => {}
            "save" => {
                p.auto_dedup = request["auto_dedup"].as_bool().context("请选择去重方式")?;
                p.auto_scan = request["auto_scan"].as_bool().context("请选择采集方式")?;
                p.auto_prune = request["auto_prune"].as_bool().context("请选择清理方式")?;
                p.days = request["days"]
                    .as_i64()
                    .filter(|d| [30, 90, 180, 365].contains(d))
                    .context("请选择保留期限")?;
                p.revision = uuid::Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT OR REPLACE INTO settings(key,value) VALUES('memory.policy',?1)",
                    [serde_json::to_string(&p)?],
                )?;
            }
            "purge" => {
                let (ids, selection) = selection(&tx, &p)?;
                ensure!(
                    request["selection"] == selection && request["confirmed"] == true,
                    "清理范围已变更，请重新核对"
                );
                removed = remove(&tx, &ids)?;
            }
            _ => bail!("不支持此操作"),
        }
        if action == "save" && p.auto_dedup {
            memory_pool::compact(&tx)?;
        }
        let stats = memory_pool::stats(&tx)?;
        let (ids, selection) = selection(&tx, &p)?;
        tx.commit()?;
        Ok(
            json!({"policy":p,"eligible":ids.len(),"selection":selection,"removed":removed,"stats":stats}),
        )
    }

    pub(crate) fn review_memory(&self, automatic: bool) -> Result<Value> {
        ensure!(!self.demo, "演示模式不采集本机记忆");
        let mut db = self.lock();
        let p = read(&db)?;
        let mut response = if automatic && !p.auto_scan {
            json!({"ok":true,"skipped":true,"unreadable":0})
        } else {
            let report = crate::memory::scan(&mut db, self.data_dir())?;
            json!({"ok":true,"new_docs":report.new_docs,"workspaces":report.workspaces,
                "message":report.message,"unreadable":report.unreadable})
        };
        if p.auto_prune || p.auto_dedup {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if p.auto_dedup {
                response["deduplicated"] = json!(memory_pool::compact(&tx)?);
            }
            if p.auto_prune {
                let (ids, _) = selection(&tx, &p)?;
                response["removed"] = json!(remove(&tx, &ids)?);
            }
            tx.commit()?;
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_switch_is_persistent_and_independent_of_collection() -> Result<()> {
        let store = Store::open(Path::new(":memory:"), false)?;
        let set = |revision: &str, on: bool| {
            store.memory_policy(
                &json!({"action":"save", "revision":revision, "auto_dedup":on,
                "auto_scan":false, "auto_prune":false, "days":30}),
            )
        };
        let previous = set("initial", false)?;
        let revision = previous["policy"]["revision"].as_str().unwrap();
        for (id, text) in [("a", "saved"), ("b", "saved"), ("c", "changed")] {
            store.lock().execute(
                "INSERT INTO memory_docs VALUES(?1,'codex','example','same.md','','','','',?2,
                'digest',length(?2),?1,'','2020-01-01T00:00:00Z',1,'[]',1,NULL)",
                params![id, text],
            )?;
        }
        finish_upgrade(&mut store.lock())?;
        assert_eq!(store.review_memory(true)?["skipped"], true);
        assert_eq!(store.memory_doc_history("a")?.len(), 3);
        let next = set(revision, true)?;
        assert_eq!(next["stats"]["deduplicated"], 1);
        assert_eq!(next["eligible"], 1);
        assert!(store.memory_doc_history("a").is_err());
        assert_eq!(store.memory_doc_history("b")?.len(), 2);
        let again = store.review_memory(true)?;
        assert_eq!(again["skipped"], true);
        assert_eq!(again["deduplicated"], 0);
        assert_eq!(store.memory_doc_history("c")?.len(), 2);
        Ok(())
    }

    #[test]
    fn private_by_default_and_only_history_can_be_pruned() -> Result<()> {
        let db = Store::open(Path::new(":memory:"), false)?;
        assert_eq!(db.review_memory(true)?["skipped"], true);
        let query = json!({"action":"query"});
        let insert = |id: &str, path: &str| {
            db.lock().execute("INSERT INTO memory_docs VALUES(?1,'codex','A',?2,'','','','',?1,'',4,'s','','2020-01-01T00:00:00Z',1,'[]',0,NULL)",params![id,path])
        };
        insert("a", "one")?;
        insert("b", "one")?;
        insert("c", "two")?;
        let before = db.memory_policy(&query)?;
        assert_eq!(before["eligible"], 1);
        let purge = |state: &Value| {
            db.memory_policy(&json!({"action":"purge","confirmed":true,"revision":state["policy"]["revision"],"selection":state["selection"]}))
        };
        insert("d", "one")?;
        assert!(purge(&before).is_err());
        let now = db.memory_policy(&query)?;
        assert_eq!(purge(&now)?["removed"], 2);
        assert_eq!(db.memory_doc_history("d")?.len(), 1);
        assert_eq!(db.memory_doc_history("c")?.len(), 1);
        assert!(db.memory_doc_history("a").is_err());
        let opts = json!({"action":"save","revision":"initial","auto_scan":false,"auto_prune":true,"auto_dedup":true,"days":30});
        let changed = db.memory_policy(&opts)?;
        assert_eq!(changed["policy"]["auto_prune"], true);
        assert!(db.memory_policy(&opts).is_err());
        insert("e", "one")?;
        assert_eq!(db.review_memory(true)?["removed"], 1);
        Ok(())
    }
}
