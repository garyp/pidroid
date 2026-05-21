/**
 * OAuth module entry point.
 *
 * Re-exports the public API used by App.tsx and SettingsView.tsx so import
 * paths stay stable if the internal module layout changes.
 *
 * Generic API (new):
 *   - `buildAuthorizeUrl(providerId)` — build the authorization URL for any provider
 *   - `oauthSignOut(providerId)` — sign out of any provider
 *   - `getOAuthSignInState(providerId)` — check sign-in state for any provider
 *   - `ensureFreshToken(providerId)` — get (and refresh if needed) the access token
 *
 * Legacy API (kept for backwards compatibility):
 *   - `buildGoogleAuthorizeUrl()` — same as buildAuthorizeUrl("google")
 *   - `googleSignOut()` — same as oauthSignOut("google")
 *   - `getGoogleSignInState()` — same as getOAuthSignInState("google")
 */

// Generic API
export { buildAuthorizeUrl, buildGoogleAuthorizeUrl } from "./google";
export { cancelInFlightOAuth, cancelInFlightOAuthFor, hasInFlightOAuth, hasInFlightOAuthFor } from "./flow";
export {
  getGoogleSignInState,
  getOAuthSignInState,
  googleSignOut,
  handleOAuthCallback,
  oauthSignOut,
} from "./callback-handler";
export { ensureFreshToken, getStoredOAuthTokenSet, clearOAuthCredentials, OAuthRefreshError } from "./refresh";
export { getProviderConfig, OAUTH_PROVIDERS, resolveClientId, OAUTH_REDIRECT_URI } from "./registry";
export type { OAuthProviderConfig, OAuthTokenSet, OAuthCredentialKeys } from "./types";
export { credentialKeysForProvider } from "./types";
