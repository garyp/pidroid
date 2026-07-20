use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::approval_policy::{ApprovalScope, ApprovalStore};

/// Max response body buffered before truncation (sandbox cap; the WHATWG spec
/// imposes no such limit).
const NET_FETCH_BODY_CAP_BYTES: usize = 10 * 1024 * 1024;
/// WHATWG fetch redirect limit.
const MAX_REDIRECTS: usize = 20;

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchMeta {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub has_body: bool,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchResponseMeta {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub truncated: bool,
}

/// WHATWG origin serialization; rejects non-http(s) schemes (→ guest TypeError).
fn origin_of(url: &url::Url) -> Result<String, String> {
    match url.scheme() {
        "http" | "https" => Ok(url.origin().ascii_serialization()),
        other => Err(format!(
            "unsupported scheme '{other}': only http and https are allowed"
        )),
    }
}

#[tauri::command]
pub async fn net_fetch(
    store: State<'_, ApprovalStore>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, String> {
    let raw = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => bytes,
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("net_fetch expects a raw binary envelope body".into());
        }
    };
    let (meta_json, payload) = crate::binary_envelope::decode_envelope(raw)?;
    let req: NetFetchMeta =
        serde_json::from_str(&meta_json).map_err(|e| format!("net_fetch meta: {e}"))?;
    let body: Option<Vec<u8>> = req.has_body.then(|| payload.to_vec());

    let mut current = url::Url::parse(&req.url).map_err(|e| format!("invalid URL: {e}"))?;
    let method = reqwest::Method::from_bytes(req.method.as_deref().unwrap_or("GET").as_bytes())
        .map_err(|e| format!("invalid method: {e}"))?;

    // Manual redirect handling so each new origin is approval-checked.
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;

    let mut redirects = 0usize;
    loop {
        // Approval gate — per origin, every hop. Propagates NeedsApproval verbatim.
        let origin = origin_of(&current)?;
        store.check(&ApprovalScope { action: "network_fetch".into(), target: origin })?;

        let mut builder = client.request(method.clone(), current.clone());
        for (k, v) in &req.headers {
            builder = builder.header(k, v);
        }
        if let Some(b) = &body {
            builder = builder.body(b.clone());
        }
        let resp = builder.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();

        if status.is_redirection() {
            if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                redirects += 1;
                if redirects > MAX_REDIRECTS {
                    return Err("too many redirects".into());
                }
                let loc = loc.to_str().map_err(|_| "invalid Location header".to_string())?;
                current = current
                    .join(loc)
                    .map_err(|e| format!("invalid redirect target: {e}"))?;
                // NOTE (2B limitation): method/body are re-sent unchanged; 301/302/303
                // POST->GET rewriting is deferred to 2C's redirect-mode handling.
                // NOTE (2B limitation): a new-origin NeedsApproval rejects the whole
                // command and withApproval replays it from scratch, so a non-idempotent
                // request (e.g. POST) to an already-approved origin that then redirects
                // to a not-yet-approved origin gets re-sent to the already-approved
                // origin on every replay attempt. Each origin is still individually
                // gated -- this is a correctness footgun, not a security hole.
                // Side-effect-safe redirect handling is deferred to 2C.
                continue;
            }
        }

        let status_text = status.canonical_reason().unwrap_or("").to_string();
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.as_str().to_string(), s.to_string())))
            .collect();
        let final_url = resp.url().to_string();

        let mut buf: Vec<u8> = Vec::new();
        let mut truncated = false;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| e.to_string())?;
            let remaining = NET_FETCH_BODY_CAP_BYTES - buf.len();
            if chunk.len() > remaining {
                buf.extend_from_slice(&chunk[..remaining]);
                truncated = true;
                break;
            }
            buf.extend_from_slice(&chunk);
        }

        let meta = NetFetchResponseMeta { status: status.as_u16(), status_text, url: final_url, headers, truncated };
        let meta_json = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
        return Ok(tauri::ipc::Response::new(crate::binary_envelope::encode_envelope(&meta_json, &buf)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval_policy::{ApprovalLifetime, ApprovalStore};

    #[test]
    fn origin_of_omits_default_port_and_keeps_custom() {
        let u = url::Url::parse("https://api.github.com/repos/x").unwrap();
        assert_eq!(origin_of(&u).unwrap(), "https://api.github.com");
        let u = url::Url::parse("https://example.com:8443/y").unwrap();
        assert_eq!(origin_of(&u).unwrap(), "https://example.com:8443");
    }

    #[test]
    fn origin_of_rejects_non_http_schemes() {
        let u = url::Url::parse("file:///etc/passwd").unwrap();
        assert!(origin_of(&u).unwrap_err().contains("unsupported scheme"));
        let u = url::Url::parse("ftp://host/x").unwrap();
        assert!(origin_of(&u).is_err());
    }

    #[test]
    fn approval_gate_needs_then_grants_for_origin() {
        let store = ApprovalStore::new();
        let scope = ApprovalScope { action: "network_fetch".into(), target: "https://api.github.com".into() };
        let err = store.check(&scope).unwrap_err();
        assert!(err.starts_with("NeedsApproval:"));
        assert!(err.ends_with(":network_fetch:https://api.github.com"));
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(store.check(&scope).is_ok());
    }

    #[test]
    fn meta_deserializes_camel_case_and_defaults() {
        let m: NetFetchMeta =
            serde_json::from_str(r#"{"url":"https://x.test/","method":"POST","headers":[],"hasBody":true}"#).unwrap();
        assert!(m.has_body);
        let m: NetFetchMeta = serde_json::from_str(r#"{"url":"https://x.test/"}"#).unwrap();
        assert!(!m.has_body);
    }

    #[test]
    fn response_meta_serializes_camel_case() {
        let meta = NetFetchResponseMeta {
            status: 200, status_text: "OK".into(), url: "https://x.test/".into(),
            headers: vec![], truncated: false,
        };
        let json = serde_json::to_string(&meta).unwrap();
        assert!(json.contains("\"statusText\""));
        assert!(!json.contains("\"body"));
    }

    #[test]
    fn request_envelope_round_trip() {
        let env = crate::binary_envelope::encode_envelope(
            r#"{"url":"https://x.test/","hasBody":true}"#, &[1, 0, 255]);
        let (meta_json, payload) = crate::binary_envelope::decode_envelope(&env).unwrap();
        let meta: NetFetchMeta = serde_json::from_str(&meta_json).unwrap();
        assert_eq!(meta.url, "https://x.test/");
        assert_eq!(payload, &[1, 0, 255]);
    }
}
