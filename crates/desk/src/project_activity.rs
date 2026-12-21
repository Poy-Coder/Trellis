//! Process file names as data only. A successful read may describe an input.
//! Creating a skill and maintaining a known plugin require independent signals.
use super::{field, follow, hint, published_file, rows, Scope};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Evidence {
    #[serde(skip)]
    pub(crate) outline: crate::project_outline::Outline,
    #[serde(skip_serializing_if = "crate::project_continuity::Trace::empty")]
    pub(crate) trace: crate::project_continuity::Trace,
    pub(crate) users: usize,
    pub(crate) reads: usize,
    pub(crate) writes: usize,
    pub(crate) command_receipt: bool,
    #[serde(skip_serializing_if = "Scope::is_empty")]
    pub(crate) scope: Scope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) package: Option<Package>,
    pub(crate) multiple: bool,
    pub(crate) candidate: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Package {
    pub(crate) key: String,
    // Only a newly created package needs a display name. Match an existing
    // project by its entire directory key, never the package name.
    pub(crate) new_skill: Option<String>,
    pub(crate) files: usize,
    pub(crate) turns: usize,
}

#[derive(Default)]
pub(crate) struct Activity {
    evidence: Evidence,
    creates_skill: bool,
    plugin_request: bool,
    // Local to one parse, not cached or serialized.
    roots: BTreeMap<String, Changes>,
    unrelated: bool,
}

#[derive(Default)]
struct Changes {
    skill: bool,
    files: BTreeSet<String>,
    turns: BTreeSet<u64>,
}

impl Activity {
    pub(crate) fn user_at(&mut self, text: &str, at: i64) {
        self.evidence.outline.see_at(text, at);
        self.evidence.trace.user(text, at);
        self.user(text);
    }

    pub(crate) fn file_at(
        &mut self,
        path: &str,
        write: bool,
        turn: u64,
        at: i64,
        version: Option<String>,
    ) {
        self.evidence.trace.file(path, write, at, version);
        self.file(path, write, turn);
    }

    pub(crate) fn command(&mut self) {
        self.evidence.command_receipt = true;
    }

    pub(crate) fn user(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || text.starts_with('<') {
            return;
        }
        self.evidence.users += 1;
        self.evidence.scope.observe(text);
        if text.len() > 512 || !crate::extract::public_message(text) {
            return;
        }
        // A later withdrawal supersedes an earlier positive request. Do
        // not infer a reversal from a comment on one implementation detail.
        let compact = text
            .to_ascii_lowercase()
            .replace("skill", "技能")
            .replace(' ', "");
        if [
            "不用做成",
            "不要做成",
            "别做成",
            "取消创建",
            "放弃创建",
            "不要创建",
            "停止开发",
        ]
        .iter()
        .any(|v| compact.contains(v))
            && compact.contains("技能")
        {
            self.creates_skill = false;
        }
        if [
            "不用改",
            "不要改",
            "不用修改",
            "不要修改",
            "停止修改",
            "取消修改",
            "停止开发",
        ]
        .iter()
        .any(|v| compact.contains(v))
            && (compact.contains("插件") || compact.contains("plugin"))
        {
            self.plugin_request = false;
        }
        if text.contains(['?', '？', '\n', '“', '"'])
            || [
                "不", "别", "示例", "参考", "取消", "停止", "无需", "放弃", "暂停", "禁止", "例如",
                "引用", "他说", "原话",
            ]
            .iter()
            .any(|v| text.contains(v))
        {
            return;
        }
        let lower = text.to_ascii_lowercase();
        // A short quoted object can name the plugin. Never treat a command
        // inside the quotation as the user's own instruction.
        let action = |s: &str| {
            [
                "修改", "优化", "修复", "升级", "开发", "完善", "更新", "实现", "改进", "调试",
                "做成",
            ]
            .iter()
            .any(|word| s.contains(word))
        };
        let plugin = |s: &str| s.contains("插件") || s.contains("plugin");
        if lower.contains(['「', '」']) {
            if let Some((before, name)) = lower.strip_suffix('」').and_then(|s| s.split_once('「'))
            {
                self.plugin_request |= action(before)
                    && plugin(name)
                    && name.chars().count() <= 48
                    && !name.contains(['「', '」', '。', '：', '，'])
                    && !before.contains('」')
                    && !action(name);
            }
            return;
        }
        self.creates_skill |= [
            "做成",
            "写成",
            "创建",
            "新建",
            "开发",
            "封装成",
            "做",
            "编写",
        ]
        .iter()
        .any(|verb| {
            ["技能", "一个技能", "个技能"]
                .iter()
                .any(|noun| compact.contains(&format!("{verb}{noun}")))
        });
        self.plugin_request |= plugin(&lower) && action(&lower);
    }

