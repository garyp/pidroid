/// <reference types="vite/client" />

// Build-time defines injected by vite.config.ts.
declare const __PIDROID_MOCK_LEAK_KEY__: string;
/** Full git commit SHA this build was made from, or "unknown" outside a git checkout. */
declare const __PIDROID_BUILD_COMMIT__: string;
/** Short (7-char) git commit SHA, or "unknown" outside a git checkout. */
declare const __PIDROID_BUILD_COMMIT_SHORT__: string;
/** "1" if the working tree had uncommitted changes when this build ran, else "". */
declare const __PIDROID_BUILD_DIRTY__: string;
/** ISO 8601 timestamp of when `vite build`/`vite dev` started. */
declare const __PIDROID_BUILD_TIME__: string;

// `?guest` imports (handled by the quickjs-guest plugin in vite.config.ts):
// esbuild-bundle the target module + its imports into a self-contained IIFE and
// import it as a source string for injection into the QuickJS VM.
declare module "*?guest" {
  const source: string;
  export default source;
}
