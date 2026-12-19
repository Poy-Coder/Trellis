//! Per-launch, per-user local Hub identity. The bootstrap secret never travels
//! over HTTP. Both proofs include the client's ephemeral port and the Hub
//! address. The client keeps the challenged connection for the actual request.
use anyhow::{ensure, Context, Result};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const NONCE: &str = "x-trellis-nonce";
pub const PROOF: &str = "x-trellis-proof";
pub const AUTH: &str = "x-trellis-admin";

pub struct BootKey([u8; 32]);

fn path(root: &Path, port: u16, demo: bool) -> PathBuf {
    root.join(format!(
        ".hub-{}-{port}.session",
        if demo { "demo" } else { "live" }
    ))
}

fn regular(m: &fs::Metadata) -> bool {
    if !m.is_file() || m.len() > 4096 {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 == 0
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no arguments or preconditions.
        m.mode() & 0o077 == 0 && m.nlink() == 1 && m.uid() == unsafe { libc::geteuid() }
    }
}

#[cfg(windows)]
fn protect(bytes: &mut [u8], seal: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: input remains alive through the call. DPAPI allocates the output
    // with LocalAlloc. Use the current user's protection, never machine scope.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        ensure!(
            ok != 0 && !output.pbData.is_null(),
            "本机 Hub 身份不可用，请用同一系统账户重启"
        );
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

impl BootKey {
    pub fn publish(root: &Path, port: u16, demo: bool) -> Result<Self> {
        let mut bytes = [0u8; 32];
        for part in bytes.chunks_exact_mut(16) {
            part.copy_from_slice(Uuid::new_v4().as_bytes());
        }
        let dest = path(root, port, demo);
        let tmp = dest.with_extension(format!("{}.tmp", Uuid::new_v4()));
        let mut file = crate::storage::private_file(&tmp)?;
        let result = (|| -> Result<()> {
            #[cfg(windows)]
            file.write_all(&protect(&mut bytes, true)?)?;
            #[cfg(unix)]
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, dest)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result?;
        Ok(Self(bytes))
    }

    pub fn load(root: &Path, port: u16, demo: bool) -> Result<Self> {
        let dest = path(root, port, demo);
        ensure!(
            regular(&fs::symlink_metadata(&dest)?),
            "本机 Hub 身份文件异常"
        );
        let file = fs::File::open(dest)?;
        ensure!(regular(&file.metadata()?), "本机 Hub 身份文件不可用");
        let mut bytes = Vec::new();
        file.take(4097).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 4096, "本机 Hub 身份文件过大");
        #[cfg(windows)]
        let bytes = protect(&mut bytes, false)?;
        Ok(Self(
            bytes.try_into().ok().context("本机 Hub 启动标识无效")?,
        ))
    }

    pub fn sign(&self, context: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("fixed key length");
        mac.update(context.as_bytes());
        format!("{:x}", mac.finalize().into_bytes())
    }
    pub fn verify(&self, context: &str, signature: &str) -> bool {
        if signature.len() != 64 || !signature.is_ascii() {
            return false;
        }
        let mut bytes = [0; 32];
        for (i, byte) in bytes.iter_mut().enumerate() {
            let Ok(v) = u8::from_str_radix(&signature[2 * i..2 * i + 2], 16) else {
                return false;
            };
            *byte = v;
        }
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("fixed key length");
        mac.update(context.as_bytes());
        mac.verify_slice(&bytes).is_ok()
    }
}

pub fn challenge(host: &str, peer: u16, nonce: &str) -> String {
    format!("trellis-hub-v1\n{host}\n{peer}\n{nonce}")
}
pub fn management(host: &str, peer: u16, nonce: &str, method: &str, target: &str) -> String {
    format!("trellis-desk-v1\n{host}\n{peer}\n{nonce}\n{method}\n{target}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proofs_are_launch_and_connection_scoped() -> Result<()> {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&root)?;
        let a = BootKey::publish(&root, 42110, false)?;
        let challenge = challenge("127.0.0.1:42110", 44331, "nonce");
        let proof = a.sign(&challenge);
        let b = BootKey::load(&root, 42110, false)?;
        assert!(b.verify(&challenge, &proof));
        assert!(!b.verify(&challenge.replace("44331", "44332"), &proof));
        assert!(!b.verify(
            &management("127.0.0.1:42110", 44331, "nonce", "GET", "/api/state"),
            &proof
        ));
        assert!(!b.verify(&challenge, &"京".repeat(32)));
        assert!(BootKey::load(&root, 42110, true).is_err());
        let next = BootKey::publish(&root, 42110, false)?;
        assert!(!next.verify(&challenge, &proof));
        fs::remove_file(path(&root, 42110, false))?;
        fs::remove_dir(root)?;
        Ok(())
    }
}
