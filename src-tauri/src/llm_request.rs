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

/// All LLM inference requests go through here, gated on the host of the
/// request matching the *active* provider's own allowlisted API host — see
/// `docs/architecture/security.md`'s "LLM Request Allowlist" section. This
/// command does exactly one job; the model-catalog refresh (a
/// provider-independent, unauthenticated pi.dev fetch) is a deliberately
/// separate command — `model_catalog::model_catalog_fetch` — rather than a
/// special case here. See that module's doc comment for why.
#[tauri::command]
pub async fn llm_request(
    _app: AppHandle,
    client: State<'_, reqwest::Client>,
    active: State<'_, ActiveProvider>,
    req: LlmRequest,
    on_event: Channel<LlmStreamEvent>,
) -> Result<(), String> {
    let provider = active
        .get()
        .ok_or_else(|| "no active provider set".to_string())?;
    let host = url::Url::parse(&req.url)
        .map_err(|e| format!("invalid URL: {e}"))?
        .host_str()
        .ok_or("URL has no host")?
        .to_string();
    if !provider_hosts(&provider).contains(&host.as_str()) {
        return Err(format!(
            "host '{host}' not in allowlist for provider '{provider}'"
        ));
    }

    let method = reqwest::Method::from_bytes(req.method.as_bytes())
        .map_err(|e| format!("invalid method: {e}"))?;
    let mut builder = client.request(method, &req.url);
    for (k, v) in req.headers.iter() {
        builder = builder.header(k, v);
    }
    if let Some(body) = req.body {
        builder = builder.body(body);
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
}
