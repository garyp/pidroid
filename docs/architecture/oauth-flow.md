# OAuth 2.0 Flow

How PiDroid authenticates users with identity providers for LLM API access. Read this before modifying any file in `src/oauth/` or `src-tauri/src/oauth_window.rs`.

**Related docs:** `docs/architecture/security.md` (token storage, CSP constraint), `docs/architecture/foreground-service.md` (bearer injection in the service WebView path).

---

## Overview

PiDroid uses the OAuth 2.0 Authorization Code + PKCE flow (RFC 7636 + RFC 8252) to obtain tokens for LLM providers. The flow is generic: a provider registry drives configuration and the same callback handler, token exchange, and refresh logic work for all registered providers. Adding a new provider requires only a new entry in the registry and a new line in the Rust token-endpoint allowlist.

Currently only Google (Gemini API via `Authorization: Bearer`) is registered. Anthropic OAuth is flagged as unverified — see the bottom of this document.

---

## Key Components

| File | Role |
|------|------|
| `src/oauth/registry.ts` | Provider configs: authorize URL, token URL, scopes, client ID env var, `extraAuthorizeParams` |
| `src/oauth/pkce.ts` | PKCE primitives: `generateCodeVerifier`, `computeCodeChallenge`, `generateStateToken` |
| `src/oauth/flow.ts` | In-flight state map: `registerInFlightState`, `consumeInFlightState` |
| `src/oauth/google.ts` | `buildAuthorizeUrl` — builds the authorization URL for a named provider |
| `src/oauth/callback-handler.ts` | Handles `pidroid://oauth-callback` deep-link: CSRF check → token exchange → Stronghold write |
| `src/oauth/refresh.ts` | `ensureFreshToken` — proactive refresh + rotation dedup |
| `src-tauri/src/oauth_window.rs` | Tauri commands: `oauth_open_url`, `oauth_token_exchange`, `oauth_token_refresh` |

---

## Flow Walkthrough

```
User taps "Sign in with Google"
  │
  ▼
buildAuthorizeUrl("google")                 [google.ts → registry.ts]
  ├── generateCodeVerifier()               96-char random string (RFC 7636)
  ├── generateStateToken()                 32-byte random state (CSRF token)
  ├── computeCodeChallenge(verifier)       BASE64URL(SHA-256(verifier))
  ├── registerInFlightState(id, cv, state) stored in inFlightMap (in-memory)
  └── returns https://accounts.google.com/o/oauth2/v2/auth?...
        &code_challenge=...&state=...&redirect_uri=pidroid://oauth-callback

App.tsx calls oauth_open_url(authorizeUrl) [Tauri command]
  └── fires Intent.ACTION_VIEW → system browser (Chrome)

User signs in; Google redirects to pidroid://oauth-callback?code=...&state=...

Android deep-link intent → App.tsx deep-link handler
  └── calls handleOAuthCallback(uri)       [callback-handler.ts]
        ├── extracting code, state from URI
        ├── consumeInFlightState(state)     verifies CSRF, retrieves providerId + codeVerifier
        ├── oauth_token_exchange(...)       Tauri command (bypasses CSP)
        │     └── validates tokenUrl ∈ ALLOWED_TOKEN_ENDPOINTS (Rust allowlist)
        ├── writes access_token, refresh_token, expiresAt to Stronghold
        ├── decodes id_token (OIDC JWT, no signature verification — trusted delivery channel)
        ├── writes email, displayName to Stronghold
        └── returns providerId

App.tsx
  ├── calls llm_set_active_provider(providerId)   [Rust, sets ActiveProvider state]
  └── calls client.setActiveProvider(providerId)  [Pi RPC, worker side]
```

---

## PKCE Generation

`generateCodeVerifier()` produces a 96-character string using `crypto.getRandomValues`, drawn from the RFC 3986 unreserved character set. Length 96 is well within the RFC 7636 §4.1 range of 43–128.

