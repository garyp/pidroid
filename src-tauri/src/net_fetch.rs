use base64::Engine as _;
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
pub struct NetFetchRequest {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body_text: Option<String>,
    #[serde(default)]
    pub body_base64: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchResponse {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body_base64: String,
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

/// Decode the request body from whichever of the mutually-exclusive fields is set.
fn resolve_body(req: &NetFetchRequest) -> Result<Option<Vec<u8>>, String> {
    match (&req.body_text, &req.body_base64) {
        (Some(t), None) => Ok(Some(t.clone().into_bytes())),
        (None, Some(b)) => Ok(Some(
            base64::engine::general_purpose::STANDARD
                .decode(b)
                .map_err(|e| format!("invalid base64 body: {e}"))?,
        )),
        (None, None) => Ok(None),
        (Some(_), Some(_)) => Err("body_text and body_base64 are mutually exclusive".into()),
    }
}

#[tauri::command]
pub async fn net_fetch(
    store: State<'_, ApprovalStore>,
    req: NetFetchRequest,
) -> Result<NetFetchResponse, String> {
    let mut current = url::Url::parse(&req.url).map_err(|e| format!("invalid URL: {e}"))?;
    let method = reqwest::Method::from_bytes(req.method.as_deref().unwrap_or("GET").as_bytes())
        .map_err(|e| format!("invalid method: {e}"))?;
    let body = resolve_body(&req)?;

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

        return Ok(NetFetchResponse {
            status: status.as_u16(),
            status_text,
            url: final_url,
            headers,
            body_base64: base64::engine::general_purpose::STANDARD.encode(&buf),
            truncated,
        });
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
    fn request_body_fields_are_mutually_exclusive() {
        let req = NetFetchRequest {
            url: "https://x.test/".into(),
            method: None,
            headers: vec![],
            body_text: Some("a".into()),
            body_base64: Some("YQ==".into()),
        };
        assert!(resolve_body(&req).unwrap_err().contains("mutually exclusive"));
    }

    #[test]
    fn request_deserializes_camel_case_wire_fields() {
        let req: NetFetchRequest = serde_json::from_str(
            r#"{"url":"https://x.test/","method":"POST","headers":[],"bodyText":"a"}"#,
        )
        .unwrap();
        assert_eq!(req.body_text, Some("a".to_string()));
        assert_eq!(req.body_base64, None);

        let req: NetFetchRequest = serde_json::from_str(
            r#"{"url":"https://x.test/","method":"POST","headers":[],"bodyBase64":"YQ=="}"#,
        )
        .unwrap();
        assert_eq!(req.body_base64, Some("YQ==".to_string()));
        assert_eq!(req.body_text, None);
    }

    #[test]
    fn response_serializes_camel_case_wire_fields() {
        let resp = NetFetchResponse {
            status: 200,
            status_text: "OK".into(),
            url: "https://x.test/".into(),
            headers: vec![],
            body_base64: "YQ==".into(),
            truncated: false,
        };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("\"statusText\""));
        assert!(json.contains("\"bodyBase64\""));
        assert!(!json.contains("\"status_text\""));
        assert!(!json.contains("\"body_base64\""));
    }
}
