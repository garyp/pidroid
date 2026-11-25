//! Rust counterpart of `runtime-js/src/boundary.ts`.
//!
//! Every host call takes and returns one JSON string. Values JSON cannot hold are tagged:
//! bytes as `{"$b64":"<base64>"}`, `bigint` as `{"$bigint":"<decimal>"}`; `undefined` is dropped.
//! A tag is only recognised on an object with exactly that one key and a string value.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{Map, Value};

pub const B64_TAG: &str = "$b64";
pub const BIGINT_TAG: &str = "$bigint";

/// Standard (padded) base64 of `bytes`.
pub fn b64_encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Decodes standard base64, accepting missing padding like the JS decoder does.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let trimmed = s.trim_end_matches('=');
    let mut padded = trimmed.to_string();
    while !padded.len().is_multiple_of(4) {
        padded.push('=');
    }
    STANDARD.decode(padded).ok()
}

fn tagged(tag: &str, s: String) -> Value {
    let mut m = Map::with_capacity(1);
    m.insert(tag.to_string(), Value::String(s));
    Value::Object(m)
}

fn tag_value<'a>(v: &'a Value, tag: &str) -> Option<&'a str> {
    match v {
        Value::Object(m) if m.len() == 1 => m.get(tag)?.as_str(),
        _ => None,
    }
}

/// `{"$b64": ...}` for `bytes`.
pub fn encode_bytes(bytes: &[u8]) -> Value {
    tagged(B64_TAG, b64_encode(bytes))
}

/// The bytes of a `{"$b64": ...}` value, or `None` if `v` is not a valid bytes tag.
pub fn decode_bytes(v: &Value) -> Option<Vec<u8>> {
    b64_decode(tag_value(v, B64_TAG)?)
}

/// `{"$bigint": "<decimal>"}` for an integer of any width (passed as its decimal text).
pub fn encode_bigint(decimal: impl Into<String>) -> Value {
    tagged(BIGINT_TAG, decimal.into())
}

/// The decimal text of a `{"$bigint": ...}` value, or `None` if `v` is not a bigint tag.
pub fn decode_bigint(v: &Value) -> Option<&str> {
    let s = tag_value(v, BIGINT_TAG)?;
    let digits = s.strip_prefix('-').unwrap_or(s);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(s)
}

/// A `{"$bigint": ...}` value as `i128`, when it fits.
pub fn decode_bigint_i128(v: &Value) -> Option<i128> {
    decode_bigint(v)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bytes_roundtrip() {
        let v = encode_bytes(&[0, 255]);
        assert_eq!(v, json!({"$b64": "AP8="}));
        assert_eq!(decode_bytes(&v).unwrap(), vec![0, 255]);
        assert_eq!(decode_bytes(&json!({"$b64": "AP8"})).unwrap(), vec![0, 255]);
        assert_eq!(
            decode_bytes(&json!({"$b64": ""})).unwrap(),
            Vec::<u8>::new()
        );
    }

    #[test]
    fn bigint_roundtrip() {
        let big = (1i128 << 100).to_string();
        let v = encode_bigint(big.clone());
        assert_eq!(v, json!({"$bigint": big}));
        assert_eq!(decode_bigint_i128(&v), Some(1i128 << 100));
        assert_eq!(decode_bigint(&json!({"$bigint": "-7"})), Some("-7"));
    }

    #[test]
    fn non_tags_are_not_decoded() {
        assert!(decode_bytes(&json!({"$b64": "AP8=", "x": 1})).is_none());
        assert!(decode_bytes(&json!({"$b64": 1})).is_none());
        assert!(decode_bytes(&json!("AP8=")).is_none());
        assert!(decode_bigint(&json!({"$bigint": "1.5"})).is_none());
        assert!(decode_bigint(&json!({"$bigint": ""})).is_none());
        assert!(decode_bytes(&json!({"$b64": "!!"})).is_none());
    }
}
