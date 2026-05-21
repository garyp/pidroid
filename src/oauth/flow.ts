/**
 * Provider-agnostic OAuth 2.0 PKCE flow primitives.
 *
 * The in-flight state map tracks ongoing authorization flows (one per provider).
 * These functions are used by `google.ts` (to register in-flight state) and by
 * `callback-handler.ts` (to consume it on redirect).
 *
 * "Fail fast, fail clear" — every function that requires in-flight state throws
 * with a clear message rather than returning a sentinel.
 */

/**
 * In-flight OAuth state — keyed by provider id so multiple providers can
 * have concurrent in-flight flows (though the UI currently allows only one
 * at a time). Kept in memory only; an app restart invalidates any in-progress
 * flow.
 */
interface InFlightState {
  codeVerifier: string;
  stateToken: string;
  /** The provider whose flow is in-flight. */
  providerId: string;
}

/** @internal — exported so `google.ts` can register in-flight entries. */
export const inFlightMap = new Map<string, InFlightState>();

/**
 * Register an in-flight authorization for a provider.
 *
 * Replaces any previous in-flight entry for the same provider (e.g. user
 * clicked "sign in" twice before completing the flow).
 */
export function registerInFlightState(providerId: string, codeVerifier: string, stateToken: string): void {
  inFlightMap.set(providerId, { codeVerifier, stateToken, providerId });
}

/**
 * Validate that the callback state token matches the in-flight one for any
 * registered provider, then consume and return the matching provider id and
 * code_verifier.
 *
 * The state token identifies the provider because each provider generates an
 * independent random token. On mismatch, throws a CSRF error.
 *
 * Single-use contract: ALL in-flight state entries are cleared on every call,
 * regardless of whether the state matched. This mirrors the original single-
 * variable design and prevents replay: once a callback arrives (legitimate or
 * attacker-injected), any pending flow is considered consumed.
 *
 * @returns `{ providerId, codeVerifier }`.
 * @throws if no matching in-flight state is found or the token mismatches.
 */
export function consumeInFlightState(receivedState: string): { providerId: string; codeVerifier: string } {
  if (inFlightMap.size === 0) {
    throw new Error(
      "OAuth callback received but no in-flight authorization was started. " +
        "The app may have been restarted mid-flow.",
    );
  }

  // Search for a matching entry.
  for (const [providerId, state] of inFlightMap) {
    if (state.stateToken === receivedState) {
      // Match found — consume only this entry.
      inFlightMap.delete(providerId);
      return { providerId, codeVerifier: state.codeVerifier };
    }
  }

  // No match — CSRF mismatch. Clear ALL in-flight entries (single-use
  // contract: a mismatched callback invalidates all pending flows).
  inFlightMap.clear();
  throw new Error(
    `OAuth state mismatch — possible CSRF attack. ` +
      `Received state "${receivedState}" did not match any in-flight authorization.`,
  );
}

/** Check whether there is an in-flight OAuth authorization in progress for any provider. */
export function hasInFlightOAuth(): boolean {
  return inFlightMap.size > 0;
}

/**
 * Check whether there is an in-flight OAuth authorization for a specific provider.
 */
export function hasInFlightOAuthFor(providerId: string): boolean {
  return inFlightMap.has(providerId);
}

/** Cancel any in-flight OAuth authorization (e.g. user navigated away). */
export function cancelInFlightOAuth(): void {
  inFlightMap.clear();
}

/** Cancel the in-flight authorization for a specific provider. */
export function cancelInFlightOAuthFor(providerId: string): void {
  inFlightMap.delete(providerId);
}
