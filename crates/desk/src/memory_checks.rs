//! Pure local comparisons of display copies. No file path supplied by a model,
//! database write, deletion, export or model request is possible here.
use crate::records::field;
use chrono::NaiveDate;
use serde_json::{json, Value};
use std::collections::HashMap;
use trellis_local::evidence::{Operation, Probe};
pub fn global_rules() -> Vec<Value> {
    let mut out = vec![];
    use trellis_local::client_paths;
    for (agent, root, names) in [
        (
            "codex",
            crate::codex::codex_home(),
            ["AGENTS.md", "AGENTS.override.md"],
        ),
        (
            "workbuddy",
            client_paths::workbuddy(),
            ["AGENTS.md", "WORKBUDDY.md"],
        ),
    ] {
        let Ok(root) = root else { continue };
        if !crate::cli::directory(&root) {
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
fn mark(flags: &mut Value, line: usize, kind: &str, reason: String) {
    let msg = json!({"line":line,"kind":kind,"reason":reason});
    if flags.is_null() {
        *flags = json!([])
    }
    if let Some(rows) = flags.as_array_mut() {
        if rows.len() < 8 && !rows.contains(&msg) {
            rows.push(msg);
        }
    }
}
type Location = (&'static str, usize, usize);
#[derive(Clone)]
pub struct Comparison {
    pub probe: Probe,
    locations: [Location; 2],
}
impl Comparison {
    pub fn flag(&self, data: &mut Value) {
        for (i, (path, n, line)) in self.locations.iter().enumerate() {
            let (p, j, other) = self.locations[1 - i];
            let Some(doc) = data.pointer(p).and_then(|a| a.get(j)) else {
                continue;
            };
            let name = field(doc, "rel_path").chars().take(72).collect::<String>();
            let name = if name.is_empty() {
                format!("记录 {}", j + 1)
            } else {
                name
            };
            if let Some(d) = data.pointer_mut(path).and_then(|a| a.get_mut(*n)) {
                mark(
                    &mut d["flags"],
                    *line,
                    "agent-conflict",
                    format!("可能冲突 · 助手核对动作含义 · 对照 {name} 第 {other} 行"),
                );
            }
        }
    }
}
// Scope, object and source text stay on the desktop. Only action enums can
// cross the boundary. Ambiguous conditions and compound statements abstain.
fn directive(s: &str) -> Option<(&str, &str, bool, Operation)> {
    use Operation::*;
    let s = s.trim_matches([' ', '-', '*', '。', '！']);
    if s.chars().count() > 96
        || !s.chars().all(|c| c.is_alphanumeric())
        || [
            "若", "如果", "除非", "仅", "可选", "例如", "或者", "否则", "不必", "无需", "不再",
            "建议", "草案", "可能", "当", "但", "并且", "以及",
        ]
        .iter()
        .any(|t| s.contains(t))
    {
        return None;
    }
    for (marker, required) in [
        ("必须", true),
        ("务必", true),
        ("禁止", false),
        ("不要", false),
        ("不得", false),
        ("不允许", false),
    ] {
        let Some((scope, rest)) = s.split_once(marker) else {
            continue;
        };
        if scope.contains(['不', '无', '未', '非']) {
            return None;
        }
        for (verb, action) in [
            ("核验", Verify),
            ("验证", Verify),
            ("核对", Check),
            ("检查", Check),
            ("保留", Keep),
            ("保存", Save),
            ("移除", Remove),
            ("删除", Delete),
            ("发送", Send),
            ("上传", Upload),
            ("发布", Publish),
            ("归档", Archive),
            ("分享", Share),
            ("编辑", Edit),
            ("修改", Edit),
        ] {
            if let Some(object) = rest.strip_prefix(verb).filter(|v| v.chars().count() >= 2) {
                return Some((scope, object, required, action));
            }
        }
    }
    None
}
pub(crate) const DOCUMENT_BUDGET: usize = 12 * 1024 * 1024;
pub(crate) const SOURCES: [&str; 4] = [
    "/hub/memory_docs",
    "/feed_docs",
    "/rule_docs",
    "/local/notes",
];

#[derive(Default)]
struct Findings {
    flags: HashMap<(&'static str, usize), Value>,
    comparisons: Vec<Comparison>,
    partial: bool,
}

/// This pass is deterministic in the ordered *display* documents and local
/// day, including when only a note or a rule file changes. Cache only bounded
/// annotations. Model votes are applied separately, never reused here.
#[derive(Default)]
pub(crate) struct Cache(Option<(u64, Findings)>);
impl Cache {
    pub fn inspect(&mut self, data: &mut Value, today: NaiveDate) -> Vec<Comparison> {
        let key = crate::identity::stamp((today, SOURCES.map(|path| data.pointer(path))));
        if self.0.as_ref().is_none_or(|(prev, _)| *prev != key) {
            self.0 = Some((key, compare(data, today)));
        }
        let (_, found) = self.0.as_ref().unwrap();
        for (&(path, index), flags) in &found.flags {
            if let Some(doc) = data.pointer_mut(path).and_then(|docs| docs.get_mut(index)) {
                doc["flags"].clone_from(flags);
            }
        }
        data["checks_partial"] = json!(found.partial);
        found.comparisons.clone()
    }
}

fn compare(data: &Value, today: NaiveDate) -> Findings {
    let mut directives = HashMap::new();
    let mut findings = Findings::default();
    let mut seen: HashMap<(String, String, String), (String, usize, usize)> = HashMap::new();
    let mut entries = vec![];
    let mut budget = DOCUMENT_BUDGET;
    for path in SOURCES {
        if let Some(docs) = data.pointer(path).and_then(Value::as_array) {
            for (idx, doc) in docs.iter().enumerate() {
                let agent = field(doc, "source_id");
                // Count the original bytes, but report lines in the text the reader sees.
                let size = field(doc, "content").len();
                if size > budget {
                    findings.partial = true;
                    continue;
                }
                budget -= size;
                let body = crate::inbox::memory_body(doc);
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
                    if i >= 4096 || seen.len() >= 16000 {
                        findings.partial = true;
                        break;
                    }
                    if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~")
                    {
                        code = !code;
                        continue;
                    }
                    if code || line.len() > 480 || line.trim_start().starts_with(['>', '#']) {
                        continue;
                    }
                    if let Some(d) = expires(line).filter(|d| *d < today) {
                        mark(
                            findings.flags.entry((path, idx)).or_default(),
                            i + 1,
                            "expired",
                            format!("可能过时 · 已过明示期限 {d}"),
                        );
                        continue;
                    }
                    let parsed = claim(line);
                    if findings.comparisons.len() < 12 && directives.len() < 4096 {
                        if let Some((when, object, required, op)) = directive(line) {
                            let key = |polarity| {
                                (
                                    agent,
                                    scope.clone(),
                                    when.to_owned(),
                                    object.to_owned(),
                                    polarity,
                                )
                            };
                            let here = (path, idx, i + 1);
                            let exact = parsed.as_ref().map(|(k, _)| k.clone());
                            if let Some(&(other, loc, ref previous)) =
                                directives.get(&key(!required))
                            {
                                // Preserve the existing exact comparison when it applies.
                                if !when.is_empty() || op != other || &exact != previous {
                                    let (require, forbid) =
                                        if required { (op, other) } else { (other, op) };
                                    findings.comparisons.push(Comparison {
                                        probe: Probe::Rule { require, forbid },
                                        locations: [loc, here],
                                    });
                                }
                            }
                            directives.insert(key(required), (op, here, exact));
                        }
                    }
                    if let Some((k, v)) = parsed {
                        let key = (agent.to_string(), scope.clone(), k);
                        if let Some((other, m, j)) = seen.get(&key) {
                            if *other != v {
                                let (other_path, other_idx, name) = &entries[*m];
                                mark(
                                    findings.flags.entry((path, idx)).or_default(),
                                    i + 1,
                                    "conflict",
                                    format!("可能冲突 · 对照 {name} 第 {j} 行"),
                                );
                                mark(
                                    findings.flags.entry((other_path, *other_idx)).or_default(),
                                    *j,
                                    "conflict",
                                    format!("可能冲突 · 对照 {} 第 {} 行", entries[n].2, i + 1),
                                );
                            }
                        } else {
                            seen.insert(key, (v, n, i + 1));
                        }
                    }
                }
            }
        }
    }
    findings
}
#[cfg(test)]
mod tests {
    use super::*;
    fn inspect(data: &mut Value, today: NaiveDate) -> Vec<Comparison> {
        Cache::default().inspect(data, today)
    }

    #[test]
    fn reuse_is_limited_to_the_same_day_and_ordered_documents() {
        let mut cache = Cache::default();
        let today = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        let mut input = json!({
            "local":{"notes":[{"source_id":"a","workspace":"w","content":"有效期至 2026-12-19\n模型: local"}]},
            "rule_docs":[{"source_id":"a","workspace":"w","content":"模型: other"}]
        });
        let mut first = input.clone();
        cache.inspect(&mut first, today);
        let mut again = input.clone();
        cache.inspect(&mut again, today);
        assert_eq!(first, again);
        assert_eq!(
            again["local"]["notes"][0]["flags"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        input["rule_docs"] = json!([]);
        let mut changed = input.clone();
        cache.inspect(&mut changed, today);
        assert!(changed["local"]["notes"][0]["flags"].is_null());
        cache.inspect(&mut input, today.succ_opt().unwrap());
        assert_eq!(input["local"]["notes"][0]["flags"][0]["line"], 1);
    }

    #[test]
    fn scoped_action_pairs_never_export_rule_text() {
        let mut d = json!({"feed_docs":[{"source_id":"a","workspace":"w","content":"交付前必须核验内部附件\n交付前禁止检查内部附件\n如果交付前禁止检查内部附件\n交付后禁止检查内部附件\n  >交付前禁止检查内部附件"},{"source_id":"b","workspace":"w","content":"交付前禁止检查内部附件"}]});
        let pairs = inspect(&mut d, chrono::Local::now().date_naive());
        assert_eq!(pairs.len(), 1);
        assert_eq!(
            json!(pairs[0].probe),
            json!({"kind":"rule","require":"verify","forbid":"check"})
        );
        assert!(d["feed_docs"][0]["flags"].is_null());
        pairs[0].flag(&mut d);
        assert_eq!(d["feed_docs"][0]["flags"].as_array().unwrap().len(), 2);
        assert!(d["feed_docs"][1]["flags"].is_null());
    }
    #[test]
    fn inbox_alerts_point_to_visible_lines_and_keep_the_original_snapshot() {
        let body = format!(
            "# 检查\n\n有效至 2025-01-01\n\n{}\n\n---\n来源：Codex\n",
            json!({"agent":"Codex","decisions":[],"session_ref":null})
        );
        let mut d = json!({"hub":{"memory_docs":[{"title":"检查","workspace":"Hub 收件箱","rel_path":"hub-inbox/one.md","content":body}]}});
        inspect(&mut d, NaiveDate::from_ymd_opt(2026, 12, 19).unwrap());
        let doc = &d["hub"]["memory_docs"][0];
        assert_eq!(doc["flags"][0]["line"], 1);
        assert_eq!(doc["content"], body);
    }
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
