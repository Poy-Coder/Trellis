//! Stateless Chat Completions bridge for the desktop manager. Never load the
//! workspace, dispatch tools, or write the shared assistant's chat history.
use super::{api_error, resolve_model_config, ApiResult};
use crate::AppCtx;
use anyhow::{bail, ensure, Context, Result};
use axum::extract::{rejection::JsonRejection, State};
use axum::Json;
use hub_core::{ModelConfig, ModelSettings};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;

const TOOLS: [&str; 7] = [
    "list_tasks",
    "list_sessions",
    "search_memory",
    "analyze_progress",
    "build_report",
    "locate_session",
    "propose_task_change",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Turn {
    model: String,
    base_url: String,
    protocol: String,
    messages: Vec<Value>,
    tools: Vec<Value>,
}

pub(super) async fn version() -> Json<Value> {
    Json(json!({ "version": 1 }))
}

/// Only called from the companion process on inherited pipes. Never routed over HTTP.
pub(crate) async fn profile_once(ctx: AppCtx, op: String, body: Value) -> ApiResult<Value> {
    if ctx.server.demo {
        return Err(api_error("演示模式不支持外部模型配置"));
    }
    tokio::task::spawn_blocking(move || ctx.store.profile_request(&op, body))
        .await
        .map_err(|_| api_error("模型配置操作异常"))?
        .map(Json)
        .map_err(api_error)
}

pub(crate) async fn turn(
    State(ctx): State<AppCtx>,
    input: Result<Json<Turn>, JsonRejection>,
) -> ApiResult<Value> {
    if ctx.server.demo {
        return Err(api_error("演示模式不调用模型"));
    }
    let Json(request) = input.map_err(|e| {
        (
            e.status(),
            Json(json!({"error":"管理助手请求格式无效或超过 512 KiB"})),
        )
    })?;
    let message = tokio::task::spawn_blocking(move || {
        let saved = ctx.store.model_settings()?;
        let config = request.checked_config(saved)?;
        let config = resolve_model_config(&ctx, config);
        crate::model::manager_completion(&config, &request.messages, request.tools)
    })
    .await
    .map_err(|_| api_error("管理助手模型调用异常"))?
    .map_err(api_error)?;
    Ok(Json(json!({ "message": message })))
}

impl Turn {
    pub(crate) fn profile_message(
        self,
        saved: ModelSettings,
        load_key: impl FnOnce() -> Result<String>,
    ) -> Result<Value> {
        let mut config = self.checked_config(saved)?;
        config.api_key = load_key()?;
        // An HTTP error from a provider may quote its Authorization header.
        let message = crate::model::manager_completion(&config, &self.messages, self.tools)
            .map_err(|_| {
                anyhow::anyhow!("模型调用失败，请检查服务地址、API Key、模型名称和工具支持")
            })?;
        // Some local servers use a one-character placeholder. Do not match it
        // against ordinary text such as JSON field names.
        let quoted = json!(config.api_key).to_string();
        let marker = if config.api_key.len() < 8 {
            &quoted[..]
        } else {
            &quoted[1..quoted.len() - 1]
        };
        ensure!(
            !message.to_string().contains(marker),
            "已拦截包含密钥的模型回复"
        );
        Ok(json!({"message":message}))
    }

    /// Treat the desktop's identity as a precondition, never a destination.
    /// Resolve credentials only after the entire request has been checked.
    fn checked_config(&self, saved: ModelSettings) -> Result<ModelConfig> {
        ensure!(
            !saved.model.trim().is_empty()
                && !saved.base_url.trim().is_empty()
                && !saved.protocol.trim().is_empty(),
            "尚未配置管理助手模型"
        );
        ensure!(
            self.model == saved.model
                && self.base_url == saved.base_url
                && self.protocol == saved.protocol,
            "模型设置已变更，请刷新后再试"
        );
        ensure!(self.tools.len() <= TOOLS.len(), "管理助手工具数量超限");
        let mut names = HashSet::new();
        for tool in &self.tools {
            let name = function_name(tool)?;
            ensure!(names.insert(name), "管理助手工具定义重复");
            let schema = &tool["function"]["parameters"];
            ensure!(
                schema.is_null() || schema.is_object(),
                "工具参数定义格式无效"
            );
        }
        check_messages(&self.messages)?;
        Ok(ModelConfig {
            model: saved.model,
            base_url: saved.base_url,
            protocol: saved.protocol,
            api_key: String::new(),
        })
    }
}

fn function_name(tool: &Value) -> Result<&str> {
    let name = tool["function"]["name"].as_str().context("缺少工具名")?;
    ensure!(
        tool["type"] == "function" && TOOLS.contains(&name),
        "不支持的管理助手工具"
    );
    Ok(name)
}

fn check_messages(messages: &[Value]) -> Result<()> {
    ensure!(
        (1..=96).contains(&messages.len()),
        "管理助手每轮需要 1 至 96 条消息"
    );
    let mut user = false;
    let mut pending = HashSet::new();
    for (i, m) in messages.iter().enumerate() {
        let role = m["role"].as_str().context("缺少消息角色")?;
        let content = m["content"].as_str().is_some_and(|s| !s.trim().is_empty());
        ensure!(pending.is_empty() || role == "tool", "工具调用缺少结果");
        ensure!(
            role == "assistant" || m.get("tool_calls").is_none(),
            "消息角色不能声明工具调用"
        );
        match role {
            "system" if i == 0 && content => {}
            "user" if content => user = true,
            "assistant" => {
                if !m["tool_calls"].is_null() {
                    let calls = m["tool_calls"].as_array().context("工具调用格式无效")?;
                    ensure!(calls.len() <= 32, "单条消息的工具调用过多");
                    for call in calls {
                        function_name(call)?;
                        let id = call["id"].as_str().context("缺少工具调用编号")?;
                        ensure!(
                            !id.trim().is_empty() && pending.insert(id),
                            "工具调用编号无效或重复"
                        );
                    }
                }
                ensure!(content || !pending.is_empty(), "助手消息不能为空");
            }
            "tool" if content => {
                let id = m["tool_call_id"].as_str().context("工具结果缺少调用编号")?;
                ensure!(pending.remove(id), "工具结果与调用不匹配");
            }
            _ => bail!("管理助手消息内容或角色无效"),
        }
    }
    ensure!(pending.is_empty(), "工具调用缺少结果");
    ensure!(
        user && matches!(
            messages.last().and_then(|m| m["role"].as_str()),
            Some("user" | "tool")
        ),
        "管理助手需要用户问题，并以问题或工具结果结束"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> ModelSettings {
        ModelSettings {
            model: "test".into(),
            base_url: "http://127.0.0.1:1".into(),
            protocol: "openai".into(),
            has_key: false,
        }
    }

    fn request() -> Turn {
        let saved = settings();
        let tools = TOOLS
            .iter()
            .map(|name| {
                json!({
                    "type": "function",
                    "function": {"name": name, "parameters": {"type": "object"}}
                })
            })
            .collect();
        Turn {
            base_url: saved.base_url,
            model: saved.model,
            protocol: saved.protocol,
            messages: vec![json!({"role":"user","content":"test"})],
            tools,
        }
    }

    #[tokio::test]
    async fn demo_advertises_capability_without_accepting_turns() {
        let ctx = AppCtx {
            store: std::sync::Arc::new(
                crate::db::Store::open(std::path::Path::new(":memory:"), true).unwrap(),
            ),
            server: hub_core::ServerInfo {
                name: "test".into(),
                version: "test".into(),
                port: 0,
                endpoint: String::new(),
                demo: true,
            },
        };
        assert_eq!(version().await.0, json!({"version":1}));
        for op in ["profiles", "profile-save", "profile-remove", "profile-turn"] {
            assert!(profile_once(ctx.clone(), op.to_string(), Value::Null)
                .await
                .is_err());
        }
        let (_, Json(error)) = turn(State(ctx), Ok(Json(request()))).await.unwrap_err();
        assert_eq!(error["error"], "演示模式不调用模型");
    }

    #[test]
    fn requires_saved_identity_and_known_unique_tools() {
        let mut r = request();
        let cfg = r.checked_config(settings()).unwrap();
        assert!(cfg.api_key.is_empty());
        for field in ["model", "base_url", "protocol"] {
            let mut saved = settings();
            match field {
                "model" => saved.model.push(' '),
                "base_url" => saved.base_url.push('/'),
                _ => saved.protocol = "OPENAI".into(),
            }
            assert!(r.checked_config(saved).is_err());
        }
        r.tools[0] = r.tools[1].clone();
        assert!(r.checked_config(settings()).is_err());
        r.tools[0]["function"]["name"] = json!("create_task");
        assert!(r.checked_config(settings()).is_err());
        r.tools.clear();
        assert!(r.checked_config(settings()).is_ok());
    }

    #[test]
    fn rejects_empty_oversized_and_unpaired_messages() {
        let q = json!({"role":"user","content":"test"});
        assert!(check_messages(&[]).is_err());
        assert!(check_messages(&vec![q.clone(); 97]).is_err());
        assert!(check_messages(&[json!({"role":"user","content":"   "})]).is_err());
        assert!(check_messages(&[json!({"role":"admin","content":"test"}), q.clone()]).is_err());
        let call = json!({"role":"assistant","content":null,"reasoning_content":"fixture",
            "tool_calls":[{"type":"function","id":"a","function":{"name":"list_tasks","arguments":"{}"}}]});
        let mut messages = vec![q, call];
        assert!(check_messages(&messages).is_err());
        messages.push(json!({"role":"tool","tool_call_id":"b","content":"[]"}));
        assert!(check_messages(&messages).is_err());
        messages[2]["tool_call_id"] = json!("a");
        assert!(check_messages(&messages).is_ok());
    }

    #[tokio::test]
    async fn forwards_one_turn_verbatim_with_or_without_tools() {
        // Never call the credential resolver or use any real Hub data.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let mock = |Json(body): Json<Value>| async move {
            let mut message =
                json!({"role":"assistant","content":"ok","reasoning_content":"fixture"});
            if body.get("tools").is_some() {
                message["tool_calls"] = json!([{
                    "id":"call-1", "type":"function",
                    "function":{"name":"list_tasks","arguments":"{}"}
                }]);
                message["content"] = Value::Null;
            }
            message["echo"] = body;
            Json(json!({"choices":[{"message":message}]}))
        };
        let app = axum::Router::new().route("/chat/completions", axum::routing::post(mock));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        tokio::task::spawn_blocking(move || {
            for with_tools in [true, false] {
                let mut r = request();
                if !with_tools {
                    r.tools.clear();
                }
                let mut cfg = r.checked_config(settings()).unwrap();
                cfg.base_url = url.clone();
                let msg =
                    crate::model::manager_completion(&cfg, &r.messages, r.tools.clone()).unwrap();
                assert_eq!(msg["echo"]["messages"], json!(r.messages));
                assert_eq!(msg["reasoning_content"], "fixture");
                if with_tools {
                    assert_eq!(msg["echo"]["tools"], json!(r.tools));
                    assert_eq!(msg["echo"]["tool_choice"], "auto");
                    assert_eq!(msg["tool_calls"][0]["id"], "call-1");
                } else {
                    assert!(msg["echo"].get("tools").is_none());
                    assert!(msg["echo"].get("tool_choice").is_none());
                    assert_eq!(msg["content"], "ok");
                }
            }
        })
        .await
        .unwrap();
        server.abort();
    }
}