    pub(crate) fn file(&mut self, raw: &str, write: bool, turn: u64) {
        if !write {
            self.evidence.reads += 1;
            return;
        }
        self.evidence.writes += 1;
        let Some(path) = published_file(raw) else {
            self.unrelated = true;
            return;
        };
        let path = if path.starts_with('/') {
            path
        } else {
            path.replace('\\', "/").to_lowercase()
        };
        let Some((root, file, skill)) = package_path(&path) else {
            self.unrelated |= !ancillary(&path);
            return;
        };
        let group = self.roots.entry(root.into()).or_default();
        group.skill = skill;
        group.files.insert(file.into());
        group.turns.insert(turn);
    }

    pub(crate) fn finish(mut self) -> Evidence {
        let e = &mut self.evidence;
        if e.users == 0 {
            return self.evidence;
        }
        let qualified = self.roots.iter().find(|(_, g)| {
            let wrote = |name: &str| g.files.iter().any(|s| s.eq_ignore_ascii_case(name));
            if g.skill {
                self.creates_skill
                    && wrote("SKILL.md")
                    && g.files.iter().any(|p| p.starts_with("scripts/") && code(p))
            } else {
                wrote("package.json") && wrote("README.md") && g.files.iter().any(|p| code(p))
            }
        });
        let Some((root, changes)) = qualified else {
            return self.evidence;
        };
        if self.roots.len() != 1 {
            e.multiple = true;
            return self.evidence;
        }
        e.candidate = true;
        if self.unrelated
            || changes.files.len() < 3
            || changes.turns.len() < 2
            || (!changes.skill && !self.plugin_request)
        {
            return self.evidence;
        }
        let Some(dir) = follow::folder(root) else {
            return self.evidence;
        };
        let name = root.rsplit('/').next().unwrap_or_default();
        if !trellis_local::privacy::order_field(name, 80) || crate::discovery::private(name) {
            return self.evidence;
        }
        e.package = Some(Package {
            key: hint(&["folder", &dir]),
            new_skill: changes.skill.then(|| name.to_owned()),
            files: changes.files.len(),
            turns: changes.turns.len(),
        });
        self.evidence
    }
}

fn code(p: &str) -> bool {
    p.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext,
            "js" | "cjs" | "mjs" | "ts" | "py" | "rs" | "go" | "ps1" | "sh"
        )
    })
}

fn package_path(path: &str) -> Option<(&str, &str, bool)> {
    if path.split('/').any(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "tmp"
                | "temp"
                | "cache"
                | "appdata"
                | "node_modules"
                | "target"
                | "dist"
                | "build"
                | "logs"
                | "backup"
                | "backups"
                | "output"
                | "outputs"
                | "downloads"
                | "exports"
                | "下载"
                | "备份"
                | "附件"
                | "临时"
                | "输出"
        )
    }) {
        return None;
    }
    let (base, rest, skill) = if let Some((parent, rest)) = path.split_once("/skills/") {
        if !matches!(
            parent.rsplit('/').next()?,
            ".claude" | ".myagents" | ".workbuddy" | ".agents" | ".codex"
        ) {
            return None;
        }
        (parent, rest, true)
    } else {
        let (parent, rest) = path.split_once("/plugins/")?;
        (parent, rest, false)
    };
    let (name, rel) = rest.split_once('/')?;
    if base.is_empty() || name.starts_with('.') || rel.is_empty() {
        return None;
    }
    Some((&path[..path.len() - rel.len() - 1], rel, skill))
}

// A scratch script, client configuration or a workspace instruction file
// does not by itself establish another source tree.
fn ancillary(path: &str) -> bool {
    let Some((parent, file)) = path.rsplit_once('/') else {
        return false;
    };
    let parent = parent.rsplit('/').next().unwrap_or_default();
    matches!(parent, "tmp" | "temp")
        || (parent.eq_ignore_ascii_case("dsh")
            && matches!(file, "memory.md" | "agents.md" | "MEMORY.md" | "AGENTS.md"))
        || (parent == ".dsh" && (file.ends_with(".yml") || file.ends_with(".yaml")))
}

