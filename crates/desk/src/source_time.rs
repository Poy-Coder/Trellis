//! Timestamps from local clients. Older records can coexist with a newer
//! writer in one index. Do not turn an invalid date into a fresh activity.
use chrono::{DateTime, Utc};
use serde::de::{self, Deserializer, Visitor};
use std::fmt;

// The same limits apply before the database adapters sort and cap rows.
// Modern Unix seconds are the only ambiguous range worth interpreting as seconds.
pub(crate) const SEC_MIN: i64 = 1_000_000_000;
pub(crate) const SEC_MAX: i64 = 9_999_999_999;
pub(crate) const MS_MAX: i64 = 9_999_999_999_999;

fn epoch(value: i64) -> Option<DateTime<Utc>> {
    let ms = match value {
        SEC_MIN..=SEC_MAX => value * 1000,
        0..=MS_MAX => value,
        _ => return None,
    };
    DateTime::from_timestamp_millis(ms)
}

pub(crate) fn parse(raw: &str) -> Option<DateTime<Utc>> {
    let raw = raw.trim();
    if raw.len() <= 13 && raw.bytes().all(|n| n.is_ascii_digit()) {
        raw.parse().ok().and_then(epoch)
    } else {
        raw.parse().ok()
    }
}

struct Timestamp;
impl Visitor<'_> for Timestamp {
    type Value = Option<DateTime<Utc>>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a local client timestamp")
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, n: i64) -> Result<Self::Value, E> {
        Ok(epoch(n))
    }
    fn visit_u64<E>(self, n: u64) -> Result<Self::Value, E> {
        Ok(i64::try_from(n).ok().and_then(epoch))
    }
    fn visit_f64<E>(self, n: f64) -> Result<Self::Value, E> {
        Ok(if n.fract() == 0.0 {
            epoch(n as i64)
        } else if (SEC_MIN as f64..(SEC_MAX + 1) as f64).contains(&n) {
            DateTime::from_timestamp_millis((n * 1000.0).round() as i64)
        } else {
            None
        })
    }
    fn visit_str<E>(self, raw: &str) -> Result<Self::Value, E> {
        Ok(parse(raw))
    }
}

pub(crate) fn optional<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
    d.deserialize_any(Timestamp)
}

pub(crate) fn required<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
    optional(d)?.ok_or_else(|| de::Error::custom("时间格式无效"))
}

pub(crate) fn millis<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(optional(d)?.map(|dt| dt.timestamp_millis()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn mixed_times_are_equal_but_no_guess_for_corrupt_values() {
        for v in [
            json!(1700000000),
            json!("1700000000000"),
            json!(1700000000000.0),
            json!("2023-11-15T06:13:20+08:00"),
        ] {
            assert_eq!(millis(&v).unwrap(), Some(1_700_000_000_000));
        }
        assert_eq!(
            millis(&json!(1_700_000_000.125)).unwrap(),
            Some(1_700_000_000_125)
        );
        for v in [
            json!(""),
            json!(-1),
            json!("now"),
            json!(1.5),
            json!(null),
            json!(true),
            json!(1700000000000000_i64),
        ] {
            assert!(required(&v).is_err());
        }
    }
}
