//! A display-only index of the already collected snapshot. Group membership
//! is neither a task dependency nor permission to share a local session.
use crate::{
    follow::{self, stamp, Report},
    identity::{auto_id, hint},
    project_scope::{Evidence, Reviews, Scope},
    records::{field, is_task_reference, rows},
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

// Only snapshot-local indices are used during construction. Persisted keys
// keep the original projectLinks.ts encoding used by project_rules.
type Id = usize;
type Groups = BTreeSet<Id>;
type Membership = (Id, Basis);

// Keep the machine-readable provenance separate from UI wording. A future
// history view can distinguish a directory from an explicit task link.
#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Basis {
    Hub,
    MissingProject,
    NoDirectory,
    OutlineOnly,
    EvidenceUnavailable,
    NoUserText,
    NoFileEvidence,
    CommandOnly,
    ReadsOnly,
    UnresolvedWrites,
    PackageCandidate,
    MultiplePackages,
    SkillDirectory,
    PluginDirectory,
    ContinuedHandoff,
    ContinuedFiles,
    MissingSession,
    Temporary,
    RequestedDirectory,
    ReviewedDirectory,
    ConflictingEvidence,
    MultipleTargets,
    MultipleOutputs,
    UnknownDirectory,
    ReviewWorkspace,
    MaintenanceMemory,
    FolderRule,
    AmbiguousFolder,
    AnchoredFolder,
    Folder,
    SessionRule,
    LinkedSession,
    AmbiguousSession,
    TaskRule,
    Maintenance,
    AmbiguousMaintenance,
    Background,
}

impl Basis {
    fn issue(self) -> Option<&'static str> {
        match self {
            Self::AmbiguousMaintenance
            | Self::AmbiguousSession
            | Self::AmbiguousFolder
            | Self::MultipleTargets
            | Self::MultiplePackages
            | Self::ConflictingEvidence
            | Self::MultipleOutputs => Some("conflict"),
            Self::MissingSession | Self::MissingProject => Some("missing_source"),
            Self::Temporary => Some("temporary"),
            Self::NoDirectory
            | Self::UnknownDirectory
            | Self::OutlineOnly
            | Self::EvidenceUnavailable
            | Self::NoUserText
            | Self::NoFileEvidence
            | Self::CommandOnly
            | Self::ReadsOnly
            | Self::UnresolvedWrites
            | Self::PackageCandidate => Some("insufficient"),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Hub => "中枢项目",
            Self::MissingProject => "未指定中枢项目",
            Self::NoDirectory => "缺少可信工作目录",
            Self::OutlineOnly => "目前只读到 DSH 摘要，尚未核对原始记录",
            Self::EvidenceUnavailable => "未能完整核对原始记录，暂不判断项目",
            Self::NoUserText => "未核实到用户正文，缺少明确的项目要求",
            Self::NoFileEvidence => "已核对正文，未找到明确项目或可核实的文件操作",
            Self::CommandOnly => "有命令执行回执，无法确认具体操作了哪些文件",
            Self::ReadsOnly => "仅核实到文件读取，资料所在目录不能确定项目",
            Self::UnresolvedWrites => "有文件写入或编辑，仍缺少明确的项目依据",
            Self::PackageCandidate => "发现插件或技能文件变更，尚不足以确认项目",
            Self::MultiplePackages => "修改了多个插件或技能目录，需核对是否跨项目",
            Self::SkillDirectory => "用户要求创建技能，多轮写入同一技能的说明和脚本",
            Self::PluginDirectory => "用户要求修改插件，多轮文件变更与已有插件项目一致",
            Self::ContinuedHandoff => "用户要求接续，已读到前一会话刚保存的同一版交接记录",
            Self::ContinuedFiles => "用户要求接续，核实到多份相同项目文件及后续修改",
            Self::MissingSession => "原会话不在本次读取范围内，缺少其他归属依据",
            Self::Temporary => "临时工作区，不自动建项目",
            Self::RequestedDirectory => "用户指定的工作目录与已有项目一致",
            Self::ReviewedDirectory => "多项复盘的项目文件指向同一子目录",
            Self::ConflictingEvidence => "项目目录依据不一致，暂不归组",
            Self::MultipleTargets => "用户请求指定了多个项目目录",
            Self::MultipleOutputs => "文件分布在多个工作子目录，需核对是否跨项目",
            Self::UnknownDirectory => "指定目录尚无可核实的项目",
            Self::ReviewWorkspace => "复盘来源与已登记的工作目录一致",
            Self::MaintenanceMemory => "复盘来源已关联维护项目",
            Self::FolderRule => "手动调整工作目录",
            Self::AmbiguousFolder => "同一目录关联多个项目",
            Self::AnchoredFolder => "同目录已有明确项目关联",
            Self::Folder => "按完整工作目录归集",
            Self::SessionRule => "手动调整会话",
            Self::LinkedSession => "已关联项目任务或维护项目",
            Self::AmbiguousSession => "会话关联多个项目",
            Self::TaskRule => "手动调整任务",
            Self::Maintenance => "已关联维护项目",
            Self::AmbiguousMaintenance => "任务关联多个维护项目",
            Self::Background => "自动运行、后台或转发会话",
        }
    }
}

#[derive(Serialize)]
struct Project {
    key: String,
    id: String,
    name: String,
    description: String,
    kind: &'static str,
    qualifier: String,
    updated: i64,
    sessions: Vec<usize>,
    #[serde(skip)]
    visible: bool,
}

#[derive(Default)]
struct Catalog {
    groups: Vec<Project>,
    keys: HashMap<String, Id>,
}
impl Catalog {
    fn add(&mut self, key: String, name: &str, kind: &'static str) -> Id {
        if let Some(&index) = self.keys.get(&key) {
            return index;
        }
        let index = self.groups.len();
        self.keys.insert(key.clone(), index);
        self.groups.push(Project {
            id: key.clone(),
            key,
            name: name.trim().to_owned(),
            description: String::new(),
            kind,
            qualifier: String::new(),
            updated: 0,
            sessions: vec![],
            visible: matches!(kind, "hub" | "maintained"),
        });
        index
    }

    fn directory(&mut self, source: &Value) -> Option<Id> {
        // Doubao's workspace can be an output location. Neither an imported
        // feed nor an MCP reference can establish a native working directory.
        if !matches!(
            field(source, "agent"),
            "codex" | "dsh" | "claude-code" | "myagents" | "gemini-cli" | "opencode" | "workbuddy"
        ) || is_task_reference(source)
        {
            return None;
        }
        self.folder(field(source, "workspace"))
    }

    fn folder(&mut self, raw: &str) -> Option<Id> {
        // Never group by a truncated path or display hidden control text.
        if raw.trim() != raw
            || raw.chars().count() >= 1024
            || !raw
                .split(['/', '\\'])
                .filter(|part| !part.is_empty())
                .all(|part| trellis_local::privacy::order_field(part, 1024))
        {
            return None;
        }
        let path = follow::folder(raw)?;
        let leaf = folder_name(raw);
        trellis_local::privacy::order_field(leaf, 80)
            .then(|| self.add(hint(&["folder", &path]), leaf, "folder"))
    }

    fn touch(&mut self, id: Id, at: i64) {
        let group = &mut self.groups[id];
        group.visible = true;
        group.updated = group.updated.max(at);
    }

    fn qualify(&mut self) {
        let mut names: HashMap<String, Vec<Id>> = HashMap::new();
        for (i, g) in self.groups.iter().enumerate().filter(|(_, g)| g.visible) {
            names.entry(g.name.to_lowercase()).or_default().push(i);
        }
        // A parent directory often contains a customer's or user's name.
        // Use a deterministic ordinal instead of exposing any path prefix.
        for group in names.values_mut().filter(|v| v.len() > 1) {
            group.sort_by_key(|&i| &self.groups[i].key);
            for (n, &i) in group.iter().enumerate() {
                self.groups[i].qualifier = format!("分组 {}", n + 1);
            }
        }
    }

