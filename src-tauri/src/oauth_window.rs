/// OAuth helper commands: open an IdP URL in the system browser, exchange an
/// authorization code for tokens, and refresh an access token using a
/// refresh token.
///
/// ## Why system browser (not a Tauri WebView)?
///
/// RFC 8252 (OAuth 2.0 for Native Apps) §8.12 recommends the system browser
/// for mobile OAuth flows:
/// - The system browser shares the user's existing session cookies, so the IdP
///   can skip re-authentication for already-signed-in users.
/// - An embedded WebView inside our app would be subject to our app's CSP
///   (`connect-src 'self'`), which blocks JS-initiated requests to external origins.
/// - Users can inspect the URL bar in the system browser, reducing phishing risk.
///
/// On Android, `oauth_open_url` fires `Intent.ACTION_VIEW` via
/// `tauri-plugin-opener`, which opens Chrome (or the user's default browser).
/// After auth, the IdP redirects to `pidroid://oauth-callback?code=...`, which
/// Android routes back to our app via the `<intent-filter>` registered in
/// AndroidManifest.xml.
///
/// ## Token exchange and refresh
///
/// The JS renderer cannot make direct HTTP requests to external origins (CSP
/// `connect-src 'self'` — only same-origin allowed),
/// so all token operations go through Tauri. `oauth_token_exchange` and
/// `oauth_token_refresh` are each restricted to the set of token endpoints
/// in `ALLOWED_TOKEN_ENDPOINTS` — no other endpoint is accepted. This keeps
/// the Rust security boundary tight while remaining provider-agnostic.
///
/// ## Adding a new provider
///
/// Add its token endpoint URL to `ALLOWED_TOKEN_ENDPOINTS` below.
/// No other Rust changes are needed — the JS registry drives everything else.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

/// Allowlist of OAuth 2.0 token endpoints this app may POST to.
///
/// Security invariant: the JS side passes a `token_url` string; if it is not
/// in this list the command returns an error. This prevents the JS layer from
/// redirecting a token exchange to an attacker-controlled endpoint.
///
/// When adding a new provider, add its token URL here.
const ALLOWED_TOKEN_ENDPOINTS: &[&str] = &[
    "https://oauth2.googleapis.com/token",
    "https://platform.claude.com/v1/oauth/token",
    // Future: "https://github.com/login/oauth/access_token",
    //         "https://auth.mistral.ai/oauth/token",
];

fn is_allowed_token_endpoint(url: &str) -> bool {
    ALLOWED_TOKEN_ENDPOINTS.contains(&url)
}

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
    /// Must be in `ALLOWED_TOKEN_ENDPOINTS`; rejected otherwise.
    pub token_url: String,
    pub client_id: String,
    pub code: String,
    pub redirect_uri: String,
    pub code_verifier: String,
    /// OAuth `state` param. Anthropic's token endpoint requires it echoed
    /// back in the POST body (see `exchangeAuthorizationCode` in
    /// `@earendil-works/pi-coding-agent`'s Anthropic auth module); Google's
    /// exchange never sends it. Must stay `Option` — a required field here
    /// would break deserialization of Google's request shape.
    #[serde(default)]
    pub state: Option<String>,
}

/// Partial token response shape. Fields not consumed by the Rust layer are
/// passed through to the JS side via serde passthrough.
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

/// Build the `application/x-www-form-urlencoded` params for the token
/// exchange POST. Pulled out as a pure helper (no network I/O) so the
/// conditional `state` inclusion can be unit-tested without a live HTTP
/// server.
///
/// `state` is included only when `req.state` is `Some` — Anthropic's token
/// endpoint requires it echoed back; Google's exchange never sends it, and
/// omitting an unrecognized param is safer than sending an empty one.
fn build_exchange_form(req: &TokenExchangeRequest) -> Vec<(&'static str, String)> {
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("client_id", req.client_id.clone()),
        ("code", req.code.clone()),
        ("redirect_uri", req.redirect_uri.clone()),
        ("code_verifier", req.code_verifier.clone()),
    ];
    if let Some(state) = &req.state {
        form.push(("state", state.clone()));
    }
    form
}

/// Exchange an authorization code for tokens at the provider's token endpoint.
///
/// Enforces:
/// - `token_url` must be in `ALLOWED_TOKEN_ENDPOINTS`.
/// - Request uses `grant_type=authorization_code` with PKCE `code_verifier`.
/// - Response must contain `access_token` and `expires_in`.
///
/// Returns the full token response so the JS layer can extract id_token for
/// identity decoding and persist tokens to Stronghold.
#[tauri::command]
pub async fn oauth_token_exchange(
    client: tauri::State<'_, Client>,
    req: TokenExchangeRequest,
) -> Result<TokenExchangeResponse, String> {
    if !is_allowed_token_endpoint(&req.token_url) {
        return Err(format!(
            "oauth_token_exchange: token_url '{}' is not in the allowlist. \
             Allowed endpoints: {:?}",
            req.token_url, ALLOWED_TOKEN_ENDPOINTS
        ));
    }

    if req.code.is_empty() {
        return Err("oauth_token_exchange: authorization code is empty".to_string());
    }
    if req.code_verifier.is_empty() {
        return Err("oauth_token_exchange: code_verifier is empty".to_string());
    }

    let response = client
        .post(&req.token_url)
        .form(&build_exchange_form(&req))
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

    serde_json::from_str::<TokenExchangeResponse>(&body).map_err(|e| {
        format!(
            "oauth_token_exchange: failed to parse token response: {e}. Body: {body}"
        )
    })
}

