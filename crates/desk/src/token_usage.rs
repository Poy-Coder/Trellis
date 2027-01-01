//! Normalize only reported counters. Missing required or malformed fields
//! invalidate the measurement without discarding the underlying session.
use serde_json::Value;
use trellis_local::vault::TokenUsage;

fn optional(v: &Value, key: &str) -> Option<u64> {
    v.get(key).map_or(Some(0), Value::as_u64)
}

fn measured(
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    total: u64,
) -> Option<TokenUsage> {
    (cache_read <= input && cache_write <= input && total >= input.max(output)).then_some(
        TokenUsage {
            input,
            output,
            cache_read,
            cache_write,
            total,
        },
    )
}

pub fn codex(v: &Value) -> Option<TokenUsage> {
    measured(
        v["input_tokens"].as_u64()?,
        v["output_tokens"].as_u64()?,
        optional(v, "cached_input_tokens")?,
        optional(v, "cache_write_input_tokens")?,
        v["total_tokens"].as_u64()?,
    )
}

pub fn claude(v: &Value) -> Option<TokenUsage> {
    let read = optional(v, "cache_read_input_tokens")?;
    let write = optional(v, "cache_creation_input_tokens")?;
    let input = v["input_tokens"]
        .as_u64()?
        .checked_add(read)?
        .checked_add(write)?;
    let output = v["output_tokens"].as_u64()?;
    measured(input, output, read, write, input.checked_add(output)?)
}

pub fn gemini(v: &Value) -> Option<TokenUsage> {
    let input = v["input"].as_u64()?.checked_add(optional(v, "tool")?)?;
    let output = v["output"]
        .as_u64()?
        .checked_add(optional(v, "thoughts")?)?;
    measured(
        input,
        output,
        optional(v, "cached")?,
        0,
        v["total"].as_u64()?,
    )
}

pub fn opencode(v: &Value) -> Option<TokenUsage> {
    let read = optional(&v["cache"], "read")?;
    let write = optional(&v["cache"], "write")?;
    let input = v["input"].as_u64()?.checked_add(read)?.checked_add(write)?;
    let output = v["output"]
        .as_u64()?
        .checked_add(optional(v, "reasoning")?)?;
    let total = match v.get("total") {
        Some(t) => t.as_u64()?,
        None => input.checked_add(output)?,
    };
    measured(input, output, read, write, total)
}

#[test]
fn reject_unusable_or_ambiguous_counters() {
    use serde_json::json;
    for parse in [codex, claude, opencode, gemini] {
        assert_eq!(parse(&json!({"content":"a long message","total":31})), None);
    }
    assert_eq!(claude(&json!({"input_tokens":5,"output_tokens":-1})), None);
    assert_eq!(
        codex(
            &json!({"input_tokens":4,"cached_input_tokens":7,"output_tokens":1,"total_tokens":5})
        ),
        None
    );
    assert_eq!(
        gemini(&json!({"input":u64::MAX,"tool":1,"output":1,"total":1})),
        None
    );
}
