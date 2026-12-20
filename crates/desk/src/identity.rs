//! Persisted 64-bit local references, never credentials or content checks.
//! Freeze the two byte encodings shipped by v0.13 so existing keep flags,
//! classifications and links still point to their original objects.
use siphasher::sip::SipHasher13;
use std::hash::{Hash, Hasher};

pub(crate) fn bytes(s: &str) -> u64 {
    let mut h = SipHasher13::new();
    h.write(s.as_bytes());
    h.finish()
}

pub(crate) fn text(s: &str) -> u64 {
    let mut h = SipHasher13::new();
    h.write(s.as_bytes());
    h.write_u8(0xff);
    h.finish()
}

// DSH checklist keys and custom mappings shipped with FNV-1a.
// Keep this encoding distinct from the older SipHash references.
pub(crate) fn fnv_id(value: &str) -> String {
    let digest = value.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{digest:016x}")
}

pub(crate) fn source(key: &str) -> String {
    format!("{:016x}", text(key))
}

// This encoding is shared with web/src/identity.ts and predates the current
// adapters. A reviewed item keeps its ID when its source session changes.
pub(crate) fn auto_id(task: &serde_json::Value) -> String {
    if task["reviewed_item"] == true {
        return review_id(task);
    }
    task_key(task, crate::records::field(task, "session"))
}

/// Stable local references shared with review_delta.py, including non-BMP text.
pub(crate) fn hint(parts: &[&str]) -> String {
    let (mut a, mut b) = (2166136261u32, 5381u32);
    for u in serde_json::to_string(parts)
        .expect("string tuple")
        .encode_utf16()
    {
        a = (a ^ u as u32).wrapping_mul(16777619);
        b = b.wrapping_mul(33) ^ u as u32;
    }
    format!("hint:{a:08x}{b:08x}")
}

pub(crate) fn review_id(task: &serde_json::Value) -> String {
    task_key(task, "")
}

fn task_key(task: &serde_json::Value, session: &str) -> String {
    let tuple = (&task["agent"], session, &task["key"]);
    format!(
        "auto:{}",
        serde_json::to_string(&tuple).expect("JSON task key")
    )
}

// Composite change stamps are invalidation hints only, never durable IDs.
pub(crate) fn stamp(value: impl Hash) -> u64 {
    let mut h = SipHasher13::new();
    value.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_keys_preserve_legacy_marks_and_review_identity() {
        let mut t = serde_json::json!({"agent":"writer","session":"s/问","key":"q\"2"});
        let id = auto_id(&t);
        let reviewed = review_id(&t);
        assert_eq!(id, r#"auto:["writer","s/问","q\"2"]"#);
        assert_eq!(reviewed, r#"auto:["writer","","q\"2"]"#);
        t["session"] = serde_json::json!("s3");
        assert_ne!(id, auto_id(&t));
        assert_eq!(reviewed, review_id(&t));
    }
    #[test]
    fn persisted_references_match_legacy_encodings() {
        assert_eq!(fnv_id("hello"), "a430d84680aabd0b");
        assert_eq!(fnv_id(""), "cbf29ce484222325");
        for s in [
            "",
            "project/sample.md",
            "工作区 · 核对交付清单",
            "0123456789abcdef",
        ] {
            let mut raw = std::hash::DefaultHasher::new();
            raw.write(s.as_bytes());
            let mut string = std::hash::DefaultHasher::new();
            s.hash(&mut string);
            assert_eq!(bytes(s), raw.finish());
            assert_eq!(text(s), string.finish());
        }
    }
}
