// Writes every catalog model id of every pi-ai provider to
// core/pidroid-core/tests/fixtures/pi-ai-model-ids.txt, sorted, one per line, so the Rust model id
// rule (`models::valid_model_id`, plan 2g Decision 18) is tested against all of them.
//
// Upstream: pi-ai 1.11.0 `dist/providers/all.js` `builtinModels()` (L132–138) registers every built-in
// provider; `Models.getAllModels()` (`dist/models.d.ts` L162) lists every model of every type (chat, image,
// classifier). Run from runtime-js/ after `npm ci`:
//   node scripts/model-ids.mjs
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { builtinModels } from "@earendil-works/pi-ai/providers/all";

const pkg = JSON.parse(
  fs.readFileSync(new URL("../node_modules/@earendil-works/pi-ai/package.json", import.meta.url), "utf8"),
);
if (pkg.version !== "1.11.0") {
  console.error(`expected @earendil-works/pi-ai 1.11.0, found ${pkg.version}`);
  process.exit(2);
}
const ids = new Set(builtinModels().getAllModels().map((m) => m.id));
const out = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../core/pidroid-core/tests/fixtures/pi-ai-model-ids.txt",
);
fs.writeFileSync(out, [...ids].sort().join("\n") + "\n");
console.log(`${ids.size} ids written to ${out}`);
