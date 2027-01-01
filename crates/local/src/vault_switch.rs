//! Switching is a local choice. Device identity belongs to the machine, while
//! indexes, quarantine and Git timestamps belong to one logical Vault.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SwitchPlan {
    pub from: PathBuf,
    pub target: PathBuf,
    pub vault_id: Option<String>,
    pub devices: usize,
    pub sessions: usize,
    pub cards: usize,
}

pub(super) fn path_key(p: &Path) -> PathBuf {
    if cfg!(windows) {
        let s = p.to_string_lossy().replace('/', "\\");
        PathBuf::from(s.trim_start_matches(r"\\?\").to_lowercase())
    } else {
        p.to_path_buf()
    }
}

impl Vault {
    pub fn state(&self) -> &Path {
        &self.state
    }

    pub(super) fn state_dir(data: &Path, id: &str) -> Result<PathBuf> {
        // Retain pre-switch installations' exact paths, including pending
        // checklists containing absolute backup locations.
        let first = data.join("primary-vault-id");
        if !first.try_exists()? {
            atomic(&first, id)?;
        }
        if text(&first)?.trim() == id {
            return Ok(data.to_owned());
        }
        let state = data.join("vault-state").join(hash(id));
        dir(&state)?;
        Ok(state)
    }

    pub(super) fn validate_location(data: &Path, root: &Path) -> Result<()> {
        let (data, root) = (path_key(data), path_key(root));
        ensure!(
            root.is_absolute()
                && root.parent().is_some()
                && data.is_absolute()
                && !data.starts_with(&root)
                && !root.starts_with(data.join("quarantine"))
                && !root.starts_with(data.join("vault-state")),
            "Vault 必须与隔离箱和本机数据分开"
        );
        Ok(())
    }

    pub(crate) fn read_id(root: &Path) -> Result<String> {
        let meta: Value = load(&root.join("vault.json"))?;
        Self::metadata_id(&meta)
    }

    pub(super) fn metadata_id(meta: &Value) -> Result<String> {
        let id = val(meta, "vault_id");
        ensure!(
            meta["schema_version"] == 2
                && !id.trim().is_empty()
                && id.trim() == id
                && id.len() <= 192
                && !id.chars().any(char::is_control),
            "不支持的 Vault 格式"
        );
        Ok(id.to_owned())
    }

    /// Check placement before creating any staging files for an import.
    pub fn check_target(&self, target: &Path) -> Result<()> {
        Self::validate_location(&self.data, target)?;
        let (current, next) = (path_key(&self.root), path_key(target));
        ensure!(
            !next.starts_with(&current) && !current.starts_with(&next),
            "不能重复选择当前 Vault 或嵌套资料库"
        );
        Ok(())
    }

    /// Preview only. Never seed an ordinary folder while inspecting it.
    pub fn plan_switch(&self, target: &Path) -> Result<SwitchPlan> {
        self.check_target(target)?;
        ensure!(
            storage::directory(target)?,
            "请选择已有的空文件夹或 v2 Vault"
        );
        let mut plan = SwitchPlan {
            from: self.root.clone(),
            target: target.to_owned(),
            vault_id: None,
            devices: 0,
            sessions: 0,
            cards: 0,
        };
        if fs::read_dir(target)?.next().transpose()?.is_none() {
            return Ok(plan);
        }
        plan.vault_id = Some(Self::read_id(target).context("非空目录必须是已有的 v2 Vault")?);
        let probe = Self {
            root: target.to_owned(),
            ..self.clone()
        };
        let _: BTreeMap<String, ProjectMap> = load(&target.join("projects.json"))?;
        crate::radar::Radar::rules(&probe)?;
        probe.read_note("me.md")?;
        plan.cards = probe.cards()?.len();
        for id in probe.devices()? {
            plan.devices += 1;
            plan.sessions += probe.snapshot(&id)?.sessions.len();
            probe.notices(&id)?;
        }
        for rel in probe
            .files()?
            .into_iter()
            .filter(|rel| rel.starts_with("projects/") || rel.starts_with("reviews/"))
        {
            probe.read_note(&rel)?;
        }
        Ok(plan)
    }

    /// Only the signed desktop control route calls this in production. Commit
    /// the path last, after both identity and the user's preview still match.
    pub fn switch(&self, plan: &SwitchPlan) -> Result<Self> {
        ensure!(
            self.root == plan.from && self.plan_switch(&plan.target)? == *plan,
            "当前库或所选目录已变化，请重新核对"
        );
        let next = Self::at(&self.data, &plan.target)?;
        let _data = lock(&self.data.join("vault.lock"))?;
        let selection = self.data.join("vault-path.txt");
        let current = if selection.try_exists()? {
            PathBuf::from(text(&selection)?.trim())
        } else {
            self.data.join("vault")
        };
        ensure!(
            current == self.root && next.device == self.device,
            "本机选择已变更，请重新打开 Trellis"
        );
        let _guard = next.guard()?;
        if let Some(id) = &plan.vault_id {
            ensure!(
                Self::read_id(&next.root)? == *id,
                "资料库已变化，请重新核对"
            );
        }
        atomic(&selection, next.root.to_str().context("目录编码不支持")?)?;
        Ok(next)
    }
}
