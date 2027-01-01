//! Explicit keeps are local to one machine and Vault. A service is identified
//! by configuration path plus name, so siblings can still be reviewed.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub path: PathBuf,
    pub service: Option<String>,
}
impl Pin {
    pub fn protects(&self, c: &Candidate) -> bool {
        let (p, target) = (Tracked::key(&self.path), Tracked::key(&c.target));
        if p == target {
            return self
                .service
                .as_ref()
                .is_none_or(|s| c.kind != "mcp" || *s == c.label);
        }
        p.starts_with(&target) || target.starts_with(&p)
    }
}

impl Engine<'_> {
    pub fn pins(&self) -> Result<Vec<Pin>> {
        let file = self.box_dir.join("pinned.json");
        if !file.try_exists()? {
            return Ok(vec![]);
        }
        let items: Vec<Pin> = load(&file)?;
        ensure!(
            items.iter().all(|p| p.path.is_absolute()),
            "保留清单路径无效"
        );
        Ok(items)
    }

    pub fn pin(&self, c: &Candidate) -> Result<Vec<Pin>> {
        let _guard = lock(&self.box_dir.join("cleanup.lock"))?;
        validate(&c.root, &c.target)?;
        ensure!(
            fingerprint(&c.target)?.0 == c.revision,
            "目标已变化，请重新扫描"
        );
        let mut pins = self.pins()?;
        let pin = Pin {
            path: c.target.clone(),
            service: (c.kind == "mcp").then(|| c.label.clone()),
        };
        ensure!(
            !self.pending()?.iter().any(|p| {
                let target = Tracked::key(&p.item.target);
                let path = Tracked::key(&pin.path);
                target.starts_with(&path) || path.starts_with(&target)
            }),
            "目标已派回原端，请先核对待处理清单"
        );
        if !pins.contains(&pin) {
            pins.push(pin);
            save(&self.box_dir.join("pinned.json"), &pins)?;
        }
        Ok(pins)
    }

    pub fn unpin(&self, pin: &Pin) -> Result<Vec<Pin>> {
        let _guard = lock(&self.box_dir.join("cleanup.lock"))?;
        let mut pins = self.pins()?;
        pins.retain(|p| p != pin);
        save(&self.box_dir.join("pinned.json"), &pins)?;
        Ok(pins)
    }
}

/// SKILL.md equality alone is weak evidence. Only group fully matching trees
/// under the same installation root. Check the kept tree again before moving.
pub(super) fn preserve_skills(candidates: &mut [Candidate]) {
    let mut groups = BTreeMap::<_, Vec<usize>>::new();
    for (i, c) in candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == "skill")
    {
        groups
            .entry((c.root.clone(), c.revision.clone()))
            .or_default()
            .push(i);
    }
    for group in groups.values().filter(|set| set.len() > 1) {
        let best = *group
            .iter()
            .max_by_key(|&&i| {
                let c = &candidates[i];
                let name = c.label.to_lowercase();
                let original = !name.contains("copy") && !name.contains("副本");
                (
                    c.protected,
                    original,
                    fs::metadata(&c.target).and_then(|m| m.modified()).ok(),
                    &c.target,
                )
            })
            .unwrap();
        let kept = Retained {
            path: candidates[best].target.clone(),
            revision: candidates[best].revision.clone(),
            reason: "同一安装目录保留一份完整 Skill",
        };
        for &index in group {
            let item = &mut candidates[index];
            if item.target == kept.path {
                item.protected = true;
                continue;
            }
            if !item.related.contains(&kept.path) {
                item.related.push(kept.path.clone());
            }
            item.retained.push(kept.clone());
            item.issues.retain(|s| s != "duplicate");
            item.issues.push("identical_skill".into());
        }
    }
}
