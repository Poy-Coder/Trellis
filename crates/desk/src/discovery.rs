//! Read-only inspection of local, user-selected application data.
//! Discovery never executes anything it finds. Only confirmed mappings live in desk.db.
use crate::{extract::safe_text, App, Extracted, Session};
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    env, fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
const ROWS: usize = 500;
const MAX: u64 = 8 * 1024 * 1024;
const KINDS: &[&str] = &[
    "json", "jsonl", "ndjson", "db", "sqlite", "sqlite3", "db3", "md", "txt", "log", "toml",
    "yaml", "yml", "ini", "conf", "csv", "jsonc", "xml",
];
const SKIP: &[&str] = &[
    ".git",
    "node_modules",
    "cache",
    "caches",
    "cache_storage",
    "code cache",
    "gpucache",
    "temp",
    "crashpad",
    "extensions",
    "third_party",
    "windows",
    "program files",
    "system volume information",
    "$recycle.bin",
];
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
fn acceptable_name(s: &str) -> bool {
    !private(s) && !s.chars().any(char::is_control)
}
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
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
fn parse_path(raw: &str) -> PathBuf {
    let raw = raw.trim().trim_matches('"');
    if let Some(tail) = raw.strip_prefix('~') {
        if tail.is_empty() || tail.starts_with(['\\', '/']) {
            if let Some(home) = env::home_dir() {
                return home.join(tail.trim_start_matches(['\\', '/']));
            }
        }
    }
    #[cfg(windows)]
    for (s, var) in [
        ("%USERPROFILE%", "USERPROFILE"),
        ("%APPDATA%", "APPDATA"),
        ("%LOCALAPPDATA%", "LOCALAPPDATA"),
    ] {
        if raw
            .get(..s.len())
            .is_some_and(|v| v.eq_ignore_ascii_case(s))
        {
            let tail = &raw[s.len()..];
            if (tail.is_empty() || tail.starts_with(['\\', '/'])) && env::var_os(var).is_some() {
                return PathBuf::from(env::var_os(var).unwrap())
                    .join(tail.trim_start_matches(['\\', '/']));
            }
        }
    }
    PathBuf::from(raw)
}
fn check_scope(app: &App, p: &Path) -> Result<PathBuf> {
    let p = local(p)?;
    if app.demo {
        let root = app.dir.join("demo-feeds");
        ensure!(
            p.canonicalize()?.starts_with(root.canonicalize()?),
            "演示模式只读取独立的 demo-feeds 目录"
        )
    }
    Ok(p)
}
fn compact(v: &str) -> String {
    v.chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

fn search_bases() -> Vec<PathBuf> {
    let mut bases = Vec::new();
    #[cfg(windows)]
    for name in ["APPDATA", "LOCALAPPDATA", "PROGRAMDATA"] {
        if let Some(path) = env::var_os(name) {
            bases.push(PathBuf::from(path));
        }
    }
    if let Some(home) = env::home_dir() {
        for sub in [
            ".config",
            ".local/share",
            ".local/state",
            #[cfg(windows)]
            "Documents",
            #[cfg(windows)]
            "AppData/Local/Packages",
            #[cfg(target_os = "macos")]
            "Library/Application Support",
            #[cfg(target_os = "macos")]
            "Library/Containers",
            #[cfg(target_os = "macos")]
            "Library/Group Containers",
            #[cfg(target_os = "macos")]
            "Library/Logs",
        ] {
            bases.push(home.join(sub));
        }
        bases.push(home);
    }
    bases
}

fn discover(app: &App, p: &Value) -> Result<Value> {
    let raw = p["path"].as_str().unwrap_or_default().trim();
    let name = compact(p["name"].as_str().unwrap_or_default());
    let mut roots = vec![];
    if !raw.is_empty() {
        roots.push(check_scope(app, &parse_path(raw))?);
    } else if app.demo {
        roots.push(app.dir.join("demo-feeds"))
    } else {
        ensure!(
            name.chars().count() >= 2,
            "请提供至少两个字的 Agent 名称，或指定路径"
        );
        for dir in search_bases() {
            if local(&dir).is_err() {
                continue;
            }
            for entry in fs::read_dir(dir).into_iter().flatten().flatten().take(1500) {
                let filename = entry.file_name().to_string_lossy().into_owned();
                if compact(&filename).contains(&name)
                    && acceptable_name(&filename)
                    && local(&entry.path()).is_ok()
                {
                    roots.push(entry.path())
                }
            }
        }
    }
    roots.sort();
    roots.dedup();
    roots.truncate(24);
    let start = Instant::now();
    let mut queue: VecDeque<_> = roots.iter().map(|r| (r.clone(), 0)).collect();
    let mut files = vec![];
    let mut entries = 0;
    let mut seen = HashSet::new();
    while let Some((path, depth)) = queue.pop_front() {
        if entries > 6000 || start.elapsed() > Duration::from_secs(4) {
            break;
        }
        if !seen.insert(path.clone()) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if reparse(&meta) {
            continue;
        }
        #[cfg(target_os = "macos")]
        if !local_volume(&path) {
            continue;
        }
        if meta.is_dir() && depth < 5 {
            for e in fs::read_dir(&path).into_iter().flatten().flatten() {
                entries += 1;
                if entries > 6000 {
                    break;
                }
                let filename = e.file_name().to_string_lossy().to_lowercase();
                if !acceptable_name(&filename) || SKIP.contains(&filename.as_str()) {
                    continue;
                }
                if depth == 0
                    && path.parent().is_none()
                    && !name.is_empty()
                    && !compact(&filename).contains(&name)
                {
                    continue;
                }
                queue.push_back((e.path(), depth + 1))
            }
        } else if meta.is_file()
            && meta.len() > 0
            && (depth == 0 || KINDS.contains(&extension(&path).as_str()))
        {
            let filename = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            let rank = if [
                "session",
                "thread",
                "chat",
                "conversation",
                "history",
                "task",
                "会话",
                "对话",
                "任务",
            ]
            .iter()
            .any(|k| filename.contains(k))
            {
                4
            } else if matches!(
                extension(&path).as_str(),
                "db" | "sqlite" | "sqlite3" | "jsonl"
            ) {
                3
            } else if ["memory", "index", "config", "settings", "记忆"]
                .iter()
                .any(|k| filename.contains(k))
            {
                2
            } else {
                1
            };
            files.push((
                rank,
                meta.modified().ok(),
                json!({"path":path,"size":meta.len()}),
            ))
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let partial = files.len() > 60 || entries > 6000 || !queue.is_empty();
    Ok(
        json!({"files":files.into_iter().take(60).map(|v|v.2).collect::<Vec<_>>(),"roots":roots,"partial":partial}),
    )
}

#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub list: String,
    pub mode: String,
    pub fields: BTreeMap<String, String>,
}
type Row = BTreeMap<String, String>;
struct Collection {
    list: String,
    rows: Vec<Row>,
    columns: BTreeSet<String>,
}
impl Collection {
    fn new(list: &str) -> Self {
        Self {
            list: list.into(),
            rows: vec![],
            columns: BTreeSet::new(),
        }
    }
    fn add(&mut self, r: Row) {
        for k in r.keys().take(100) {
            self.columns.insert(k.clone());
        }
        self.rows.push(r);
    }
}
fn flatten(v: &Value, prefix: &str, row: &mut Row, depth: usize) {
    let Some(obj) = v.as_object() else { return };
    for (k, x) in obj.iter().take(100) {
        if row.len() >= 100 || !acceptable_name(k) || k.len() > 100 {
            continue;
        }
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        if x.is_object() && depth < 3 {
            flatten(x, &key, row, depth + 1)
        } else if !x.is_null() && !x.is_array() && !x.is_object() {
            let text = if let Some(s) = x.as_str() {
                s.chars().take(1600).collect()
            } else {
                x.to_string()
            };
            row.insert(key, text);
        }
    }
}
fn row(v: &Value) -> Row {
    let mut row = Row::new();
    flatten(v, "", &mut row, 0);
    row
}
fn json_collections(v: &Value, key: &str, depth: usize, out: &mut Vec<Collection>) {
    if depth > 3 || out.len() >= 12 {
        return;
    }
    if let Some(arr) = v.as_array() {
        let mut collection = Collection::new(key);
        for entry in arr.iter().rev().take(ROWS).rev().filter(|v| v.is_object()) {
            collection.add(row(entry));
        }
        if !collection.rows.is_empty() {
            out.push(collection)
        }
    } else if let Some(map) = v.as_object() {
        if map.len() > 1 && map.values().take(30).all(Value::is_object) {
            let mut collection = Collection::new(&format!("{key}.*"));
            for (k, v) in map.iter().filter(|(k, _)| acceptable_name(k)).take(ROWS) {
                let mut r = row(v);
                r.insert("$key".into(), k.chars().take(120).collect());
                collection.add(r);
            }
            out.push(collection);
        }
        for (k, val) in map
            .iter()
            .filter(|(k, v)| acceptable_name(k) && k.len() <= 80 && (v.is_object() || v.is_array()))
            .take(36)
        {
            json_collections(val, &format!("{key}.{k}"), depth + 1, out)
        }
        if depth == 0 && out.len() < 12 {
            let r = row(v);
            if !r.is_empty() {
                let mut c = Collection::new(key);
                c.add(r);
                out.push(c)
            }
        }
    }
}
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
fn sqlite(path: &Path, only: Option<&str>) -> Result<Vec<Collection>> {
    // Immutable snapshots never create -wal or -shm sidecars. Uncheckpointed rows may be missing.
    let file = path.to_str().context("无法识别数据库路径")?;
    #[cfg(windows)]
    let file = file.replace('\\', "/");
    let file = file
        .replace('%', "%25")
        .replace('#', "%23")
        .replace('?', "%3F");
    let db = Connection::open_with_flags(
        format!("file:{file}?mode=ro&immutable=1"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")?;
    let mut tab=db.prepare("SELECT name FROM pragma_table_list WHERE schema='main' AND type='table' AND name NOT LIKE 'sqlite_%' ORDER BY (name LIKE '%session%' OR name LIKE '%thread%' OR name LIKE '%chat%') DESC,name LIMIT 128")?;
    let mut out = Vec::new();
    for name in tab
        .query_map([], |r| r.get::<_, String>(0))?
        .flatten()
        .filter(|n| acceptable_name(n) && only.is_none_or(|x| x == n))
        .take(32)
    {
        let mut col = Collection::new(&name);
        let mut columns = db.prepare(
            "SELECT name FROM pragma_table_info(?1) WHERE upper(type) NOT LIKE '%BLOB%' LIMIT 96",
        )?;
        let keys: Vec<_> = columns
            .query_map([&name], |r| r.get::<_, String>(0))?
            .flatten()
            .filter(|k| acceptable_name(k) && k.len() <= 100)
            .collect();
        col.columns.extend(keys.iter().cloned());
        if only.is_some() && !keys.is_empty() {
            // Only declared columns, fixed statements and bounded text. No model-generated SQL.
            let fields = keys
                .iter()
                .map(|k| format!("substr(CAST({} AS TEXT),1,1600)", quoted(k)))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!("SELECT {fields} FROM {} LIMIT {ROWS}", quoted(&name));
            let mut stmt = db.prepare(&sql)?;
            let mut records = stmt.query([])?;
            let mut size = 0;
            while let Some(r) = records.next()? {
                let mut item = Row::new();
                for (i, k) in keys.iter().enumerate() {
                    if let Ok(val) = r.get::<_, String>(i) {
                        size += val.len();
                        item.insert(k.clone(), val);
                    }
                }
                if size > MAX as usize {
                    break;
                }
                col.add(item)
            }
        }
        out.push(col);
    }
    Ok(out)
}

fn contents(path: &Path, only: Option<&str>) -> Result<(String, Vec<Collection>, String)> {
    let mut f = fs::File::open(path)?;
    let m = f.metadata()?;
    ensure!(m.is_file() && !reparse(&m), "请选择本机普通文件");
    let mut head = [0u8; 16];
    let n = f.read(&mut head)?;
    if n == 16 && &head == b"SQLite format 3\0" {
        return Ok(("sqlite".into(), sqlite(path, only)?, String::new()));
    }
    let ext = extension(path);
    ensure!(
        !matches!(ext.as_str(), "db" | "sqlite" | "sqlite3" | "db3"),
        "不是可读取的标准 SQLite 数据库，可能已加密"
    );
    let lines = matches!(ext.as_str(), "jsonl" | "ndjson" | "log");
    ensure!(
        lines || m.len() <= MAX,
        "单个 JSON 或文本文件超过 8 MiB，请改用 JSONL、SQLite 或导出索引"
    );
    let start = m.len().saturating_sub(MAX);
    f.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![];
    f.take(MAX).read_to_end(&mut bytes)?;
    let bytes = if start > 0 {
        bytes.splitn(2, |b| *b == b'\n').nth(1).unwrap_or_default()
    } else {
        bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes)
    };
    let text = std::str::from_utf8(bytes).context("暂不支持二进制或非 UTF-8 文件")?;
    ensure!(!text.contains('\0'), "不读取二进制文件");
    let mut collections = vec![];
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        json_collections(&value, "$", 0, &mut collections);
        return Ok(("json".into(), collections, String::new()));
    }
    let mut c = Collection::new("$");
    if lines || text.trim_start().starts_with('{') {
        for line in text
            .lines()
            .rev()
            .take(ROWS)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                if v.is_object() {
                    c.add(row(&v));
                }
            }
        }
        if !c.rows.is_empty() {
            return Ok(("jsonl".into(), vec![c], String::new()));
        }
    }
    // Text is an explicit, local preview. Never include raw values in the model's schema summary.
    let cleaned = text
        .lines()
        .filter(|s| {
            !private(s)
                && safe_text(s)
                && !s.contains("://")
                && !s.to_lowercase().contains("auth")
                && !s.split_whitespace().any(|t| t.len() > 48 && t.is_ascii())
        })
        .take(100)
        .collect::<Vec<_>>()
        .join("\n");
    let sample = cleaned.chars().take(3000).collect::<String>();
    c.add(BTreeMap::from([
        (
            "filename".into(),
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        ),
        ("content".into(), sample.clone()),
    ]));
    Ok(("text".into(), vec![c], sample))
}

