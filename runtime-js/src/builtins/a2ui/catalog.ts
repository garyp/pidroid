// The one A2UI catalog (plan 1d, ruling G3): the basic v1 catalog from `@a2ui/web_core`, under its own id, with the
// upstream examples cut from its instructions and PiDroid's notes added. Nothing is pruned.
//
// The catalog is web_core's own JSON document (`src/v1_0/schemas/catalogs/basic/catalog.json`, the published one,
// which has no DOM), not `basicCatalog` (whose Lit renderers extend `HTMLElement` when the module loads, and QuickJS has
// no DOM). The package's `exports` do not list the file, so it is imported by its path inside `node_modules`;
// `build.mjs` and Node tests import this module directly. Phase 7 Task 8a: the runtime
// imports this module like any other built-in, `describeDerived().catalogs.basic` digests the document, and Rust
// refuses an edit that changes it (the app draws those components). `build.mjs` also writes it to
// `dist/a2ui-catalog.json`, which a Flutter test checks the renderer against.
import { CatalogConfig, InMemoryCatalogProvider } from "@a2ui/agent";
import basicDocument from "../../../node_modules/@a2ui/web_core/src/v1_0/schemas/catalogs/basic/catalog.json" with { type: "json" };

/** Appended to the catalog's instructions. */
export const PIDROID_NOTES =
  "\n\n## PiDroid\nModal shows its content inline, below its trigger, inside the surface; it is not an overlay." +
  "\nImage, Video and AudioPlayer take an http(s) or data: URL or a PiDroid file path (/files/…, /inbox/…, " +
  "/resources/…, /shared/…, /workspace/…). PiDroid loads them only from origins and folders the user allowed; " +
  "otherwise a placeholder shows.\nopenUrl asks the user, showing the exact link, before it opens any link " +
  "(https, mailto, tel, …) in another app." +
  "\nAn input (CheckBox, TextField, ChoicePicker, Slider, DateTimeInput) can be changed by the user only when its " +
  "value is bound to a data path, such as {\"@path\": \"/done\"}; a literal value renders it read-only. Bind it " +
  "and put the initial value in the data model.";

/** Where the upstream examples start in the basic catalog's instructions; everything from there is cut. */
const EXAMPLES = "\n## Examples";

/** The PiDroid catalog's JSON document: web_core's basic v1 catalog (same id, components and functions) with PiDroid's instructions. */
export function pidroidCatalogDocument(): Record<string, unknown> {
  const document = structuredClone(basicDocument) as Record<string, unknown>;
  const instructions = typeof document.instructions === "string" ? document.instructions : "";
  const cut = instructions.indexOf(EXAMPLES);
  if (cut === -1) throw new Error(`the basic catalog's instructions have no ${JSON.stringify(EXAMPLES.trim())}`);
  return { ...document, instructions: instructions.slice(0, cut) + PIDROID_NOTES };
}

/** The PiDroid catalog, loaded from its document the way the SDK's README "Loading catalogs" loads one. */
export function pidroidCatalog(): CatalogConfig {
  return new CatalogConfig(new InMemoryCatalogProvider(pidroidCatalogDocument()).load());
}
