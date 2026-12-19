//! The work experience assistant can propose checks for new assignments
//! and review accepted work. No MCP credentials, task edits or sharing.
use super::*;
use std::sync::Arc;
#[path = "local_models.rs"]
mod local;
#[path = "preflight.rs"]
pub(in crate::db) mod preflight;
#[path = "recognition.rs"]
mod recognition;
#[path = "transfer.rs"]
mod transfer;
pub(super) use transfer::{hint, Transfer};

pub(in crate::db) fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS learner_binding(
        singleton INTEGER PRIMARY KEY CHECK(singleton=1), profile TEXT NOT NULL, revision TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS learner_calls(at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS learner_jobs(
        task TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
        token TEXT NOT NULL UNIQUE, input TEXT NOT NULL, created INTEGER NOT NULL,
        state TEXT NOT NULL, started INTEGER);
        CREATE TRIGGER IF NOT EXISTS reset_learner AFTER DELETE ON learner_binding
        BEGIN DELETE FROM learner_jobs; END;
        CREATE TRIGGER IF NOT EXISTS untrust_learner AFTER DELETE ON manager_grants
        BEGIN DELETE FROM learner_binding WHERE profile=OLD.profile; END;
        CREATE TRIGGER IF NOT EXISTS update_learner AFTER UPDATE ON manager_profiles
        BEGIN DELETE FROM learner_binding WHERE profile=OLD.id; END;
        CREATE TRIGGER IF NOT EXISTS cancel_learner AFTER UPDATE ON tasks
        WHEN NEW.status NOT IN ('review','done') OR NEW.driver_agent IS NOT OLD.driver_agent
        OR NEW.summary IS NOT OLD.summary OR NEW.title IS NOT OLD.title OR NEW.project_id IS NOT OLD.project_id
        OR NEW.labels_json IS NOT OLD.labels_json OR (OLD.status='done' AND NEW.status!='done')
        BEGIN DELETE FROM learner_jobs WHERE task=OLD.id; END;
        CREATE TRIGGER IF NOT EXISTS revoke_learner AFTER UPDATE OF token ON agents WHEN OLD.token IS NOT NEW.token
        BEGIN DELETE FROM learner_jobs WHERE task IN(SELECT id FROM tasks WHERE driver_agent=OLD.id); END;")?;
    transfer::init(c)?;
    recognition::init(c)?;
    preflight::init(c)
}
fn binding(c: &Connection) -> Result<Option<(String, String)>> {
    Ok(
        c.query_row("SELECT profile,revision FROM learner_binding", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?,
    )
}
pub(super) fn active(c: &Connection) -> bool {
    binding(c).ok().flatten().is_some()
}
pub(super) fn disable(c: &Connection) -> Result<()> {
    c.execute("DELETE FROM learner_binding", [])?;
    Ok(())
}
fn resolve(id: &str, rev: &str) -> Result<local::Choice> {
    local::list()
        .into_iter()
        .find(|v| v.view["id"] == id && v.view["revision"] == rev && v.config.is_some())
        .context("本机配置已变化或不可用，请重新选择")
}
pub(super) fn configure(c: &Connection, p: &Value) -> Result<()> {
    if p["enabled"] == false {
        reviews::configure(c, false)?;
        return disable(c);
    }
    let id = p["id"].as_str().context("请选择配置")?;
    let rev = p["revision"].as_str().context("请刷新配置")?;
    if id.starts_with("local-") {
        resolve(id, rev)?;
    } else {
        profiles::learning_profile(c, id, rev)?;
    }
    c.execute_batch(SCHEMA)?;
    reviews::configure(c, true)?;
    c.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES(?1,'1')",
        [FEATURE],
    )?;
    disable(c)?;
    c.execute("INSERT INTO learner_binding VALUES(1,?1,?2)", [id, rev])?;
    if p["recognition"] == true {
        c.execute("INSERT INTO recognition_opt(singleton) VALUES(1)", [])?;
    }
    if p["transfer"] == true {
        c.execute("INSERT INTO learner_transfer_grant VALUES(1)", [])?;
        if p["preflight"] == true {
            c.execute("INSERT INTO check_opt VALUES(1)", [])?;
        }
    }
    Ok(())
}
pub(super) fn status(c: &Connection) -> Result<Value> {
    let mut out = json!({"enabled":false});
    if let Some((id, rev)) = binding(c)? {
        let profile = if id.starts_with("local-") {
            resolve(&id, &rev).map(|v| v.view)
        } else {
            profiles::learning_profile(c, &id, &rev)
        };
        out = json!({"enabled":true,"profile":profile.ok(),"transfer":transfer::granted(c)?});
        out["preflight"] = json!(preflight::enabled_for(c)?);
        out["paused"] = json!(out["profile"].is_null() || calls_paused(c)?);
        out["recognition"] = json!(recognition::scope(c)?.is_some());
        out["recognition_stats"] = recognition::stats(c)?;
        let mut q=c.prepare("SELECT state,count(*) FROM delivery_checks WHERE created>=unixepoch()-604800 GROUP BY state")?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            out["checks"][row.get::<_, String>(0)?] = json!(row.get::<_, i64>(1)?);
        }
        let mut q = c.prepare("SELECT state,count(*) FROM learner_jobs GROUP BY state")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            out["counts"][r.get::<_, String>(0)?] = json!(r.get::<_, i64>(1)?);
        }
        let mut q = c.prepare("SELECT state,count(*) FROM learner_suggestions GROUP BY state")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let key = r.get::<_, String>(0)?;
            let total = out["counts"][&key].as_i64().unwrap_or(0) + r.get::<_, i64>(1)?;
            out["counts"][key] = json!(total);
        }
    }
    Ok(out)
}
pub(super) fn choices(c: &Connection) -> Result<Value> {
    let mut views: Vec<Value> = vec![];
    let mut q = c.prepare("SELECT id,revision FROM manager_profiles")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        if let Ok(mut v) =
            profiles::learning_profile(c, &r.get::<_, String>(0)?, &r.get::<_, String>(1)?)
        {
            v["available"] = json!(true);
            views.push(v)
        }
    }
    views.extend(local::list().into_iter().map(|v| v.view));
    Ok(json!(views))
}
fn safe(s: &str) -> bool {
    safe_decision(s) && trellis_local::experience::safe_excerpt(s)
}
pub(in crate::db) fn queue(
    c: &Connection,
    t: &Task,
    a: &Agent,
    summary: Option<&str>,
    evidence: &[String],
) -> Result<()> {
    if !active(c)
        || !enabled(c)?
        || !reviews::automatic(c)?
        || t.driver_agent.as_deref() != Some(&a.id)
    {
        return Ok(());
    }
    let Some(action) = summary.filter(|v| safe(v)) else {
        return Ok(());
    };
    let Some(check) = evidence.iter().find(|v| v.as_str() != action && safe(v)) else {
        return Ok(());
    };
    if !safe(&t.summary) {
        return Ok(());
    }
    let input = json!({"request":t.summary,"action":action,"check":check});
    c.execute("INSERT OR IGNORE INTO learner_jobs(task,token,input,created,state)
        SELECT ?1,?2,?3,?4,'pending' WHERE (SELECT count(*) FROM learner_jobs WHERE state='pending')<32",
        params![t.id,uuid::Uuid::new_v4().to_string(),input.to_string(),Utc::now().timestamp()])?;
    Ok(())
}
fn messages(input: &Value) -> Vec<Value> {
    vec![
        json!({"role":"system","content":transfer::EXTRACT}),
        json!({"role":"user","content":input.to_string()}),
    ]
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    decision: String,
    action_quote: Option<String>,
    quote: Option<String>,
    recipe: Option<Recipe>,
}
fn infer(cfg: &hub_core::ModelConfig, input: &Value) -> Result<Decision> {
    let r = crate::model::manager_completion(cfg, &messages(input), vec![])?;
    ensure!(r["tool_calls"].is_null(), "禁止工具调用");
    let s = r["content"].as_str().context("缺少结构化响应")?.trim();
    ensure!(s.len() <= 4096, "回复过长");
    let d: Decision = serde_json::from_str(s).map_err(|_| anyhow!("格式不符"))?;
    if d.decision == "extract" {
        transfer::checked_proposal(input, &d)?;
    }
    Ok(d)
}
struct Job {
    task: String,
    token: String,
    id: String,
    revision: String,
    input: Value,
    existing: Option<(String, u32)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CallFailure {
    Unavailable,
    Failed,
}

impl CallFailure {
    fn from_request(error: anyhow::Error) -> Self {
        match error.downcast_ref::<crate::model::HttpStatus>() {
            Some(crate::model::HttpStatus(401 | 403)) => Self::Unavailable,
            _ => Self::Failed,
        }
    }

