/**
 * OAuth provider registry.
 *
 * Each provider is a plain `OAuthProviderConfig` object. The generic flow
 * helpers (`callback-handler.ts`, `refresh.ts`) look up the provider by id
 * and run the same code for every entry. Adding a new provider is a matter
 * of adding one config object here — no flow code changes required.
 *
 * Security contract: `tokenUrl` values are validated against this registry
 * by `oauth_window.rs`'s `oauth_token_exchange` command. The Rust allowlist
 * is derived from the token URL strings defined here — any new provider's
 * token URL must be added to the Rust allowlist as well.
 */

import type { OAuthProviderConfig } from "./types";

/** The `pidroid://` redirect URI registered with each IdP. */
export const OAUTH_REDIRECT_URI = "pidroid://oauth-callback";

// ── Provider definitions ──────────────────────────────────────────────────────

const googleProvider: OAuthProviderConfig = {
  id: "google",
  displayName: "Google",
  authorizeUrl: "https://accounts.google.com/o/oauth2/v2/auth",
  tokenUrl: "https://oauth2.googleapis.com/token",
  scopes: [
    "openid",
    "email",
    "profile",
    "https://www.googleapis.com/auth/generative-language",
  ],
  clientIdEnvVar: "VITE_GOOGLE_OAUTH_CLIENT_ID",
  redirectUri: OAUTH_REDIRECT_URI,
  extraAuthorizeParams: {
    // Ask the IdP to always show the account chooser so switching accounts works.
    prompt: "select_account",
    // Request offline access so we get a refresh_token.
    access_type: "offline",
  },
  async fetchIdentity(accessToken) {
    // Decode the id_token if it was stored by the callback handler.
    // During the initial code exchange the callback handler calls fetchIdentity
    // with the access token; we return null here because identity is extracted
    // from the id_token instead (see callback-handler.ts). This function is
    // provided as an optional post-refresh identity refresh hook.
    // For Google we don't re-fetch identity on token refresh — the email
    // and display name are stable across refresh cycles.
    void accessToken; // unused in the refresh path
    return { email: null, displayName: null };
  },
};

// ── Registry ──────────────────────────────────────────────────────────────────

export const OAUTH_PROVIDERS: Record<string, OAuthProviderConfig> = {
  google: googleProvider,
  // Future providers: github, mistral_cloud, etc.
  // Add the provider here + add its tokenUrl to the Rust allowlist in oauth_window.rs.
};

/**
 * Look up a provider config by id.
 *
 * Fails fast (throws) if the id is unknown — callers should never silently
 * fall back to an API-key path when an OAuth provider was requested.
 */
export function getProviderConfig(id: string): OAuthProviderConfig {
  const config = OAUTH_PROVIDERS[id];
  if (!config) {
    throw new Error(
      `Unknown OAuth provider id "${id}". ` +
        `Registered providers: ${Object.keys(OAUTH_PROVIDERS).join(", ")}.`,
    );
  }
  return config;
}

/**
 * Resolve the client ID for a provider config.
 *
 * Reads `import.meta.env[config.clientIdEnvVar]` and throws if it is absent
 * or empty. Called at the point where the client ID is first needed (not at
 * module load) so a missing env variable is caught early with a clear message.
 */
export function resolveClientId(config: OAuthProviderConfig): string {
  const clientId = (import.meta.env as Record<string, string | undefined>)[config.clientIdEnvVar];
  if (!clientId) {
    throw new Error(
      `${config.clientIdEnvVar} is not set. ` +
        `Create an OAuth 2.0 client for ${config.displayName} and add it to .env.`,
    );
  }
  return clientId;
}
