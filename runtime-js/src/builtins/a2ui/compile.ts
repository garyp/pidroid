// `render_ui`'s check (plan 1d Task 5): upstream's Express `parseResponse`, which returns validated messages and throws
// when a renderer would reject one (`@a2ui/agent` README, "Getting started", "Chat and canvas"). Rust keeps only shape,
// size, depth and JSON Pointer limits; the Flutter renderer stays strict.
//
// The catalog is the PiDroid catalog's JSON document (`dist/a2ui-catalog.json`, written by build.mjs from
// `pidroidCatalog()`), loaded the way the SDK's README "Loading catalogs" says an agent loads one
// (`InMemoryCatalogProvider`). The runtime cannot import `pidroidCatalog()` itself: web_core's `basicCatalog` carries
// its Lit renderers, whose classes extend `HTMLElement` when the module loads, and QuickJS has no DOM.
import { A2uiGenerator, CatalogConfig, InMemoryCatalogProvider } from "@a2ui/agent";
import type { A2uiRequestProcessor, AgentToRendererMessage, RendererState } from "@a2ui/agent";
// Written by `npm run build` (build.mjs), before the bundle that imports it (plan 1d, P8 order); run the build first.
import catalogDocument from "../../../dist/a2ui-catalog.json";
import chartsDocument from "../../../dist/a2ui-charts-catalog.json";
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

/** The PiDroid basic catalog, loaded from its JSON document. */
export function runtimeCatalog(): CatalogConfig {
  return new CatalogConfig(new InMemoryCatalogProvider(catalogDocument as Record<string, unknown>).load());
}

/** The PiDroid charts catalog (charts.ts), loaded from its JSON document. */
export function runtimeChartsCatalog(): CatalogConfig {
  return new CatalogConfig(new InMemoryCatalogProvider(chartsDocument as Record<string, unknown>).load());
}

/** Both catalogs, basic first: the first is the surface's default (see `normalizeCatalogs`). */
export function runtimeCatalogs(): CatalogConfig[] {
  return [runtimeCatalog(), runtimeChartsCatalog()];
}

/**
 * Express with several catalogs names no catalog on `createSurface` and puts `@catalogId` on every component and
 * `catalogId` on every function call (`@a2ui/agent` express `compiler.js`, `surfaceCatalogId`). PiDroid keeps one
 * default catalog per surface, the basic one (Rust requires it on `createSurface`, `surfaces.rs`), and names a catalog
 * only where a component or call leaves it: so this sets the default and drops each basic `@catalogId`/`catalogId`.
 * A surface that uses only basic components then compiles to the same wire as before the charts catalog existed.
 * Returns changed copies; the input is not touched.
 */
export function normalizeCatalogs(messages: AgentToRendererMessage[], basicId: string): AgentToRendererMessage[] {
  const strip = (value: unknown): void => {
    if (Array.isArray(value)) {
      value.forEach(strip);
    } else if (value !== null && typeof value === "object") {
      const o = value as Record<string, unknown>;
      if (o["@catalogId"] === basicId) delete o["@catalogId"];
      if ("@call" in o && o.catalogId === basicId) delete o.catalogId;
      Object.values(o).forEach(strip);
    }
  };
  return messages.map(message => {
    const copy = structuredClone(message) as Record<string, unknown>;
    const create = copy.createSurface as Record<string, unknown> | undefined;
    if (create && create.catalogId === undefined) create.catalogId = basicId;
    for (const key of ["createSurface", "updateComponents"]) {
      const body = copy[key] as { components?: unknown } | undefined;
      if (body?.components) strip(body.components);
    }
    return copy as unknown as AgentToRendererMessage;
  });
}

let processor: A2uiRequestProcessor | undefined;

/**
 * The Express request processor for the PiDroid renderer, built once, at the first call, as upstream's README
 * "Getting started" does: an `A2uiGenerator` over the catalog, negotiated against the renderer's capabilities (it
 * supports exactly this catalog). Express is the generator's default format. No `RendererState` is bound: the caller
 * passes one per conversation (`render_ui`, the canvas of README "Chat and canvas"), or none, and then each
 * `parseResponse` checks against a new, empty state, so a block can refer only to surfaces it creates.
 */
function expressProcessor(): A2uiRequestProcessor {
  if (processor === undefined) {
    const catalogs = runtimeCatalogs();
    processor = new A2uiGenerator(catalogs).createProcessor({
      supportedCatalogIds: catalogs.map(c => c.transformedCatalog.id),
    });
  }
  return processor;
}

/**
 * A new, empty `RendererState` for the PiDroid catalog: the agent's record of the surfaces one renderer holds
 * (`@a2ui/agent` `src/utils/renderer-state.d.ts`). `render_ui` builds one per call from the conversation's earlier
 * renders (`state.apply` of each, oldest first) and compiles against it.
 */
export function createRenderState(): RendererState {
  return expressProcessor().createState();
}

/** The `surfaceId` an A2UI v1.0 message names (each names it in its one payload object), or `undefined`. */
export function surfaceIdOf(message: AgentToRendererMessage): string | undefined {
  for (const [key, value] of Object.entries(message)) {
    if (key === "version" || value === null || typeof value !== "object") continue;
    const id = (value as { surfaceId?: unknown }).surfaceId;
    if (typeof id === "string") return id;
  }
  return undefined;
}

/**
 * Compiles `ui`, a model's Express answer with one or more `<a2ui>` blocks, to validated wire messages, keeping only
 * the blocks (text around them is dropped), against `state` (upstream `parseResponse(ui, {state})`; without one, a new
 * empty state). With a state, a block may update the surfaces the state holds: a `surface("id")` scope with no
 * `root =` compiles to `updateComponents` and one `updateDataModel` per assigned path (`@a2ui/agent` `compiler.js`
 * `compileUpdateScope`), and a create of an id the state holds is rejected (web_core: `Surface <id> already exists.`).
 * The messages are applied to `state`, all or nothing.
 *
 * `surfaceIds` are the surfaces the messages create and leave standing, in order. `updatedIds` are the surfaces they
 * change (`updateComponents`, `updateDataModel`) but did not create earlier in the same messages, in order. Throws
 * upstream's `A2uiError` (message verbatim) when a block cannot be read or a renderer would reject a message, and
 * `Error("No <a2ui> block found.")` when there is no block.
 */
export function compileUi(
  ui: string,
  state?: RendererState,
): { messages: AgentToRendererMessage[]; surfaceIds: string[]; updatedIds: string[] } {
  const parts = expressProcessor().parseResponse(ui, state === undefined ? undefined : { state });
  const blocks = parts.flatMap(p => (p.type === "a2ui" ? [p.a2ui] : []));
  if (blocks.length === 0) throw new Error("No <a2ui> block found.");
  const messages = normalizeCatalogs(blocks.flat(), runtimeCatalog().transformedCatalog.id);
  const surfaceIds: string[] = [];
  const created = new Set<string>();
  const updatedIds: string[] = [];
  for (const msg of messages) {
    const id = surfaceIdOf(msg);
    if (id === undefined) continue;
    if ("createSurface" in msg && msg.createSurface) {
      created.add(id);
      if (!surfaceIds.includes(id)) surfaceIds.push(id);
    } else if ("deleteSurface" in msg && msg.deleteSurface) {
      const at = surfaceIds.indexOf(id);
      if (at !== -1) surfaceIds.splice(at, 1);
    } else if (("updateComponents" in msg || "updateDataModel" in msg) && !created.has(id) && !updatedIds.includes(id)) {
      updatedIds.push(id);
    }
  }
  return { messages, surfaceIds, updatedIds };
}
