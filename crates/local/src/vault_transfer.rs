//! Validate the exact bytes entering a ZIP or Git tree. Checking the source
//! directory earlier cannot prove the transferred snapshot is self-contained.
use super::*;
use crate::radar::{Radar, Rule};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

pub(super) const MAX_FILES: usize = 50_000;
pub(super) const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Staging is a private, disposable directory. Publish only when all workers
/// have flushed successfully. Use create_new, including on case-folding disks.
pub(super) fn stage_files(pending: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<()> {
    std::thread::scope(|scope| {
        let jobs = pending
            .drain(..)
            .map(|(p, bytes)| {
                scope.spawn(move || -> Result<()> {
                    dir(p.parent().context("缺少迁移目录")?)?;
                    check(&p)?;
                    let mut file = fs::File::create_new(&p)?;
                    file.write_all(&bytes)?;
                    file.sync_all()?;
                    Ok(())
                })
            })
            .collect::<Vec<_>>();
        for job in jobs {
            job.join()
                .map_err(|_| anyhow::anyhow!("迁移文件写入失败"))??;
        }
        Ok(())
    })
}

/// Preview contains paths and a revision only. Never hold raw mirror text in
/// desktop state or place unfiltered originals in a temporary archive.
#[derive(Debug, PartialEq, Eq, Default)]
pub struct MigrationPlan {
    pub redacted: Vec<String>,
    pub files: usize,
    pub bytes: u64,
    revision: String,
}

impl Vault {
    pub fn plan_redacted_zip(&self) -> Result<MigrationPlan> {
        self.plan_redacted_zip_with(|_, _| Ok(()))
    }

    pub fn plan_redacted_zip_with(
        &self,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<MigrationPlan> {
        let _g = self.guard()?;
        self.transfer(true, progress, |_, _| Ok(()))
    }

    pub fn export_redacted_zip(&self, dest: &Path, reviewed: &MigrationPlan) -> Result<()> {
        self.export_zip_with(dest, Some(reviewed), |_, _| Ok(()))
    }

    pub fn export_zip_with(
        &self,
        dest: &Path,
        reviewed: Option<&MigrationPlan>,
        mut progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<()> {
        let _g = self.guard()?;
        check(dest)?;
        ensure!(
            !switching::path_key(dest).starts_with(switching::path_key(&self.root)),
            "请将迁移包放在 Vault 外"
        );
        ensure!(!dest.try_exists()?, "目标文件已存在，请换一个文件名");
        let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
        let mut zip = ZipWriter::new(tmp.as_file_mut());
        let actual = self.transfer(reviewed.is_some(), &mut progress, |rel, data| {
            zip.start_file(
                rel,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )?;
            zip.write_all(data)?;
            Ok(())
        })?;
        ensure!(
            reviewed.is_none_or(|expected| *expected == actual),
            "资料库已变化，请重新预检脱敏范围"
        );
        zip.finish()?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(dest)?;
        Ok(())
    }

    fn transfer(
        &self,
        redact: bool,
        mut progress: impl FnMut(usize, usize) -> Result<()>,
        mut emit: impl FnMut(&str, &[u8]) -> Result<()>,
    ) -> Result<MigrationPlan> {
        let mut plan = MigrationPlan::default();
        let mut manifest = SnapshotCheck::default();
        let mut files = self.files()?;
        // Export is read-only, including preview. Repack mixed generations in
        // memory so an old device can be exported without modifying its files.
        let mut generated = BTreeMap::new();
        let mut remaining = MAX_BYTES;
        for device in self.devices()? {
            let prefix = format!("devices/{device}/events");
            let legacy = format!("{prefix}.jsonl");
            if files.contains(&legacy) || events::interrupted(&self.slot(&device)?)? {
                let directory = format!("{prefix}/");
                files.retain(|s| s != &legacy && !s.starts_with(&directory));
                for (file, data) in events::pack(self.events(&device, None)?)? {
                    remaining = remaining
                        .checked_sub(data.len() as u64)
                        .context("迁移包超过大小限制")?;
                    let path = format!("{directory}{file}");
                    files.push(path.clone());
                    generated.insert(path, data);
                }
            }
        }
        ensure!(files.len() <= MAX_FILES, "迁移包文件过多");
        // Resolve every content-addressed body before rewriting references.
        files.sort_by_key(|rel| rel.ends_with("/memories/index.jsonl"));
        let mut revision = Sha256::new();
        let mut changed = BTreeMap::new();
        let mut emitted = BTreeMap::new();
        let mut budget = MAX_BYTES;
        let total = files.len();
        for (index, rel) in files.into_iter().enumerate() {
            progress(index, total)?;
            let mut data = match generated.remove(&rel) {
                Some(bytes) => bytes,
                None => {
                    storage::read_limited(&path(&self.root, Path::new(&rel))?, 64 * 1024 * 1024)?
                }
            };
            let mut name = rel.clone();
            if redact {
                revision.update(rel.as_bytes());
                revision.update([0]);
                revision.update(Sha256::digest(&data));
                if let Some((prefix, filename)) = rel.split_once("/memories/") {
                    if filename == "index.jsonl" {
                        data = rekey(prefix, data, &changed)?;
                    } else if let Some(digest) =
                        filename.strip_suffix(".md").filter(|s| crate::is_sha256(s))
                    {
                        let body = std::str::from_utf8(&data)?;
                        let safe = privacy::scrub(body);
                        if safe != body {
                            let key = hash(&safe);
                            name = format!("{prefix}/memories/{key}.md");
                            changed.insert((prefix.to_owned(), digest.to_owned()), key);
                            plan.redacted.push(rel);
                            data = safe.into_bytes();
                        }
                    }
                }
            }
            check_content(&name, std::str::from_utf8(&data)?)?;
            if redact {
                let key = hash(&data);
                if let Some(previous) = emitted.insert(name.clone(), key.clone()) {
                    ensure!(previous == key, "脱敏原文与已有文件冲突 · {name}");
                    continue;
                }
            }
            ensure!(data.len() <= 64 * 1024 * 1024, "迁移文件过大 · {name}");
            budget = budget
                .checked_sub(data.len() as u64)
                .context("迁移包超过大小限制")?;
            manifest.inspect(&name, &data)?;
            emit(&name, &data)?;
            plan.files += 1;
        }
        manifest.finish()?;
        progress(total, total)?;
        plan.bytes = MAX_BYTES - budget;
        plan.revision = format!("{:x}", revision.finalize());
        Ok(plan)
    }
}

fn rekey(
    prefix: &str,
    data: Vec<u8>,
    changed: &BTreeMap<(String, String), String>,
) -> Result<Vec<u8>> {
    if changed.is_empty() {
        return Ok(data);
    }
    let mut out = Vec::new();
    let mut updated = false;
    let rel = format!("{prefix}/memories/index.jsonl");
    rows(
        &rel,
        std::str::from_utf8(storage::without_bom(&data))?,
        |mut m: Memory| {
            if let Some(key) = changed.get(&(prefix.to_string(), m.text.clone())) {
                m.text.clone_from(key);
                updated = true;
            }
            serde_json::to_writer(&mut out, &m)?;
            out.push(b'\n');
            Ok(())
        },
    )?;
    Ok(if updated { out } else { data })
}

#[derive(Default)]
pub(crate) struct SnapshotCheck {
    files: BTreeMap<String, String>,
    objects: BTreeSet<String>,
    cards: BTreeSet<String>,
    vault_id: Option<String>,
}

fn rows<T: DeserializeOwned>(
    rel: &str,
    body: &str,
    mut inspect: impl FnMut(T) -> Result<()>,
) -> Result<()> {
    for (i, row) in body
        .lines()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty())
    {
        // Parser diagnostics may quote data. Report the source location only.
        let error = || anyhow::anyhow!("记录格式无效 · {rel} 第 {} 行", i + 1);
        let entry = serde_json::from_str::<T>(row).map_err(|_| error())?;
        inspect(entry).map_err(|_| error())?;
    }
    Ok(())
}

impl SnapshotCheck {
    // All callers run the appropriate path and secret checks before this.
    pub(crate) fn inspect(&mut self, rel: &str, bytes: &[u8]) -> Result<()> {
        ensure!(
            self.files.insert(rel.to_lowercase(), rel.into()).is_none(),
            "存在跨设备重名文件 · {rel}"
        );
        let body = std::str::from_utf8(storage::without_bom(bytes))?;
        let invalid = || anyhow::anyhow!("文件格式无效 · {rel}");
        match rel.split('/').collect::<Vec<_>>().as_slice() {
            ["vault.json"] => {
                let meta = serde_json::from_str(body).map_err(|_| invalid())?;
                self.vault_id = Some(Vault::metadata_id(&meta)?);
            }
            ["projects.json"] => {
                serde_json::from_str::<BTreeMap<String, ProjectMap>>(body)
                    .map_err(|_| invalid())?;
            }
            ["agents-registry.local.json"] => {
                let rules = serde_json::from_str::<Vec<Rule>>(body).map_err(|_| invalid())?;
                Radar::validate_rules(&rules).map_err(|_| invalid())?;
            }
            ["experiences", _] => {
                let card = parse_card(body).map_err(|_| invalid())?;
                ensure!(self.cards.insert(card.id), "经验 ID 重复 · {rel}");
            }
            ["devices", device, "device.json"] => {
                let data = serde_json::from_str::<Value>(body).map_err(|_| invalid())?;
                ensure!(
                    data.is_object() && data.get("device_id").is_none_or(|d| d == *device),
                    "设备编号与目录不符 · {rel}"
                );
                if let Some(agents) = data.get("agents") {
                    serde_json::from_value::<Vec<String>>(agents.clone()).map_err(|_| invalid())?;
                }
                if let Some(aliases) = data.get("aliases") {
                    serde_json::from_value::<BTreeMap<String, String>>(aliases.clone())
                        .map_err(|_| invalid())?;
                }
            }
            ["devices", _, "events.jsonl"] => rows(rel, body, |e: TimelineEvent| e.validate())?,
            ["devices", _, "events", file] => {
                ensure!(
                    portable(rel) && bytes.len() <= events::LIMIT,
                    "事件分片无效 · {rel}"
                );
                rows(rel, body, |e: TimelineEvent| {
                    e.validate()?;
                    ensure!(file.starts_with(&e.month()), "事件月份与分片不符");
                    Ok(())
                })?;
            }
            ["devices", _, "sessions.jsonl"] => rows(rel, body, |s: Session| {
                name(&s.agent)?;
                ensure!(
                    !s.session_id.trim().is_empty() && !s.title.trim().is_empty(),
                    "会话缺少来源"
                );
                Ok(())
            })?,
            ["devices", _, "artifacts.jsonl"] => rows(rel, body, |a: Artifact| {
                name(&a.agent)?;
                Ok(())
            })?,
            ["devices", _, "cleanup-ledger.jsonl"] => rows(rel, body, |n: Notice| {
                name(&n.id)?;
                Ok(())
            })?,
            ["devices", _, "capabilities.json"] => {
                serde_json::from_str::<Vec<Capability>>(body).map_err(|_| invalid())?;
            }
            ["devices", device, "memories", "index.jsonl"] => rows(rel, body, |m: Memory| {
                name(&m.agent)?;
                ensure!(crate::is_sha256(&m.text), "记忆索引损坏");
                self.objects
                    .insert(format!("devices/{device}/memories/{}.md", m.text));
                Ok(())
            })?,
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<String> {
        for required in [
            "vault.json",
            "projects.json",
            "agents-registry.local.json",
            "me.md",
        ] {
            ensure!(
                self.files.contains_key(required),
                "资料库缺少必要文件 · {required}"
            );
        }
        for rel in self.objects {
            ensure!(
                self.files.get(&rel.to_lowercase()) == Some(&rel),
                "记忆索引缺少原文 · {rel}"
            );
        }
        self.vault_id.context("缺少资料库编号")
    }
}