`generateStateToken()` produces a separate 32-byte random token encoded as base64url. The state token is intentionally independent of the code verifier — some IdPs (noted in a comment in `pkce.ts`) reject flows where `state === verifier`.

---

## CSRF Protection

`inFlightMap` in `flow.ts` is keyed by provider id and stores `{ codeVerifier, stateToken, providerId }`. When a callback arrives, `consumeInFlightState` scans all in-flight entries for a matching `stateToken`. On a CSRF mismatch it clears all in-flight entries (single-use contract: a mismatched callback invalidates all pending flows). The map is in-memory only; an app restart invalidates any in-progress flow.

---

## Token Storage and Bearer Injection

All tokens live in Stronghold, never in OPFS or localStorage. The credential keys follow the pattern `oauth:{providerId}:{field}` (defined in `src/oauth/types.ts`).

At inference time, `ensureFreshToken(providerId)` is called from `src/stubs/llm-fetch.ts` before constructing the LLM request. It reads the stored token, checks if it expires within 60 seconds, and returns the current access token or triggers a refresh. The access token is injected as `Authorization: Bearer <token>` by llm-fetch.

---

## Refresh-Token Rotation Race

On providers that rotate refresh tokens on each use (Google does), two concurrent `ensureFreshToken` calls during the same 60-second refresh window would each start a token-endpoint request. The first response would invalidate the refresh token consumed by the second, leaving Stronghold with a revoked token.

`inFlightRefreshes` in `refresh.ts` is a `Map<string, Promise<string>>` keyed by provider id. When a refresh is already in flight for a provider, subsequent callers await the same Promise rather than starting a second request. The entry is deleted when the Promise settles, so the next call after a completed refresh starts fresh.

---

## `extraAuthorizeParams`

The `OAuthProviderConfig` type includes `extraAuthorizeParams?: Record<string, string>` for provider-specific authorize-URL parameters. Google uses:
- `prompt: "select_account"` — forces the account chooser so switching accounts works.
- `access_type: "offline"` — requests a refresh token.

These are merged into the `URLSearchParams` in `buildAuthorizeUrlForConfig`.

---

## Adding a New Provider

1. Add a provider config object to `OAUTH_PROVIDERS` in `src/oauth/registry.ts`. Set `id`, `displayName`, `authorizeUrl`, `tokenUrl`, `scopes`, `clientIdEnvVar`, `redirectUri`, and any `extraAuthorizeParams`.
2. Add the provider's `tokenUrl` to `ALLOWED_TOKEN_ENDPOINTS` in `src-tauri/src/oauth_window.rs`. Without this the Rust command rejects the token exchange request.
3. Expose the client ID as a Vite env variable (`VITE_<NAME>_OAUTH_CLIENT_ID`) and document it.

No flow code changes are needed — `callback-handler.ts`, `refresh.ts`, and App.tsx all use the registry to look up configs by id.

---

## The Unverified Anthropic Claim

`src/oauth/google.ts` includes a comment noting that Anthropic's OAuth endpoint was revoked for third-party apps in March 2026. This claim is documented in the source but has not been independently verified. It explains why only Google OAuth is implemented at present. Before adding an Anthropic provider entry, verify the current state of their OAuth programme.

---

## CSP and Why Token Exchange Goes Through Rust

PiDroid's Content Security Policy sets `connect-src 'self'`, which blocks `fetch()` and `XMLHttpRequest` calls to external origins from the JS renderer (same-origin only). This means the token exchange and refresh calls cannot go directly from the WebView to the IdP's token endpoint (an external origin). Both `oauth_token_exchange` and `oauth_token_refresh` are Tauri commands that run in Rust (using `reqwest`) and validate the `tokenUrl` against the hardcoded allowlist before making any outbound connection. This prevents the JS layer from redirecting a token exchange to an attacker-controlled endpoint even if the renderer is compromised.
