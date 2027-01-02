//! Independent of the desktop dispatcher so slow networks never block a Hub command.
use super::*;
use crate::update::{self, Release};
use std::thread::JoinHandle;

enum Outcome {
    Checked(Option<Release>),
    #[cfg(windows)]
    Prepared,
    Downloaded,
}

#[cfg(all(test, windows))]
#[test]
fn automatic_check_prepares_but_never_launches_the_installer() -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write};
    let bytes = uuid::Uuid::new_v4();
    let hash = format!("{:x}", Sha256::digest(bytes.as_bytes()));
    let cache = std::env::temp_dir().join(format!("Trellis-{hash}.download"));
    fs::File::create_new(&cache)?.write_all(bytes.as_bytes())?;
    let sums = format!("{hash}  Trellis-v1.2.3-windows-x64-setup.exe");
    let mut updates = Updates {
        automatic: true,
        packaged: true,
        ..Default::default()
    };
    updates.start("", move || {
        update::parse(&sums, "1.2.2").map(Outcome::Checked)
    });
    let mut messages = messages::Messages::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while updates.job.is_some() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
        updates.tick(&mut messages);
    }
    assert!(updates.available() && updates.ready);
    assert_eq!(fs::read(&cache)?, bytes.as_bytes());
    fs::remove_file(cache)?;
    Ok(())
}

#[derive(Default)]
pub(super) struct Updates {
    pub open: bool,
    pub automatic: bool,
    packaged: bool,
    ready: bool,
    next: Option<Instant>,
    job: Option<JoinHandle<Result<Outcome>>>,
    release: Option<Release>,
    status: &'static str,
}

fn can_upgrade(app: &App) -> bool {
    if app.demo || app.port != 17873 {
        return false;
    }
    let Ok(root) = crate::root() else {
        return false;
    };
    if crate::data_dir(&root).ok().as_ref() != Some(&app.dir) {
        return false;
    }
    #[cfg(windows)]
    return crate::program_dir().is_ok_and(|p| p.join(".trellis-native.sha256").is_file());
    #[cfg(target_os = "macos")]
    return root.ends_with("Trellis.app/Contents/MacOS");
}

impl Updates {
    pub fn new(app: &App) -> Self {
        let packaged = can_upgrade(app);
        let automatic = packaged
            && crate::local::automatic_updates(&app.local.lock().unwrap()).unwrap_or(false);
        Self {
            packaged,
            automatic,
            next: Some(Instant::now() + Duration::from_secs(15)),
            ..Default::default()
        }
    }

    pub fn available(&self) -> bool {
        self.release.is_some()
    }

    fn start(
        &mut self,
        status: &'static str,
        work: impl FnOnce() -> Result<Outcome> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        self.status = status;
        match std::thread::Builder::new()
            .name("desktop-update".into())
            .spawn(work)
        {
            Ok(worker) => self.job = Some(worker),
            Err(_) => self.status = "无法启动更新任务，请稍后重试。",
        }
    }

    fn check(&mut self) {
        self.next = Some(Instant::now() + Duration::from_secs(24 * 3600));
        self.start("正在检查更新…", || {
            update::check().map(Outcome::Checked)
        });
    }

