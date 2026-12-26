// Records pi-coding-agent 1.12.0's custom-model defaults into test/fixtures/providers/model-from-json-1.12.0.json, which
// test/providers.test.mjs compares PiDroid's `customModel` (src/providers.ts) against (plan 2g Task 1). The package is
// never a dependency: only this recorded output is committed.
//
// Obtain upstream as for scripts/templates-parity.mjs (any scratch directory outside the repository):
//   npm pack @earendil-works/pi-coding-agent@1.12.0
//   mkdir up && tar xzf earendil-works-pi-coding-agent-1.12.0.tgz -C up
//   (cd up/package && npm install --omit=dev --ignore-scripts)
// Then, from runtime-js/:
//   node scripts/providers-parity.mjs <path to up/package>
//
// `modelFromJson` (`dist/core/provider-composer.js` L84–117) is not exported; it runs through the exported
// `composeModelProvider` (L350), as a models.json provider with a new id, `api: "openai-completions"`, a base URL and
// one model per case, which is how pi-coding-agent builds a custom provider's models.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const packDir = process.argv[2];
if (!packDir) {
  console.error("usage: node scripts/providers-parity.mjs <path to the extracted, installed pi-coding-agent 1.12.0 package>");
  process.exit(2);
}
const pkg = JSON.parse(fs.readFileSync(path.join(packDir, "package.json"), "utf8"));
if (pkg.name !== "@earendil-works/pi-coding-agent" || pkg.version !== "1.12.0") {
  console.error(`expected @earendil-works/pi-coding-agent 1.12.0, found ${pkg.name} ${pkg.version}`);
  process.exit(2);
}
const { composeModelProvider } = await import(pathToFileURL(path.resolve(packDir, "dist/core/provider-composer.js")).href);

const PROVIDER = "custom-x";
const BASE_URL = "http://192.168.1.20:11434/v1";
// The fields a custom model may set (spec "Custom providers", `providers.json` models).
const CASES = [
  { label: "id only", model: { id: "qwen2.5-coder:7b" } },
  { label: "with name", model: { id: "library/llava@q4", name: "LLaVA" } },
  { label: "with contextWindow 4096", model: { id: "tiny", contextWindow: 4096 } },
  { label: "with images", model: { id: "vision", input: ["text", "image"] } },
];
const FIELDS = ["id", "name", "api", "provider", "baseUrl", "reasoning", "input", "contextWindow", "maxTokens", "cost"];

const cases = CASES.map(({ label, model }) => {
  const config = { baseUrl: BASE_URL, api: "openai-completions", apiKey: "PIDROID_PROVIDER_X", models: [model] };
  const provider = composeModelProvider(PROVIDER, undefined, { getProvider: id => (id === PROVIDER ? config : undefined) }, undefined);
  const [m] = provider.getModels();
  return { label, providerId: PROVIDER, baseUrl: BASE_URL, input: model, upstream: Object.fromEntries(FIELDS.map(f => [f, m[f]])) };
});
const out = path.resolve("test/fixtures/providers/model-from-json-1.12.0.json");
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, JSON.stringify({ source: "@earendil-works/pi-coding-agent@1.12.0 dist/core/provider-composer.js modelFromJson", cases }, null, 2) + "\n");
console.log(`wrote ${out}: ${cases.length} cases`);
