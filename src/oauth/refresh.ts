/**
 * OAuth refresh-token rotation for all providers in the registry.
 *
 * Before every LLM inference request, call `ensureFreshToken(providerId)`.
 * It returns a valid access token — refreshing and persisting new tokens
 * automatically when the current one is within 60 seconds of expiry.
 *
 * Failure contract ("fail fast, fail clear"):
 *   - If the refresh endpoint returns 4xx (e.g. refresh token revoked), all
 *     stored credentials for the provider are cleared and an
 *     `OAuthRefreshError` is thrown. The caller MUST surface this to the user
 *     ("please sign in again") and MUST NOT silently fall back to an API key.
 *   - Network errors on the refresh call (5xx, timeout) also throw so the
 *     caller can decide whether to retry.
 *
 * All token storage uses Stronghold exclusively — tokens never touch OPFS or
 * any other unencrypted store.
 */

import { invoke } from "@tauri-apps/api/core";
import { getCredential, setCredential, removeCredential } from "../lib/auth";
import { getProviderConfig, resolveClientId, OAUTH_REDIRECT_URI } from "./registry";
import { credentialKeysForProvider } from "./types";
import type { OAuthTokenSet } from "./types";

/** Seconds before expiry at which we proactively refresh the access token. */
const REFRESH_BUFFER_MS = 60_000;

/**
 * In-flight refresh Promises keyed by provider id.
 *
 * Serializes concurrent `ensureFreshToken` calls for the same provider so that
 * at most one token-refresh request is in flight at a time. Without this, two
 * simultaneous LLM requests whose tokens fall within the refresh buffer would
 * both call the token endpoint; on rotation providers (e.g. Google) the first
 * response invalidates the refresh token consumed by the second, so the second
 * call stores a revoked refresh token in Stronghold.
 *
 * Cleanup: the entry is deleted when the Promise settles (success or failure),
 * so a subsequent call always starts a fresh attempt after the previous one
 * completes.
 */
const inFlightRefreshes = new Map<string, Promise<string>>();

/**
 * Error thrown when an OAuth refresh attempt fails with a 4xx response,
 * indicating the refresh token has been revoked or has expired.
 *
 * The caller should clear any cached sign-in UI state and show a
 * "please sign in again" prompt.
 */
export class OAuthRefreshError extends Error {
  constructor(
    public readonly providerId: string,
    message: string,
  ) {
    super(message);
    this.name = "OAuthRefreshError";
  }
}

/**
 * Read the stored OAuth token set for a provider.
 *
 * Returns `null` if the provider has no stored access token (not signed in).
 */
export async function getStoredOAuthTokenSet(providerId: string): Promise<OAuthTokenSet | null> {
  const keys = credentialKeysForProvider(providerId);
  const accessToken = await getCredential(keys.accessToken);
  if (!accessToken) return null;
  const expiresAtStr = await getCredential(keys.expiresAt);
  const refreshToken = await getCredential(keys.refreshToken);
  return {
    accessToken,
    refreshToken: refreshToken ?? null,
    expiresAt: expiresAtStr ? Number(expiresAtStr) : 0,
  };
}

/**
 * Ensure the access token for a provider is fresh, refreshing it if needed.
 *
 * Returns the current (possibly newly refreshed) access token.
 *
 * @throws `OAuthRefreshError` if the refresh endpoint returns 4xx (token revoked).
 * @throws `Error` on network failure during refresh.
 * @throws `Error` if the provider has no stored token (user not signed in).
 */
