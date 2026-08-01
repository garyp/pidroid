import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async () => {
  // Mock the bare minimum of Channel + invoke. The real v2 Channel API has
  // a no-argument constructor and an `onmessage` setter assigned by the
  // caller; we mirror that exactly.
  class FakeChannel<T> {
    onmessage: ((data: T) => void) | undefined;
  }
  return {
    invoke: vi.fn(),
    Channel: FakeChannel,
  };
});

// Mock the legacy Google-OAuth bearer-injection dependencies so the
// Anthropic-exclusion tests can prove the shim never even looks at a stored
// token for "anthropic" (defense-in-depth), while the Google regression test
// can drive the real injection path deterministically.
vi.mock("../src/oauth/refresh", () => {
  class OAuthRefreshError extends Error {
    constructor(public readonly providerId: string, message: string) {
      super(message);
      this.name = "OAuthRefreshError";
    }
  }
  return {
    getStoredOAuthTokenSet: vi.fn(),
    ensureFreshToken: vi.fn(),
    OAuthRefreshError,
  };
});

import { invoke, Channel } from "@tauri-apps/api/core";
import { getStoredOAuthTokenSet, ensureFreshToken } from "../src/oauth/refresh";
import { llmFetch, setLlmActiveProvider } from "../src/agent/llm-fetch";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;
const mockGetStoredOAuthTokenSet = getStoredOAuthTokenSet as ReturnType<typeof vi.fn>;
const mockEnsureFreshToken = ensureFreshToken as ReturnType<typeof vi.fn>;

afterEach(() => {
  // Reset the module-level activeProviderId between tests so one test's
  // provider selection can't leak into the next.
  setLlmActiveProvider(null);
  mockGetStoredOAuthTokenSet.mockReset();
  mockEnsureFreshToken.mockReset();
  mockInvoke.mockReset();
});

