//! Optional, user-configured, on-demand build metadata only. Never infer a
//! directory to enumerate from a message, a file reference or a remote order.
use super::{component, Index, Source};
use crate::{
    cli::directory,
    delegation::{hash, supported, workspace_label},
    myagents::regular_path,
};
use anyhow::{ensure, Result};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Config {
    path: PathBuf,
    agent: String,
    #[serde(default)]
    caches: Vec<String>,
    #[serde(default)]
    outputs: Vec<String>,
}
fn allowed(name: &str) -> bool {
    component(name)
        && !name.starts_with('.')
        && !name.contains(['\\', '/'])
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "users"
                | "home"
                | "windows"
                | "appdata"
                | "node_modules"
                | "program files"
                | "documents"
                | "downloads"
        )
}
fn cache(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "target"
            | "build"
            | "cache"
            | "temp"
            | "tmp"
            | "obj"
            | "out"
            | "intermediate"
            | "test-results"
            | "__pycache__"
            | "构建缓存"
            | "临时构建"
    )
}
fn local(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::{core::HSTRING, Win32::Storage::FileSystem::GetDriveTypeW};
        let Some(s) = path.to_str().filter(|s| super::drive(s)) else {
            return false;
        };
        if !matches!(unsafe { GetDriveTypeW(&HSTRING::from(&s[..3])) }, 2 | 3 | 6) {
            return false;
        }
        directory(path)
            && path.ancestors().all(|p| {
                p.symlink_metadata()
                    .is_ok_and(|m| m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) == 0)
            })
    }
    #[cfg(target_os = "macos")]
    {
        crate::discovery::local(path).is_ok() && directory(path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}
pub(super) fn add(dir: &Path, index: &mut Index<'_>) -> Result<()> {
    let config = dir.join("review-roots.json");
    if !config.try_exists()? {
        return Ok(());
    }
    ensure!(
        regular_path(&config, false) && config.metadata()?.len() <= 64 * 1024,
        "项目目录配置不可用"
    );
    let roots: Vec<Config> = serde_json::from_slice(&fs::read(config)?)?;
    let mut budget = 4096;
    let mut visited = BTreeSet::new();
    for root in roots.into_iter().take(32) {
        if !supported(&root.agent) || root.path.file_name().is_none() || !local(&root.path) {
            continue;
        }
        for (name, deep) in root
            .outputs
            .iter()
            .take(8)
            .map(|v| (v, false))
            .chain(root.caches.iter().take(4).map(|v| (v, true)))
        {
            if !allowed(name) || deep && !cache(name) {
                continue;
            }
            let base = root.path.join(name);
            if !local(&base) || !visited.insert((base.clone(), root.agent.clone(), deep)) {
                continue;
            }
            let project = workspace_label(root.path.to_str().unwrap_or_default());
            let source = Source {
                kind: if deep { "cache" } else { "output" },
                id: hash(json!([root.agent, base])),
                title: format!("{} · {}", project, name),
                agent: root.agent.clone(),
                ..Source::default()
            };
            let mut queue = vec![(base, 0)];
            while let Some((folder, depth)) = queue.pop() {
                if !local(&folder) {
                    continue;
                }
                let Ok(entries) = fs::read_dir(folder) else {
                    index.partial.insert("项目目录");
                    continue;
                };
                let mut files = Vec::new();
                for row in entries {
                    if budget == 0 {
                        index.partial.insert("项目目录");
                        break;
                    }
                    budget -= 1;
                    let Ok(row) = row else {
                        index.partial.insert("项目目录");
                        continue;
                    };
                    let path = row.path();
                    if !path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(allowed)
                    {
                        continue;
                    }
                    let Ok(ty) = row.file_type() else { continue };
                    if ty.is_dir() && deep && depth < 7 {
                        queue.push((path, depth + 1))
                    } else if ty.is_file() {
                        if let Some(raw) = path.to_str().and_then(super::published_file) {
                            files.push(raw)
                        }
                    }
                }
                for chunk in files.chunks(256) {
                    index.references(&source, "", chunk.to_vec())
                }
                if budget == 0 {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confined_to_selected_folder_names() {
        assert!(allowed("target") && cache("target"));
        for name in [
            "",
            "..",
            ".ssh",
            "C:",
            "nested/build",
            r"..\target",
            "AppData",
            "node_modules",
            "/tmp",
        ] {
            assert!(!allowed(name));
        }
        assert!(!cache("Documents"));
        assert!(!cache("shared"));
    }
}
