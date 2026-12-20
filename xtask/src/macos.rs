//! Native app layout, platform signing and a smoke run of the signed bundle.
use super::*;
use std::{
    net::{TcpListener, TcpStream},
    process::Child,
    thread::sleep,
    time::{Duration, Instant},
};

fn check(command: &mut Command) -> Result<()> {
    ensure!(command.status()?.success(), "工具执行失败 {command:?}");
    Ok(())
}

struct Fixture(Child);
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn wait_until(mut ready: impl FnMut() -> Result<bool>) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(30);
    while !ready()? {
        ensure!(Instant::now() < end, "等待演示应用超时");
        sleep(Duration::from_millis(150));
    }
    Ok(())
}
fn smoke(programs: &Path, temp: &Path) -> Result<()> {
    let address = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?;
    let home = temp.join("demo-home");
    let data = home.join("Library/Application Support/Trellis/data");
    fs::create_dir_all(&data)?;
    let launch = |name: &str| {
        let mut cmd = Command::new(programs.join(name));
        cmd.env("HOME", &home)
            .current_dir(&home)
            .env("TRELLIS_CREDENTIAL_SERVICE", "trellis.demo.smoke")
            .args(["--demo", "--port", &address.port().to_string()]);
        cmd
    };
    let mut hub = Fixture(launch("hubd").arg("--data-dir").arg(&data).spawn()?);
    wait_until(|| {
        ensure!(hub.0.try_wait()?.is_none(), "已打包的 Hub 意外退出");
        Ok(data.join("demo.db").is_file()
            && TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok())
    })?;
    let mut desktop = Fixture(launch("Trellis").spawn()?);
    wait_until(|| {
        ensure!(desktop.0.try_wait()?.is_none(), "已打包的原生窗口意外退出");
        Ok(data.join("desk-demo.db").is_file())
    })?;
    sleep(Duration::from_secs(4));
    let mut second = Fixture(launch("Trellis").spawn()?);
    wait_until(|| {
        if let Some(status) = second.0.try_wait()? {
            ensure!(status.success(), "第二次启动失败");
            Ok(true)
        } else {
            Ok(false)
        }
    })?;
    wait_until(|| Ok(fs::metadata(data.parent().unwrap().join("desktop.lock"))?.len() == 0))?;
    ensure!(
        desktop.0.try_wait()?.is_none() && hub.0.try_wait()?.is_none(),
        "未能唤回已运行的窗口"
    );
    println!("PASS packaged native window, paired Hub and single instance");
    Ok(())
}
pub(super) fn package(
    dest: &Path,
    desk: &Path,
    hub: &Path,
    license: &str,
    notices: &str,
) -> Result<()> {
    let arch = match TARGET {
        "aarch64-apple-darwin" => "arm64",
        "x86_64-apple-darwin" => "x86_64",
        _ => bail!("未支持的 Mac 架构"),
    };
    let stage = dest
        .canonicalize()?
        .join(format!("package-{}", uuid::Uuid::new_v4()));
    let app = stage.join("Trellis.app");
    let contents = app.join("Contents");
    let programs = contents.join("MacOS");
    let res = contents.join("Resources");
    fs::create_dir_all(&programs)?;
    fs::create_dir_all(&res)?;
    for (src, name) in [(desk, "Trellis"), (hub, "hubd")] {
        let exe = programs.join(name);
        fs::copy(src, &exe)?;
        check(Command::new("lipo").arg(&exe).args(["-verify_arch", arch]))?;
        let info = Command::new("otool").arg("-L").arg(&exe).output()?;
        let list = String::from_utf8(info.stdout)?;
        ensure!(
            info.status.success()
                && list.contains("/usr/lib/libsqlite3")
                && !list.contains("WebKit.framework")
                && !list.contains("/opt/homebrew/"),
            "意外的系统依赖 {list}"
        );
    }
    let plist = contents.join("Info.plist");
    fresh(
        &plist,
        include_str!("../Info.plist.in")
            .replace("@VERSION@", VERSION)
            .as_bytes(),
    )?;
    check(Command::new("plutil").arg("-lint").arg(&plist))?;
    fs::copy(
        root().join("crates/desk/Trellis.icns"),
        res.join("Trellis.icns"),
    )?;
    fresh(&res.join("LICENSE"), license.as_bytes())?;
    fresh(&res.join(xtask::NOTICES), notices.as_bytes())?;
    check(
        Command::new("/usr/bin/codesign")
            .args([
                "--force",
                "--sign",
                "-",
                "--identifier",
                "io.github.poy-coder.trellis.hubd",
            ])
            .arg(programs.join("hubd")),
    )?;
    check(
        Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(&app),
    )?;
    check(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict", "--verbose=2"])
            .arg(&app),
    )?;
    if env::var_os("TRELLIS_TEST_BUNDLE").is_some() {
        smoke(&programs, &stage)?;
    }
    let filename = format!("Trellis-v{VERSION}-macos-{arch}.zip");
    let archive = stage.join(&filename);
    check(
        Command::new("/usr/bin/ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(&app)
            .arg(&archive),
    )?;
    let output = dest.join(filename);
    fs::rename(archive, &output)?;
    checksum(&output)
}