export async function ensureFreshToken(providerId: string): Promise<string> {
  const tokenSet = await getStoredOAuthTokenSet(providerId);
  if (!tokenSet) {
    throw new Error(
      `No OAuth token stored for provider "${providerId}". ` +
        "The user must sign in before making inference requests.",
    );
  }

  const needsRefresh = tokenSet.expiresAt - Date.now() < REFRESH_BUFFER_MS;
  if (!needsRefresh) {
    return tokenSet.accessToken;
  }

  if (!tokenSet.refreshToken) {
    // No refresh token stored — likely a provider that doesn't issue them
    // (or the initial exchange predated refresh-token storage).
    // Fail fast: the user must sign in again.
    throw new OAuthRefreshError(
      providerId,
      `OAuth access token for "${providerId}" is expired and no refresh token is stored. ` +
        "Please sign in again.",
    );
  }

  // De-duplicate concurrent refresh calls for the same provider.
  // If another call is already refreshing this provider's token, await that
  // Promise instead of firing a second request. On rotation providers (e.g.
  // Google), a second concurrent refresh would consume the new refresh token
  // issued by the first call, leaving Stronghold with a revoked token.
  const existing = inFlightRefreshes.get(providerId);
  if (existing) {
    return existing;
  }

  const refreshPromise = performRefresh(providerId, tokenSet.refreshToken).finally(() => {
    inFlightRefreshes.delete(providerId);
  });
  inFlightRefreshes.set(providerId, refreshPromise);
  return refreshPromise;
}

/**
 * Perform a token refresh for the given provider using the stored refresh token.
 *
 * Stores the new token set to Stronghold and returns the new access token.
 *
 * @throws `OAuthRefreshError` on 4xx (revoked / invalid refresh token).
 * @throws `Error` on network failure or unexpected response shape.
 */
async function performRefresh(providerId: string, refreshToken: string): Promise<string> {
  const config = getProviderConfig(providerId);
  const clientId = resolveClientId(config);

  // Token exchange goes through Tauri because the token endpoint is an external
  // origin — blocked even under connect-src 'self' (same-origin only).
  // The oauth_token_refresh command (added in this PR) is allowlisted to the
  // token endpoints registered in the provider registry.
  let response: OAuthRefreshResponse;
  try {
    response = await invoke<OAuthRefreshResponse>("oauth_token_refresh", {
      tokenUrl: config.tokenUrl,
      clientId,
      refreshToken,
    });
  } catch (err) {
    // Tauri commands throw a string on Err(). Check if it indicates a 4xx.
    const message = err instanceof Error ? err.message : String(err);
    if (/4\d\d/.test(message) || message.includes("invalid_grant") || message.includes("token_revoked")) {
      // Refresh token revoked — clear credentials and surface a clear error.
      await clearOAuthCredentials(providerId);
      throw new OAuthRefreshError(
        providerId,
        `OAuth refresh token for "${providerId}" has been revoked. ` +
          "Please sign in again.",
      );
    }
    throw new Error(`OAuth token refresh for "${providerId}" failed: ${message}`);
  }

  const newExpiresAt = Date.now() + response.expires_in * 1000;
  const keys = credentialKeysForProvider(providerId);

  await setCredential(keys.accessToken, response.access_token);
  await setCredential(keys.expiresAt, String(newExpiresAt));
  // Some providers rotate the refresh token on each use — persist the new one
  // if provided; otherwise keep the existing refresh token.
  if (response.refresh_token) {
    await setCredential(keys.refreshToken, response.refresh_token);
  }

  return response.access_token;
}

/** Shape of the token refresh response from the token endpoint. */
interface OAuthRefreshResponse {
  access_token: string;
  /** New refresh token if the provider rotates them; absent if not. */
  refresh_token?: string;
  expires_in: number;
  token_type: string;
}

/**
 * Clear all OAuth credentials for a provider from Stronghold.
 *
 * Called automatically on 4xx refresh failures. Also exported for use by
 * the sign-out flow.
 */
export async function clearOAuthCredentials(providerId: string): Promise<void> {
  const keys = credentialKeysForProvider(providerId);
  await removeCredential(keys.accessToken);
  await removeCredential(keys.refreshToken);
  await removeCredential(keys.expiresAt);
  await removeCredential(keys.email);
  await removeCredential(keys.displayName);
}

// Re-export so callback-handler.ts can use the redirect URI without importing
// from registry directly.
export { OAUTH_REDIRECT_URI };
