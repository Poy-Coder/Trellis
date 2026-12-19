//! Compile the same ordered registry into the Hub, desktop and web bundle.
//! Existing registrations keep their identity, permissions and credentials.
use std::sync::LazyLock;

#[derive(serde::Deserialize)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub description: String,
    pub accent: String,
    pub capabilities: Vec<String>,
    pub model_hint: String,
    pub mcp: bool,
}

pub static BUILTINS: LazyLock<Vec<Client>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../clients.json")).expect("invalid built-in client registry")
});

pub fn builtin(id: &str) -> Option<&'static Client> {
    BUILTINS.iter().find(|c| c.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{custom_mcp, supports_handoff, supports_mcp};

    #[test]
    fn registry_distinguishes_local_handoff_from_mcp() {
        let mut ids = std::collections::HashSet::new();
        for client in BUILTINS.iter() {
            let id = &client.id;
            assert!(!id.is_empty() && !client.name.is_empty() && ids.insert(id));
            assert!(supports_handoff(id) && !custom_mcp(id));
            assert_eq!(supports_mcp(id), id != "doubao");
        }
        assert!(!supports_handoff("feed"));
        assert!(!supports_mcp("mcp-abc"));
    }
}