// ── oauth_token_refresh ───────────────────────────────────────────────────────

/// Parameters for a refresh-token grant.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TokenRefreshRequest {
    /// Must be in `ALLOWED_TOKEN_ENDPOINTS`; rejected otherwise.
    pub token_url: String,
    pub client_id: String,
    pub refresh_token: String,
}

/// Token refresh response shape (same fields as exchange response, id_token
/// is typically absent on refresh but included for completeness).
#[derive(Serialize, Deserialize, Debug)]
pub struct TokenRefreshResponse {
    pub access_token: String,
    /// New refresh token if the provider rotates them on use; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    pub expires_in: u64,
    pub token_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// Refresh an access token using a refresh token.
///
/// Enforces:
/// - `token_url` must be in `ALLOWED_TOKEN_ENDPOINTS`.
/// - Uses `grant_type=refresh_token`.
///
/// Returns the full refresh response so the JS layer can update Stronghold.
/// On a 4xx response the error string includes the HTTP status code so the
/// JS layer can detect revoked tokens.
#[tauri::command]
pub async fn oauth_token_refresh(
    client: tauri::State<'_, Client>,
    req: TokenRefreshRequest,
) -> Result<TokenRefreshResponse, String> {
    if !is_allowed_token_endpoint(&req.token_url) {
        return Err(format!(
            "oauth_token_refresh: token_url '{}' is not in the allowlist. \
             Allowed endpoints: {:?}",
            req.token_url, ALLOWED_TOKEN_ENDPOINTS
        ));
    }

    if req.refresh_token.is_empty() {
        return Err("oauth_token_refresh: refresh_token is empty".to_string());
    }

    let response = client
        .post(&req.token_url)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", &req.client_id),
            ("refresh_token", &req.refresh_token),
        ])
        .send()
        .await
        .map_err(|e| format!("oauth_token_refresh: network error: {e}"))?;

    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("oauth_token_refresh: failed to read response body: {e}"))?;

    if !status.is_success() {
        // Include the HTTP status code in the error message so the JS layer
        // can detect 4xx (revoked/expired refresh token) vs 5xx (server error).
        return Err(format!(
            "oauth_token_refresh: token endpoint returned {status}: {body}"
        ));
    }

    serde_json::from_str::<TokenRefreshResponse>(&body).map_err(|e| {
        format!(
            "oauth_token_refresh: failed to parse token refresh response: {e}. Body: {body}"
        )
    })
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_token_endpoint_is_allowed() {
        assert!(is_allowed_token_endpoint("https://oauth2.googleapis.com/token"));
    }

    #[test]
    fn anthropic_token_endpoint_is_allowed() {
        assert!(is_allowed_token_endpoint("https://platform.claude.com/v1/oauth/token"));
        assert!(!is_allowed_token_endpoint("https://evil.example.com/token"));
    }

    #[test]
    fn arbitrary_endpoint_is_rejected() {
        assert!(!is_allowed_token_endpoint("https://evil.example.com/token"));
    }

    #[test]
    fn http_endpoint_is_rejected() {
        assert!(!is_allowed_token_endpoint("http://oauth2.googleapis.com/token"));
    }

    #[test]
    fn empty_endpoint_is_rejected() {
        assert!(!is_allowed_token_endpoint(""));
    }

    fn base_exchange_request(state: Option<String>) -> TokenExchangeRequest {
        TokenExchangeRequest {
            token_url: "https://platform.claude.com/v1/oauth/token".to_string(),
            client_id: "client-123".to_string(),
            code: "auth-code".to_string(),
            redirect_uri: "pidroid://oauth-callback".to_string(),
            code_verifier: "verifier".to_string(),
            state,
        }
    }

    #[test]
    fn exchange_form_includes_state_when_present() {
        let req = base_exchange_request(Some("csrf-token-abc".to_string()));
        let form = build_exchange_form(&req);
        assert!(
            form.contains(&("state", "csrf-token-abc".to_string())),
            "expected form to include state, got: {form:?}"
        );
    }

    #[test]
    fn exchange_form_omits_state_when_none() {
        let req = base_exchange_request(None);
        let form = build_exchange_form(&req);
        assert!(
            !form.iter().any(|(k, _)| *k == "state"),
            "expected form to omit state, got: {form:?}"
        );
    }

    #[test]
    fn exchange_form_google_shaped_request_still_deserializes_and_omits_state() {
        // Simulates Google's request shape (no `state` field sent over the wire).
        let json = serde_json::json!({
            "tokenUrl": "https://oauth2.googleapis.com/token",
            "clientId": "google-client",
            "code": "google-code",
            "redirectUri": "pidroid://oauth-callback",
            "codeVerifier": "google-verifier",
        });
        let req: TokenExchangeRequest = serde_json::from_value(json).expect("Google-shaped request should deserialize");
        assert_eq!(req.state, None);
        let form = build_exchange_form(&req);
        assert!(!form.iter().any(|(k, _)| *k == "state"));
    }
}
