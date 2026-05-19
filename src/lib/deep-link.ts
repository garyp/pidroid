/// Deep-link subscription helper for the `pidroid://` custom URL scheme.
///
/// The Rust side (src-tauri/src/deep_link.rs) emits a `pidroid://deep-link`
/// Tauri event whenever the OS delivers a `pidroid://` URI to the app.
/// This module wraps that event subscription with a typed API.
///
/// Usage:
///   const unsub = await subscribeDeepLink((url) => {
///     // handle url e.g. "pidroid://oauth-callback?code=…"
///   });
///   // later: unsub();
///
/// On cold start (app launched via deep link) the Rust side also emits the
/// event immediately in `setup_deep_link_handler`, so a subscriber installed
/// at app mount should catch it.

import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";

const DEEP_LINK_EVENT = "pidroid://deep-link";

/**
 * Subscribe to incoming `pidroid://` deep-link URIs.
 *
 * The handler is called with the raw URI string each time a deep link is
 * received.  Returns a cleanup function that unsubscribes.
 *
 * @example
 * const unsub = await subscribeDeepLink((url) => console.log("deep link:", url));
 * // on unmount: unsub();
 */
export async function subscribeDeepLink(
  handler: (url: string) => void,
): Promise<UnlistenFn> {
  const unlisten = await listen<string>(DEEP_LINK_EVENT, (event) => {
    handler(event.payload);
  });
  return unlisten;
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
 */
export async function getCurrentDeepLinks(): Promise<string[] | null> {
  return invoke<string[] | null>("get_current_deep_link");
}
