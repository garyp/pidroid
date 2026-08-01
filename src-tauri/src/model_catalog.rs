use serde::{Deserialize, Serialize};
use tauri::State;

/// Model-catalog metadata refresh for pi-coding-agent's `ModelRuntime`.
///
/// `ModelRuntime` wraps every built-in provider in `withRemoteCatalog`
/// (`@earendil-works/pi-coding-agent`), which refreshes model metadata (new
/// models, pricing, context windows) via an unauthenticated GET against
/// pi.dev, for *every* provider with a stored credential — independent of
/// which provider is "active" for chat. That makes it a fundamentally
/// different kind of request from `llm_request`'s inference calls, which are
/// gated on the currently active provider's own API host:
///
/// - not tied to `ActiveProvider` at all (catalog refresh runs for every
///   configured provider in one pass, not just the active one)
/// - carries no credential — it's a public, unauthenticated metadata read
/// - always the exact same shape: GET, one fixed host, one fixed path
///   template
///
/// Rather than teach `llm_request`'s per-provider allowlist a special case
/// for this (which was tried and reverted — see git history on this file),
/// this is its own command with its own trivial contract: JS supplies only a
/// `provider_id`; Rust constructs the full URL itself and never accepts a
/// caller-supplied URL, method, or headers. That means there is no
/// host/header allowlist to maintain here — the request shape is fixed by
/// construction, so nothing resembling `llmFetch`'s OAuth-bearer shim (which
/// attaches whichever non-Anthropic provider is "active" to *any* outbound
/// fetch — see `src/agent/llm-fetch.ts`) has a way to reach this endpoint.
/// See `docs/architecture/security.md`'s "Model Catalog Fetch" section.
const MODEL_CATALOG_BASE_URL: &str = "https://pi.dev";

/// The original JS implementation (`withRemoteCatalog` in
/// `@earendil-works/pi-coding-agent`) always sent a descriptive `User-Agent`
/// alongside `accept`. Moving this request to Rust dropped that header
/// entirely, which is a real behavior change, not just a cosmetic one: it's
/// common for edge/WAF layers in front of a service like pi.dev to reject
/// requests with no `User-Agent` at all (`reqwest` sends none by default),
/// independent of anything provider- or credential-related. Send an
/// app-identifying one so this request looks like a normal client request
/// again.
fn user_agent() -> String {
    format!(
        "PiDroid/{} ({}; {})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ModelCatalogResponse {
    /// HTTP status pi.dev returned. `withRemoteCatalog` branches on this
    /// directly (404/501 means "no catalog for this provider," any other
    /// non-2xx is a hard error, 2xx is parsed as JSON) — returned verbatim
    /// rather than collapsed into a Rust-side Ok/Err split so JS keeps that
    /// logic exactly as pi-coding-agent wrote it.
    pub status: u16,
    /// Raw response body, forwarded verbatim; empty on transport failure
    /// (transport failures are surfaced via `Err` instead).
    pub body: String,
}

#[tauri::command]
pub async fn model_catalog_fetch(
    client: State<'_, reqwest::Client>,
    provider_id: String,
) -> Result<ModelCatalogResponse, String> {
    let mut url = url::Url::parse(MODEL_CATALOG_BASE_URL).expect("static base URL is valid");
    url.path_segments_mut()
        .map_err(|()| "model catalog base URL cannot be a base".to_string())?
        .extend(["api", "models", "providers", &provider_id]);

    let response = client
        .get(url)
        .header("accept", "application/json")
        .header("user-agent", user_agent())
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let body = response.text().await.map_err(|e| e.to_string())?;
    Ok(ModelCatalogResponse { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog_url(provider_id: &str) -> String {
        let mut url = url::Url::parse(MODEL_CATALOG_BASE_URL).unwrap();
        url.path_segments_mut()
            .unwrap()
            .extend(["api", "models", "providers", provider_id]);
        url.to_string()
    }

    #[test]
    fn builds_the_expected_url_for_a_plain_provider_id() {
        assert_eq!(
            catalog_url("anthropic"),
            "https://pi.dev/api/models/providers/anthropic"
        );
    }

    #[test]
    fn percent_encodes_a_provider_id_with_special_characters() {
        // Rust owns URL construction entirely, so even an adversarial
        // provider id can only ever land inside this one path segment —
        // there is no way for it to smuggle in a different host or path.
        assert_eq!(
            catalog_url("weird/../id"),
            "https://pi.dev/api/models/providers/weird%2F..%2Fid"
        );
    }

    #[test]
    fn user_agent_identifies_the_app_and_is_never_empty() {
        let ua = user_agent();
        assert!(ua.starts_with("PiDroid/"));
        assert!(!ua.is_empty());
    }
}
