use anyhow::{anyhow, Result};

const DEFAULT_SERVICE: &str = "trellis-hub";
const ACCOUNT: &str = "model-api-key";
#[cfg(target_os = "macos")]
const VAULT: &str = "macOS 钥匙串";
#[cfg(windows)]
const VAULT: &str = "Windows 凭据管理器";
#[cfg(not(any(windows, target_os = "macos")))]
const VAULT: &str = "系统凭据库";

fn service() -> String {
    std::env::var("TRELLIS_CREDENTIAL_SERVICE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_SERVICE.to_string())
}

fn entry(account: &str) -> Result<keyring::Entry> {
    // keyring falls back to an in-memory mock on unsupported targets. A
    // successful write there would vanish before the next Hub invocation.
    anyhow::ensure!(
        cfg!(any(windows, target_os = "macos")),
        "当前平台尚未接入系统凭据库"
    );
    keyring::Entry::new(&service(), account).map_err(|_| anyhow!("无法访问{VAULT}"))
}

pub(crate) fn load(account: &str) -> Result<Option<String>> {
    match entry(account)?.get_password() {
        Ok(api_key) => Ok(Some(api_key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(anyhow!("无法读取模型密钥，请检查{VAULT}")),
    }
}

pub(crate) fn set(account: &str, key: Option<&str>) -> Result<()> {
    let entry = entry(account)?;
    if let Some(key) = key {
        return entry
            .set_password(key)
            .map_err(|_| anyhow!("无法保存模型密钥，请检查{VAULT}"));
    }
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(anyhow!("无法删除模型密钥，请检查{VAULT}")),
    }
}

pub fn save_api_key(api_key: &str) -> Result<()> {
    set(ACCOUNT, Some(api_key.trim()))
}

pub fn load_api_key() -> Result<Option<String>> {
    load(ACCOUNT)
}

pub fn has_api_key() -> bool {
    matches!(load_api_key(), Ok(Some(_)))
}

pub fn delete_api_key() -> Result<()> {
    set(ACCOUNT, None)
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;

    // Constructing a handle does not access a stored password or trigger
    // a Keychain prompt. This is safe to run on a headless macOS builder.
    #[test]
    fn model_keys_use_native_persistent_credentials() -> Result<()> {
        let handle = entry("trellis-credential-type-check")?;
        #[cfg(windows)]
        assert!(handle
            .get_credential()
            .is::<keyring::windows::WinCredential>());
        #[cfg(target_os = "macos")]
        assert!(handle
            .get_credential()
            .is::<keyring::macos::MacCredential>());
        Ok(())
    }
}
