//! Both HTTPS origins can supply a manifest. Derive package URLs locally.
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::Command,
    time::Duration,
};

const RELEASES: &str = "https://github.com/Poy-Coder/Trellis/releases";
const MIRROR: &str = "https://zft.qixingzhuhsou.top/downloads";
const MAX_BYTES: u64 = 270 * 1024 * 1024;
#[cfg(windows)]
const PACKAGE: &str = "windows-x64-setup.exe";
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const PACKAGE: &str = "macos-arm64.zip";
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const PACKAGE: &str = "macos-x86_64.zip";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    hash: String,
}

fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut result = [0; 3];
    for n in &mut result {
        let part = parts.next()?;
        *n = part.parse().ok()?;
        if part != n.to_string() {
            return None;
        }
    }
    parts.next().is_none().then_some(result)
}

pub(crate) fn parse(sums: &str, current: &str) -> Result<Option<Release>> {
    let mut seen = std::collections::HashSet::new();
    let mut release = None;
    let mut found = None;
    for line in sums.lines() {
        let (hash, name) = line.split_once("  Trellis-v").context("清单格式错误")?;
        let (tag, package) = name.split_once('-').context("缺少版本")?;
        ensure!(
            version(tag).is_some() && *release.get_or_insert(tag) == tag,
            "发布版本无效或不一致"
        );
        ensure!(
            matches!(
                package,
                "windows-x64.zip"
                    | "windows-x64-setup.exe"
                    | "macos-arm64.zip"
                    | "macos-x86_64.zip"
            ) && seen.insert(package)
                && trellis_local::is_sha256(hash),
            "清单文件名或校验值无效或重复"
        );
        if package == PACKAGE {
            found = Some((tag, hash));
        }
    }
    let (tag, hash) = found.context("缺少当前平台的发布包")?;
    let latest = version(tag).context("发布版本无效")?;
    Ok(
        (latest > version(current).context("当前版本无效")?).then(|| Release {
            version: tag.to_owned(),
            hash: hash.to_ascii_lowercase(),
        }),
    )
}

fn get(url: &str, seconds: u64, redirects: u32) -> Result<ureq::Body> {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(seconds)))
        .max_redirects(redirects)
        .user_agent("Trellis-Updater")
        .build()
        .into();
    let response = agent.get(url).call()?;
    ensure!(response.status() == 200, "下载服务未返回完整文件");
    Ok(response.into_body())
}

const SITE_SUMS: &str = "https://zft.qixingzhuhsou.top/downloads/latest/SHA256SUMS.txt";
const GITHUB_SUMS: &str =
    "https://github.com/Poy-Coder/Trellis/releases/latest/download/SHA256SUMS.txt";

fn check_with(
    current: &str,
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Option<Release>> {
    let mut attempt = |url: &str| {
        let bytes = fetch(url)?;
        parse(std::str::from_utf8(&bytes)?, current)
    };
    // A valid equal or older version is authoritative, even during a rollout.
    attempt(SITE_SUMS).or_else(|_| attempt(GITHUB_SUMS))
}

pub fn check() -> Result<Option<Release>> {
    check_with(env!("CARGO_PKG_VERSION"), |url| {
        Ok(get(url, 20, 2)?
            .with_config()
            .limit(16 * 1024)
            .read_to_vec()?)
    })
}

fn verified_copy(mut from: impl Read, mut to: impl Write, hash: &str, limit: u64) -> Result<()> {
    let mut digest = Sha256::new();
    let mut size = 0;
    let mut buf = [0; 64 * 1024];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= limit, "更新包过大");
        digest.update(&buf[..n]);
        to.write_all(&buf[..n])?;
    }
    ensure!(
        size > 0 && format!("{:x}", digest.finalize()) == hash,
        "更新包校验失败"
    );
    Ok(())
}

impl Release {
    fn filename(&self) -> String {
        format!("Trellis-v{}-{PACKAGE}", self.version)
    }

