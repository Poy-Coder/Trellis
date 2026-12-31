//! Signed desktop requests call the configured model directly. Optional previews
//! reuse the same preparation and only retain the compact, sanitized messages.
use crate::{
    api::{api_error, ApiResult},
    AppCtx,
};
use anyhow::{ensure, Context, Result};
use axum::{extract::State, Json};
use hub_core::ModelConfig;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use trellis_local::review::{self, Input};
#[derive(Default)]
pub(crate) struct Previews(Mutex<HashMap<String, Pending>>);
struct Pending {
    messages: Value,
    input: Input,
    profile: String,
    revision: String,
    created: Instant,
}
#[derive(Deserialize)]
pub(crate) struct Request {
    profile: String,
    revision: String,
    input: Input,
}
#[derive(Deserialize)]
pub(crate) struct Approval {
    preview_id: String,
    confirmed: Option<bool>,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Generate {
    Preview(Approval),
    Direct(Request),
}
impl Request {
    fn prepare(mut self, vault: &trellis_local::vault::Vault) -> Result<Pending> {
        let messages = review::preview(vault, &self.input)?;
        // Only identifiers and document names are needed to apply results.
        match &mut self.input {
            Input::Digest { turns, .. } | Input::Experience { turns, .. } => turns.clear(),
            Input::Documents { files } => {
                for file in files {
                    file.excerpt = String::new();
                }
            }
            _ => {}
        }
        Ok(Pending {
            messages,
            input: self.input,
            profile: self.profile,
            revision: self.revision,
            created: Instant::now(),
        })
    }
}
impl Previews {
    fn put(&self, data: Pending) -> Result<String> {
        let mut entries = self.0.lock().unwrap();
        entries.retain(|_, p| p.created.elapsed() < Duration::from_secs(900));
        ensure!(entries.len() < 12, "预览缓存已满");
        let id = uuid::Uuid::new_v4().to_string();
        entries.insert(id.clone(), data);
        Ok(id)
    }
    fn consume(&self, a: Approval) -> Result<Pending> {
        let data = self
            .0
            .lock()
            .unwrap()
            .remove(&a.preview_id)
            .context("预览不存在或已使用")?;
        ensure!(
            a.confirmed != Some(false) && data.created.elapsed() < Duration::from_secs(900),
            "预览已取消或过期"
        );
        Ok(data)
    }
}
pub(crate) async fn preview(
    State(ctx): State<AppCtx>,
    Json(req): Json<Request>,
) -> ApiResult<Value> {
    if ctx.server.demo {
        return Err(api_error("演示模式不发送资料"));
    }
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let list = ctx.store.profile_request("profiles", Value::Null)?;
        let profile = list["profiles"]
            .as_array()
            .context("配置不可用")?
            .iter()
            .find(|p| {
                p["id"] == req.profile && p["revision"] == req.revision && p["trusted"] == true
            })
            .context("请选择授权模型")?;
        let pending = req.prepare(&ctx.vault)?;
        let messages = pending.messages.clone();
        let id = ctx.previews.put(pending)?;
        Ok(json!({"preview_id":id,"messages":messages,"destination":profile}))
    })
    .await
    .map_err(api_error)?
    .map(Json)
    .map_err(api_error)
}
pub(crate) async fn generate(
    State(ctx): State<AppCtx>,
    Json(request): Json<Generate>,
) -> ApiResult<Value> {
    if ctx.server.demo {
        return Err(api_error("演示模式不发送资料"));
    }
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let data = match request {
            Generate::Preview(a) => ctx.previews.consume(a)?,
            Generate::Direct(req) => req.prepare(&ctx.vault)?,
        };
        let config = ctx.store.review_config(&data.profile, &data.revision)?;
        let response = send(&config, &data.messages)?;
        review::accept(&ctx.vault, &data.input, &response)
    })
    .await
    .map_err(api_error)?
    .map(Json)
    .map_err(api_error)
}
fn send(config: &ModelConfig, messages: &Value) -> Result<String> {
    let base = crate::model_endpoint::base_url(&config.base_url)?;
    let key = crate::model_endpoint::api_key(&config.api_key)?;
    let body = json!({"model":crate::model_endpoint::model(&config.model)?,"messages":messages,"temperature":0.2,"stream":false,"max_tokens":4096});
    let mut response = model_agent(90, crate::model_endpoint::loopback(&base))
        .post(endpoint(&base))
        .header("Authorization", format!("Bearer {key}"))
        .send_json(&body)
        .map_err(|_| anyhow::anyhow!("模型连接失败"))?;
    ensure!(response.status().is_success(), "模型请求失败");
    let bytes = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_to_vec()
        .map_err(|_| anyhow::anyhow!("模型回复过大"))?;
    let v: Value = serde_json::from_slice(&bytes).context("模型响应无效")?;
    let msg = &v["choices"][0]["message"];
    ensure!(
        v.get("error").is_none() && msg["role"] == "assistant",
        "模型回复无效"
    );
    let content = msg["content"].as_str().context("缺少回复正文")?;
    ensure!(
        key.is_empty() || !content.contains(key),
        "模型回复包含凭据，拒绝保存"
    );
    Ok(content.to_owned())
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
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    #[test]
    fn direct_model_request_matches_optional_single_use_preview() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let vault = trellis_local::vault::Vault::open(tmp.path())?;
        let input = Input::Experience {
            additional: vec![],
            source: hub_core::SourceRef {
                agent: "dsh".into(),
                device: vault.device.clone(),
                date: "2026-04-08".into(),
                session_id: "s".into(),
            },
            project: "net".into(),
            turns: vec![
                review::Turn {
                    role: "user".into(),
                    text: "不对，检查中间证书\npassword=never-send".into(),
                },
                review::Turn {
                    role: "assistant".into(),
                    text: "证书链验证通过".into(),
                },
            ],
        };
        let queue = Previews::default();
        let messages = review::preview(&vault, &input)?;
        let prepare = || {
            let req = Request {
                profile: "p".into(),
                revision: "r".into(),
                input: input.clone(),
            };
            queue.put(req.prepare(&vault)?)
        };
        let cancelled = prepare()?;
        assert!(queue
            .consume(Approval {
                preview_id: cancelled.clone(),
                confirmed: Some(false)
            })
            .is_err());
        assert!(queue
            .consume(Approval {
                preview_id: cancelled,
                confirmed: Some(true)
            })
            .is_err());
        let id = prepare()?;
        let approval = || serde_json::from_value::<Approval>(json!({"preview_id":id})).unwrap();
        let pending = queue.consume(approval())?;
        assert!(queue.consume(approval()).is_err());
        assert!(vault.cards()?.is_empty());
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let config = ModelConfig {
            base_url: format!("http://{}", listener.local_addr()?),
            model: "local".into(),
            protocol: "openai".into(),
            api_key: "demo-creds".into(),
        };
        let server = std::thread::spawn(move || -> Result<()> {
            let (mut stream, _) = listener.accept()?;
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            let mut read = BufReader::new(&stream);
            let mut header = String::new();
            while !header.ends_with("\r\n\r\n") {
                ensure!(
                    read.read_line(&mut header)? > 0 && header.len() < 8192,
                    "invalid request"
                );
            }
            assert!(header.starts_with("POST /chat/completions "));
            assert!(header
                .to_lowercase()
                .contains("authorization: bearer demo-creds"));
            let len = header
                .to_lowercase()
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap()
                .parse::<usize>()?;
            let mut data = vec![0; len];
            read.read_exact(&mut data)?;
            let value: Value = serde_json::from_slice(&data)?;
            assert_eq!(value["messages"], messages);
            assert!(!value.to_string().contains("never-send"));
            let response=json!({"choices":[{"message":{"role":"assistant","content":r#"[{"title":"证书链","markdown":"核对中间证书"}]"#}}]}).to_string();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len())?;
            Ok(())
        });
        let request: Generate =
            serde_json::from_value(json!({"profile":"p","revision":"r","input":input}))?;
        let Generate::Direct(req) = request else {
            panic!("expected direct request")
        };
        let direct = req.prepare(&vault)?;
        assert_eq!(direct.messages, pending.messages);
        assert!(!serde_json::to_string(&pending.input)?.contains("never-send"));
        let answer = send(&config, &direct.messages)?;
        server.join().unwrap()?;
        review::accept(&vault, &direct.input, &answer)?;
        assert_eq!(vault.cards()?[0].status, hub_core::ExperienceStatus::Draft);
        Ok(())
    }
}
