//! Borrow optional display fields from an already decoded desktop snapshot.
//! Required input fields are validated by each adapter at ingestion.
use serde_json::Value;

pub(crate) fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub(crate) fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    text(&v[key])
}

/// Match against the caller's own snapshot after all local annotations. No
/// cached files or per-window server state. Older callers still get full rows.
pub(crate) fn compact(data: &mut Value, request: &Value) {
    let refresh = request["rescan"] == true;
    let revision = |v: &Value| crate::identity::stamp(v).to_string();
    let docs = revision(&data["hub"]["memory_docs"]);
    if !refresh && request["rev"] == docs {
        data["hub"]["memory_docs"] = Value::Null;
    }
    data["rev"] = Value::String(docs);
    let Some(known) = request["sections"].as_object() else {
        return;
    };
    let mut versions = serde_json::Map::new();
    for name in [
        "sessions",
        "feed_docs",
        "rule_docs",
        "work_signals",
        "extracted",
        "jobs",
        "review",
    ] {
        let Some(part) = data.get(name) else { continue };
        let rev = Value::String(revision(part));
        if !refresh && known.get(name) == Some(&rev) {
            data.as_object_mut().unwrap().remove(name);
        }
        versions.insert(name.to_owned(), rev);
    }
    data["sections"] = Value::Object(versions);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unchanged_rows_are_omitted_only_for_the_requesting_view() {
        let data = json!({"hub":{"memory_docs":[{"id":"1","content":"x"}]},
            "sessions":[{"id":"s"}],"feed_docs":[{"id":"f"}],"jobs":[],"review":null});
        let mut first = data.clone();
        compact(&mut first, &json!({"sections":{}}));
        let mut request = json!({"rev":first["rev"],"sections":first["sections"]});
        let mut second = data.clone();
        compact(&mut second, &request);
        assert!(second["hub"]["memory_docs"].is_null());
        assert!(second.get("sessions").is_none());
        assert!(second.get("jobs").is_none());
        assert_eq!(second["sections"], first["sections"]);
        let mut change = data.clone();
        change["hub"]["memory_docs"][0]["flags"] = json!([{"line":1}]);
        change["feed_docs"] = json!([]);
        change["review"] = json!({"as_of":"2026-12-01"});
        compact(&mut change, &request);
        assert!(change["hub"]["memory_docs"].is_array());
        assert_eq!(change["feed_docs"], json!([]));
        assert!(change["review"].is_object());
        assert!(change.get("sessions").is_none());
        let mut manual = data.clone();
        request["rescan"] = json!(true);
        compact(&mut manual, &request);
        assert_eq!(manual, first);
        let mut legacy = data;
        compact(&mut legacy, &json!({"rev":first["rev"]}));
        assert!(legacy["sessions"].is_array());
        assert!(legacy.get("sections").is_none());
    }
}
