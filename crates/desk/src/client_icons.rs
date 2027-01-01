//! Read shortcut metadata only. No ShellExecute, Resolve, shell or client invocation.
use anyhow::{ensure, Context, Result};
use std::path::{Path, PathBuf};
use trellis_local::{radar::Rule, storage};

pub struct Icon {
    pub name: String,
    aliases: Vec<String>,
    target: PathBuf,
    work: Option<PathBuf>,
    args: Vec<String>,
}

fn matches_name(name: &str, rule: &Rule) -> bool {
    rule.binaries
        .iter()
        .chain([&rule.name, &rule.id])
        .any(|n| name.eq_ignore_ascii_case(n))
        || rule.id == "doubao"
            && ["DoubaoWork", "Doubao Work", "豆包"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n))
}

impl Icon {
    pub fn matches(&self, rule: &Rule) -> bool {
        matches_name(&self.name, rule) || self.aliases.iter().any(|a| matches_name(a, rule))
    }
    pub fn locations(&self) -> Vec<(PathBuf, &'static str)> {
        let Some(dir) = self.target.parent() else {
            return vec![];
        };
        let work = self.work.as_deref().unwrap_or(dir);
        let mut paths = vec![];
        for (i, arg) in self.args.iter().enumerate() {
            let (flag, value) = arg.split_once('=').map_or(
                (arg.as_str(), self.args.get(i + 1).map(String::as_str)),
                |(k, v)| (k, Some(v)),
            );
            if matches!(flag, "--user-data-dir" | "--data-dir") {
                if let Some(value) = value.filter(|s| !s.is_empty() && !s.starts_with('-')) {
                    paths.push((work.join(value), "快捷方式参数"))
                }
            }
        }
        for base in std::iter::once(dir).chain(self.work.as_deref().filter(|p| *p != dir)) {
            for sub in ["data", "Data", "User Data", ".sessions", "portable/data"] {
                paths.push((base.join(sub), "便携版目录"));
            }
        }
        paths
    }
}

#[cfg(windows)]
pub fn parse(path: &Path) -> Result<Icon> {
    use trellis_windows_shell::{buffer_path, Com};
    use windows::{
        core::{Interface, HSTRING},
        Win32::{
            Foundation::{LocalFree, HLOCAL},
            System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ},
            UI::Shell::{CommandLineToArgvW, IShellLinkW, ShellLink, SLGP_RAWPATH},
        },
    };
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk")),
        "请拖入 .lnk 快捷方式或真实数据文件夹"
    );
    storage::local_disk(path)?;
    let file = storage::open_regular(path)?;
    ensure!(file.metadata()?.len() <= 1024 * 1024, "快捷方式过大");
    let _com = Com::enter()?;
    // Load with read-only access and ask only for the stored, unresolved target.
    // argv is owned by LocalFree; copy strings before releasing it.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let persist: IPersistFile = link.cast()?;
        persist.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
        let mut buf = vec![0; 32768];
        link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        let target = buffer_path(&buf);
        storage::local_disk(&target)?;
        ensure!(
            target
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe")),
            "请选择指向客户端程序的快捷方式"
        );
        let name = target
            .file_stem()
            .context("缺少程序名")?
            .to_string_lossy()
            .into_owned();
        buf.fill(0);
        link.GetWorkingDirectory(&mut buf)?;
        let work = buffer_path(&buf);
        let work = (!work.as_os_str().is_empty()).then_some(work);
        if let Some(p) = &work {
            storage::local_disk(p)?
        }
        buf.fill(0);
        link.GetArguments(&mut buf)?;
        let command = HSTRING::from(format!("client {}", buffer_path(&buf).display()));
        let mut count = 0;
        let argv = CommandLineToArgvW(&command, &mut count);
        ensure!(!argv.is_null(), "快捷方式参数无效");
        let args = std::slice::from_raw_parts(argv, count as usize)
            .iter()
            .skip(1)
            .take(256)
            .map(|s| s.to_string())
            .collect::<std::result::Result<Vec<_>, _>>();
        let _ = LocalFree(Some(HLOCAL(argv.cast())));
        Ok(Icon {
            name,
            target,
            work,
            aliases: vec![],
            args: args?,
        })
    }
}

