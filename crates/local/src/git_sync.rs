//! Explicit Git operations. Authentication stays with the installed CLI.
use crate::{
    files::*,
    vault::{portable, portable_bytes, Vault},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
const IGNORE: &str = r#"# Trellis private files
quarantine/
index.db*
*.lock
*.tmp
*.swp
.trellis*
.env*
.ssh/
*.key
*.pem
*.p12
*.pfx
*.ppk
id_rsa*
id_ed25519*
id_ecdsa*
id_dsa*
credentials*
*secret*
*token*
.netrc
.npmrc
.git-credentials
auth.json
"#;
pub(crate) fn excluded(file: &str) -> bool {
    let f = file.to_lowercase();
    [
        "quarantine",
        "index.db",
        "credentials",
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        "auth.json",
        "private_key",
        "password",
    ]
    .iter()
    .any(|v| f.starts_with(v))
        || [
            ".key", ".pem", ".p12", ".pfx", ".ppk", ".lock", ".tmp", ".swp",
        ]
        .iter()
        .any(|v| f.ends_with(v))
        || f.contains("secret")
        || f.contains("token")
        || f.starts_with('.')
}
fn exec(root: &Path, args: &[&str]) -> Result<Output> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .stdin(Stdio::null());
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_COMMON_DIR",
    ] {
        cmd.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    Ok(cmd
        .args([
            "-c",
            "core.quotepath=false",
            "-c",
            "protocol.ext.allow=never",
        ])
        .args(args)
        .output()
        .context("无法运行本机 Git")?)
}
fn git(root: &Path, args: &[&str]) -> Result<String> {
    let o = exec(root, args)?;
    if !o.status.success() && args[0] == "add" {
        bail!(
            "暂存失败: {}",
            crate::privacy::scrub(&String::from_utf8_lossy(&o.stderr))
        );
    }
    ensure!(
        o.status.success(),
        "git {} 失败，检查仓库状态或凭据",
        args[0]
    );
    Ok(String::from_utf8(o.stdout)?.trim_end().to_string())
}
fn valid_remote(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && !s.starts_with('-')
            && !s.chars().any(char::is_control)
            && !s.contains("::")
            && !s.contains(['?', '#']),
        "Git 地址格式无效"
    );
    ensure!(
        Path::new(s).is_absolute()
            || s.starts_with("file://")
            || s.starts_with("ssh://")
            || s.starts_with("https://")
            || s.starts_with("http://")
            || (!s.contains("://") && s.contains(':')),
        "请填写 Git 地址或本机绝对路径"
    );
    if s.starts_with("http") {
        ensure!(!s.contains('@'), "请使用系统凭据管理器");
    }
    if let Some((_, rest)) = s.split_once("://") {
        if let Some((user, _)) = rest.split_once('@') {
            ensure!(!user.contains(':'), "地址不能包含密码");
        }
    }
    Ok(())
}
fn cli(bin: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
pub fn availability() -> Value {
    let run = |bin: &str, args: &[&str]| {
        cli(bin)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let gh = run("gh", &["--version"]);
    json!({"git":run("git",&["--version"]),"gh":gh,"gh_logged_in":gh&&run("gh",&["auth","status","--active"])})
}
pub fn create_private(owner_repo: &str) -> Result<()> {
    let parts: Vec<_> = owner_repo.split('/').collect();
    ensure!(
        parts.len() <= 2 && parts.iter().all(|s| name(s).is_ok() && !s.contains(' ')),
        "仓库名无效"
    );
    ensure!(availability()["gh_logged_in"] == true, "请先登录 gh");
    ensure!(
        cli("gh")
            .args(["repo", "create", owner_repo, "--private"])
            .stdin(Stdio::null())
            .output()?
            .status
            .success(),
        "创建 GitHub 私有仓失败"
    );
    Ok(())
}
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Local,
    Offline,
    Published,
    Conflict {
        files: Vec<String>,
        recovery: String,
    },
}
pub struct Sync<'a> {
    pub vault: &'a Vault,
    pub max_file: u64,
    pending: Option<Instant>,
}
impl<'a> Sync<'a> {
    pub fn new(v: &'a Vault) -> Self {
        Self {
            vault: v,
            max_file: 2 * 1024 * 1024,
            pending: None,
        }
    }
    fn root(&self) -> &Path {
        &self.vault.root
    }
    fn repo(&self) -> Result<()> {
        ensure!(
            crate::storage::directory(&self.root().join(".git"))?
                && git(self.root(), &["rev-parse", "--show-prefix"])?.is_empty(),
            "仅允许独立的 Vault 仓库"
        );
        Ok(())
    }
    fn ignores(&self) -> Result<()> {
        let path = self.root().join(".gitignore");
        let old = if path.try_exists()? {
            text(&path)?
        } else {
            String::new()
        };
        if !old.replace("\r\n", "\n").ends_with(IGNORE) {
            atomic(&path, format!("{old}\n{IGNORE}"))?;
        }
        Ok(())
    }
    pub fn remote(&self) -> Result<String> {
        if !self.root().join(".git").try_exists()? {
            return Ok(String::new());
        }
        self.repo()?;
        if !git(self.root(), &["remote"])?
            .lines()
            .any(|n| n == "origin")
        {
            return Ok(String::new());
        }
        let url = git(self.root(), &["remote", "get-url", "origin"])?;
        valid_remote(&url)?;
        Ok(url)
    }
    pub fn init(&self) -> Result<()> {
        let _g = self.vault.guard()?;
        if !self.root().join(".git").try_exists()? {
            git(self.root(), &["init", "-b", "main"])?;
        }
        self.repo()?;
        self.ignores()
    }
    pub fn probe(&self, url: &str) -> Result<bool> {
        valid_remote(url)?;
        Ok(exec(self.root(), &["ls-remote", "--", url, "HEAD"])?
            .status
            .success())
    }
    pub fn connect(&self, url: &str) -> Result<()> {
        self.repo()?;
        valid_remote(url)?;
        if git(self.root(), &["remote"])?
            .lines()
            .any(|n| n == "origin")
        {
            git(self.root(), &["remote", "set-url", "origin", url])?;
        } else {
            git(self.root(), &["remote", "add", "origin", url])?;
        }
        Ok(())
    }
    pub fn changed(&mut self, at: Instant) {
        self.pending = Some(at);
    }
    pub fn due(&mut self, at: Instant, delay: Duration) -> Result<Option<Outcome>> {
        if self
            .pending
            .is_some_and(|t| at.saturating_duration_since(t) >= delay)
        {
            let outcome = self.sync()?;
            if outcome != Outcome::Offline {
                self.pending = None;
            }
            Ok(Some(outcome))
        } else {
            Ok(None)
        }
    }
    fn validate(&self) -> Result<Vec<String>> {
        let root = self.root();
        self.ignores()?;
        let files = self.vault.files()?;
        for f in &files {
            let p = root.join(f);
            ensure!(
                p.metadata()?.len() <= self.max_file,
                "超过同步上限 {} 字节：{f}",
                self.max_file
            );
            portable_bytes(root, f)?;
        }
        let tracked = git(root, &["ls-files", "-z"])?;
        for rel in tracked.split('\0').filter(|s| !s.is_empty()) {
            ensure!(
                portable(rel) || rel == ".gitignore",
                "已跟踪非 Vault 文件 {rel}，请先移出版本控制"
            );
        }
        ensure!(
            root.join(".gitignore").metadata()?.len() <= self.max_file,
            "忽略文件过大"
        );
        Ok(files)
    }
    fn preflight(&self, range: &str) -> Result<()> {
        // Check intermediate offline commits too, even if a later commit deleted the file.
        let mut checked = std::collections::BTreeSet::new();
        for rev in git(self.root(), &["rev-list", range])?.lines() {
            let entries = git(self.root(), &["ls-tree", "-rlz", rev])?;
            for entry in entries.split('\0').filter(|s| !s.is_empty()) {
                let (meta, file) = entry.split_once('\t').context("Git 文件信息无效")?;
                ensure!(
                    (file == ".gitignore" || portable(file))
                        && meta.starts_with("100")
                        && meta
                            .split_whitespace()
                            .last()
                            .and_then(|s| s.parse::<u64>().ok())
                            .is_some_and(|n| n <= self.max_file),
                    "提交含禁止同步的文件或超限内容 {file}"
                );
                if file.starts_with("projects/") || file.contains("/memories/") {
                    let oid = meta
                        .split_whitespace()
                        .nth(2)
                        .context("缺少 Git 对象编号")?;
                    if checked.insert((file.contains("/memories/"), oid.to_owned())) {
                        let bytes = exec(self.root(), &["cat-file", "blob", oid])?;
                        ensure!(bytes.status.success(), "无法核对待推送文件");
                        crate::vault::check_content(file, std::str::from_utf8(&bytes.stdout)?)?;
                    }
                }
            }
        }
        Ok(())
    }
    pub fn sync(&self) -> Result<Outcome> {
        self.sync_with(|_, _| Ok(()))
    }
    /// Check cancellation only between Git operations, never inside rebase or push.
    pub fn sync_with(&self, mut step: impl FnMut(usize, &str) -> Result<()>) -> Result<Outcome> {
        step(5, "检查 Vault 与分支")?;
        let _g = self.vault.guard()?;
        self.repo()?;
        let root = self.root();
        for state in [
            "rebase-merge",
            "rebase-apply",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
        ] {
            ensure!(
                !root.join(".git").join(state).try_exists()?,
                "请先结束已有 Git 操作"
            );
        }
        let branch = git(root, &["symbolic-ref", "--short", "HEAD"])?;
        let files = self.validate()?;
        step(20, "提交本机记录")?;
        git(root, &["add", "-u"])?;
        git(root, &["add", "--", ".gitignore"])?;
        for chunk in files.chunks(32) {
            let mut args = vec!["add", "--"];
            args.extend(chunk.iter().map(String::as_str));
            git(root, &args)?;
        }
        if !exec(root, &["diff", "--cached", "--quiet"])?
            .status
            .success()
        {
            git(root, &["commit", "-m", "Trellis Vault snapshot"])?;
        }
        if !git(root, &["remote"])?.lines().any(|r| r == "origin") {
            return Ok(Outcome::Local);
        }
        let url = git(root, &["remote", "get-url", "origin"])?;
        valid_remote(&url)?;
        ensure!(
            git(root, &["remote", "get-url", "--push", "origin"])? == url,
            "拉取与推送地址不同，已停止"
        );
        step(45, "核对远端分支")?;
        let heads = exec(root, &["ls-remote", "--heads", "origin"])?;
        if !heads.status.success() {
            return Ok(Outcome::Offline);
        }
        let remote = String::from_utf8(heads.stdout)?;
        let reference = format!("refs/heads/{branch}");
        if !remote.is_empty() {
            ensure!(
                remote
                    .lines()
                    .any(|l| l.ends_with(&format!("\t{reference}"))),
                "远端分支不同，请确认目标分支，未推送"
            );
            step(60, "拉取并检查冲突")?;
            if !exec(root, &["pull", "--rebase", "origin", &branch])?
                .status
                .success()
            {
                let files = git(root, &["diff", "--name-only", "--diff-filter=U", "-z"])?
                    .split('\0')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                let rebasing = ["rebase-merge", "rebase-apply"]
                    .iter()
                    .any(|n| root.join(".git").join(n).exists());
                if rebasing {
                    git(root, &["rebase", "--abort"])
                        .context("自动中止失败，请运行 git rebase --abort")?;
                }
                if !files.is_empty() {
                    return Ok(Outcome::Conflict{files,recovery:"已中止变基，本地提交保留。请对照 origin 分支手动合并冲突文件，再重新同步。".into()});
                }
                bail!("拉取失败，已保留本地提交，未推送");
            }
            self.validate()?;
            self.preflight("FETCH_HEAD..HEAD")?;
        } else {
            self.preflight("HEAD")?;
        }
        step(85, "推送本机提交")?;
        let push = exec(root, &["push", "origin", &format!("HEAD:{reference}")])?;
        if !push.status.success() {
            if !self.probe(&url)? {
                return Ok(Outcome::Offline);
            }
            bail!("推送被拒绝，已保留本地提交，请核对远端权限和分支状态");
        }
        atomic(&self.vault.data.join("last-sync.txt"), now())?;
        Ok(Outcome::Published)
    }
}
