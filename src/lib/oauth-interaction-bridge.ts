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
 * Cancel-before-arm latch (Task 6 review fix): the UI shows the Cancel
 * button synchronously on Sign-in click, but arming the capture takes two
 * postMessage round trips + PKCE. If the user clicks Cancel in that window,
 * there is nothing pending yet for `cancelManualCodeCapture` to settle. This
 * flag records that intent so a capture that arms LATER is auto-cancelled
 * instead of sitting pending forever (UI stuck at "Signing in… [Cancel]").
 *
 * Scoped to the current sign-in attempt via `beginManualCodeLogin()`, which
 * `SettingsView.tsx`'s `handleAnthropicSignIn` calls at the start of every
 * attempt — that prevents a stale cancel left over from a previous/aborted
 * attempt from silently killing a fresh, unrelated login.
 */
let cancelRequested = false;

/**
 * Settle a currently-pending capture as cancelled, without touching the
 * `cancelRequested` latch. Used both by the internal "supersede the previous
 * capture" path in `armManualCodeCapture` (not a user cancel — must not set
 * the latch) and by the public `cancelManualCodeCapture` (which does set it).
 */
function settlePendingAsCancelled(reason: string): void {
  if (!pending) return;
  const { resolve } = pending;
  pending = null;
  console.log(`[oauth-interaction-bridge] manual-code capture cancelled: ${reason}`);
  resolve(null);
}

/**
 * Reset the cancel-before-arm latch at the start of a new sign-in attempt.
 * Call this before driving `client.loginProvider(...)` (see
 * `SettingsView.tsx`'s `handleAnthropicSignIn`) so a cancel latched by a
 * previous/aborted attempt can't auto-cancel this fresh one.
 */
export function beginManualCodeLogin(): void {
  cancelRequested = false;
}

/**
 * Arm deep-link capture for the next `pidroid://oauth-callback` URL.
 *
 * Only one capture may be pending at a time — arming a second capture while
 * one is already pending cancels the first (resolves it `null`) rather than
 * leaking it silently (e.g. the user backed out of one login attempt and
 * started another).
 *
 * If a cancel was requested before this capture armed (see `cancelRequested`
 * above), resolves immediately as cancelled instead of entering a real
 * pending state — this closes the cancel-before-arm race where Cancel would
 * otherwise appear to do nothing and the UI would stay stuck.
 *
 * Resolves (never rejects): `string` for a captured callback URL, `null` if
 * the capture was cancelled (superseded, explicit cancel, cancel-before-arm,
 * or a torn-down surface). `handleOAuthInteraction`
 * (src/ui/extension-ui-handlers.ts) turns `null` into the wire-level
 * `{ cancelled: true }` `oauth_interaction` response, which
 * `createPiDroidAuthInteraction`'s `prompt()` (src/agent/auth-interaction.ts)
 * is already wired to reject on — so a cancel here propagates cleanly
 * through `ModelRuntime.login` to reject the `login_provider` RPC instead of
 * hanging forever on an abandoned login.
 */
export function armManualCodeCapture(): Promise<string | null> {
  settlePendingAsCancelled("OAuth manual-code capture superseded by a new login attempt");

  if (cancelRequested) {
    cancelRequested = false;
    console.log(
      "[oauth-interaction-bridge] manual-code capture auto-cancelled: cancel was requested before arming",
    );
    return Promise.resolve(null);
  }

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
 * down — see `App.tsx`'s deep-link effect cleanup), AND set the
 * cancel-before-arm latch (`cancelRequested`) regardless of whether a
 * capture is currently pending. That latch makes a capture that arms LATER
 * (see `armManualCodeCapture`) resolve as cancelled immediately instead of
 * sitting pending forever — closing the race where the UI shows Cancel
 * before the capture has finished arming (two postMessage round trips +
 * PKCE after Sign-in is clicked).
 *
 * `reason` is for diagnostics only; the resolved value is always `null`,
 * never a rejection (see `armManualCodeCapture`'s doc comment for why
 * resolve-with-null, not reject, is required here).
 *
 * This is the reachable production cancel trigger: exported for the
 * "Sign in with Claude" UI (Task 6) to call directly from a Cancel action,
 * with no RPC round-trip needed since the capture lives on this thread.
 */
export function cancelManualCodeCapture(
  reason = "OAuth manual-code capture cancelled",
): void {
  cancelRequested = true;
  settlePendingAsCancelled(reason);
}

/** @internal test-only — whether a capture is currently armed. */
export function hasPendingManualCodeCapture(): boolean {
  return pending !== null;
}
