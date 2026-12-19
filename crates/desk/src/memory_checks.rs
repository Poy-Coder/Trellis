//! Pure local comparisons of display copies. No file path supplied by a model,
//! database write, deletion, export or model request is possible here.
use chrono::NaiveDate;
use serde_json::{json, Value};
use std::collections::HashMap;
pub fn global_rules() -> Vec<Value> {
    let mut out = vec![];
    let Some(home) = std::env::home_dir() else {
        return out;
    };
    for (agent, root, names) in [
        (
            "codex",
            std::env::var_os("CODEX_HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| home.join(".codex")),
            ["AGENTS.md", "AGENTS.override.md"],
        ),
        (
            "workbuddy",
            std::env::var_os("TRELLIS_WORKBUDDY_HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| home.join(".workbuddy")),
            ["AGENTS.md", "WORKBUDDY.md"],
        ),
    ] {
        if !root.is_absolute() || !crate::cli::directory(&root) {
            continue;
        }
        for file in names {
            if let Some(v) = crate::cli::read_doc(agent, &root.join(file), "全局指令") {
                out.push(v)
            }
        }
    }
    out
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn expires(s: &str) -> Option<NaiveDate> {
    let lower = s.to_lowercase();
    for marker in [
        "有效期至",
        "有效至",
        "过期日",
        "失效日期",
        "截止日期",
        "expires on",
        "expires:",
        "valid until",
    ] {
        if let Some((_, rest)) = lower.split_once(marker) {
            let v = rest
                .trim_start_matches([' ', ':', '：'])
                .replace(['年', '月', '/'], "-");
            let date = v.split(|c: char| !c.is_ascii_digit() && c != '-').next()?;
            if let Ok(d) = NaiveDate::parse_from_str(date, "%Y-%m-%d") {
                return Some(d);
            }
        }
    }
    None
}
fn claim(line: &str) -> Option<(String, String)> {
    let s = line
        .trim_matches([' ', '-', '*', '。', '.', '!', '！'])
        .to_lowercase();
    if s.chars().count() > 96
        || s.contains([
            '?', '？', '如', '若', '除', '，', '；', ';', '`', '/', '\\', '@',
        ])
        || s.starts_with("if ")
    {
        return None;
    }
    for (start, polarity) in [
        ("不得", "no"),
        ("不允许", "no"),
        ("禁止", "no"),
        ("不要", "no"),
        ("必须", "yes"),
        ("务必", "yes"),
        ("允许", "yes"),
        ("never ", "no"),
        ("always ", "yes"),
        ("do not ", "no"),
        ("must not ", "no"),
        ("must ", "yes"),
    ] {
        if let Some(rest) = s.strip_prefix(start) {
            let key = rest.trim();
            return (key.chars().count() >= 3).then(|| (format!("rule/{key}"), polarity.into()));
        }
    }
    let (key, val) = s.split_once([':', '：', '='])?;
    let key = key.trim();
    let val = val.trim();
    if !(2..=32).contains(&key.chars().count())
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || " -_".contains(c))
        || val.is_empty()
        || val.chars().count() > 32
        || !val
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-".contains(c))
        || ![
            "默认", "版本", "模式", "语言", "环境", "开关", "模型", "策略", "路径", "格式",
            "version", "model", "default", "mode", "language", "enabled",
        ]
        .iter()
        .any(|w| key.contains(w))
    {
        return None;
    }
    Some((format!("setting/{key}"), val.into()))
}
fn mark(doc: &mut Value, line: usize, reason: String) {
    let msg = json!({"line":line,"reason":reason});
    if doc["flags"].is_null() {
        doc["flags"] = json!([])
    }
    if let Some(rows) = doc["flags"].as_array_mut() {
        if rows.len() < 8 && !rows.contains(&msg) {
            rows.push(msg);
        }
    }
}
pub fn inspect(data: &mut Value, today: NaiveDate) {
    let mut seen: HashMap<(String, String, String), (String, usize, usize)> = HashMap::new();
    let mut alerts = vec![];
    let paths = [
        "/hub/memory_docs",
        "/feed_docs",
        "/rule_docs",
        "/local/notes",
    ];
    let mut entries = vec![];
    let mut budget = 4 * 1024 * 1024;
    let mut partial = false;
    for path in paths {
        if let Some(docs) = data.pointer(path).and_then(Value::as_array) {
            for (idx, doc) in docs.iter().enumerate() {
                let agent = field(doc, "source_id");
                let body = field(doc, "content");
                if body.len() > budget {
                    partial = true;
                    continue;
                }
                budget -= body.len();
                let workspace = field(doc, "workspace");
                let n = entries.len();
                let scope = if workspace.is_empty() || agent.is_empty() {
                    format!("doc/{n}")
                } else {
                    format!("ws/{workspace}")
                };
                let name = field(doc, "rel_path").chars().take(72).collect::<String>();
                entries.push((
                    path,
                    idx,
                    if name.is_empty() {
                        format!("记录 {}", n + 1)
                    } else {
                        name
                    },
                ));
                let mut code = false;
                for (i, line) in body.lines().enumerate() {
                    if i >= 1024 || seen.len() >= 16000 {
                        partial = true;
                        break;
                    }
                    if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~")
                    {
                        code = !code;
                        continue;
                    }
                    if code || line.len() > 480 || line.starts_with(['>', '#']) {
                        continue;
                    }
                    if let Some(d) = expires(line).filter(|d| *d < today) {
                        alerts.push((n, i + 1, format!("可能过时 · 已过明示期限 {d}")));
                        continue;
                    }
                    if let Some((k, v)) = claim(line) {
                        let key = (agent.to_string(), scope.clone(), k);
                        if let Some((other, m, j)) = seen.get(&key) {
                            if *other != v {
                                alerts.push((
                                    n,
                                    i + 1,
                                    format!("可能冲突 · 对照 {} 第 {} 行", entries[*m].2, j),
                                ));
                                alerts.push((
                                    *m,
                                    *j,
                                    format!("可能冲突 · 对照 {} 第 {} 行", entries[n].2, i + 1),
                                ));
                            }
                        } else {
                            seen.insert(key, (v, n, i + 1));
                        }
                    }
                }
            }
        }
    }
    for (n, line, reason) in alerts {
        let (path, i, _) = &entries[n];
        if let Some(d) = data.pointer_mut(path) {
            mark(&mut d[*i], line, reason)
        }
    }
    data["checks_partial"] = json!(partial);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_only_conflicting_expired_and_scoped() {
        let mut d = json!({"feed_docs":[
 {"source_id":"a","workspace":"w","rel_path":"first.md","content":"必须核验来源\n默认语言：中文\n有效至 2025-01-01"},
 {"source_id":"a","workspace":"w","rel_path":"next.md","content":"禁止核验来源\n默认语言：英文"},
 {"source_id":"b","workspace":"w","content":"禁止核验来源"},
 {"source_id":"a","workspace":"v","content":"禁止核验来源\n有效至 2030-12-31\n```\n有效至 2001-01-01\n```"}]});
        let before = d.clone();
        inspect(&mut d, NaiveDate::from_ymd_opt(2026, 12, 19).unwrap());
        assert_eq!(d["feed_docs"][0]["flags"].as_array().unwrap().len(), 3);
        assert_eq!(d["feed_docs"][1]["flags"].as_array().unwrap().len(), 2);
        for i in 0..4 {
            assert_eq!(
                d["feed_docs"][i]["content"],
                before["feed_docs"][i]["content"]
            );
            if i > 1 {
                assert!(d["feed_docs"][i]["flags"].is_null());
            }
        }
    }
}
