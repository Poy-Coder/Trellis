//! Only dated, visible messages become events. Never persist a tool payload or a raw log.
use anyhow::{ensure, Result};
use chrono::{SecondsFormat, Utc};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use trellis_local::{
    privacy, storage,
    vault::{Batch, TimelineEvent},
};

#[derive(Clone, Debug)]
pub struct Turn {
    pub line: u64,
    pub date: String,
    pub user: bool,
    pub text: String,
}
impl Turn {
    pub fn new(line: u64, raw: &str, user: bool, text: &str) -> Option<Self> {
        let date = crate::source_time::parse(raw)?.to_rfc3339_opts(SecondsFormat::Millis, true);
        let text = text.trim();
        if text.is_empty()
            || crate::extract::envelope(text)
            || text.starts_with("<system-reminder>")
            || text.starts_with("# AGENTS.md instructions")
            || text.starts_with("<environment_context>")
            || text.starts_with("<turn_aborted>")
        {
            return None;
        }
        Some(Self {
            line,
            date,
            user,
            text: text.into(),
        })
    }
}
fn hash(word: &str) -> bool {
    (7..=40).contains(&word.len())
        && word.bytes().all(|b| b.is_ascii_hexdigit())
        && word.bytes().any(|b| b.is_ascii_alphabetic())
}
fn terms(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-' && c != '_')
        .map(|w| w.trim_matches('.'))
        .filter(|w| !w.is_empty())
}
pub fn excerpt(text: &str) -> String {
    display(text).0
}
fn display(text: &str) -> (String, String) {
    // Markdown handoff prompts are prose. Keep normal code suppression and
    // line-by-line secret filtering, including inside the prompt.
    let mut prompt = false;
    let prose = text
        .lines()
        .filter(|line| {
            let marker = line.trim();
            if marker == "\x60\x60\x60markdown" || marker == "\x60\x60\x60md" {
                prompt = true;
                false
            } else if prompt && marker == "\x60\x60\x60" {
                prompt = false;
                false
            } else {
                true
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let clean = privacy::scrub(&prose);
    let mut summary = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut body = String::new();
    if summary.chars().count() > 3000 {
        body = summary.chars().take(16000).collect();
        summary = format!(
            "{} … {}",
            summary.chars().take(2200).collect::<String>(),
            summary
                .chars()
                .rev()
                .take(780)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
        );
    }
    // Fenced commit IDs and version labels survive omission of code blocks.
    for w in text
        .lines()
        .filter(|l| !privacy::sensitive(l))
        .flat_map(terms)
        .filter(|w| {
            (hash(w) && w.len() <= 12)
                || (w.starts_with('v')
                    && w.contains('.')
                    && w[1..].bytes().all(|c| c.is_ascii_digit() || c == b'.'))
        })
        .take(40)
    {
        if !summary.contains(w) && privacy::safe_text(w) {
            summary.push(' ');
            summary.push_str(w)
        }
    }
    (summary, body)
}
pub fn slices(agent: &str, id: &str, source: &str, rows: Vec<Turn>) -> Vec<TimelineEvent> {
    let mut events = vec![];
    for t in rows {
        let (digest, body) = display(&t.text);
        if digest.is_empty() {
            continue;
        }
        let has = |words: &[&str]| words.iter().any(|w| digest.contains(w));
        let kind = if has(&["更正", "纠正", "说错了", "拼错了", "撤回前"]) {
            "更正"
        } else if t.user {
            "请求"
        } else if has(&[
            "已发布",
            "已正式发布",
            "发版完成",
            "停发",
            "发布成功",
            "已上线",
            "发布了",
            "已正式上线",
            "传完上线",
        ]) {
            "发布回报"
        } else if has(&[
            "复核", "复跑", "复验", "验收", "核对", "验证", "核查", "核完", "检查", "评审",
        ]) {
            "核查"
        } else if has(&[
            "已完成",
            "提交",
            "交付",
            "已推",
            "改好了",
            "修复",
            "已发给",
            "已转交",
            "做完",
            "报告",
            "提示词",
            "部署",
        ]) {
            "交付回报"
        } else {
            "答复"
        };
        events.push(TimelineEvent {
            body,
            agent: agent.into(),
            session_id: id.into(),
            source: source.into(),
            date: t.date,
            kind: kind.into(),
            line: t.line,
            role: if t.user { "user" } else { "assistant" }.into(),
            digest,
            ..Default::default()
        })
    }
    events
}

fn base(s: &str) -> String {
    s.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_lowercase()
}
fn repo(workspace: &str) -> Option<PathBuf> {
    let p = Path::new(workspace);
    if crate::deep::excluded(p)
        || !p.is_absolute()
        || trellis_local::client_paths::data_path(p).is_err()
    {
        return None;
    }
    p.ancestors()
        .take(6)
        .find(|p| storage::directory(&p.join(".git")).unwrap_or(false))
        .map(|p| p.to_owned())
}
fn commits(dir: &Path, project: &str) -> Result<Vec<TimelineEvent>> {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .args([
            "--no-pager",
            "--no-optional-locks",
            "--no-replace-objects",
            "-C",
        ])
        .arg(dir)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "log.showSignature=false",
            "log",
            "--no-show-signature",
            "--decorate=short",
            "--decorate-refs=refs/tags/*",
            "--max-count=300",
            "--format=%H%x09%cI%x09%D%x09%s",
            "HEAD",
            "--tags",
            "--",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut bytes = vec![];
    let mut pipe = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = (&mut pipe).take(1024 * 1024 + 1).read_to_end(&mut bytes);
        let _ = tx.send((result, bytes));
    });
    let Ok((read, bytes)) = rx.recv_timeout(std::time::Duration::from_secs(3)) else {
        let _ = child.kill();
        let _ = child.wait();
        anyhow::bail!("Git 读取超时")
    };
    if bytes.len() > 1024 * 1024 {
        let _ = child.kill();
    }
    ensure!(
        child.wait()?.success() && read.is_ok() && bytes.len() <= 1024 * 1024,
        "Git 历史不可读或超限"
    );
    let mut out = vec![];
    for (i, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
        let fields = line.splitn(4, '\t').collect::<Vec<_>>();
        let [id, stamp, tags, subject] = fields.as_slice() else {
            continue;
        };
        if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Some(at) = crate::source_time::parse(stamp) else {
            continue;
        };
        let digest = format!("{} · {}", &id[..12], excerpt(&format!("{tags} {subject}")));
        out.push(TimelineEvent {
            agent: "git".into(),
            session_id: id.to_string(),
            date: at.to_rfc3339_opts(SecondsFormat::Millis, true),
            project: project.into(),
            kind: if tags.is_empty() {
                "Git 提交"
            } else {
                "Git 标签"
            }
            .into(),
            line: i as u64 + 1,
            source: "git log".into(),
            role: "git".into(),
            digest,
            ..Default::default()
        });
    }
    Ok(out)
}

pub fn attribute(b: &mut Batch, gaps: &mut Vec<trellis_local::radar::Gap>) {
    let mut repos = BTreeMap::new();
    let mut keys = BTreeMap::new();
    let mut ids = BTreeMap::new();
    let mut work = BTreeMap::new();
    for s in &b.sessions {
        let Some(dir) = work
            .entry(&s.workspace)
            .or_insert_with(|| repo(&s.workspace))
        else {
            continue;
        };
        let key = if !s.remote.is_empty() {
            base(&s.remote)
        } else {
            base(&dir.to_string_lossy())
        };
        if key.is_empty() || !privacy::safe_text(&key) {
            continue;
        }
        repos.insert(dir.clone(), key.clone());
        for w in [key.clone(), base(&dir.to_string_lossy())] {
            if w.chars().count() >= 4 {
                keys.insert(w, key.clone());
            }
        }
        if let Some(prefix) = s
            .session_id
            .trim_start_matches("session-")
            .get(..8)
            .filter(|v| v.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            ids.insert(prefix.to_lowercase(), key);
        }
    }
    for (n, (dir, project)) in repos.into_iter().enumerate() {
        if n >= 48 {
            crate::deep::gap(gaps, "git", &dir, "超过每轮 48 个本机仓库预算");
            continue;
        }
        if trellis_local::budget::expired() {
            break;
        }
        match commits(&dir, &project) {
            Ok(items) => {
                if items.len() == 300 {
                    crate::deep::gap(gaps, "git", &dir, "已达到 300 条提交上限，更早的历史未展开");
                }
                for e in &items {
                    ids.insert(e.session_id[..7].to_string(), project.clone());
                }
                b.events.extend(items)
            }
            Err(e) => crate::deep::gap(gaps, "git", &dir, &e.to_string()),
        }
    }
    assign(&mut b.events, &keys, &ids);
    let defaults: BTreeMap<_, _> = b
        .sessions
        .iter()
        .map(|s| {
            (
                (&s.agent, &s.session_id),
                base(if s.remote.is_empty() {
                    &s.workspace
                } else {
                    &s.remote
                }),
            )
        })
        .collect();
    for e in &mut b.events {
        if e.project.is_empty() {
            if let Some(p) = defaults.get(&(&e.agent, &e.session_id)) {
                e.project = p.clone();
            }
        }
    }
}
fn assign(
    events: &mut [TimelineEvent],
    names: &BTreeMap<String, String>,
    ids: &BTreeMap<String, String>,
) {
    // A reply can identify the request immediately preceding it. Do not
    // propagate the last project through arbitrary new requests.
    let mut prev: Option<usize> = None;
    let mut versions = BTreeSet::new();
    let mut context: Option<(String, String, String, chrono::DateTime<Utc>)> = None;
    for i in 0..events.len() {
        let e = &events[i];
        if e.agent == "git" {
            continue;
        }
        let lower = if e.body.is_empty() {
            e.digest.to_lowercase()
        } else {
            e.body.to_lowercase()
        };
        let mut hits = BTreeSet::new();
        for word in terms(&lower) {
            if let Some(key) = word.get(..8).and_then(|s| ids.get(s)).or_else(|| {
                if hash(word) {
                    ids.get(&word[..7])
                } else {
                    None
                }
            }) {
                hits.insert(key.clone());
            }
        }
        if hits.is_empty() {
            for (name, key) in names {
                if lower.match_indices(name).any(|(n, _)| {
                    !lower[..n].ends_with(|c: char| c.is_ascii_alphanumeric())
                        && !lower[n + name.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
                }) {
                    hits.insert(key.clone());
                }
            }
        }
        let Some(at) = crate::source_time::parse(&e.date) else {
            continue;
        };
        let same = context.as_ref().filter(|(a, id, _, t)| {
            a == &e.agent && id == &e.session_id && (0..=1800).contains(&(at - *t).num_seconds())
        });
        let release = terms(&lower)
            .filter(|s| {
                s.starts_with('v')
                    && s.matches('.').count() >= 2
                    && s[1..].bytes().all(|b| b.is_ascii_digit() || b == b'.')
            })
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        let same_delivery = e.role == "assistant"
            && !release.is_disjoint(&versions)
            && ["上传", "部署", "回下载", "校验", "切站"]
                .iter()
                .any(|w| lower.contains(w));
        let followup = (lower.starts_with("现在这个") || lower.starts_with("但我希望"))
            && ["安装", "扫描", "自动扫", "目录", "这个版本"]
                .iter()
                .any(|w| lower.contains(w));
        let continuation = same_delivery
            || e.role == "user"
                && (followup
                    || [
                        "readme",
                        "阶段",
                        "复跑",
                        "提交",
                        "分支",
                        "转交",
                        "上线",
                        "核一下",
                        "改一下",
                        "部署",
                        "附录",
                        "提示词",
                        "重构",
                        "验收",
                        "推上去",
                        "修复",
                        "这个项目",
                    ]
                    .iter()
                    .any(|w| lower.contains(w)));
        let inferred = if hits.len() == 1 {
            hits.pop_first()
        } else if hits.is_empty() && continuation {
            same.map(|v| v.2.clone())
        } else {
            None
        };
        let user = e.role == "user";
        let prior = prev.filter(|_: &usize| {
            !user
                && i > 0
                && events[i - 1].agent == e.agent
                && events[i - 1].session_id == e.session_id
                && crate::source_time::parse(&events[i - 1].date)
                    .is_some_and(|t| (0..=3600).contains(&(at - t).num_seconds()))
        });
        if let Some(key) = inferred.or_else(|| {
            prior
                .map(|p| events[p].project.clone())
                .filter(|s| !s.is_empty())
        }) {
            if same.is_none_or(|v| v.2 != key) {
                versions.clear();
            }
            versions.extend(release);
            context = Some((e.agent.clone(), e.session_id.clone(), key.clone(), at));
            if let Some(p) = prior.filter(|&p| events[p].project.is_empty()) {
                events[p].project = key.clone()
            }
            events[i].project = key;
        }
        prev = user.then_some(i);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forty_seven_nodes_keep_versions_commit_and_source_lines() -> Result<()> {
        let turns = (1..=47)
            .map(|i| {
                let text = format!("已发布 v2.0.{i} {} abc1234", "验收通过 ".repeat(670));
                Turn::new(i * 17, "2026-12-31T23:59:59Z", false, &text).unwrap()
            })
            .collect();
        let events = slices("codex", "release", "history.jsonl", turns);
        assert_eq!(events.len(), 47);
        for (index, event) in events.iter().enumerate() {
            let node = index + 1;
            assert!(event.digest.contains(&format!("v2.0.{node} ")));
            assert!(event.digest.contains("abc1234"));
            assert_eq!(event.line, node as u64 * 17);
            assert_eq!(event.source, "history.jsonl");
            assert!(!event.body.is_empty());
            let encoded = serde_json::to_vec(event)?;
            assert_eq!(serde_json::from_slice::<TimelineEvent>(&encoded)?, *event);
        }
        Ok(())
    }

    #[test]
    fn independent_requests_use_message_clocks_and_explicit_project() {
        let turns = [
            (1, "2026-01-01T10:00:00Z", true, "请看 Atlas 项目"),
            (2, "2026-01-01T10:03:00Z", false, "已完成 v1.2.0"),
            (3, "2026-01-02T10:00:00Z", true, "请看别的演示文档"),
            (4, "2026-01-02T10:03:00Z", false, "完成"),
            (5, "2026-01-02T12:00:00Z", true, "复核提交 abc1234"),
            (
                6,
                "2026-01-02T12:01:00Z",
                false,
                "已发布 v1.3.0\npassword=hidden",
            ),
        ]
        .into_iter()
        .map(|(l, t, u, s)| Turn::new(l, t, u, s).unwrap())
        .collect();
        let mut e = slices("myagents", "old", "old.jsonl", turns);
        assign(
            &mut e,
            &BTreeMap::from([("atlas".into(), "atlas".into())]),
            &BTreeMap::from([("abc1234".into(), "other".into())]),
        );
        assert_eq!(
            e.iter().map(|e| e.project.as_str()).collect::<Vec<_>>(),
            ["atlas", "atlas", "", "", "other", "other"]
        );
        assert!(e[0].date.starts_with("2026-01-01") && e[2].date.starts_with("2026-01-02"));
        assert!(!e[5].digest.contains("hidden"));
        assert_eq!(e[5].kind, "发布回报");
        assert!(excerpt("\x60\x60\x60markdown\n备份并核对\n\x60\x60\x60").contains("备份"));
    }
    #[test]
    fn only_related_deliveries_follow_recent_release() {
        let mut rows = vec![];
        for (i, text) in [
            "Atlas v1.2.3 已发布",
            "开工",
            "官网 v1.2.3 上传完成并校验",
            "面试 PPT 已上传",
        ]
        .iter()
        .enumerate()
        {
            rows.push(Turn::new(i as u64 + 1, "2026-01-01T10:01:00Z", i == 1, text).unwrap())
        }
        let mut e = slices("myagents", "demo", "log.jsonl", rows);
        assign(
            &mut e,
            &BTreeMap::from([("atlas".into(), "atlas".into())]),
            &BTreeMap::new(),
        );
        assert_eq!(e[2].project, "atlas");
        assert_eq!(e[3].project, "");
    }
    #[test]
    fn git_anchor_is_tagged_and_read_only() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir)?;
        for args in [
            &["init", "-q"][..],
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "Release test",
                "--allow-empty",
            ],
            &["-c", "tag.gpgSign=false", "tag", "v1.2.3"],
        ] {
            assert!(Command::new("git")
                .current_dir(&dir)
                .args(args)
                .status()?
                .success());
        }
        let head = std::fs::read(dir.join(".git/HEAD"))?;
        let e = commits(&dir, "sample")?;
        assert_eq!(e.len(), 1);
        assert!(e[0].digest.contains("v1.2.3") && e[0].digest.contains("Release test"));
        assert_eq!(e[0].agent, "git");
        assert_eq!(head, std::fs::read(dir.join(".git/HEAD"))?);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
    #[test]
    fn dsh_child_survives_projection_and_is_not_a_main_session() {
        let native = serde_json::json!({"sessions":[{"agent":"dsh","id":"child","child":true},{"agent":"dsh","id":"main","child":false}]});
        let projected = crate::capture::project(
            &native,
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            false,
        );
        assert!(projected.sessions[0].derived());
        assert!(!projected.sessions[1].derived());
    }
}
