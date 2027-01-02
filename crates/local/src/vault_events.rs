//! One device's mutable event index. All publishers hold the Vault lock or
//! operate inside a private import directory.
use super::*;
use std::io::{BufRead, BufReader};

pub(super) const LIMIT: usize = 1024 * 1024;
const PREVIOUS: &str = ".trellis-events-previous";

pub(super) fn valid_name(file: &str) -> bool {
    let Some(stem) = file
        .strip_suffix(".jsonl")
        .filter(|s| s.is_ascii() && s.len() >= 7)
    else {
        return false;
    };
    let (month, suffix) = stem.split_at(7);
    (month == "unknown"
        || (month.as_bytes()[4] == b'-'
            && month[..4].bytes().all(|b| b.is_ascii_digit())
            && month[5..].bytes().all(|b| b.is_ascii_digit())
            && matches!(month[5..].parse::<u8>(), Ok(1..=12))))
        && (suffix.is_empty()
            || suffix
                .strip_prefix('-')
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(|n| n >= 2 && suffix == format!("-{n:02}")))
}

impl TimelineEvent {
    // v2.0.1 has no stored ID. Use the native location, not display text or
    // the inferred project, so enrichment does not duplicate a message.
    fn event_id(&self) -> (&str, &str, &str, u64, &str) {
        (
            &self.agent,
            &self.session_id,
            &self.source,
            self.line,
            &self.role,
        )
    }

    pub(super) fn month(&self) -> String {
        use chrono::Datelike;
        let date = chrono::DateTime::parse_from_rfc3339(&self.date)
            .map(|d| d.date_naive())
            .or_else(|_| chrono::NaiveDate::parse_from_str(&self.date, "%Y-%m-%d"));
        match date {
            Ok(d) if (0..=9999).contains(&d.year()) => d.format("%Y-%m").to_string(),
            _ => "unknown".into(),
        }
    }
}

fn normalize(rows: &mut Vec<TimelineEvent>) {
    // Stable sort, keep the last entry (shards follow the legacy file).
    rows.reverse();
    rows.sort_by(|a, b| a.event_id().cmp(&b.event_id()));
    rows.dedup_by(|a, b| a.event_id() == b.event_id());
    rows.sort_by_cached_key(|e| {
        chrono::DateTime::parse_from_rfc3339(&e.date)
            .map(|dt| dt.naive_utc())
            .ok()
            .or_else(|| {
                chrono::NaiveDate::parse_from_str(&e.date, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)
            })
    });
}

fn shards(dir: &Path) -> Result<Vec<PathBuf>> {
    let files = children(dir)?;
    for p in &files {
        ensure!(
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(valid_name)
                && storage::regular(p, false)?,
            "事件目录含未知文件，未覆盖"
        );
    }
    Ok(files)
}

fn read_file(
    file: &Path,
    rows: &mut Vec<TimelineEvent>,
    issues: &mut Option<&mut Vec<String>>,
) -> Result<()> {
    let input = storage::open_regular(file)?;
    // Keep the v2.0.1 per-file ceiling for legacy data. Never allocate the
    // entire plaintext file just to split it into lines.
    let max = if file.ends_with("events.jsonl") {
        64 * LIMIT
    } else {
        LIMIT
    };
    ensure!(
        input.metadata()?.len() <= max as u64,
        "事件文件超过读取上限"
    );
    let mut input = BufReader::new(input.take(max as u64 + 1));
    let mut buf = Vec::new();
    let mut line = 0;
    loop {
        buf.clear();
        let n = input
            .by_ref()
            .take(LIMIT as u64 + 1)
            .read_until(b'\n', &mut buf)?;
        ensure!(input.get_ref().limit() > 0, "事件文件超过读取上限");
        if n == 0 {
            return Ok(());
        }
        line += 1;
        ensure!(n <= LIMIT, "单条事件过大 · 第 {line} 行");
        let raw = if line == 1 {
            storage::without_bom(&buf)
        } else {
            &buf
        };
        if raw.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice::<TimelineEvent>(raw) {
            Ok(e) => {
                if issues.is_none() {
                    e.validate()
                        .with_context(|| format!("事件无效 · 第 {line} 行"))?;
                }
                rows.push(e)
            }
            Err(_) => {
                let msg = format!("事件格式异常 · {} 第 {line} 行", file.display());
                if let Some(list) = issues {
                    list.push(msg);
                } else {
                    bail!(msg);
                }
            }
        }
    }
}