describe("llmFetch", () => {
  it("returns a Response built from headers + chunk events", async () => {
    let channel: Channel<any> | undefined;
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      channel = args.onEvent as Channel<any>;
      // Defer event emission until after the invoke promise is awaited.
      queueMicrotask(() => {
        channel!.onmessage!({ kind: "headers", status: 200, headers: { "content-type": "text/event-stream" } });
        channel!.onmessage!({ kind: "chunk", data: Array.from(new TextEncoder().encode("hello ")) });
        channel!.onmessage!({ kind: "chunk", data: Array.from(new TextEncoder().encode("world")) });
        channel!.onmessage!({ kind: "end" });
      });
    });

    const response = await llmFetch("https://api.anthropic.com/v1/messages", {
      method: "POST",
      headers: { "x-api-key": "secret" },
      body: JSON.stringify({ ping: 1 }),
    });

    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toBe("text/event-stream");

    const text = await response.text();
    expect(text).toBe("hello world");
  });

  it("rejects with the message from an error event", async () => {
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      const ch = args.onEvent as Channel<any>;
      queueMicrotask(() => {
        ch.onmessage!({ kind: "error", message: "boom" });
      });
    });
    await expect(llmFetch("https://api.anthropic.com/x", { method: "GET" })).rejects.toThrow("boom");
  });

  /**
   * Captures the headers `llmFetch` actually sends to `llm_request` (i.e.
   * post bearer-injection) by driving a minimal headers+end event sequence.
   */
  function captureSentHeaders(): { headers: Record<string, string> | undefined } {
    const result: { headers: Record<string, string> | undefined } = { headers: undefined };
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      result.headers = args.req.headers;
      const ch = args.onEvent as Channel<any>;
      queueMicrotask(() => {
        ch.onmessage!({ kind: "headers", status: 200, headers: {} });
        ch.onmessage!({ kind: "end" });
      });
    });
    return result;
  }

  // --- Task 7: Anthropic bearer shim retirement -----------------------------

  it("does not inject an Authorization header for anthropic, even if the legacy OAuth store has a token (shim is inert for anthropic)", async () => {
    setLlmActiveProvider("anthropic");
    // Defense-in-depth: even if getStoredOAuthTokenSet somehow resolved a
    // token for "anthropic", the shim must not consult it — Anthropic's
    // bearer comes from ModelRuntime.getAuth via the SDK-set header, not
    // from this legacy path.
    mockGetStoredOAuthTokenSet.mockResolvedValue({
      accessToken: "should-never-be-used",
      refreshToken: null,
      expiresAt: Date.now() + 999_999,
    });
    const sent = captureSentHeaders();

    // Simulate the Anthropic SDK having already set its own bearer header
    // (from `ModelRuntime.getAuth`) before the request reaches llmFetch.
    await llmFetch("https://api.anthropic.com/v1/messages", {
      method: "POST",
      headers: { authorization: "Bearer sk-ant-oat-set-by-sdk" },
    });

    expect(sent.headers?.authorization).toBe("Bearer sk-ant-oat-set-by-sdk");
    expect(mockGetStoredOAuthTokenSet).not.toHaveBeenCalled();
    expect(mockEnsureFreshToken).not.toHaveBeenCalled();
  });

  it("passes through requests with no Authorization header at all for anthropic (does not add one)", async () => {
    setLlmActiveProvider("anthropic");
    const sent = captureSentHeaders();

    await llmFetch("https://api.anthropic.com/v1/messages", {
      method: "POST",
      headers: { "x-api-key": "should-be-untouched" },
    });

    expect(sent.headers?.authorization).toBeUndefined();
    expect(sent.headers?.["x-api-key"]).toBe("should-be-untouched");
  });

  it("still injects a fresh OAuth bearer token for google (regression — unaffected by the anthropic exclusion)", async () => {
    setLlmActiveProvider("google");
    mockGetStoredOAuthTokenSet.mockResolvedValue({
      accessToken: "stale-token",
      refreshToken: "refresh-token",
      expiresAt: Date.now() + 999_999,
    });
    mockEnsureFreshToken.mockResolvedValue("fresh-google-token");
    const sent = captureSentHeaders();

    await llmFetch("https://generativelanguage.googleapis.com/v1/models", {
      method: "POST",
      headers: {},
    });

    expect(sent.headers?.authorization).toBe("Bearer fresh-google-token");
    expect(mockEnsureFreshToken).toHaveBeenCalledWith("google");
  });

  // --- Model-catalog routing -------------------------------------------------

  it("routes a pi.dev model-catalog GET to model_catalog_fetch instead of llm_request", async () => {
    mockInvoke.mockImplementation(async (cmd: string, _args: any) => {
      expect(cmd).toBe("model_catalog_fetch");
      return { status: 200, body: JSON.stringify({ models: [] }) };
    });

    const response = await llmFetch("https://pi.dev/api/models/providers/anthropic", {
      headers: { accept: "application/json", "user-agent": "pi/1.0" },
    });

    expect(mockInvoke).toHaveBeenCalledWith("model_catalog_fetch", { providerId: "anthropic" });
    expect(response.status).toBe(200);
    expect(await response.json()).toEqual({ models: [] });
  });

  it("passes a percent-decoded provider id and never calls llm_request for a catalog URL", async () => {
    mockInvoke.mockResolvedValue({ status: 404, body: "" });

    const response = await llmFetch("https://pi.dev/api/models/providers/pidroid-local");

    expect(mockInvoke).toHaveBeenCalledWith("model_catalog_fetch", { providerId: "pidroid-local" });
    expect(mockInvoke).not.toHaveBeenCalledWith("llm_request", expect.anything());
    expect(response.status).toBe(404);
  });

  it("does not consult the OAuth-bearer shim for a catalog request even when a provider is active", async () => {
    setLlmActiveProvider("google");
    mockGetStoredOAuthTokenSet.mockResolvedValue({
      accessToken: "should-never-be-attached-to-pi-dev",
      refreshToken: "refresh-token",
      expiresAt: Date.now() + 999_999,
    });
    mockInvoke.mockResolvedValue({ status: 200, body: "{}" });

    await llmFetch("https://pi.dev/api/models/providers/google");

    expect(mockGetStoredOAuthTokenSet).not.toHaveBeenCalled();
    expect(mockEnsureFreshToken).not.toHaveBeenCalled();
    // Only the provider id reaches Rust — no headers argument at all, so
    // there is nothing a bearer token could have been smuggled inside.
    expect(mockInvoke).toHaveBeenCalledWith("model_catalog_fetch", { providerId: "google" });
  });

  it("accepts a URL instance, matching how withRemoteCatalog actually calls fetch()", async () => {
    mockInvoke.mockResolvedValue({ status: 200, body: "[]" });

    const response = await llmFetch(new URL("/api/models/providers/openai", "https://pi.dev"));

    expect(mockInvoke).toHaveBeenCalledWith("model_catalog_fetch", { providerId: "openai" });
    expect(await response.json()).toEqual([]);
  });

  it("does not treat a different host as a catalog request even with a matching path", async () => {
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      const ch = args.onEvent as Channel<any>;
      queueMicrotask(() => {
        ch.onmessage!({ kind: "headers", status: 200, headers: {} });
        ch.onmessage!({ kind: "end" });
      });
    });

    await llmFetch("https://evil.example.com/api/models/providers/anthropic");

    expect(mockInvoke).toHaveBeenCalledWith("llm_request", expect.anything());
  });
});
