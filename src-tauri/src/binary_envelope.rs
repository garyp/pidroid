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
/// exposes no request body) and would stringify a bare `Uint8Array` into a
/// ~4x-size JSON number array — so our JS wraps binary bodies in a
/// `{"__pidroidRawBase64": "<b64>"}` marker instead (~1.33x): the main-webview
/// path via `wrapBinaryInvokeBody` (src/lib/binary-envelope.ts), the
/// foreground-service path via `wrapServiceInvokeArgs`
/// (service-tauri-internals.ts). This is the single unwrap point for both.
/// Anything else — including Tauri's default number-array stringification,
/// which means a call site bypassed the wrapper — fails fast.
pub fn invoke_body_bytes(body: &tauri::ipc::InvokeBody) -> Result<std::borrow::Cow<'_, [u8]>, String> {
    match body {
        tauri::ipc::InvokeBody::Raw(bytes) => Ok(std::borrow::Cow::Borrowed(bytes)),
        tauri::ipc::InvokeBody::Json(value) => {
            let marker = if let serde_json::Value::Object(map) = value {
                if map.len() == 1 {
                    map.get("__pidroidRawBase64").and_then(|v| v.as_str())
                } else {
                    None
                }
            } else {
                None
            };
            let Some(b64) = marker else {
                return Err(
                    "expected a raw binary invoke body (raw bytes, or the __pidroidRawBase64 \
                     wrapper — send binary via wrapBinaryInvokeBody, not a bare Uint8Array)"
                        .into(),
                );
            };
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map(std::borrow::Cow::Owned)
                .map_err(|e| format!("invalid __pidroidRawBase64 invoke body: {e}"))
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
    fn invoke_body_base64_marker_decodes_to_bytes() {
        // Tauri's Android IPC cannot carry raw POST bodies, so the JS side
        // (wrapBinaryInvokeBody in src/lib/binary-envelope.ts, and the
        // service bridge's wrapServiceInvokeArgs) wraps binary bodies as
        // {"__pidroidRawBase64": "<b64>"}. "AP+ABw==" = [0, 255, 128, 7].
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "__pidroidRawBase64": "AP+ABw==" }));
        let bytes = invoke_body_bytes(&body).unwrap();
        assert_eq!(bytes.as_ref(), &[0, 255, 128, 7]);
    }

    #[test]
    fn invoke_body_base64_marker_empty_is_empty_bytes() {
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "__pidroidRawBase64": "" }));
        assert!(invoke_body_bytes(&body).unwrap().is_empty());
    }

    #[test]
    fn invoke_body_invalid_marker_base64_is_rejected() {
        let body = tauri::ipc::InvokeBody::Json(serde_json::json!({ "__pidroidRawBase64": "!!!" }));
        assert!(invoke_body_bytes(&body).is_err());
    }

    #[test]
    fn invoke_body_other_json_forms_are_rejected() {
        // Plain objects, extra keys beside the marker, non-string marker
        // values, and bare number arrays (Tauri's default Uint8Array
        // stringification — our JS must wrap instead) all fail fast.
        for v in [
            serde_json::json!({"path": "/x"}),
            serde_json::json!({"__pidroidRawBase64": "AA==", "extra": 1}),
            serde_json::json!({"__pidroidRawBase64": 42}),
            serde_json::json!([0, 255, 128, 7]),
            serde_json::json!("AP8="),
        ] {
            let body = tauri::ipc::InvokeBody::Json(v);
            assert!(invoke_body_bytes(&body).is_err());
        }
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
