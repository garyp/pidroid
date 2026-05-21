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
import {
  registerInFlightState,
  consumeInFlightState,
  hasInFlightOAuth,
  hasInFlightOAuthFor,
  cancelInFlightOAuth,
  cancelInFlightOAuthFor,
} from "./flow";

/** Stronghold credential keys for the Google OAuth token set. */
export { credentialKeysForProvider as GOOGLE_CREDENTIAL_KEYS } from "./types";

/** The `pidroid://` redirect URI registered with Google Cloud Console. */
export { OAUTH_REDIRECT_URI as REDIRECT_URI } from "./registry";

/** Google token endpoint URL (used by callback-handler.ts and refresh.ts). */
export const GOOGLE_TOKEN_URL = "https://oauth2.googleapis.com/token";

// Re-export flow primitives so existing callers of google.ts continue to work.
export {
  consumeInFlightState,
  hasInFlightOAuth,
  hasInFlightOAuthFor,
  cancelInFlightOAuth,
  cancelInFlightOAuthFor,
};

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
  registerInFlightState(config.id, codeVerifier, stateToken);

  const params = new URLSearchParams({
    response_type: "code",
    client_id: clientId,
    redirect_uri: config.redirectUri,
    scope: config.scopes.join(" "),
    state: stateToken,
    code_challenge: codeChallenge,
    code_challenge_method: "S256",
    // Merge any provider-specific extra params (e.g. Google's prompt + access_type).
    ...config.extraAuthorizeParams,
  });

  return `${config.authorizeUrl}?${params.toString()}`;
}
