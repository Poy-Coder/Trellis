//! Borrow optional display fields from an already decoded desktop snapshot.
//! Required input fields are validated by each adapter at ingestion.
use serde_json::Value;

pub(crate) fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub(crate) fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    text(&v[key])
}

pub(crate) const MCP_REFERENCE: &str = "来自 MCP 任务引用";

pub(crate) fn is_task_reference(session: &Value) -> bool {
    field(session, "detail").starts_with(MCP_REFERENCE)
}
