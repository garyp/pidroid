import { describe, expect, it, vi } from "vitest";
import { createAnthropicOAuthConfig } from "../../src/oauth/anthropic-flow";

/** Fake PKCE dep — deterministic verifier/challenge, no real crypto needed. */
const fakePkce = async () => ({ verifier: "verifier123", challenge: "challenge_abc" });

/** Minimal fake `OAuthLoginCallbacks` recording call order. `onManualCodeInput` resolves a
 * caller-supplied value so tests can drive both the bare-code and full-redirect-URL paths.
 * (Production only ever resolves this with the full redirect URL — see the state-hardening
 * tests below — but the parser itself still recognizes a bare code structurally.) */
function fakeCallbacks(manualCodeInput: () => Promise<string>) {
  const calls: string[] = [];
  const onAuth = vi.fn((_info: { url: string; instructions?: string }) => {
    calls.push("onAuth");
  });
  const onManualCodeInput = vi.fn(async () => {
    calls.push("onManualCodeInput");
    return manualCodeInput();
  });
  const onDeviceCode = vi.fn();
  const onPrompt = vi.fn(async () => "");
  const onSelect = vi.fn(async () => undefined);
  return { calls, onAuth, onManualCodeInput, onDeviceCode, onPrompt, onSelect };
}

describe("createAnthropicOAuthConfig", () => {
  describe("login", () => {
    it("calls onAuth then onManualCodeInput, exchanges, returns OAuthCredentials", async () => {
      // Resolves with the full redirect URL (code+state), matching what production always
      // forwards (see the "state is mandatory" tests below for why a bare code is no longer
      // accepted).
      const cb = fakeCallbacks(async () => {
        const info = cb.onAuth.mock.calls[0][0] as { url: string };
        const capturedState = new URL(info.url).searchParams.get("state")!;
        return `pidroid://oauth-callback?code=authcode123&state=${capturedState}`;
      });
      const exchange = vi.fn().mockResolvedValue({ access: "sk-ant-oat-x", refresh: "r", expires: 9_999_999_999_000 });
      const config = createAnthropicOAuthConfig({ exchange, refresh: vi.fn(), pkce: fakePkce });

      const cred = await config.login(cb);

      expect(cred).toEqual({ access: "sk-ant-oat-x", refresh: "r", expires: 9_999_999_999_000 });
      expect(cb.calls).toEqual(["onAuth", "onManualCodeInput"]);

      // The authorize URL passed to onAuth must carry the PKCE challenge + pidroid redirect + state.
      const info = cb.onAuth.mock.calls[0][0] as { url: string; instructions?: string };
      const url = new URL(info.url);
      expect(url.searchParams.get("code_challenge")).toBe("challenge_abc");
      expect(url.searchParams.get("code_challenge_method")).toBe("S256");
      expect(url.searchParams.get("redirect_uri")).toBe("pidroid://oauth-callback");
      expect(url.searchParams.get("response_type")).toBe("code");
      expect(url.searchParams.get("state")).toBeTruthy();
      expect(url.searchParams.get("code")).toBe("true");

      // The exchange call must carry the code from onManualCodeInput, the state generated
      // for this login attempt, the PKCE verifier, and the redirect_uri.
      const expectedState = url.searchParams.get("state");
      expect(exchange).toHaveBeenCalledWith({
        code: "authcode123",
        state: expectedState,
        verifier: "verifier123",
        redirectUri: "pidroid://oauth-callback",
      });
    });

    it("extracts code + state from a full redirect URL pasted by the user, and validates state matches", async () => {
      let capturedState = "";
      const cb = fakeCallbacks(async () => {
        const info = cb.onAuth.mock.calls[0][0] as { url: string };
        capturedState = new URL(info.url).searchParams.get("state")!;
        return `pidroid://oauth-callback?code=pastedcode&state=${capturedState}`;
      });
      const exchange = vi.fn().mockResolvedValue({ access: "sk-ant-oat-y", refresh: "r2", expires: 1 });
      const config = createAnthropicOAuthConfig({ exchange, refresh: vi.fn(), pkce: fakePkce });

      await config.login(cb);

      expect(exchange).toHaveBeenCalledWith({
        code: "pastedcode",
        state: capturedState,
        verifier: "verifier123",
        redirectUri: "pidroid://oauth-callback",
      });
    });

    it("throws on state mismatch (CSRF) when the pasted redirect URL carries the wrong state", async () => {
      const cb = fakeCallbacks(async () => "pidroid://oauth-callback?code=pastedcode&state=wrong-state");
      const exchange = vi.fn();
      const config = createAnthropicOAuthConfig({ exchange, refresh: vi.fn(), pkce: fakePkce });

      await expect(config.login(cb)).rejects.toThrow(/state/i);
      expect(exchange).not.toHaveBeenCalled();
    });

    it("throws when the pasted redirect URL omits state entirely (CSRF hardening: state is mandatory, not skip-when-absent)", async () => {
      // In production, `onManualCodeInput` is always resolved with the FULL captured
      // `pidroid://oauth-callback?code=...&state=...` deep-link URL — there is no bare-code
      // manual-paste UI (see `src/lib/oauth-interaction-bridge.ts` / `App.tsx`'s deep-link
      // handler, Task 5). A callback missing `state` entirely is therefore never legitimate
      // and must be rejected exactly like a mismatched state, not silently accepted.
      const cb = fakeCallbacks(async () => "pidroid://oauth-callback?code=pastedcode");
      const exchange = vi.fn();
      const config = createAnthropicOAuthConfig({ exchange, refresh: vi.fn(), pkce: fakePkce });

      await expect(config.login(cb)).rejects.toThrow(/state/i);
      expect(exchange).not.toHaveBeenCalled();
    });

    it("throws when a bare authorization code (no state) is pasted — bare-code paste has no state to validate", async () => {
      // The parser still recognizes a bare code structurally (no reachable production UI
      // exercises this today — kept only for parseAuthorizationInput's documented parity with
      // pi's own parser), but since `state` is now mandatory, a bare code can never complete
      // login. This pins that (safe) behavior rather than leaving it as an implicit consequence.
      const cb = fakeCallbacks(async () => "authcode123");
      const exchange = vi.fn();
      const config = createAnthropicOAuthConfig({ exchange, refresh: vi.fn(), pkce: fakePkce });

      await expect(config.login(cb)).rejects.toThrow(/state/i);
      expect(exchange).not.toHaveBeenCalled();
    });

    it("throws when no authorization code can be found in the pasted input", async () => {
      const cb = fakeCallbacks(async () => "");
      const exchange = vi.fn();
      const config = createAnthropicOAuthConfig({ exchange, refresh: vi.fn(), pkce: fakePkce });

      await expect(config.login(cb)).rejects.toThrow(/code/i);
      expect(exchange).not.toHaveBeenCalled();
    });

    it("throws a clear error when the callbacks don't support manual code input", async () => {
      const config = createAnthropicOAuthConfig({ exchange: vi.fn(), refresh: vi.fn(), pkce: fakePkce });
      const cb = {
        onAuth: vi.fn(),
        onDeviceCode: vi.fn(),
        onPrompt: vi.fn(async () => ""),
        onSelect: vi.fn(async () => undefined),
        // onManualCodeInput deliberately omitted (optional per OAuthLoginCallbacks).
      };

      await expect(config.login(cb as never)).rejects.toThrow(/manual code/i);
    });
  });

  describe("getApiKey", () => {
    it("returns the access token (Bearer handled by the built-in Anthropic provider)", () => {
      const config = createAnthropicOAuthConfig({ exchange: vi.fn(), refresh: vi.fn(), pkce: fakePkce });
      expect(config.getApiKey({ access: "sk-ant-oat-x", refresh: "r", expires: 1 })).toBe("sk-ant-oat-x");
    });
  });

  describe("refreshToken", () => {
    it("calls the injected (Rust-routed) refresh and returns the rotated credential", async () => {
      const refresh = vi.fn().mockResolvedValue({ access: "sk-ant-oat-new", refresh: "r2", expires: 123 });
      const config = createAnthropicOAuthConfig({ exchange: vi.fn(), refresh, pkce: fakePkce });
      const out = await config.refreshToken({ access: "old", refresh: "r", expires: 0 });
      expect(out).toEqual({ access: "sk-ant-oat-new", refresh: "r2", expires: 123 });
      expect(refresh).toHaveBeenCalledWith({ refreshToken: "r" });
    });

    it("falls back to the prior refresh token when the response omits rotation", async () => {
      const refresh = vi.fn().mockResolvedValue({ access: "sk-ant-oat-new", expires: 123 });
      const config = createAnthropicOAuthConfig({ exchange: vi.fn(), refresh, pkce: fakePkce });
      const out = await config.refreshToken({ access: "old", refresh: "r", expires: 0 });
      expect(out).toEqual({ access: "sk-ant-oat-new", refresh: "r", expires: 123 });
    });
  });

  describe("name", () => {
    it("exposes the display name", () => {
      const config = createAnthropicOAuthConfig({ exchange: vi.fn(), refresh: vi.fn(), pkce: fakePkce });
      expect(config.name).toBe("Claude");
    });
  });
});
