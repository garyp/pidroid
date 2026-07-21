// Override for @earendil-works/pi-coding-agent's dist/utils/image-resize.js.
//
// That file spawns a Node worker_threads.Worker (via `new URL("./image-resize-worker.js",
// import.meta.url)`) to run Photon resizing off the main thread. Its own
// `import { Worker } from "node:worker_threads"` is harmless once aliased (see
// node-worker-threads.ts), but the `new URL(..., import.meta.url)` + Worker
// construction pattern still trips Vite's `vite:worker-import-meta-url` plugin at
// build time: it tries to bundle image-resize-worker.js as a *separate worker
// entry chunk*, which pulls in far more of pi-coding-agent's module graph
// (interactive-mode TUI components, etc.) than this bundle ships and fails on
// missing stub exports there.
//
// We never want the real worker path anyway:
//   - `@silvia-odwyer/photon-node` is stubbed to `{}` (see vite.config.ts), so
//     Photon-backed resizing is unavailable in this bundle regardless of whether
//     it runs in a worker or in-process.
//   - Android WebView rejects any worker spawned from inside a worker (see
//     AGENTS.md "Android WebView nested workers fail"), and pi-rpc-server.ts calls
//     resizeImage() from inside the agent Web Worker — a real worker_threads.Worker
//     would be a nested-worker spawn even if it bundled cleanly.
//
// So this override calls straight into `resizeImageInProcess`
// (image-resize-core.js, which has no worker_threads/import.meta.url dependency)
// and reimplements the small `formatDimensionNote` helper locally (copied
// verbatim from image-resize.js). Both keep resizeImage's public contract:
// it returns null when Photon is unavailable, which pi-rpc-server.ts's existing
// null-fallback already handles by forwarding the original image unresized.
//
// Swapped in via a resolveId plugin (see vite.config.ts's
// piCodingAgentImageResizeSwap) rather than resolve.alias, because the import
// we need to intercept is pi-coding-agent's own internal relative import
// ("./utils/image-resize.js" from dist/index.js) — resolve.alias only matches
// specifiers as authored by *our* code, not a dependency's internal relative
// imports (same reason the E2E llm-fetch swap uses a resolveId plugin instead
// of an alias).
import { resizeImageInProcess } from "../../node_modules/@earendil-works/pi-coding-agent/dist/utils/image-resize-core.js";
// ImageResizeOptions isn't re-exported from the package barrel (only
// ResizedImage and resizeImage/formatDimensionNote are) — import both types
// from image-resize-core.js directly, where they're actually declared.
import type { ImageResizeOptions, ResizedImage } from "../../node_modules/@earendil-works/pi-coding-agent/dist/utils/image-resize-core.js";

export async function resizeImage(
  inputBytes: Uint8Array,
  mimeType: string,
  options?: ImageResizeOptions,
): Promise<ResizedImage | null> {
  return resizeImageInProcess(inputBytes, mimeType, options);
}

// Copied verbatim from node_modules/@earendil-works/pi-coding-agent/dist/utils/image-resize.js.
export function formatDimensionNote(result: ResizedImage): string | undefined {
  if (!result.wasResized) {
    return undefined;
  }
  const scale = result.originalWidth / result.width;
  return `[Image: original ${result.originalWidth}x${result.originalHeight}, displayed at ${result.width}x${result.height}. Multiply coordinates by ${scale.toFixed(2)} to map to original image.]`;
}
