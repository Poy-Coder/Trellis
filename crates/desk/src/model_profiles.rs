//! The Hub owns both named and shared profiles and their grants. The
//! desktop only projects safe presentation fields and rejects stale clicks.
use super::identity;
use crate::App;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

use trellis_local::model_endpoint;

fn public_profile(raw: &Value) -> Result<Value> {
    let id = raw["id"].as_str().context("缺少配置编号")?;
    let endpoint = raw["base_url"].as_str().unwrap_or_default();
    let valid = model_endpoint::base_url(endpoint).is_ok() && raw["protocol"] == "openai";
    let model =
        model_endpoint::model(raw["model"].as_str().unwrap_or_default()).unwrap_or_default();
    let configured = valid && !model.is_empty() && raw["has_key"] == true;
    let mut view = json!({
        "id":id,"name":model_endpoint::name(raw["name"].as_str().unwrap_or_default())?,
        "base_url":if valid {endpoint} else {""},
        "protocol":"openai","model":model,
        "revision":raw["revision"].as_str().context("缺少版本")?,
        "has_key":raw["has_key"]==true,"configured":configured,"legacy":false,
        "trusted":configured && raw["trusted"]==true,
    });
    view["identity"] = json!(identity(&view));
    Ok(view)
}

fn list(result: &Value) -> Result<Value> {
    let mut all = result["profiles"]
        .as_array()
        .context("模型配置格式无效")?
        .iter()
        .map(public_profile)
        .collect::<Result<Vec<_>>>()?;
    all.sort_by_key(|p| p["id"] != "hub");
    let mut shared = all
        .first()
        .filter(|p| p["id"] == "hub")
        .context("找不到默认模型配置")?
        .clone();
    shared["profiles"] = json!(all);
    Ok(shared)
}

impl App {
    fn list_profiles(&self) -> Result<Value> {
        list(&self.hub_request("manager/profiles", None)?)
    }

    pub(super) fn selected_profile(&self, id: &str) -> Result<Value> {
        self.list_profiles()?["profiles"]
            .as_array()
            .and_then(|all| all.iter().find(|p| p["id"] == id))
            .cloned()
            .context("当前模型设置已变更，请重新选择配置")
    }

    pub(super) fn profile_command(&self, op: &str, p: &Value) -> Result<Value> {
        let (mode, body) = match op {
            "manager-info" => return self.list_profiles(),
            "manager-trust" => {
                let enabled = p["trusted"].as_bool().context("请确认授权选项")?;
                let key = p["identity"].as_str().context("请选择模型")?;
                let profiles = self.list_profiles()?;
                let current = profiles["profiles"]
                    .as_array()
                    .and_then(|all| all.iter().find(|m| m["identity"] == key))
                    .context("配置已更改，请重新选择")?;
                ensure!(
                    !enabled || current["configured"] == true,
                    "请先完善模型配置"
                );
                (
                    "profile-trust",
                    json!({"id":current["id"],"revision":current["revision"],"trusted":enabled}),
                )
            }
            "manager-profile-save" => ("profile-save", p.clone()),
            "manager-profile-remove" => ("profile-remove", p.clone()),
            _ => bail!("未知模型操作"),
        };
        let out =
            list(&self.hub_request("manager/profiles", Some(&json!({"op":mode,"body":body})))?)?;
        self.turns.lock().unwrap().retain(|_, t| {
            out["profiles"].as_array().is_some_and(|all| {
                all.iter()
                    .any(|m| m["trusted"] == true && m["identity"] == t.identity)
            })
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consent_requires_an_explicit_hub_grant_and_valid_configuration() -> Result<()> {
        let mut raw = json!({"id":"hub","name":"测试","protocol":"openai","model":"demo","base_url":"https://example.invalid/v1","revision":"1","api_key":"not-returned","has_key":true});
        let item = public_profile(&raw)?;
        assert!(!item.to_string().contains("not-returned"));
        assert_eq!(item["trusted"], false);
        raw["trusted"] = json!(true);
        assert_eq!(public_profile(&raw)?["trusted"], true);
        raw["revision"] = json!("2");
        assert_ne!(item["identity"], public_profile(&raw)?["identity"]);
        raw["base_url"] = json!("https://example.invalid/v1?private");
        let invalid = public_profile(&raw)?;
        assert_eq!(invalid["base_url"], "");
        assert_eq!(invalid["trusted"], false);
        Ok(())
    }
}
