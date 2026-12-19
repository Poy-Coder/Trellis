//! Portable memory packs use fixed local directories and never write to a client.
use super::*;
use anyhow::ensure;
use std::{fs, io::Write};
use trellis_local::storage;
use uuid::Uuid;

const MAX_PACK: u64 = 8 * 1024 * 1024;
const MAX_DOCS: usize = 1200;
const MAX_RESTORE: usize = 32 * 1024 * 1024;

fn component(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 200
        || name.starts_with('.')
        || name.trim() != name
        || name.ends_with('.')
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "NUL" | "CON" | "PRN" | "AUX" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p).is_some_and(|suffix| {
            suffix.chars().count() == 1
                && suffix.contains(|c: char| c.is_ascii_digit() || "¹²³".contains(c))
        })
    })
}

fn relative(name: &str) -> bool {
    name.len() <= 1024 && name.split('/').count() <= 12 && name.split('/').all(component)
}

pub(super) fn restorable(name: &str) -> bool {
    relative(name)
        && name.to_ascii_lowercase().ends_with(".md")
        && (name.starts_with("memory/")
            || matches!(
                name.to_ascii_uppercase().as_str(),
                "USER.MD" | "MEMORY.MD" | "SOUL.MD" | "IDENTITY.MD" | "UPDATE_MEMORY.MD"
            ))
}

fn folder(root: &Path, name: &str) -> Result<PathBuf> {
    ensure!(component(name), "目录名称无效");
    let root = std::path::absolute(root)?;
    ensure!(storage::directory(&root)?, "找不到本机数据目录");
    let child = root.join(name);
    if !storage::regular(&child, true)? {
        new_dir(&child)?;
    }
    ensure!(storage::directory(&child)?, "目录无效");
    Ok(child)
}

fn new_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    Ok(())
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(
        storage::directory(path.parent().context("缺少父目录")?)?,
        "目录无效"
    );
    let mut file = storage::private_file(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

pub fn export(root: &Path, docs: &[MemoryDoc]) -> Result<PathBuf> {
    ensure!(
        docs.len() <= MAX_DOCS
            && docs.iter().map(|d| d.content.len()).sum::<usize>() <= MAX_PACK as usize,
        "记忆包超出容量上限"
    );
    let pack = pack_from_docs(docs);
    validate(&pack)?;
    let bytes = serde_json::to_vec(&pack)?;
    ensure!(bytes.len() <= MAX_PACK as usize, "记忆包超过 8 MiB");
    // Ignore the export clock for identity. Verify the complete document list
    // before reusing an export and never overwrite a user-edited file.
    let key = format!("{:x}", Sha256::digest(serde_json::to_vec(&pack.documents)?));
    let file = folder(root, "exports")?.join(format!("memory-pack-{key}.json"));
    if storage::regular(&file, false)? {
        let old: MemoryPack = serde_json::from_slice(&storage::read_limited(&file, MAX_PACK)?)?;
        validate(&old)?;
        ensure!(
            old.documents == pack.documents,
            "已导出的同名记忆包有变更，请保留或移走原包后再试"
        );
        return Ok(file);
    }
    write_new(&file, &bytes)?;
    Ok(file)
}

fn validate(pack: &MemoryPack) -> Result<()> {
    ensure!(
        pack.format == "trellis-memory-pack" && pack.version == 1,
        "不支持此记忆包格式或版本"
    );
    ensure!(pack.documents.len() <= MAX_DOCS, "记忆包文档过多");
    for doc in &pack.documents {
        ensure!(
            relative(&doc.rel_path)
                && doc.workspace.len() <= 1024
                && doc.content.len() <= MAX_FILE_BYTES as usize,
            "文档路径或大小无效"
        );
        ensure!(
            doc.sha256
                .eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(doc.content.as_bytes()))),
            "记忆包校验失败"
        );
    }
    Ok(())
}

pub fn read_pack(root: &Path, name: &str) -> Result<MemoryPack> {
    ensure!(
        component(name) && name.to_ascii_lowercase().ends_with(".json"),
        "请指定数据目录 imports 下的 JSON 文件名"
    );
    let bytes = storage::read_limited(&folder(root, "imports")?.join(name), MAX_PACK)
        .context("请检查 imports 下的记忆包是否可读且小于 8 MiB")?;
    let pack: MemoryPack = serde_json::from_slice(&bytes).context("记忆包格式无效")?;
    validate(&pack)?;
    Ok(pack)
}

