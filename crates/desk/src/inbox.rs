//! Keep the Hub's handoff metadata out of user-facing suggestions and snapshots.
use crate::records::{rows, text};
use serde_json::{json, Value};
use std::borrow::Cow;

// The Hub stores both older prose and a serialized MCP object in the same field.
pub(crate) fn detail(raw: &str) -> Value {
    let raw = raw.trim();
    serde_json::from_str(raw).unwrap_or_else(|_| {
        if raw.starts_with('{') || raw.starts_with("[{") {
            Value::Null
        } else {
            json!(raw)
        }
    })
}

pub(crate) fn supplement<'a>(data: &'a Value, heading: &'a str, summary: &'a str) -> Vec<String> {
    let mut lines = vec![];
    let mut seen = std::collections::HashSet::from([heading.trim(), summary.trim()]);
    let mut add = |label: &str, value: &'a Value| {
        let s = text(value).trim();
        if !s.is_empty() && seen.insert(s) {
            lines.push(format!("{label}{s}"));
        }
    };
    add("", data);
    for (key, label) in [
        ("objective", "目标 · "),
        ("reason", "原因 · "),
        ("next_action", "下一步 · "),
        ("decisions", "决定 · "),
        ("open_questions", "待确认 · "),
        ("suggested_tasks", "建议任务 · "),
    ] {
        let value = &data[key];
        add(label, value);
        for item in rows(value) {
            add(label, item);
        }
    }
    lines
}

// Accepted memories are immutable. Render only the generated Hub paragraph
// differently, leaving source notes, user-authored JSON and MCP reads intact.
pub(crate) fn memory_body(doc: &Value) -> Cow<'_, str> {
    let body = text(&doc["content"]);
    if doc["workspace"] != "Hub 收件箱" || !text(&doc["rel_path"]).starts_with("hub-inbox/") {
        return Cow::Borrowed(body);
    }
    let heading = text(&doc["title"]);
    let body = body
        .strip_prefix(&format!("# {heading}\n\n"))
        .unwrap_or(body);
    // Only the last paragraph before the generated references/footer is metadata.
    let main = body
        .rsplit_once("\n\n---\n来源：")
        .map_or(body, |(main, _)| main);
    let (main, refs) = main.rsplit_once("\n\n## 证据\n\n").unwrap_or((main, ""));
    let Some((summary, raw)) = main.rsplit_once("\n\n") else {
        return Cow::Borrowed(body);
    };
    let data = detail(raw);
    if data.get("agent").is_none() || data.get("decisions").is_none() {
        return Cow::Borrowed(body);
    }
    let mut parts = vec![summary.to_owned()];
    parts.extend(supplement(&data, heading, summary));
    if !refs.trim().is_empty() {
        parts.push(format!("依据\n{}", refs.trim()));
    }
    Cow::Owned(parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_readable_text_survives() {
        let extra = |raw| supplement(&detail(raw), "检查工作区", "先备份");
        for raw in [
            "",
            "null",
            "{}",
            "[]",
            r#"{"agent":"Codex","reason":null}"#,
            r#"{"next_action":"先备份","decisions":[],"branch_id":"private"}"#,
            r#"{"agent":"broken"#,
        ] {
            assert!(extra(raw).is_empty());
        }
        assert_eq!(extra("  旧记录补充  "), ["旧记录补充"]);
        assert_eq!(
            extra(
                r#"{"reason":"检查工作区","decisions":[" 先备份 ","保留原件","保留原件"],
            "open_questions":["何时复核？",null,{"key":"secret"}],"suggested_tasks":["校验备份"]}"#
            ),
            [
                "决定 · 保留原件",
                "待确认 · 何时复核？",
                "建议任务 · 校验备份"
            ]
        );
    }

    #[test]
    fn only_the_generated_memory_envelope_is_reformatted() {
        let summary = "{\"agent\":\"example\",\"decisions\":[\"sample\"]}\n\n正文";
        let raw = format!("# 标题\n\n{summary}\n\n{}\n\n## 证据\n\n- docs/REUSE.md\n\n---\n来源：Codex · Hub 收件箱 · 时间 · 置信度 未标注\n",
            json!({"agent":"Codex","decisions":["保留原件"],"open_questions":null,"session_ref":"private"}));
        let mut doc = json!({"workspace":"Hub 收件箱","rel_path":"hub-inbox/in-test.md","title":"标题","content":raw});
        assert_eq!(
            memory_body(&doc),
            format!("{summary}\n\n决定 · 保留原件\n\n依据\n- docs/REUSE.md")
        );
        assert_eq!(doc["content"], raw);
        doc["workspace"] = json!("本地笔记");
        assert_eq!(memory_body(&doc), raw);
    }
}
