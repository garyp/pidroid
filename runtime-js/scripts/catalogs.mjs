// Writes the two A2UI catalog documents (dist/a2ui-catalog.json, dist/a2ui-charts-catalog.json) for the Flutter
// catalog test and the digest check (`describeDerived().catalogs`, which Rust compares with these files' digests at
// every boot, so an edit that changes a catalog is refused until a new APK carries it). The catalog modules have no
// DOM and import nothing generated, so Node reads them directly (type stripping, JSON import attributes): the
// document, the skill and the runtime's catalog cannot drift. build.mjs calls this; `npm run catalogs` runs it alone,
// with no bundler, for jobs that need only the catalogs.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { writeIfChanged } from "./write-if-changed.mjs";

export async function writeCatalogs() {
  const { pidroidCatalogDocument } = await import("../src/builtins/a2ui/catalog.ts");
  const { chartsDocument } = await import("../src/builtins/a2ui/charts.ts");
  fs.mkdirSync("dist", { recursive: true });
  writeIfChanged("dist/a2ui-catalog.json", JSON.stringify(pidroidCatalogDocument(), null, 2) + "\n");
  writeIfChanged("dist/a2ui-charts-catalog.json", JSON.stringify(chartsDocument(), null, 2) + "\n");
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await writeCatalogs();
