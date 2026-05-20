/**
 * Unit tests for the generic OAuth provider registry.
 *
 * Covers: registry lookup, client ID resolution, error on unknown provider,
 * and Stronghold key name generation.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { credentialKeysForProvider } from "../../src/oauth/types";
import {
  getProviderConfig,
  OAUTH_PROVIDERS,
  OAUTH_REDIRECT_URI,
  resolveClientId,
} from "../../src/oauth/registry";

// ── getProviderConfig ─────────────────────────────────────────────────────────

describe("getProviderConfig", () => {
  it("returns the google provider by id", () => {
    const config = getProviderConfig("google");
    expect(config.id).toBe("google");
    expect(config.displayName).toBe("Google");
    expect(config.authorizeUrl).toContain("accounts.google.com");
    expect(config.tokenUrl).toContain("googleapis.com");
  });

  it("fails fast on unknown provider id", () => {
    expect(() => getProviderConfig("not-a-provider")).toThrow(/Unknown OAuth provider/);
    expect(() => getProviderConfig("not-a-provider")).toThrow(/not-a-provider/);
  });

  it("lists registered providers in the error message", () => {
    expect(() => getProviderConfig("missing")).toThrow(/google/);
  });
});

// ── OAUTH_PROVIDERS ───────────────────────────────────────────────────────────

describe("OAUTH_PROVIDERS", () => {
  it("contains at least the google provider", () => {
    expect(OAUTH_PROVIDERS).toHaveProperty("google");
  });

  it("each provider has required fields", () => {
    for (const [id, config] of Object.entries(OAUTH_PROVIDERS)) {
      expect(config.id).toBe(id);
      expect(config.displayName).toBeTruthy();
      expect(config.authorizeUrl).toMatch(/^https:\/\//);
      expect(config.tokenUrl).toMatch(/^https:\/\//);
      expect(config.scopes.length).toBeGreaterThan(0);
      expect(config.clientIdEnvVar).toBeTruthy();
      expect(config.redirectUri).toBe("pidroid://oauth-callback");
    }
  });
});

// ── OAUTH_REDIRECT_URI ────────────────────────────────────────────────────────

describe("OAUTH_REDIRECT_URI", () => {
  it("uses the pidroid scheme", () => {
    expect(OAUTH_REDIRECT_URI).toBe("pidroid://oauth-callback");
  });
});

// ── resolveClientId ───────────────────────────────────────────────────────────

describe("resolveClientId", () => {
  beforeEach(() => {
    vi.stubEnv("VITE_GOOGLE_OAUTH_CLIENT_ID", "test-google-client-id");
  });
  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it("returns the client ID when the env variable is set", () => {
    const config = getProviderConfig("google");
    expect(resolveClientId(config)).toBe("test-google-client-id");
  });

  it("throws a clear error when the env variable is missing", () => {
    vi.stubEnv("VITE_GOOGLE_OAUTH_CLIENT_ID", "");
    const config = getProviderConfig("google");
    expect(() => resolveClientId(config)).toThrow(/VITE_GOOGLE_OAUTH_CLIENT_ID/);
    expect(() => resolveClientId(config)).toThrow(/Google/);
  });
});

// ── credentialKeysForProvider ─────────────────────────────────────────────────

describe("credentialKeysForProvider", () => {
  it("generates keys with the provider id as prefix", () => {
    const keys = credentialKeysForProvider("google");
    expect(keys.accessToken).toBe("oauth.google.access_token");
    expect(keys.refreshToken).toBe("oauth.google.refresh_token");
    expect(keys.expiresAt).toBe("oauth.google.expires_at");
    expect(keys.email).toBe("oauth.google.email");
    expect(keys.displayName).toBe("oauth.google.display_name");
  });

  it("works for arbitrary provider ids (future providers)", () => {
    const keys = credentialKeysForProvider("github");
    expect(keys.accessToken).toBe("oauth.github.access_token");
    expect(keys.refreshToken).toBe("oauth.github.refresh_token");
  });

  it("all keys are distinct", () => {
    const keys = credentialKeysForProvider("google");
    const values = Object.values(keys);
    const uniqueValues = new Set(values);
    expect(uniqueValues.size).toBe(values.length);
  });

  it("provider id is encoded in the state for lookup", () => {
    // Credential keys use providerId directly — no Google-specific branch needed.
    const googleKeys = credentialKeysForProvider("google");
    const futureKeys = credentialKeysForProvider("mistral");
    expect(googleKeys.accessToken).not.toBe(futureKeys.accessToken);
  });
});
