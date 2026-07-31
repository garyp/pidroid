use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

// -----------------------------------------------------------------------------
// Allowlist
// -----------------------------------------------------------------------------

fn provider_hosts(provider: &str) -> &'static [&'static str] {
    match provider {
        "anthropic" => &["api.anthropic.com"],
        "openai" => &["api.openai.com"],
        "google" => &["generativelanguage.googleapis.com"],
        "mistral" => &["api.mistral.ai"],
        "groq" => &["api.groq.com"],
        "openrouter" => &["openrouter.ai"],
        "deepseek" => &["api.deepseek.com"],
        _ => &[],
    }
}

/// pi-coding-agent's `ModelRuntime` wraps every built-in provider in
/// `withRemoteCatalog`, which refreshes model metadata (new models, pricing,
/// context windows) via an unauthenticated GET against pi.dev — independent
/// of which provider is "active" for chat (that's a per-session inference
/// concept; catalog refresh runs for every provider with a stored
/// credential). This host is therefore allowed regardless of
/// `ActiveProvider`, but only for that exact shape: GET, `/api/models/`
/// prefix. See `docs/architecture/security.md`'s "LLM Request Allowlist"
/// section.
const MODEL_CATALOG_HOST: &str = "pi.dev";
const MODEL_CATALOG_PATH_PREFIX: &str = "/api/models/";

/// Headers safe to forward to the model-catalog host. `llmFetch`'s
/// OAuth-bearer shim (see `src/agent/llm-fetch.ts`) attaches whichever
/// non-Anthropic provider is currently "active" to *every* outbound fetch,
/// not just ones targeting that provider's own host — so a catalog refresh
/// running while e.g. Google OAuth is active would otherwise carry a live
/// Google bearer token to pi.dev. Only forward the handful of headers the
/// catalog fetch actually sends; drop everything else, in particular any
/// `authorization`/`cookie`.
fn is_safe_catalog_header(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "accept" | "user-agent")
}

fn is_model_catalog_request(host: &str, method: &str, path: &str) -> bool {
    host == MODEL_CATALOG_HOST
        && method.eq_ignore_ascii_case("GET")
        && path.starts_with(MODEL_CATALOG_PATH_PREFIX)
}

// -----------------------------------------------------------------------------
// Active provider state
// -----------------------------------------------------------------------------

#[derive(Clone, Default)]
pub struct ActiveProvider(Arc<Mutex<Option<String>>>);

impl ActiveProvider {
    pub fn set(&self, p: Option<String>) {
        *self.0.lock() = p;
    }
    pub fn get(&self) -> Option<String> {
        self.0.lock().clone()
    }
}

#[tauri::command]
pub fn llm_set_active_provider(state: State<ActiveProvider>, provider: Option<String>) {
    state.set(provider);
}

// -----------------------------------------------------------------------------
// Streaming request
// -----------------------------------------------------------------------------

#[derive(Deserialize, Debug)]
pub struct LlmRequest {
    pub url: String,
    pub method: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LlmStreamEvent {
    Headers {
        status: u16,
        headers: HashMap<String, String>,
    },
    Chunk {
        data: Vec<u8>,
    },
    End,
    Error {
        message: String,
    },
}

#[tauri::command]
pub async fn llm_request(
    _app: AppHandle,
    active: State<'_, ActiveProvider>,
    req: LlmRequest,
    on_event: Channel<LlmStreamEvent>,
) -> Result<(), String> {
    let parsed_url = url::Url::parse(&req.url).map_err(|e| format!("invalid URL: {e}"))?;
    let host = parsed_url.host_str().ok_or("URL has no host")?.to_string();

    let is_model_catalog_request = is_model_catalog_request(&host, &req.method, parsed_url.path());

    if !is_model_catalog_request {
        let provider = active
            .get()
            .ok_or_else(|| "no active provider set".to_string())?;
        if !provider_hosts(&provider).contains(&host.as_str()) {
            return Err(format!(
                "host '{host}' not in allowlist for provider '{provider}'"
            ));
        }
    }

    let client = reqwest::Client::new();
    let method = reqwest::Method::from_bytes(req.method.as_bytes())
        .map_err(|e| format!("invalid method: {e}"))?;
    let mut builder = client.request(method, &req.url);
    for (k, v) in req.headers.iter() {
        if is_model_catalog_request && !is_safe_catalog_header(k) {
            continue;
        }
        builder = builder.header(k, v);
    }
    if !is_model_catalog_request {
        if let Some(body) = req.body {
            builder = builder.body(body);
        }
    }

    let resp = builder.send().await.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let headers: HashMap<String, String> = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.as_str().to_string(), s.to_string())))
        .collect();
    on_event
        .send(LlmStreamEvent::Headers { status, headers })
        .map_err(|e| e.to_string())?;

    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) => {
                on_event
                    .send(LlmStreamEvent::Chunk { data: bytes.to_vec() })
                    .map_err(|e| e.to_string())?;
            }
            Err(e) => {
                on_event
                    .send(LlmStreamEvent::Error { message: e.to_string() })
                    .ok();
                return Err(e.to_string());
            }
        }
    }
    on_event.send(LlmStreamEvent::End).ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_host_allowed() {
        assert!(provider_hosts("anthropic").contains(&"api.anthropic.com"));
    }
    #[test]
    fn unknown_provider_has_no_hosts() {
        assert!(provider_hosts("evil-llm").is_empty());
    }
    #[test]
    fn active_provider_round_trip() {
        let p = ActiveProvider::default();
        assert!(p.get().is_none());
        p.set(Some("anthropic".into()));
        assert_eq!(p.get().as_deref(), Some("anthropic"));
        p.set(None);
        assert!(p.get().is_none());
    }

    #[test]
    fn model_catalog_get_is_recognized() {
        assert!(is_model_catalog_request(
            "pi.dev",
            "GET",
            "/api/models/providers/anthropic"
        ));
    }

    #[test]
    fn model_catalog_wrong_host_is_rejected() {
        assert!(!is_model_catalog_request(
            "evil.example.com",
            "GET",
            "/api/models/providers/anthropic"
        ));
    }

    #[test]
    fn model_catalog_wrong_method_is_rejected() {
        assert!(!is_model_catalog_request(
            "pi.dev",
            "POST",
            "/api/models/providers/anthropic"
        ));
    }

    #[test]
    fn model_catalog_wrong_path_is_rejected() {
        assert!(!is_model_catalog_request("pi.dev", "GET", "/other/path"));
    }

    #[test]
    fn safe_catalog_headers_allow_only_accept_and_user_agent() {
        assert!(is_safe_catalog_header("Accept"));
        assert!(is_safe_catalog_header("user-agent"));
        assert!(!is_safe_catalog_header("authorization"));
        assert!(!is_safe_catalog_header("Cookie"));
        assert!(!is_safe_catalog_header("x-api-key"));
    }
}
