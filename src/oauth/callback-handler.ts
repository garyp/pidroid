/**
 * OAuth callback handler: parse the redirect URI, verify CSRF state,
 * exchange the authorization code for tokens, and persist them to Stronghold.
 *
 * Called by App.tsx's deep-link handler for `pidroid://oauth-callback*` URIs.
 * "Fail fast, fail clear" — every error path throws; callers catch and surface
 * the message to the user.
 */

import { invoke } from "@tauri-apps/api/core";
import { getCredential, removeCredential, setCredential } from "../lib/auth";
import {
  consumeInFlightState,
  GOOGLE_CREDENTIAL_KEYS,
  GOOGLE_TOKEN_URL,
  REDIRECT_URI,
} from "./google";

/** Shape of the token response from Google's token endpoint. */
interface GoogleTokenResponse {
  access_token: string;
  refresh_token?: string;
  expires_in: number;
  token_type: string;
  scope?: string;
  id_token?: string;
}

/** Shape of the Google ID token payload (subset we decode locally). */
interface GoogleIdTokenPayload {
  sub: string;
  email?: string;
  name?: string;
}

/**
 * Handle the `pidroid://oauth-callback` deep-link URI.
 *
 * Validates the CSRF state, exchanges the code for tokens, decodes the
 * id_token to extract the user's email and display name, and writes
 * everything to Stronghold.
 *
 * @throws on any error (CSRF mismatch, network failure, unexpected response).
 */
export async function handleOAuthCallback(callbackUri: string): Promise<void> {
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

  // Validate CSRF state token and retrieve code_verifier. Throws on mismatch.
  const codeVerifier = consumeInFlightState(state);

  const clientId = import.meta.env.VITE_GOOGLE_OAUTH_CLIENT_ID as string | undefined;
  if (!clientId) {
    throw new Error("VITE_GOOGLE_OAUTH_CLIENT_ID is not set.");
  }

  // Exchange authorization code for tokens at the token endpoint.
  // Note: Tauri's CSP blocks direct XHR/fetch from the renderer, so the token
  // exchange goes through the dedicated oauth_token_exchange Tauri command which
  // whitelists only the Google token endpoint. See src-tauri/src/oauth_window.rs.
  const tokenResponse = await invoke<GoogleTokenResponse>("oauth_token_exchange", {
    tokenUrl: GOOGLE_TOKEN_URL,
    clientId,
    code,
    redirectUri: REDIRECT_URI,
    codeVerifier,
  });

  validateTokenResponse(tokenResponse);

  // Compute expiry timestamp (now + expires_in seconds, in milliseconds).
  const expiresAt = Date.now() + tokenResponse.expires_in * 1000;

  // Decode id_token to extract email + display name (no signature verification
  // needed — we got this directly from Google's token endpoint over TLS).
  const identity = tokenResponse.id_token ? decodeIdToken(tokenResponse.id_token) : null;

  // Persist tokens to Stronghold.
  await setCredential(GOOGLE_CREDENTIAL_KEYS.accessToken, tokenResponse.access_token);
  await setCredential(GOOGLE_CREDENTIAL_KEYS.expiresAt, String(expiresAt));
  if (tokenResponse.refresh_token) {
    await setCredential(GOOGLE_CREDENTIAL_KEYS.refreshToken, tokenResponse.refresh_token);
  }
  if (identity?.email) {
    await setCredential(GOOGLE_CREDENTIAL_KEYS.email, identity.email);
  }
  if (identity?.name) {
    await setCredential(GOOGLE_CREDENTIAL_KEYS.displayName, identity.name);
  }
}

/**
 * Sign out by clearing all Google OAuth tokens from Stronghold.
 */
export async function googleSignOut(): Promise<void> {
  await removeCredential(GOOGLE_CREDENTIAL_KEYS.accessToken);
  await removeCredential(GOOGLE_CREDENTIAL_KEYS.refreshToken);
  await removeCredential(GOOGLE_CREDENTIAL_KEYS.expiresAt);
  await removeCredential(GOOGLE_CREDENTIAL_KEYS.email);
  await removeCredential(GOOGLE_CREDENTIAL_KEYS.displayName);
}

/**
 * Check whether the user is currently signed in with Google.
 * Returns `{ signedIn: false }` or `{ signedIn: true, email, displayName, expiresAt }`.
 */
export async function getGoogleSignInState(): Promise<
  | { signedIn: false }
  | { signedIn: true; email: string | null; displayName: string | null; expiresAt: number }
> {
  const accessToken = await getCredential(GOOGLE_CREDENTIAL_KEYS.accessToken);
  if (!accessToken) return { signedIn: false };
  const expiresAtStr = await getCredential(GOOGLE_CREDENTIAL_KEYS.expiresAt);
  const expiresAt = expiresAtStr ? Number(expiresAtStr) : 0;
  const email = await getCredential(GOOGLE_CREDENTIAL_KEYS.email);
  const displayName = await getCredential(GOOGLE_CREDENTIAL_KEYS.displayName);
  return { signedIn: true, email, displayName, expiresAt };
}

// ── Internals ─────────────────────────────────────────────────────────────────

function validateTokenResponse(resp: GoogleTokenResponse): void {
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
 * Safe here because the token was received directly from Google's token
 * endpoint over a TLS connection — we trust the delivery channel.
 */
function decodeIdToken(idToken: string): GoogleIdTokenPayload | null {
  try {
    const parts = idToken.split(".");
    if (parts.length !== 3) return null;
    // Base64url → base64 → decode
    const payload = parts[1].replace(/-/g, "+").replace(/_/g, "/");
    const padded = payload + "=".repeat((4 - (payload.length % 4)) % 4);
    const decoded = atob(padded);
    return JSON.parse(decoded) as GoogleIdTokenPayload;
  } catch {
    return null;
  }
}
