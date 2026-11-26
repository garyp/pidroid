//! Rust counterpart of `runtime-js/src/boundary.ts`.
//!
//! Every host call takes and returns one message: a JSON string plus an ordered list of raw
//! byte buffers ([`crate::runtime::Message`]). Values JSON cannot hold are tagged: bytes as
//! `{"$buf": <index into the buffers>}`, `bigint` as `{"$bigint":"<decimal>"}`; `undefined` is
//! dropped.
//!
//! A tag is only recognised on an object with exactly that one key. A `$buf` tag also needs an
//! integer index into the message's buffers that no earlier tag of the same message took; a
//! `$bigint` tag needs a decimal string. Anything else stays a plain object.

use serde_json::{Map, Value};

pub const BUF_TAG: &str = "$buf";
pub const BIGINT_TAG: &str = "$bigint";

/// The index of a `{"$buf": <index>}` value (any index; validity is up to the caller).
pub fn buf_index(v: &Value) -> Option<usize> {
    match v {
        Value::Object(m) if m.len() == 1 => usize::try_from(m.get(BUF_TAG)?.as_u64()?).ok(),
        _ => None,
    }
}

/// The byte buffers of one host call: those its message carried in, each taken by at most one
/// `$buf` tag, and those its reply attaches.
#[derive(Debug, Default)]
pub struct Bufs {
    inbound: Vec<Option<Vec<u8>>>,
    outbound: Vec<Vec<u8>>,
}

impl Bufs {
    /// The buffers a message carried in; nothing attached yet.
    pub fn new(inbound: Vec<Vec<u8>>) -> Self {
        Self {
            inbound: inbound.into_iter().map(Some).collect(),
            outbound: Vec::new(),
        }
    }

    /// The bytes of `{"$buf": i}`, when `v` is a buffer tag whose index is valid and untaken.
    pub fn take(&mut self, v: &Value) -> Option<Vec<u8>> {
        self.inbound.get_mut(buf_index(v)?)?.take()
    }

    /// Attaches `bytes` to the reply and returns its `{"$buf": i}` tag.
    pub fn attach(&mut self, bytes: Vec<u8>) -> Value {
        self.outbound.push(bytes);
        tagged(BUF_TAG, Value::from(self.outbound.len() - 1))
    }

    /// The buffers attached to the reply, in tag order.
    pub fn into_outbound(self) -> Vec<Vec<u8>> {
        self.outbound
    }
}

fn tagged(tag: &str, v: Value) -> Value {
    let mut m = Map::with_capacity(1);
    m.insert(tag.to_string(), v);
    Value::Object(m)
}

/// `{"$bigint": "<decimal>"}` for an integer of any width (passed as its decimal text).
pub fn encode_bigint(decimal: impl Into<String>) -> Value {
    tagged(BIGINT_TAG, Value::String(decimal.into()))
}

/// The decimal text of a `{"$bigint": ...}` value, or `None` if `v` is not a bigint tag.
pub fn decode_bigint(v: &Value) -> Option<&str> {
    let s = match v {
        Value::Object(m) if m.len() == 1 => m.get(BIGINT_TAG)?.as_str()?,
        _ => return None,
    };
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
    fn bufs_roundtrip() {
        let mut b = Bufs::new(vec![vec![0, 255], vec![]]);
        assert_eq!(b.take(&json!({"$buf": 1})), Some(vec![]));
        assert_eq!(b.take(&json!({"$buf": 1})), None);
        assert_eq!(b.take(&json!({"$buf": 0})), Some(vec![0, 255]));
        assert_eq!(b.attach(vec![9]), json!({"$buf": 0}));
        assert_eq!(b.into_outbound(), vec![vec![9]]);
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
        assert!(buf_index(&json!({"$buf": 0, "x": 1})).is_none());
        assert!(buf_index(&json!({"$buf": "0"})).is_none());
        assert!(buf_index(&json!({"$buf": -1})).is_none());
        assert!(buf_index(&json!({"$buf": 1.5})).is_none());
        assert!(buf_index(&json!(0)).is_none());
        assert!(decode_bigint(&json!({"$bigint": "1.5"})).is_none());
        assert!(decode_bigint(&json!({"$bigint": ""})).is_none());
    }
}
