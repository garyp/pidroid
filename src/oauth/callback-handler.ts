/**
 * OAuth callback handler: parse the redirect URI, verify CSRF state,
 * exchange the authorization code for tokens, and persist them to Stronghold.
 *
 * This module is deliberately provider-agnostic. The provider is identified
 * by the `state` parameter in the callback URI (the in-flight state map in
 * `google.ts` maps state tokens to provider IDs). This allows the same
 * callback handler to serve all providers registered in the registry.
 *
 * Called by App.tsx's deep-link handler for `pidroid://oauth-callback*` URIs.
 * "Fail fast, fail clear" — every error path throws; callers catch and surface
 * the message to the user.
 */

import { invoke } from "@tauri-apps/api/core";
import { getCredential, removeCredential, setCredential } from "../lib/auth";
import { consumeInFlightState } from "./google";
import { getProviderConfig, resolveClientId } from "./registry";
import { credentialKeysForProvider } from "./types";

/** Shape of the token response from an OAuth token endpoint. */
interface TokenResponse {
  access_token: string;
  refresh_token?: string;
  expires_in: number;
  token_type: string;
  scope?: string;
  id_token?: string;
}

/** Shape of a JWT payload (subset decoded for identity extraction). */
interface IdTokenPayload {
  sub: string;
  email?: string;
  name?: string;
}

/**
 * Handle the `pidroid://oauth-callback` deep-link URI.
 *
 * Validates the CSRF state, looks up the provider, exchanges the code for
 * tokens using the generic token exchange command, and writes everything to
 * Stronghold.
 *
 * The `state` parameter encodes no explicit provider id — instead,
 * `consumeInFlightState` scans all in-flight flows and returns the provider
 * id that matches the received state token.
 *
 * @returns The registry id of the provider that was activated (e.g. "google").
 *   The caller (App.tsx) should use this to invoke `llm_set_active_provider` on
 *   the Rust side and `client.setActiveProvider()` on the worker side so that
 *   inference requests immediately use the new provider's OAuth token.
 * @throws on any error (CSRF mismatch, network failure, unexpected response).
 */
export async function handleOAuthCallback(callbackUri: string): Promise<string> {
  const url = new URL(callbackUri);

  // Fail fast on OAuth error responses (e.g. user denied, invalid_request).
  const errorCode = url.searchParams.get("error");
  if (errorCode) {
    const description = url.searchParams.get("error_description") ?? errorCode;
    throw new Error(`OAuth error: ${description}`);
  }

  const code = url.searchParams.get("code");
  if (!code) {
    throw new Error("OAuth callback missing 'code' parameter.");
  }
  const state = url.searchParams.get("state");
  if (!state) {
    throw new Error("OAuth callback missing 'state' parameter.");
  }

  // Validate CSRF state token and retrieve the provider id + code_verifier.
  // Throws on mismatch or no in-flight state.
  const { providerId, codeVerifier } = consumeInFlightState(state);

  // Look up the provider config — fails fast if the id is unknown.
  const config = getProviderConfig(providerId);
  const clientId = resolveClientId(config);

  // Exchange authorization code for tokens at the provider's token endpoint.
  // Note: Tauri's CSP blocks direct XHR/fetch from the renderer, so the token
  // exchange goes through the dedicated oauth_token_exchange Tauri command which
  // validates the token URL against the provider allowlist.
  const tokenResponse = await invoke<TokenResponse>("oauth_token_exchange", {
    tokenUrl: config.tokenUrl,
    clientId,
    code,
    redirectUri: config.redirectUri,
    codeVerifier,
  });

  validateTokenResponse(tokenResponse);

  // Compute expiry timestamp (now + expires_in seconds, in milliseconds).
  const expiresAt = Date.now() + tokenResponse.expires_in * 1000;

  const keys = credentialKeysForProvider(providerId);

  // Persist tokens to Stronghold.
  await setCredential(keys.accessToken, tokenResponse.access_token);
  await setCredential(keys.expiresAt, String(expiresAt));
  if (tokenResponse.refresh_token) {
    await setCredential(keys.refreshToken, tokenResponse.refresh_token);
  }

  // If the token response includes an id_token (OIDC), extract identity from it.
  // Otherwise, if the provider has a fetchIdentity hook, use it.
  let email: string | null = null;
  let displayName: string | null = null;

  if (tokenResponse.id_token) {
    const identity = decodeIdToken(tokenResponse.id_token);
    email = identity?.email ?? null;
    displayName = identity?.name ?? null;
  } else if (config.fetchIdentity) {
    const identity = await config.fetchIdentity(tokenResponse.access_token);
    email = identity.email;
    displayName = identity.displayName;
  }

  if (email) await setCredential(keys.email, email);
  if (displayName) await setCredential(keys.displayName, displayName);

  // Return the provider id so App.tsx can activate the provider on both the
  // Rust side (llm_set_active_provider Tauri command) and the worker side
  // (set_active_provider Pi RPC command) without having to re-derive it.
  return providerId;
}