    pub fn tick(&mut self, messages: &mut messages::Messages) {
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            let result = self.job.take().unwrap().join();
            match result {
                Ok(Ok(Outcome::Checked(release))) => {
                    self.ready = false;
                    if let Some(new) = &release {
                        if !self.open
                            && self.release.as_ref().map(|r| &r.version) != Some(&new.version)
                        {
                            messages.info(format!(
                                "Trellis v{} 已发布，可在「设置与记录」中更新",
                                new.version
                            ));
                        }
                        self.status = "";
                        #[cfg(windows)]
                        if self.automatic {
                            let package = new.clone();
                            self.start("正在后台下载并校验更新包…", move || {
                                package.prepare()?;
                                Ok(Outcome::Prepared)
                            });
                        }
                    } else {
                        self.status = "已是最新版本";
                    }
                    self.release = release;
                }
                #[cfg(windows)]
                Ok(Ok(Outcome::Prepared)) => {
                    self.ready = true;
                    self.status = "更新包已下载，SHA-256 校验通过。";
                }
                Ok(Ok(Outcome::Downloaded)) => {
                    self.ready = false;
                    #[cfg(windows)]
                    {
                        self.status = "已取消安装，当前版本未变。";
                    }
                    #[cfg(target_os = "macos")]
                    {
                        self.status = "已校验并保存到「下载」。请退出工作台和 Hub 后替换应用。";
                    }
                }
                _ => {
                    self.ready = false;
                    self.status = if self.available() {
                        "更新未完成，请检查网络和磁盘空间后重试，或到官网手动下载。"
                    } else {
                        "暂时无法核对官网或 GitHub 发布清单，请检查网络后重试。"
                    };
                }
            }
        }
        if self.automatic
            && self.job.is_none()
            && self.next.is_some_and(|at| Instant::now() >= at)
            && !self.open
        {
            self.check();
        }
    }

    pub fn draw(&mut self, ctx: &egui::Context, busy: bool, send: &mut Option<Action>) {
        let mut close = false;
        let response = modal(ctx, "desktop-update").show(ctx, |ui| {
            ui.set_width(410.);
            close = dialog_header(ui, "Trellis 更新", Mark::Symbol(Glyph::Refresh));
            ui.label(format!("当前版本  v{}", env!("CARGO_PKG_VERSION")));
            if let Some(release) = &self.release {
                ui.label(strong(ui, &format!("发现新版本  v{}", release.version), 16.));
                if self.packaged {
                    #[cfg(windows)]
                    ui.label("请先保存工作。只有在安装器中确认后，才会退出工作台和 Hub，备份数据并重启工作台。");
                    #[cfg(target_os = "macos")]
                    ui.label("校验通过后会在 Finder 中显示 ZIP。请退出工作台和 Hub，备份数据后替换应用。");
                }
            }
            if !self.status.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    if self.job.is_some() { ui.spinner(); }
                    ui.label(self.status);
                });
            }
            ui.add_space(8.);
            if self.packaged {
                let mut auto = self.automatic;
                let label = if cfg!(windows) {
                    "自动检查并下载更新，安装前询问"
                } else {
                    "自动检查更新"
                };
                if ui.add_enabled(!busy, egui::Checkbox::new(&mut auto, label))
                    .on_hover_text("启动后检查，持续运行时每天检查一次。关闭后，已开始的下载可能继续。")
                    .changed() {
                    *send = Some(("automatic-updates", json!({"enabled":auto})));
                }
            } else {
                ui.weak("源码版或自定义启动参数仅支持手动检查，请按原方式升级。");
            }
            ui.weak("优先从官网查版和下载，失败时转到 GitHub。安装前核对 SHA-256。不会发送工作记录。");
            if ui.link("前往 Trellis 官网").clicked() {
                const SITE: &str = "https://zft.qixingzhuhsou.top/";
                #[cfg(windows)]
                let opened = crate::navigate::shell_open(SITE).is_ok();
                #[cfg(target_os = "macos")]
                let opened = std::process::Command::new("/usr/bin/open").arg(SITE).spawn().is_ok();
                if !opened {
                    self.status = "请在浏览器中打开 https://zft.qixingzhuhsou.top/";
                }
            }
            let package = self.release.as_ref().filter(|_| self.packaged);
            let label = if self.ready {
                "安装更新"
            } else if package.is_some() {
                "下载更新"
            } else {
                "检查更新"
            };
            let (cancel, start) = dialog_footer(ui, "关闭", self.job.is_none().then_some(label), false);
            close |= cancel;
            if start {
                if let Some(release) = package.cloned() {
                    let status = if self.ready {
                        "正在核验安装包，请在安装器中确认…"
                    } else {
                        "正在下载并校验更新包…"
                    };
                    self.start(status, move || {
                        release.install()?;
                        Ok(Outcome::Downloaded)
                    });
                } else {
                    self.check();
                }
            }
        });
        if close || response.should_close() {
            self.open = false;
        }
    }
}
