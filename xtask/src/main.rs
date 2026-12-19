//! Build the native edition from Cargo's actual artifacts, including cross-target builds.
//! The same executable, with two length-delimited payloads appended, is the installer.
mod install;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MARK: &[u8] = b"TRELLIS-NATIVE-01";
const NAMES: [&str; 2] = ["TrellisNative.exe", "hubd.exe"];

fn bundle(mut stub: Vec<u8>, programs: [&[u8]; 2]) -> Vec<u8> {
    for p in programs {
        stub.extend_from_slice(p)
    }
    for p in programs {
        stub.extend_from_slice(&(p.len() as u64).to_le_bytes());
        stub.extend_from_slice(&Sha256::digest(p));
    }
    stub.extend_from_slice(MARK);
    stub
}
fn unpack(bytes: &[u8]) -> Result<[&[u8]; 2]> {
    let body = bytes.strip_suffix(MARK).context("安装包不完整")?;
    let (mut data, meta) = body
        .split_at_checked(body.len().checked_sub(80).context("缺少校验表")?)
        .context("校验表无效")?;
    let mut parts = [&[][..]; 2];
    for (i, entry) in meta.chunks_exact(40).enumerate().rev() {
        let len = usize::try_from(u64::from_le_bytes(entry[..8].try_into()?))?;
        ensure!(len > 0, "程序为空");
        (data, parts[i]) = data.split_at(data.len().checked_sub(len).context("安装包被截断")?);
        ensure!(
            Sha256::digest(parts[i])[..] == entry[8..],
            "{} 校验失败",
            NAMES[i]
        );
    }
    Ok(parts)
}
fn fresh(path: &Path, data: &[u8]) -> Result<()> {
    let mut f = fs::File::create_new(path)?;
    f.write_all(data)?;
    f.sync_all()?;
    ensure!(fs::read(path)? == data, "写入校验失败");
    Ok(())
}
fn install(bytes: &[u8], dest: &Path) -> Result<()> {
    let programs = unpack(bytes)?;
    let dest = std::path::absolute(dest)?;
    let parent = dest.parent().context("需要新目录")?;
    ensure!(
        !dest.try_exists()?,
        "该目录已存在，请指定新目录。保留原有程序与数据。"
    );
    let stage = parent.join(format!(".trellis-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| -> Result<()> {
        for (name, data) in NAMES.into_iter().zip(programs) {
            fresh(&stage.join(name), data)?
        }
        fresh(&stage.join(install::RECEIPT), &install::receipt(programs))?;
        ensure!(!dest.try_exists()?, "目标目录已存在");
        fs::rename(&stage, &dest)?;
        Ok(())
    })();
    if result.is_err() {
        for name in NAMES.into_iter().chain([install::RECEIPT]) {
            let _ = fs::remove_file(stage.join(name));
        }
        let _ = fs::remove_dir(stage);
    }
    result
}
fn cargo(action: &str, package: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO"));
    cmd.current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())
        .args([action, "--locked", "--release", "-p", package]);
    if package == "trellis" {
        cmd.args(["--no-default-features", "--features", "native"]);
    }
    cmd
}
fn build(name: &str) -> Result<PathBuf> {
    let out = cargo("build", name)
        .arg("--message-format=json-render-diagnostics")
        .stderr(Stdio::inherit())
        .output()?;
    ensure!(out.status.success(), "{name} 编译失败");
    for line in out.stdout.split(|c| *c == b'\n') {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if v["reason"] == "compiler-artifact" && v["target"]["name"] == name {
            if let Some(path) = v["executable"].as_str() {
                return Ok(path.into());
            }
        }
    }
    bail!("找不到 {name} 程序")
}
fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let op = args.next().unwrap_or_default();
    let dest = args.next().map(PathBuf::from);
    ensure!(args.next().is_none(), "参数过多");
    let exe = env::current_exe()?;
    let bytes = fs::read(&exe)?;
    if bytes.ends_with(MARK) {
        if let Some(path) = dest {
            let mode = op.to_str().context("请指定安装操作")?;
            install::change(&path, mode, &bytes)?;
            println!("操作完成，用户数据保留在原目录。");
            return Ok(());
        }
        ensure!(
            !op.is_empty(),
            "安装时提供新目录。已有原生版可使用 --upgrade、--rollback 或 --uninstall 加安装目录。"
        );
        install(&bytes, Path::new(&op))?;
        println!("安装成功。运行 TrellisNative.exe 即可打开原生版。");
        return Ok(());
    }
    match op.to_str() {
        Some("test") => {
            for name in ["xtask", "trellis", "hubd"] {
                ensure!(cargo("test", name).status()?.success(), "{name} 回归失败");
            }
            let hub = build("hubd")?;
            ensure!(
                cargo("test", "trellis")
                    .env("TRELLIS_TEST_HUBD", hub)
                    .args(["native_demo_smoke", "--", "--ignored", "--nocapture"])
                    .status()?
                    .success(),
                "演示工作区回归失败"
            );
        }
        Some("dist" | "build") => {
            ensure!(
                cfg!(any(windows, target_os = "macos")),
                "仅支持 Windows 与 macOS"
            );
            let desk = build("trellis")?;
            let hub = build("hubd")?;
            if op == "dist" {
                let dest = dest.context("请指定新的输出目录")?;
                #[cfg(target_os = "macos")]
                {
                    return mac_bundle(&dest, &desk, &hub);
                }
                #[cfg(windows)]
                {
                    let archive = bundle(bytes, [&fs::read(desk)?, &fs::read(hub)?]);
                    let setup = dest.join("TrellisNativeSetup.exe");
                    fs::create_dir(&dest)?;
                    fresh(&setup, &archive)?;
                    install(&archive, &dest.join("portable"))?;
                    println!("{}  {:x}", setup.display(), Sha256::digest(&archive));
                }
            } else {
                println!("{}", desk.display());
            }
        }
        _ => bail!("cargo run -p xtask --release -- build | test | dist <新目录>"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn install_once_and_preserve_existing_files() -> Result<()> {
        let dir = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let bytes = bundle(vec![1], [b"desktop", b"hub"]);
        install(&bytes, &dir)?;
        assert_eq!(fs::read(dir.join(NAMES[0]))?, b"desktop");
        assert_eq!(fs::read(dir.join(NAMES[1]))?, b"hub");
        assert!(install(&bundle(vec![], [b"other", b"other"]), &dir).is_err());
        assert_eq!(fs::read(dir.join(NAMES[1]))?, b"hub");
        for name in NAMES.into_iter().chain([install::RECEIPT]) {
            fs::remove_file(dir.join(name))?
        }
        fs::remove_dir(dir)?;
        Ok(())
    }
    #[test]
    fn reject_truncation_corruption_and_bogus_lengths() {
        let mut b = bundle(vec![], [b"desk", b"hub"]);
        for i in 0..b.len() {
            assert!(unpack(&b[..i]).is_err());
        }
        b[0] ^= 1;
        assert!(unpack(&b).is_err());
        b[7..15].fill(255);
        assert!(unpack(&b).is_err());
    }
}

#[cfg(target_os = "macos")]
fn mac_bundle(dest: &Path, desk: &Path, hub: &Path) -> Result<()> {
    fs::create_dir(dest)?;
    let app = dest.join("Trellis Native.app");
    let contents = app.join("Contents");
    let programs = contents.join("MacOS");
    fs::create_dir_all(&programs)?;
    fs::copy(desk, programs.join("TrellisNative"))?;
    fs::copy(hub, programs.join("hubd"))?;
    let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.trellis.native</string>
<key>CFBundleName</key><string>Trellis Native</string>
<key>CFBundleExecutable</key><string>TrellisNative</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>"#;
    fresh(&contents.join("Info.plist"), plist.as_bytes())?;
    for path in [programs.join("hubd"), app] {
        ensure!(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(path)
                .status()?
                .success(),
            "本地签名失败"
        );
    }
    Ok(())
}