pub fn restore_workspace(
    docs: &[MemoryDoc],
    workspace: &str,
    root: &Path,
) -> Result<RestoreSummary> {
    let selected = docs
        .iter()
        .filter(|d| d.source_id == "myagents" && d.workspace == workspace)
        .collect::<Vec<_>>();
    ensure!(!selected.is_empty(), "没有此工作区的记忆");
    ensure!(
        selected.len() <= MAX_DOCS
            && selected.iter().map(|d| d.content.len()).sum::<usize>() <= MAX_RESTORE,
        "恢复内容过多"
    );
    let mut paths = HashSet::new();
    let mut ready = Vec::new();
    for doc in &selected {
        ensure!(
            relative(&doc.rel_path) && doc.content.len() <= MAX_FILE_BYTES as usize,
            "记忆路径或大小无效"
        );
        if !restorable(&doc.rel_path) {
            continue;
        }
        ensure!(
            paths.insert(doc.rel_path.to_lowercase()),
            "文件名重复，请先核对工作区"
        );
        ready.push(doc);
    }
    ensure!(!ready.is_empty(), "没有可恢复的 Markdown");
    let target = folder(root, "restores")?.join(format!("restore-{}", Uuid::new_v4()));
    new_dir(&target)?;
    let mut files = Vec::new();
    for doc in ready {
        let mut dir = target.clone();
        let mut parts = doc.rel_path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                dir = folder(&dir, part)?;
            } else {
                write_new(&dir.join(part), doc.content.as_bytes())?;
            }
        }
        files.push(doc.rel_path.clone());
    }
    Ok(RestoreSummary {
        written: files.len(),
        skipped: selected.len() - files.len(),
        files,
        target: target.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn doc() -> MemoryDoc {
        let text = "周报每周三确认";
        MemoryDoc {
            id: "a".into(),
            source_id: "myagents".into(),
            workspace: "周报".into(),
            rel_path: "memory/记录.md".into(),
            title: "进度".into(),
            layer: "".into(),
            topic: "".into(),
            excerpt: "".into(),
            content: text.into(),
            sha256: format!("{:x}", Sha256::digest(text.as_bytes())),
            size_bytes: text.len() as u64,
            snapshot_id: "s".into(),
            snapshot_label: "".into(),
            captured_at: crate::db::now_iso(),
            immutable: true,
            tags: vec![],
            task_ids: vec![],
        }
    }
    #[test]
    fn only_local_packs_and_new_restores_are_allowed() -> Result<()> {
        let base = std::env::temp_dir().join(Uuid::new_v4().to_string());
        new_dir(&base)?;
        #[cfg(unix)]
        let base = base.canonicalize()?;
        let docs = [doc()];
        let file = export(&base, &docs)?;
        assert_eq!(export(&base, &docs)?, file);
        assert_eq!(fs::read_dir(base.join("exports"))?.count(), 1);
        assert!(read_pack(&base, file.to_str().unwrap()).is_err());
        let imports = folder(&base, "imports")?;
        let name = "已导出.json";
        fs::copy(&file, imports.join(name))?;
        let mut pack = read_pack(&base, name)?;
        let db = crate::db::Store::open(&base.join("hub.db"), false)?;
        assert_eq!(db.import_memory_pack(name)?.new_docs, 1);
        assert_eq!(db.import_memory_pack(name)?.new_docs, 0);
        pack.documents[0].sha256.clear();
        assert!(validate(&pack).is_err());
        let large = storage::private_file(&imports.join("large.json"))?;
        large.set_len(MAX_PACK + 1)?;
        drop(large);
        assert!(read_pack(&base, "large.json").is_err());
        for name in [
            "../file.json",
            "..\\file.json",
            "NUL.json",
            "C:pack.json",
            "pack.json:body",
            "not-md.txt",
            "COM1 .json",
        ] {
            assert!(read_pack(&base, name).is_err());
        }
        for name in [
            "../USER.md",
            "memory/../USER.md",
            "memory/aux.md",
            "user_file.md",
            "user.md/x.md",
            "/memory/file.md",
            "memory/file.md.",
        ] {
            assert!(!restorable(name));
        }
        let a = restore_workspace(&docs, "周报", &base)?;
        let b = restore_workspace(&docs, "周报", &base)?;
        assert_ne!(a.target, b.target);
        assert_eq!(
            fs::read_to_string(Path::new(&a.target).join(&docs[0].rel_path))?,
            docs[0].content
        );
        assert_eq!(a.written, 1);
        drop(db);
        fs::remove_dir_all(base)?;
        Ok(())
    }
}
