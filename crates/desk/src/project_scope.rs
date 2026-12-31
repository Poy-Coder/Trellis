//! Evidence for sessions whose native working directory is shared.
//! Parse at the adapter's user-role boundary. Never keep a user message,
//! open a path from a prompt, or turn a mention into a directory rule.
use crate::{artifacts::published_file, identity::hint};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[path = "project_activity.rs"]
mod activity;
pub(crate) use activity::{Activity, Evidence};
pub(crate) fn folder(raw: &str) -> Option<String> {
    let path = raw.trim().replace('\\', "/");
    let path = path.trim_end_matches('/');
    let win = path.as_bytes().first()?.is_ascii_alphabetic() && path.get(1..3) == Some(":/");
    let relative = if win {
        &path[3..]
    } else {
        path.strip_prefix('/')?
    };
    let parts: Vec<_> = relative.split('/').collect();
    if parts.iter().any(|s| matches!(*s, "" | "." | ".."))
        || path.chars().any(char::is_control)
        || (parts.len() == 2 && matches!(parts[0].to_lowercase().as_str(), "users" | "home"))
    {
        return None;
    }
    let leaf = parts.last()?.to_lowercase();
    let generic="myagent myagents my-agents my-agent my_agents my_agent agent agents codex dsh claude claude-code opencode workbuddy doubao gemini default workspace workspaces project projects repo repos code src desktop document documents user users public home root tmp temp download downloads file files data logs output inbox test misc chat main general shared 收件箱 桌面 下载 文档 杂项 测试 备忘 待办 待办事项 进度 规划 总结 复盘 文件 记忆 下一步 待确认 待验收 已完成";
    if !(2..=80).contains(&leaf.encode_utf16().count())
        || leaf.trim() != leaf
        || leaf.chars().all(|x| x.is_ascii_digit())
        || leaf.contains(['@', '#', '?', '<', '>', '{', '}', '\u{60}'])
        || generic.split_whitespace().any(|s| s == leaf)
        || [".", "未命名", "新建文件夹", "临时目录", "新建项目"]
            .iter()
            .any(|s| leaf.starts_with(s))
        || [
            "",
            "我的",
            "本地",
            "默认",
            "全部",
            "临时",
            "个人",
            "公共",
            "共享",
            "通用",
            "其他",
            "其它",
            "未分类",
            "未分配",
            "日常",
            "新建",
        ]
        .iter()
        .any(|p| {
            leaf.strip_prefix(p).is_some_and(|s| {
                matches!(
                    s,
                    "" | "项目"
                        | "项目集"
                        | "工作空间"
                        | "工作区"
                        | "工作台"
                        | "任务"
                        | "文件夹"
                        | "资料"
                        | "会话"
                        | "目录"
                        | "工作"
                )
            })
        })
    {
        return None;
    }
    Some(if win {
        path.to_lowercase()
    } else {
        path.to_owned()
    })
}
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
            .and_then(|p| folder(&p))
            .map(|path| Self::Directory(hint(&["folder", &path])))
            .unwrap_or(Self::Unclear)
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
