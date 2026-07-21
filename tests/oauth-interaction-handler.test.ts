/**
 * Unit tests for the main-thread `oauth_interaction` UI-request handling:
 *   - src/lib/oauth-interaction-bridge.ts (arm/resolve/cancel the pending
 *     manual-code deep-link capture)
 *   - handleOAuthInteraction in src/ui/extension-ui-handlers.ts (the
 *     ExtensionUIHost-facing handler that opens the browser for `auth_url`
 *     and arms the capture for `manual_code`)
 *
 * These cover the handler logic without mounting App.tsx/ExtensionUIHost —
 * per Task 5's brief, full Playwright sign-in coverage (mounting the real
 * component tree + simulating a Tauri deep-link event) is Task 8.
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  armManualCodeCapture,
  beginManualCodeLogin,
  cancelManualCodeCapture,
  hasPendingManualCodeCapture,
  resolveManualCodeCapture,
} from "../src/lib/oauth-interaction-bridge";
import { handleOAuthInteraction } from "../src/ui/extension-ui-handlers";

afterEach(() => {
  // Tests may leave a capture armed if they don't consume it — clear module
  // state between tests so it can't leak into the next one. Also clear the
  // cancel-requested latch (cancelManualCodeCapture sets it) so it can't leak
  // into the next test's armManualCodeCapture() calls.
  cancelManualCodeCapture("test cleanup");
  beginManualCodeLogin();
});

describe("oauth-interaction-bridge", () => {
  it("resolveManualCodeCapture returns false when nothing is pending", () => {
    expect(hasPendingManualCodeCapture()).toBe(false);
    expect(resolveManualCodeCapture("pidroid://oauth-callback?code=x")).toBe(false);
  });

  it("armManualCodeCapture resolves with the URL passed to resolveManualCodeCapture", async () => {
    const pending = armManualCodeCapture();
    expect(hasPendingManualCodeCapture()).toBe(true);

    const consumed = resolveManualCodeCapture("pidroid://oauth-callback?code=abc123&state=xyz");
    expect(consumed).toBe(true);
    expect(hasPendingManualCodeCapture()).toBe(false);

    await expect(pending).resolves.toBe("pidroid://oauth-callback?code=abc123&state=xyz");
  });

  it("a second resolveManualCodeCapture call for the same deep-link returns false (already consumed)", async () => {
    const pending = armManualCodeCapture();
    resolveManualCodeCapture("pidroid://oauth-callback?code=abc&state=xyz");
    await pending;

    expect(resolveManualCodeCapture("pidroid://oauth-callback?code=abc&state=xyz")).toBe(false);
  });

  it("arming a second capture cancels the first (superseded, resolves null)", async () => {
    const first = armManualCodeCapture();
    const second = armManualCodeCapture();

    await expect(first).resolves.toBeNull();
    resolveManualCodeCapture("pidroid://oauth-callback?code=x&state=y");
    await expect(second).resolves.toBe("pidroid://oauth-callback?code=x&state=y");
  });

  it("cancelManualCodeCapture resolves the pending capture with null (not a rejection)", async () => {
    const pending = armManualCodeCapture();
    cancelManualCodeCapture("login aborted");
    // Resolves (never rejects) so the caller — handleOAuthInteraction — can
    // turn this into a well-formed { cancelled: true } oauth_interaction
    // response instead of an opaque UI-request failure. See
    // oauth-interaction-bridge.ts's doc comment for why this must not reject.
    await expect(pending).resolves.toBeNull();
    expect(hasPendingManualCodeCapture()).toBe(false);
  });

  it("cancelManualCodeCapture is a no-op when nothing is pending", () => {
    expect(() => cancelManualCodeCapture()).not.toThrow();
  });

  // --- cancel-before-arm race (Task 6 review finding) ---------------------
  //
  // The UI shows the Cancel button synchronously on Sign-in click, but
  // arming the capture takes two postMessage round trips + PKCE. If Cancel
  // is clicked in that window, cancelManualCodeCapture() previously no-op'd
  // (nothing pending yet) and the capture then armed and stayed pending
  // forever — UI stuck at "Signing in… [Cancel]". A cancel-requested latch,
  // scoped to the current attempt via beginManualCodeLogin(), fixes this.

  it("cancel-before-arm: a cancel requested before arming auto-cancels the capture as soon as it arms (does not stay pending)", async () => {
    beginManualCodeLogin();
    cancelManualCodeCapture("user cancelled before arm");
    expect(hasPendingManualCodeCapture()).toBe(false);

    const pending = armManualCodeCapture();
    // Must resolve immediately as cancelled, never entering a real pending
    // state — this is what makes the fix observable: no window where the UI
    // is stuck showing Cancel with nothing left for Cancel to do.
    expect(hasPendingManualCodeCapture()).toBe(false);
    await expect(pending).resolves.toBeNull();
  });

  it("a stale cancel-requested latch from a previous attempt does not auto-cancel a fresh login started via beginManualCodeLogin", async () => {
    // Simulate a cancel left over from an earlier/aborted attempt.
    cancelManualCodeCapture("stale cancel from a previous attempt");

    // A fresh, unrelated sign-in begins — this must clear the stale latch.
    beginManualCodeLogin();
    const pending = armManualCodeCapture();
    expect(hasPendingManualCodeCapture()).toBe(true);

    const consumed = resolveManualCodeCapture("pidroid://oauth-callback?code=fresh&state=z");
    expect(consumed).toBe(true);
    await expect(pending).resolves.toBe("pidroid://oauth-callback?code=fresh&state=z");
  });
});

describe("handleOAuthInteraction", () => {
  it("auth_url: invokes oauth_open_url with the given url and resolves ok", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const result = await handleOAuthInteraction(
      { kind: "auth_url", url: "https://claude.ai/oauth/authorize?x=1" },
      invokeFn as any,
    );
    expect(invokeFn).toHaveBeenCalledWith("oauth_open_url", { url: "https://claude.ai/oauth/authorize?x=1" });
    expect(result).toEqual({ ok: true, value: null });
  });

  it("auth_url: returns an error result when oauth_open_url rejects", async () => {
    const invokeFn = vi.fn().mockRejectedValue(new Error("opener failed"));
    const result = await handleOAuthInteraction(
      { kind: "auth_url", url: "https://claude.ai/oauth/authorize?x=1" },
      invokeFn as any,
    );
    expect(result.ok).toBe(false);
    expect((result as any).error).toContain("opener failed");
  });

  it("manual_code: arms the deep-link capture and resolves with the captured code once a deep link arrives", async () => {
    const invokeFn = vi.fn();
    const pending = handleOAuthInteraction({ kind: "manual_code", message: "Paste the code" }, invokeFn as any);

    // Simulate what App.tsx's deep-link subscription does when a
    // pidroid://oauth-callback URI arrives while this request is pending.
    expect(hasPendingManualCodeCapture()).toBe(true);
    const consumed = resolveManualCodeCapture("pidroid://oauth-callback?code=abc123&state=xyz");
    expect(consumed).toBe(true);

    const result = await pending;
    // The full callback URL is forwarded as `code` — the worker-side
    // Anthropic flow parses code+state out of it and validates state itself
    // (see oauth-interaction-bridge.ts's doc comment for why).
    expect(result).toEqual({ ok: true, value: { code: "pidroid://oauth-callback?code=abc123&state=xyz" } });
    expect(invokeFn).not.toHaveBeenCalled();
  });

  it("manual_code: resolves with a cancelled result (not an error) when the capture is cancelled", async () => {
    const pending = handleOAuthInteraction({ kind: "manual_code", message: "Paste the code" });
    cancelManualCodeCapture("user backed out");
    const result = await pending;
    // { ok: true, value: { cancelled: true } } — an in-band cancellation, not
    // a UI-request failure. createPiDroidAuthInteraction's prompt() rejects
    // on result.cancelled, so this is what makes an abandoned login reject
    // cleanly instead of hanging (see tests/pi-rpc-oauth-login.test.ts for
    // the full end-to-end no-hang assertion).
    expect(result).toEqual({ ok: true, value: { cancelled: true } });
  });

  it("unsupported kind returns an error result (matches ExtensionUIHost's unknown-method default)", async () => {
    const result = await handleOAuthInteraction({ kind: "device_code", userCode: "ABCD", verificationUri: "https://x" } as any);
    expect(result.ok).toBe(false);
    expect((result as any).error).toContain("device_code");
  });
});
