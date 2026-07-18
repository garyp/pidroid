/// <reference types="vite/client" />

// Build-time defines injected by vite.config.ts.
declare const __PIDROID_MOCK_LEAK_KEY__: string;

// `?guest` imports (handled by the quickjs-guest plugin in vite.config.ts):
// esbuild-bundle the target module + its imports into a self-contained IIFE and
// import it as a source string for injection into the QuickJS VM.
declare module "*?guest" {
  const source: string;
  export default source;
}
