//! Discover only supported model settings files. Never read login sessions,
//! browser data, project configs, backup files or arbitrary credential paths.
use crate::model_endpoint;
use hub_core::ModelConfig;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};

pub(super) struct Choice {
    pub view: Value,
    pub config: Option<ModelConfig>,
}
fn read(home: &Path, name: &str) -> Option<Value> {
    let path = home.join(name);
    let mut bytes = vec![];
    trellis_local::storage::open_regular(&path)
        .ok()?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("").trim()
}
fn key_ok(s: &str) -> bool {
    s.len() >= 8
        && !s.contains(['*', '$', '{', '}', '<', '>', '…'])
        && !s.starts_with("env:")
        && model_endpoint::api_key(s).is_ok()
}
#[derive(Default)]
struct Scan(Vec<Choice>);
impl Scan {
    fn push(&mut self, src: &str, model: &str, url: &str, key: &str, protocol: bool) {
        let Ok(model) = model_endpoint::model(model) else {
            return;
        };
        if self.0.len() >= 160
            || model.len() > 120
            || model.starts_with("sk-")
            || model == key
            || !model
                .chars()
                .all(|c| c.is_alphanumeric() || "-_:./+@ ".contains(c))
        {
            return;
        }
        let Ok(base) = model_endpoint::base_url(url) else {
            return;
        };
        // Don't surface credential-like path segments in the picker.
        if base.split('/').skip(3).any(|segment| {
            segment.len() > 40
                || segment.starts_with("sk-")
                || (!key.is_empty() && segment.contains(key))
        }) {
            return;
        }
        let id = format!(
            "local-{:x}",
            Sha256::digest(json!([src, base, model]).to_string())
        );
        if self.0.iter().any(|c| c.view["id"] == id) {
            return;
        }
        let reason = if !protocol {
            "协议待确认"
        } else if !key_ok(key) {
            "无可直接使用的 API Key"
        } else {
            ""
        };
        let config = reason.is_empty().then(|| ModelConfig {
            base_url: base.clone(),
            model: model.clone(),
            protocol: "openai".into(),
            api_key: key.into(),
        });
        // This fingerprint is never sent to a provider.
        let revision = format!(
            "{:x}",
            Sha256::digest(json!([id, protocol, key]).to_string())
        );
        self.0.push(Choice{view:json!({"id":id,"name":src,"model":model,"base_url":base,"revision":revision,"reason":reason,"available":config.is_some()}),config})
    }
}
fn scan(home: &Path) -> Vec<Choice> {
    let mut s = Scan::default();
    dsh(home, &mut s);
    if let Some(raw) = read(home, ".ecnuclaw/config.json") {
        let m = &raw["model"];
        let url = text(&m["base_url"]);
        s.push(
            "ECNUClaw",
            text(&m["model_name"]),
            url,
            text(&m["api_key"]),
            chat(url),
        );
    }
    if let Some(raw) = read(home, ".workbuddy/models.json") {
        for v in raw
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(&raw))
        {
            let url = text(&v["url"]);
            s.push(
                "WorkBuddy",
                text(&v["id"]),
                url,
                text(&v["apiKey"]),
                chat(url),
            );
        }
    }
    if let Some(raw) = read(home, ".myagents/config.json") {
        let list = &raw["availableProvidersJson"];
        let parsed = if list.is_string() {
            serde_json::from_str(text(list)).unwrap_or(Value::Null)
        } else {
            list.clone()
        };
        for p in parsed.as_array().into_iter().flatten().take(40) {
            let id = text(&p["id"]);
            let url = text(&p["baseUrl"]);
            let key = text(&p["apiKey"]);
            let paired = text(&raw["providerApiKeys"][id]);
            let ok =
                chat(url) && p["authType"] == "api_key" && (paired.is_empty() || paired == key);
            let models = &p["models"];
            for m in std::iter::once(&p["primaryModel"])
                .chain(models.as_array().into_iter().flatten().take(64))
            {
                s.push(
                    "MyAgents",
                    if m.is_string() {
                        text(m)
                    } else {
                        text(&m["model"])
                    },
                    url,
                    key,
                    ok,
                );
            }
        }
    }
    for (name, path) in [
        ("QClaw", ".qclaw/openclaw.json"),
        ("OpenClaw", ".openclaw/openclaw.json"),
    ] {
        if let Some(cfg) = read(home, path) {
            for p in cfg["models"]["providers"]
                .as_object()
                .into_iter()
                .flat_map(|o| o.values())
                .take(32)
            {
                for m in p["models"].as_array().into_iter().flatten().take(40) {
                    s.push(
                        name,
                        text(&m["id"]),
                        text(&p["baseUrl"]),
                        text(&p["apiKey"]),
                        p["api"] == "openai-completions",
                    );
                }
            }
        }
    }
    if let Some(cfg) = read(home, ".config/opencode/opencode.json") {
        for p in cfg["provider"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.values())
            .take(32)
        {
            for m in p["models"]
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys())
                .take(40)
            {
                s.push(
                    "OpenCode",
                    m,
                    text(&p["options"]["baseURL"]),
                    text(&p["options"]["apiKey"]),
                    p["npm"] == "@ai-sdk/openai-compatible",
                );
            }
        }
    }
    s.0.sort_by_key(|c| c.config.is_none());
    s.0
}
// DSH's generated patch has a fixed indentation. Only read explicit
// provider -> apiKeyEnv mappings from llm-pi-ai. No expansion of process
// environment, aliases, shell commands, OAuth records or device grants.
fn dsh(home: &Path, out: &mut Scan) {
    let root = home.join(".dsh");
    if !trellis_local::storage::directory(&root).unwrap_or(false) {
        return;
    }
    let read_settings = |name: &str| -> Option<String> {
        let mut buf = String::new();
        trellis_local::storage::open_regular(&root.join(name))
            .ok()?
            .take(262145)
            .read_to_string(&mut buf)
            .ok()?;
        (buf.len() <= 262144 && !buf.contains('\t')).then_some(buf)
    };
    let Some(keys) = read_settings(".credentials.yaml") else {
        return;
    };
    let refs: Vec<_> = keys
        .lines()
        .skip_while(|x| *x != "refs:")
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .collect();
    if !trellis_local::storage::directory(&root.join("profiles")).unwrap_or(false) {
        return;
    }
    for profile in ["desktop", "headless", "acp", "web"] {
        let Some(cfg) = read_settings(&format!("profiles/{profile}/cordis.patch.yml")) else {
            continue;
        };
        let mut provider = String::new();
        let mut api = "";
        let mut url = "";
        let mut name = "";
        let mut models = vec![];
        let flush =
            |out: &mut Scan, id: &str, api: &str, url: &str, name: &str, models: &[&str]| {
                if id.is_empty()
                    || !name.ends_with("_API_KEY")
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
                {
                    return;
                }
                let prefix = format!("  {name}: ");
                let matches: Vec<_> = refs
                    .iter()
                    .filter_map(|l| l.strip_prefix(&prefix))
                    .collect();
                if matches.len() != 1 {
                    return;
                }
                for m in models {
                    out.push("DSH", m, url, matches[0], api == "openai-completions");
                }
            };
        let mut section = false;
        let mut providers = false;
        for l in cfg.lines() {
            if l.starts_with("- id: ") {
                if section {
                    break;
                }
                section = l == "- id: llm-pi-ai";
                continue;
            }
            if !section {
                continue;
            }
            if l == "    providers:" {
                providers = true;
                continue;
            }
            if !providers {
                continue;
            }
            if !l.trim().is_empty() && !l.starts_with("      ") {
                break;
            }
            if l.starts_with("      ") && !l.starts_with("       ") && l.ends_with(':') {
                flush(out, &provider, api, url, name, &models);
                provider = l.trim().trim_end_matches(':').to_owned();
                api = "";
                url = "";
                name = "";
                models.clear();
            } else if let Some(v) = l.strip_prefix("        apiKeyEnv: ") {
                name = v
            } else if let Some(v) = l.strip_prefix("        api: ") {
                api = v
            } else if let Some(v) = l.strip_prefix("        baseURL: ") {
                url = v
            } else if let Some(v) = l.strip_prefix("          - id: ") {
                models.push(v)
            }
        }
        flush(out, &provider, api, url, name, &models);
    }
}
fn chat(url: &str) -> bool {
    let u = url.trim_end_matches('/');
    u.ends_with("/v1") || u.ends_with("/openai") || u.ends_with("/chat/completions")
}
pub(super) fn list() -> Vec<Choice> {
    std::env::home_dir().map(|h| scan(&h)).unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_does_not_export_credentials() {
        let mut s = Scan::default();
        s.push(
            "Example",
            "m",
            "https://example.org/v1",
            "test-private-slot",
            true,
        );
        s.push(
            "Example",
            "m",
            "https://example.org/v1",
            "test-private-slot",
            true,
        );
        s.push(
            "Example",
            "m",
            "https://example.org/v1?key=secret",
            "test-private-slot",
            true,
        );
        s.push("Example", "other", "https://example.org/v1", "****", false);
        assert_eq!(s.0.len(), 2);
        assert!(!s.0[0].view.to_string().contains("test-private-slot"));
        assert!(s.0[0].config.is_some() && s.0[1].config.is_none());
    }
    #[test]
    #[ignore = "reads local model metadata, no network"]
    fn count_local_choices() {
        let mut n = std::collections::BTreeMap::new();
        for c in list() {
            let k = (text(&c.view["name"]).to_string(), c.config.is_some());
            *n.entry(k).or_insert(0usize) += 1;
        }
        println!("model_options={n:?}");
    }
}
