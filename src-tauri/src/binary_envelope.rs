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
