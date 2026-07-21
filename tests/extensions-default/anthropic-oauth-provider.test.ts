/**
 * Unit tests for `anthropicOAuthProviderFactory` (doc-path revision of Task 4).
 *
 * Per `node_modules/@earendil-works/pi-coding-agent/docs/custom-provider.md`
 * ("Registering Providers" / "OAuth Support"), the sanctioned way to register
 * a provider is an extension factory calling `pi.registerProvider(id, config)`.
 * These tests only verify the wiring — that the factory, given a fake `pi`,
 * calls `pi.registerProvider("anthropic", { oauth })` with an `oauth` object
 * built by `createAnthropicOAuthConfig`. `createAnthropicOAuthConfig`'s own
 * login/refresh/PKCE internals are already covered by
 * `tests/oauth/token-http.test.ts` and are not re-tested here.
 */
import { describe, it, expect, vi } from "vitest";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { anthropicOAuthProviderFactory } from "../../src/extensions-default/anthropic-oauth-provider";

describe("anthropicOAuthProviderFactory", () => {
  it("registers the anthropic provider via pi.registerProvider with an oauth config", () => {
    const registerProvider = vi.fn();
    const fakePi = { registerProvider } as unknown as ExtensionAPI;

    const factory = anthropicOAuthProviderFactory({
      exchange: vi.fn(),
      refresh: vi.fn(),
      pkce: vi.fn(),
    });
    factory(fakePi);

    expect(registerProvider).toHaveBeenCalledTimes(1);
    const [providerId, config] = registerProvider.mock.calls[0];
    expect(providerId).toBe("anthropic");
    expect(config).toHaveProperty("oauth");
    // models/api/streamSimple/baseUrl/apiKey deliberately absent so the
    // built-in Anthropic catalog + transport is inherited.
    expect(config).not.toHaveProperty("models");
    expect(config).not.toHaveProperty("api");
    expect(config).not.toHaveProperty("baseUrl");
  });

  it("wires config.oauth.getApiKey to return the OAuth access token", () => {
    const registerProvider = vi.fn();
    const fakePi = { registerProvider } as unknown as ExtensionAPI;

    const factory = anthropicOAuthProviderFactory({
      exchange: vi.fn(),
      refresh: vi.fn(),
      pkce: vi.fn(),
    });
    factory(fakePi);

    const [, config] = registerProvider.mock.calls[0];
    expect(typeof config.oauth.name).toBe("string");
    expect(config.oauth.name.length).toBeGreaterThan(0);
    expect(
      config.oauth.getApiKey({ access: "sk-ant-oat-x", refresh: "r", expires: 0 }),
    ).toBe("sk-ant-oat-x");
  });
});
