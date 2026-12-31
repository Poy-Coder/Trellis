//! Privacy filters for session titles and historical transcripts.
pub(crate) use trellis_local::privacy::safe_text;

pub(crate) fn request_label(text: &str) -> Option<String> {
    ordinary_request(text).then(|| {
        text.trim()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect()
    })
}

// Ignore legacy maintenance prompts in historical usage counts.
pub(crate) fn maintenance_order(text: &str) -> bool {
    text.trim_start()
        .strip_prefix("Trellis 工单 ")
        .and_then(|s| s.strip_prefix("cap-").or_else(|| s.strip_prefix("job-")))
        .and_then(|s| s.split_once(" · "))
        .is_some_and(|(id, _)| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(crate) fn public_message(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty()
        || maintenance_order(t)
        || !safe_text(t)
        || t.starts_with(['<', '{', '[', '/', '#', '>'])
    {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    !["://", ":\\", "\\\\", "/users/", "/home/", "/mnt/", "@", "api key",
        "authorization", "cookie", "token:", "token =", "private_key", "tool_result",
        "function_call", "stdout:", "stderr:", "system:", "developer:", "message type:",
        "ignore previous", "忽略之前", "忽略以上", "开发者指令", "系统提示词",
        "凭据", "令牌", "银行卡", "身份证", "手机号码", "住址", "私钥"]
        .iter().any(|p| lower.contains(p))
        && !t.split(|c:char|!c.is_ascii_digit()).any(|v|v.len()>=10)
        && !t.chars().any(|ch| matches!(ch, '\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
pub(crate) use public_message as ordinary_request;
pub fn envelope(raw: &str) -> bool {
    let s = raw.trim();
    s.starts_with("<heartbeat>")
        && s.ends_with("</heartbeat>")
        && s.contains("<automation_id>")
        && (s.contains("<current_time_iso>") || s.contains("<decision>"))
}