fn pick(columns: &BTreeSet<String>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(k) = columns
            .iter()
            .find(|k| compact(k.rsplit('.').next().unwrap_or(k)) == *key)
        {
            return Some(k.clone());
        }
    }
    None
}
fn plan(c: &Collection, kind: &str, path: &Path) -> Value {
    let mut fields = Row::new();
    let label = format!(
        "{} {}",
        path.file_stem().unwrap_or_default().to_string_lossy(),
        c.list
    )
    .to_lowercase();
    let mode = if kind == "text"
        || ["memor", "note", "记忆", "知识"]
            .iter()
            .any(|k| label.contains(k))
    {
        "memories"
    } else if ["todo", "task", "plan", "任务", "待办"]
        .iter()
        .any(|k| label.contains(k))
    {
        "tasks"
    } else {
        "sessions"
    };
    let mapping: [(&str, &[&str]); 7] = [
        (
            "id",
            &[
                "id",
                "uuid",
                "taskid",
                "messageid",
                "key",
                "sessionid",
                "threadid",
                "conversationid",
                "chatid",
                "编号",
            ],
        ),
        (
            "session",
            &[
                "sessionid",
                "threadid",
                "conversationid",
                "chatid",
                "session",
                "thread",
                "会话编号",
            ],
        ),
        (
            "title",
            &[
                "title",
                "subject",
                "name",
                "summary",
                "displayname",
                "caption",
                "filename",
                "topic",
                "标题",
                "名称",
                "prompt",
                "description",
                "text",
                "content",
                "message",
            ],
        ),
        (
            "updated",
            &[
                "updatedat",
                "lastupdated",
                "modifiedat",
                "updated",
                "lastmessageat",
                "timestamp",
                "mtime",
                "date",
                "time",
                "createdat",
                "created",
                "更新时间",
                "时间",
            ],
        ),
        (
            "state",
            &["status", "state", "phase", "progressstatus", "状态"],
        ),
        (
            "workspace",
            &[
                "cwd",
                "workspace",
                "projectpath",
                "directory",
                "workdir",
                "folder",
                "工作区",
            ],
        ),
        (
            "detail",
            &[
                "summary",
                "detail",
                "description",
                "preview",
                "lastmessage",
                "content",
                "message",
                "text",
                "prompt",
                "正文",
                "内容",
            ],
        ),
    ];
    for (field, keys) in mapping {
        if let Some(col) = pick(&c.columns, keys) {
            fields.insert(field.to_string(), col);
        }
    }
    if mode == "sessions" && fields.contains_key("session") {
        fields.insert("id".into(), fields["session"].clone());
    }
    let score = usize::from(fields.contains_key("id")) * 2
        + usize::from(fields.contains_key("title")) * 4
        + usize::from(fields.contains_key("updated"))
        + usize::from(fields.contains_key("state"))
        + usize::from(
            [
                "session",
                "thread",
                "agent",
                "task",
                "chat",
                "conversation",
                "memory",
                "会话",
                "任务",
            ]
            .iter()
            .any(|k| label.contains(k)),
        ) * 2;
    json!({"kind":kind,"list":c.list,"fields":fields,"mode":mode,"columns":c.columns,"score":score})
}
fn inspect(app: &App, p: &Value) -> Result<Value> {
    let path = check_scope(app, &parse_path(p["path"].as_str().unwrap_or_default()))?;
    let (kind, collections, sample) = contents(&path, None)?;
    let mut plans: Vec<_> = collections.iter().map(|c| plan(c, &kind, &path)).collect();
    plans.sort_by_key(|v| std::cmp::Reverse(v["score"].as_u64().unwrap_or(0)));
    Ok(json!({"path":path,"kind":kind,"plans":plans,"sample":sample}))
}

