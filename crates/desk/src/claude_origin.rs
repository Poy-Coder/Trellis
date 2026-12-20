//! A Claude project directory is shared storage, not proof of the producing
//! client. Only structured top-level fields and native indexes may identify it.
use super::{desktop, Record};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Default)]
pub(crate) struct Index {
    desktop: HashSet<String>,
    myagents: HashMap<String, String>,
}

type File = (SystemTime, String, PathBuf);

impl Index {
    pub(super) fn new(records: &[desktop::Entry]) -> Self {
        Self {
            desktop: records
                .iter()
                .map(|r| r.session.id.to_ascii_lowercase())
                .collect(),
            myagents: crate::myagents::sdk_workspaces(),
        }
    }

    pub(crate) fn for_home(home: &Path) -> Self {
        let root = crate::client_dirs::claude_roots()
            .ok()
            .filter(|r| r.projects_home.as_deref() == Some(home))
            .and_then(|r| r.index);
        Self::new(&desktop::read(root.as_deref()).unwrap_or_default())
    }

    pub(crate) fn policy(&self, id: &str) -> Policy<'_> {
        let key = id.to_ascii_lowercase();
        Policy {
            desktop: self.desktop.contains(&key),
            myagents: self.myagents.get(&key).map(String::as_str),
        }
    }

    // Filter before the recency window. A busy SDK must not push the
    // user's own older terminal or Desktop sessions out of that window.
    pub(crate) fn files(
        &self,
        home: &Path,
        limit: usize,
        excluded: &mut HashSet<String>,
    ) -> anyhow::Result<Vec<File>> {
        let mut files = crate::cli::project_transcripts(&home.join("projects"), |id| {
            id.len() == 36 && uuid::Uuid::try_parse(id).is_ok()
        })?;
        files.sort_unstable_by(|a, b| b.cmp(a));
        let mut result = Vec::new();
        for file in files.into_iter().take(2048) {
            let (_, id, path) = &file;
            let policy = self.policy(id);
            let skip = crate::file_cache::read(path, "claude-origin", policy, || {
                let file = trellis_local::storage::open_regular(path).ok()?;
                let (bytes, _) =
                    crate::transcripts::sample_parts(file, 8 * 1024, 16 * 1024).ok()?;
                Some(policy.foreign_only(id, &bytes))
            });
            if skip == Some(true) {
                excluded.insert(id.clone());
                continue;
            }
            result.push(file);
            if result.len() == limit {
                break;
            }
        }
        // A second project can contain a genuine continuation with the same UUID.
        for (_, id, _) in &result {
            excluded.remove(id);
        }
        Ok(result)
    }
}

#[derive(Default, Clone, Copy, Hash)]
pub(crate) struct Policy<'a> {
    desktop: bool,
    myagents: Option<&'a str>,
}

// Compare paths as data. Do not resolve a path obtained from a transcript.
fn same_directory(a: &str, b: &str) -> bool {
    if a.starts_with('/') && b.starts_with('/') {
        return a.trim_end_matches('/') == b.trim_end_matches('/');
    }
    let drive = |s: &str| {
        matches!(
            s.as_bytes(),
            [b'a'..=b'z' | b'A'..=b'Z', b':', b'/' | b'\\', ..]
        )
    };
    drive(a)
        && drive(b)
        && a.replace('\\', "/")
            .trim_end_matches('/')
            .eq_ignore_ascii_case(b.replace('\\', "/").trim_end_matches('/'))
}

impl Policy<'_> {
    pub(crate) fn allows(self, entrypoint: Option<&str>, cwd: Option<&str>) -> bool {
        match entrypoint {
            // Resuming a conversation in an actual Claude client is a new,
            // attributable turn, even if the underlying UUID is the same.
            Some("cli" | "sdk-cli" | "claude-desktop" | "claude-vscode" | "vscode") => true,
            Some("myagents") => false,
            Some("sdk-ts" | "sdk-py" | "sdk-python" | "sdk-js" | "sdk") => {
                self.desktop && self.myagents.is_none()
            }
            _ => !self.is_shared(cwd),
        }
    }

    pub(super) fn is_shared(self, cwd: Option<&str>) -> bool {
        self.myagents
            .is_some_and(|dir| cwd.is_some_and(|cwd| same_directory(dir, cwd)))
    }

    fn foreign_only(self, id: &str, data: &[u8]) -> bool {
        let mut foreign = false;
        for line in data.split(|b| *b == b'\n') {
            let Ok(r) = trellis_local::storage::decode_json::<Record>(line) else {
                continue;
            };
            if !r.main_thread(id)
                || !matches!(r.kind, "user" | "assistant")
                || r.is_meta == Some(true)
            {
                continue;
            }
            if self.allows(r.entrypoint, r.cwd.as_deref()) {
                return false;
            }
            foreign = true;
        }
        foreign
    }
}
