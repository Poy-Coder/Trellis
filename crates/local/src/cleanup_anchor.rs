//! Local opt-in for named, existing rule files only. A replicated ledger
//! may describe a target, but cannot authorize a path to write to.
use super::*;

#[derive(Default)]
pub struct Anchor {
    pub enabled: bool,
}
const START: &str = "<!-- trellis:cleanup:start -->";
const END: &str = "<!-- trellis:cleanup:end -->";
impl Anchor {
    pub fn maintain(&self, project: &Path, rows: &[Notice]) -> Result<usize> {
        if !self.enabled {
            return Ok(0);
        }
        let rows = window(project, rows)?;
        write_rules(project, &rows, &existing(project)?)
    }
    pub fn clear(project: &Path) -> Result<usize> {
        write_rules(project, &[], &existing(project)?)
    }
}

fn label(project: &Path, s: &str) -> String {
    let p = Path::new(s);
    let name = p
        .strip_prefix(project)
        .ok()
        .or_else(|| p.file_name().map(Path::new))
        .and_then(|p| p.to_str())
        .unwrap_or("旧位置");
    clean(name, 140).replace(['<', '>', char::from(96)], " ")
}

fn window(project: &Path, rows: &[Notice]) -> Result<Vec<String>> {
    let mut lines = vec![];
    for n in rows
        .iter()
        .rev()
        .filter(|n| !n.restored && Path::new(&n.project) == project)
    {
        let dt = DateTime::parse_from_rfc3339(&n.at)?;
        if !(0..=14 * 86400).contains(&Utc::now().signed_duration_since(dt).num_seconds()) {
            continue;
        }
        let target = label(project, &n.target);
        let alt = n
            .replacement
            .as_deref()
            .map(|s| format!("，替代项 \x60{}\x60", label(project, s)))
            .unwrap_or_default();
        lines.push(format!(
            "- {} Trellis 已清理 \x60{target}\x60{alt}。请停止引用旧位置。",
            dt.date_naive()
        ));
        if lines.len() == 10 {
            break;
        }
    }
    Ok(lines)
}

