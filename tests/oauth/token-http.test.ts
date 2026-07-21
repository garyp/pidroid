/**
 * Unit tests for the Rust-routed Anthropic OAuth token HTTP wrappers
 * (Task 4 of docs/superpowers/plans/2026-07-21-anthropic-oauth.md).
 *
 * `exchangeAnthropicCode`/`refreshAnthropicToken` are thin wrappers over the
 * existing generic `oauth_token_exchange`/`oauth_token_refresh` Tauri
 * commands (already used by the Google flow via
 * `src/oauth/callback-handler.ts`) — no new Rust surface. These tests mock
 * the Tauri `invoke` and assert the request shape (including `state` on the
 * exchange, since pi's real Anthropic exchange sends it — see
 * `node_modules/@earendil-works/pi-ai/dist/auth/oauth/anthropic.js`) and the
 * response-to-`{access,refresh,expires}` mapping consumed by
 * `src/oauth/anthropic-flow.ts`'s `CreateAnthropicOAuthConfigDeps`.
 *
 * The final describe block covers the worker-init registration shape per
 * the Task 4 instructions' fallback: worker.ts itself has no unit-testable
 * exports (side-effecting entry module, matching the existing pattern in
 * tests/worker-boot-model-resume.test.ts), so the `{oauth}` config that
 * `ModelRuntime.registerProvider("anthropic", {oauth})` receives is
 * reconstructed here from the same real building blocks worker.ts uses
 * (`createAnthropicOAuthConfig` + `generatePkcePair` + these two functions)
 * and asserted on directly. Full worker-side wiring is covered by
 * `npm run build` here and deferred to the Android suite (Task 9) per
 * AGENTS.md's mandatory-Android-verification rule for `src/agent/**`.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { ANTHROPIC_CLIENT_ID, ANTHROPIC_TOKEN_URL, createAnthropicOAuthConfig } from "../../src/oauth/anthropic-flow";
import { generatePkcePair } from "../../src/oauth/pkce";
import { exchangeAnthropicCode, refreshAnthropicToken } from "../../src/oauth/token-http";

const mockInvoke = vi.mocked(invoke);

beforeEach(() => {
  mockInvoke.mockReset();
});

// ── exchangeAnthropicCode ─────────────────────────────────────────────────────

describe("exchangeAnthropicCode", () => {
  it("calls oauth_token_exchange with the Anthropic token URL, client id, code, state, redirectUri, codeVerifier", async () => {
    mockInvoke.mockResolvedValue({
      access_token: "sk-ant-oat-x",
      refresh_token: "refresh-xyz",
      expires_in: 3600,
      token_type: "Bearer",
    });

    await exchangeAnthropicCode({
      code: "authcode123",
      state: "state-abc",
      verifier: "verifier-abc",
      redirectUri: "pidroid://oauth-callback",
    });

    expect(mockInvoke).toHaveBeenCalledWith("oauth_token_exchange", {
      tokenUrl: ANTHROPIC_TOKEN_URL,
      clientId: ANTHROPIC_CLIENT_ID,
      code: "authcode123",
      state: "state-abc",
      redirectUri: "pidroid://oauth-callback",
      codeVerifier: "verifier-abc",
    });
  });

  it("maps the Rust response to {access, refresh, expires}", async () => {
    const now = 1_700_000_000_000;
    vi.spyOn(Date, "now").mockReturnValue(now);
    mockInvoke.mockResolvedValue({
      access_token: "sk-ant-oat-x",
      refresh_token: "refresh-xyz",
      expires_in: 3600,
      token_type: "Bearer",
    });

    const result = await exchangeAnthropicCode({
      code: "authcode123",
      state: "state-abc",
      verifier: "verifier-abc",
      redirectUri: "pidroid://oauth-callback",
    });

    expect(result).toEqual({
      access: "sk-ant-oat-x",
      refresh: "refresh-xyz",
      expires: now + 3600 * 1000,
    });
    vi.restoreAllMocks();
  });

  it("fails fast when the response is missing refresh_token", async () => {
    mockInvoke.mockResolvedValue({
      access_token: "sk-ant-oat-x",
      expires_in: 3600,
      token_type: "Bearer",
    });

    await expect(
      exchangeAnthropicCode({
        code: "authcode123",
        state: "state-abc",
        verifier: "verifier-abc",
        redirectUri: "pidroid://oauth-callback",
      }),
    ).rejects.toThrow(/refresh_token/);
  });
});

// ── refreshAnthropicToken ─────────────────────────────────────────────────────

describe("refreshAnthropicToken", () => {
  it("calls oauth_token_refresh with the Anthropic token URL, client id, refreshToken", async () => {
    mockInvoke.mockResolvedValue({
      access_token: "sk-ant-oat-new",
      refresh_token: "refresh-new",
      expires_in: 3600,
      token_type: "Bearer",
    });

    await refreshAnthropicToken({ refreshToken: "refresh-old" });

    expect(mockInvoke).toHaveBeenCalledWith("oauth_token_refresh", {
      tokenUrl: ANTHROPIC_TOKEN_URL,
      clientId: ANTHROPIC_CLIENT_ID,
      refreshToken: "refresh-old",
    });
  });

  it("maps the Rust response to {access, refresh, expires}", async () => {
    const now = 1_700_000_000_000;
    vi.spyOn(Date, "now").mockReturnValue(now);
    mockInvoke.mockResolvedValue({
      access_token: "sk-ant-oat-new",
      refresh_token: "refresh-new",
      expires_in: 1800,
      token_type: "Bearer",
    });

    const result = await refreshAnthropicToken({ refreshToken: "refresh-old" });

    expect(result).toEqual({
      access: "sk-ant-oat-new",
      refresh: "refresh-new",
      expires: now + 1800 * 1000,
    });
    vi.restoreAllMocks();
  });

  it("leaves refresh undefined when the provider doesn't rotate it", async () => {
    mockInvoke.mockResolvedValue({
      access_token: "sk-ant-oat-new",
      expires_in: 3600,
      token_type: "Bearer",
    });

    const result = await refreshAnthropicToken({ refreshToken: "refresh-old" });

    expect(result.refresh).toBeUndefined();
    expect(result.access).toBe("sk-ant-oat-new");
  });
});

// ── worker-init registration shape ────────────────────────────────────────────
//
// Reconstructs the exact `{oauth}` config worker.ts builds and passes to
// `modelRuntime.registerProvider("anthropic", {oauth})`, using the same real
// building blocks (worker.ts itself is a side-effecting entry module with no
// unit-testable exports — see file doc comment above).

describe("Anthropic provider oauth config (as built at worker init)", () => {
  it("has name 'Claude' and getApiKey returns the stored access token", async () => {
    const config = createAnthropicOAuthConfig({
      exchange: exchangeAnthropicCode,
      refresh: refreshAnthropicToken,
      pkce: generatePkcePair,
    });

    expect(config.name).toBe("Claude");
    expect(config.getApiKey({ access: "sk-ant-oat-stored", refresh: "r", expires: 1 })).toBe(
      "sk-ant-oat-stored",
    );
  });
});