// Approval is limited to the batch shown at click time. Refreshing the UI
// neither reads new raw records nor reapplies a result to a changed session.
#[derive(Default)]
pub(crate) struct Audit {
    entries: HashMap<String, (String, Option<Evidence>)>,
    peers: HashMap<String, (String, crate::project_continuity::Trace)>,
}

impl Audit {
    fn eligible(s: &Value) -> bool {
        s["agent"] == "dsh"
            && s["view_issue"] == "insufficient"
            && s["child"] != true
            && s["forwarded"] != true
            && field(s, "routine").is_empty()
            && !crate::records::is_task_reference(s)
            && !field(s, "id").is_empty()
    }

    pub(crate) fn batch(d: &Value) -> Vec<String> {
        rows(&d["sessions"])
            .iter()
            .filter(|s| Self::eligible(s) && s["project_evidence"].is_null())
            .map(|s| field(s, "id").to_owned())
            .take(128)
            .collect()
    }

    fn stamp(s: &Value) -> String {
        hint(&[field(s, "updated_at"), field(s, "workspace")])
    }

    fn prior(s: &Value) -> bool {
        s["agent"] == "dsh"
            && s["view_issue"].is_null()
            && !field(s, "view_project").is_empty()
            && !field(s, "view_folder").is_empty()
            && s["child"] != true
            && s["forwarded"] != true
            && field(s, "routine").is_empty()
            && !crate::records::is_task_reference(s)
    }

