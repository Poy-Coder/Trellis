//! V2 contract only. An unavailable Vault must never acknowledge a write.
use crate::AppCtx;
use serde_json::{json, Value};
#[path = "mcp_transport.rs"]
mod transport;
pub(crate) use transport::{bearer_token, endpoint, unauthorized, PATH, PATH_SLASH};

fn tool_definitions() -> Vec<Value> {
    let text = json!({"type":"string"});
    let list = json!({"type":"array","items":text});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
        "name":name,"description":description,
        "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}
        })
    };
    vec![
        tool(
            "get_briefing",
            "L0 · 获取原端待核对清单、未确认清理通知及已验证经验标题",
            json!({"project":text,"query":text}),
            &[],
        ),
        tool(
            "ack_cleanup_notice",
            "回报已执行的清单并触发本机复核，或确认收到清理通知",
            json!({"cleanup_ids":{"type":"array","items":text,"minItems":1},"memory_updated":{"type":"boolean"}}),
            &["cleanup_ids"],
        ),
        tool(
            "search_experiences",
            "L1 · 检索已验证经验的触发场景与摘要",
            json!({"query":text,"project":text,"tags":list}),
            &[],
        ),
        tool(
            "read_experience",
            "L2 · 阅读已验证经验的完整正文和出处",
            json!({"id":text}),
            &["id"],
        ),
        tool(
            "search_work_history",
            "检索跨设备会话、项目档案与原生记忆",
            json!({"query":text,"project":text,"agent":text,"device":text,"since":text,"until":text}),
            &[],
        ),
        tool(
            "propose_experience",
            "提交经验草稿，等待用户确认",
            json!({"title":text,"markdown":text,"tags":list,"project":text,"session_id":text}),
            &["title", "markdown"],
        ),
    ]
}