    fn report(self) -> (&'static str, &'static str) {
        match self {
            Self::Unavailable => ("unavailable", "配置不可用，已暂停"),
            Self::Failed => ("failed", "调用失败"),
        }
    }
}

enum Purpose {
    Delivery,
    Background,
}

fn calls_paused(c: &Connection) -> Result<bool> {
    Ok(c.prepare(
        "SELECT 1 FROM learner_jobs WHERE state='unavailable'
         UNION ALL SELECT 1 FROM learner_suggestions WHERE state='unavailable'
         UNION ALL SELECT 1 FROM delivery_checks WHERE state='unavailable'
         UNION ALL SELECT 1 FROM recognition_cache WHERE state='unavailable' LIMIT 1",
    )?
    .exists([])?)
}

// Called in the same immediate transaction that reserves the job. Background
// requests share the first half of the daily quota with delivery reviews.
fn can_call(c: &Connection, purpose: Purpose) -> Result<bool> {
    let limit = match purpose {
        Purpose::Delivery => 12,
        Purpose::Background => 6,
    };
    let used: i64 = c.query_row(
        "SELECT COUNT(*) FROM learner_calls WHERE at>unixepoch()-86400",
        [],
        |r| r.get(0),
    )?;
    Ok(used < limit && !calls_paused(c)?)
}

fn next(c: &Connection) -> Result<Option<Job>> {
    let Some((id, revision)) = binding(c)? else {
        return Ok(None);
    };
    if !enabled(c)? || !reviews::automatic(c)? {
        return Ok(None);
    }
    let now = Utc::now().timestamp();
    c.execute(
        "DELETE FROM learner_jobs WHERE created<?1",
        [now - 7 * 86400],
    )?;
    c.execute("DELETE FROM learner_calls WHERE at<=?1", [now - 86400])?;
    if !can_call(c, Purpose::Delivery)? {
        return Ok(None);
    }
    c.execute(
        "UPDATE learner_jobs SET state='failed',input='' WHERE state='running' AND started<?1",
        [now - 300],
    )?;
    let row: Option<(String, String, String)> = c
        .query_row(
            "SELECT j.task,j.token,j.input FROM learner_jobs j JOIN tasks t ON j.task=t.id
        WHERE j.state='pending' AND t.status='done' AND t.driver_agent IS NOT NULL
        ORDER BY j.created,j.rowid LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((task, token, raw)) = row else {
        return Ok(None);
    };
    let mut input: Value = serde_json::from_str(&raw)?;
    let t = load_task_conn(c, &task)?;
    let mut existing = None;
    for card in cards(c, Some(&t.project_id), now)?
        .into_iter()
        .filter(|v| Some(&v.owner) == t.driver_agent.as_ref())
    {
        let adapted = hint(c, &t, &card, &card.owner)?;
        if !card.recipe.matches_brief(&t.summary) && adapted.is_none() {
            continue;
        }
        if let Some(h) = adapted {
            input["suggestion"] = h;
        }
        if existing.is_some() || !card.visible(&card.owner) || card.recipe.validate().is_err() {
            c.execute(
                "UPDATE learner_jobs SET state='skipped',input='' WHERE token=?1",
                [&token],
            )?;
            return Ok(None);
        }
        input["method"] = json!(card.recipe);
        existing = Some((card.id, card.round));
    }
    c.execute("INSERT INTO learner_calls(at) VALUES(?1)", [now])?;
    c.execute(
        "UPDATE learner_jobs SET state='running',started=?1,input='' WHERE token=?2",
        params![now, token],
    )?;
    Ok(Some(Job {
        task,
        token,
        id,
        revision,
        input,
        existing,
    }))
}
fn apply(c: &Connection, j: &Job, d: Decision) -> Result<&'static str> {
    ensure!(
        binding(c)? == Some((j.id.clone(), j.revision.clone()))
            && enabled(c)?
            && reviews::automatic(c)?,
        "配置已变更"
    );
    ensure!(
        c.prepare("SELECT 1 FROM learner_jobs WHERE token=?1 AND state='running'")?
            .exists([&j.token])?,
        "已失效"
    );
    if d.decision == "skip" {
        return Ok("skipped");
    }
    let t = load_task_conn(c, &j.task)?;
    ensure!(
        t.status == TaskStatus::Done && Some(t.summary.as_str()) == j.input["request"].as_str(),
        "任务已变更"
    );
    let a = query_agents(c)?
        .into_iter()
        .find(|a| Some(&a.id) == t.driver_agent.as_ref())
        .context("来源已变更")?;
    if d.recipe.as_ref().is_some_and(|r| r.transfer.is_some()) {
        transfer::checked_proposal(&j.input, &d)?;
    }
    let proof = d.quote.context("缺少依据")?;
    let check = j.input["check"].as_str().context("无检查结果")?;
    ensure!(
        check.contains(&proof)
            && safe(&proof)
            && (trellis_local::experience::check_receipt(check)
                || (j.existing.is_none()
                    && d.recipe.as_ref().is_some_and(|r| r.transfer.is_some()))),
        "依据不足"
    );
    if let Some((id, round)) = &j.existing {
        let action = d.action_quote.context("缺少实际采用证据")?;
        ensure!(
            d.decision == "used"
                && d.recipe.is_none()
                && safe(&action)
                && j.input["action"]
                    .as_str()
                    .is_some_and(|a| a.contains(&action))
                && action != proof,
            "无有效复用"
        );
        let card = Card::load(c, id, Utc::now().timestamp())?;
        ensure!(
            card.owner == a.id
                && card.visible(&a.id)
                && card.project == t.project_id
                && card.round == *round
                && j.input["method"] == json!(card.recipe)
                && (card.recipe.matches_brief(&t.summary) || hint(c, &t, &card, &a.id)?.is_some()),
            "方法已变更"
        );
        c.execute("INSERT INTO method_results_v1(task,method,round,actor,checked,at) VALUES(?1,?2,?3,?4,1,?5)",params![t.id,id,round,a.id,Utc::now().timestamp()])?;
        return Ok("matched");
    }
    let r = d.recipe.context("无候选")?;
    ensure!(
        d.decision == "extract"
            && r.matches_text(&t.summary)
            && [&r.steps, &r.verify, &r.avoid].into_iter().all(|s| safe(s)),
        "候选不符合约束"
    );
    reviews::from_delivery(c, &t, &a, r, &proof)?;
    c.execute("UPDATE method_reviews_v1 SET response=json_set(response,'$.reason','工作经验助手 依据已验收交付提炼，尚无改善对照') WHERE source_task=?1",[&t.id])?;
    // Acceptance already happened; link the same provenance and invalidation
    // triggers used for methods proposed before acceptance.
    let n=c.execute("INSERT INTO work_methods_v1(id,project,owner,keyword,recipe,round,mode)
      SELECT a.target,r.project,r.reviewer,a.keyword,a.recipe,1,'trial' FROM method_reviews_v1 r JOIN method_auto_v1 a ON r.id=a.review
      WHERE r.source_task=?1 AND r.method IS NULL",[&t.id])?;
    ensure!(n == 1, "未建立试用");
    c.execute("UPDATE method_reviews_v1 SET method=(SELECT target FROM method_auto_v1 WHERE review=method_reviews_v1.id) WHERE source_task=?1",[&t.id])?;
    Ok("trial")
}
impl Store {
    pub(crate) fn start_learning_agent(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let Some(db) = weak.upgrade() else { break };
            let _ = db.check_once();
            let _ = db.suggest_once();
            let _ = db.learn_once();
        });
    }
    fn learner_config(&self, id: &str, revision: &str) -> Result<hub_core::ModelConfig> {
        if id.starts_with("local-") {
            resolve(id, revision).and_then(|v| v.config.context("配置不可用"))
        } else {
            profiles::learning_config(&self.lock(), id, revision)
        }
    }
    fn learner_call<T>(
        &self,
        id: &str,
        revision: &str,
        invoke: impl FnOnce(&hub_core::ModelConfig) -> Result<T>,
    ) -> std::result::Result<T, CallFailure> {
        let cfg = self
            .learner_config(id, revision)
            .map_err(|_| CallFailure::Unavailable)?;
        invoke(&cfg).map_err(CallFailure::from_request)
    }
    fn learn_once(&self) -> Result<()> {
        if self.demo {
            return Ok(());
        }
        let j = {
            let mut g = self.lock();
            if !active(&g) {
                return Ok(());
            }
            let tx = g.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let j = next(&tx)?;
            tx.commit()?;
            let Some(j) = j else { return Ok(()) };
            j
        };
        let result = self.learner_call(&j.id, &j.revision, |cfg| {
            ensure!(
                self.lock().prepare("SELECT 1 FROM learner_jobs JOIN learner_binding WHERE token=?1 AND state='running' AND profile=?2 AND revision=?3")?.exists(params![j.token,j.id,j.revision])?,
                "授权已变更"
            );
            infer(cfg, &j.input)
        });
        let mut g = self.lock();
        let mut tx = g.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (state, label) = match result {
            Err(failure) => failure.report(),
            Ok(d) => {
                let sp = tx.savepoint()?;
                let state = match apply(&sp, &j, d) {
                    Ok(s) => {
                        sp.commit()?;
                        s
                    }
                    Err(_) => "rejected",
                };
                let label = match state {
                    "trial" => "已提炼，待试用",
                    "matched" => "核验到复用线索",
                    "skipped" => "证据不足",
                    _ => "结果未通过核对",
                };
                (state, label)
            }
        };
        tx.execute(
            "UPDATE learner_jobs SET state=?1 WHERE token=?2 AND state='running'",
            params![state, j.token],
        )?;
        discovery::log(
            &tx,
            "工作经验助手",
            "review_delivery",
            "",
            "已验收的本端交付",
            label,
            Some(i64::from(matches!(state, "matched" | "trial"))),
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_authorization_is_typed_and_transient_errors_do_not_disable_it() {
        for status in [401, 403, 408, 429, 500, 503] {
            let e = anyhow::Error::new(crate::model::HttpStatus(status)).context("调用模型");
            let failure = CallFailure::from_request(e);
            assert_eq!(
                failure == CallFailure::Unavailable,
                matches!(status, 401 | 403)
            );
        }
        let text = anyhow::anyhow!("模型返回 HTTP 401");
        assert_eq!(CallFailure::from_request(text), CallFailure::Failed);
    }

    #[test]
    fn all_callers_share_pause_and_reserve_half_the_quota_for_deliveries() -> Result<()> {
        let db = Store::open(std::path::Path::new(":memory:"), false)?;
        let c = db.lock();
        c.execute("INSERT INTO learner_calls VALUES(unixepoch()-86400)", [])?;
        for used in 0..=12 {
            assert_eq!(can_call(&c, Purpose::Background)?, used < 6);
            assert_eq!(can_call(&c, Purpose::Delivery)?, used < 12);
            c.execute("INSERT INTO learner_calls VALUES(unixepoch())", [])?;
        }
        c.execute("DELETE FROM learner_calls", [])?;
        c.execute("INSERT INTO learner_binding VALUES(1,'fixture','1')", [])?;
        c.execute("INSERT INTO recognition_opt(singleton) VALUES(1)", [])?;
        c.execute(
            "INSERT INTO recognition_cache(hash,state) VALUES('test','unavailable')",
            [],
        )?;
        assert!(!can_call(&c, Purpose::Background)?);
        assert!(!can_call(&c, Purpose::Delivery)?);
        disable(&c)?;
        assert!(!calls_paused(&c)?);
        Ok(())
    }

    fn replay(sample: &Value) -> Result<()> {
        let db = Store::open(std::path::Path::new(":memory:"), false)?;
        let a = query_agents(&db.lock())?
            .into_iter()
            .find(|a| a.id == "codex")
            .unwrap();
        db.verified_methods(
            crate::gateway::DesktopRequest::fixture(),
            &json!({"action":"toggle","enabled":true,"automatic":true}),
        )?;
        // Offline harness. No transport, provider key or live workspace.
        db.lock()
            .execute("INSERT INTO learner_binding VALUES(1,'fixture','1')", [])?;
        let assign = |summary: &str| -> Result<Task> {
            let t = db.create_task(&CreateTaskRequest {
                title: "无关标题".into(),
                summary: Some(summary.into()),
                ..Default::default()
            })?;
            let v = db.task_access(&t.id, &json!({"action":"query"}))?;
            db.task_access(
                &t.id,
                &json!({"action":"claim","agent":a.id,"version":v["version"]}),
            )?;
            db.claim_task(&a, &t.id, None)
        };
        let deliver = |task: &Task| -> Result<Job> {
            let msg = json!({"task_id":task.id,"status":"done","summary":sample["action"],"evidence":[sample["check"]]});
            db.report_progress(&a, &msg)?;
            assert!(next(&db.lock())?.is_none());
            db.move_task(&task.id, TaskStatus::Done)?;
            let j = next(&db.lock())?.context("应生成一条待复盘交付")?;
            assert!(!j.input.to_string().contains("无关标题"));
            Ok(j)
        };
        let t = assign(sample["request"].as_str().unwrap())?;
        assert_eq!(db.method_context(&a, &t.id)?, (None, false));
        let j = deliver(&t)?;
        assert!(apply(
            &db.lock(),
            &j,
            serde_json::from_value(
                json!({"decision":"extract","quote":"这句话并未出现","recipe":sample["recipe"]})
            )?
        )
        .is_err());
        let extract =
            json!({"decision":"extract","quote":sample["check"],"recipe":sample["recipe"]});
        assert_eq!(
            apply(&db.lock(), &j, serde_json::from_value(extract)?)?,
            "trial"
        );
        let u = assign(sample["later"].as_str().unwrap())?;
        assert!(db.method_context(&a, &u.id)?.0.is_some());
        let other = assign("编排古谱的目录")?;
        assert!(db.method_context(&a, &other.id)?.0.is_none());
        let j = deliver(&u)?;
        assert!(j.existing.is_some());
        let claim = json!({"decision":"used","quote":sample["check"]});
        assert!(apply(&db.lock(), &j, serde_json::from_value(claim)?).is_err());
        let used =
            json!({"decision":"used","quote":sample["check"],"action_quote":sample["action"]});
        assert_eq!(
            apply(&db.lock(), &j, serde_json::from_value(used.clone())?)?,
            "matched"
        );
        let dash = dashboard(&db.lock())?;
        assert_eq!(dash["items"][0]["verified_uses"], 1);
        assert_eq!(dash["items"][0]["wins"], 0);
        assert_eq!(dash["items"][0]["ready"], false);
        disable(&db.lock())?;
        assert!(apply(&db.lock(), &j, serde_json::from_value(used)?).is_err());
        Ok(())
    }
    #[test]
    fn accepted_delivery_becomes_private_trial_and_never_invents_gains() -> Result<()> {
        replay(
            &json!({"request":"舞台布景编号核对","action":"已按布景编号整理清单","check":"逐项核对后清单与原稿一致","later":"布景编号整理流程",
            "recipe":{"keyword":"舞台布景编号","title":"整理布景清单","metric":"rework","steps":"按布景编号整理清单","verify":"逐项核对原始清单","avoid":"编号冲突时先核对原稿"}}),
        )
    }
    #[test]
    #[ignore = "offline replay of previously reviewed sanitized proposals"]
    fn replay_reviewed_proposals() -> Result<()> {
        let rows: Vec<Value> =
            serde_json::from_slice(&std::fs::read(std::env::var("TRELLIS_METHOD_CASES")?)?)?;
        assert!(!rows.is_empty());
        for row in &rows {
            replay(row)?;
        }
        println!(
            "offline proposals={} offered={} unrelated=0 mock_check={} measured_gains=0",
            rows.len(),
            rows.len(),
            rows.len()
        );
        Ok(())
    }
}