#[cfg(windows)]
pub fn known(rules: &[Rule]) -> Vec<Icon> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_PublicDesktop,
            SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY,
        },
    };
    // Redirected known folders can be network shares. Ask for the string
    // without verifying it, then reject non-local paths before enumeration.
    let folders = [
        FOLDERID_Desktop,
        FOLDERID_Programs,
        FOLDERID_PublicDesktop,
        FOLDERID_CommonPrograms,
    ]
    .into_iter()
    .filter_map(|id| unsafe {
        let raw = SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.as_ptr().cast()));
        storage::local_disk(&path).is_ok().then_some(path)
    });
    let known = |p: &Path| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| rules.iter().any(|r| matches_name(s, r)))
    };
    let mut files = vec![];
    for folder in folders {
        if folder.file_name().is_none() {
            continue;
        }
        for e in storage::entries(&folder, 384, &mut 0) {
            if !known(&e.path()) {
                continue;
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                files.extend(
                    storage::entries(&e.path(), 48, &mut 0)
                        .into_iter()
                        .map(|e| e.path())
                        .filter(|p| known(p)),
                );
            } else {
                files.push(e.path())
            }
        }
    }
    files
        .iter()
        .take(64)
        .filter_map(|p| parse(p).ok())
        .filter(|i| rules.iter().any(|r| i.matches(r)))
        .collect()
}

#[cfg(target_os = "macos")]
pub fn known(_: &[Rule]) -> Vec<Icon> {
    vec![]
}

#[cfg(target_os = "macos")]
pub fn parse(path: &Path) -> Result<Icon> {
    use objc2::{runtime::AnyObject, ClassType};
    use objc2_foundation::{
        NSMutableDictionary, NSString, NSURLBookmarkResolutionOptions as Options, NSURL,
    };
    let app = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"));
    // Only Foundation data APIs. Never mount a volume, display a resolver UI or load bundle code.
    unsafe {
        let target = if app(path) && storage::directory(path).unwrap_or(false) {
            path.to_owned()
        } else {
            storage::open_regular(path)?;
            let url =
                NSURL::fileURLWithPath(&NSString::from_str(path.to_str().context("路径无效")?));
            let resolved = NSURL::URLByResolvingAliasFileAtURL_options_error(
                &url,
                Options::NSURLBookmarkResolutionWithoutUI
                    | Options::NSURLBookmarkResolutionWithoutMounting
                    | Options::NSURLBookmarkResolutionWithoutImplicitStartAccessing,
            )
            .map_err(|_| anyhow::anyhow!("请拖入应用、Finder 替身或真实数据文件夹"))?;
            ensure!(
                resolved.isFileURL()
                    && resolved
                        .host()
                        .is_none_or(|h| h.is_empty() || h.to_string() == "localhost"),
                "只支持本机替身"
            );
            PathBuf::from(resolved.path().context("替身没有目标")?.to_string())
        };
        ensure!(
            app(&target) && storage::directory(&target)?,
            "请直接拖入该软件的数据文件夹"
        );
        let plist = target.join("Contents/Info.plist");
        ensure!(
            storage::open_regular(&plist)?.metadata()?.len() <= 2 * 1024 * 1024,
            "应用信息过大"
        );
        let info = NSMutableDictionary::<NSString, AnyObject>::dictionaryWithContentsOfFile(
            &NSString::from_str(plist.to_str().context("路径无效")?),
        )
        .context("无法读取应用信息")?;
        let mut aliases = vec![];
        for key in [
            "CFBundleName",
            "CFBundleDisplayName",
            "CFBundleExecutable",
            "CFBundleIdentifier",
        ] {
            if let Some(v) = info.objectForKey(&NSString::from_str(key)) {
                let is_string: bool = objc2::msg_send![&*v,isKindOfClass:NSString::class()];
                if is_string {
                    let s = (&*(&*v as *const AnyObject as *const NSString)).to_string();
                    aliases.push(s.rsplit('.').next().unwrap_or(&s).to_string());
                }
            }
        }
        let name = target
            .file_stem()
            .context("无效应用名称")?
            .to_string_lossy()
            .into_owned();
        Ok(Icon {
            name,
            target,
            aliases,
            work: None,
            args: vec![],
        })
    }
}
