use anyhow::{anyhow, Result};

const DEFAULT_SERVICE: &str = "trellis-hub";
const ACCOUNT: &str = "model-api-key";

fn service() -> String {
    std::env::var("TRELLIS_CREDENTIAL_SERVICE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_SERVICE.to_string())
}

fn entry() -> Result<keyring::Entry> {
    keyring::Entry::new(&service(), ACCOUNT)
        .map_err(|error| anyhow!("无法访问 Windows 凭据管理器：{error}"))
}

pub fn save_api_key(api_key: &str) -> Result<()> {
    entry()?
        .set_password(api_key.trim())
        .map_err(|error| anyhow!("保存 API Key 到 Windows 凭据管理器失败：{error}"))
}

pub fn load_api_key() -> Result<Option<String>> {
    match entry()?.get_password() {
        Ok(api_key) => Ok(Some(api_key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(anyhow!(
            "读取 Windows 凭据管理器中的 API Key 失败：{error}"
        )),
    }
}

pub fn has_api_key() -> bool {
    matches!(load_api_key(), Ok(Some(_)))
}

pub fn delete_api_key() -> Result<()> {
    match entry()?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(anyhow!(
            "删除 Windows 凭据管理器中的 API Key 失败：{error}"
        )),
    }
}