    pub(crate) fn apply(&mut self, d: &mut Value, request: &Value) -> bool {
        if request == "clear" {
            self.entries.clear();
            self.peers.clear();
        }
        let Some(sessions) = d["sessions"].as_array_mut() else {
            return false;
        };
        if let Some(batch) = request.as_array().filter(|v| v.len() <= 128) {
            let allowed: HashSet<_> = batch.iter().filter_map(Value::as_str).collect();
            let ids = sessions
                .iter()
                .filter(|s| Self::eligible(s) && allowed.contains(field(s, "id")))
                .map(|s| field(s, "id").to_owned())
                .collect();
            let mut budget = crate::dsh_evidence::Budget::default();
            let mut results = budget.collect(&ids);
            // A request to carry on may cross from a known project into a
            // shared working directory. Require a matching reference or
            // file directory before consulting any other compressed log.
            let others: HashSet<String> = sessions
                .iter()
                .filter(|s| {
                    Self::prior(s)
                        && results.values().any(|e| {
                            crate::project_continuity::needs_peer(
                                e,
                                field(s, "workspace"),
                                field(s, "id"),
                                field(s, "updated_at"),
                            )
                        })
                })
                .map(|s| field(s, "id").to_owned())
                .collect();
            // Do not pick one predecessor arbitrarily if the peer set
            // exceeds the budget.
            if others.len() <= 16 {
                let mut peers = budget.collect(&others);
                if peers.len() == others.len() {
                    for s in sessions.iter().filter(|s| Self::prior(s)) {
                        let id = field(s, "id");
                        if let Some(e) = peers.remove(id) {
                            self.peers.insert(id.into(), (Self::stamp(s), e.trace));
                        }
                    }
                }
            }
            for s in sessions.iter().filter(|s| Self::eligible(s)) {
                let id = field(s, "id");
                if ids.contains(id) {
                    self.entries
                        .insert(id.into(), (Self::stamp(s), results.remove(id)));
                }
            }
        }
        let mut loaded = 0;
        let mut missing = 0;
        for s in sessions.iter_mut().filter(|s| Self::prior(s)) {
            if let Some((stamp, trace)) = self.peers.get(field(s, "id")) {
                if Self::stamp(s) == *stamp {
                    s["project_evidence"] = json!({"trace":trace});
                }
            }
        }
        for s in sessions.iter_mut().filter(|s| Self::eligible(s)) {
            let Some((stamp, result)) = self.entries.get(field(s, "id")) else {
                continue;
            };
            if Self::stamp(s) != *stamp {
                continue;
            }
            if let Some(e) = result {
                s["project_evidence"] = json!(e);
                if !e.outline.empty() && s["view_outline"]["restricted"] != true {
                    s["view_outline"] = json!(&e.outline);
                    s["view_inspected"] = json!(true);
                }
                loaded += 1;
            } else {
                s["audit_unavailable"] = json!(true);
                missing += 1;
            }
        }
        if !self.entries.is_empty() {
            d["dsh_audit"] = json!({"loaded":loaded,"missing":missing});
        }
        loaded + missing > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(request: &str, root: &str, turns: u64) -> Activity {
        let mut a = Activity::default();
        a.user(request);
        a.file(&format!("{root}/SKILL.md"), true, 1);
        a.user("继续");
        a.file(&format!("{root}/scripts/one.py"), true, turns);
        a.file(&format!("{root}/scripts/two.py"), true, turns);
        a
    }

    #[test]
    fn creating_a_package_needs_both_intent_and_confirmed_work() {
        let root = "C:/Users/Example/.claude/skills/orchid";
        let e = skill("帮我做成一个技能", root, 2).finish();
        let p = e.package.as_ref().unwrap();
        assert_eq!(p.new_skill.as_deref(), Some("orchid"));
        assert_eq!(p.files, 3);
        let raw = serde_json::to_string(&e).unwrap();
        for private in [
            "example", "/users/", ".claude", "one.py", "skill.md", "帮我",
        ] {
            assert!(!raw.to_ascii_lowercase().contains(private));
        }
        let mut stopped = skill("帮我做成一个技能", root, 2);
        stopped.user("不要做成一个技能了");
        assert!(stopped.finish().package.is_none());
        for request in [
            "使用一个技能",
            "不要做成一个技能",
            "示例：做成一个技能",
            "做成一个技能？",
        ] {
            assert!(skill(request, root, 2).finish().package.is_none());
        }
        assert!(skill("做成一个技能", root, 1).finish().package.is_none());
        for root in [
            "D:/tmp/.claude/skills/fake",
            "C:/x/../.claude/skills/fake",
            "/cache/.claude/skills/leaf",
            "//host/.claude/skills/leaf",
        ] {
            assert!(skill("创建一个技能", root, 2).finish().package.is_none());
        }
        let mut a = skill("做成一个技能", root, 2);
        a.file(
            "C:/Users/Example/.workbuddy/skills/other/scripts/one.py",
            true,
            3,
        );
        let e = a.finish();
        assert!(e.multiple && e.package.is_none());
        let mut a = skill("做成一个技能", root, 2);
        a.file("D:/another/project.py", true, 3);
        assert!(a.finish().package.is_none());
        let mut a = skill("做成一个技能", root, 2);
        a.file("D:/another/project.py", false, 3);
        assert!(a.finish().package.is_some());
    }

    #[test]
    fn dsh_check_is_scoped_to_the_requested_batch_and_expires_on_change() {
        let mut d = json!({"sessions":[
            {"agent":"dsh","id":"one","view_issue":"insufficient","workspace":"D:/dsh","updated_at":"1"},
            {"agent":"dsh","id":"two","view_issue":"insufficient","child":true},
            {"agent":"dsh","id":"three","view_issue":"conflict"},
            {"agent":"myagents","id":"four","view_issue":"insufficient"}
        ]});
        let mut audit = Audit::default();
        assert_eq!(Audit::batch(&d), vec!["one"]);
        assert!(!audit.apply(&mut d, &Value::Null));
        let stamp = Audit::stamp(&d["sessions"][0]);
        audit.entries.insert(
            "one".into(),
            (
                stamp,
                Some(Evidence {
                    users: 1,
                    ..Default::default()
                }),
            ),
        );
        let mut fresh = d.clone();
        assert!(audit.apply(&mut fresh, &Value::Null));
        assert_eq!(fresh["sessions"][0]["project_evidence"]["users"], 1);
        assert!(Audit::batch(&fresh).is_empty());
        d["sessions"][0]["updated_at"] = json!("2");
        assert!(!audit.apply(&mut d, &Value::Null));
        assert!(d["sessions"][0]["project_evidence"].is_null());
        assert!(!audit.apply(&mut d, &json!("clear")));
        assert!(audit.entries.is_empty());
    }
}
