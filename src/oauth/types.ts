/**
 * Generic OAuth 2.0 provider configuration interface.
 *
 * Each provider is described by a plain config object satisfying this interface.
 * Provider-specific logic (URL construction, identity extraction) is handled
 * generically by the callback handler and the refresh module — no per-provider
 * code branches are needed outside of this registry.
 */

/** A structured OAuth token set as stored in and read from Stronghold. */
export interface OAuthTokenSet {
  /** Bearer token used as `Authorization: Bearer <accessToken>`. */
  accessToken: string;
  /** Opaque refresh token for obtaining new access tokens. */
  refreshToken: string | null;
  /** Unix timestamp (ms) when the access token expires. */
  expiresAt: number;
}

/**
 * Configuration for an OAuth 2.0 Authorization Code + PKCE provider.
 *
 * All fields are consumed by the generic flow helpers in `registry.ts`,
 * `callback-handler.ts`, and `refresh.ts`. No provider-specific code should
 * exist outside of this config object.
 */
export interface OAuthProviderConfig {
  /** Short identifier used in Stronghold keys and in `state` encoding. E.g. "google". */
  readonly id: string;
  /** Human-readable name shown in the UI. E.g. "Google". */
  readonly displayName: string;
  /** OAuth 2.0 authorization endpoint. */
  readonly authorizeUrl: string;
  /** OAuth 2.0 token endpoint (code exchange + refresh). */
  readonly tokenUrl: string;
  /** OAuth scopes to request, space-joined into the `scope` parameter. */
  readonly scopes: readonly string[];
  /**
   * OAuth 2.0 client ID. Supplied via Vite env variable at build time.
   * Evaluated lazily so missing env variables throw at runtime rather than
   * at module load.
   */
  readonly clientIdEnvVar: string;
  /** Redirect URI registered with the IdP. Always `pidroid://oauth-callback`. */
  readonly redirectUri: string;
  /**
   * Optional extra query parameters to append to the authorization URL.
   *
   * Use for provider-specific parameters that are not part of the standard
   * OAuth 2.0 Authorization Code + PKCE flow. For example, Google requires
   * `prompt: "select_account"` and `access_type: "offline"`.
   *
   * These are merged into the URLSearchParams after the standard params, so
   * they can also override standard defaults if needed.
   */
  readonly extraAuthorizeParams?: Record<string, string>;
  /**
   * Optional: fetch the user's identity (email / display name) using the
   * access token after a successful code exchange. Returns `{ email, displayName }`.
   * If omitted, identity fields are left null in storage.
   */
  readonly fetchIdentity?: (accessToken: string) => Promise<{ email: string | null; displayName: string | null }>;
}

/** Stronghold key names for an OAuth provider's token set. */
export interface OAuthCredentialKeys {
  accessToken: string;
  refreshToken: string;
  expiresAt: string;
  email: string;
  displayName: string;
}

/** Build Stronghold key names for a given provider id. */
export function credentialKeysForProvider(providerId: string): OAuthCredentialKeys {
  return {
    accessToken: `oauth.${providerId}.access_token`,
    refreshToken: `oauth.${providerId}.refresh_token`,
    expiresAt: `oauth.${providerId}.expires_at`,
    email: `oauth.${providerId}.email`,
    displayName: `oauth.${providerId}.display_name`,
  };
}
