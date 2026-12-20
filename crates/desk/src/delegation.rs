//! Derive the destination from local records immediately before handoff.
//! The UI sends opaque row identifiers. No user-supplied paths or client IDs.
pub(crate) use crate::records::{field, rows};
use crate::App;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(crate) fn hash(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
pub(crate) fn thread(agent: &str, session: &str) -> String {
    if session.is_empty() || agent.is_empty() {
        String::new()
    } else {
        hash(json!([agent, session]))
    }
}
pub(crate) use trellis_local::privacy::order_field as shareable;
pub(crate) use trellis_local::supports_handoff as supported;
pub(crate) fn workspace_label(workspace: &str) -> &str {
    workspace
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|v| shareable(v, 64) && !v.ends_with(':'))
        .unwrap_or("本机项目")
}
pub(crate) fn annotate(state: &mut Value) {
    for s in state["sessions"].as_array_mut().into_iter().flatten() {
        s["desk_thread"] = json!(thread(field(s, "agent"), field(s, "id")));
    }
    // Do not fabricate a task/order identity for unbound memory suggestions.
    for (name, sub) in [("hub", "tasks"), ("review", "items"), ("extracted", "")] {
        let Some(mut group) = state.get_mut(name) else {
            continue;
        };
        if !sub.is_empty() {
            let Some(value) = group.get_mut(sub) else {
                continue;
            };
            group = value;
        }
        for row in group.as_array_mut().into_iter().flatten() {
            let agent = field(
                row,
                if name == "hub" {
                    "driver_agent"
                } else {
                    "agent"
                },
            );
            if !supported(agent) {
                continue;
            }
            let id = if name == "hub" {
                field(row, "id").to_string()
            } else {
                if name == "review" {
                    crate::identity::review_id(row)
                } else {
                    crate::identity::auto_id(row)
                }
            };
            if !id.is_empty() {
                row["desk_ref"] = json!(hash(json!(["followup", id])))
            }
        }
    }
}
fn work(state: &Value, p: &Value) -> Result<Value> {
    let id = field(p, "id");
    ensure!(trellis_local::is_sha256(id), "请从已定位的任务派回原端");
    let mut matches = rows(&state["hub"]["tasks"])
        .iter()
        .chain(rows(&state["extracted"]))
        .chain(rows(&state["review"]["items"]))
        .filter(|t| t["desk_ref"] == id);
    let t = matches.next().context("工作来源已变化，请刷新")?;
    ensure!(
        matches.next().is_none()
            && t["title"] == p["title"]
            && (t["updated_at"] == p["at"] || t["day"] == p["at"]),
        "工作已更新，请重新核对本轮目标"
    );
    let hub = t.get("driver_agent").is_some();
    let task_id = if hub {
        field(t, "id").to_owned()
    } else if t["day"].is_string() {
        crate::identity::review_id(t)
    } else {
        crate::identity::auto_id(t)
    };
    let status = crate::local::task_status(t, field(&state["local"]["flags"], &task_id));
    ensure!(
        !crate::lifecycle::stopped(status)
            && !matches!(status, "done" | "hidden")
            && state["local"]["pauses"][&task_id].is_null(),
        "该任务当前不再跟进，请先恢复再派单"
    );
    let agent = field(t, if hub { "driver_agent" } else { "agent" });
    let sid = field(t, if hub { "session_ref" } else { "session" });
    ensure!(supported(agent), "原端未绑定，请使用交接草稿");
    let session = rows(&state["sessions"])
        .iter()
        .find(|s| s["agent"] == agent && s["id"] == sid);
    let scope = rows(&state["hub"]["projects"])
        .iter()
        .find(|p| p["id"] == t["project_id"])
        .map(|p| field(p, "name"))
        .filter(|s| shareable(s, 64))
        .or_else(|| session.map(|s| workspace_label(field(s, "workspace"))))
        .unwrap_or("本机项目");
    let name = field(t, "title");
    ensure!(
        shareable(name, 96),
        "任务名称含路径、私密信息或过长，请使用精简交接草稿"
    );
    let mut constraints = vec!["不改变任务状态，交付和本人验收分别核实"];
    if p["hold"] == true {
        constraints.push("暂停发布，待本人明确解除")
    }
    if p["disk"] == true {
        constraints.push("尽量避开系统盘，先核对本机可用的缓存目录")
    }
    let difference = if p["conflict"] == true {
        "有相互矛盾的结果，请按目标和轮次分别核实，不自动判完成"
    } else if t["blocked"] == true {
        "请说明仍在等待什么以及解除条件"
    } else if p["recheck"] == true {
        "请对照上一轮交付核实本次变更及复测结果"
    } else {
        "请核对已有交付和仍未完成的步骤"
    };
    let stage = ["next_action", "next"]
        .iter()
        .map(|k| field(t, k))
        .find(|s| shareable(s, 80))
        .unwrap_or("本轮结果及下一步");
    let goal =
        json!({"kind":"followup","constraints":constraints,"difference":difference,"stage":stage});
    Ok(
        json!({"agent":agent,"thread":session.map(|_|thread(agent,sid)).unwrap_or_default(),"name":name,"scope":scope,
        "entry":id,"fingerprint":hash(json!([id,p["at"],name,t["status"],goal])),"goal":goal}),
    )
}
fn files(snapshot: &Value, p: &Value) -> Result<Value> {
    let selected = rows(&p["files"]);
    let purpose = match p.get("purpose") {
        None => None,
        Some(v) => Some(match v.as_str() {
            Some("trace") => ("trace", "查明用途"),
            Some("archive") => ("archive", "整理归档"),
            Some("discard") => ("discard", "申请删除"),
            _ => anyhow::bail!("文档处理要求无效"),
        }),
    };
    let at =
        chrono::DateTime::parse_from_rfc3339(field(p, "checked_at")).context("盘点批次无效")?;
    ensure!(
        (0..=86400).contains(&(chrono::Utc::now().timestamp() - at.timestamp())),
        "清单已过期，请重新盘点"
    );
    ensure!(
        (1..=16).contains(&selected.len()),
        "一次请选择同一来源的 1 至 16 个文件"
    );
    let mut ids = BTreeSet::new();
    let mut targets = vec![];
    let mut sources = BTreeSet::new();
    let mut stamps = BTreeSet::new();
    let mut revisions = BTreeSet::new();
    for r in selected {
        let id = field(r, "id");
        ensure!(ids.insert(id), "不能重复选择文件");
        let mut found = rows(&snapshot["items"]).iter().filter(|f| f["id"] == id);
        let f = found.next().context("产物已变更或不再可读，请重新盘点")?;
        ensure!(
            found.next().is_none()
                && f["stamp"].is_string()
                && f["stamp"] == r["stamp"]
                && f["dispatchable"] == true
                && supported(field(f, "owner")),
            "来源、占用、保留条件或文件已变化，请重新盘点"
        );
        if let Some((action, _)) = purpose {
            let doc = &f["document"];
            ensure!(
                doc["revision"].is_string()
                    && r["revision"] == doc["revision"]
                    && trellis_local::documents::extension(field(f, "name")).is_some(),
                "版本或关联任务发生变化，请重新盘点"
            );
            ensure!(
                action == "trace" || doc["guard"] == "",
                "该文件需要保留，目前只能请原端核对用途"
            );
            revisions.insert(field(doc, "revision"));
        }
        sources.insert((
            field(f, "owner"),
            field(f, "thread"),
            field(f, "project"),
            field(f, "group_ref"),
        ));
        stamps.insert(field(f, "stamp"));
        targets.push(json!({"id":id,"name":f["name"],"size":f["size"],"modified_at":f["modified_at"],"policy":f["policy"],"stamp":f["stamp"]}));
    }
    ensure!(sources.len() == 1, "不同来源请分开派单");
    let (agent, thread, scope, group) = sources.into_iter().next().unwrap();
    targets.sort_by(|a, b| field(a, "id").cmp(field(b, "id")));
    let entry = hash(json!(["artifacts", agent, group, ids]));
    let mut target = json!({"agent":agent,"thread":thread,"name":format!("核对 {} 份产物",targets.len()),"scope":scope,
        "entry":entry,"fingerprint":hash(json!([entry,stamps])),
        "goal":{"kind":"artifacts","checked_at":p["checked_at"],"files":targets}});
    if let Some((action, label)) = purpose {
        target["name"] = json!(format!("文档版本 · {label} · {} 份", targets.len()));
        target["goal"]["purpose"] = json!(action);
        target["fingerprint"] = json!(hash(json!([entry, stamps, action, revisions])));
    }
    Ok(target)
}

