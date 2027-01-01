//! Local volume and path checks for artifact discovery.
#[cfg(target_os = "macos")]
use anyhow::{bail, ensure, Context, Result};
#[cfg(target_os = "macos")]
use std::{
    fs,
    path::{Path, PathBuf},
};
pub(crate) fn private(s: &str) -> bool {
    let l = s.to_lowercase();
    l.starts_with(".env")
        || l == ".ssh"
        || l == ".aws"
        || l == ".gnupg"
        || l == "keychains"
        || l == "id_rsa"
        || l == "id_ed25519"
        || [
            "secret",
            "password",
            "passwd",
            "api_key",
            "apikey",
            "api-key",
            "credential",
            "token",
            "cookie",
            "login data",
            "vault",
            "auth.json",
            "auth.db",
            "oauth",
            "private key",
            "密钥",
            "密码",
            "凭据",
        ]
        .iter()
        .any(|k| l.contains(k))
        || [
            ".pem",
            ".p12",
            ".pfx",
            ".key",
            ".kdbx",
            ".keychain",
            ".keychain-db",
        ]
        .iter()
        .any(|ext| l.ends_with(ext))
}
#[cfg(target_os = "macos")]
fn acceptable_name(s: &str) -> bool {
    !private(s) && !s.chars().any(char::is_control)
}
#[cfg(target_os = "macos")]
fn reparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        // Darwin sys/stat.h, including not-yet-downloaded File Provider items.
        const SF_DATALESS: u32 = 0x4000_0000;
        meta.file_type().is_symlink() || meta.st_flags() & SF_DATALESS != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        meta.file_type().is_symlink()
    }
}

#[cfg(target_os = "macos")]
fn local_volume(path: &Path) -> bool {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut stats = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: name is NUL-terminated and the output buffer is only read
    // when statfs reports that the entire structure has been initialized.
    unsafe {
        libc::statfs(name.as_ptr(), stats.as_mut_ptr()) == 0
            && stats.assume_init().f_flags & libc::MNT_LOCAL as u32 != 0
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn local(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "请选择本机绝对路径");
    #[cfg(target_os = "macos")]
    ensure!(
        !path.as_os_str().as_encoded_bytes().starts_with(b"//")
            && !["/Network", "/net", "/dev"]
                .iter()
                .any(|p| path.starts_with(p)),
        "不访问网络磁盘或设备路径"
    );
    #[cfg(windows)]
    {
        use windows::{core::HSTRING, Win32::Storage::FileSystem::GetDriveTypeW};
        let s = path.to_str().context("路径无效")?;
        let b = s.as_bytes();
        ensure!(
            b.len() >= 3
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && matches!(b[2], b'\\' | b'/')
                && !s[2..].contains(':'),
            "只支持本机磁盘路径"
        );
        let drive = HSTRING::from(format!("{}:\\", &s[..1]));
        ensure!(
            matches!(unsafe { GetDriveTypeW(&drive) }, 2 | 3 | 5 | 6),
            "不访问网络磁盘或设备路径"
        );
    }
    for item in path.components() {
        use std::path::Component;
        match item {
            Component::Normal(n) => {
                let name = n.to_string_lossy();
                ensure!(
                    acceptable_name(&name) && !name.ends_with([' ', '.']),
                    "已排除凭据或敏感文件"
                );
                #[cfg(windows)]
                {
                    let base = name.split('.').next().unwrap_or("").to_ascii_uppercase();
                    ensure!(
                        !matches!(
                            base.as_str(),
                            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                        ) && !((base.starts_with("LPT") || base.starts_with("COM"))
                            && base.len() == 4),
                        "不读取设备路径"
                    );
                }
            }
            Component::ParentDir => bail!("请填写规范的本机绝对路径"),
            _ => {}
        }
    }
    for parent in path
        .ancestors()
        .filter(|v| v.file_name().is_some())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        ensure!(
            !reparse(&fs::symlink_metadata(parent).context("路径不存在或不可读")?),
            "不跟随符号链接、联接点或云端占位文件"
        );
        #[cfg(target_os = "macos")]
        ensure!(local_volume(parent), "不访问网络磁盘或设备路径");
    }
    let actual = fs::canonicalize(path)?;
    ensure!(
        actual
            .components()
            .all(|part| !private(&part.as_os_str().to_string_lossy())),
        "已排除敏感路径"
    );
    Ok(path.to_path_buf())
}
