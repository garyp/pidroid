// `render_ui`'s check (plan 1d Task 5): upstream's Express `parseResponse`, which returns validated messages and throws
// when a renderer would reject one (`@a2ui/agent` README, "Getting started", "Chat and canvas"). Rust keeps only shape,
// size, depth and JSON Pointer limits; the Flutter renderer stays strict.
//
// The catalog is the PiDroid catalog's JSON document (`dist/a2ui-catalog.json`, written by build.mjs from
// `pidroidCatalog()`), loaded the way the SDK's README "Loading catalogs" says an agent loads one
// (`InMemoryCatalogProvider`). The runtime cannot import `pidroidCatalog()` itself: web_core's `basicCatalog` carries
// its Lit renderers, whose classes extend `HTMLElement` when the module loads, and QuickJS has no DOM.
import { A2uiGenerator, CatalogConfig, InMemoryCatalogProvider } from "@a2ui/agent";
import type { A2uiRequestProcessor, AgentToRendererMessage } from "@a2ui/agent";
// Written by `npm run build` (build.mjs), before the bundle that imports it (plan 1d, P8 order); run the build first.
import catalogDocument from "../../../dist/a2ui-catalog.json";
import { utf8Length } from "../../ui-feed.ts";

/**
 * The largest `ui` argument `render_ui` parses, in UTF-8 bytes; a larger one is refused unread. Owner 2026-11-28: 32 KiB,
 * because parse time grows about 22 ms per KiB of dense components on the emulator (1d-R9), so 32 KiB is about 0.7 s of
 * the runtime's 2 s CPU slice.
 */
export const MAX_UI_INPUT = 32 * 1024;
/** The longest error text `render_ui` returns, in UTF-8 bytes before the marker: upstream errors can echo input. */
export const MAX_ERROR_TEXT = 2048;
/** Appended to an error text that was cut. */
export const CUT_MARKER = " […]";

/** `text` cut to its first `MAX_ERROR_TEXT` UTF-8 bytes (at a character boundary) plus `CUT_MARKER`, or unchanged. */
export function capErrorText(text: string): string {
  if (utf8Length(text) <= MAX_ERROR_TEXT) return text;
  let bytes = 0;
  let end = 0;
  for (const ch of text) {
    const n = utf8Length(ch);
    if (bytes + n > MAX_ERROR_TEXT) break;
    bytes += n;
    end += ch.length;
  }
  return text.slice(0, end) + CUT_MARKER;
}

/** The PiDroid catalog, loaded from its JSON document. */
export function runtimeCatalog(): CatalogConfig {
  return new CatalogConfig(new InMemoryCatalogProvider(catalogDocument as Record<string, unknown>).load());
}

let processor: A2uiRequestProcessor | undefined;

/**
 * The Express request processor for the PiDroid renderer, built once, at the first call, as upstream's README
 * "Getting started" does: an `A2uiGenerator` over the catalog, negotiated against the renderer's capabilities (it
 * supports exactly this catalog). Express is the generator's default format. No `RendererState` is bound, so every
 * `parseResponse` checks against a new, empty state (F18, 1d-R2): a call cannot refer to an earlier call's surfaces.
 */
function expressProcessor(): A2uiRequestProcessor {
  if (processor === undefined) {
    const catalog = runtimeCatalog();
    processor = new A2uiGenerator([catalog]).createProcessor({ supportedCatalogIds: [catalog.transformedCatalog.id] });
  }
  return processor;
}

/**
 * Compiles `ui`, a model's Express answer with one or more `<a2ui>` blocks, to validated wire messages, keeping only
 * the blocks (text around them is dropped). `surfaceIds` are the surfaces the messages create and leave standing, in
 * order. Throws upstream's `A2uiError` (message verbatim) when a block cannot be read or a renderer would reject a
 * message, and `Error("No <a2ui> block found.")` when there is no block.
 */
export function compileUi(ui: string): { messages: AgentToRendererMessage[]; surfaceIds: string[] } {
  const parts = expressProcessor().parseResponse(ui);
  const blocks = parts.flatMap(p => (p.type === "a2ui" ? [p.a2ui] : []));
  if (blocks.length === 0) throw new Error("No <a2ui> block found.");
  const messages = blocks.flat();
  const surfaceIds: string[] = [];
  for (const msg of messages) {
    if ("createSurface" in msg && msg.createSurface) {
      const id = msg.createSurface.surfaceId;
      if (!surfaceIds.includes(id)) surfaceIds.push(id);
    } else if ("deleteSurface" in msg && msg.deleteSurface) {
      const at = surfaceIds.indexOf(msg.deleteSurface.surfaceId);
      if (at !== -1) surfaceIds.splice(at, 1);
    }
  }
  return { messages, surfaceIds };
}
