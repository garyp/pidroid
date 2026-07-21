/**
 * Bridges the `oauth_interaction` UI-request's `manual_code` prompt (issued by
 * the worker during `ModelRuntime.login` — see `src/agent/auth-interaction.ts`)
 * to PiDroid's EXISTING `pidroid://oauth-callback` deep-link capture in
 * `App.tsx`. This module owns no browser-launch or deep-link-subscription
 * machinery of its own — it is a small piece of shared state that lets two
 * otherwise-unconnected call sites talk to each other:
 *
 *   - `handleOAuthInteraction` (src/ui/extension-ui-handlers.ts), invoked from
 *     `ExtensionUIHost`, calls `armManualCodeCapture()` when a `manual_code`
 *     prompt arrives and awaits the returned promise.
 *   - `App.tsx`'s existing deep-link subscription calls
 *     `resolveManualCodeCapture(url)` with the raw `pidroid://oauth-callback`
 *     URL for every deep link it receives; if a capture is pending, this
 *     resolves it and the caller should NOT also route the link to
 *     `handleOAuthCallback` (PiDroid's Google-flow-specific handler).
 *
 * Why the full callback URL (not just the extracted `code`): the Anthropic
 * login flow (`src/oauth/anthropic-flow.ts`) validates the `state` query
 * parameter itself once the raw input reaches its `parseAuthorizationInput`
 * (it holds the expected `state` in a closure, generated inside the worker —
 * a different JS realm than this module, so this module doesn't have it to
 * check independently). Forwarding the full URL keeps `state` intact for that
 * check; forwarding a bare code would silently skip CSRF validation.
 *
 * Deliberately NOT the same mechanism as `src/oauth/flow.ts`'s
 * `inFlightMap`/`consumeInFlightState` — that machinery is Google-flow-specific
 * (registered by `src/oauth/google.ts`) and Anthropic's flow never registers
 * into it; reusing it here would either throw "no in-flight authorization" (no
 * concurrent Google flow) or clear an unrelated in-flight Google flow.
 */

interface PendingManualCodeCapture {
  /** `null` means the capture was cancelled rather than resolved with a URL. */
  resolve: (url: string | null) => void;
}

let pending: PendingManualCodeCapture | null = null;

/**
 * Arm deep-link capture for the next `pidroid://oauth-callback` URL.
 *
 * Only one capture may be pending at a time — arming a second capture while
 * one is already pending cancels the first (resolves it `null`) rather than
 * leaking it silently (e.g. the user backed out of one login attempt and
 * started another).
 *
 * Resolves (never rejects): `string` for a captured callback URL, `null` if
 * the capture was cancelled (superseded, explicit cancel, or a torn-down
 * surface). `handleOAuthInteraction` (src/ui/extension-ui-handlers.ts) turns
 * `null` into the wire-level `{ cancelled: true }` `oauth_interaction`
 * response, which `createPiDroidAuthInteraction`'s `prompt()`
 * (src/agent/auth-interaction.ts) is already wired to reject on — so a
 * cancel here propagates cleanly through `ModelRuntime.login` to reject the
 * `login_provider` RPC instead of hanging forever on an abandoned login.
 */
export function armManualCodeCapture(): Promise<string | null> {
  cancelManualCodeCapture("OAuth manual-code capture superseded by a new login attempt");
  return new Promise<string | null>((resolve) => {
    pending = { resolve };
  });
}

/**
 * Feed a received deep-link URL to any pending manual-code capture.
 *
 * @returns `true` if a pending capture consumed the URL (the caller should
 *   stop processing it as a Google-flow callback); `false` if there was no
 *   pending capture (the caller should fall back to its existing handling).
 */
export function resolveManualCodeCapture(url: string): boolean {
  if (!pending) return false;
  const { resolve } = pending;
  pending = null;
  resolve(url);
  return true;
}

/**
 * Cancel any pending manual-code capture (e.g. superseded by a new attempt,
 * an explicit user cancel from the sign-in UI, or the owning surface tearing
 * down — see `App.tsx`'s deep-link effect cleanup). No-op if nothing is
 * pending. `reason` is for diagnostics only; the resolved value is always
 * `null`, never a rejection (see `armManualCodeCapture`'s doc comment for
 * why resolve-with-null, not reject, is required here).
 *
 * This is the reachable production cancel trigger: exported for the
 * "Sign in with Claude" UI (Task 6) to call directly from a Cancel action,
 * with no RPC round-trip needed since the capture lives on this thread.
 */
export function cancelManualCodeCapture(
  reason = "OAuth manual-code capture cancelled",
): void {
  if (!pending) return;
  const { resolve } = pending;
  pending = null;
  console.log(`[oauth-interaction-bridge] manual-code capture cancelled: ${reason}`);
  resolve(null);
}

/** @internal test-only — whether a capture is currently armed. */
export function hasPendingManualCodeCapture(): boolean {
  return pending !== null;
}
