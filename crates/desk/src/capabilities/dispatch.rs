//! The UI chooses a row and an operation. Client, version, location and
//! protection hints are derived from this desktop's inventory, never from a
//! transcript, skill description, or a client-supplied destination.
use super::*;

pub(super) fn target(c: &Connection, demo: bool, p: &Value) -> Result<Value> {
    let tx = c.unchecked_transaction()?;
    let id = val(p, "id");
    let mut sources = if demo {
        BTreeMap::from([("demo".into(), demo_source())])
    } else {
        snapshots(&tx)?
    };
    let source = sources
        .values_mut()
        .find(|s| s.items.iter().any(|e| e.id == id))
        .context("条目已变化，请重新盘点")?;
    ensure!(source.error.is_empty(), "来源暂不可读，恢复后再派发");
    let e = source.items.iter().find(|e| e.id == id).unwrap();
    ensure!(!e.unverified, "当前为上次记录，请先重新盘点");
    ensure!(
        p["mode"] == e.mode && p["fingerprint"] == e.fingerprint && p["version"] == e.version,
        "来源已变化，请刷新核对"
    );
    let action = val(p, "action");
    let scope = if e.scope.is_empty() {
        String::new()
    } else {
        registered(&tx)?
            .get(&e.scope)
            .and_then(|v| v.file_name())
            .and_then(|v| v.to_str())
            .filter(|v| named(v))
            .context("请核对项目目录名称")?
            .to_owned()
    };
    let mut protected = false;
    let mut dependents = 0usize;
    for item in source
        .items
        .iter()
        .filter(|item| item.id == id || item.parent == id)
    {
        let rule = tx
            .query_row(
                "SELECT rule FROM capability_settings WHERE key=?1",
                [&item.id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .map(|s| serde_json::from_str::<Value>(&s))
            .transpose()?
            .unwrap_or_default();
        if item.id != id {
            dependents += 1
        }
        for k in ["tasks", "projects", "jobs"] {
            let len = rule[k].as_array().map_or(0, Vec::len);
            protected |= len > 0;
            dependents += len;
        }
        protected |= rule["protect"] == true;
    }
    ensure!(
        safe_text(&e.origin) && safe_text(&e.name) && safe_text(&e.version),
        "来源包含不适合转交的内容"
    );
    Ok(
        json!({"entry":e.id,"agent":e.agent,"name":e.name,"kind":e.kind,"origin":e.origin,"scope":scope,"scope_ref":e.scope,
        "version":e.version,"mode":e.mode,"fingerprint":e.fingerprint,"action":action,
        "protected":protected,"dependents":dependents}),
    )
}

pub(super) fn handle(app: &App, op: &str, p: &Value) -> Result<Value> {
    let id = val(p, "id");
    let body = match op {
        "work-dispatch" | "artifact-dispatch" => crate::delegation::delegate(app, op, p)?,
        "order-lookup" => json!({"op":"lookup","request_id":p["request_id"]}),
        "capability-dispatch" => {
            json!({"op":"create","target":target(&app.local.lock().unwrap(),app.demo,p)?})
        }
        "capability-copy" | "capability-open" => json!({"op":"get","id":id}),
        "capability-restore" => json!({"op":"restore","id":id}),
        "capability-resolve" => {
            let reason = val(p, "reason");
            ensure!(
                reason.is_empty() || trellis_local::privacy::order_field(reason, 180),
                "请使用 180 字以内的单行依据，不含路径、私密信息、@ 或尖括号"
            );
            json!({"op":"resolve","id":id,"decision":p["decision"],"revision":p["revision"],"reason":reason})
        }
        _ => bail!("不支持的工单操作"),
    };
    let body = if matches!(
        val(&body, "op"),
        "create" | "delegate" | "restore" | "resolve"
    ) && p["request_id"].is_string()
    {
        json!({"op":"submit","request_id":p["request_id"],"expires":p["expires"],"command":body})
    } else {
        body
    };
    let result = app.hub_request("capability-orders", Some(&body))?;
    if op == "capability-open" {
        ensure!(
            result["order"]["status"] == "todo",
            "该工单已关闭或等待验收"
        );
        if app.demo || app.preview {
            return Ok(json!({"mode":"demo"}));
        }
        #[cfg(any(windows, target_os = "macos"))]
        return crate::delegation::navigate(app, &result);
        #[cfg(not(any(windows, target_os = "macos")))]
        return Ok(json!({"mode":"manual"}));
    }
    Ok(result)
}
