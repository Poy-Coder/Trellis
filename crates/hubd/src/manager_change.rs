//! One user-confirmed edit. This handler is separate from chat and model tools.
use crate::db::{ConfirmedEdit, TaskSnapshot};
use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Value};
use std::collections::HashSet;

type Failure = (StatusCode, Json<Value>);

fn failure(code: StatusCode, message: &str) -> Failure {
    (code, Json(json!({"error": message})))
}

fn parse(mut p: Value) -> Result<(TaskSnapshot, ConfirmedEdit), &'static str> {
    let fields = p.as_object_mut().ok_or("请提供要确认的任务")?;
    let field = fields.remove("field").ok_or("缺少变更字段")?;
    let value = fields.remove("value").ok_or("缺少变更值")?;
    // The remaining six fields must be the entire preview. No command, model
    // output, claim, arbitrary patch, or other task fields are accepted here.
    let old = serde_json::from_value(p).map_err(|_| "任务快照不完整或含未授权的字段")?;
    let edit = match field.as_str() {
        Some("status") if value.is_string() => {
            ConfirmedEdit::Status(serde_json::from_value(value).map_err(|_| "无效的任务状态")?)
        }
        Some("priority") if value.is_string() => {
            ConfirmedEdit::Priority(serde_json::from_value(value).map_err(|_| "无效的任务优先级")?)
        }
        Some("labels") => {
            let labels: Vec<String> =
                serde_json::from_value(value).map_err(|_| "分类标签须为文本数组")?;
            let mut seen = HashSet::new();
            for label in &labels {
                if label.is_empty()
                    || label.trim() != label
                    || label.chars().any(char::is_control)
                    || !seen.insert(label)
                {
                    return Err("分类标签不能有空项、首尾空白、控制字符或重复项");
                }
            }
            ConfirmedEdit::Labels(labels)
        }
        _ => return Err("每次只能确认一项状态、优先级或分类标签变更"),
    };
    Ok((old, edit))
}

pub async fn change(
    State(ctx): State<crate::AppCtx>,
    Json(p): Json<Value>,
) -> Result<Json<Value>, Failure> {
    let (old, edit) = parse(p).map_err(|e| failure(StatusCode::BAD_REQUEST, e))?;
    let saved = tokio::task::spawn_blocking(move || ctx.store.apply_confirmed_edit(old, edit))
        .await
        .map_err(|_| {
            failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "任务更新未完成，请刷新后检查",
            )
        })?
        .map_err(|error| {
            if error.is::<rusqlite::Error>() {
                failure(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "任务更新失败，请稍后重试",
                )
            } else {
                failure(StatusCode::CONFLICT, &error.to_string())
            }
        })?;
    Ok(Json(json!(saved)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Store;
    use hub_core::{CreateTaskRequest, Priority, Task, TaskStatus};
    use std::path::Path;

    fn sample() -> (Store, Task) {
        let db = Store::open(Path::new(":memory:"), true).unwrap();
        let task = db
            .create_task(&CreateTaskRequest {
                title: "确认修改测试".into(),
                labels: Some(vec!["原分类".into()]),
                ..Default::default()
            })
            .unwrap();
        (db, task)
    }

    fn preview(task: &Task, field: &str, value: Value) -> Value {
        json!({
            "id":task.id, "updated_at":task.updated_at, "title":task.title,
            "status":task.status, "priority":task.priority, "labels":task.labels,
            "field":field, "value":value
        })
    }

    fn apply(db: &Store, p: Value) -> anyhow::Result<Task> {
        let (old, edit) = parse(p).map_err(anyhow::Error::msg)?;
        db.apply_confirmed_edit(old, edit)
    }

    #[test]
    fn only_canonical_single_field_edits() {
        let (_, t) = sample();
        for (field, value) in [
            ("driver_agent", json!("codex")),
            ("execute", json!(true)),
            ("release", json!(true)),
            ("blocked", json!(false)),
            ("priority", json!("critical")),
            ("status", json!("complete")),
            ("labels", json!(["A", "A"])),
            ("labels", json!([" A "])),
            ("labels", json!([""])),
            ("labels", json!([1])),
        ] {
            assert!(parse(preview(&t, field, value)).is_err(), "{field}");
        }
        let mut p = preview(&t, "priority", json!("low"));
        p["allow_writes"] = json!(true);
        assert!(parse(p).is_err());
    }

    #[test]
    fn checks_the_full_snapshot_and_rejects_replay() {
        let (db, t) = sample();
        let p = preview(&t, "priority", json!("high"));
        for (field, value) in [
            ("id", json!("missing")),
            ("title", json!("changed")),
            ("updated_at", json!("stale")),
            ("status", json!("doing")),
            ("priority", json!("low")),
            ("labels", json!([])),
        ] {
            let mut stale = p.clone();
            stale[field] = value;
            assert!(apply(&db, stale).is_err(), "{field}");
        }
        let mut updated = apply(&db, p.clone()).unwrap();
        assert!(apply(&db, p).is_err());
        assert_eq!(updated.priority, Priority::High);
        assert_ne!(updated.updated_at, t.updated_at);
        updated = apply(&db, preview(&updated, "labels", json!(["重点", "技术"]))).unwrap();
        assert_eq!(updated.labels, ["重点", "技术"]);
        updated = apply(&db, preview(&updated, "labels", json!([]))).unwrap();
        assert!(updated.labels.is_empty());
        assert_eq!(updated.priority, Priority::High);
        for (new, expected, progress) in [
            ("doing", TaskStatus::Doing, 10),
            ("review", TaskStatus::Review, 85),
            ("done", TaskStatus::Done, 100),
            ("doing", TaskStatus::Doing, 99),
            ("todo", TaskStatus::Todo, 0),
        ] {
            updated = apply(&db, preview(&updated, "status", json!(new))).unwrap();
            assert_eq!((updated.status, updated.progress), (expected, progress));
            assert_eq!(updated.lane_order, t.lane_order);
        }
    }
}
