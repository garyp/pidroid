/**
 * Unit tests for OAuth callback parsing and in-flight state management.
 *
 * These tests exercise the PKCE state tracking and callback URL parsing
 * without making any network calls or Stronghold writes.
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
