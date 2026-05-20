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
 * `buildGoogleAuthorizeUrl` will throw so the missing config is caught early.
 */

import { computeCodeChallenge, generateCodeVerifier, generateStateToken } from "./pkce";

/** Google OAuth 2.0 authorization endpoint. */
const GOOGLE_AUTHORIZE_URL = "https://accounts.google.com/o/oauth2/v2/auth";

/** Google token endpoint. */
export const GOOGLE_TOKEN_URL = "https://oauth2.googleapis.com/token";

/**
 * Scopes requested:
 * - `openid`        — basic identity (sub claim)
 * - `email`         — user email for display in Settings
 * - `profile`       — display name / picture
 * - `https://www.googleapis.com/auth/generative-language` — Gemini API access
 */
const OAUTH_SCOPES = [
  "openid",
  "email",
  "profile",
  "https://www.googleapis.com/auth/generative-language",
].join(" ");

/** The `pidroid://` redirect URI registered with Google Cloud Console. */
export const REDIRECT_URI = "pidroid://oauth-callback";

/** Stronghold credential keys used by the Google OAuth token storage. */
export const GOOGLE_CREDENTIAL_KEYS = {
  accessToken: "oauth.google.access_token",
  refreshToken: "oauth.google.refresh_token",
  expiresAt: "oauth.google.expires_at",
  email: "oauth.google.email",
  displayName: "oauth.google.display_name",
} as const;

/**
 * In-flight OAuth state. Kept in memory only — a new PKCE/state pair is
 * generated for each authorization attempt and discarded after the callback.
 * Never persisted; an app restart invalidates any in-progress flow.
 */
interface InFlightState {
  codeVerifier: string;
  stateToken: string;
}

let inFlight: InFlightState | null = null;

/**
 * Build the Google authorization URL for the OAuth 2.0 PKCE flow.
 *
 * Generates a fresh code_verifier and state token, stores them in memory
 * (replacing any previous in-flight state), and returns the URL to open in
 * the system browser via `oauth_open_url`.
 *
 * @throws if `VITE_GOOGLE_OAUTH_CLIENT_ID` is not set.
 */
export async function buildGoogleAuthorizeUrl(): Promise<string> {
  const clientId = import.meta.env.VITE_GOOGLE_OAUTH_CLIENT_ID as string | undefined;
  if (!clientId) {
    throw new Error(
      "VITE_GOOGLE_OAUTH_CLIENT_ID is not set. " +
        "Create a Google OAuth 2.0 client at https://console.cloud.google.com and add it to .env.",
    );
  }

  const codeVerifier = generateCodeVerifier();
  const stateToken = generateStateToken();
  const codeChallenge = await computeCodeChallenge(codeVerifier);

  // Store in memory for validation when the callback arrives.
  inFlight = { codeVerifier, stateToken };

  const params = new URLSearchParams({
    response_type: "code",
    client_id: clientId,
    redirect_uri: REDIRECT_URI,
    scope: OAUTH_SCOPES,
    state: stateToken,
    code_challenge: codeChallenge,
    code_challenge_method: "S256",
    // Ask Google to always show the account chooser, so switching accounts works.
    prompt: "select_account",
    // Request offline access so we get a refresh_token.
    access_type: "offline",
  });

  return `${GOOGLE_AUTHORIZE_URL}?${params.toString()}`;
}

/**
 * Validate that the callback state token matches the in-flight one.
 *
 * Call this from the callback handler before the code exchange. Throws if
 * there is no in-flight state or if the token does not match (CSRF).
 *
 * @returns The stored code_verifier for the token exchange.
 */
export function consumeInFlightState(receivedState: string): string {
  if (!inFlight) {
    throw new Error(
      "OAuth callback received but no in-flight authorization was started. " +
        "The app may have been restarted mid-flow.",
    );
  }
  const { codeVerifier, stateToken } = inFlight;
  // Always clear in-flight state regardless of outcome (single-use).
  inFlight = null;
  if (receivedState !== stateToken) {
    throw new Error(
      `OAuth state mismatch — possible CSRF attack. ` +
        `Expected "${stateToken}", got "${receivedState}".`,
    );
  }
  return codeVerifier;
}

/** Check whether there is an in-flight OAuth authorization in progress. */
export function hasInFlightOAuth(): boolean {
  return inFlight !== null;
}

/** Cancel any in-flight OAuth authorization (e.g. user navigated away). */
export function cancelInFlightOAuth(): void {
  inFlight = null;
}
