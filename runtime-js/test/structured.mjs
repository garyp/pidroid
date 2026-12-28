// Checks a tool's `structuredOutput` as a script gets it. A value that does not match the schema fails a script's call
// but is silently dropped from a model's, so each success path is checked against the schema.
import assert from "node:assert/strict";
import { compile } from "@earendil-works/pi-schema";
import { formats } from "@earendil-works/pi-schema/formats";

/**
 * Asserts that `value` is JSON and matches `tool`'s `structuredOutputSchema`, compiled as Durable compiles it
 * (pi-durable `harness/tool.js`, `structuredOutputError`); returns `value`.
 */
export function checkStructured(tool, value) {
  assert.ok(tool.structuredOutputSchema, `${tool.name} declares no structuredOutputSchema`);
  assert.notEqual(value, undefined, `${tool.name} returned no structuredOutput`);
  // No `undefined` property and nothing else that JSON drops or changes.
  assert.deepStrictEqual(value, JSON.parse(JSON.stringify(value)), `${tool.name}: not plain JSON`);
  const validator = compile(tool.structuredOutputSchema, { formats, unresolvedRefs: "reject" });
  assert.ok(validator.check(value), `${tool.name}: ${JSON.stringify(validator.errors(value))} in ${JSON.stringify(value)}`);
  return value;
}
