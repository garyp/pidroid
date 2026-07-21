import type { AuthEvent, AuthInteraction, AuthPrompt } from "@earendil-works/pi-ai";
import type { ExtensionUIMethod } from "../pi-rpc/types";

/**
 * The UI-request method PiDroid uses for OAuth login prompts/notifications.
 * Handled on the main thread (browser launch + pidroid://oauth-callback capture).
 */
export const OAUTH_UI_METHOD: ExtensionUIMethod = "oauth_interaction";

/**
 * Matches the worker's real UI-request helper — see `PiRpcServer.requestUI` in
 * `pi-rpc-server.ts` (also threaded into `createNetHostApi` in `worker.ts` for
 * approval requests). `method` is the closed `ExtensionUIMethod` union, not a
 * bare string, so this bridge is checked against the same wire vocabulary the
 * rest of the worker uses.
 */
type RequestUI = <T>(method: ExtensionUIMethod, params: unknown) => Promise<T>;

/**
 * What the main thread resolves an `oauth_interaction` UI-request with.
 * `code` is used for `manual_code` prompts (the captured authorization code);
 * `value` is used for `text`/`secret`/`select` prompts (entered/selected value).
 * `cancelled` means the user dismissed the flow (or the callback never arrived).
 */
export interface OAuthInteractionResult {
  code?: string;
  value?: string;
  cancelled?: boolean;
}

export interface CreatePiDroidAuthInteractionOptions {
  /**
   * Aborts the whole login flow. Distinct from `AuthPrompt.signal`, which
   * cancels only the currently pending prompt (e.g. a `manual_code` prompt
   * raced against — and losing to — the deep-link callback).
   */
  signal?: AbortSignal;
}

/**
 * Bridges pi's `AuthInteraction` (invoked inside the worker during
 * `ModelRuntime.login`) to the main thread, where opening the browser and
 * capturing the `pidroid://oauth-callback` redirect actually live. Reuses the
 * same `extension_ui_request` / `requestUI` channel the worker already uses
 * for approvals — see `ui.confirm` in `worker.ts` and `PiRpcServer.requestUI`.
 *
 * `notify()` is fire-and-forget per the `AuthInteraction` contract (returns
 * `void`); a `requestUI` rejection (e.g. the main thread is gone) is swallowed
 * rather than surfaced as an unhandled rejection.
 *
 * `prompt()` blocks until the main thread responds. `AuthPrompt.signal` is not
 * structured-cloneable (`AbortSignal` has no `[[Serializable]]` slot) and is
 * stripped before the params cross `postMessage`; it is still honored locally
 * by racing the pending request against the signal's `abort` event.
 */
export function createPiDroidAuthInteraction(
  requestUI: RequestUI,
  opts: CreatePiDroidAuthInteractionOptions = {},
): AuthInteraction {
  return {
    signal: opts.signal,

    notify(event: AuthEvent): void {
      // Mirror prompt()'s destructuring below: `kind` is the sole wire
      // discriminator (Task 5 reads `kind`, not `type`) — spreading `event`
      // as-is would carry both `type` and `kind` with identical values,
      // which is dead weight on the wire.
      const { type, ...rest } = event;
      requestUI(OAUTH_UI_METHOD, { kind: type, ...rest }).catch((err: unknown) => {
        console.warn("[auth-interaction] notify UI-request failed (ignored, fire-and-forget):", err);
      });
    },

    async prompt(prompt: AuthPrompt): Promise<string> {
      const { signal, type, ...rest } = prompt;
      const request = requestUI<OAuthInteractionResult>(OAUTH_UI_METHOD, {
        kind: type,
        ...rest,
      });
      const result = signal ? await raceAbort(request, signal) : await request;
      if (result.cancelled) {
        throw new Error("OAuth interaction cancelled");
      }
      const out = result.code ?? result.value;
      if (out == null) {
        throw new Error("OAuth interaction returned no value");
      }
      return out;
    },
  };
}

/** Rejects `promise` early if `signal` aborts before it settles. */
function raceAbort<T>(promise: Promise<T>, signal: AbortSignal): Promise<T> {
  if (signal.aborted) {
    // The caller never gets a reference to `promise` in this branch, so if it
    // later rejects (e.g. the underlying requestUI call fails), nothing else
    // will ever attach a handler — attach a no-op one now so it doesn't
    // surface as an unhandled rejection in the worker.
    promise.catch(() => {});
    return Promise.reject(new Error("OAuth interaction aborted"));
  }
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(new Error("OAuth interaction aborted"));
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        signal.removeEventListener("abort", onAbort);
        resolve(value);
      },
      (err: unknown) => {
        signal.removeEventListener("abort", onAbort);
        reject(err instanceof Error ? err : new Error(String(err)));
      },
    );
  });
}
