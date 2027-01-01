//! Never sweep the quarantine directory. Every move refers to an existing
//! manifest entry, and each successful item is recorded before the next.
use super::*;

impl Entry {
    pub fn eligible_for_expiry(&self) -> bool {
        !self.restored
            && !self.purged
            && self.repo.is_none()
            && matches!(
                self.kind.as_str(),
                "file" | "skill" | "cache" | "dependency"
            )
            && DateTime::parse_from_rfc3339(&self.at)
                .is_ok_and(|at| Utc::now().signed_duration_since(at) > chrono::Duration::days(30))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_confirmed_old_entries_move_and_partial_progress_is_durable() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let v = Vault::open(&temp.path().join("data"))?;
        let engine = Engine::new(&v)?;
        let project = temp.path().join("work");
        dir(&project)?;
        let old = Entry {
            id: "first".into(),
            original: project.join("file.md"),
            root: project.clone(),
            kind: "file".into(),
            revision: hash(b"one"),
            after: String::new(),
            at: (Utc::now() - chrono::Duration::days(31)).to_rfc3339(),
            restored: false,
            purged: false,
            repo: None,
        };
        for item in [
            Entry {
                at: now(),
                ..old.clone()
            },
            Entry {
                repo: Some(project.clone()),
                ..old.clone()
            },
            Entry {
                kind: "mcp".into(),
                ..old.clone()
            },
            Entry {
                restored: true,
                ..old.clone()
            },
            Entry {
                purged: true,
                ..old.clone()
            },
        ] {
            assert!(!item.eligible_for_expiry());
        }
        let second = Entry {
            id: "second".into(),
            ..old.clone()
        };
        let later = Entry {
            id: "later".into(),
            ..old.clone()
        };
        let entries = vec![old.clone(), second.clone(), later.clone()];
        for e in &entries {
            atomic(&engine.backup(e)?, b"one")?;
        }
        save(&engine.box_dir.join("manifest.json"), &entries)?;
        v.update_ledger(|rows| {
            rows.extend(entries.iter().map(|e| Notice {
                id: e.id.clone(),
                restorable: true,
                ..Default::default()
            }));
            Ok(())
        })?;
        let reviewed = &entries[..2];
        atomic(&engine.backup(&second)?, b"changed")?;
        assert!(engine
            .expire_using(reviewed, |_| panic!("must preflight all items"))
            .is_err());
        atomic(&engine.backup(&second)?, b"one")?;
        let trash = temp.path().join("simulated-trash");
        assert!(engine
            .expire_using(reviewed, |p| {
                ensure!(!trash.exists(), "second move failed");
                fs::rename(p, &trash)?;
                Ok(())
            })
            .is_err());
        let current = engine.entries()?;
        assert!(current[0].purged && !current[1].purged && !current[2].purged);
        assert!(!v.ledger()?[0].restorable && v.ledger()?[1].restorable);
        assert!(engine.backup(&later)?.exists() && engine.backup(&second)?.exists());
        assert!(engine
            .expire_using(reviewed, |_| panic!("stale list"))
            .is_err());
        fs::write(v.slot(&v.device)?.join("cleanup-ledger.jsonl"), "{broken")?;
        assert!(engine.restore(&second.id).is_err());
        assert!(engine.backup(&second)?.exists() && !second.original.exists());
        Ok(())
    }
}

impl Engine<'_> {
    // Hold cleanup.lock first, then the Vault lock, in the same order as
    // apply_local. Fail before moving data if either index cannot be staged.
    fn transition(
        &self,
        entries: &mut [Entry],
        id: &str,
        restore: bool,
        act: impl FnOnce(&Entry, &Path) -> Result<()>,
    ) -> Result<()> {
        let _vault = self.v.guard()?;
        let ledger = self.v.slot(&self.v.device)?.join("cleanup-ledger.jsonl");
        let manifest = self.box_dir.join("manifest.json");
        let mut rows = self.v.ledger()?;
        let mut matches = entries.iter_mut().filter(|e| e.id == id);
        let entry = matches.next().context("没有隔离记录")?;
        ensure!(
            matches.next().is_none() && !entry.restored && !entry.purged,
            "隔离记录重复或已处理"
        );
        let previous = entry.clone();
        let backup = self.backup(entry)?;
        entry.restored = restore;
        entry.purged = !restore;
        for n in rows.iter_mut().filter(|n| n.id == id) {
            n.restorable = false;
            n.restored = restore;
        }
        let records = stage_jsonl(&ledger, &rows)?;
        let index = stage(&manifest, serde_json::to_vec_pretty(entries)?)?;
        act(&previous, &backup)?;
        index
            .persist(&manifest)
            .context("原件已移动，隔离清单写入失败，请核对隔离箱")?;
        records
            .persist(&ledger)
            .context("原件已移动，清理账本写入失败，请核对告知记录")?;
        Ok(())
    }

    pub fn restore(&self, id: &str) -> Result<()> {
        let _g = lock(&self.box_dir.join("cleanup.lock"))?;
        self.transition(&mut self.entries()?, id, true, |entry, backup| {
            self.put_back(entry, backup)
        })
    }

    pub fn expire(&self) -> Result<usize> {
        let list = self
            .entries()?
            .into_iter()
            .filter(Entry::eligible_for_expiry)
            .collect::<Vec<_>>();
        self.expire_selected(&list)
    }

    pub fn expire_selected(&self, reviewed: &[Entry]) -> Result<usize> {
        self.expire_using(reviewed, recycle)
    }

    fn expire_using(
        &self,
        reviewed: &[Entry],
        mut send: impl FnMut(&Path) -> Result<()>,
    ) -> Result<usize> {
        let _g = lock(&self.box_dir.join("cleanup.lock"))?;
        let mut entries = self.entries()?;
        let mut seen = BTreeSet::new();
        for e in reviewed {
            ensure!(
                seen.insert(&e.id) && e.eligible_for_expiry() && entries.contains(e),
                "隔离清单已变化或不符合条件，请重新核对"
            );
            ensure!(
                fingerprint(&self.backup(e)?)?.0 == e.revision,
                "隔离原件有变化，请核对 {}",
                e.original.display()
            );
        }
        for (done, e) in reviewed.iter().enumerate() {
            self.transition(&mut entries, &e.id, false, |current, p| {
                ensure!(
                    current == e && fingerprint(p)?.0 == current.revision,
                    "隔离内容已改变"
                );
                send(p)
            })
            .with_context(|| format!("已完成 {done} 项，已停止后续处理"))?;
        }
        Ok(reviewed.len())
    }
}
