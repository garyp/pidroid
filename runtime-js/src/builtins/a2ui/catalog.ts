// The one A2UI catalog (plan 1d, ruling G3): the basic v1 catalog from `@a2ui/web_core`, under its own id, with the
// upstream examples cut from its instructions and PiDroid's notes added. Nothing is pruned. `build.mjs` writes its
// document (`dist/a2ui-catalog.json`), which a Flutter test checks the renderer against and the runtime loads
// (compile.ts), and generates the `a2ui` skill from it (skill.ts). Build time only: `basicCatalog` carries web_core's
// Lit renderers, which need a DOM, so the runtime bundle never imports this module.
import { CatalogConfig } from "@a2ui/agent";
import { basicCatalog } from "@a2ui/web_core/catalogs/basic/v1";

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

/** The PiDroid catalog: the basic v1 catalog (same id, components and functions) with PiDroid's instructions. */
export function pidroidCatalog(): CatalogConfig {
  const instructions = basicCatalog.instructions ?? "";
  const cut = instructions.indexOf(EXAMPLES);
  if (cut === -1) throw new Error(`the basic catalog's instructions have no ${JSON.stringify(EXAMPLES.trim())}`);
  return new CatalogConfig(basicCatalog.copyWith({ instructions: instructions.slice(0, cut) + PIDROID_NOTES }));
}
