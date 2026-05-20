/// OAuth helper commands: open an IdP URL in the system browser and exchange
/// an authorization code for tokens at the token endpoint.
///
/// ## Why system browser (not a Tauri WebView)?
///
/// RFC 8252 (OAuth 2.0 for Native Apps) §8.12 recommends the system browser
/// for mobile OAuth flows:
/// - The system browser shares the user's existing session cookies, so Google
///   can skip re-authentication for already-signed-in users.
/// - An embedded WebView inside our app would be subject to our app's CSP
///   (`connect-src 'none'`), which blocks JS-initiated network requests.
/// - Users can inspect the URL bar in the system browser, reducing phishing risk.
///
/// On Android, `oauth_open_url` fires `Intent.ACTION_VIEW` via
/// `tauri-plugin-opener`, which opens Chrome (or the user's default browser).
/// After auth, the IdP redirects to `pidroid://oauth-callback?code=...`, which
/// Android routes back to our app via the `<intent-filter>` registered in
/// AndroidManifest.xml.
///
/// ## Token exchange
///
/// The JS renderer cannot make direct HTTP requests (CSP `connect-src 'none'`),
/// so the token exchange also goes through Tauri. `oauth_token_exchange`
/// is restricted to `https://oauth2.googleapis.com/token` only — no other
/// token endpoint is accepted. This keeps the Rust security boundary tight.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

/// The only token endpoint we will POST to. Hard-coded to prevent the JS
/// side from redirecting the exchange to an attacker-controlled endpoint.
const ALLOWED_TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";

// ── oauth_open_url ────────────────────────────────────────────────────────────

/// Open `url` in the system browser.
///
/// Only URLs with the `https:` scheme are accepted — reject anything else to
/// prevent the JS side from using this command to open arbitrary URIs.
#[tauri::command]
pub async fn oauth_open_url(app: AppHandle, url: String) -> Result<(), String> {
    // Validate scheme before delegating to the opener plugin.
    let parsed = url::Url::parse(&url).map_err(|e| format!("oauth_open_url: invalid URL: {e}"))?;
    if parsed.scheme() != "https" {
        return Err(format!(
            "oauth_open_url: only https:// URLs are allowed, got '{}'",
            parsed.scheme()
        ));
    }
    app.opener()
        .open_url(&url, None::<&str>)
        .map_err(|e| format!("oauth_open_url: opener failed: {e}"))
}

// ── oauth_token_exchange ──────────────────────────────────────────────────────

/// Parameters for the Authorization Code + PKCE token exchange.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TokenExchangeRequest {
    /// Must equal `ALLOWED_TOKEN_ENDPOINT`; rejected otherwise.
    pub token_url: String,
    pub client_id: String,
    pub code: String,
    pub redirect_uri: String,
    pub code_verifier: String,
}

/// Partial token response shape. Fields not used by the Rust layer are left
/// for the JS side to parse via serde_json::Value passthrough.
#[derive(Serialize, Deserialize, Debug)]
pub struct TokenExchangeResponse {
    pub access_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    pub expires_in: u64,
    pub token_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
}

/// Exchange an authorization code for tokens at the Google token endpoint.
///
/// Enforces:
/// - `token_url` must equal `ALLOWED_TOKEN_ENDPOINT` (hard-coded allowlist).
/// - Request uses `grant_type=authorization_code` with PKCE `code_verifier`.
/// - Response must contain `access_token` and `expires_in`.
///
/// Returns the full token response so the JS layer can extract id_token for
/// identity decoding and persist tokens to Stronghold.
#[tauri::command]
pub async fn oauth_token_exchange(req: TokenExchangeRequest) -> Result<TokenExchangeResponse, String> {
    // Hard-code the allowlist: only the Google token endpoint is permitted.
    if req.token_url != ALLOWED_TOKEN_ENDPOINT {
        return Err(format!(
            "oauth_token_exchange: token_url '{}' is not in the allowlist. \
             Only '{}' is accepted.",
            req.token_url, ALLOWED_TOKEN_ENDPOINT
        ));
    }

    // Validate that code and code_verifier are non-empty before sending.
    if req.code.is_empty() {
        return Err("oauth_token_exchange: authorization code is empty".to_string());
    }
    if req.code_verifier.is_empty() {
        return Err("oauth_token_exchange: code_verifier is empty".to_string());
    }

    let client = Client::new();
    let response = client
        .post(&req.token_url)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", &req.client_id),
            ("code", &req.code),
            ("redirect_uri", &req.redirect_uri),
            ("code_verifier", &req.code_verifier),
        ])
        .send()
        .await
        .map_err(|e| format!("oauth_token_exchange: network error: {e}"))?;

    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("oauth_token_exchange: failed to read response body: {e}"))?;

    if !status.is_success() {
        return Err(format!(
            "oauth_token_exchange: token endpoint returned {status}: {body}"
        ));
    }

    // Parse response into our typed struct — fail fast on unexpected shape.
    serde_json::from_str::<TokenExchangeResponse>(&body).map_err(|e| {
        format!(
            "oauth_token_exchange: failed to parse token response: {e}. Body: {body}"
        )
    })
}
