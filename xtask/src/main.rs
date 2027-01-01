//! Build from Cargo's actual artifacts. No external UI build or runtime.
#[cfg(target_os = "macos")]
mod macos;
mod notices;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use xtask::{fresh, TARGET, VERSION};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}
fn cargo(action: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO"));
    cmd.current_dir(root())
        .args([action, "--locked", "--release"]);
    cmd
}
// Cargo embeds source paths in panic locations, including dependency paths
// under the user's home directory. Scope remapping to distributable binaries.
fn remap_flags(mut flags: Vec<String>, roots: &[(PathBuf, &str)]) -> String {
    for (path, label) in roots {
        if !path.is_absolute() || path.parent().is_none() {
            continue;
        }
        let prefix = format!("--remap-path-prefix={}=", path.display());
        if !flags.iter().any(|arg| arg.starts_with(&prefix)) {
            flags.push(format!("{prefix}{label}"));
        }
    }
    flags.join("\x1f")
}

fn distribution_flags() -> String {
    let flags = if let Ok(encoded) = env::var("CARGO_ENCODED_RUSTFLAGS") {
        encoded
            .split('\x1f')
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        env::var("RUSTFLAGS")
            .unwrap_or_default()
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect()
    };
    let mut paths = Vec::new();
    if let Some(home) = env::home_dir() {
        paths.push((home, "/build/home"));
    }
    paths.push((root().to_owned(), "/build/trellis"));
    for (variable, label) in [
        ("CARGO_TARGET_DIR", "/build/target"),
        ("CARGO_HOME", "/build/cargo"),
        ("RUSTUP_HOME", "/build/rustup"),
    ] {
        if let Some(path) = env::var_os(variable).map(PathBuf::from) {
            if !paths.iter().any(|(parent, _)| path.starts_with(parent)) {
                paths.push((path, label));
            }
        }
    }
    remap_flags(flags, &paths)
}

#[test]
fn packaging_preserves_existing_flags_and_paths_with_spaces() {
    let home = env::temp_dir().join("user home");
    let checkout = env::temp_dir().join("项目 源码");
    let old = format!("--remap-path-prefix={}=/custom/home", home.display());
    let output = remap_flags(
        vec!["-Copt-level=3".into(), old.clone()],
        &[(home, "/build/home"), (checkout.clone(), "/build/trellis")],
    );
    let new = format!("--remap-path-prefix={}=/build/trellis", checkout.display());
    assert_eq!(
        output.split('\x1f').collect::<Vec<_>>(),
        ["-Copt-level=3", &old, &new]
    );
}

fn build(name: &str, dist: bool) -> Result<PathBuf> {
    let package = if name == "trellis-setup" {
        "xtask"
    } else {
        name
    };
    let mut build = cargo("build");
    if dist {
        build.env("CARGO_ENCODED_RUSTFLAGS", distribution_flags());
    }
    let output = build
        .args([
            "-p",
            package,
            "--bin",
            name,
            "--message-format=json-render-diagnostics",
        ])
        .stderr(Stdio::inherit())
        .output()?;
    ensure!(output.status.success(), "{name} 编译失败");
    for line in output.stdout.split(|c| *c == b'\n') {
        if let Ok(v) = serde_json::from_slice::<Value>(line) {
            if v["reason"] == "compiler-artifact" && v["target"]["name"] == name {
                if let Some(path) = v["executable"].as_str() {
                    return Ok(path.into());
                }
            }
        }
    }
    bail!("找不到 {name} 程序")
}
fn test() -> Result<()> {
    ensure!(cargo("test").status()?.success(), "回归测试失败");
    let hub = build("hubd", false)?;
    ensure!(
        cargo("test")
            .env("TRELLIS_TEST_HUBD", hub)
            .args([
                "-p",
                "trellis",
                "native_demo_smoke",
                "--",
                "--ignored",
                "--nocapture"
            ])
            .status()?
            .success(),
        "原生演示工作区测试失败"
    );
    Ok(())
}
fn checksum(path: &Path) -> Result<()> {
    println!("{:x}  {}", Sha256::digest(fs::read(path)?), path.display());
    Ok(())
}
fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let op = args.next().unwrap_or_default();
    let dest = args.next().map(PathBuf::from);
    ensure!(args.next().is_none(), "参数过多");
    match op.to_str(){
        Some("test") if dest.is_none()=>test(),
        Some("notices")=>{
            let target=dest.as_ref().and_then(|p|p.to_str()).unwrap_or(TARGET);
            let count=notices::generate(target)?.len();
            println!("{target} · {count} bytes");
            Ok(())
        }
        Some("build"|"dist")=>{
            let desk=build("trellis",op=="dist")?;
            let hub=build("hubd",op=="dist")?;
            if op=="build" {
                if let Some(folder)=dest {
                    fs::create_dir_all(&folder)?;
                    for (path,name) in [(desk,"Trellis"),(hub,"hubd")]{
                        let to=folder.join(format!("{name}{}",env::consts::EXE_SUFFIX));
                        ensure!(!to.is_symlink(),"目标不能为链接");
                        fs::copy(path,to)?;
                    }
                }else{println!("{}",desk.display());}
                return Ok(())
            }
            let folder=dest.context("请指定输出目录")?;
            fs::create_dir_all(&folder)?;
            let license=fs::read_to_string(root().join("LICENSE"))?.replace("\r\n","\n");
            let third_party=notices::generate(TARGET)?;
            #[cfg(windows)]
            {
                ensure!(TARGET.starts_with("x86_64-pc-windows-"), "发行包要求 Windows x64");
                let intro=include_str!("../../scripts/windows/START-HERE.txt").replace("@VERSION@",VERSION).replace("\r\n","\n");
                let stub=fs::read(build("trellis-setup",true)?)?;
                let zip=xtask::portable([&fs::read(desk)?,&fs::read(hub)?,license.as_bytes(),third_party.as_bytes(),intro.as_bytes()])?;
                let installer=xtask::bundle(stub,&zip);
                ensure!(xtask::payload(&installer)?==zip,"安装内容不一致");
                let bin=folder.join("bin");
                let archive=folder.join(format!("{}.zip",xtask::basename()));
                let setup=folder.join(format!("{}-setup.exe",xtask::basename()));
                xtask::install(&zip,&bin)?;
                fresh(&archive,&zip)?;
                fresh(&setup,&installer)?;
                ensure!(Command::new(&setup).arg("--verify").status()?.success(),"安装器自检失败");
                checksum(&archive)?;
                checksum(&setup)?;
            }
            #[cfg(target_os="macos")]
            macos::package(&folder,&desk,&hub,&license,&third_party)?;
            Ok(())
        }
        _=>bail!("cargo run --release --locked -p xtask -- build [目录] | test | dist <输出目录> | notices [target]"),
    }
}
