//! One portable archive is both the downloadable ZIP and the installer payload.
pub mod install;
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

pub const VERSION: &str = env!("TRELLIS_VERSION");
pub const TARGET: &str = env!("TRELLIS_TARGET");
pub const NOTICES: &str = "THIRD_PARTY_LICENSES.txt";
pub const RECEIPT: &str = ".trellis-native.sha256";
pub const NAMES: [&str; 5] = [
    "Trellis.exe",
    "hubd.exe",
    "LICENSE",
    NOTICES,
    "START-HERE.txt",
];
pub const FILES: [&str; 6] = [NAMES[0], NAMES[1], NAMES[2], NAMES[3], NAMES[4], RECEIPT];
const MARK: &[u8] = b"TRELLIS-NATIVE-02";
const MAX_BYTES: u64 = 256 * 1024 * 1024;

pub fn basename() -> String {
    format!("Trellis-v{VERSION}-windows-x64")
}

fn receipt<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    files
        .into_iter()
        .map(|(name, data)| format!("{:x}  {name}\n", Sha256::digest(data)))
        .collect::<String>()
        .into_bytes()
}

pub fn portable(parts: [&[u8]; 5]) -> Result<Vec<u8>> {
    let mut writer = ZipWriter::new(Cursor::new(vec![]));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let files = NAMES.into_iter().zip(parts);
    let sum = receipt(files.clone());
    for (name, data) in files.chain([(RECEIPT, sum.as_slice())]) {
        ensure!(!data.is_empty(), "缺少 {name}");
        writer.start_file(format!("{}/{name}", basename()), options)?;
        writer.write_all(data)?;
    }
    Ok(writer.finish()?.into_inner())
}

pub fn bundle(mut stub: Vec<u8>, zip: &[u8]) -> Vec<u8> {
    stub.extend_from_slice(zip);
    stub.extend_from_slice(&(zip.len() as u64).to_le_bytes());
    stub.extend_from_slice(&Sha256::digest(zip));
    stub.extend_from_slice(MARK);
    stub
}

pub fn payload(bytes: &[u8]) -> Result<&[u8]> {
    let body = bytes.strip_suffix(MARK).context("安装包不完整")?;
    let (data, meta) = body.split_at(body.len().checked_sub(40).context("缺少校验表")?);
    let len = u64::from_le_bytes(meta[..8].try_into()?);
    ensure!(
        (1..=MAX_BYTES).contains(&len) && len < data.len() as u64,
        "安装包大小无效"
    );
    let zip = &data[data.len() - len as usize..];
    ensure!(Sha256::digest(zip)[..] == meta[8..], "安装包校验失败");
    Ok(zip)
}

fn read_zip(zip: &[u8]) -> Result<Vec<Vec<u8>>> {
    let mut archive = ZipArchive::new(Cursor::new(zip))?;
    ensure!(
        archive.len() == FILES.len() && archive.comment().is_empty(),
        "文件清单不匹配"
    );
    let mut remaining = MAX_BYTES;
    let mut parts = vec![];
    for (i, name) in FILES.into_iter().enumerate() {
        let file = archive.by_index(i)?;
        ensure!(
            file.name_raw() == format!("{}/{name}", basename()).as_bytes()
                && file.is_file()
                && !file.is_symlink()
                && file.comment().is_empty(),
            "安装包文件名无效"
        );
        let size = file.size();
        ensure!(size > 0 && size <= remaining, "安装包文件大小无效");
        remaining -= size;
        let mut data = Vec::with_capacity(size as usize);
        file.take(size + 1).read_to_end(&mut data)?;
        ensure!(data.len() as u64 == size, "文件大小不匹配");
        parts.push(data);
    }
    let sum = receipt(NAMES.into_iter().zip(parts.iter().map(Vec::as_slice)));
    ensure!(parts.last() == Some(&sum), "文件内容校验失败");
    Ok(parts)
}

pub fn verify_payload(zip: &[u8]) -> Result<()> {
    read_zip(zip).map(drop)
}

pub fn fresh(path: &Path, data: &[u8]) -> Result<()> {
    let mut f = fs::File::create_new(path)?;
    f.write_all(data)?;
    f.sync_all()?;
    ensure!(fs::read(path)? == data, "写入校验失败");
    Ok(())
}

pub fn install(zip: &[u8], dest: &Path) -> Result<()> {
    let parts = read_zip(zip)?;
    let dest = std::path::absolute(dest)?;
    let parent = dest.parent().context("需要新目录")?;
    ensure!(!dest.try_exists()?, "请指定新目录，已有安装请使用升级选项");
    let stage = parent.join(format!(".trellis-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| -> Result<()> {
        for (name, data) in FILES.into_iter().zip(parts) {
            fresh(&stage.join(name), &data)?;
        }
        ensure!(!dest.try_exists()?, "目标目录已存在");
        fs::rename(&stage, &dest)?;
        Ok(())
    })();
    if result.is_err() {
        for name in FILES {
            let _ = fs::remove_file(stage.join(name));
        }
        let _ = fs::remove_dir(stage);
    }
    result
}

#[cfg(test)]
fn example(desk: &[u8], hub: &[u8]) -> Vec<u8> {
    portable([desk, hub, b"license", b"notices", b"readme"]).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn install_once_and_preserve_existing_files() -> Result<()> {
        let dir = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let bytes = example(b"desktop", b"hub");
        install(&bytes, &dir)?;
        assert_eq!(fs::read(dir.join(NAMES[0]))?, b"desktop");
        assert!(install(&example(b"other", b"other"), &dir).is_err());
        assert_eq!(fs::read(dir.join(NAMES[1]))?, b"hub");
        for name in FILES {
            fs::remove_file(dir.join(name))?
        }
        fs::remove_dir(dir)?;
        Ok(())
    }
    #[test]
    fn reject_truncation_corruption_and_bogus_lengths() -> Result<()> {
        let zip = example(b"desk", b"hub");
        let mut b = bundle(vec![1], &zip);
        assert_eq!(payload(&b)?, zip);
        verify_payload(&zip)?;
        for i in 0..b.len() {
            assert!(payload(&b[..i]).is_err())
        }
        b[1] ^= 1;
        assert!(payload(&b).is_err());
        b[1..1 + zip.len()].copy_from_slice(&zip);
        b[1 + zip.len()..1 + zip.len() + 8].fill(255);
        assert!(payload(&b).is_err());
        assert!(verify_payload(b"bad").is_err());
        Ok(())
    }
}
