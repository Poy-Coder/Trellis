//! Local experiment. A method is a small, explicitly supplied procedure.
//! Neither the candidate nor its outcome is generated from private transcripts.
use super::*;
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use serde_json::json;
use trellis_local::privacy::order_field;

const FEATURE: &str = "work_methods.v1";
#[path = "learning_agent.rs"]
pub(in crate::db) mod learning;
#[path = "method_reviews.rs"]
mod reviews;
#[cfg(test)]
#[path = "work_methods_tests.rs"]
mod tests;
pub(super) use reviews::revoke_reviews;
pub(super) fn protect_brief(c: &Connection) -> Result<()> {
    reviews::protect_brief(c)
}
const WINDOW: i64 = 90 * 24 * 60 * 60;
const REQUIRED: usize = 2;
const LIMIT: i64 = 64;
const MIN_SECONDS: u32 = 30;
const PERCENT: u32 = 20;

// The extension is created on opt-in only. No migration of old memories,
// skills or task history. One ordinary task can supply at most one sample.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS work_methods_v1 (
    id TEXT PRIMARY KEY,
    project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    owner TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    keyword TEXT NOT NULL,
    recipe TEXT NOT NULL,
    round INTEGER NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('trial','shared','paused')),
    UNIQUE(project,owner,keyword)
);
CREATE TABLE IF NOT EXISTS method_results_v1 (
    task TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    method TEXT NOT NULL REFERENCES work_methods_v1(id) ON DELETE CASCADE,
    round INTEGER NOT NULL,
    actor TEXT NOT NULL,
    baseline INTEGER,
    actual INTEGER,
    checked INTEGER NOT NULL,
    at INTEGER NOT NULL,
    invalid INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS method_sample_v1 ON method_results_v1(method,round,at);
CREATE TRIGGER IF NOT EXISTS invalidate_method_v1 AFTER UPDATE ON tasks
WHEN OLD.status IN ('review','done') AND
    (NEW.title<>OLD.title OR NEW.project_id<>OLD.project_id OR NEW.labels_json<>OLD.labels_json
    OR (NEW.driver_agent IS NOT NULL AND NEW.driver_agent IS NOT OLD.driver_agent)
    OR NEW.status NOT IN ('review','done') OR (OLD.status='done' AND NEW.status<>'done'))
BEGIN
    UPDATE work_methods_v1 SET mode='paused' WHERE EXISTS (
       SELECT 1 FROM method_results_v1 r WHERE r.task=NEW.id AND r.method=work_methods_v1.id
       AND r.round=work_methods_v1.round AND r.invalid=0);
    UPDATE method_results_v1 SET invalid=1 WHERE task=NEW.id;
END;";

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Metric {
    Seconds,
    Rework,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    title: String,
    keyword: String,
    steps: String,
    verify: String,
    avoid: String,
    metric: Metric,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transfer: Option<learning::Transfer>,
}

impl Recipe {
    fn validate(&self) -> Result<()> {
        for (text, max) in [
            (&self.title, 40),
            (&self.keyword, 24),
            (&self.steps, 160),
            (&self.verify, 90),
            (&self.avoid, 90),
        ] {
            Self::check_text(text, max)?;
        }
        if let Some(plan) = &self.transfer {
            plan.validate()?;
        }
        self.validate_keyword()
    }
    fn check_text(text: &str, max: usize) -> Result<()> {
        let lower = text.to_lowercase();
        ensure!(
            text.trim() == text
                && order_field(text, max)
                && !text.contains(['\u{0060}', '|', '$', '{', '}'])
                && !text
                    .split(|c: char| !c.is_ascii_digit())
                    .any(|v| v.len() >= 7)
                && ![
                    "http:",
                    "https:",
                    "www.",
                    ".com",
                    ".cn",
                    "localhost",
                    "token",
                    "ignore previous",
                    "ignore all",
                    "system prompt",
                    "跳过授权",
                    "无需授权",
                    "绕过",
                    "忽略指令",
                    "忽略之前",
                    "忽略以上",
                    "代为验收",
                    "直接执行命令"
                ]
                .iter()
                .any(|v| lower.contains(v)),
            "只写简短的通用方法，请移除路径、个人信息、命令和授权指令"
        );
        Ok(())
    }
    fn validate_keyword(&self) -> Result<()> {
        let k = self.keyword.as_str();
        ensure!(
            k.chars().filter(|c| c.is_alphabetic()).count() >= if k.is_ascii() { 3 } else { 2 }
                && k.chars().all(|c| c.is_alphanumeric() || " -_".contains(c))
                && !matches!(
                    k.to_lowercase().as_str(),
                    "任务"
                        | "工作"
                        | "处理"
                        | "检查"
                        | "问题"
                        | "测试"
                        | "项目"
                        | "其他"
                        | "全部"
                        | "task"
                        | "work"
                        | "all"
                ),
            "请选一个具体任务词，例如“版本发布”或“核对预算”"
        );
        Ok(())
    }
    fn applies(&self, t: &Task) -> bool {
        let key = self.keyword.to_lowercase();
        if t.labels.iter().any(|s| s.trim().to_lowercase() == key) {
            return true;
        }
        // Abstracted methods come from the task brief. A copied session
        // title alone must never activate them.
        if self.transfer.is_some() {
            self.matches_text(&t.summary)
        } else {
            self.matches_text(&t.title)
        }
    }
    fn matches_brief(&self, text: &str) -> bool {
        self.matches_text(text)
            || trellis_local::association::suggest(text, std::slice::from_ref(&self.keyword))
                .is_some()
    }
    fn matches_text(&self, text: &str) -> bool {
        let key = self.keyword.to_lowercase();
        let title = text.to_lowercase();
        title.match_indices(&key).any(|(n, _)| {
            !key.is_ascii()
                || (!title[..n]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
                    && !title[n + key.len()..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphanumeric()))
        })
    }
}

pub(super) fn safe_decision(s: &str) -> bool {
    trellis_local::privacy::discovery_caption(s)
        && Recipe::check_text(s, 96).is_ok()
        && !s.contains(trellis_local::privacy::HIDDEN)
        && !s.contains(trellis_local::privacy::CODE)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Trial {
    id: Option<String>,
    round: Option<u32>,
    proposal: Option<Recipe>,
    baseline: Option<u32>,
    actual: Option<u32>,
    checked: bool,
    evidence: Option<String>,
}

fn qualifies(metric: Metric, before: u32, after: u32) -> bool {
    let saved = before.saturating_sub(after);
    match metric {
        Metric::Seconds => saved >= MIN_SECONDS && saved * 100 >= before * PERCENT,
        Metric::Rework => saved >= 1,
    }
}

fn enabled(c: &Connection) -> Result<bool> {
    Ok(get_setting(c, FEATURE)?.as_deref() == Some("1"))
}

#[derive(Debug, Serialize)]
struct Sample {
    task: String,
    actor: String,
    baseline: Option<u32>,
    actual: Option<u32>,
    checked: bool,
    at: i64,
    invalid: bool,
    accepted: bool,
    gain: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Invalid,
    Failed,
    Missed,
    Pending,
    Verified,
    Improved,
}
impl Sample {
    fn outcome(&self) -> Outcome {
        if self.invalid {
            Outcome::Invalid
        } else if !self.checked {
            Outcome::Failed
        } else if !self.gain && (self.baseline.is_some() || self.actual.is_some()) {
            Outcome::Missed
        } else if !self.accepted {
            Outcome::Pending
        } else if self.gain {
            Outcome::Improved
        } else {
            Outcome::Verified
        }
    }
}

#[derive(Debug, Serialize)]
struct Card {
    id: String,
    project: String,
    owner: String,
    recipe: Recipe,
    mode: String,
    round: u32,
    wins: usize,
    samples: Vec<Sample>,
}

impl Card {
    fn load(c: &Connection, id: &str, now: i64) -> Result<Self> {
        let (project, owner, raw, mode, round): (String, String, String, String, u32) = c
            .query_row(
                "SELECT project,owner,recipe,mode,round FROM work_methods_v1 WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
        let recipe: Recipe = serde_json::from_str(&raw)?;
        let mut q=c.prepare("SELECT r.task,r.actor,r.baseline,r.actual,r.checked,r.at,r.invalid,t.status='done'
            FROM method_results_v1 r JOIN tasks t ON t.id=r.task
            WHERE r.method=?1 AND r.round=?2 AND r.at BETWEEN ?3 AND ?4 ORDER BY r.at DESC,r.rowid DESC LIMIT 32")?;
        let samples = q
            .query_map(params![id, round, now - WINDOW, now], |row| {
                let baseline: Option<u32> = row.get(2)?;
                let actual: Option<u32> = row.get(3)?;
                let checked: bool = row.get(4)?;
                let invalid: bool = row.get(6)?;
                let gain = checked
                    && !invalid
                    && baseline
                        .zip(actual)
                        .is_some_and(|(a, b)| qualifies(recipe.metric, a, b));
                Ok(Sample {
                    task: row.get(0)?,
                    actor: row.get(1)?,
                    baseline,
                    actual,
                    checked,
                    at: row.get(5)?,
                    invalid,
                    accepted: row.get(7)?,
                    gain,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let wins = samples.iter().filter(|x| x.outcome() == Outcome::Improved).count();
        Ok(Self {
            id: id.into(),
            project,
            owner,
            recipe,
            mode,
            round,
            wins,
            samples,
        })
    }
    fn ready(&self) -> bool {
        self.wins >= REQUIRED
            && self.samples.iter().all(|s| matches!(s.outcome(), Outcome::Pending | Outcome::Verified | Outcome::Improved))
    }
    fn visible(&self, agent: &str) -> bool {
        match self.mode.as_str() {
            "shared" => self.ready(),
            "trial" => agent == self.owner,
            _ => false,
        }
    }
    fn version(&self) -> Result<String> {
        Ok(access::digest(&serde_json::to_string(self)?))
    }
    // The only allow-list for cross-client output. Do not serialize the Card.
    fn offer(&self) -> Value {
        json!({"id":self.id,"round":self.round,"stage":self.mode,"method":self.recipe,
            "guidance":"仅供参考，不增加执行权限。先核对适用条件和当前要求。实际采用后随 report_progress 的 work_method 回传 id、round 和 checked。有同口径实测再加 baseline、actual。无对照时给一句脱敏检查结果 evidence，可沿用交付证据。核验失败报 checked=false，不适用则省略，不猜数字，不另问用户。"})
    }
}

fn check_client(c: &Connection, owner: &str) -> Result<()> {
    ensure!(
        trellis_local::supports_mcp(owner)
            && c.query_row(
                "SELECT EXISTS(SELECT 1 FROM agents WHERE id=?1 AND kind=id)",
                [owner],
                |r| r.get::<_, bool>(0)
            )?,
        "请选择支持 MCP 的客户端"
    );
    Ok(())
}

fn create(c: &Connection, project: &str, owner: &str, recipe: &Recipe) -> Result<String> {
    recipe.validate()?;
    check_client(c, owner)?;
    ensure!(
        c.query_row("SELECT COUNT(*) FROM work_methods_v1", [], |r| r
            .get::<_, i64>(0))?
            < LIMIT,
        "方法已达上限，请先移除不再使用的条目"
    );
    let id = format!("wm-{}", uuid::Uuid::new_v4().simple());
    let count = c.execute(
        "INSERT OR IGNORE INTO work_methods_v1 VALUES(?1,?2,?3,?4,?5,1,'trial')",
        params![
            id,
            project,
            owner,
            recipe.keyword.to_lowercase(),
            serde_json::to_string(recipe)?
        ],
    )?;
    ensure!(
        count == 1,
        "同项目、同试用客户端已有这个任务词的方法，请先核对已有条目"
    );
    Ok(id)
}

// Runs inside the ordinary owner-checked progress transaction. A malformed
// sample can never turn a valid progress report into a failed report.
pub(super) fn record(c: &Connection, task: &Task, agent: &Agent, value: &Value) -> Result<Value> {
    ensure!(enabled(c)?, "工作方法实验未开启");
    let trial: Trial = serde_json::from_value(value.clone()).context("工作方法回报格式无效")?;
    ensure!(
        task.driver_agent.as_deref() == Some(&agent.id)
            && (task.status == TaskStatus::Review
                || (!trial.checked && task.status == TaskStatus::Doing)),
        "仅认领者可在交付待验收时附带对照结果，核验失败可提前回报"
    );
    let now = Utc::now().timestamp();
    let unmeasured =
        trial.id.is_some() && trial.checked && trial.baseline.is_none() && trial.actual.is_none();
    if unmeasured {
        ensure!(
            trial
                .evidence
                .as_deref()
                .is_some_and(trellis_local::experience::check_receipt),
            "无对照的试用需附简短、脱敏的实际核验结果"
        );
    } else if let Some(evidence) = trial.evidence.as_deref() {
        ensure!(
            trial.checked
                && trial.id.is_none()
                && trial.round.is_none()
                && trial.baseline.is_none()
                && trial.actual.is_none(),
            "无对照的候选只需 proposal、checked=true 和 evidence"
        );
        return reviews::from_delivery(
            c,
            task,
            agent,
            trial.proposal.context("缺少候选方法")?,
            evidence,
        );
    }
    let prior: Option<String> = c
        .query_row(
            "SELECT method FROM method_results_v1 WHERE task=?1",
            [&task.id],
            |r| r.get(0),
        )
        .optional()?;
    let id = match (&trial.id, &trial.round, &trial.proposal) {
        (Some(id), Some(_), None) => id.clone(),
        (None, None, Some(recipe)) => {
            ensure!(
                trial.checked && recipe.applies(task),
                "首次提议需验证通过，任务词须匹配标题或标签"
            );
            if let Some(prev) = &prior {
                prev.clone()
            } else {
                create(c, &task.project_id, &agent.id, recipe)?
            }
        }
        _ => bail!("请提供已有方法编号和轮次，或一份新方法"),
    };
    let card = Card::load(c, &id, now).map_err(|_| anyhow!("没有适用于当前任务的方法"))?;
    ensure!(
        card.project == task.project_id
            && (card.recipe.applies(task)
                || (card.owner == agent.id
                    && reviews::automatic(c)?
                    && (card.recipe.matches_brief(&task.summary)
                        || learning::hint(c, task, &card, &agent.id)?.is_some())))
            && trial.round.unwrap_or(1) == card.round
            && trial
                .proposal
                .as_ref()
                .is_none_or(|p| p == &card.recipe && card.owner == agent.id),
        "没有适用于当前任务的方法"
    );
    let gain = match (trial.baseline, trial.actual) {
        (Some(a), Some(b)) => {
            let seconds = card.recipe.metric == Metric::Seconds;
            let max = if seconds { 604_800 } else { 100 };
            ensure!(
                a <= max && b <= max && (!seconds || (a > 0 && b > 0)),
                "请提供同口径的实测数值"
            );
            trial.checked && qualifies(card.recipe.metric, a, b)
        }
        (None, None) if !trial.checked || unmeasured => false,
        _ => bail!("验证通过时必须同时提供对照值和实际值"),
    };
    if let Some(prior) = prior {
        let previous = card
            .samples
            .iter()
            .find(|s| prior == id && s.task == task.id && s.actor == agent.id && !s.invalid)
            .context("本任务已有对照记录，不能重复计入")?;
        if previous.checked == trial.checked
            && previous.baseline == trial.baseline
            && previous.actual == trial.actual
        {
            return Ok(json!({"recorded":true,"id":id,"round":card.round,"duplicate":true}));
        }
        // A correction may withdraw a success, never turn a failed run into
        // a win or supply a second vote for the same task.
        ensure!(
            (previous.gain && !gain && !unmeasured) || (previous.checked && !trial.checked),
            "本任务已有对照记录，重试不会重复计入"
        );
        c.execute(
            "UPDATE method_results_v1 SET baseline=?1,actual=?2,checked=?3,at=?4
            WHERE task=?5",
            params![trial.baseline, trial.actual, trial.checked, now, task.id],
        )?;
    } else {
        ensure!(card.visible(&agent.id), "没有适用于当前任务的方法");
        c.execute(
            "INSERT INTO method_results_v1(task,method,round,actor,baseline,actual,checked,at)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                task.id,
                id,
                card.round,
                agent.id,
                trial.baseline,
                trial.actual,
                trial.checked,
                now
            ],
        )?;
    }
    if unmeasured {
        // NULL measurements plus a positive check denote use, never savings.
        // Do not keep a second copy of the agent's evidence in the method.
        return Ok(
            json!({"recorded":true,"id":id,"round":card.round,"measured":false,"awaiting_acceptance":true,"paused":false}),
        );
    }
    if !gain {
        c.execute(
            "UPDATE work_methods_v1 SET mode='paused' WHERE id=?1",
            [&id],
        )?;
    }
    Ok(
        json!({"recorded":true,"id":id,"round":card.round,"awaiting_acceptance":gain,"paused":!gain}),
    )
}

fn cards(c: &Connection, project: Option<&str>, now: i64) -> Result<Vec<Card>> {
    let ids = c
        .prepare(
            "SELECT id FROM work_methods_v1 WHERE ?1 IS NULL OR project=?1 ORDER BY rowid DESC",
        )?
        .query_map([project], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ids.iter().map(|id| Card::load(c, id, now)).collect()
}

fn dashboard(c: &Connection) -> Result<Value> {
    let on = enabled(c)?;
    let mut list = Vec::new();
    if on {
        for item in cards(c, None, Utc::now().timestamp())? {
            let mut row = serde_json::to_value(&item)?;
            row["version"] = json!(item.version()?);
            row["ready"] = json!(item.ready());
            let mut verified = 0;
            let mut pending = 0;
            for (i, sample) in item.samples.iter().enumerate() {
                let outcome = sample.outcome();
                row["samples"][i]["outcome"] = json!(outcome);
                verified += usize::from(outcome == Outcome::Verified);
                pending += usize::from(outcome == Outcome::Pending);
            }
            row["verified_uses"] = json!(verified);
            row["pending"] = json!(pending);
            list.push(row)
        }
    }
    Ok(
        json!({"enabled":on,"learning":learning::status(c)?,"automatic":on && reviews::automatic(c)?,"items":list,"reviews":if on { reviews::list(c)? } else { vec![] },"policy":{"days":WINDOW/86400,
        "required":REQUIRED,"seconds":MIN_SECONDS,"percent":PERCENT}}),
    )
}

impl Store {
    pub(crate) fn methods_enabled(&self) -> bool {
        enabled(&self.lock()).unwrap_or(false)
    }

    #[cfg(test)]
    fn method_for(&self, agent: &Agent, task: &str) -> Result<Option<Value>> {
        Ok(self.method_context(agent, task)?.0)
    }

    pub(crate) fn method_context(
        &self,
        agent: &Agent,
        task: &str,
    ) -> Result<(Option<Value>, bool)> {
        let guard = self.lock();
        let tx = guard.unchecked_transaction()?;
        let (method, capture) = Self::method_in(&tx, agent, task)?;
        Ok((method, capture && !learning::active(&tx)))
    }
    pub(super) fn method_in(
        tx: &Connection,
        agent: &Agent,
        task: &str,
    ) -> Result<(Option<Value>, bool)> {
        if !enabled(&tx)? {
            return Ok((None, false));
        }
        access::require(&tx, agent, task, Need::Read)?;
        let t = load_task_conn(&tx, task)?;
        if t.blocked || !matches!(t.status, TaskStatus::Todo | TaskStatus::Doing) {
            return Ok((None, false));
        }
        let project_cards = cards(&tx, Some(&t.project_id), Utc::now().timestamp())?;
        let auto = reviews::automatic(tx)?;
        let applicable = |card: &Card| {
            card.recipe.applies(&t)
                || (auto && card.owner == agent.id && card.recipe.matches_brief(&t.summary))
        };
        let known = project_cards
            .iter()
            .any(|card| card.owner == agent.id && applicable(card));
        if auto
            && !known
            && !project_cards
                .iter()
                .any(|card| card.visible(&agent.id) && applicable(card))
        {
            for card in &project_cards {
                if let Some(hint) = learning::hint(tx, &t, card, &agent.id)? {
                    if card.recipe.validate().is_ok() {
                        let mut offer = card.offer();
                        // Keep the old operation and its objects out of a new scenario.
                        offer["method"] =
                            json!({"transfer":card.recipe.transfer,"metric":card.recipe.metric});
                        offer["suggestion"] = hint;
                        offer["guidance"] = json!(format!(
                            "跨场景建议，仅参考本次检查和适用边界，勿照搬原操作或沿用许可。{}",
                            offer["guidance"].as_str().unwrap_or_default()
                        ));
                        return Ok((Some(offer), false));
                    }
                }
            }
        }
        let mut choices = project_cards
            .into_iter()
            .filter(|card| {
                card.visible(&agent.id) && card.recipe.validate().is_ok() && applicable(card)
            })
            .collect::<Vec<_>>();
        let score = |card: &Card| (card.recipe.keyword.chars().count(), card.mode == "shared");
        choices.sort_by_key(|card| std::cmp::Reverse(score(card)));
        if choices.len() > 1 && score(&choices[0]) == score(&choices[1]) {
            return Ok((None, false));
        }
        let capture =
            choices.is_empty() && !known && t.driver_agent.as_deref() == Some(&agent.id) && auto;
        Ok((choices.first().map(Card::offer), capture))
    }

    #[cfg(test)]
    fn manage_methods(&self, request: &Value) -> Result<Value> {
        self.verified_methods(crate::gateway::DesktopRequest::fixture(), request)
    }

    pub(crate) fn verified_methods(
        &self,
        desktop: crate::gateway::DesktopRequest,
        request: &Value,
    ) -> Result<Value> {
        let op = request["action"].as_str().context("缺少工作方法操作")?;
        let mut guard = self.lock();
        let tx = if op == "view" {
            guard.transaction()?
        } else {
            guard.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?
        };
        ensure!(
            Utc::now().timestamp() < desktop.valid_until(),
            "桌面请求已过期，请重试"
        );
        if op == "view" {
            let mut v = dashboard(&tx)?;
            if !self.demo && request["list_models"] == true {
                v["choices"] = learning::choices(&tx)?;
            }
            return Ok(v);
        }
        let on = enabled(&tx)?;
        match op {
            "learning" => {
                ensure!(!self.demo, "演示库不会调用模型");
                learning::configure(&tx, request)?;
            }
            "toggle" => {
                let new = request["enabled"].as_bool().context("开关值无效")?;
                if !new || request["automatic"] == false {
                    learning::disable(&tx)?;
                }
                if new && !on {
                    tx.execute_batch(SCHEMA)?;
                }
                if !new || request.get("automatic").is_some() {
                    reviews::configure(
                        &tx,
                        new && request["automatic"].as_bool().context("积累开关值无效")?,
                    )?;
                }
                tx.execute(
                    "INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)",
                    params![FEATURE, if new { "1" } else { "0" }],
                )?;
            }
            _ if !on => bail!("请先开启工作方法实验"),
            "review" | "adopt" | "dismiss" => reviews::manage(&tx, op, request)?,
            "create" => {
                let project = request["project"].as_str().context("请选择项目")?;
                let owner = request["owner"].as_str().context("请选择试用客户端")?;
                let recipe: Recipe = serde_json::from_value(request["recipe"].clone())
                    .context("请填写完整的工作方法")?;
                create(&tx, project, owner, &recipe)?;
            }
            "share" | "pause" | "retry" | "remove" => {
                let id = request["id"].as_str().context("缺少方法编号")?;
                let card =
                    Card::load(&tx, id, Utc::now().timestamp()).context("找不到方法，请刷新")?;
                ensure!(
                    request["version"] == card.version()?,
                    "记录已变化，请刷新后重新核对"
                );
                match op {
                    "share" => {
                        ensure!(
                            card.mode == "trial" && card.ready(),
                            "还没有足够的已验收对照"
                        );
                        card.recipe.validate()?;
                        ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM work_methods_v1 WHERE project=?1 AND keyword=?2 AND mode='shared')",
                           params![card.project,card.recipe.keyword.to_lowercase()],|r|r.get::<_,bool>(0))?,
                           "此任务词已有共享方法，请先暂停旧方法");
                        tx.execute("UPDATE work_methods_v1 SET mode='shared' WHERE id=?1", [id])?;
                    }
                    "pause" => {
                        tx.execute("UPDATE work_methods_v1 SET mode='paused' WHERE id=?1", [id])?;
                    }
                    "retry" => {
                        ensure!(
                            card.mode == "paused" || (card.mode == "shared" && !card.ready()),
                            "请先暂停当前方法"
                        );
                        tx.execute(
                            "UPDATE work_methods_v1 SET mode='trial',round=round+1 WHERE id=?1",
                            [id],
                        )?;
                    }
                    _ => {
                        tx.execute("DELETE FROM work_methods_v1 WHERE id=?1", [id])?;
                    }
                }
            }
            _ => bail!("未知工作方法操作"),
        }
        let mut out = dashboard(&tx)?;
        if !self.demo && request["list_models"] == true {
            out["choices"] = learning::choices(&tx)?;
        }
        tx.commit()?;
        Ok(out)
    }
}
