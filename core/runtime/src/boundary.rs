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

use crate::runtime::MAX_CALL_BYTES;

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
    /// Total bytes of `outbound`.
    outbound_bytes: usize,
}

/// Attaching would put more than [`MAX_CALL_BYTES`] on one message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("LimitExceeded: {0} bytes of buffers; one message carries at most {MAX_CALL_BYTES}")]
pub struct LimitExceeded(pub usize);

impl Bufs {
    /// The buffers a message carried in; nothing attached yet.
    pub fn new(inbound: Vec<Vec<u8>>) -> Self {
        Self {
            inbound: inbound.into_iter().map(Some).collect(),
            outbound: Vec::new(),
            outbound_bytes: 0,
        }
    }

    /// The bytes of `{"$buf": i}`, when `v` is a buffer tag whose index is valid and untaken.
    pub fn take(&mut self, v: &Value) -> Option<Vec<u8>> {
        self.inbound.get_mut(buf_index(v)?)?.take()
    }

    /// As [`Bufs::take`], but the bytes stay: a call run again (after an approval it asked
    /// for, `pidroid_core::vfs`) finds them again.
    pub fn get(&self, v: &Value) -> Option<&[u8]> {
        self.inbound.get(buf_index(v)?)?.as_deref()
    }

    /// Attaches `bytes` to the reply and returns its `{"$buf": i}` tag. Refuses (before copying
    /// a borrowed slice) once the reply's buffers would exceed [`MAX_CALL_BYTES`] in total.
    pub fn attach<B>(&mut self, bytes: B) -> Result<Value, LimitExceeded>
    where
        B: AsRef<[u8]> + Into<Vec<u8>>,
    {
        let total = self.outbound_bytes.saturating_add(bytes.as_ref().len());
        if total > MAX_CALL_BYTES {
            return Err(LimitExceeded(total));
        }
        self.outbound_bytes = total;
        self.outbound.push(bytes.into());
        Ok(tagged(BUF_TAG, Value::from(self.outbound.len() - 1)))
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
        assert_eq!(b.attach(vec![9]), Ok(json!({"$buf": 0})));
        assert_eq!(b.into_outbound(), vec![vec![9]]);
    }

    #[test]
    fn attach_is_capped() {
        let mut b = Bufs::default();
        assert_eq!(
            b.attach(vec![0; MAX_CALL_BYTES - 1]),
            Ok(json!({"$buf": 0}))
        );
        assert_eq!(b.attach(&[1u8][..]), Ok(json!({"$buf": 1})));
        assert_eq!(b.attach(&[2u8][..]), Err(LimitExceeded(MAX_CALL_BYTES + 1)));
        assert_eq!(b.attach(Vec::new()), Ok(json!({"$buf": 2})));
        assert_eq!(b.into_outbound().len(), 3);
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