    fn download(&self, path: &Path) -> Result<()> {
        let name = self.filename();
        let fetch = |url: String, redirects| -> Result<()> {
            let mut body = get(&url, 180, redirects)?;
            let file = fs::File::create_new(path)?;
            let result = verified_copy(body.as_reader(), file, &self.hash, MAX_BYTES);
            if result.is_err() {
                fs::remove_file(path)?;
            }
            result
        };
        fetch(format!("{MIRROR}/v{}/{name}", self.version), 0)
            .or_else(|_| fetch(format!("{RELEASES}/download/v{}/{name}", self.version), 4))
    }

    #[cfg(windows)]
    fn cache(&self) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("Trellis-{}.download", self.hash))
    }

    // Cache only bytes. Never execute anything from a shared download location.
    #[cfg(windows)]
    pub fn prepare(&self) -> Result<()> {
        let path = self.cache();
        if path.try_exists()? {
            ensure!(path.symlink_metadata()?.is_file(), "更新缓存异常");
            if verified_copy(
                fs::File::open(&path)?,
                std::io::sink(),
                &self.hash,
                MAX_BYTES,
            )
            .is_ok()
            {
                return Ok(());
            }
            fs::remove_file(&path)?;
        }
        self.download(&path)
    }

    #[cfg(windows)]
    fn stage(&self, path: &Path) -> Result<()> {
        let cache = self.cache();
        if !cache.try_exists()? {
            return self.download(path);
        }
        ensure!(cache.symlink_metadata()?.is_file(), "更新缓存异常");
        let result = verified_copy(
            fs::File::open(&cache)?,
            fs::File::create_new(path)?,
            &self.hash,
            MAX_BYTES,
        );
        let _ = fs::remove_file(cache);
        result
    }

    #[cfg(windows)]
    pub fn install(&self) -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let root = crate::program_dir()?;
        ensure!(
            root.join(".trellis-native.sha256").is_file(),
            "缺少发行清单"
        );
        let dir = std::env::temp_dir().join(format!("Trellis-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir)?;
        let result = (|| -> Result<()> {
            let path = dir.join(self.filename());
            self.stage(&path)?;
            // Deny writes and deletion while checking the file on disk and starting it.
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&path)?;
            verified_copy(&file, std::io::sink(), &self.hash, MAX_BYTES)?;
            let mut setup = Command::new(path)
                .arg("--update")
                .arg(&root)
                .current_dir(&dir)
                .spawn()?;
            drop(file);
            ensure!(setup.wait()?.success(), "安装器退出异常");
            Ok(())
        })();
        let _ = fs::remove_file(dir.join(self.filename()));
        let _ = fs::remove_dir(dir);
        result
    }

    #[cfg(target_os = "macos")]
    pub fn install(&self) -> Result<()> {
        let dir = std::env::home_dir()
            .context("找不到主目录")?
            .join("Downloads")
            .join(format!(
                "Trellis-v{}-{}",
                self.version,
                uuid::Uuid::new_v4()
            ));
        fs::create_dir(&dir)?;
        let path = dir.join(self.filename());
        self.download(&path).inspect_err(|_| {
            let _ = fs::remove_dir(&dir);
        })?;
        Command::new("/usr/bin/open").arg("-R").arg(path).spawn()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(v: &str) -> Vec<u8> {
        format!("{}  Trellis-v{v}-{PACKAGE}\n", "a".repeat(64)).into_bytes()
    }

    #[test]
    fn website_hit_never_requests_github() -> Result<()> {
        let release = check_with("2.0.0", |url| {
            assert_eq!(url, SITE_SUMS);
            Ok(manifest("2.0.1"))
        })?
        .unwrap();
        assert_eq!(release.version, "2.0.1");
        Ok(())
    }

    #[test]
    fn website_failure_or_invalid_response_falls_back() -> Result<()> {
        for response in [
            Err(anyhow::anyhow!("HTTP 503")),
            Err(anyhow::anyhow!("timeout")),
            Ok(vec![255]),
            Ok(manifest("02.0.1")),
            Ok(b"not a manifest".to_vec()),
        ] {
            let mut first = Some(response);
            let release = check_with("2.0.0", |url| match first.take() {
                Some(value) => {
                    assert_eq!(url, SITE_SUMS);
                    value
                }
                None => {
                    assert_eq!(url, GITHUB_SUMS);
                    Ok(manifest("2.0.1"))
                }
            })?
            .unwrap();
            assert_eq!(release.version, "2.0.1");
        }
        Ok(())
    }

    #[test]
    fn reject_invalid_hash_or_mixed_manifest_on_both_origins() {
        let line = String::from_utf8(manifest("2.0.1")).unwrap();
        for bad in [
            line[1..].to_owned(),
            format!("f{line}"),
            format!("g{}", &line[1..]),
            format!("{line}junk"),
            format!("{line}{}  Trellis-v2.0.2-windows-x64.zip", "a".repeat(64)),
        ] {
            assert!(check_with("2.0.0", |_| Ok(bad.as_bytes().to_vec())).is_err());
        }
    }

    #[test]
    fn older_or_current_release_does_not_downgrade_or_retry() -> Result<()> {
        for v in ["0.22.0", "2.0.0", "2.0.1"] {
            assert!(check_with("2.0.1", |url| {
                assert_eq!(url, SITE_SUMS);
                Ok(manifest(v))
            })?
            .is_none());
        }
        Ok(())
    }

    #[test]
    fn stable_newer_package_for_this_platform_only() {
        let line = |v: &str| format!("{}  Trellis-v{v}-{PACKAGE}\n", "A".repeat(64));
        let sums = line("0.10.0");
        let release = parse(&sums, "0.9.9").unwrap().unwrap();
        assert_eq!(release.hash, "a".repeat(64));
        assert_eq!(release.filename(), format!("Trellis-v0.10.0-{PACKAGE}"));
        assert!(parse(&sums, "0.10.0").unwrap().is_none());
        assert!(parse(&sums, "1.0.0").unwrap().is_none());
        for bad in [
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "+1.2.3",
            "1.2.3-beta",
            "../1.2.3",
            "4294967296.2.3",
        ] {
            assert!(parse(&line(bad), "0.1.0").is_err());
        }
        for bad in [
            sums.repeat(2),
            sums.replace(PACKAGE, "other.zip"),
            sums.replace('A', "z"),
        ] {
            assert!(parse(&bad, "0.1.0").is_err());
        }
    }

    #[test]
    #[cfg(windows)]
    fn cached_download_is_rechecked_when_installing() -> Result<()> {
        let bytes = uuid::Uuid::new_v4();
        let release = Release {
            version: "1.0.0".into(),
            hash: format!("{:x}", Sha256::digest(bytes.as_bytes())),
        };
        let stage = release.cache().with_extension("test");
        fs::File::create_new(release.cache())?.write_all(bytes.as_bytes())?;
        release.prepare()?;
        fs::write(release.cache(), b"changed")?;
        assert!(release.stage(&stage).is_err());
        assert!(!release.cache().exists());
        fs::remove_file(&stage)?;
        fs::File::create_new(release.cache())?.write_all(bytes.as_bytes())?;
        release.stage(&stage)?;
        assert_eq!(fs::read(&stage)?, bytes.as_bytes());
        fs::remove_file(&stage)?;
        Ok(())
    }

    #[test]
    fn rejects_corruption_truncation_and_oversize() {
        let hash = format!("{:x}", Sha256::digest(b"abc"));
        let copy = |bytes: &[u8], limit| verified_copy(bytes, Vec::new(), &hash, limit);
        assert!(copy(b"abc", 3).is_ok());
        assert!(copy(b"abc", 2).is_err());
        assert!(copy(b"ab", 3).is_err());
        assert!(copy(b"abd", 3).is_err());
    }

    #[test]
    #[ignore = "downloads public release files without executing them"]
    fn live_release() -> Result<()> {
        let mut body = get(SITE_SUMS, 20, 2)?;
        let sums = body.with_config().limit(16 * 1024).read_to_string()?;
        let release = parse(&sums, "0.0.0")?.unwrap();
        let mut package = get(
            &format!("{MIRROR}/v{}/{}", release.version, release.filename()),
            180,
            0,
        )?;
        verified_copy(
            package.as_reader(),
            std::io::sink(),
            &release.hash,
            MAX_BYTES,
        )
    }
}
