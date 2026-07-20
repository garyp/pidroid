//! Length-prefixed "meta JSON + payload bytes" envelope for raw IPC bodies.
//! Layout must match src/lib/binary-envelope.ts exactly:
//!   bytes 0..4    u32 little-endian = meta JSON byte length
//!   bytes 4..4+N  meta JSON (UTF-8)
//!   bytes 4+N..   payload

pub fn encode_envelope(meta_json: &str, payload: &[u8]) -> Vec<u8> {
    let meta = meta_json.as_bytes();
    let mut out = Vec::with_capacity(4 + meta.len() + payload.len());
    out.extend_from_slice(&(meta.len() as u32).to_le_bytes());
    out.extend_from_slice(meta);
    out.extend_from_slice(payload);
    out
}

/// Extract the raw bytes of a binary invoke body.
///
/// On desktop (and any platform where Tauri's fetch-based custom-protocol IPC
/// works) a `Uint8Array` invoke body arrives as `InvokeBody::Raw`. On Android,
/// Tauri's `ipc-protocol.js` cannot POST a raw body (`shouldInterceptRequest`
/// exposes no request body), so it falls back to `window.ipc.postMessage` with
/// `JSON.stringify`, whose replacer turns the `Uint8Array` into a JSON number
/// array — the body then arrives as `InvokeBody::Json(Array)`. Both forms are
/// the same logical raw body; accept both, exactly like the official
/// tauri-plugin-fs does. Anything else is a caller error.
///
/// TODO(2C): the Android JSON-array form double-allocates on large uploads
/// (serde materializes Vec<Value>, then this re-collects Vec<u8>). If that
/// cost shows up, wrap Android-side requests in the service shim's base64
/// marker (~1.33x wire size vs ~4x) instead — see design note (e).
pub fn invoke_body_bytes(body: &tauri::ipc::InvokeBody) -> Result<std::borrow::Cow<'_, [u8]>, String> {
    match body {
        tauri::ipc::InvokeBody::Raw(bytes) => Ok(std::borrow::Cow::Borrowed(bytes)),
        tauri::ipc::InvokeBody::Json(serde_json::Value::Array(values)) => values
            .iter()
            .map(|v| {
                v.as_u64()
                    .filter(|&n| n <= u8::MAX as u64)
                    .map(|n| n as u8)
                    .ok_or_else(|| format!("binary invoke body array contains a non-byte value: {v}"))
            })
            .collect::<Result<Vec<u8>, String>>()
            .map(std::borrow::Cow::Owned),
        tauri::ipc::InvokeBody::Json(_) => {
            Err("expected a raw binary invoke body (raw bytes or a JSON byte array)".into())
        }
    }
}

pub fn decode_envelope(bytes: &[u8]) -> Result<(String, &[u8]), String> {
    if bytes.len() < 4 {
        return Err(format!("binary envelope too short: {} bytes", bytes.len()));
    }
    let meta_len = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = meta_len
        .checked_add(4)
        .ok_or_else(|| format!("binary envelope meta length {meta_len} overflows"))?;
    if end > bytes.len() {
        return Err(format!(
            "binary envelope meta length {meta_len} exceeds {} available bytes",
            bytes.len() - 4
        ));
    }
    let meta = std::str::from_utf8(&bytes[4..end])
        .map_err(|e| format!("binary envelope meta is not UTF-8: {e}"))?
        .to_string();
    Ok((meta, &bytes[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invoke_body_raw_passes_through_borrowed() {
        let body = tauri::ipc::InvokeBody::Raw(vec![0, 255, 1]);
        let bytes = invoke_body_bytes(&body).unwrap();
        assert_eq!(bytes.as_ref(), &[0, 255, 1]);
    }

    #[test]
    fn invoke_body_json_number_array_decodes_to_bytes() {
        // Tauri's Android IPC cannot carry raw POST bodies (ipc-protocol.js
        // falls back to window.ipc.postMessage with JSON.stringify, whose
        // replacer turns a Uint8Array into a number array) — so a raw invoke
        // body arrives as InvokeBody::Json(Array). Must decode, like the
        // official tauri fs plugin does.
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!([0, 255, 128, 7]));
        let bytes = invoke_body_bytes(&body).unwrap();
        assert_eq!(bytes.as_ref(), &[0, 255, 128, 7]);
    }

    #[test]
    fn invoke_body_json_empty_array_is_empty_bytes() {
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!([]));
        assert!(invoke_body_bytes(&body).unwrap().is_empty());
    }

    #[test]
    fn invoke_body_json_object_and_out_of_range_values_are_rejected() {
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({"path": "/x"}));
        assert!(invoke_body_bytes(&body).is_err());
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!([0, 256]));
        assert!(invoke_body_bytes(&body).is_err());
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!([0, -1]));
        assert!(invoke_body_bytes(&body).is_err());
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!([0, 1.5]));
        assert!(invoke_body_bytes(&body).is_err());
    }

    #[test]
    fn round_trips_meta_and_payload() {
        let bytes = encode_envelope(r#"{"path":"/work/a.bin"}"#, &[0, 255, 128, 7]);
        let (meta, payload) = decode_envelope(&bytes).unwrap();
        assert_eq!(meta, r#"{"path":"/work/a.bin"}"#);
        assert_eq!(payload, &[0, 255, 128, 7]);
    }

    #[test]
    fn byte_layout_matches_ts_side() {
        let bytes = encode_envelope("{}", &[9]);
        assert_eq!(&bytes[0..4], &[2, 0, 0, 0]);
        assert_eq!(bytes[4], b'{');
        assert_eq!(bytes[6], 9);
    }

    #[test]
    fn empty_payload_round_trips() {
        let bytes = encode_envelope("{\"a\":1}", &[]);
        let (meta, payload) = decode_envelope(&bytes).unwrap();
        assert_eq!(meta, "{\"a\":1}");
        assert!(payload.is_empty());
    }

    #[test]
    fn truncated_envelopes_are_rejected() {
        assert!(decode_envelope(&[1, 0]).is_err());
        assert!(decode_envelope(&[100, 0, 0, 0, b'{']).is_err());
    }

    #[test]
    fn meta_len_overflow_is_rejected_not_panicking() {
        // meta_len = u32::MAX; 4 + meta_len overflows usize on 32-bit targets.
        // On 64-bit this exercises the same code path via the `end > bytes.len()`
        // check instead of `checked_add` returning None, but either way it must
        // return an Err rather than panicking on the subsequent slice.
        assert!(decode_envelope(&[0xff, 0xff, 0xff, 0xff, 0]).is_err());
    }
}
