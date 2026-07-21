import { describe, it, expect, vi } from "vitest";
import { createPiDroidAuthInteraction, OAUTH_UI_METHOD } from "../../src/agent/auth-interaction";

describe("createPiDroidAuthInteraction", () => {
  it("notify(auth_url) issues an oauth UI-request to open the browser", async () => {
    const requestUI = vi.fn().mockResolvedValue({ result: "ok" });
    const ai = createPiDroidAuthInteraction(requestUI);
    ai.notify({ type: "auth_url", url: "https://claude.ai/oauth/authorize?x=1" });
    expect(requestUI).toHaveBeenCalledWith(
      expect.stringMatching(/oauth/i),
      expect.objectContaining({ kind: "auth_url", url: "https://claude.ai/oauth/authorize?x=1" }),
    );
    // Uses the shared OAUTH_UI_METHOD constant, not just a method that happens to match /oauth/i.
    expect(requestUI.mock.calls[0]?.[0]).toBe(OAUTH_UI_METHOD);
  });

  it("prompt(manual_code) resolves with the captured code from the main thread", async () => {
    const requestUI = vi.fn().mockResolvedValue({ code: "authcode123" });
    const ai = createPiDroidAuthInteraction(requestUI);
    const code = await ai.prompt({ type: "manual_code", message: "waiting for redirect" });
    expect(code).toBe("authcode123");
    expect(requestUI).toHaveBeenCalledWith(
      expect.stringMatching(/oauth/i),
      expect.objectContaining({ kind: "manual_code" }),
    );
  });

  it("prompt rejects when the main thread reports cancellation", async () => {
    const requestUI = vi.fn().mockResolvedValue({ cancelled: true });
    const ai = createPiDroidAuthInteraction(requestUI);
    await expect(ai.prompt({ type: "manual_code", message: "x" })).rejects.toThrow();
  });

  it("prompt(select) resolves with the selected option's value", async () => {
    const requestUI = vi.fn().mockResolvedValue({ value: "opt-1" });
    const ai = createPiDroidAuthInteraction(requestUI);
    const picked = await ai.prompt({
      type: "select",
      message: "Choose an account",
      options: [{ id: "opt-1", label: "Personal" }],
    });
    expect(picked).toBe("opt-1");
    expect(requestUI).toHaveBeenCalledWith(
      expect.stringMatching(/oauth/i),
      expect.objectContaining({ kind: "select", options: [{ id: "opt-1", label: "Personal" }] }),
    );
  });

  it("prompt rejects when the main thread returns neither code nor value", async () => {
    const requestUI = vi.fn().mockResolvedValue({});
    const ai = createPiDroidAuthInteraction(requestUI);
    await expect(ai.prompt({ type: "manual_code", message: "x" })).rejects.toThrow();
  });

  it("prompt strips AbortSignal from the wire params (not structured-cloneable across postMessage)", async () => {
    const requestUI = vi.fn().mockResolvedValue({ code: "authcode123" });
    const ai = createPiDroidAuthInteraction(requestUI);
    const controller = new AbortController();
    await ai.prompt({ type: "manual_code", message: "waiting", signal: controller.signal });
    const params = requestUI.mock.calls[0]?.[1] as Record<string, unknown>;
    expect(params).not.toHaveProperty("signal");
    expect(params).toMatchObject({ kind: "manual_code", message: "waiting" });
  });

  it("prompt rejects immediately if the per-prompt signal is already aborted", async () => {
    const requestUI = vi.fn().mockReturnValue(new Promise(() => {})); // never resolves
    const ai = createPiDroidAuthInteraction(requestUI);
    const controller = new AbortController();
    controller.abort();
    await expect(
      ai.prompt({ type: "manual_code", message: "x", signal: controller.signal }),
    ).rejects.toThrow();
  });

  it("prompt rejects when the per-prompt signal aborts before the main thread responds", async () => {
    const requestUI = vi.fn().mockReturnValue(new Promise(() => {})); // never resolves
    const ai = createPiDroidAuthInteraction(requestUI);
    const controller = new AbortController();
    const pending = ai.prompt({ type: "manual_code", message: "x", signal: controller.signal });
    controller.abort();
    await expect(pending).rejects.toThrow();
  });

  it("notify does not throw synchronously and does not surface a rejection when requestUI fails", async () => {
    const requestUI = vi.fn().mockRejectedValue(new Error("main thread unavailable"));
    const ai = createPiDroidAuthInteraction(requestUI);
    expect(() => ai.notify({ type: "info", message: "hello" })).not.toThrow();
    // Let the rejected promise's microtask settle; if notify() didn't swallow it,
    // vitest/node would report an unhandled rejection for this test file.
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

  it("passes an overall AbortSignal through as AuthInteraction.signal when supplied via opts", () => {
    const requestUI = vi.fn().mockResolvedValue({ code: "x" });
    const controller = new AbortController();
    const ai = createPiDroidAuthInteraction(requestUI, { signal: controller.signal });
    expect(ai.signal).toBe(controller.signal);
  });
});
