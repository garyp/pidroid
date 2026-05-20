/**
 * Google OAuth 2.0 Authorization Code + PKCE flow for Gemini API access.
 *
 * ## Why Google?
 * Anthropic's OAuth endpoint (console.anthropic.com) was revoked for
 * third-party apps in March 2026 following legal action by Anthropic.
 * Google Identity Platform supports native-app OAuth with private-use URI
 * schemes (RFC 8252 §7.1), making `pidroid://oauth-callback` a valid
 * redirect_uri. The Gemini API accepts Google user OAuth credentials for
 * inference requests (access token sent as `Authorization: Bearer`).
 *
 * ## Client setup
 * Create an OAuth 2.0 Client ID at https://console.cloud.google.com → APIs &
 * Services → Credentials → Create Credentials → OAuth client ID, then choose
 * "Android" or "iOS" application type and register `app.pidroid` as the
 * package / bundle ID. Google will issue a client_id without a client_secret
 * (public clients don't get a secret). The `redirect_uri` must be set to
 * `pidroid://oauth-callback` in the console.
 *
 * ## Environment variable
 * Set `VITE_GOOGLE_OAUTH_CLIENT_ID` in your `.env` (or in CI secrets) to the
 * client ID issued by the Google Cloud Console. If the variable is absent,
 * `buildAuthorizeUrl` will throw so the missing config is caught early.
 *
 * ## Generic registry
 * This module now delegates to the provider registry. The Google provider
 * config lives in `src/oauth/registry.ts`. The PKCE flow helpers here are
 * thin wrappers that look up the google config and call the generic helpers.
 */

import { computeCodeChallenge, generateCodeVerifier, generateStateToken } from "./pkce";
import { getProviderConfig, resolveClientId } from "./registry";
import type { OAuthProviderConfig } from "./types";

/** Stronghold credential keys for the Google OAuth token set. */
export { credentialKeysForProvider as GOOGLE_CREDENTIAL_KEYS } from "./types";

/** The `pidroid://` redirect URI registered with Google Cloud Console. */
export { OAUTH_REDIRECT_URI as REDIRECT_URI } from "./registry";

/** Google token endpoint URL (used by callback-handler.ts and refresh.ts). */
export const GOOGLE_TOKEN_URL = "https://oauth2.googleapis.com/token";

/**
 * In-flight OAuth state — keyed by provider id so multiple providers can
 * have concurrent in-flight flows (though the UI currently allows only one
 * at a time). Kept in memory only; an app restart invalidates any in-progress
 * flow.
 */
interface InFlightState {
  codeVerifier: string;
  stateToken: string;
  /** The provider whose flow is in-flight. */
  providerId: string;
}

const inFlightMap = new Map<string, InFlightState>();

/**
 * Build the authorization URL for the named provider's OAuth 2.0 PKCE flow.
 *
 * Generates a fresh code_verifier and state token, stores them in memory
 * (replacing any previous in-flight state for this provider), and returns
 * the URL to open in the system browser via `oauth_open_url`.
 *
 * @param providerId - Registry id of the provider (default: "google").
 * @throws if the provider's client ID env variable is not set.
 */
export async function buildAuthorizeUrl(providerId: string = "google"): Promise<string> {
  const config = getProviderConfig(providerId);
  return buildAuthorizeUrlForConfig(config);
}

/**
 * Build the Google authorization URL — legacy entry point kept for
 * backwards compatibility with existing SettingsView.tsx callers.
 *
 * @throws if `VITE_GOOGLE_OAUTH_CLIENT_ID` is not set.
 */
export async function buildGoogleAuthorizeUrl(): Promise<string> {
  return buildAuthorizeUrl("google");
}

async function buildAuthorizeUrlForConfig(config: OAuthProviderConfig): Promise<string> {
  const clientId = resolveClientId(config);
  const codeVerifier = generateCodeVerifier();
  const stateToken = generateStateToken();
  const codeChallenge = await computeCodeChallenge(codeVerifier);

  // Store in memory for validation when the callback arrives.
  inFlightMap.set(config.id, { codeVerifier, stateToken, providerId: config.id });

  const params = new URLSearchParams({
    response_type: "code",
    client_id: clientId,
    redirect_uri: config.redirectUri,
    scope: config.scopes.join(" "),
    state: stateToken,
    code_challenge: codeChallenge,
    code_challenge_method: "S256",
    // Ask the IdP to always show the account chooser so switching accounts works.
    prompt: "select_account",
    // Request offline access so we get a refresh_token.
    access_type: "offline",
  });

  return `${config.authorizeUrl}?${params.toString()}`;
}

/**
 * Validate that the callback state token matches the in-flight one for any
 * registered provider, then consume and return the matching provider id and
 * code_verifier.
 *
 * The state token identifies the provider because each provider generates an
 * independent random token. On mismatch, throws a CSRF error.
 *
 * Single-use contract: ALL in-flight state entries are cleared on every call,
 * regardless of whether the state matched. This mirrors the original single-
 * variable design and prevents replay: once a callback arrives (legitimate or
 * attacker-injected), any pending flow is considered consumed.
 *
 * @returns `{ providerId, codeVerifier }`.
 * @throws if no matching in-flight state is found or the token mismatches.
 */
export function consumeInFlightState(receivedState: string): { providerId: string; codeVerifier: string } {
  if (inFlightMap.size === 0) {
    throw new Error(
      "OAuth callback received but no in-flight authorization was started. " +
        "The app may have been restarted mid-flow.",
    );
  }

  // Search for a matching entry.
  for (const [providerId, state] of inFlightMap) {
    if (state.stateToken === receivedState) {
      // Match found — consume only this entry.
      inFlightMap.delete(providerId);
      return { providerId, codeVerifier: state.codeVerifier };
    }
  }

  // No match — CSRF mismatch. Clear ALL in-flight entries (single-use
  // contract: a mismatched callback invalidates all pending flows).
  inFlightMap.clear();
  throw new Error(
    `OAuth state mismatch — possible CSRF attack. ` +
      `Received state "${receivedState}" did not match any in-flight authorization.`,
  );
}

/** Check whether there is an in-flight OAuth authorization in progress for any provider. */
export function hasInFlightOAuth(): boolean {
  return inFlightMap.size > 0;
}

/**
 * Check whether there is an in-flight OAuth authorization for a specific provider.
 */
export function hasInFlightOAuthFor(providerId: string): boolean {
  return inFlightMap.has(providerId);
}

/** Cancel any in-flight OAuth authorization (e.g. user navigated away). */
export function cancelInFlightOAuth(): void {
  inFlightMap.clear();
}

/** Cancel the in-flight authorization for a specific provider. */
export function cancelInFlightOAuthFor(providerId: string): void {
  inFlightMap.delete(providerId);
}