fn stamp(raw: &str, default: &str) -> String {
    if let Ok(t) = DateTime::parse_from_rfc3339(raw) {
        return t.to_utc().to_rfc3339();
    }
    if let Ok(v) = raw.parse::<i64>() {
        let ms = if v < 10_000_000_000 {
            v.saturating_mul(1000)
        } else {
            v
        };
        if ms > 0 && ms < 4102444800000 {
            if let Some(t) = DateTime::<Utc>::from_timestamp_millis(ms) {
                return t.to_rfc3339();
            }
        }
    }
    default.into()
}
fn session_state(s: &str) -> &'static str {
    match s {
        "active" | "running" | "inprogress" | "doing" | "执行中" | "进行中" => "active",
        "waiting" | "needsinput" | "awaitinginput" | "待回复" => "waiting",
        "idle" | "paused" | "空闲" => "idle",
        "done" | "finished" | "complete" | "completed" | "success" | "已完成" | "结束" => {
            "done"
        }
        "failed" | "error" | "失败" => "failed",
        _ => "unknown",
    }
}
fn task_state(s: &str) -> &'static str {
    match s {
        "active" | "running" | "inprogress" | "doing" | "执行中" | "进行中" => "doing",
        "todo" | "pending" | "open" | "blocked" | "待办" | "未开始" | "阻塞" => "todo",
        "review" | "inreview" | "待验收" => "review",
        "done" | "finished" | "complete" | "completed" | "success" | "已完成" => "done",
        _ => "",
    }
}
#[derive(Default)]
pub struct Batch {
    pub sessions: Vec<Session>,
    pub tasks: Vec<Extracted>,
    pub memories: Vec<Value>,
}
fn digest(s: &str) -> String {
    // Stable IDs across restarts and reorderings. Not a security boundary.
    let hash = s.as_bytes().iter().fold(14695981039346656037u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(1099511628211)
    });
    format!("{hash:016x}")
}
impl Profile {
    pub fn agent(&self) -> String {
        format!("mapped-{}", digest(&self.name.trim().to_lowercase()))
    }
    pub fn key(&self) -> String {
        digest(&format!(
            "{}|{}|{}",
            self.path.to_lowercase(),
            self.list,
            self.mode
        ))
    }
    fn load(&self, app: &App) -> Result<Batch> {
        ensure!(
            !self.name.trim().is_empty()
                && self.name.chars().count() <= 48
                && acceptable_name(&self.name),
            "请输入不超过 48 字的 Agent 名称"
        );
        ensure!(
            matches!(self.mode.as_str(), "sessions" | "tasks" | "memories"),
            "请选择记录用途"
        );
        let path = check_scope(app, &parse_path(&self.path))?;
        let default_time = DateTime::<Utc>::from(fs::metadata(&path)?.modified()?).to_rfc3339();
        let (kind, mut collections, _) = contents(&path, Some(&self.list))?;
        ensure!(self.kind == kind, "来源格式已变化，请重新检查");
        let c = collections
            .iter_mut()
            .find(|c| c.list == self.list)
            .context("找不到原数据集合")?;
        for column in self.fields.values().filter(|v| !v.is_empty()) {
            ensure!(c.columns.contains(column), "所选字段不存在，请调整映射")
        }
        let mut out = Batch::default();
        let mut map = BTreeMap::<String, Session>::new();
        let agent = self.agent();
        let key = self.key();
        let mut seen = HashSet::new();
        for r in &c.rows {
            let get = |k: &str, n: usize| {
                self.fields
                    .get(k)
                    .and_then(|f| r.get(f))
                    .filter(|s| safe_text(s) && !private(s) && !s.contains("://"))
                    .map(|s| {
                        s.split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .chars()
                            .take(n)
                            .collect::<String>()
                    })
                    .unwrap_or_default()
            };
            let title = get("title", 150);
            if title.is_empty() {
                continue;
            }
            let id = get("id", 256);
            let id = if id.is_empty()
                || (self.mode == "tasks" && self.fields.get("session") == self.fields.get("id"))
            {
                format!("{key}-{}", digest(&title))
            } else {
                id
            };
            let detail = get("detail", if self.mode == "memories" { 3000 } else { 240 });
            let workspace = get("workspace", 300);
            let session = get("session", 256);
            let updated = stamp(&get("updated", 50), &default_time);
            let state = compact(&get("state", 36));
            if self.mode == "memories" {
                if !detail.is_empty() && seen.insert(id.clone()) {
                    out.memories.push(json!({"id":format!("mapped:{key}:{id}"),"source_id":agent,"title":title,"content":detail,"session":session,"captured_at":updated,"kind":"feed"}))
                }
                continue;
            }
            let is_task = self.mode == "tasks";
            let sid = if is_task && !session.is_empty() {
                session
            } else {
                id.clone()
            };
            if is_task && seen.insert((id.clone() + "/") + &title) {
                out.tasks.push(Extracted {
                    agent: agent.clone(),
                    session: sid.clone(),
                    title: title.clone(),
                    key: format!("{key}-{}", digest(&id)),
                    source: "本地映射".into(),
                    topic_order: 0,
                    updated_at: updated.clone(),
                    status: task_state(&state).into(),
                    blocked: matches!(state.as_str(), "blocked" | "阻塞"),
                })
            }
            let mut s = Session {
                agent: agent.clone(),
                id: sid.clone(),
                title,
                detail,
                workspace,
                updated_at: updated,
                state: if is_task {
                    "unknown"
                } else {
                    session_state(&state)
                }
                .into(),
                messages: None,
            };
            if let Some(prev) = map.get_mut(&sid) {
                let count = prev.messages.unwrap_or(1) + 1;
                if s.updated_at >= prev.updated_at {
                    s.messages = Some(count);
                    *prev = s
                } else {
                    prev.messages = Some(count)
                }
            } else {
                map.insert(sid, s);
            }
        }
        out.sessions = map.into_values().collect();
        ensure!(
            !out.sessions.is_empty() || !out.memories.is_empty(),
            "没有可用记录，请检查标题、正文等字段。敏感记录已排除。"
        );
        Ok(out)
    }
}
fn configs(conn: &Connection) -> Result<Vec<Profile>> {
    let mut stmt = conn.prepare("SELECT config FROM mapped_sources ORDER BY id")?;
    let raw = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    raw.into_iter()
        .map(|s| Ok(serde_json::from_str(&s)?))
        .collect()
}
pub fn extend(app: &App, state: &mut Value) -> Result<()> {
    let mut profiles = configs(&app.local.lock().unwrap())?;
    profiles.sort_by_key(|p| p.mode != "sessions");
    let mut agents = HashSet::new();
    let mut known = HashSet::new();
    let mut mappings = vec![];
    let mut seen_files = HashSet::new();
    let mut suggestions = vec![];
    let mut has_task = HashSet::new();
    for p in profiles {
        let agent = p.agent();
        if agents.insert(agent.clone()) {
            state["feeds"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":agent,"name":p.name,"kind":"mapped"}))
        }
        let mut record = json!({"id":p.key(),"agent":agent,"profile":p});
        match p.load(app) {
            Ok(batch) => {
                record["count"] = json!(batch
                    .sessions
                    .len()
                    .max(batch.memories.len())
                    .max(batch.tasks.len()));
                let sessions = state["sessions"].as_array_mut().unwrap();
                for s in batch.sessions {
                    if known.insert((agent.clone(), s.id.clone())) {
                        if p.mode == "sessions" {
                            for (n, title) in crate::extract::request_titles(&s.title)
                                .into_iter()
                                .enumerate()
                            {
                                suggestions.push(Extracted {
                                    agent: agent.clone(),
                                    session: s.id.clone(),
                                    key: if n == 0 {
                                        "session-title".into()
                                    } else {
                                        format!("session-title:{n}")
                                    },
                                    title,
                                    source: "会话标题".into(),
                                    topic_order: 0,
                                    updated_at: s.updated_at.clone(),
                                    status: String::new(),
                                    blocked: false,
                                });
                            }
                        }
                        sessions.push(json!(s))
                    }
                }
                for t in &batch.tasks {
                    has_task.insert((agent.clone(), t.session.clone()));
                }
                state["extracted"].as_array_mut().unwrap().extend(
                    batch
                        .tasks
                        .iter()
                        .filter(|t| {
                            seen_files.insert((agent.clone(), t.session.clone(), t.key.clone()))
                        })
                        .map(|t| json!(t)),
                );
                state["feed_docs"]
                    .as_array_mut()
                    .unwrap()
                    .extend(batch.memories);
            }
            Err(e) => {
                record["error"] = json!(e.to_string());
                state["errors"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"id":agent,"error":e.to_string()}))
            }
        }
        mappings.push(record)
    }
    state["extracted"].as_array_mut().unwrap().extend(
        suggestions
            .into_iter()
            .filter(|t| !has_task.contains(&(t.agent.clone(), t.session.clone())))
            .map(|t| json!(t)),
    );
    state["mappings"] = json!(mappings);
    Ok(())
}
impl App {
    pub fn discovery(&self, op: &str, p: &Value) -> Result<Value> {
        match op {
            "source-search" => discover(self, p),
            "source-inspect" => inspect(self, p),
            "source-preview" | "source-save" => {
                let mut profile: Profile = serde_json::from_value(p["profile"].clone())?;
                profile.name = profile.name.trim().to_string();
                profile.path = check_scope(self, &parse_path(&profile.path))?
                    .to_string_lossy()
                    .into_owned();
                let batch = profile.load(self)?;
                let titles: Vec<_> = batch
                    .sessions
                    .iter()
                    .map(|s| s.title.clone())
                    .chain(
                        batch
                            .memories
                            .iter()
                            .map(|m| m["title"].as_str().unwrap_or("").to_string()),
                    )
                    .take(3)
                    .collect();
                let response = json!({"sessions":batch.sessions.len(),"tasks":batch.tasks.len(),"memories":batch.memories.len(),"titles":titles,"agent":profile.agent()});
                if op == "source-save" {
                    let c = self.local.lock().unwrap();
                    let rows = configs(&c)?;
                    ensure!(
                        rows.len() < 16 || rows.iter().any(|r| r.key() == profile.key()),
                        "最多同时同步 16 个映射"
                    );
                    c.execute("INSERT INTO mapped_sources(id,config) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET config=excluded.config",rusqlite::params![profile.key(),serde_json::to_string(&profile)?])?;
                }
                Ok(response)
            }
            "source-remove" => {
                let id = p["id"].as_str().context("缺少配置编号")?;
                self.local
                    .lock()
                    .unwrap()
                    .execute("DELETE FROM mapped_sources WHERE id=?1", [id])?;
                Ok(json!({"ok":true}))
            }
            _ => bail!("不支持的本机读取请求"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn infer_unknown_json_and_avoid_auth_data() {
        let mut sources = vec![];
        let v = json!({"data":{"conversations":[{"thread_id":"1","title":"财务报表","body":{"status":"running"},"api_key":"example","access_token":"example"}]}});
        json_collections(&v, "$", 0, &mut sources);
        let p = plan(&sources[0], "json", Path::new("index.json"));
        assert_eq!(p["list"], "$.data.conversations");
        assert_eq!(p["fields"]["id"], "thread_id");
        assert_eq!(p["fields"]["state"], "body.status");
        assert!(!p.to_string().contains("api_key"));
        assert!(!p.to_string().contains("access_token"));
        assert!(private("credentials.json"));
        assert_eq!(session_state("done"), "done");
        assert_eq!(task_state("waiting"), "");
    }
    #[test]
    fn sqlite_snapshot_no_user_sql_or_sidecars() -> Result<()> {
        let root = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root)?;
        let file = root.join("季度 报表#1.db");
        {
            let c = Connection::open(&file)?;
            c.execute_batch("CREATE TABLE tasks(id TEXT,title TEXT,secret TEXT); INSERT INTO tasks VALUES('1','草拟文章','example'); CREATE VIEW hidden AS SELECT * FROM tasks;")?;
        }
        let before = fs::read(&file)?;
        let discovery = sqlite(&file, None)?;
        assert_eq!(discovery.len(), 1);
        assert!(discovery[0].rows.is_empty());
        assert!(!discovery[0].columns.contains("secret"));
        let data = sqlite(&file, Some("tasks"))?;
        assert_eq!(data[0].rows[0]["title"], "草拟文章");
        assert!(sqlite(&file, Some("hidden"))?.is_empty());
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        assert_eq!(before, fs::read(&file)?);
        fs::remove_file(file)?;
        fs::remove_dir(root)?;
        Ok(())
    }
    #[test]
    fn blocked_targets() {
        assert!(local(Path::new("..\\test")).is_err());
        assert!(local(Path::new("\\\\example\\share\\index.db")).is_err());
        assert!(local(Path::new("C:\\test.txt:stream")).is_err());
        assert!(private("Keychains"));
        assert!(private("login.keychain-db"));
    }
    #[test]
    fn home_shorthand_stays_in_the_user_profile() {
        let Some(home) = env::home_dir() else { return };
        assert_eq!(parse_path("~"), home);
        assert_eq!(
            parse_path("~/.example/threads.json"),
            home.join(".example/threads.json")
        );
        assert_eq!(
            parse_path("~someone/.example"),
            Path::new("~someone/.example")
        );
        #[cfg(target_os = "macos")]
        assert!(search_bases().contains(&home.join("Library/Application Support")));
    }
}
