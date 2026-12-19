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

pub(crate) fn source(key: &str) -> String {
    format!("{:016x}", text(key))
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
    fn persisted_references_match_both_legacy_encodings() {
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
