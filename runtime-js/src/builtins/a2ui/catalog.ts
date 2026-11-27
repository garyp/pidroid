// The one A2UI catalog (plan 1d, ruling G3): the basic v1 catalog from `@a2ui/web_core`, under its own id, with the
// upstream examples cut from its instructions and PiDroid's notes added. Nothing is pruned. The a2ui built-in checks
// agent payloads against it (`validatePayload`, Task 5). `build.mjs` writes its document (`dist/a2ui-catalog.json`)
// for a Flutter test, which checks the renderer against it.
import { CatalogConfig } from "@a2ui/agent";
import { basicCatalog } from "@a2ui/web_core/catalogs/basic/v1";

/** Appended to the catalog's instructions. */
export const PIDROID_NOTES =
  "\n\n## PiDroid\nModal shows its content inline, below its trigger, inside the surface; it is not an overlay.";

/** Where the upstream examples start in the basic catalog's instructions; everything from there is cut. */
const EXAMPLES = "\n## Examples";

/** The PiDroid catalog: the basic v1 catalog (same id, components and functions) with PiDroid's instructions. */
export function pidroidCatalog(): CatalogConfig {
  const instructions = basicCatalog.instructions ?? "";
  const cut = instructions.indexOf(EXAMPLES);
  if (cut === -1) throw new Error(`the basic catalog's instructions have no ${JSON.stringify(EXAMPLES.trim())}`);
  return new CatalogConfig(basicCatalog.copyWith({ instructions: instructions.slice(0, cut) + PIDROID_NOTES }));
}
