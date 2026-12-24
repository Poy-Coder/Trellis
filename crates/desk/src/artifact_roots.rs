//! Enumerate only configured roots or an explicitly selected document folder.
//! A message, file reference or remote order never triggers enumeration.
use super::{check, component, field, rows, Index, Source};
use crate::{
    delegation::{hash, supported, workspace_label},
};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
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
        path.ancestors().collect::<Vec<_>>().into_iter().rev().all(|p| {
            p.symlink_metadata().is_ok_and(|m| m.is_dir() && m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) == 0)
        })
    }
    #[cfg(target_os = "macos")]
    {
        crate::discovery::local(path).is_ok() && crate::cli::directory(path)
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
    let roots: Vec<Config> =
        trellis_local::storage::read_json(&config, 64 * 1024).context("项目目录配置不可用")?;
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

fn backup_dir(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "backup",
        "backups",
        "bak",
        "备份",
        "备份文件",
        "备份目录",
        "历史版本",
    ]
    .iter()
    .any(|prefix| {
        name.strip_prefix(prefix).is_some_and(|tail| {
            let date: String = tail.chars().filter(char::is_ascii_digit).collect();
            tail.is_empty()
                || (tail.len() <= 24
                    && tail
                        .chars()
                        .all(|c| c.is_ascii_digit() || " ._-".contains(c))
                    && date.starts_with("20")
                    && matches!(date.len(), 8 | 12 | 13 | 14))
        })
    })
}

pub(super) fn relocation_folder(dir: &Path, demo: Option<&str>) -> bool {
    dir.to_str().and_then(super::published_file).is_some() && document_folder(dir,demo) && local(dir)
}
pub(super) fn relocation_name(name: &str) -> bool { allowed(name) }

fn document_folder(dir: &Path, demo: Option<&str>) -> bool {
    // A demo may itself live inside AppData/Temp. Only consider directories
    // underneath its own root. Do not enumerate a volume or system area.
    let relative = match demo {
        Some(root) => match dir.strip_prefix(root) {
            Ok(d) => d,
            Err(_) => return false,
        },
        None => dir,
    };
    relative.file_name().is_some()
        && relative.components().all(|part| {
            let std::path::Component::Normal(name) = part else {
                return true;
            };
            name.to_str().is_some_and(|s| {
                component(s)
                    && !s.starts_with('.')
                    && !matches!(
                        s.to_ascii_lowercase().as_str(),
                        "node_modules"
                            | "appdata"
                            | "windows"
                            | "program files"
                            | "program files (x86)"
                            | "programdata"
                            | "system"
                            | "library"
                            | "__pycache__"
                    )
            })
        })
}

// A folder selection names one document from the current ordinary inventory.
// Supplementary rows cannot be used to expand the scope or infer ownership.
pub(super) fn supplement(
    snapshot: &mut Value,
    state: &Value,
    anchor: &Value,
    demo: Option<&str>,
) -> Result<()> {
    const CHANGED: &str = "所选文件夹的依据已变化，请重新选择";
    ensure!(
        anchor.as_object().is_some_and(|a| a.len() == 2)
            && anchor["id"].is_string()
            && anchor["stamp"].is_string(),
        CHANGED
    );
    let ordinary = rows(&snapshot["items"]);
    let mut hits = ordinary.iter().filter(|f| f["id"] == anchor["id"]);
    let doc = hits.next().context(CHANGED)?;
    ensure!(
        hits.next().is_none() && doc["stamp"] == anchor["stamp"] && doc["document"].is_object(),
        CHANGED
    );
    let path = field(doc, "path");
    let parent = Path::new(path).parent().context(CHANGED)?;
    ensure!(
        document_folder(parent, demo) && local(parent) && super::metadata(path).is_some(),
        "仅可补查本机普通文档目录，请避开系统、隐藏或链接目录"
    );
    let known: BTreeSet<_> = ordinary.iter().map(|r| field(r, "id")).collect();
    let source = Source {
        kind: "output",
        id: hash(json!(["document-folder", parent])),
        title: "目录补查 · 来源未确认".into(),
        ..Source::default()
    };
    let mut index = Index {
        demo,
        ..Index::default()
    };
    let mut budget = 2048;
    let mut folders = vec![parent.to_owned()];
    let mut incomplete = false;
    let mut children = 0;
    while let Some(dir) = folders.pop() {
        if !local(&dir) {
            incomplete = true;
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) if dir == parent => anyhow::bail!("所选文件夹不可读"),
            Err(_) => {
                incomplete = true;
                continue;
            }
        };
        let mut documents = Vec::new();
        for row in entries {
            if budget == 0 {
                incomplete = true;
                break;
            }
            budget -= 1;
            let Ok(row) = row else {
                incomplete = true;
                continue;
            };
            let Ok(name) = row.file_name().into_string() else {
                continue;
            };
            if !allowed(&name) {
                continue;
            }
            let Ok(ty) = row.file_type() else {
                incomplete = true;
                continue;
            };
            if ty.is_dir() && dir == parent && backup_dir(&name) {
                if children < 8 {
                    children += 1;
                    folders.push(row.path());
                } else {
                    incomplete = true;
                }
            } else if ty.is_file() && trellis_local::documents::extension(&name).is_some() {
                if let Some(path) = row.path().to_str().and_then(super::published_file) {
                    documents.push(path);
                }
            }
        }
        for chunk in documents.chunks(256) {
            index.references(&source, "", chunk.to_vec())
        }
        if budget == 0 {
            incomplete |= !folders.is_empty();
            break;
        }
    }
    let mut extra = index.snapshot(super::metadata);
    incomplete |= extra["truncated"] == true;
    let docs = extra["items"].as_array_mut().unwrap();
    docs.retain(|f| !known.contains(field(f, "id")));
    check::enrich(&mut extra, state);
    let items = snapshot["items"].as_array_mut().unwrap();
    for mut row in extra["items"]
        .take()
        .as_array_mut()
        .into_iter()
        .flatten()
        .map(Value::take)
    {
        if row["shared"] == true || row["document"]["guard"] == "incomplete" {
            continue;
        }
        row["folder"] = anchor.clone();
        row["dispatchable"] = json!(false);
        items.push(row);
    }
    snapshot["folder_partial"] = json!(incomplete);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplements_require_an_explicit_folder_and_stay_shallow() {
        for name in [
            "备份",
            "备份文件",
            "backups",
            "Bak-2026-12-18",
            "历史版本_20261218_140000",
        ] {
            assert!(backup_dir(name));
        }
        for name in [
            "",
            "..",
            "backups2",
            "backup_private",
            "历史版本/其他",
            "备份2026",
        ] {
            assert!(!backup_dir(name));
        }
        assert!(!document_folder(Path::new("/Users/a/.ssh"), None));
        assert!(!document_folder(
            Path::new("/Users/a/project/node_modules/docs"),
            None
        ));
        assert!(document_folder(Path::new("/Users/a/project/docs"), None));
        let mut snapshot = json!({"items":[{"id":"d","stamp":"s","document":{},"path":""}]});
        for anchor in [
            json!({"path":"demo"}),
            json!({"id":"d","stamp":"s","path":"demo"}),
            json!({"id":"d","stamp":"old"}),
            json!({"id":"x","stamp":"s"}),
        ] {
            assert!(supplement(&mut snapshot, &Value::Null, &anchor, None).is_err());
        }
    }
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
