//! Explicit Git operations. Authentication stays with the installed CLI.
use crate::{
    files::*,
    vault::{portable, portable_bytes, SnapshotCheck, Vault},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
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
fn command(root: &Path) -> Command {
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
    cmd.args([
        "-c",
        "core.quotepath=false",
        "-c",
        "protocol.ext.allow=never",
    ]);
    cmd
}
fn exec(root: &Path, args: &[&str]) -> Result<Output> {
    Ok(command(root)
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
pub fn check_identity(root: &Path) -> Result<()> {
    let mut missing = Vec::new();
    for key in ["user.name", "user.email"] {
        let value = exec(root, &["config", "--get", key])?;
        ensure!(
            value.status.success() || value.status.code() == Some(1),
            "无法读取 Git 提交身份配置"
        );
        if String::from_utf8_lossy(&value.stdout).trim().is_empty() {
            missing.push(key);
        }
    }
    ensure!(
        missing.is_empty(),
        "缺少 Git 提交身份，请在 Vault 仓库中配置 {} 后重试",
        missing.join(" 和 ")
    );
    Ok(())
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
        let url = git(self.root(), &["remote", "get-url", "--all", "origin"])?;
        let push = git(
            self.root(),
            &["remote", "get-url", "--push", "--all", "origin"],
        )?;
        ensure!(
            url.lines().count() == 1 && url == push,
            "远端有多个地址或拉取与推送地址不同，已停止，请核对 origin"
        );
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
        self.vault.migrate_local_events()?;
        let files = self.validate_snapshot()?;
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
        crate::vault::check_content(".gitignore", &text(&root.join(".gitignore"))?)?;
        Ok(files)
    }
    /// Check a first snapshot locally, before creating a private remote.
    pub fn prepare_snapshot(&self) -> Result<()> {
        let _guard = self.vault.guard()?;
        self.vault.migrate_local_events()?;
        self.validate_snapshot()?;
        if self.root().join(".git").try_exists()? {
            self.repo()?;
            if exec(self.root(), &["rev-parse", "--verify", "HEAD"])?
                .status
                .success()
            {
                self.preflight("HEAD", None)?;
            }
        }
        Ok(())
    }
    fn validate_snapshot(&self) -> Result<Vec<String>> {
        let root = self.root();
        let files = self.vault.files()?;
        let mut manifest = SnapshotCheck::default();
        for f in &files {
            let p = root.join(f);
            ensure!(
                p.metadata()?.len() <= self.max_file,
                "超过同步上限 {} 字节：{f}",
                self.max_file
            );
            manifest.inspect(f, &portable_bytes(root, f)?)?;
        }
        manifest.finish()?;
        Ok(files)
    }
    fn preflight(&self, range: &str, incoming: Option<&str>) -> Result<()> {
        // Check intermediate offline commits too, even if a later commit deleted the file.
        let mut objects = BTreeMap::new();
        let mut paths = BTreeMap::<String, Vec<String>>::new();
        let commits = git(self.root(), &["rev-list", range])?;
        for rev in incoming
            .into_iter()
            .chain(commits.lines().filter(|s| Some(*s) != incoming))
        {
            let entries = git(self.root(), &["ls-tree", "-rlz", rev])?;
            for entry in entries.split('\0').filter(|s| !s.is_empty()) {
                let (meta, file) = entry.split_once('\t').context("Git 文件信息无效")?;
                let size = meta
                    .split_whitespace()
                    .last()
                    .and_then(|s| s.parse::<u64>().ok());
                if file.ends_with("/events.jsonl") && size.is_some_and(|n| n > self.max_file) {
                    let side = if incoming.is_some() {
                        "远端"
                    } else {
                        "本地"
                    };
                    bail!("{side}历史提交 {rev} 包含超限旧事件文件 {file}。已停止同步并保留提交。请备份原库，将分片后的快照导出为 ZIP，导入新目录后连接空私库。");
                }
                ensure!(
                    (file == ".gitignore" || portable(file))
                        && meta.starts_with("100")
                        && size.is_some_and(|n| n <= self.max_file),
                    "提交含禁止同步的文件或超限内容 {file}"
                );
                let oid = meta
                    .split_whitespace()
                    .nth(2)
                    .context("缺少 Git 对象编号")?;
                if Some(rev) == incoming && file != ".gitignore" {
                    paths.entry(oid.into()).or_default().push(file.into());
                }
                let class = (
                    file.starts_with("projects/"),
                    file.contains("/memories/") && file.ends_with(".md"),
                );
                objects
                    .entry((oid.to_owned(), class))
                    .or_insert_with(|| file.to_owned());
            }
        }
        if objects.is_empty() {
            ensure!(incoming.is_none(), "远端缺少资料库文件");
            return Ok(());
        }
        // One streaming Git process, even for a first sync with thousands of
        // Markdown objects. Read and validate one bounded blob at a time.
        let mut child = command(self.root())
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let result = (|| -> Result<()> {
            let mut input = child.stdin.take().context("无法核对 Git 内容")?;
            let mut output = BufReader::new(child.stdout.take().context("无法读取 Git 内容")?);
            let mut header = String::new();
            let mut data = Vec::new();
            let mut manifest = SnapshotCheck::default();
            for ((oid, _), file) in objects {
                writeln!(input, "{oid}")?;
                header.clear();
                output.read_line(&mut header)?;
                let mut fields = header.split_whitespace();
                ensure!(
                    fields.next() == Some(oid.as_str()) && fields.next() == Some("blob"),
                    "无法核对提交内容 {file}"
                );
                let length: usize = fields.next().context("缺少文件大小")?.parse()?;
                ensure!(length as u64 <= self.max_file, "提交内容超限 {file}");
                data.resize(length + 1, 0);
                output.read_exact(&mut data)?;
                ensure!(data[length] == b'\n', "Git 数据不完整");
                crate::vault::check_content(&file, std::str::from_utf8(&data[..length])?)?;
                if let Some(files) = paths.remove(&oid) {
                    for rel in files {
                        manifest.inspect(&rel, &data[..length])?;
                    }
                }
            }
            if incoming.is_some() {
                ensure!(paths.is_empty(), "远端文件核对未完成");
                ensure!(
                    manifest.finish()? == Vault::read_id(self.root())?,
                    "远端属于另一资料库，未合并或推送。请将目标仓库克隆到新目录，再在设置中切换资料库"
                );
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        result?;
        ensure!(status.success(), "未能完整核对 Git 提交");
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
            check_identity(root)?;
            git(root, &["commit", "-m", "Trellis Vault snapshot"])?;
        }
        let url = self.remote()?;
        if url.is_empty() {
            return Ok(Outcome::Local);
        }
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
            step(60, "下载并核对远端内容")?;
            git(
                root,
                &[
                    "fetch",
                    "--no-tags",
                    "--no-recurse-submodules",
                    "origin",
                    &reference,
                ],
            )?;
            let tip = git(root, &["rev-parse", "FETCH_HEAD"])?;
            self.preflight("HEAD..FETCH_HEAD", Some(&tip))?;
            step(70, "合并并检查冲突")?;
            if !exec(root, &["rebase", "--no-autostash", "FETCH_HEAD"])?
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
            self.preflight("FETCH_HEAD..HEAD", None)?;
        } else {
            self.preflight("HEAD", None)?;
        }
        step(85, "推送本机提交")?;
        ensure!(self.remote()? == url, "远端配置已变化，已停止推送");
        let push = exec(
            root,
            &[
                "push",
                "--no-follow-tags",
                "--no-recurse-submodules",
                "origin",
                &format!("HEAD:{reference}"),
            ],
        )?;
        if !push.status.success() {
            if !self.probe(&url)? {
                return Ok(Outcome::Offline);
            }
            bail!("推送被拒绝，已保留本地提交，请核对远端权限和分支状态");
        }
        atomic(&self.vault.state().join("last-sync.txt"), now())?;
        Ok(Outcome::Published)
    }
}
