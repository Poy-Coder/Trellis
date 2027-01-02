//! Best-effort desktop presentation only. No mutation, sync, cleanup or export
//! is allowed to use this potentially incomplete view as its source of truth.
use super::*;
use serde::de::DeserializeOwned;

#[derive(Default)]
pub struct Browse {
    pub devices: Vec<(String, Batch)>,
    pub cards: Vec<ExperienceCard>,
    pub notes: BTreeMap<String, String>,
    pub issues: Vec<String>,
}

fn display_rows<T: DeserializeOwned>(file: &Path, issues: &mut Vec<String>) -> Vec<T> {
    if !file.try_exists().unwrap_or(true) {
        return vec![];
    }
    let Ok(body) = text(file) else {
        issues.push(format!("无法读取 · {}", file.display()));
        return vec![];
    };
    let mut skipped = 0;
    let rows = body
        .lines()
        .filter(|s| !s.trim().is_empty())
        .filter_map(|s| serde_json::from_str(s).map_err(|_| skipped += 1).ok())
        .collect();
    if skipped > 0 {
        issues.push(format!("{skipped} 条格式异常 · {}", file.display()));
    }
    rows
}

impl Vault {
    pub fn browse(&self) -> Result<Browse> {
        let mut view = Browse::default();
        let issues = &mut view.issues;
        let map = load(&self.root.join("projects.json")).unwrap_or_else(|_| {
            issues.push("项目映射格式异常 · projects.json".into());
            BTreeMap::new()
        });
        view.devices = self.project_devices(&map, "", |device| {
            let root = self.slot(device)?;
            let mut batch = Batch {
                sessions: display_rows(&root.join("sessions.jsonl"), issues),
                events: self.events(device, Some(issues)).unwrap_or_else(|_| {
                    issues.push(format!("{device} · 事件索引读取失败"));
                    vec![]
                }),
                artifacts: display_rows(&root.join("artifacts.jsonl"), issues),
                ..Default::default()
            };
            let info = root.join("device.json");
            if info.try_exists().unwrap_or(true) {
                if let Ok(meta) = load::<Value>(&info) {
                    batch.agents =
                        serde_json::from_value(meta["agents"].clone()).unwrap_or_default();
                    batch.aliases =
                        serde_json::from_value(meta["aliases"].clone()).unwrap_or_default();
                } else {
                    issues.push(format!("{device} · 无法读取设备信息"));
                }
            }
            let caps = root.join("capabilities.json");
            if caps.try_exists().unwrap_or(true) {
                batch.capabilities = load(&caps).unwrap_or_else(|_| {
                    issues.push(format!("{device} · 工具快照读取失败"));
                    vec![]
                });
            }
            let rows = display_rows(&root.join("memories/index.jsonl"), issues);
            batch.memories = self.load_memories(device, rows, Some(issues))?;
            Ok(batch)
        })?;
        view.cards = self.readable_cards(issues).unwrap_or_else(|_| {
            issues.push("无法读取经验卡目录".into());
            vec![]
        });
        for folder in ["projects", "reviews"] {
            let Ok(files) = children(&self.root.join(folder)) else {
                issues.push(format!("目录不可用 · {folder}"));
                continue;
            };
            for file in files {
                if file.extension().is_none_or(|ext| ext != "md") {
                    continue;
                }
                let rel = format!(
                    "{folder}/{}",
                    file.file_name().unwrap_or_default().to_string_lossy()
                );
                if let Ok(note) = self.read_note(&rel) {
                    view.notes.insert(rel, note);
                } else {
                    issues.push(format!("请检查文件格式或凭据内容 · {rel}"));
                }
            }
        }
        Ok(view)
    }
}