    fn annotate(
        &self,
        row: &mut Value,
        membership: Membership,
        candidates: Option<&Groups>,
        inherited: bool,
    ) {
        let g = &self.groups[membership.0];
        clear_issue(row);
        if let Some(kind) = membership.1.issue() {
            row["view_issue"] = json!(kind);
            let mut names: Vec<_> = candidates
                .into_iter()
                .flatten()
                .filter_map(|&id| {
                    let group = &self.groups[id];
                    if !group.visible || group.kind == "unassigned" {
                        return None;
                    }
                    Some(if group.qualifier.is_empty() {
                        group.name.clone()
                    } else {
                        format!("{} · {}", group.name, group.qualifier)
                    })
                })
                .collect();
            names.sort();
            names.dedup();
            row["view_candidates"] = json!(names);
            if inherited {
                row["view_inherited"] = json!(true);
            }
        }
        row["view_project"] = json!(g.id);
        row["view_basis_kind"] = json!(membership.1);
        row["view_basis"] = json!(membership.1.label());
        row["view_name"] = if g.qualifier.is_empty() {
            json!(g.name)
        } else {
            json!(format!("{} · {}", g.name, g.qualifier))
        };
    }
}

fn clear_issue(row: &mut Value) {
    if let Some(o) = row.as_object_mut() {
        for k in ["view_issue", "view_candidates", "view_inherited"] {
            o.remove(k);
        }
    }
}

fn folder_name(raw: &str) -> &str {
    raw.trim()
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
}

fn unique(ids: &Groups) -> Option<Id> {
    ids.first().copied().filter(|_| ids.len() == 1)
}

/// Resolve redirects once per recorded rule. Moving a folder a second time
/// also moves earlier aliases. A malformed cycle cannot select a winner.
fn redirects(d: &Value, catalog: &mut Catalog) -> HashMap<String, Id> {
    let rules: BTreeMap<_, _> = rows(&d["local"]["tracking"]["rules"])
        .iter()
        .filter(|r| !field(r, "target").is_empty())
        .map(|r| (field(r, "id"), r))
        .collect();
    if rules.is_empty() {
        return HashMap::new();
    }
    let mut resolved = HashMap::new();
    let mut cyclic = HashSet::new();
    for &start in rules.keys() {
        let mut seen = HashSet::new();
        let mut next = start;
        let target = loop {
            if let Some(&id) = resolved.get(next) {
                break Some(id);
            }
            if cyclic.contains(next) || !seen.insert(next) {
                break None;
            }
            let rule = rules[next];
            let dest = field(rule, "target");
            if dest == "solo" {
                break Some(catalog.add(hint(&["single", next]), "单独跟进", "solo"));
            }
            if rules.contains_key(dest) {
                next = dest;
                continue;
            }
            break Some(catalog.add(dest.into(), field(rule, "name"), "custom"));
        };
        if let Some(id) = target {
            resolved.extend(seen.into_iter().map(|k| (k.to_owned(), id)));
        } else {
            cyclic.extend(seen);
        }
    }
    resolved
}

// Maintenance suggestions and aliases are not confirmed assignments. An
// explicit reference may still be ambiguous if several projects share it.
fn maintained(d: &Value, catalog: &mut Catalog) -> HashMap<String, Groups> {
    let mut assignments: HashMap<String, Groups> = HashMap::new();
    for u in rows(&d["local"]["upkeep"])
        .iter()
        .filter(|u| u["kind"] == "project" && u["state"] == "active" && u["suggested"] != true)
    {
        let refs = rows(&u["refs"]);
        let linked = refs
            .iter()
            .filter(|r| r["kind"] == "project")
            .filter_map(|r| catalog.keys.get(&hint(&["hub", field(r, "id")])).copied())
            .collect();
        let group = unique(&linked).unwrap_or_else(|| {
            catalog.add(
                hint(&["maintained", field(u, "id")]),
                field(u, "title"),
                "maintained",
            )
        });
        for r in refs {
            let id = field(r, "id");
            let subject = match field(r, "kind") {
                "session" => hint(&["session", field(r, "agent"), id]),
                "task" => hint(&["task", id]),
                "memory" => {
                    let Some((agent, workspace, path)) =
                        memory_key(field(r, "agent"), field(r, "workspace"), field(r, "path"))
                    else {
                        continue;
                    };
                    hint(&["memory", agent, workspace, path])
                }
                _ => continue,
            };
            assignments.entry(subject).or_default().insert(group);
        }
    }
    assignments
}

/// Only native hints and known temporary roots count. A normal project may
/// have a component named "temp" or a timestamp for a directory name.
fn temporary(source: &Value, temp: &str) -> bool {
    if source["agent"] == "workbuddy" && source["playground"] == true {
        return true;
    }
    temporary_path(field(source, "workspace"), temp)
}

fn temporary_path(raw: &str, temp: &str) -> bool {
    let raw = raw.replace('\\', "/");
    let path = raw.trim_end_matches('/');
    let under = |p: &str, root: &str| {
        !root.is_empty() && (p == root || p.strip_prefix(root).is_some_and(|s| s.starts_with('/')))
    };
    if path.starts_with('/') {
        return ["/tmp", "/var/tmp", "/private/tmp", temp]
            .iter()
            .any(|r| under(path, r));
    }
    if path.get(1..3) != Some(":/") {
        return false;
    }
    let path = path.to_ascii_lowercase();
    let rest = &path[3..];
    under(rest, "windows/temp")
        || rest
            .strip_prefix("users/")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(_, tail)| under(tail, "appdata/local/temp"))
        || (temp.len() > 3 && under(&path, &temp.to_ascii_lowercase()))
}

// Hub hashes a canonical Path. Only try the exact spelling already in the
// native index (plus Windows' verbatim drive prefix). Never open a path
// supplied by a session, look up a share, or use a display label as a path.
fn workspace_digest(raw: &str) -> String {
    use sha2::{Digest, Sha256};
    let path = raw.trim_end_matches(['/', '\\']);
    if path.get(1..3) == Some(":\\") || path.get(1..3) == Some(":/") {
        let canonical = format!(r"\\?\{}", path.replace('/', "\\"));
        return format!("{:x}", Sha256::digest(canonical.as_bytes()));
    }
    format!("{:x}", Sha256::digest(path.as_bytes()))
}

fn memory_key<'a>(
    agent: &'a str,
    workspace: &'a str,
    path: &'a str,
) -> Option<(&'a str, &'a str, &'a str)> {
    (!agent.is_empty() && !workspace.is_empty() && !path.is_empty())
        .then_some((agent, workspace, path))
}

fn review_roots<'a>(d: &'a Value, sessions: &[Session]) -> HashMap<&'a str, Id> {
    let bindings = rows(&d["hub"]["myagents_workspaces"]);
    let mut folders = HashMap::new();
    if bindings.is_empty() {
        return folders;
    }
    let mut known = HashMap::new();
    for (s, src) in sessions.iter().zip(rows(&d["sessions"])) {
        if src["agent"] == "myagents" && !s.temporary {
            if let Some(id) = s.folder {
                known.insert(workspace_digest(field(src, "workspace")), id);
            }
        }
    }
    let mut seen = HashSet::new();
    for binding in bindings {
        let label = field(binding, "label");
        if !seen.insert(label) {
            folders.remove(label);
        } else if let Some(&folder) = known.get(field(binding, "root_digest")) {
            folders.insert(label, folder);
        }
    }
    folders
}

struct Session {
    subject: String,
    folder: Option<Id>,
    temporary: bool,
    linked: Groups,
    candidates: Groups,
    members: Groups,
    quiet: bool,
    updated: i64,
    primary: Option<Membership>,
}

struct LocalTask<'a> {
    subject: String,
    session: Option<usize>,
    folder: Option<Id>,
    visible: bool,
    maintained_memory: Option<&'a Groups>,
    registered: bool,
}

fn evidence(src: &Value) -> Option<Evidence> {
    if !matches!(
        field(src, "agent"),
        "myagents" | "claude-code" | "doubao" | "dsh"
    ) {
        return None;
    }
    serde_json::from_value(src.get("project_evidence")?.clone()).ok()
}

