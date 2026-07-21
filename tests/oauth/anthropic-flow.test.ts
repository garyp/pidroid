import { describe, expect, it, vi } from "vitest";
import type { AuthInteraction } from "@earendil-works/pi-ai";
import { createAnthropicOAuthFlow } from "../../src/oauth/anthropic-flow";

/** Fake PKCE dep — deterministic verifier/challenge, no real crypto needed. */
const fakePkce = async () => ({ verifier: "verifier123", challenge: "challenge_abc" });

describe("createAnthropicOAuthFlow", () => {
  describe("login", () => {
    it("notifies auth_url, prompts manual_code, exchanges, returns an oauth credential", async () => {
      const calls: string[] = [];
      const notify = vi.fn((e: { type: string }) => {
        calls.push(`notify:${e.type}`);
      });
      const prompt = vi.fn(async (p: { type: string }) => {
        calls.push(`prompt:${p.type}`);
        return "authcode123";
      });
      const interaction = { notify, prompt } as unknown as AuthInteraction;

      const exchange = vi.fn().mockResolvedValue({ access: "sk-ant-oat-x", refresh: "r", expires: 9_999_999_999_000 });
      const flow = createAnthropicOAuthFlow({ exchange, refresh: vi.fn(), pkce: fakePkce });

      const cred = await flow.login(interaction);

      expect(cred).toMatchObject({ type: "oauth", access: "sk-ant-oat-x", refresh: "r", expires: 9_999_999_999_000 });
      expect(calls).toEqual(["notify:auth_url", "prompt:manual_code"]);

      // The authorize URL notified must carry the PKCE challenge + pidroid redirect + a state param.
      const notifiedEvent = notify.mock.calls[0][0] as { type: string; url: string };
      expect(notifiedEvent.type).toBe("auth_url");
      const url = new URL(notifiedEvent.url);
      expect(url.searchParams.get("code_challenge")).toBe("challenge_abc");
      expect(url.searchParams.get("code_challenge_method")).toBe("S256");
      expect(url.searchParams.get("redirect_uri")).toBe("pidroid://oauth-callback");
      expect(url.searchParams.get("response_type")).toBe("code");
      expect(url.searchParams.get("state")).toBeTruthy();
      expect(url.searchParams.get("code")).toBe("true");

      // The exchange call must carry the code from the prompt, the state generated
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
      const notify = vi.fn();
      let capturedState = "";
      const prompt = vi.fn(async () => {
        // Grab the state that was embedded in the notified auth_url so the pasted
        // redirect URL echoes back a matching state (as a real IdP redirect would).
        const notifiedUrl = new URL((notify.mock.calls[0][0] as { url: string }).url);
        capturedState = notifiedUrl.searchParams.get("state")!;
        return `pidroid://oauth-callback?code=pastedcode&state=${capturedState}`;
      });
      const interaction = { notify, prompt } as unknown as AuthInteraction;
      const exchange = vi.fn().mockResolvedValue({ access: "sk-ant-oat-y", refresh: "r2", expires: 1 });
      const flow = createAnthropicOAuthFlow({ exchange, refresh: vi.fn(), pkce: fakePkce });

      await flow.login(interaction);

      expect(exchange).toHaveBeenCalledWith({
        code: "pastedcode",
        state: capturedState,
        verifier: "verifier123",
        redirectUri: "pidroid://oauth-callback",
      });
    });

    it("throws on state mismatch (CSRF) when the pasted redirect URL carries the wrong state", async () => {
      const notify = vi.fn();
      const prompt = vi.fn(async () => "pidroid://oauth-callback?code=pastedcode&state=wrong-state");
      const interaction = { notify, prompt } as unknown as AuthInteraction;
      const exchange = vi.fn();
      const flow = createAnthropicOAuthFlow({ exchange, refresh: vi.fn(), pkce: fakePkce });

      await expect(flow.login(interaction)).rejects.toThrow(/state/i);
      expect(exchange).not.toHaveBeenCalled();
    });

    it("throws when no authorization code can be found in the pasted input", async () => {
      const notify = vi.fn();
      const prompt = vi.fn(async () => "");
      const interaction = { notify, prompt } as unknown as AuthInteraction;
      const exchange = vi.fn();
      const flow = createAnthropicOAuthFlow({ exchange, refresh: vi.fn(), pkce: fakePkce });

      await expect(flow.login(interaction)).rejects.toThrow(/code/i);
      expect(exchange).not.toHaveBeenCalled();
    });
  });

  describe("toAuth", () => {
    it("returns { apiKey: access } (Bearer handled by the provider)", async () => {
      const flow = createAnthropicOAuthFlow({ exchange: vi.fn(), refresh: vi.fn(), pkce: fakePkce });
      await expect(
        flow.toAuth({ type: "oauth", access: "sk-ant-oat-x", refresh: "r", expires: 1 }),
      ).resolves.toEqual({ apiKey: "sk-ant-oat-x" });
    });
  });

  describe("refresh", () => {
    it("calls the injected (Rust-routed) refresh and returns the rotated credential", async () => {
      const refresh = vi.fn().mockResolvedValue({ access: "sk-ant-oat-new", refresh: "r2", expires: 123 });
      const flow = createAnthropicOAuthFlow({ exchange: vi.fn(), refresh, pkce: fakePkce });
      const out = await flow.refresh({ type: "oauth", access: "old", refresh: "r", expires: 0 });
      expect(out).toMatchObject({ type: "oauth", access: "sk-ant-oat-new", refresh: "r2", expires: 123 });
      expect(refresh).toHaveBeenCalledWith({ refreshToken: "r" });
    });

    it("falls back to the prior refresh token when the response omits rotation", async () => {
      const refresh = vi.fn().mockResolvedValue({ access: "sk-ant-oat-new", expires: 123 });
      const flow = createAnthropicOAuthFlow({ exchange: vi.fn(), refresh, pkce: fakePkce });
      const out = await flow.refresh({ type: "oauth", access: "old", refresh: "r", expires: 0 });
      expect(out).toMatchObject({ type: "oauth", access: "sk-ant-oat-new", refresh: "r", expires: 123 });
    });
  });

  describe("name / loginLabel", () => {
    it("exposes the display name and login label", () => {
      const flow = createAnthropicOAuthFlow({ exchange: vi.fn(), refresh: vi.fn(), pkce: fakePkce });
      expect(flow.name).toBe("Claude");
      expect(flow.loginLabel).toBe("Sign in with Claude");
    });
  });
});
