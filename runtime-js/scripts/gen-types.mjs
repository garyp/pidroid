// Generates src/generated/capabilities.d.ts from the capability schema (spec §6.3).
// Usage: node scripts/gen-types.mjs [<output path>] (`npm run gen:types` runs it with none, then gen-device-sources.mjs)
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { compile } from "json-schema-to-typescript";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const schemaPath = path.join(root, "../core/schema/capabilities.schema.json");
const out = process.argv[2] ?? path.join(root, "src/generated/capabilities.d.ts");

const schema = JSON.parse(fs.readFileSync(schemaPath, "utf8"));
const ts = await compile(schema, "Request", {
  bannerComment:
    "/* Generated from core/schema/capabilities.schema.json by `npm run gen:types`. Do not edit. */",
  cwd: path.dirname(schemaPath),
});
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, ts);