const RULES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];
const LIMIT: u64 = 2 * 1024 * 1024;
fn existing(project: &Path) -> Result<Vec<String>> {
    ensure!(
        project.parent().is_some() && storage::directory(project)?,
        "请明确选择项目文件夹"
    );
    let mut files = vec![];
    for filename in RULES {
        let p = path(project, Path::new(filename))?;
        if p.try_exists()? {
            ensure!(storage::regular(&p, false)?, "项目规则不是普通文件");
            files.push(filename.to_string());
        }
    }
    Ok(files)
}
fn write_rules(project: &Path, lines: &[String], files: &[String]) -> Result<usize> {
    let mut changes = Vec::new();
    for filename in files {
        ensure!(
            RULES.contains(&filename.as_str()),
            "只允许已有的项目规则文件"
        );
        let p = path(project, Path::new(filename))?;
        let raw = storage::read_limited(&p, LIMIT)?;
        let s = std::str::from_utf8(&raw)?;
        let nl = if s.contains("\r\n") { "\r\n" } else { "\n" };
        let mut block = if lines.is_empty() {
            String::new()
        } else {
            format!("{START}{nl}{}{nl}{END}", lines.join(nl))
        };
        let next = match (s.find(START), s.find(END)) {
            (None, None) if block.is_empty() => continue,
            (None, None) => format!("{s}{nl}{block}{nl}"),
            (Some(a), Some(b))
                if a < b && s.matches(START).count() == 1 && s.matches(END).count() == 1 =>
            {
                let body = &s[a + START.len()..b];
                ensure!(
                    (a == 0 || s[..a].ends_with('\n'))
                        && (s[b + END.len()..].is_empty() || s[b + END.len()..].starts_with(nl))
                        && body
                            .lines()
                            .filter(|l| !l.trim().is_empty())
                            .all(|l| l.starts_with("- ") && l.contains(" Trellis 已清理 ")),
                    "规则片段含手工改动，请先核对，未覆盖"
                );
                let mut start = a;
                let mut finish = b + END.len();
                if block.is_empty() && s[..a].ends_with(nl) && s[finish..].starts_with(nl) {
                    start -= nl.len();
                    finish += nl.len();
                }
                block.insert_str(0, &s[..start]);
                block.push_str(&s[finish..]);
                block
            }
            _ => bail!("已有不完整或重复的 Trellis 锚点，未覆盖"),
        };
        if next != s {
            changes.push((p, raw, next));
        }
    }
    // Validate both files before replacing either one.
    for (p, raw, next) in &changes {
        let tmp = stage(p, next)?;
        ensure!(
            storage::read_limited(p, LIMIT)? == *raw,
            "规则已变化，未覆盖"
        );
        tmp.persist(p)?;
    }
    Ok(changes.len())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuleScope {
    pub project: PathBuf,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RulePlan {
    pub scope: RuleScope,
    pub lines: Vec<String>,
    versions: Vec<String>,
}

impl Engine<'_> {
    fn scope_file(&self) -> PathBuf {
        self.box_dir.join("notice-rules.json")
    }

    pub fn rule_scopes(&self) -> Result<Vec<RuleScope>> {
        let p = self.scope_file();
        if p.try_exists()? {
            load(&p)
        } else {
            Ok(Vec::new())
        }
    }

    fn check_project_root(&self, project: &Path) -> Result<()> {
        ensure!(
            project.parent().is_some()
                && !project.starts_with(&self.v.root)
                && !project.starts_with(&self.v.data)
                && !project
                    .components()
                    .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
                && storage::directory(project)?,
            "请选择本机项目目录，不能在资料库或本机数据目录内"
        );
        Ok(())
    }

    pub fn preview_rules(&self, project: &Path) -> Result<RulePlan> {
        self.check_project_root(project)?;
        let files = existing(project)?;
        ensure!(
            !files.is_empty(),
            "此项目没有 AGENTS.md 或 CLAUDE.md，不会新建文件"
        );
        let versions = files
            .iter()
            .map(|f| storage::read_limited(&project.join(f), LIMIT).map(hash))
            .collect::<Result<_>>()?;
        Ok(RulePlan {
            scope: RuleScope {
                project: project.into(),
                files,
            },
            lines: window(project, &self.v.ledger()?)?,
            versions,
        })
    }

    pub fn enable_rules(&self, plan: &RulePlan) -> Result<usize> {
        let _g = lock(&self.box_dir.join("cleanup.lock"))?;
        let scope = &plan.scope;
        ensure!(
            self.preview_rules(&scope.project)? == *plan,
            "规则文件或清理记录有变化，请重新预览"
        );
        let mut scopes = self.rule_scopes()?;
        scopes.retain(|s| s.project != scope.project);
        scopes.push(scope.clone());
        let p = self.scope_file();
        let tmp = stage(&p, serde_json::to_vec_pretty(&scopes)?)?;
        let n = write_rules(&scope.project, &plan.lines, &scope.files)?;
        tmp.persist(&p)?;
        Ok(n)
    }

    pub fn stop_rules(&self, scope: &RuleScope, clear: bool) -> Result<usize> {
        let _g = lock(&self.box_dir.join("cleanup.lock"))?;
        let mut scopes = self.rule_scopes()?;
        ensure!(scopes.contains(scope), "项目规则的同步范围已变化，请刷新");
        scopes.retain(|s| s.project != scope.project);
        // Stop first. A missing folder or damaged marker must never prevent opt-out.
        save(&self.scope_file(), &scopes)?;
        if !clear {
            return Ok(0);
        }
        self.check_project_root(&scope.project)?;
        let files = existing(&scope.project)?
            .into_iter()
            .filter(|f| scope.files.contains(f))
            .collect::<Vec<_>>();
        write_rules(&scope.project, &[], &files).context("已关闭同步，未能清除片段，请检查规则文件")
    }

    pub fn maintain_rules(&self) -> Result<Vec<String>> {
        if !self.scope_file().try_exists()? {
            return Ok(vec![]);
        }
        let _g = lock(&self.box_dir.join("cleanup.lock"))?;
        let mut warnings = vec![];
        let rows = self.v.ledger()?;
        for scope in self.rule_scopes()? {
            let project = &scope.project;
            let result = (|| -> Result<()> {
                self.check_project_root(project)?;
                write_rules(project, &window(project, &rows)?, &scope.files)?;
                Ok(())
            })();
            if let Err(err) = result {
                warnings.push(format!("项目规则未更新 · {} · {err}", project.display()));
            }
        }
        Ok(warnings)
    }
}
