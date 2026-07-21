/// Deep-link subscription helper for the `pidroid://` custom URL scheme.
///
/// ## Delivery paths
///
/// **Android (primary):** `MainActivity.kt` intercepts `android.intent.action.VIEW`
/// intents and delivers them via `window.dispatchEvent(new CustomEvent('pidroid-deep-link',
/// { detail: uri }))`. This bypasses `tauri-plugin-deep-link` and tao's JNI path which
/// panics on tao ≤ 0.35.2 (tauri-apps/tao#1217). On cold start, the JS side calls
/// `window.__deepLinkBridge.notifyReady()` after mounting to trigger replay of any
/// URI that arrived before the WebView was ready.
///
/// **Desktop / non-Android (fallback):** `src-tauri/src/deep_link.rs` registers
/// `tauri-plugin-deep-link`'s `on_open_url` callback which emits a
/// `pidroid://deep-link` Tauri event. We still listen for this on non-Android
/// platforms.
///
/// ## Usage
///
///   const unsub = await subscribeDeepLink((url) => {
///     // handle url e.g. "pidroid://oauth-callback?code=…"
///   });
///   // later: unsub();
///
/// For cold start on Android, call `notifyDeepLinkReady()` once at app mount
/// (after subscribing) so MainActivity can replay any pending URI.

import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";

/** Tauri event name used on non-Android platforms via tauri-plugin-deep-link. */
const DEEP_LINK_TAURI_EVENT = "pidroid://deep-link";

/** CustomEvent name dispatched by MainActivity.kt on Android. */
const DEEP_LINK_CUSTOM_EVENT = "pidroid-deep-link";

/**
 * Subscribe to incoming `pidroid://` deep-link URIs.
 *
 * Listens on both the Android CustomEvent path and the Tauri event path so the
 * same code works on all platforms.
 *
 * Returns a cleanup function that unsubscribes both listeners.
 *
 * @example
 * const unsub = await subscribeDeepLink((url) => console.log("deep link:", url));
 * // on unmount: unsub();
 */
export async function subscribeDeepLink(
  handler: (url: string) => void,
): Promise<UnlistenFn> {
  // Android path: CustomEvent fired by MainActivity.kt's evaluateJavascript.
  const customEventHandler = (event: Event) => {
    const uri = (event as CustomEvent<string>).detail;
    if (uri) {
      console.log("[pidroid] deep-link received:", redactDeepLinkForLog(uri));
      handler(uri);
    }
  };
  window.addEventListener(DEEP_LINK_CUSTOM_EVENT, customEventHandler);

  // Non-Android path: Tauri event emitted by tauri-plugin-deep-link Rust callback.
  // On Android this listener will never fire (the Rust callback is not registered),
  // but registering it is harmless.
  const tauriUnlisten = await listen<string>(DEEP_LINK_TAURI_EVENT, (event) => {
    console.log("[pidroid] deep-link received:", redactDeepLinkForLog(event.payload));
    handler(event.payload);
  });

  return () => {
    window.removeEventListener(DEEP_LINK_CUSTOM_EVENT, customEventHandler);
    tauriUnlisten();
  };
}

/**
 * Signal to the Kotlin side that the WebView is ready to receive deep-link URIs.
 *
 * Call this once at app mount **after** `subscribeDeepLink` has been called.
 * On Android, this triggers replay of any cold-start URI that arrived before
 * the WebView listener was registered. On non-Android platforms it is a no-op.
 *
 * @example
 * useEffect(() => {
 *   let unsub: (() => void) | undefined;
 *   subscribeDeepLink(handleDeepLink).then((fn) => { unsub = fn; });
 *   notifyDeepLinkReady();
 *   return () => unsub?.();
 * }, []);
 */
export function notifyDeepLinkReady(): void {
  // window.__deepLinkBridge is injected by MainActivity.addJavascriptInterface.
  // It is undefined on desktop / emulator when the bridge is not present.
  const bridge = (window as unknown as Record<string, unknown>).__deepLinkBridge;
  if (bridge && typeof (bridge as Record<string, unknown>).notifyReady === "function") {
    (bridge as { notifyReady(): void }).notifyReady();
  }
}

/**
 * Extract the URL components from a `pidroid://` deep-link URI.
 *
 * @returns `{ path, params }` where `path` is e.g. `"oauth-callback"` and
 *   `params` is a `URLSearchParams` built from the query string.
 *
 * @throws if the URI cannot be parsed or does not use the `pidroid:` scheme.
 *
 * @example
 * const { path, params } = parseDeepLinkUri("pidroid://oauth-callback?code=foo");
 * // path === "oauth-callback", params.get("code") === "foo"
 */
export function parseDeepLinkUri(uri: string): { path: string; params: URLSearchParams } {
  let parsed: URL;
  try {
    parsed = new URL(uri);
  } catch {
    throw new Error(`Deep-link URI is not a valid URL: ${uri}`);
  }
  if (parsed.protocol !== "pidroid:") {
    throw new Error(`Deep-link URI has unexpected scheme: ${parsed.protocol}`);
  }
  // `pidroid://oauth-callback?code=foo` → hostname = "oauth-callback"
  const path = parsed.hostname;
  const params = new URLSearchParams(parsed.search);
  return { path, params };
}

/**
 * Retrieve the deep-link URI(s) that cold-started the app, if any.
 *
 * Returns `null` if the app was not launched via a deep link.  Call this once
 * at app mount in addition to `subscribeDeepLink` to handle the launch-time
 * case.
 *
 * @deprecated On Android, prefer `notifyDeepLinkReady()` — the Kotlin bridge
 * replays cold-start URIs as CustomEvents. This function is kept for desktop
 * compatibility and for the non-Android Tauri event path.
 */
export async function getCurrentDeepLinks(): Promise<string[] | null> {
  return invoke<string[] | null>("get_current_deep_link");
}

/**
 * Produce a log-safe form of a `pidroid://` deep-link URL for console/logcat
 * output. Deep-links can carry secrets in their query string — an OAuth
 * `code`/`state` on `pidroid://oauth-callback?code=…&state=…`, potentially
 * `access_token`/`refresh_token` too — so the entire query string is
 * stripped rather than allow-listing individual param names (deep-links may
 * carry other sensitive params we haven't enumerated). Scheme, host, and
 * path are kept since they're not sensitive and are useful for debugging.
 *
 * Pure and never throws: malformed/non-URL input returns a safe placeholder
 * instead of leaking the raw (possibly still-sensitive) string.
 */
export function redactDeepLinkForLog(url: string): string {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return "[unparseable deep-link]";
  }
  const suffix = parsed.search.length > 0 ? "?[redacted]" : "";
  return `${parsed.protocol}//${parsed.hostname}${parsed.pathname}${suffix}`;
}