pub(crate) fn delegate(app: &App, op: &str, p: &Value) -> Result<Value> {
    let target = if op == "artifact-dispatch" {
        files(&app.artifacts("artifacts", &json!({}))?, p)?
    } else {
        work(&app.state(&json!({}))?, p)?
    };
    Ok(json!({"op":"delegate","target":target}))
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn navigate(app: &App, order: &Value) -> Result<Value> {
    let t = &order["order"]["target"];
    let agent = field(t, "agent");
    let key = field(t, "thread");
    let sid = if !key.is_empty() {
        let state = app.state(&json!({}))?;
        rows(&state["sessions"])
            .iter()
            .find(|s| s["agent"] == agent && s["desk_thread"] == key)
            .and_then(|s| s["id"].as_str())
            .map(str::to_owned)
    } else {
        None
    };
    Ok(crate::wake::order(app, order, sid.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order_enforces_current_retention_and_only_the_recorded_origin() {
        let file = |id: &str, owner: &str| {
            json!({"id":id,"name":"材料-v2.pptx","owner":owner,
           "size":7,"thread":"thread","group_ref":"scope","project":"project","path":"never-send",
           "dispatchable":true,"stamp":"s","policy":"keep","document":{"revision":"d","guard":""}})
        };
        let mut snapshot = json!({"items":[file("a","codex"),file("b","workbuddy")]});
        let pick = |id: &str| json!({"id":id,"stamp":"s","revision":"d"});
        let mut p = json!({"purpose":"discard","checked_at":chrono::Utc::now().to_rfc3339(),"files":[pick("a")]});
        let target = files(&snapshot, &p).unwrap();
        assert_eq!(target["goal"]["purpose"], "discard");
        assert_eq!(target["agent"], "codex");
        assert!(!target.to_string().contains("never-send"));
        p["files"] = json!([pick("a"), pick("b")]);
        assert!(files(&snapshot, &p).is_err());
        p["files"] = json!([pick("a")]);
        p["purpose"] = json!("remove-now");
        assert!(files(&snapshot, &p).is_err());
        for reason in ["active", "kept", "shared", "reserved", "incomplete"] {
            snapshot["items"][0]["document"]["guard"] = json!(reason);
            for action in ["archive", "discard"] {
                p["purpose"] = json!(action);
                assert!(files(&snapshot, &p).is_err());
            }
            p["purpose"] = json!("trace");
            assert!(files(&snapshot, &p).is_ok());
        }
        snapshot["items"][0]["document"]["revision"] = json!("changed");
        assert!(files(&snapshot, &p).is_err());
        snapshot["items"][0] = file("a", "");
        assert!(files(&snapshot, &p).is_err());
        snapshot["items"][0] = file("a", "codex");
        snapshot["items"][0]["dispatchable"] = json!(false);
        assert!(files(&snapshot, &p).is_err());
    }
}
