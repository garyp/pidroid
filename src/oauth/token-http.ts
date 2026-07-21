/**
 * Rust-routed token HTTP for the Anthropic OAuth flow.
 *
 * Tauri's CSP blocks direct cross-origin fetch/XHR from the worker/renderer
 * (`connect-src 'self'`), so the actual POST to Anthropic's token endpoint
 * (`ANTHROPIC_TOKEN_URL`, allowlisted in `src-tauri/src/oauth_window.rs`'s
 * `ALLOWED_TOKEN_ENDPOINTS` — see that file's `anthropic_token_endpoint_is_allowed`
 * test) goes through the existing generic `oauth_token_exchange`/
 * `oauth_token_refresh` Tauri commands — the same ones
 * `src/oauth/callback-handler.ts` already uses for the Google flow. No new
 * Rust surface was needed for this module.
 *
 * These two functions satisfy `CreateAnthropicOAuthConfigDeps`'
 * `exchange`/`refresh` signatures (`src/oauth/anthropic-flow.ts`) so
 * `src/agent/worker.ts` can inject them into `createAnthropicOAuthConfig(...)`
 * at `ModelRuntime.registerProvider("anthropic", { oauth })` init time.
 */

import { invoke } from "@tauri-apps/api/core";
import { ANTHROPIC_CLIENT_ID, ANTHROPIC_TOKEN_URL } from "./anthropic-flow";
import type { AnthropicExchangeResult, AnthropicRefreshResult } from "./anthropic-flow";

/** Wire shape returned by the Rust `oauth_token_exchange` command (`TokenExchangeResponse` in `src-tauri/src/oauth_window.rs`). */
interface TokenExchangeResponse {
  access_token: string;
  refresh_token?: string;
  expires_in: number;
  token_type: string;
  scope?: string;
  id_token?: string;
}

/** Wire shape returned by the Rust `oauth_token_refresh` command (`TokenRefreshResponse` in `src-tauri/src/oauth_window.rs`). */
interface TokenRefreshResponse {
  access_token: string;
  refresh_token?: string;
  expires_in: number;
  token_type: string;
  scope?: string;
}

/**
 * Exchange an Anthropic OAuth authorization code for tokens, routed through
 * Rust's `oauth_token_exchange` (which checks `ANTHROPIC_TOKEN_URL` against
 * its allowlist before POSTing).
 *
 * `state` is included in the request even though Rust's current
 * `TokenExchangeRequest` struct doesn't declare (and therefore doesn't
 * forward) a `state` field — it's harmlessly dropped by serde's
 * default-ignore-unknown-fields behavior. It's sent because pi's own
 * (Node-only, unusable here) Anthropic exchange sends `state` alongside the
 * other grant params — see
 * `node_modules/@earendil-works/pi-ai/dist/auth/oauth/anthropic.js`'s
 * `exchangeAuthorizationCode`. CSRF validation of `state` itself already
 * happened client-side in `anthropic-flow.ts`'s `login`, before this
 * function is ever called.
 *
 * Fails fast if the response has no refresh token: Anthropic's OAuth app
 * always issues one for the `authorization_code` grant, and
 * `ModelRuntime.getAuth`'s auto-refresh entirely depends on one being
 * stored (AGENTS.md "fail fast, fail clear").
 */
export async function exchangeAnthropicCode(params: {
  code: string;
  state: string;
  verifier: string;
  redirectUri: string;
}): Promise<AnthropicExchangeResult> {
  const resp = await invoke<TokenExchangeResponse>("oauth_token_exchange", {
    tokenUrl: ANTHROPIC_TOKEN_URL,
    clientId: ANTHROPIC_CLIENT_ID,
    code: params.code,
    state: params.state,
    redirectUri: params.redirectUri,
    codeVerifier: params.verifier,
  });
  if (!resp.refresh_token) {
    throw new Error("Anthropic OAuth token exchange response is missing refresh_token.");
  }
  return {
    access: resp.access_token,
    refresh: resp.refresh_token,
    expires: Date.now() + resp.expires_in * 1000,
  };
}

/**
 * Refresh an Anthropic OAuth access token, routed through Rust's
 * `oauth_token_refresh` (same allowlist check as exchange).
 *
 * `refresh` is left `undefined` on the result when the response omits
 * `refresh_token` — Anthropic may or may not rotate the refresh token on
 * each use. `anthropic-flow.ts`'s `refreshToken` falls back to the existing
 * stored refresh token when this is absent.
 */
export async function refreshAnthropicToken(params: {
  refreshToken: string;
}): Promise<AnthropicRefreshResult> {
  const resp = await invoke<TokenRefreshResponse>("oauth_token_refresh", {
    tokenUrl: ANTHROPIC_TOKEN_URL,
    clientId: ANTHROPIC_CLIENT_ID,
    refreshToken: params.refreshToken,
  });
  return {
    access: resp.access_token,
    refresh: resp.refresh_token,
    expires: Date.now() + resp.expires_in * 1000,
  };
}