pub(super) fn read(
    root: &Path,
    mut issues: Option<&mut Vec<String>>,
) -> Result<Vec<TimelineEvent>> {
    let mut rows = Vec::new();
    let legacy = root.join("events.jsonl");
    let mut files = Vec::new();
    if storage::regular(&legacy, false)? {
        files.push(legacy);
    }
    let current = root.join("events");
    let dir = if storage::directory(&current)? {
        current
    } else {
        root.join(PREVIOUS)
    };
    files.extend(shards(&dir)?);
    for file in files {
        if let Err(err) = read_file(&file, &mut rows, &mut issues) {
            if let Some(list) = &mut issues {
                list.push(format!("事件读取失败 · {} · {err}", file.display()));
            } else {
                return Err(err);
            }
        }
    }
    normalize(&mut rows);
    Ok(rows)
}

// Reserve one extra byte per newline for checkouts with core.autocrlf.
pub(super) fn pack(mut rows: Vec<TimelineEvent>) -> Result<BTreeMap<String, Vec<u8>>> {
    normalize(&mut rows);
    let mut months = BTreeMap::<String, (usize, usize, Vec<u8>)>::new();
    let mut result = BTreeMap::new();
    let key = |month: &str, n| {
        if n == 1 {
            format!("{month}.jsonl")
        } else {
            format!("{month}-{n:02}.jsonl")
        }
    };
    for e in rows {
        e.validate()?;
        let mut line = serde_json::to_vec(&e)?;
        line.push(b'\n');
        ensure!(line.len() < LIMIT, "单条事件超过分片上限");
        let month = e.month();
        let (n, count, data) = months
            .entry(month.clone())
            .or_insert_with(|| (1, 0, Vec::new()));
        if data.len() + *count + line.len() + 1 > LIMIT {
            result.insert(key(&month, *n), std::mem::take(data));
            *n += 1;
            *count = 0;
        }
        data.extend(line);
        *count += 1;
    }
    for (month, (n, _, data)) in months {
        result.insert(key(&month, n), data);
    }
    Ok(result)
}

fn remove_previous(dir: &Path) -> Result<()> {
    // Never recursively remove unknown files left by another program.
    for file in shards(dir)? {
        fs::remove_file(file)?;
    }
    fs::remove_dir(dir)?;
    Ok(())
}

pub(super) fn interrupted(root: &Path) -> Result<bool> {
    Ok(storage::directory(&root.join(PREVIOUS))? && !storage::directory(&root.join("events"))?)
}

pub(super) fn migrate(root: &Path) -> Result<()> {
    let previous = root.join(PREVIOUS);
    let current = root.join("events");
    if storage::directory(&previous)? {
        if !storage::directory(&current)? {
            fs::rename(previous, current)?;
        } else {
            remove_previous(&previous)?;
        }
    }
    if storage::regular(&root.join("events.jsonl"), false)? {
        write(root, read(root, None)?)?;
    }
    Ok(())
}

pub(super) fn write(root: &Path, rows: Vec<TimelineEvent>) -> Result<()> {
    let expected = pack(rows)?;
    let current = root.join("events");
    let previous = root.join(PREVIOUS);
    let legacy = root.join("events.jsonl");
    let existing = shards(&current)?;
    let mut same = existing.len() == expected.len();
    for (file, bytes) in &expected {
        let path = current.join(file);
        if same
            && (!storage::regular(&path, false)?
                || storage::read_limited(&path, LIMIT as u64)? != *bytes)
        {
            same = false;
        }
    }
    if !same {
        // A first scan may contain events without any staged memory objects.
        dir(root)?;
        let stage = tempfile::Builder::new()
            .prefix(".trellis-events-")
            .tempdir_in(root)?;
        for (file, bytes) in &expected {
            let path = stage.path().join(file);
            atomic(&path, bytes)?;
            ensure!(
                storage::read_limited(&path, LIMIT as u64)? == *bytes,
                "分片回读不一致"
            );
        }
        // First migration publishes the whole set with one rename. During a
        // replacement, readers can fall back to PREVIOUS after interruption.
        let replace = storage::directory(&current)?;
        if replace {
            ensure!(!previous.try_exists()?, "请先恢复上次事件写入");
            fs::rename(&current, &previous)?;
        }
        if let Err(err) = fs::rename(stage.path(), &current) {
            if replace {
                fs::rename(&previous, &current)?;
            }
            return Err(err.into());
        }
        if replace {
            remove_previous(&previous)?;
        }
    }
    if storage::regular(&legacy, false)? {
        fs::remove_file(legacy)?;
    }
    Ok(())
}
