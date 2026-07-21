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
  resolve: (url: string) => void;
  reject: (err: Error) => void;
}

let pending: PendingManualCodeCapture | null = null;

/**
 * Arm deep-link capture for the next `pidroid://oauth-callback` URL.
 *
 * Only one capture may be pending at a time — arming a second capture while
 * one is already pending rejects the first with a clear error rather than
 * leaking it silently (e.g. the user backed out of one login attempt and
 * started another).
 */
export function armManualCodeCapture(): Promise<string> {
  cancelManualCodeCapture("OAuth manual-code capture superseded by a new login attempt");
  return new Promise<string>((resolve, reject) => {
    pending = { resolve, reject };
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
 * or the login flow was aborted). No-op if nothing is pending.
 */
export function cancelManualCodeCapture(
  reason = "OAuth manual-code capture cancelled",
): void {
  if (!pending) return;
  const { reject } = pending;
  pending = null;
  reject(new Error(reason));
}

/** @internal test-only — whether a capture is currently armed. */
export function hasPendingManualCodeCapture(): boolean {
  return pending !== null;
}