/**
 * Sign out by clearing all OAuth tokens for a provider from Stronghold.
 *
 * @param providerId - Registry id of the provider (default: "google").
 */
export async function oauthSignOut(providerId: string = "google"): Promise<void> {
  const keys = credentialKeysForProvider(providerId);
  await removeCredential(keys.accessToken);
  await removeCredential(keys.refreshToken);
  await removeCredential(keys.expiresAt);
  await removeCredential(keys.email);
  await removeCredential(keys.displayName);
}

/**
 * Sign out Google — legacy entry point kept for backwards compatibility
 * with SettingsView.tsx.
 */
export async function googleSignOut(): Promise<void> {
  return oauthSignOut("google");
}

/**
 * Check whether the user is currently signed in for a given provider.
 *
 * Returns `{ signedIn: false }` or `{ signedIn: true, email, displayName, expiresAt }`.
 *
 * @param providerId - Registry id of the provider (default: "google").
 */
export async function getOAuthSignInState(providerId: string = "google"): Promise<
  | { signedIn: false }
  | { signedIn: true; email: string | null; displayName: string | null; expiresAt: number }
> {
  const keys = credentialKeysForProvider(providerId);
  const accessToken = await getCredential(keys.accessToken);
  if (!accessToken) return { signedIn: false };
  const expiresAtStr = await getCredential(keys.expiresAt);
  const expiresAt = expiresAtStr ? Number(expiresAtStr) : 0;
  const email = await getCredential(keys.email);
  const displayName = await getCredential(keys.displayName);
  return { signedIn: true, email, displayName, expiresAt };
}

/**
 * Legacy entry point kept for backwards compatibility with SettingsView.tsx.
 */
export async function getGoogleSignInState(): Promise<
  | { signedIn: false }
  | { signedIn: true; email: string | null; displayName: string | null; expiresAt: number }
> {
  return getOAuthSignInState("google");
}

// ── Internals ─────────────────────────────────────────────────────────────────

function validateTokenResponse(resp: TokenResponse): void {
  if (!resp.access_token) {
    throw new Error("Token exchange response missing access_token.");
  }
  if (typeof resp.expires_in !== "number" || resp.expires_in <= 0) {
    throw new Error(`Token exchange response has invalid expires_in: ${resp.expires_in}`);
  }
}

/**
 * Decode a JWT id_token payload without verifying the signature.
 *
 * Safe here because the token was received directly from the IdP's token
 * endpoint over a TLS connection — we trust the delivery channel.
 */
function decodeIdToken(idToken: string): IdTokenPayload | null {
  try {
    const parts = idToken.split(".");
    if (parts.length !== 3) return null;
    // Base64url → base64 → decode
    const payload = parts[1].replace(/-/g, "+").replace(/_/g, "/");
    const padded = payload + "=".repeat((4 - (payload.length % 4)) % 4);
    const decoded = atob(padded);
    return JSON.parse(decoded) as IdTokenPayload;
  } catch {
    return null;
  }
}
