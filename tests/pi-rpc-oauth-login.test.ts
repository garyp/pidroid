/**
 * Unit tests for the `login_provider`/`logout_provider` Pi RPC commands.
 *
 * `login_provider` drives `ModelRuntime.login(provider, "oauth",
 * createPiDroidAuthInteraction(requestUI))` — the interaction's notify/prompt
 * calls issue `oauth_interaction` UI-requests over the same
 * extension_ui_request/response channel used by approvals (see
 * src/agent/auth-interaction.ts and src/agent/pi-rpc-server.ts's `requestUI`).
 *
 * Two kinds of coverage here:
 *   1. Dispatch-level: a fake modelRuntime asserts login_provider/logout_provider
 *      call ModelRuntime.login/logout with the right arguments and that the
 *      server returns/acks correctly.
 *   2. Wiring-level: a fake modelRuntime.login that actually INVOKES the
 *      AuthInteraction it's given (mirroring what ModelRuntime.login really
 *      does internally), verifying the resulting extension_ui_request wire
 *      messages have the exact `{ kind, ... }` shape auth-interaction.ts
 *      produces (and, per Task 5's note, no leftover duplicate `type` key on
 *      notify's payload).
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";
import { handleOAuthInteraction } from "../src/ui/extension-ui-handlers";
import { cancelManualCodeCapture, hasPendingManualCodeCapture } from "../src/lib/oauth-interaction-bridge";

vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  readFileSync: vi.fn().mockReturnValue(new Uint8Array(0)),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

function makeFakeSession(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-oauth-login-test",
    messages: [],
    sessionManager: {
      getLeafId: vi.fn().mockReturnValue("leaf-1"),
      getSessionDir: vi.fn().mockReturnValue("/sessions"),
    },
    subscribe: vi.fn().mockReturnValue(() => {}),
    prompt: vi.fn().mockResolvedValue(undefined),
    abort: vi.fn().mockResolvedValue(undefined),
    setModel: vi.fn().mockResolvedValue(undefined),
    setSessionName: vi.fn(),
    compact: vi.fn().mockResolvedValue({}),
    setAutoCompactionEnabled: vi.fn(),
    steer: vi.fn().mockResolvedValue(undefined),
    followUp: vi.fn().mockResolvedValue(undefined),
    clearQueue: vi.fn(),
    setSteeringMode: vi.fn(),
    setFollowUpMode: vi.fn(),
    setAutoRetryEnabled: vi.fn(),
    abortRetry: vi.fn(),
    cycleModel: vi.fn().mockResolvedValue(undefined),
    setThinkingLevel: vi.fn(),
    cycleThinkingLevel: vi.fn(),
    getSessionStats: vi.fn().mockReturnValue({}),
    exportToJsonl: vi.fn(),
    exportToHtml: vi.fn().mockResolvedValue(""),
    modelRuntime: { getModel: vi.fn().mockReturnValue(undefined) },
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}) },
    settingsManager: {
      getDefaultModel: vi.fn().mockReturnValue("claude-opus"),
      getDefaultProvider: vi.fn().mockReturnValue("anthropic"),
      getDefaultThinkingLevel: vi.fn().mockReturnValue("medium"),
      getCompactionEnabled: vi.fn().mockReturnValue(true),
      getRetryEnabled: vi.fn().mockReturnValue(false),
    },
    ...overrides,
  } as any;
}

function makeFakeRuntime(session: ReturnType<typeof makeFakeSession>) {
  return {
    session,
    cwd: "/project",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

// ---------------------------------------------------------------------------
// Dispatch-level: login_provider / logout_provider call ModelRuntime correctly
// ---------------------------------------------------------------------------

describe("login_provider", () => {
  it("calls modelRuntime.login(provider, 'oauth', <AuthInteraction>) and returns { ok: true, provider }", async () => {
    const credential = { type: "oauth", access: "tok", refresh: "rtok", expires: Date.now() + 1000 };
    const modelRuntime = {
      login: vi.fn().mockResolvedValue(credential),
      logout: vi.fn().mockResolvedValue(undefined),
    };
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    const result = await client.loginProvider("anthropic");

    expect(modelRuntime.login).toHaveBeenCalledTimes(1);
    const [provider, type, interaction] = modelRuntime.login.mock.calls[0]!;
    expect(provider).toBe("anthropic");
    expect(type).toBe("oauth");
    // The passed AuthInteraction must be the real bridge, not a stub —
    // structurally it exposes notify()/prompt().
    expect(typeof interaction.notify).toBe("function");
    expect(typeof interaction.prompt).toBe("function");

    // The resolved Credential's raw tokens must NOT leak onto the wire —
    // LoginProviderResult is a minimal { ok, provider } shape.
    expect(result).toEqual({ ok: true, provider: "anthropic" });
    expect(result).not.toHaveProperty("access");
    expect(result).not.toHaveProperty("refresh");
  });

  it("fails loudly when modelRuntime is not configured", async () => {
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.loginProvider("anthropic")).rejects.toThrow("modelRuntime not configured");
  });

  it("fails loudly when provider is an empty string", async () => {
    const modelRuntime = { login: vi.fn(), logout: vi.fn() };
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    await expect(client.loginProvider("")).rejects.toThrow("provider must be a non-empty string");
    expect(modelRuntime.login).not.toHaveBeenCalled();
  });

  it("propagates a rejection from modelRuntime.login (e.g. user cancelled) without wrapping", async () => {
    const modelRuntime = {
      login: vi.fn().mockRejectedValue(new Error("OAuth interaction cancelled")),
      logout: vi.fn(),
    };
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    await expect(client.loginProvider("anthropic")).rejects.toThrow("OAuth interaction cancelled");
  });
});

describe("logout_provider", () => {
  it("calls modelRuntime.logout(provider) and acks", async () => {
    const modelRuntime = { login: vi.fn(), logout: vi.fn().mockResolvedValue(undefined) };
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    await client.logoutProvider("anthropic");

    expect(modelRuntime.logout).toHaveBeenCalledWith("anthropic");
  });

  it("fails loudly when modelRuntime is not configured", async () => {
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime });
    const client = new PiRpcClient(port1 as any);

    await expect(client.logoutProvider("anthropic")).rejects.toThrow("modelRuntime not configured");
  });

  it("fails loudly when provider is an empty string", async () => {
    const modelRuntime = { login: vi.fn(), logout: vi.fn() };
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    await expect(client.logoutProvider("")).rejects.toThrow("provider must be a non-empty string");
    expect(modelRuntime.logout).not.toHaveBeenCalled();
  });
});

// ---------------------------------------------------------------------------
// Wiring-level: modelRuntime.login actually drives the AuthInteraction,
// verifying the real oauth_interaction wire shape end-to-end.
// ---------------------------------------------------------------------------

describe("login_provider end-to-end wiring (real AuthInteraction -> requestUI -> client)", () => {
  it("notify(auth_url) and prompt(manual_code) reach the client as oauth_interaction requests with the exact wire shape", async () => {
    const seenRequests: Array<{ method: string; params: unknown }> = [];

    const modelRuntime = {
      login: vi.fn(async (_provider: string, _type: string, interaction: any) => {
        interaction.notify({ type: "auth_url", url: "https://claude.ai/oauth/authorize?x=1" });
        const code = await interaction.prompt({ type: "manual_code", message: "Paste the authorization code" });
        expect(code).toBe("pidroid://oauth-callback?code=abc&state=xyz");
        return { type: "oauth", access: "tok", refresh: "rtok", expires: Date.now() };
      }),
      logout: vi.fn(),
    };
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    client.setExtensionUIHandler(async (method, params) => {
      seenRequests.push({ method, params });
      if ((params as any).kind === "auth_url") {
        return { ok: true, value: null };
      }
      if ((params as any).kind === "manual_code") {
        return { ok: true, value: { code: "pidroid://oauth-callback?code=abc&state=xyz" } };
      }
      throw new Error(`unexpected oauth_interaction kind: ${(params as any).kind}`);
    });

    const result = await client.loginProvider("anthropic");
    expect(result).toEqual({ ok: true, provider: "anthropic" });

    expect(seenRequests).toHaveLength(2);
    expect(seenRequests[0]!.method).toBe("oauth_interaction");
    // notify(auth_url): `kind` is the sole discriminator — no leftover `type`
    // duplicate (Task 5's cleanup of auth-interaction.ts's notify()).
    expect(seenRequests[0]!.params).toEqual({
      kind: "auth_url",
      url: "https://claude.ai/oauth/authorize?x=1",
    });
    expect(seenRequests[0]!.params).not.toHaveProperty("type");

    expect(seenRequests[1]!.method).toBe("oauth_interaction");
    expect(seenRequests[1]!.params).toEqual({
      kind: "manual_code",
      message: "Paste the authorization code",
    });
    expect(seenRequests[1]!.params).not.toHaveProperty("type");
  });
});

// ---------------------------------------------------------------------------
// Cancellation: an abandoned "Sign in with Claude" login must reject, not
// hang forever. Reproduces the Task 5 review finding end-to-end through the
// REAL main-thread oauth_interaction handler (handleOAuthInteraction) and
// the real oauth-interaction-bridge, not a mocked extension UI handler —
// this is what actually owns the pending manual_code deep-link capture in
// production.
// ---------------------------------------------------------------------------

describe("login_provider cancellation (no hang on an abandoned login)", () => {
  afterEach(() => {
    // Guard against a leftover pending capture leaking into another test if
    // an assertion above throws before the capture is consumed/cancelled.
    cancelManualCodeCapture("test cleanup");
  });

  it("cancelManualCodeCapture() rejects a pending login_provider instead of hanging", async () => {
    const modelRuntime = {
      login: vi.fn(async (_provider: string, _type: string, interaction: any) => {
        interaction.notify({ type: "auth_url", url: "https://claude.ai/oauth/authorize?x=1" });
        // This is the exact call site that hangs forever (pre-fix) if the
        // user abandons the browser and nothing ever settles the pending
        // manual_code capture.
        return interaction.prompt({ type: "manual_code", message: "Paste the authorization code" });
      }),
      logout: vi.fn(),
    };
    const runtime = makeFakeRuntime(makeFakeSession());
    const { port1, port2 } = createInMemoryChannel();
    createPiRpcServer({ port: port2 as any, runtime, modelRuntime: modelRuntime as any });
    const client = new PiRpcClient(port1 as any);

    // The real main-thread handler — not a stub — so `manual_code` actually
    // arms oauth-interaction-bridge.ts's pending capture, exactly as it does
    // when driven by ExtensionUIHost in the running app.
    client.setExtensionUIHandler(async (_method, params) => handleOAuthInteraction(params as any));

    const loginPromise = client.loginProvider("anthropic");

    // Wait for the manual_code prompt to actually arm the deep-link capture —
    // mirrors the real timing: the browser is open, the worker is blocked
    // inside prompt() waiting for a pidroid://oauth-callback deep link.
    await vi.waitFor(() => expect(hasPendingManualCodeCapture()).toBe(true));

    // Simulate the user abandoning the browser tab and never completing
    // sign-in: the reachable production cancel trigger (Task 6's future
    // Cancel action, or App.tsx's deep-link-teardown safety net) calls this.
    cancelManualCodeCapture("user abandoned the browser");

    // Must reject — not hang — and not be wrapped in a generic RPC error.
    await expect(loginPromise).rejects.toThrow(/cancel/i);
    expect(hasPendingManualCodeCapture()).toBe(false);
  });
});
