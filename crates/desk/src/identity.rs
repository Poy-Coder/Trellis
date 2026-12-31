//! Persisted 64-bit local references, never credentials or content checks.
use siphasher::sip::SipHasher13;
use std::hash::{Hash, Hasher};

pub(crate) fn text(s: &str) -> u64 {
    let mut h = SipHasher13::new();
    h.write(s.as_bytes());
    h.write_u8(0xff);
    h.finish()
}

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

pub(crate) fn stamp(value: impl Hash) -> u64 {
    let mut h = SipHasher13::new();
    value.hash(&mut h);
    h.finish()
}
