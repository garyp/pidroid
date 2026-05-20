/**
 * Unit tests for OAuth callback parsing and in-flight state management.
 *
 * These tests exercise the PKCE state tracking and callback URL parsing
 * without making any network calls or Stronghold writes.
 *
 * A separate suite ("handleOAuthCallback returns provider ID") verifies the
 * Fix 1 contract: after a successful token exchange, handleOAuthCallback()
 * returns the provider id so App.tsx can call setActiveProvider() on both
 * the Rust side and the worker side.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { parseDeepLinkUri } from "../../src/lib/deep-link";
import {
  buildGoogleAuthorizeUrl,
  cancelInFlightOAuth,
  hasInFlightOAuth,
} from "../../src/oauth/google";
import { consumeInFlightState } from "../../src/oauth/google";

// ── parseDeepLinkUri (for oauth-callback paths) ───────────────────────────────

describe("parseDeepLinkUri for OAuth callback", () => {
  it("parses a minimal oauth-callback URI", () => {
    const { path, params } = parseDeepLinkUri("pidroid://oauth-callback?code=abc123&state=xyz");
    expect(path).toBe("oauth-callback");
    expect(params.get("code")).toBe("abc123");
    expect(params.get("state")).toBe("xyz");
  });

  it("parses an error response URI", () => {
    const { path, params } = parseDeepLinkUri(
      "pidroid://oauth-callback?error=access_denied&error_description=User+denied+access",
    );
    expect(path).toBe("oauth-callback");
    expect(params.get("error")).toBe("access_denied");
    expect(params.get("error_description")).toBe("User denied access");
  });

  it("throws on a non-pidroid scheme", () => {
    expect(() => parseDeepLinkUri("https://example.com/callback?code=abc")).toThrow(
      /unexpected scheme/,
    );
  });

  it("throws on a malformed URI", () => {
    expect(() => parseDeepLinkUri("not a uri at all")).toThrow();
  });
});

// ── in-flight state management ────────────────────────────────────────────────

describe("in-flight OAuth state", () => {
  // Restore VITE_GOOGLE_OAUTH_CLIENT_ID env between tests.
  const originalEnv = { ...import.meta.env };

  beforeEach(() => {
    // Cancel any lingering in-flight state from a previous test.
    cancelInFlightOAuth();
    // Provide a fake client ID so buildGoogleAuthorizeUrl doesn't throw.
    vi.stubEnv("VITE_GOOGLE_OAUTH_CLIENT_ID", "fake-client-id-for-tests");
  });

  it("starts with no in-flight state", () => {
    expect(hasInFlightOAuth()).toBe(false);
  });

  it("hasInFlightOAuth returns true after buildGoogleAuthorizeUrl", async () => {
    await buildGoogleAuthorizeUrl();
    expect(hasInFlightOAuth()).toBe(true);
  });

  it("consumeInFlightState clears the in-flight state", async () => {
    const url = await buildGoogleAuthorizeUrl();
    const params = new URLSearchParams(new URL(url).search);
    const state = params.get("state")!;
    consumeInFlightState(state);
    expect(hasInFlightOAuth()).toBe(false);
  });

  it("consumeInFlightState throws if no in-flight state exists", () => {
    expect(() => consumeInFlightState("any-state")).toThrow(/no in-flight authorization/);
  });

  it("consumeInFlightState throws on state mismatch (CSRF)", async () => {
    await buildGoogleAuthorizeUrl();
    expect(() => consumeInFlightState("wrong-state-token")).toThrow(/state mismatch/i);
  });

  it("consumeInFlightState clears state even on mismatch (single-use)", async () => {
    await buildGoogleAuthorizeUrl();
    try {
      consumeInFlightState("wrong");
    } catch {
      // expected
    }
    // State must be cleared even on error — no reuse.
    expect(hasInFlightOAuth()).toBe(false);
  });

  it("cancelInFlightOAuth clears in-flight state", async () => {
    await buildGoogleAuthorizeUrl();
    expect(hasInFlightOAuth()).toBe(true);
    cancelInFlightOAuth();
    expect(hasInFlightOAuth()).toBe(false);
  });

  it("buildGoogleAuthorizeUrl includes all required PKCE parameters", async () => {
    const urlStr = await buildGoogleAuthorizeUrl();
    const url = new URL(urlStr);
    expect(url.searchParams.get("response_type")).toBe("code");
    expect(url.searchParams.get("client_id")).toBe("fake-client-id-for-tests");
    expect(url.searchParams.get("redirect_uri")).toBe("pidroid://oauth-callback");
    expect(url.searchParams.get("code_challenge_method")).toBe("S256");
    expect(url.searchParams.get("code_challenge")).toBeTruthy();
    expect(url.searchParams.get("state")).toBeTruthy();
  });

  it("buildGoogleAuthorizeUrl state and code_verifier are never identical", async () => {
    const urlStr = await buildGoogleAuthorizeUrl();
    const url = new URL(urlStr);
    const state = url.searchParams.get("state")!;
    // We can't read the verifier directly (it's private), but we can verify
    // that consuming the correct state returns a non-empty verifier string and
    // that it doesn't equal the state (the anti-mirror contract).
    const verifier = consumeInFlightState(state);
    expect(verifier).toBeTruthy();
    expect(verifier).not.toBe(state);
  });

  it("buildGoogleAuthorizeUrl throws when VITE_GOOGLE_OAUTH_CLIENT_ID is missing", async () => {
    vi.stubEnv("VITE_GOOGLE_OAUTH_CLIENT_ID", "");
    await expect(buildGoogleAuthorizeUrl()).rejects.toThrow(/VITE_GOOGLE_OAUTH_CLIENT_ID/);
  });

  // Restore env after suite.
  afterEach(() => {
    Object.assign(import.meta.env, originalEnv);
    vi.unstubAllEnvs();
  });
});

// ── handleOAuthCallback returns provider id (Fix 1) ───────────────────────────
//
// Verifies that a successful token exchange causes handleOAuthCallback() to
// return the provider's registry id.  App.tsx uses the returned id to call
// both invoke("llm_set_active_provider", ...) and client.setActiveProvider()
// so that inference requests immediately use the OAuth bearer token.

// Mock Tauri invoke (token exchange) and auth (Stronghold writes).
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

const credStore: Record<string, string> = {};
vi.mock("../../src/lib/auth", () => ({
  getCredential: vi.fn(async (key: string) => credStore[key] ?? null),
  setCredential: vi.fn(async (key: string, value: string) => { credStore[key] = value; }),
  removeCredential: vi.fn(async (key: string) => { delete credStore[key]; }),
}));

import { invoke } from "@tauri-apps/api/core";
import type { Mock } from "vitest";
import { handleOAuthCallback } from "../../src/oauth/callback-handler";

describe("handleOAuthCallback returns provider id", () => {
  beforeEach(() => {
    cancelInFlightOAuth();
    vi.stubEnv("VITE_GOOGLE_OAUTH_CLIENT_ID", "fake-client-id");
    // Clear credential store.
    for (const k of Object.keys(credStore)) delete credStore[k];
  });

  afterEach(() => {
    vi.unstubAllEnvs();
    cancelInFlightOAuth();
  });

  it("returns 'google' after a successful token exchange", async () => {
    // Start an OAuth flow so there is valid in-flight state to consume.
    const authorizeUrl = await buildGoogleAuthorizeUrl();
    const state = new URL(authorizeUrl).searchParams.get("state")!;

    // Stub the Tauri token-exchange command to return a canned token response.
    (invoke as Mock).mockResolvedValueOnce({
      access_token: "ya29.test-access-token",
      expires_in: 3600,
      token_type: "Bearer",
      // Minimal OIDC id_token (three base64url-encoded JSON segments).
      id_token: [
        btoa(JSON.stringify({ alg: "RS256" })).replace(/=/g, ""),
        btoa(JSON.stringify({ sub: "12345", email: "user@example.com", name: "Test User" }))
          .replace(/=/g, "")
          .replace(/\+/g, "-")
          .replace(/\//g, "_"),
        "fakesig",
      ].join("."),
    });

    const callbackUri = `pidroid://oauth-callback?code=auth-code-123&state=${state}`;
    const providerId = await handleOAuthCallback(callbackUri);

    // Fix 1 assertion: provider id is returned so App.tsx can activate it.
    expect(providerId).toBe("google");
    // Sanity check: token was persisted under the correct Stronghold key.
    expect(credStore["oauth.google.access_token"]).toBe("ya29.test-access-token");
  });

  it("throws on OAuth error response (does not return provider id)", async () => {
    await expect(
      handleOAuthCallback("pidroid://oauth-callback?error=access_denied"),
    ).rejects.toThrow(/access_denied/);
  });
});
