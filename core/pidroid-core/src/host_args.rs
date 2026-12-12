//! Typed host-call arguments: each host function deserializes its JSON arguments into a
//! `#[derive(Deserialize)]` struct and maps the serde error onto its own error code in one place.
//!
//! The field adapters here keep the bridge's long-standing leniency where it had one: an
//! optional argument of the wrong type counts as absent ([`lenient`]), and integers that JS
//! hands over are capped at `Number.MAX_SAFE_INTEGER` ([`safe_uint`]).

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Deserializes `args`, which must be an object (serde would also fill a struct from an
/// array, by position), into `T`.
pub(crate) fn parse<T: DeserializeOwned>(args: &Value) -> Result<T, serde_json::Error> {
    if !args.is_object() {
        return Err(serde_json::Error::custom("arguments must be an object"));
    }
    T::deserialize(args)
}

/// An optional argument whose wrong-typed value counts as absent: `T::default()` (`false`,
/// `None`). Use with `#[serde(default, deserialize_with = "lenient")]`.
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let v = Value::deserialize(d)?;
    Ok(T::deserialize(v).unwrap_or_default())
}

/// A non-negative integer no larger than `Number.MAX_SAFE_INTEGER`.
pub(crate) fn safe_uint<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let n = u64::deserialize(d)?;
    if n > MAX_SAFE_INTEGER {
        return Err(D::Error::custom(format!(
            "{n} is not a non-negative safe integer"
        )));
    }
    Ok(n)
}

/// [`safe_uint`] for an optional argument: absent or `null` is `None`.
pub(crate) fn opt_safe_uint<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None => Ok(None),
        Some(v) => safe_uint(v).map(Some).map_err(D::Error::custom),
    }
}

/// An argument that may be absent but, when present, is kept as is (`null` included).
pub(crate) fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Deserialize, Debug)]
    struct Args {
        #[serde(default, deserialize_with = "lenient")]
        flag: bool,
        #[serde(default, deserialize_with = "lenient")]
        call: Option<String>,
        #[serde(deserialize_with = "safe_uint")]
        n: u64,
        #[serde(default, deserialize_with = "opt_safe_uint")]
        bound: Option<u64>,
        #[serde(default, deserialize_with = "present")]
        params: Option<Value>,
    }

    #[test]
    fn adapters() {
        let a: Args = parse(&json!({"flag": 1, "call": 5, "n": 3})).unwrap();
        assert!(!a.flag && a.call.is_none() && a.n == 3 && a.bound.is_none());
        assert!(a.params.is_none());
        let a: Args =
            parse(&json!({"flag": true, "call": "t", "n": 0, "bound": null, "params": null}))
                .unwrap();
        assert!(a.flag && a.call.as_deref() == Some("t") && a.bound.is_none());
        assert_eq!(a.params, Some(Value::Null));
        assert_eq!(
            parse::<Args>(&json!({"n": 0, "bound": 7})).unwrap().bound,
            Some(7)
        );
        for bad in [
            json!({}),
            json!({"n": -1}),
            json!({"n": 1.5}),
            json!({"n": "1"}),
            json!({"n": 1u64 << 53}),
            json!({"n": 0, "bound": 1u64 << 53}),
            json!({"n": 0, "bound": "x"}),
            json!([true, null, 0]),
        ] {
            assert!(parse::<Args>(&bad).is_err(), "{bad}");
        }
    }
}
