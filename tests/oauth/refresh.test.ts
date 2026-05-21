/**
 * Unit tests for OAuth refresh-token rotation.
 *
 * Covers:
 * - ensureFreshToken returns existing token when not near expiry
 * - ensureFreshToken calls refresh when within 60s of expiry
 * - ensureFreshToken calls refresh when token is already expired
 * - Successful refresh persists new tokens to Stronghold
 * - Refresh token rotation: new refresh token persisted when returned
 * - 4xx from refresh endpoint throws OAuthRefreshError and clears credentials
 * - Missing refresh token throws OAuthRefreshError (fail fast)
 * - No stored token throws a plain Error
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Mock } from "vitest";
import { OAuthRefreshError, clearOAuthCredentials, ensureFreshToken, getStoredOAuthTokenSet } from "../../src/oauth/refresh";
import { credentialKeysForProvider } from "../../src/oauth/types";

// ── Mocks ─────────────────────────────────────────────────────────────────────

// Mock src/lib/auth (Stronghold) with an in-memory store.
const store: Record<string, string> = {};

vi.mock("../../src/lib/auth", () => ({
  getCredential: vi.fn(async (key: string) => store[key] ?? null),
  setCredential: vi.fn(async (key: string, value: string) => { store[key] = value; }),
  removeCredential: vi.fn(async (key: string) => { delete store[key]; }),
}));

// Mock the Tauri invoke used by oauth_token_refresh.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

// Mock import.meta.env for resolveClientId.
vi.stubEnv("VITE_GOOGLE_OAUTH_CLIENT_ID", "fake-client-id");

import { invoke } from "@tauri-apps/api/core";

// ── Helpers ───────────────────────────────────────────────────────────────────

const GOOGLE_KEYS = credentialKeysForProvider("google");
const ONE_HOUR_MS = 3_600_000;
const BUFFER_MS = 60_000;

function seedTokens(opts: {
  accessToken?: string;
  refreshToken?: string | null;
  expiresAt?: number;
}) {
  if (opts.accessToken !== undefined) {
    store[GOOGLE_KEYS.accessToken] = opts.accessToken;
  }
  if (opts.refreshToken !== undefined) {
    if (opts.refreshToken === null) {
      delete store[GOOGLE_KEYS.refreshToken];
    } else {
      store[GOOGLE_KEYS.refreshToken] = opts.refreshToken;
    }
  }
  if (opts.expiresAt !== undefined) {
    store[GOOGLE_KEYS.expiresAt] = String(opts.expiresAt);
  }
}

function clearStore() {
  for (const key of Object.keys(store)) {
    delete store[key];
  }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

describe("getStoredOAuthTokenSet", () => {
  beforeEach(clearStore);

  it("returns null when no access token is stored", async () => {
    const result = await getStoredOAuthTokenSet("google");
    expect(result).toBeNull();
  });

  it("returns the token set when all fields are present", async () => {
    const expiresAt = Date.now() + ONE_HOUR_MS;
    seedTokens({ accessToken: "at123", refreshToken: "rt456", expiresAt });
    const result = await getStoredOAuthTokenSet("google");
    expect(result).not.toBeNull();
    expect(result!.accessToken).toBe("at123");
    expect(result!.refreshToken).toBe("rt456");
    expect(result!.expiresAt).toBe(expiresAt);
  });

  it("returns refreshToken as null when not stored", async () => {
    seedTokens({ accessToken: "at123", expiresAt: Date.now() + ONE_HOUR_MS });
    const result = await getStoredOAuthTokenSet("google");
    expect(result!.refreshToken).toBeNull();
  });
});

describe("ensureFreshToken", () => {
  beforeEach(() => {
    clearStore();
    vi.clearAllMocks();
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it("returns the access token directly when not near expiry", async () => {
    const expiresAt = Date.now() + ONE_HOUR_MS; // 1 hour away
    seedTokens({ accessToken: "fresh-token", refreshToken: "rt", expiresAt });

    const token = await ensureFreshToken("google");
    expect(token).toBe("fresh-token");
    expect(invoke).not.toHaveBeenCalled();
  });

  it("refreshes the token when within 60s of expiry", async () => {
    const expiresAt = Date.now() + BUFFER_MS - 1000; // 59s away (inside buffer)
    seedTokens({ accessToken: "expiring-token", refreshToken: "rt-old", expiresAt });

    (invoke as Mock).mockResolvedValueOnce({
      access_token: "new-access-token",
      refresh_token: "rt-new",
      expires_in: 3600,
      token_type: "Bearer",
    });

    const token = await ensureFreshToken("google");
    expect(token).toBe("new-access-token");
    expect(invoke).toHaveBeenCalledWith("oauth_token_refresh", expect.objectContaining({
      tokenUrl: "https://oauth2.googleapis.com/token",
      clientId: "fake-client-id",
      refreshToken: "rt-old",
    }));
  });

  it("refreshes the token when already expired", async () => {
    const expiresAt = Date.now() - 1000; // 1 second ago
    seedTokens({ accessToken: "expired-token", refreshToken: "rt", expiresAt });

    (invoke as Mock).mockResolvedValueOnce({
      access_token: "renewed-token",
      expires_in: 3600,
      token_type: "Bearer",
    });

    const token = await ensureFreshToken("google");
    expect(token).toBe("renewed-token");
  });

  it("persists new access token and expiresAt after refresh", async () => {
    const expiresAt = Date.now() - 100;
    seedTokens({ accessToken: "stale", refreshToken: "rt", expiresAt });

    (invoke as Mock).mockResolvedValueOnce({
      access_token: "shiny-new-token",
      expires_in: 3600,
      token_type: "Bearer",
    });

    await ensureFreshToken("google");

    expect(store[GOOGLE_KEYS.accessToken]).toBe("shiny-new-token");
    // expiresAt should be updated (roughly now + 3600000 ms)
    const newExpiry = Number(store[GOOGLE_KEYS.expiresAt]);
    expect(newExpiry).toBeGreaterThan(Date.now() + 3_500_000);
  });

  it("rotates the refresh token when the server returns a new one", async () => {
    const expiresAt = Date.now() - 100;
    seedTokens({ accessToken: "stale", refreshToken: "rt-v1", expiresAt });

    (invoke as Mock).mockResolvedValueOnce({
      access_token: "new-at",
      refresh_token: "rt-v2",
      expires_in: 3600,
      token_type: "Bearer",
    });

    await ensureFreshToken("google");
    expect(store[GOOGLE_KEYS.refreshToken]).toBe("rt-v2");
  });

  it("keeps the old refresh token when the server does not return a new one", async () => {
    const expiresAt = Date.now() - 100;
    seedTokens({ accessToken: "stale", refreshToken: "rt-stable", expiresAt });

    (invoke as Mock).mockResolvedValueOnce({
      access_token: "new-at",
      // no refresh_token field
      expires_in: 3600,
      token_type: "Bearer",
    });

    await ensureFreshToken("google");
    expect(store[GOOGLE_KEYS.refreshToken]).toBe("rt-stable");
  });

  it("throws OAuthRefreshError and clears credentials on 4xx from refresh endpoint", async () => {
    const expiresAt = Date.now() - 100;
    seedTokens({ accessToken: "stale", refreshToken: "revoked-rt", expiresAt });

    (invoke as Mock).mockRejectedValueOnce(
      new Error("oauth_token_refresh: token endpoint returned 400: {\"error\":\"invalid_grant\"}")
    );

    let thrownError: unknown;
    try {
      await ensureFreshToken("google");
    } catch (err) {
      thrownError = err;
    }
    expect(thrownError).toBeInstanceOf(OAuthRefreshError);
    expect((thrownError as OAuthRefreshError).message).toMatch(/revoked/i);
    // Credentials should be cleared after the 4xx error.
    expect(store[GOOGLE_KEYS.accessToken]).toBeUndefined();
    expect(store[GOOGLE_KEYS.refreshToken]).toBeUndefined();
  });

  it("throws OAuthRefreshError when no refresh token is stored", async () => {
    const expiresAt = Date.now() - 100; // expired
    seedTokens({ accessToken: "stale", refreshToken: null, expiresAt });

    await expect(ensureFreshToken("google")).rejects.toThrow(OAuthRefreshError);
    await expect(ensureFreshToken("google")).rejects.toThrow(/sign in again/i);
  });

  it("throws a plain Error when no token is stored at all", async () => {
    await expect(ensureFreshToken("google")).rejects.toThrow(/No OAuth token stored/);
    // Must NOT be an OAuthRefreshError (different error type for no token vs revoked).
    try {
      await ensureFreshToken("google");
    } catch (err) {
      expect(err).not.toBeInstanceOf(OAuthRefreshError);
    }
  });

  it("OAuthRefreshError carries the provider id", async () => {
    const expiresAt = Date.now() - 100;
    seedTokens({ accessToken: "stale", refreshToken: "rt", expiresAt });

    (invoke as Mock).mockRejectedValueOnce(
      new Error("oauth_token_refresh: token endpoint returned 400: {\"error\":\"invalid_grant\"}")
    );

    try {
      await ensureFreshToken("google");
    } catch (err) {
      expect(err).toBeInstanceOf(OAuthRefreshError);
      expect((err as OAuthRefreshError).providerId).toBe("google");
    }
  });

  it("two concurrent ensureFreshToken calls share a single in-flight refresh", async () => {
    // Both calls see a token inside the refresh buffer, so both would want to
    // refresh. Only one Tauri invoke should fire; the second must await the
    // same Promise and receive the same access token.
    const expiresAt = Date.now() - 100; // already expired
    seedTokens({ accessToken: "stale", refreshToken: "rt-shared", expiresAt });

    // Resolve the invoke manually to control interleaving.
    let resolveRefresh!: (value: unknown) => void;
    const refreshPending = new Promise((res) => { resolveRefresh = res; });
    (invoke as Mock).mockReturnValueOnce(refreshPending);

    // Start both calls concurrently — neither has awaited yet.
    const call1 = ensureFreshToken("google");
    const call2 = ensureFreshToken("google");

    // Resolve the single underlying refresh.
    resolveRefresh({
      access_token: "rotated-token",
      refresh_token: "rt-v2",
      expires_in: 3600,
      token_type: "Bearer",
    });

    const [result1, result2] = await Promise.all([call1, call2]);

    // Both callers get the refreshed token.
    expect(result1).toBe("rotated-token");
    expect(result2).toBe("rotated-token");

    // Exactly one Tauri invoke was made — no duplicate refresh request.
    expect(invoke).toHaveBeenCalledTimes(1);

    // The rotated refresh token was persisted.
    expect(store[GOOGLE_KEYS.refreshToken]).toBe("rt-v2");
  });
});

describe("clearOAuthCredentials", () => {
  beforeEach(clearStore);

  it("removes all credential keys for the provider", async () => {
    seedTokens({
      accessToken: "at",
      refreshToken: "rt",
      expiresAt: Date.now() + ONE_HOUR_MS,
    });
    store[GOOGLE_KEYS.email] = "user@example.com";
    store[GOOGLE_KEYS.displayName] = "Test User";

    await clearOAuthCredentials("google");

    expect(store[GOOGLE_KEYS.accessToken]).toBeUndefined();
    expect(store[GOOGLE_KEYS.refreshToken]).toBeUndefined();
    expect(store[GOOGLE_KEYS.expiresAt]).toBeUndefined();
    expect(store[GOOGLE_KEYS.email]).toBeUndefined();
    expect(store[GOOGLE_KEYS.displayName]).toBeUndefined();
  });

  it("is safe to call when no credentials are stored (no-op)", async () => {
    await expect(clearOAuthCredentials("google")).resolves.not.toThrow();
  });
});
