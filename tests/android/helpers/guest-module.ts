// Bundling a plugin's guest-js so it can be driven from the app's WebView
// page context WITHOUT a dynamic `import()`.
//
// Why not just `import()` the module from Vite's /@fs/ dev-server route (the
// approach the specs originally used)? The `test:android:build` APK bundles
// its assets, so the main app WebView's page origin is http://tauri.localhost/
// — and the app ships a strict `script-src 'self'` CSP. A dynamic import of a
// cross-origin dev-server module (http://localhost:1420/@fs/...) is therefore
// blocked by CSP ("Loading the script '...' violates ... script-src 'self' ...
// The action has been blocked."), and the bare `/@fs/...` form 404s against
// tauri.localhost. Neither can work in this build.
//
// The key asymmetry: evaluateInTarget() injects JS via CDP Runtime.evaluate,
// which is NOT subject to the page's CSP — every android spec already runs
// arbitrary multi-line JS in the `script-src 'self'` page this way. The ONLY
// thing CSP polices is the `import()` INSIDE that injected script, because
// import() triggers a module-resource fetch. So instead of importing the
// module we inline it: esbuild bundles the guest-js entry (with
// @tauri-apps/api/core bundled in — it resolves window.__TAURI_INTERNALS__ at
// runtime, which IS present on the main app WebView) into one self-contained
// IIFE that assigns the module's exports to window.__pidroidGuestModule. The
// caller injects that string once per boot, then page scripts reference the
// global instead of awaiting an import.

import { build } from "esbuild";

/** The global the bundled module assigns its exports to, in page context. */
export const GUEST_MODULE_GLOBAL = "window.__pidroidGuestModule";

// Bare IIFE namespace var esbuild assigns the exports to. Kept off `window` at
// the esbuild level on purpose: a dotted `globalName` makes esbuild prepend
// `var window = window || {};` (a shim for environments where `window` may not
// exist), and we'd rather not have injected code touch the real `window`
// binding at all. We assign to `window.__pidroidGuestModule` ourselves below.
const NS = "__pidroidGuestModuleNS";

/**
 * esbuild-bundle a plugin's guest-js entry into a self-contained IIFE string.
 * Running the returned string in the page assigns the module's exports to
 * `window.__pidroidGuestModule`. Bundle once (it does real filesystem/module
 * resolution) and reuse the string across evaluate calls.
 *
 * @param globalName where to hang the exports, for callers that need a SECOND
 *   module in the same page without clobbering the first (see
 *   local-llm.spec.ts, which injects the app-side request mapper alongside the
 *   plugin's guest-js). Defaults to [GUEST_MODULE_GLOBAL] so existing callers
 *   are unaffected. Must be an assignable expression in page scope.
 */
export async function bundleGuestModule(
  guestJsPath: string,
  globalName: string = GUEST_MODULE_GLOBAL,
): Promise<string> {
  const result = await build({
    entryPoints: [guestJsPath],
    bundle: true,
    format: "iife",
    globalName: NS,
    platform: "browser",
    target: "es2020",
    write: false,
    logLevel: "silent",
  });
  const out = result.outputFiles?.[0]?.text;
  if (!out) {
    throw new Error(`bundleGuestModule: esbuild produced no output for ${guestJsPath}`);
  }
  return `${out}\n${globalName} = ${NS};\n`;
}
