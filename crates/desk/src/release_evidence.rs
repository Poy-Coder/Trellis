//! The release utility writes bounded, structured receipts after verification.
//! Reading evidence never runs a build, contacts GitHub, or opens an archive.
use crate::myagents::regular_path;
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, io::Read, path::Path};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    repo: String,
    version: String,
    commit: String,
    stage: String,
    assets: BTreeMap<String, String>,
    at: String,
}
fn hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn validate(r: &Receipt) -> bool {
    let v = &r.version;
    let p: Vec<_> = v
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<_, _>>()
        .unwrap_or_default();
    if r.repo != "Poy-Coder/Trellis"
        || p.len() != 3
        || format!("{}.{}.{}", p[0], p[1], p[2]) != *v
        || !hex(&r.commit, 40)
        || !r
            .at
            .parse::<DateTime<Utc>>()
            .is_ok_and(|at| at <= Utc::now())
    {
        return false;
    }
    let mut names = vec![];
    match r.stage.as_str() {
        "candidate" | "published" | "verified" => {
            names.push(format!("Trellis-v{v}-windows-x64.zip"));
            if p.as_slice() > [0, 12, 0].as_slice() {
                names.push(format!("Trellis-v{v}-windows-x64-setup.exe"))
            }
            if r.stage != "candidate" {
                for platform in ["macos-arm64", "macos-x86_64"] {
                    names.push(format!("Trellis-v{v}-{platform}.zip"))
                }
            }
        }
        "build_failed" | "publication_unverified" => {}
        _ => return false,
    }
    names.len() == r.assets.len()
        && names
            .iter()
            .all(|n| r.assets.get(n).is_some_and(|v| hex(v, 64)))
}
pub(super) fn read(dir: &Path) -> Result<Value> {
    let path = dir.join("release-evidence.json");
    if !path.try_exists()? {
        return Ok(json!([]));
    }
    ensure!(
        regular_path(dir, true) && regular_path(&path, false),
        "回执路径不可用"
    );
    let root = dir.parent().context("无项目目录")?;
    ensure!(
        root.join("crates/desk/Cargo.toml").is_file() && root.join("scripts/release.py").is_file(),
        "发布回执未绑定当前工作区"
    );
    let mut bytes = vec![];
    fs::File::open(&path)?
        .take(131073)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 131072, "发布回执过大");
    let reports: Vec<Receipt> = serde_json::from_slice(&bytes)?;
    ensure!(
        reports.len() <= 64 && reports.iter().all(validate),
        "发布回执不完整"
    );
    let mut items = json!(reports);
    for row in items.as_array_mut().into_iter().flatten() {
        row["workspace"] = json!(root.to_string_lossy().trim_start_matches(r"\\?\"));
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_verified_scope_counts() {
        let mut r = Receipt {
            repo: "Poy-Coder/Trellis".into(),
            version: "0.12.1".into(),
            commit: "a".repeat(40),
            stage: "candidate".into(),
            at: "2026-01-01T12:00:00Z".into(),
            assets: BTreeMap::new(),
        };
        assert!(!validate(&r));
        for suffix in ["windows-x64.zip", "windows-x64-setup.exe"] {
            r.assets
                .insert(format!("Trellis-v0.12.1-{suffix}"), "b".repeat(64));
        }
        assert!(validate(&r));
        r.stage = "published".into();
        assert!(!validate(&r));
        for suffix in ["macos-arm64.zip", "macos-x86_64.zip"] {
            r.assets
                .insert(format!("Trellis-v0.12.1-{suffix}"), "c".repeat(64));
        }
        assert!(validate(&r));
        r.repo = "other".into();
        assert!(!validate(&r));
    }
}