fn scope_for(src: &Value, evidence: Option<&Evidence>) -> Scope {
    let mut scope = src
        .get("scope")
        .and_then(|v| serde_json::from_value::<Scope>(v.clone()).ok())
        .unwrap_or_default();
    if let Some(e) = evidence {
        scope.merge(e.scope.clone());
    }
    scope
}

fn insufficient(src: &Value, e: Option<&Evidence>) -> Basis {
    match e {
        None if src["audit_unavailable"] == true || src["shared_sdk"] == true => {
            Basis::EvidenceUnavailable
        }
        None if src["agent"] == "dsh" => Basis::OutlineOnly,
        None => Basis::NoDirectory,
        Some(e) if e.users == 0 => Basis::NoUserText,
        Some(e) if e.candidate => Basis::PackageCandidate,
        Some(e) if e.writes > 0 => Basis::UnresolvedWrites,
        Some(e) if e.reads > 0 => Basis::ReadsOnly,
        Some(e) if e.command_receipt => Basis::CommandOnly,
        Some(_) => Basis::NoFileEvidence,
    }
}

fn shared_evidence(
    sources: &[Value],
    sessions: &[Session],
    extracted: &[Value],
    local: &[LocalTask<'_>],
    catalog: &mut Catalog,
    unassigned: Id,
    temp: &str,
) -> HashMap<usize, Membership> {
    let eligible = |i: usize| {
        let s = &sessions[i];
        let src = &sources[i];
        (s.folder.is_none() || s.temporary)
            && s.linked.is_empty()
            && !s.quiet
            && !is_task_reference(src)
            && src["child"] != true
            && src["forwarded"] != true
            && field(src, "routine").is_empty()
            && trellis_local::clients::builtin(field(src, "agent")).is_some()
    };
    // Don't let a background-only, synthetic or temporary record establish
    // the destination of a user request. Match exact directory keys only.
    let mut known = HashMap::new();
    for s in sessions {
        if let Some(f) = s.folder.filter(|_| !s.temporary && !s.quiet) {
            known.insert(catalog.groups[f].key.clone(), f);
        }
    }
    let mut reviews = HashMap::<usize, Reviews>::new();
    for (t, task) in extracted.iter().zip(local) {
        if t["reviewed_item"] != true || t["saved_only"] == true || !task.visible {
            continue;
        }
        if let Some(i) = task
            .session
            .filter(|&i| eligible(i) && !sessions[i].temporary && sources[i]["agent"] != "doubao")
        {
            reviews.entry(i).or_default().add(t);
        }
    }
    let mut results = HashMap::new();
    let mut nested_roots = HashMap::new();
    for (&i, review) in &reviews {
        if let Some(f) = review
            .root(field(&sources[i], "workspace"))
            .filter(|dir| !temporary_path(dir, temp))
            .and_then(|dir| catalog.folder(dir))
        {
            nested_roots.insert(i, f);
            let src = &sources[i];
            let extra = evidence(src);
            let scope = scope_for(src, extra.as_ref());
            if (scope.is_empty() || scope == Scope::Directory(catalog.groups[f].key.clone()))
                && !extra.is_some_and(|e| {
                    e.multiple || e.package.is_some_and(|p| p.key != catalog.groups[f].key)
                })
            {
                known.insert(catalog.groups[f].key.clone(), f);
            }
        }
    }
    for (i, src) in sources.iter().enumerate().filter(|(i, _)| eligible(*i)) {
        let extra = evidence(src);
        let scope = scope_for(src, extra.as_ref());
        let package = extra.as_ref().and_then(|e| e.package.as_ref());
        let nested = nested_roots.get(&i).copied();
        let decision = match scope {
            Scope::Multiple(_) => (unassigned, Basis::MultipleTargets),
            _ if extra.as_ref().is_some_and(|e| e.multiple) => {
                (unassigned, Basis::MultiplePackages)
            }
            _ if package.is_some_and(|p| {
                nested.is_some_and(|f| catalog.groups[f].key != p.key)
                    || matches!(&scope, Scope::Directory(key) if key != &p.key)
            }) =>
            {
                (unassigned, Basis::ConflictingEvidence)
            }
            _ if src["agent"] == "doubao" && rows(&src["output_counts"]).len() >= 2 => {
                (unassigned, Basis::MultipleOutputs)
            }
            _ if reviews.get(&i).is_some_and(|r| r.conflict()) => {
                (unassigned, Basis::ConflictingEvidence)
            }
            Scope::Unclear => (unassigned, Basis::UnknownDirectory),
            Scope::Directory(key) => {
                if nested.is_some_and(|f| catalog.groups[f].key != key) {
                    (unassigned, Basis::ConflictingEvidence)
                } else if let Some(f) = known.get(&key).copied().or(nested) {
                    (f, Basis::RequestedDirectory)
                } else {
                    (unassigned, Basis::UnknownDirectory)
                }
            }
            Scope::Empty => match nested {
                Some(f) => (f, Basis::ReviewedDirectory),
                None if sessions[i].temporary => continue,
                None => match package {
                    Some(p) if p.new_skill.is_some() => {
                        let id =
                            catalog.add(p.key.clone(), p.new_skill.as_deref().unwrap(), "folder");
                        (id, Basis::SkillDirectory)
                    }
                    Some(p) if known.contains_key(&p.key) => {
                        (known[&p.key], Basis::PluginDirectory)
                    }
                    _ => (unassigned, insufficient(src, extra.as_ref())),
                },
            },
        };
        results.insert(i, decision);
    }
    results
}

/// Build one index per snapshot. Full extracted rows are necessary here:
/// SessionRow.candidates is only a short list of outstanding tasks.
pub(crate) fn project(d: &mut Value, report: &Report) {
    build(d, report, true, true)
}

#[cfg(test)]
pub(crate) fn directory_baseline(d: &mut Value, report: &Report) {
    build(d, report, false, false)
}

#[cfg(test)]
pub(crate) fn continuity_baseline(d: &mut Value, report: &Report) {
    build(d, report, true, false)
}

fn build(d: &mut Value, report: &Report, shared: bool, continuity: bool) {
    let mut catalog = Catalog::default();
    let unassigned = catalog.add(hint(&["unassigned"]), "未归类", "unassigned");
    let mut names = HashMap::<String, usize>::new();
    for p in rows(&d["hub"]["projects"]) {
        let id = field(p, "id");
        let index = catalog.add(hint(&["hub", id]), field(p, "name"), "hub");
        let group = &mut catalog.groups[index];
        group.id = id.into();
        group.description = field(p, "description").into();
        group.updated = stamp(&p["updated_at"]);
    }
    let upkeep = maintained(d, &mut catalog);
    for g in &catalog.groups {
        *names.entry(g.name.to_lowercase()).or_default() += 1;
    }
    let hub = rows(&d["hub"]["tasks"]);
    let hub_groups: Vec<_> = hub
        .iter()
        .map(|t| {
            let choice = catalog
                .keys
                .get(&hint(&["hub", field(t, "project_id")]))
                .map(|&id| (id, Basis::Hub))
                .unwrap_or((unassigned, Basis::MissingProject));
            if t["status"] != "hidden" {
                catalog.touch(choice.0, stamp(&t["updated_at"]));
            }
            choice
        })
        .collect();
    let sources = rows(&d["sessions"]);
    let temp = std::env::temp_dir().to_string_lossy().replace('\\', "/");
    let temp = temp.trim_end_matches('/');
    let mut by_session = HashMap::new();
    let mut sessions: Vec<_> = sources
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (agent, id) = (field(s, "agent"), field(s, "id"));
            if !agent.is_empty() && !id.is_empty() {
                by_session.insert((agent, id), i);
            }
            let subject = hint(&["session", agent, id]);
            Session {
                linked: upkeep.get(&subject).cloned().unwrap_or_default(),
                candidates: Groups::new(),
                subject,
                folder: catalog.directory(s),
                temporary: temporary(s, temp),
                members: Groups::new(),
                primary: None,
                quiet: false,
                updated: 0,
            }
        })
        .collect();
    for row in &report.sessions {
        let s = &sources[row.index];
        let session = &mut sessions[row.index];
        session.updated = row.updated;
        session.quiet = !row.pinned
            && (row.routine
                || row.background
                || (s["forwarded"] == true
                    && s["messages"] == 1
                    && matches!(field(s, "state"), "idle" | "unknown" | "done")
                    && !follow::needs_reply(s)));
        for &i in &row.linked {
            if hub[i]["status"] != "hidden" {
                session.quiet = false;
                if hub_groups[i].0 != unassigned {
                    session.linked.insert(hub_groups[i].0);
                }
            }
        }
    }
    let mut anchors: HashMap<Id, Groups> = HashMap::new();
    for s in &sessions {
        if let Some(folder) = s.folder.filter(|_| !s.temporary) {
            anchors.entry(folder).or_default().extend(&s.linked);
        }
    }
    let extracted = rows(&d["extracted"]);
    let roots = review_roots(d, &sessions);
    let docs: HashSet<_> = rows(&d["hub"]["memory_docs"])
        .iter()
        .filter_map(|m| {
            memory_key(
                field(m, "source_id"),
                field(m, "workspace"),
                field(m, "rel_path"),
            )
        })
        .collect();
    let local: Vec<_> = extracted
        .iter()
        .map(|t| {
            let key = auto_id(t);
            let subject = hint(&["task", &key]);
            let session = by_session
                .get(&(field(t, "agent"), field(t, "session")))
                .copied();
            // A live source session wins. For a detached review we need a
            // current document with the same source, label AND relative path.
            let memory = memory_key(field(t, "agent"), field(t, "workspace"), field(t, "path"))
                .filter(|k| session.is_none() && t["reviewed_item"] == true && docs.contains(k));
            let registered = memory.and_then(|(agent, label, _)| {
                if agent == "myagents" {
                    roots.get(label).copied()
                } else {
                    None
                }
            });
            let maintained_memory = memory.and_then(|(agent, label, path)| {
                upkeep.get(&hint(&["memory", agent, label, path]))
            });
            let folder = match session {
                Some(i) => sessions[i].folder.filter(|_| !sessions[i].temporary),
                None if t["reviewed_item"] == true && !temporary(t, temp) => {
                    registered.or_else(|| catalog.directory(t))
                }
                _ => None,
            };
            let visible =
                crate::local::task_status(t, field(&d["local"]["flags"], &key)) != "hidden";
            if visible {
                if let Some(i) = session {
                    sessions[i].quiet = false;
                }
                if let (Some(f), Some(ids)) = (folder, upkeep.get(&subject)) {
                    anchors.entry(f).or_default().extend(ids);
                }
            }
            LocalTask {
                subject,
                session,
                folder,
                visible,
                maintained_memory,
                registered: registered.is_some(),
            }
        })
        .collect();
    // Resolve shared workspaces separately. They can inherit an established
    // directory's destination, but must never establish an anchor for peers.
    let inferred = if shared {
        shared_evidence(
            sources,
            &sessions,
            extracted,
            &local,
            &mut catalog,
            unassigned,
            temp,
        )
    } else {
        HashMap::new()
    };
    let manual = redirects(d, &mut catalog);
    let folder_choice = |folder: Option<Id>| -> Membership {
        let Some(f) = folder else {
            return (unassigned, Basis::NoDirectory);
        };
        let folder = &catalog.groups[f];
        if let Some(ids) = anchors.get(&f) {
            if ids.len() > 1 {
                return (unassigned, Basis::AmbiguousFolder);
            }
            if let Some(id) = unique(ids) {
                let name = folder.name.to_lowercase();
                if names.get(&name) == Some(&1) && catalog.groups[id].name.to_lowercase() == name {
                    return (id, Basis::AnchoredFolder);
                }
            }
        }
        (f, Basis::Folder)
    };
    for (index, s) in sessions.iter_mut().enumerate() {
        if s.quiet && s.linked.is_empty() && !manual.contains_key(&s.subject) {
            continue;
        }
        let choice = if let Some(&id) = manual.get(&s.subject) {
            (id, Basis::SessionRule)
        } else if let Some(&id) = s.folder.and_then(|f| manual.get(&catalog.groups[f].key)) {
            (id, Basis::FolderRule)
        } else if let Some(id) = unique(&s.linked) {
            (id, Basis::LinkedSession)
        } else if s.linked.len() > 1 {
            (unassigned, Basis::AmbiguousSession)
        } else if let Some(&(folder, basis)) = inferred.get(&index) {
            if folder == unassigned {
                (unassigned, basis)
            } else if let Some(&id) = manual.get(&catalog.groups[folder].key) {
                (id, Basis::FolderRule)
            } else {
                match folder_choice(Some(folder)) {
                    (id, Basis::Folder | Basis::AnchoredFolder) => (id, basis),
                    choice => choice,
                }
            }
        } else if s.temporary {
            (unassigned, Basis::Temporary)
        } else {
            folder_choice(s.folder)
        };
        s.primary = Some(choice);
        match choice.1 {
            Basis::AmbiguousSession => s.candidates.clone_from(&s.linked),
            Basis::AmbiguousFolder => {
                let folder = inferred.get(&index).map(|m| m.0).or(s.folder);
                if let Some(ids) = folder.and_then(|f| anchors.get(&f)) {
                    s.candidates.clone_from(ids);
                }
            }
            Basis::MultipleTargets | Basis::ConflictingEvidence => {
                let extra = evidence(&sources[index]);
                let scope = json!(scope_for(&sources[index], extra.as_ref()));
                for key in rows(&scope["multiple"])
                    .iter()
                    .chain(scope.get("directory"))
                    .filter_map(Value::as_str)
                    .chain(
                        extra
                            .as_ref()
                            .and_then(|e| e.package.as_ref())
                            .map(|p| p.key.as_str()),
                    )
                {
                    if let Some(&f) = catalog.keys.get(key) {
                        if let Some(ids) = anchors.get(&f).filter(|g| g.len() > 1) {
                            s.candidates.extend(ids);
                        } else {
                            s.candidates.insert(
                                manual
                                    .get(key)
                                    .copied()
                                    .unwrap_or_else(|| folder_choice(Some(f)).0),
                            );
                        }
                    }
                }
            }
            _ => {}
        }
        s.members.extend(&s.linked);
        s.members.insert(choice.0);
    }
    // Freeze the first pass. A session resolved by a prior conversation
    // cannot turn around and promote its own successor in the same snapshot.
    use crate::project_continuity::{self, Peer, Reason};
    let links = if continuity {
        let peers: Vec<_> = sessions
            .iter()
            .enumerate()
            .filter_map(|(index, s)| {
                let (id, basis) = s.primary?;
                let row = &sources[index];
                if s.quiet
                    || s.temporary
                    || row["child"] == true
                    || row["forwarded"] == true
                    || !field(row, "routine").is_empty()
                    || is_task_reference(row)
                    || !matches!(
                        field(row, "agent"),
                        "dsh" | "myagents" | "claude-code" | "doubao"
                    )
                {
                    return None;
                }
                let root = match basis {
                    Basis::Folder
                    | Basis::AnchoredFolder
                    | Basis::FolderRule
                    | Basis::LinkedSession => s.folder.map(|f| catalog.groups[f].key.as_str()),
                    Basis::SkillDirectory
                    | Basis::PluginDirectory
                    | Basis::ReviewedDirectory
                    | Basis::RequestedDirectory => inferred
                        .get(&index)
                        .map(|&(f, _)| catalog.groups[f].key.as_str()),
                    _ => None,
                };
                let target = id == unassigned
                    && s.linked.is_empty()
                    && matches!(
                        basis,
                        Basis::ReadsOnly
                            | Basis::UnresolvedWrites
                            | Basis::NoFileEvidence
                            | Basis::CommandOnly
                            | Basis::PackageCandidate
                    );
                Some(Peer {
                    index,
                    row,
                    root,
                    target,
                })
            })
            .collect();
        project_continuity::find(&peers)
    } else {
        Vec::new()
    };
    for link in &links {
        let basis = match link.reason {
            Reason::Reference => continue,
            Reason::Handoff => Basis::ContinuedHandoff,
            Reason::SameFiles => Basis::ContinuedFiles,
        };
        let Some((id, _)) = sessions[link.before].primary else {
            continue;
        };
        let s = &mut sessions[link.after];
        s.primary = Some((id, basis));
        s.members.remove(&unassigned);
        s.members.insert(id);
    }
    let mut local_groups = Vec::with_capacity(local.len());
    let mut task_issues = HashMap::new();
    for (task, t) in local.into_iter().zip(extracted) {
        let choice = if let Some(&id) = manual.get(&task.subject) {
            (id, Basis::TaskRule)
        } else if let Some(groups) = upkeep.get(&task.subject) {
            unique(groups)
                .map(|id| (id, Basis::Maintenance))
                .unwrap_or((unassigned, Basis::AmbiguousMaintenance))
        } else if let Some(choice) = task.session.and_then(|i| sessions[i].primary) {
            choice
        } else if let Some(&id) = task.folder.and_then(|f| manual.get(&catalog.groups[f].key)) {
            (id, Basis::FolderRule)
        } else if let Some(groups) = task.maintained_memory {
            unique(groups)
                .map(|id| (id, Basis::MaintenanceMemory))
                .unwrap_or((unassigned, Basis::AmbiguousMaintenance))
        } else {
            match folder_choice(task.folder) {
                (id, Basis::Folder | Basis::AnchoredFolder) if task.registered => {
                    (id, Basis::ReviewWorkspace)
                }
                (id, Basis::NoDirectory)
                    if task.session.is_none() && !field(t, "session").is_empty() =>
                {
                    (id, Basis::MissingSession)
                }
                choice => choice,
            }
        };
        if let Some(i) = task.session.filter(|_| task.visible) {
            sessions[i].members.insert(choice.0);
        }
        if choice.0 == unassigned {
            let parent = task
                .session
                .filter(|&i| sessions[i].primary == Some(choice));
            let options = if let Some(i) = parent {
                Some(&sessions[i].candidates)
            } else if choice.1 == Basis::AmbiguousMaintenance {
                upkeep.get(&task.subject).or(task.maintained_memory)
            } else {
                task.folder.and_then(|f| anchors.get(&f))
            };
            task_issues.insert(local_groups.len(), (options.cloned(), parent.is_some()));
        }
        local_groups.push((choice, task.visible));
    }
    for (i, s) in sessions.iter().enumerate() {
        for &id in &s.members {
            catalog.touch(id, s.updated);
            catalog.groups[id].sessions.push(i);
        }
    }
    for (t, &(choice, visible)) in extracted.iter().zip(&local_groups) {
        if visible {
            catalog.touch(choice.0, stamp(&t["updated_at"]));
        }
    }
    catalog.qualify();
    for g in &mut catalog.groups {
        g.sessions
            .sort_by_key(|&i| std::cmp::Reverse(sessions[i].updated));
    }
    for (i, choice) in hub_groups.into_iter().enumerate() {
        catalog.annotate(&mut d["hub"]["tasks"][i], choice, None, false);
    }
    for (i, (choice, _)) in local_groups.into_iter().enumerate() {
        let (options, inherited) = task_issues.remove(&i).unwrap_or_default();
        catalog.annotate(&mut d["extracted"][i], choice, options.as_ref(), inherited);
    }
    for (i, s) in sessions.iter().enumerate() {
        let row = &mut d["sessions"][i];
        if let Some(o) = row.as_object_mut() {
            for key in [
                "view_previous",
                "view_next",
                "view_references",
                "view_user_previous",
                "view_user_next",
            ] {
                o.remove(key);
            }
        }
        if let Some(choice) = s.primary {
            catalog.annotate(row, choice, Some(&s.candidates), false);
            if choice.1 == Basis::MultipleOutputs {
                let counts = rows(&row["output_counts"]);
                let files: u64 = counts.iter().filter_map(Value::as_u64).sum();
                row["view_basis"] = json!(format!(
                    "{files} 个文件分布在 {} 个工作子目录，需核对是否跨项目",
                    counts.len()
                ));
            } else if matches!(choice.1, Basis::PluginDirectory | Basis::SkillDirectory) {
                let changes = &row["project_evidence"]["package"];
                if let (Some(files), Some(turns)) =
                    (changes["files"].as_u64(), changes["turns"].as_u64())
                {
                    row["view_basis"] = json!(format!(
                        "{} · {turns} 轮修改 {files} 个文件",
                        choice.1.label()
                    ));
                }
            }
        } else {
            clear_issue(row);
            row["view_project"] = json!("");
            row["view_name"] = json!("");
            row["view_basis_kind"] = json!(Basis::Background);
            row["view_basis"] = json!(Basis::Background.label());
        }
        if let Some(f) = s
            .folder
            .filter(|&f| !s.temporary || manual.contains_key(&catalog.groups[f].key))
        {
            row["view_folder"] = json!(catalog.groups[f].key);
            row["view_folder_name"] = json!(folder_name(field(row, "workspace")));
        } else if let Some(obj) = row.as_object_mut() {
            obj.remove("view_folder");
            obj.remove("view_folder_name");
        }
    }
    for link in links {
        let mut push = |i: usize, key: &str, j: usize| {
            let list = &mut d["sessions"][i][key];
            if let Some(a) = list.as_array_mut() {
                a.push(json!(j))
            } else {
                *list = json!([j])
            }
        };
        if link.reason == Reason::Reference {
            push(link.after, "view_references", link.before);
        } else {
            push(link.after, "view_previous", link.before);
            push(link.before, "view_next", link.after);
        }
    }
    catalog.groups.retain(|g| g.visible);
    catalog.groups.sort_by(|a, b| {
        (a.kind == "unassigned")
            .cmp(&(b.kind == "unassigned"))
            .then_with(|| b.updated.cmp(&a.updated))
            .then_with(|| a.key.cmp(&b.key))
    });
    d["project_views"] = json!(catalog.groups);
    crate::projects::book::link(d);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refresh(d: &mut Value) {
        let report = follow::analyze(d, 0);
        project(d, &report);
    }

    fn group<'a>(d: &'a Value, id: &str) -> &'a Value {
        rows(&d["project_views"])
            .iter()
            .find(|v| v["id"] == id)
            .unwrap()
    }

    #[test]
    fn continuity_connects_both_sessions_and_their_tasks_until_manually_overridden() {
        use crate::project_scope::Activity;
        let mut from = Activity::default();
        let mut to = Activity::default();
        from.user_at("整理调研", 1000);
        to.user_at("继续上次的工作", 4000);
        for (i, name) in ["report.md", "pricing.xlsx"].iter().enumerate() {
            let path = format!("D:/Work/Orchid/{name}");
            from.file_at(&path, true, 1, 2000 + i as i64, None);
            to.file_at(&path, i == 1, 1, 5000 + i as i64, None);
        }
        let mut d = json!({"sessions":[
            {"agent":"dsh","id":"first","workspace":"D:/Work/Orchid","project_evidence":from.finish()},
            {"agent":"dsh","id":"later","workspace":"D:/dsh","project_evidence":to.finish()}],
            "extracted":[{"agent":"dsh","session":"later","key":"x"}]});
        refresh(&mut d);
        assert_eq!(d["sessions"][1]["view_basis_kind"], "continued_files");
        assert_eq!(d["sessions"][0]["view_next"], json!([1]));
        assert_eq!(d["sessions"][1]["view_previous"], json!([0]));
        assert_eq!(
            d["sessions"][1]["view_project"],
            d["sessions"][0]["view_project"]
        );
        assert_eq!(
            d["extracted"][0]["view_project"],
            d["sessions"][0]["view_project"]
        );
        d["local"]["tracking"]["rules"] =
            json!([{"id":hint(&["session","dsh","later"]),"target":"solo"}]);
        refresh(&mut d);
        assert_eq!(d["sessions"][1]["view_basis_kind"], "session_rule");
        assert!(d["sessions"][0]["view_next"].is_null());
        assert!(d["sessions"][1]["view_previous"].is_null());
    }

    #[test]
    fn plugin_changes_need_a_confirmed_root_and_do_not_override_manual_choices() {
        let mut d = json!({"sessions":[
            {"agent":"dsh","id":"one","workspace":"D:/DSH"},
            {"agent":"codex","id":"two","workspace":"E:/DSH/plugins/Orchid"}],
            "extracted":[{"agent":"dsh","session":"one","key":"x"}]});
        let changelog = |request: &str| {
            let mut a = crate::project_scope::Activity::default();
            a.user(request);
            a.file("D:/DSH/plugins/Orchid/README.md", true, 1);
            a.file("D:/DSH/plugins/Orchid/package.json", true, 1);
            a.user("继续");
            a.file("d:/dsh/plugins/orchid/index.js", true, 2);
            a.file("D:/DSH/temp/check.js", true, 2);
            json!(a.finish())
        };
        d["sessions"][0]["project_evidence"] = changelog("请优化「工具插件」");
        refresh(&mut d);
        assert_eq!(d["sessions"][0]["view_basis_kind"], "package_candidate");
        d["sessions"][1]["workspace"] = json!("D:/DSH/plugins/Orchid");
        refresh(&mut d);
        assert_eq!(d["sessions"][0]["view_basis_kind"], "plugin_directory");
        assert_eq!(
            d["extracted"][0]["view_project"],
            d["sessions"][1]["view_project"]
        );
        for user in [
            "示例：修改插件",
            "他说「优化插件」",
            "不修改这个插件",
            "使用插件",
            "「修改插件」",
        ] {
            let mut weak = d.clone();
            weak["sessions"][0]["project_evidence"] = changelog(user);
            refresh(&mut weak);
            assert_eq!(weak["sessions"][0]["view_issue"], "insufficient");
        }
        d["sessions"][0]["scope"] = json!(Scope::Directory(hint(&["folder", "d:/other"])));
        refresh(&mut d);
        assert_eq!(d["sessions"][0]["view_issue"], "conflict");
        d["local"]["tracking"]["rules"] =
            json!([{"id":hint(&["session","dsh","one"]),"target":"solo"}]);
        refresh(&mut d);
        assert_eq!(d["sessions"][0]["view_basis_kind"], "session_rule");
    }

    #[test]
    fn one_generic_workspace_allows_two_destinations_without_spreading() {
        let mut d = json!({"sessions":[
            {"agent":"codex","id":"one","workspace":"D:/Acme/Orchid"},
            {"agent":"codex","id":"two","workspace":"D:/Beta/Orchid"},
            {"agent":"dsh","id":"a","workspace":"D:/dsh"},
            {"agent":"dsh","id":"b","workspace":"D:/dsh"},
            {"agent":"dsh","id":"c","workspace":"D:/dsh","title":"D:/Acme/Orchid"},
            {"agent":"workbuddy","id":"p","workspace":"D:/created","playground":true},
            {"agent":"myagents","id":"m","workspace":"D:/myagents"},
            {"agent":"codex","id":"n","workspace":"D:/Clients/Tulip"},
            {"agent":"codex","id":"z","workspace":"D:/Temp/Orchid","detail":"来自 MCP 任务引用"},
            {"agent":"feed","id":"f","workspace":"D:/dsh"}],
            "extracted":[{"agent":"dsh","session":"a","key":"x","status":"doing"}]});
        let directive = |path: &str| {
            let mut s = Scope::default();
            s.observe(&format!("项目目录：{path}"));
            json!(s)
        };
        for i in [2, 5, 7, 8, 9] {
            d["sessions"][i]["scope"] = directive("d:/acme/orchid");
        }
        d["sessions"][3]["scope"] = directive("D:/Beta/Orchid");
        d["sessions"][6]["scope"] = directive("D:/Elsewhere/Orchid");
        refresh(&mut d);
        let ss = rows(&d["sessions"]);
        assert_eq!(ss[0]["view_project"], ss[2]["view_project"]);
        assert_eq!(ss[1]["view_project"], ss[3]["view_project"]);
        assert_eq!(ss[5]["view_project"], ss[2]["view_project"]);
        assert_ne!(ss[7]["view_project"], ss[2]["view_project"]);
        assert_ne!(ss[2]["view_project"], ss[3]["view_project"]);
        for i in [4, 6, 8, 9] {
            assert_eq!(ss[i]["view_project"], hint(&["unassigned"]));
        }
        assert_eq!(d["extracted"][0]["view_project"], ss[0]["view_project"]);
        assert!(ss[2]["view_folder"].is_null());
        assert_eq!(ss[2]["workspace"], "D:/dsh");
        assert_eq!(ss[2]["view_basis_kind"], "requested_directory");
        d["local"]["tracking"]["rules"] =
            json!([{"id":hint(&["session","dsh","a"]),"target":"solo"}]);
        d["sessions"][3]["scope"] = json!(Scope::Multiple(vec![
            hint(&["folder", "d:/acme/orchid"]),
            hint(&["folder", "d:/beta/orchid"])
        ]));
        refresh(&mut d);
        assert_eq!(d["sessions"][2]["view_basis_kind"], "session_rule");
        assert_eq!(d["sessions"][3]["view_basis_kind"], "multiple_targets");
        assert_eq!(d["sessions"][3]["view_issue"], "conflict");
        assert_eq!(rows(&d["sessions"][3]["view_candidates"]).len(), 2);
        assert_eq!(d["sessions"][3]["view_project"], hint(&["unassigned"]));
    }

    #[test]
    fn corroborating_reviews_are_local_to_one_session_and_one_project_root() {
        let mut d = json!({"sessions":[{"agent":"dsh","id":"one","workspace":"D:/dsh"},
            {"agent":"dsh","id":"two","workspace":"D:/dsh"}],
            "extracted":[
              {"agent":"dsh","session":"one","key":"review-a","reviewed_item":true,
               "files":["D:/dsh/plugins/Orchid/a.js","D:/dsh/plugins/Orchid/README.md"]},
              {"agent":"dsh","session":"one","key":"review-b","reviewed_item":true,
               "files":["d:/DSH/plugins/orchid/a.js","d:/DSH/plugins/orchid/b.js"]}]});
        let before = d.clone();
        refresh(&mut d);
        let group = hint(&["folder", "d:/dsh/plugins/orchid"]);
        assert_eq!(d["sessions"][0]["view_project"], group);
        assert_eq!(d["sessions"][0]["view_basis_kind"], "reviewed_directory");
        assert!(rows(&d["extracted"])
            .iter()
            .all(|t| t["view_project"] == group));
        assert_eq!(d["sessions"][1]["view_project"], hint(&["unassigned"]));
        assert!(d["sessions"][0]["view_folder"].is_null());
        assert!(!d["project_views"].to_string().contains("plugins"));
        for path in [
            "D:/dsh/plugins/Other/b.js",
            "D:/dsh/plugins/Orchid/README.md",
            "D:/dsh/plugins/Orchid/../other.js",
            "//server/share/file.js",
            "relative.js",
        ] {
            let mut changed = before.clone();
            changed["extracted"][1]["files"][1] = json!(path);
            refresh(&mut changed);
            assert_eq!(
                changed["sessions"][0]["view_project"],
                hint(&["unassigned"])
            );
        }
        let mut conflicting = before.clone();
        conflicting["sessions"][0]["scope"] =
            json!(Scope::Directory(hint(&["folder", "d:/different"])));
        refresh(&mut conflicting);
        assert_eq!(
            conflicting["sessions"][0]["view_basis_kind"],
            "conflicting_evidence"
        );
        for (k, v) in [
            ("session", json!("two")),
            ("reviewed_item", json!(false)),
            ("status", json!("hidden")),
        ] {
            let mut changed = before.clone();
            changed["extracted"][1][k] = v;
            refresh(&mut changed);
            assert_eq!(
                changed["sessions"][0]["view_project"],
                hint(&["unassigned"])
            );
        }
    }

    #[test]
    fn temporary_workspaces_keep_work_and_explicit_assignments() {
        let root = r"C:\Users\A\AppData\Local\Temp\work-123";
        let mut d = json!({"sessions":[
            {"agent":"codex","id":"a","workspace":root},
            {"agent":"dsh","id":"b","workspace":"/tmp/build/project"},
            {"agent":"workbuddy","id":"c","workspace":"/work/2026-01-01","playground":true},
            {"agent":"workbuddy","id":"d","workspace":"/work/2026-01-02"},
            {"agent":"codex","id":"e","workspace":"C:/Users/A/AppData/Local/Template/Studio"},
            {"agent":"codex","id":"f","workspace":"D:/archive/temp/Studio"},
            {"agent":"codex","id":"g","workspace":root}],
            "extracted":[{"agent":"codex","session":"a","key":"x"}],
            "local":{"tracking":{"rules":[{"id":hint(&["session","codex","g"]),"target":"solo"}]}}});
        refresh(&mut d);
        for s in &rows(&d["sessions"])[..3] {
            assert_eq!(s["view_basis_kind"], "temporary");
            assert!(s["view_folder"].is_null());
        }
        assert_eq!(d["extracted"][0]["view_project"], hint(&["unassigned"]));
        assert_eq!(d["sessions"][0]["workspace"], root);
        for s in &rows(&d["sessions"])[3..6] {
            assert_eq!(s["view_basis_kind"], "folder");
        }
        assert_eq!(d["sessions"][6]["view_basis_kind"], "session_rule");
        assert!(temporary(
            &json!({"workspace":"d:/CACHE/custom/child"}),
            "D:/cache/custom"
        ));
        let key = hint(&["folder", &follow::folder(root).unwrap()]);
        d["local"]["tracking"]["rules"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":key,"target":"solo"}));
        refresh(&mut d);
        assert_eq!(d["sessions"][0]["view_basis_kind"], "folder_rule");
        assert_eq!(d["sessions"][6]["view_basis_kind"], "session_rule");
    }

    #[test]
    fn detached_reviews_require_exact_evidence_and_respect_existing_session() {
        let root = r"E:\garden\Orchid";
        let digest = workspace_digest(root);
        let doc =
            |label: &str| json!({"source_id":"myagents","workspace":label,"rel_path":"notes.md"});
        let review = |key: &str, label: &str| {
            json!({"agent":"myagents","reviewed_item":true,"key":key,
            "workspace":label,"path":"notes.md","status":"done"})
        };
        let mut d = json!({"sessions":[
            {"agent":"myagents","id":"a","workspace":"E:/garden/Orchid/"},
            {"agent":"myagents","id":"b","workspace":"E:/second/Orchid"}],
            "hub":{"myagents_workspaces":[{"label":"old-label","root_digest":digest}],
                "memory_docs":[doc("old-label"),doc("Orchid"),doc("other")]},
            "local":{"upkeep":[{"id":"u","kind":"project","state":"active","title":"History",
                "refs":[{"kind":"memory","agent":"myagents","workspace":"other","path":"notes.md"}]}]},
            "extracted":[review("review-1","old-label"),review("review-2","Orchid"),
                review("review-3","other"),review("review-4","old-label"),review("review-5","old-label")]});
        d["extracted"][3]["session"] = json!("b");
        d["extracted"][4]["session"] = json!("absent");
        d["extracted"][4]["path"] = json!("missing.md");
        refresh(&mut d);
        let t = rows(&d["extracted"]);
        assert_eq!(t[0]["view_project"], d["sessions"][0]["view_project"]);
        assert_eq!(t[0]["view_basis_kind"], "review_workspace");
        assert_eq!(t[1]["view_basis_kind"], "no_directory");
        assert_eq!(t[2]["view_basis_kind"], "maintenance_memory");
        assert_eq!(t[3]["view_project"], d["sessions"][1]["view_project"]);
        assert_eq!(t[4]["view_basis_kind"], "missing_session");
        d["hub"]["myagents_workspaces"]
            .as_array_mut()
            .unwrap()
            .push(json!({"label":"old-label","root_digest":workspace_digest("E:/second/Orchid")}));
        let mut other = d["local"]["upkeep"][0].clone();
        other["id"] = json!("second");
        d["local"]["upkeep"].as_array_mut().unwrap().push(other);
        refresh(&mut d);
        assert_eq!(d["extracted"][0]["view_basis_kind"], "no_directory");
        assert_eq!(
            d["extracted"][2]["view_basis_kind"],
            "ambiguous_maintenance"
        );
        d["hub"]["memory_docs"] = json!([]);
        refresh(&mut d);
        assert_eq!(d["extracted"][2]["view_basis_kind"], "no_directory");
    }

    #[test]
    fn trusted_full_directories_work_before_any_tasks_exist() {
        let agents = [
            "myagents",
            "codex",
            "claude-code",
            "dsh",
            "gemini-cli",
            "opencode",
            "workbuddy",
        ];
        let mut d = json!({"sessions":agents.iter().enumerate().map(|(i, agent)| {
            json!({"agent":agent,"id":"same","workspace":if i==0 {r"D:\Private\Orchid\"} else {"d:/private/orchid"},
                   "updated_at":format!("2026-10-01T10:00:0{i}Z")})
        }).collect::<Vec<_>>()});
        refresh(&mut d);
        let g = &d["project_views"][0];
        assert_eq!(rows(&d["project_views"]).len(), 1);
        assert_eq!(g["name"], "Orchid");
        assert_eq!(g["sessions"], json!([6, 5, 4, 3, 2, 1, 0]));
        assert_eq!(g["id"], hint(&["folder", "d:/private/orchid"]));
        assert_eq!(g["updated"], stamp(&d["sessions"][6]["updated_at"]));
        assert!(!g.to_string().to_lowercase().contains("private"));
        assert!(d["extracted"].is_null() && d["hub"].is_null());
        let once = d.clone();
        refresh(&mut d);
        assert_eq!(once, d);
    }

    #[test]
    fn directory_rules_apply_to_future_sessions_and_reset_without_losing_splits() {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        crate::projects::init(&db).unwrap();
        let root = hint(&["folder", "/work/Orchid"]);
        let dest = hint(&["folder", "/work/Lily"]);
        let mut d = json!({"sessions":[
            {"agent":"dsh","id":"d","workspace":"/work/Orchid"},
            {"agent":"codex","id":"c","workspace":"/work/Lily"}
        ],"extracted":[{"agent":"dsh","session":"d","key":"one","status":"review"}]});
        let assign = |db: &mut rusqlite::Connection, id: &str, target: &str, revision: u64| {
            crate::projects::update(db,&json!({"action":"assign","id":id,"target":target,"name":"Lily","revision":revision})).unwrap()
        };
        d["local"]["tracking"] = assign(&mut db, &root, &dest, 0);
        refresh(&mut d);
        assert_eq!(rows(&d["project_views"]).len(), 1);
        assert_eq!(d["extracted"][0]["view_basis_kind"], "folder_rule");
        assert_eq!(d["extracted"][0]["status"], "review");
        d["local"]["tracking"] = assign(&mut db, &hint(&["session", "dsh", "d"]), "solo", 1);
        d["sessions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"agent":"claude-code","id":"later","workspace":"/work/Orchid"}));
        refresh(&mut d);
        assert_eq!(d["sessions"][2]["view_project"], dest);
        d["local"]["tracking"] = assign(&mut db, &root, "auto", 2);
        refresh(&mut d);
        assert_eq!(d["sessions"][2]["view_project"], root);
        assert_eq!(d["sessions"][0]["view_basis_kind"], "session_rule");
        assert_eq!(
            d["sessions"][0]["view_project"],
            d["extracted"][0]["view_project"]
        );
        assert_eq!(rows(&d["project_views"]).len(), 3);
    }

    #[test]
    fn no_captions_basename_or_generic_and_untrusted_paths_as_anchors() {
        let mut d = json!({"sessions":[
            {"agent":"codex","id":"s","title":"Orchid","workspace":"/private-one/Orchid"},
            {"agent":"dsh","id":"s","title":"Orchid","workspace":"/private-one/orchid"},
            {"agent":"dsh","id":"t","title":"Orchid","workspace":"/private-two/Orchid"},
            {"agent":"codex","id":"a","workspace":"C:/Users/Anna/Desktop"},
            {"agent":"dsh","id":"b","workspace":"/home/Person"},
            {"agent":"doubao","id":"c","workspace":"/private-one/Orchid"},
            {"agent":"feed","id":"d","workspace":"/private-one/Orchid"},
            {"agent":"codex","id":"e","workspace":"/private-one/Orchid","detail":"来自 MCP 任务引用"},
            {"agent":"codex","id":"f","workspace":"../../Orchid"},
            {"agent":"codex","id":"g","workspace":"D:/密码清单","updated_at":"2026-12-01T00:00:00Z"}
        ],"extracted":[{"agent":"dsh","session":"s","title":"Orchid","key":"q","status":"todo"}]});
        refresh(&mut d);
        let groups = rows(&d["project_views"]);
        assert_eq!(groups.len(), 4);
        assert_eq!(groups[3]["kind"], "unassigned");
        assert_eq!(rows(&groups[3]["sessions"]).len(), 7);
        assert!(!d["project_views"].to_string().contains("private-"));
        let ss = rows(&d["sessions"]);
        let labels: HashSet<_> = ss[..3].iter().map(|s| field(s, "view_name")).collect();
        assert_eq!(labels.len(), 3);
        assert!(ss[3..].iter().all(|s| s["view_folder"].is_null()));
        assert_eq!(d["extracted"][0]["view_project"], ss[1]["view_project"]);
        assert_ne!(ss[0]["view_project"], ss[1]["view_project"]);
    }

    #[test]
    fn linked_projects_are_distinct_and_conflicts_do_not_propagate() {
        let mut d = json!({"hub":{"projects":[{"id":"a","name":"Orchid"},{"id":"b","name":"Tulip"},{"id":"empty","name":"Idle"}],
            "tasks":[{"id":"t","driver_agent":"codex","session_ref":"s","project_id":"a","status":"review"},
                     {"id":"u","project_id":"b","status":"doing"}]},
            "sessions":[{"agent":"codex","id":"s","workspace":"/work/Orchid"},
                        {"agent":"dsh","id":"s","workspace":"/work/Orchid"}],
            "extracted":[{"agent":"dsh","session":"s","key":"local"}]});
        refresh(&mut d);
        assert_eq!(group(&d, "empty")["sessions"], json!([]));
        assert_eq!(d["extracted"][0]["view_project"], "a");
        d["local"]["links"] = json!([{"agent":"codex","session":"s","task":"u"}]);
        refresh(&mut d);
        assert_eq!(group(&d, "a")["sessions"], json!([0]));
        assert_eq!(group(&d, "b")["sessions"], json!([0]));
        assert_eq!(d["extracted"][0]["view_project"], hint(&["unassigned"]));
        assert_eq!(d["hub"]["tasks"][0]["view_project"], "a");
        assert_eq!(d["hub"]["tasks"][0]["status"], "review");
        d["local"]["links"] = json!([]);
        d["hub"]["projects"][1]["name"] = json!("Orchid");
        refresh(&mut d);
        assert_eq!(
            d["extracted"][0]["view_project"],
            hint(&["folder", "/work/Orchid"])
        );
        assert_ne!(group(&d, "a")["qualifier"], group(&d, "b")["qualifier"]);
    }

    #[test]
    fn manual_task_session_and_folder_rules_are_reversible_and_local() {
        let mut d = json!({"hub":{"projects":[{"id":"p","name":"Marigold"}],
            "tasks":[{"id":"t","project_id":"p","driver_agent":"codex","session_ref":"s"}]},
            "sessions":[{"agent":"codex","id":"s","workspace":"/work/Orchid"},
                        {"agent":"dsh","id":"s","workspace":"/work/Orchid"},
                        {"agent":"dsh","id":"other","workspace":"/work/Tulip"}],
            "extracted":[{"agent":"codex","session":"s","key":"x"},{"agent":"codex","session":"s","key":"y"},
                         {"agent":"dsh","session":"s","key":"z"}]});
        let raw = d.clone();
        let folder = hint(&["folder", "/work/Orchid"]);
        let other = hint(&["folder", "/work/Tulip"]);
        let custom = hint(&["custom", "玫瑰"]);
        let solo = hint(&["task", &auto_id(&d["extracted"][0])]);
        d["local"]["tracking"]["rules"] = json!([
            {"id":folder,"target":other,"name":"Tulip"},
            {"id":other,"target":custom,"name":"玫瑰"},
            {"id":hint(&["session","codex","s"]),"target":hint(&["hub","p"]),"name":"Marigold"},
            {"id":solo,"target":"solo"},
            {"id":hint(&["task","t"]),"target":custom,"name":"玫瑰"}]);
        refresh(&mut d);
        assert_eq!(
            group(&d, field(&d["extracted"][0], "view_project"))["kind"],
            "solo"
        );
        assert_eq!(d["extracted"][1]["view_project"], "p");
        assert_eq!(d["extracted"][2]["view_project"], custom);
        assert_eq!(group(&d, &custom)["sessions"], json!([1, 2]));
        assert_eq!(d["sessions"][1]["view_folder"], folder);
        assert_eq!(d["sessions"][1]["view_folder_name"], "Orchid");
        assert_eq!(d["hub"]["tasks"][0]["project_id"], "p");
        assert_eq!(d["hub"]["tasks"][0]["view_project"], "p");
        assert_eq!(d["hub"]["projects"], raw["hub"]["projects"]);
        assert!(d["extracted"][1]["project_id"].is_null());
        d["local"]["tracking"]["rules"] = json!([
            {"id":folder,"target":other,"name":"Tulip"},{"id":other,"target":folder,"name":"Orchid"}]);
        refresh(&mut d);
        assert_eq!(d["sessions"][1]["view_project"], folder);
        assert_eq!(d["sessions"][2]["view_project"], other);
        assert_eq!(d["extracted"][0]["view_project"], "p");
    }

    #[test]
    fn quiet_background_is_omitted_but_explicit_work_and_history_survive() {
        let mut d = json!({"sessions":[
            {"agent":"codex","id":"a","child":true},
            {"agent":"codex","id":"b","routine":"schedule"},
            {"agent":"myagents","id":"c","forwarded":true,"messages":1,"state":"idle"},
            {"agent":"codex","id":"d","child":true,"workspace":"/work/Orchid"},
            {"agent":"codex","id":"e","routine":"schedule"}],
            "local":{"upkeep":[{"id":"u","state":"active","kind":"project","title":"园艺",
                "refs":[{"kind":"session","agent":"codex","id":"e"}]}]},
            "extracted":[{"agent":"codex","session":"d","key":"done","status":"done"},
                         {"agent":"codex","reviewed_item":true,"workspace":"/work/Orchid","key":"review-old","status":"done"}]});
        refresh(&mut d);
        assert!(rows(&d["sessions"])[..3]
            .iter()
            .all(|s| s["view_project"] == ""));
        assert_eq!(
            group(&d, &hint(&["maintained", "u"]))["sessions"],
            json!([4])
        );
        assert_eq!(
            d["sessions"][3]["view_project"],
            hint(&["folder", "/work/Orchid"])
        );
        assert_eq!(
            d["extracted"][1]["view_project"],
            d["sessions"][3]["view_project"]
        );
        assert_eq!(rows(&d["project_views"]).len(), 2);
    }
}
