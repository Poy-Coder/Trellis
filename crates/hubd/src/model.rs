//! The sole outbound model transport. It accepts a verified, consented
//! profile and cannot see the task store or dispatch tools.
use anyhow::{ensure, Context, Result};
use hub_core::ModelConfig;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_REPLY: u64 = 2 * 1024 * 1024;

// Keep the status code typed. Background tasks must not depend on the
// localized wording of a provider error to decide whether to pause.
#[derive(Debug)]
pub(crate) struct HttpStatus(pub u16);

impl std::fmt::Display for HttpStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "模型返回 HTTP {}", self.0)
    }
}
impl std::error::Error for HttpStatus {}

pub(crate) fn manager_completion(
    config: &ModelConfig,
    messages: &[Value],
    tools: Vec<Value>,
) -> Result<Value> {
    completion(config, messages, tools, false)
}

pub(crate) fn project_completion(config: &ModelConfig, messages: &[Value]) -> Result<Value> {
    completion(config, messages, vec![], true)
}
fn completion(
    config: &ModelConfig,
    messages: &[Value],
    tools: Vec<Value>,
    project: bool,
) -> Result<Value> {
    let base = crate::model_endpoint::base_url(&config.base_url)?;
    ensure!(config.protocol == "openai", "模型协议无效");
    let mut body = json!({"model":crate::model_endpoint::model(&config.model)?,
        "messages":messages,"temperature":0.2,"stream":false});
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools);
        body["tool_choice"] = json!("auto");
    }
    if project {
        body["max_tokens"] = json!(2600);
        body["temperature"] = json!(0);
    }
    let agent = model_agent(90, crate::model_endpoint::loopback(&base));
    let mut request = agent
        .post(endpoint(&base))
        .header("User-Agent", "Trellis/1.0");
    let key = crate::model_endpoint::api_key(&config.api_key)?;
    if !key.is_empty() {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let mut response = request
        .send_json(&body)
        .map_err(|_| anyhow::anyhow!("模型连接失败"))?;
    ensure!(
        response.status().is_success(),
        HttpStatus(response.status().as_u16())
    );
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_REPLY)
        .read_to_vec()
        .map_err(|_| anyhow::anyhow!("模型响应中断或过大"))?;
    parse_message(&bytes)
}

fn parse_message(bytes: &[u8]) -> Result<Value> {
    ensure!(bytes.len() as u64 <= MAX_REPLY, "模型响应过大");
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("模型响应格式错误"))?;
    ensure!(value.get("error").is_none(), "模型服务返回错误");
    let message = value
        .pointer("/choices/0/message")
        .context("模型响应缺少消息")?;
    ensure!(message["role"] == "assistant", "模型回复角色无效");
    Ok(message.clone())
}

fn endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/chat/completions")
    }
}

fn model_agent(timeout_secs: u64, local: bool) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let configuration = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .max_redirects(0)
        .tls_config(tls);
    let configuration = if local {
        configuration.proxy(None)
    } else {
        configuration
    };
    configuration.build().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_bounded_complete_assistant_replies_are_accepted() {
        let valid = br#"{"choices":[{"message":{"role":"assistant","content":"ok"}}]}"#;
        assert_eq!(parse_message(valid).unwrap()["content"], "ok");
        let mut big = valid.to_vec();
        big.resize(MAX_REPLY as usize + 1, b' ');
        assert!(parse_message(&big).is_err());
        for invalid in [
            "{",
            "null",
            "{}",
            r#"{"choices":[null]}"#,
            r#"{"choices":[{"message":{"role":"user"}}]}"#,
            r#"{"error":{},"choices":[{"message":{"role":"assistant"}}]}"#,
        ] {
            assert!(parse_message(invalid.as_bytes()).is_err());
        }
        let base = "https://example.test/v1";
        assert_eq!(endpoint(base), endpoint(&endpoint(base)));
    }
}
