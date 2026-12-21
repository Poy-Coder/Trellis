//! Evidence for sessions whose native working directory is shared.
//! Parse at the adapter's user-role boundary. Never keep a user message,
//! open a path from a prompt, or turn a mention into a directory rule.
use crate::{
    artifacts::published_file,
    follow,
    identity::hint,
    records::{field, rows},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[path = "project_activity.rs"]
mod activity;
pub(crate) use activity::{Activity, Audit, Evidence};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scope {
    #[default]
    Empty,
    Directory(String),
    Multiple(Vec<String>),
    Unclear,
}

impl Scope {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::Empty
    }

    pub(crate) fn merge(&mut self, other: Self) {
        if other.is_empty() || *self == other {
            return;
        }
        if self.is_empty() {
            *self = other;
            return;
        }
        if matches!(self, Self::Multiple(_)) && matches!(other, Self::Unclear) {
            return;
        }
        if matches!(self, Self::Unclear) && matches!(other, Self::Multiple(_)) {
            *self = other;
            return;
        }
        if matches!(self, Self::Unclear) || matches!(other, Self::Unclear) {
            *self = Self::Unclear;
            return;
        }
        let mut keys = Vec::new();
        for v in [std::mem::take(self), other] {
            match v {
                Self::Directory(k) => keys.push(k),
                Self::Multiple(m) => keys.extend(m),
                _ => {}
            }
        }
        keys.sort_unstable();
        keys.dedup();
        keys.truncate(8);
        *self = Self::Multiple(keys);
    }

    pub(crate) fn observe(&mut self, text: &str) {
        // Accept only a direct instruction at the start of a standalone
        // user message. Diagnostic templates also contain "工作区" fields.
        let text = text.trim();
        if text.len() > 2048 || !text.contains(['/', '\\']) {
            return;
        }
        let Some(raw) = Self::directive(text) else {
            return;
        };
        if !trellis_local::privacy::safe_text(text)
            || text.contains(['?', '？', '<', '>'])
            || [
                "改用",
                "不要",
                "不再",
                "改成",
                "排除",
                "示例",
                "例如",
                "仅供参考",
                "参考路径",
                "示范",
            ]
            .iter()
            .any(|s| text.contains(s))
        {
            self.merge(Self::Unclear);
            return;
        }
        // Two user-declared roots in a single message are as ambiguous
        // as a change of root between turns. A pasted list is not a command.
        let mut clauses = raw.split(['，', '。', ',', '；', ';', '、', '\n', '\r']);
        let mut requested = Self::target(clauses.next().unwrap_or_default());
        for clause in clauses.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(other) = Self::directive(clause) {
                requested.merge(Self::target(other));
            } else if clause.contains(['/', '\\']) {
                let next = Self::target(clause);
                if next == requested {
                    requested = Self::Unclear;
                } else {
                    requested.merge(next);
                }
            } else if text.contains(['\n', '\r']) {
                requested.merge(Self::Unclear);
            }
        }
        self.merge(requested);
    }

    fn directive(text: &str) -> Option<&str> {
        let start = text.strip_prefix('请').unwrap_or(text).trim_start();
        let tail = [
            "本次项目目录",
            "项目根目录",
            "项目目录",
            "本次工作目录",
            "工作目录",
            "切换工作目录到",
            "project root",
            "working directory",
        ]
        .into_iter()
        .find_map(|prefix| {
            start
                .get(..prefix.len())
                .filter(|s| s.eq_ignore_ascii_case(prefix))
                .map(|_| &start[prefix.len()..])
        })?;
        Some(
            tail.trim_start()
                .trim_start_matches(['为', '是', '：', ':', ' ']),
        )
    }

    fn target(target: &str) -> Self {
        let target = target.trim();
        let target = [
            ('"', '"'),
            ('\'', '\''),
            ('\u{60}', '\u{60}'),
            ('“', '”'),
            ('「', '」'),
        ]
        .into_iter()
        .find_map(|(l, r)| target.strip_prefix(l)?.strip_suffix(r))
        .unwrap_or(target);
        published_file(target.trim_end_matches(['/', '\\']))
            .and_then(|p| follow::folder(&p))
            .map(|path| Self::Directory(hint(&["folder", &path])))
            .unwrap_or(Self::Unclear)
    }
}

/// Two distinct review entries must share a file and independently
/// identify the same subproject. Never group by a common ancestor.
#[derive(Default)]
pub(crate) struct Reviews {
    keys: BTreeSet<String>,
    directory: Option<String>,
    lists: Vec<BTreeSet<String>>,
    marker: bool,
    invalid: bool,
    different: bool,
}

impl Reviews {
    pub(crate) fn add(&mut self, review: &Value) {
        let files = rows(&review["files"]);
        let key = field(review, "key");
        if files.is_empty() || key.is_empty() || !self.keys.insert(key.to_owned()) {
            return;
        }
        let mut batch = BTreeSet::new();
        for raw in files {
            let Some((dir, name)) = raw.as_str().and_then(file_parts) else {
                self.invalid = true;
                continue;
            };
            let Some(folder) = follow::folder(&dir) else {
                self.invalid = true;
                continue;
            };
            if let Some(other) = &self.directory {
                self.different |= follow::folder(other).as_ref() != Some(&folder);
            } else {
                self.directory = Some(dir);
            }
            self.marker |= matches!(
                name.to_ascii_lowercase().as_str(),
                "readme.md"
                    | "package.json"
                    | "cargo.toml"
                    | "pyproject.toml"
                    | "go.mod"
                    | "pom.xml"
                    | "cmakelists.txt"
            );
            batch.insert(name);
        }
        self.lists.push(batch);
    }

    pub(crate) fn conflict(&self) -> bool {
        self.different && self.keys.len() >= 2
    }

    pub(crate) fn root(&self, raw: &str) -> Option<&str> {
        if self.invalid || self.different || !self.marker || self.lists.len() < 2 {
            return None;
        }
        let first = self.lists.first()?;
        if first.len() < 2
            || self
                .lists
                .iter()
                .any(|b| b.len() < 2 || b.is_disjoint(first))
            || !self
                .lists
                .iter()
                .any(|b| !b.is_subset(first) && !first.is_subset(b))
        {
            return None;
        }
        let dir = self.directory.as_deref()?;
        let path = follow::folder(dir)?;
        let raw = raw.replace('\\', "/");
        let base = raw.trim_end_matches('/');
        let base = if base.get(1..3) == Some(":/") {
            base.to_lowercase()
        } else {
            base.to_owned()
        };
        if base.len() < 3 || !path.strip_prefix(&base)?.starts_with('/') {
            return None;
        }
        if path.split('/').any(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "appdata"
                    | "node_modules"
                    | "target"
                    | "dist"
                    | "build"
                    | "cache"
                    | "temp"
                    | "tmp"
                    | "backups"
                    | "backup"
                    | "output"
                    | "outputs"
                    | "exports"
                    | "附件"
                    | "下载"
                    | "备份"
                    | "产物"
                    | "输出"
            )
        }) {
            return None;
        }
        Some(dir)
    }
}

fn file_parts(raw: &str) -> Option<(String, String)> {
    let file = published_file(raw)?.replace('\\', "/");
    let (dir, name) = file.rsplit_once('/')?;
    let name = if file.starts_with('/') {
        name.to_owned()
    } else {
        name.to_ascii_lowercase()
    };
    Some((dir.to_owned(), name))
}

/// Multiple files in each of two branches of a shared output location
/// justify a review, not a project assignment. Subfolders of a single
/// deliverable (e.g. scripts and images) count together.
pub(crate) fn output_counts(files: &[String]) -> Vec<usize> {
    let mut branches = std::collections::BTreeMap::<String, BTreeSet<String>>::new();
    for path in files {
        let Some((dir, name)) = file_parts(path) else {
            continue;
        };
        let dir = if dir.starts_with('/') {
            dir
        } else {
            dir.to_lowercase()
        };
        let mut parts = dir.split('/');
        let mut end = 0;
        while let Some(part) = parts.next() {
            end += part.len() + 1;
            if !matches!(
                part,
                "豆包工作"
                    | "doubaowork"
                    | "doubao work"
                    | "工作区"
                    | "workspace"
                    | "projects"
                    | "项目"
                    | "工作目录"
            ) {
                continue;
            }
            let Some(branch) = parts.next() else {
                break;
            };
            if branch.starts_with(['.', '_'])
                || matches!(
                    branch,
                    "tmp" | "temp" | "cache" | "output" | "outputs" | "下载" | "临时"
                )
            {
                break;
            }
            let base = &dir[..end + branch.len()];
            branches
                .entry(base.trim_end_matches('/').to_owned())
                .or_default()
                .insert(format!("{dir}/{name}"));
            break;
        }
    }
    let mut counts: Vec<_> = branches
        .values()
        .map(BTreeSet::len)
        .filter(|n| *n >= 2)
        .collect();
    if counts.len() < 2 {
        return Vec::new();
    }
    counts.sort_unstable_by(|a, b| b.cmp(a));
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_output_branches_need_distinct_files_and_ignore_assets_and_duplicates() {
        let mut paths: Vec<_> = [
            "D:/projects/Alpha/out/index.html",
            "D:/Projects/Alpha/img/one.png",
            "D:/projects/Beta/app.js",
            "d:/projects/beta/APP.js",
            "D:/projects/tmp/a.zip",
            "D:/projects/tmp/b.zip",
            "../Beta/fake.md",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert!(output_counts(&paths).is_empty());
        paths.push("D:/projects/Beta/notes.md".into());
        assert_eq!(output_counts(&paths), vec![2, 2]);
    }

    #[test]
    fn requests_are_explicit_redacted_and_unanimous() {
        let mut scope = Scope::default();
        for text in [
            "请看 D:/Clients/Lily 的例子",
            "请不要把项目目录改成 D:/Clients/Lily",
            "示例\n工作目录：D:/Clients/Lily",
            "附件 D:/Clients/Lily",
            "对方说工作目录是 D:/Clients/Lily",
            "保存到 D:/Clients/Lily",
        ] {
            scope.observe(text);
            assert!(scope.is_empty());
        }
        scope.observe("项目根目录：D:/Clients/Lily，核对交付物");
        scope.observe(r#"工作目录是 "d:\clients\Lily""#);
        assert_eq!(
            scope,
            Scope::Directory(hint(&["folder", "d:/clients/lily"]))
        );
        assert!(!serde_json::to_string(&scope).unwrap().contains("clients"));
        scope.observe("项目目录：D:/Clients/Orchid");
        scope.observe("项目目录：D:/Clients/Lily");
        assert!(matches!(scope, Scope::Multiple(_)));
        for request in [
            "项目目录：D:/Clients/Alpha、D:/Clients/Beta",
            "工作目录：D:/Clients/Alpha\n项目目录：D:/Clients/Beta",
        ] {
            let mut both = Scope::default();
            both.observe(request);
            assert!(matches!(both, Scope::Multiple(_)));
        }
        for text in [
            "项目目录：D:/Clients/Lily，另看 D:/Clients/Orchid",
            "工作目录：/work/Lily？",
            "项目目录：D:/Clients/../Lily",
            "工作目录：//host/shared/Lily",
        ] {
            let mut single = Scope::default();
            single.observe(text);
            assert_eq!(single, Scope::Unclear);
        }
    }
}
