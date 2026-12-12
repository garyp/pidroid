// A device-backed tool's result (B47; plan 6b P5): the wrapper's typed value as data, for the model and for programs.
// A list op's value reaches the model with one list entry a line (`modelJson`; Task 6 ruling 1, a recorded B47 defect).
// The tool declares its op's `toolSchema` as `structuredOutputSchema` (src/generated/device-sources.ts), and Durable
// checks `structuredOutput` against it (pi-durable `harness/tool.js` `structuredOutputError`). A typed `DeviceError`
// is data too, `{error: {code, …}}`, matching the schema's error branch, so code mode scripts get it as a value
// (pi-durable `codemode.d.ts`: an error result of a tool with a schema resolves with its value).
//
// It imports only `DeviceError` (./pidroid/device.ts), which installed extensions cannot import: an extension that
// copies this helper (P5) needs its own check for a typed device error, e.g. an error with a string `code` and `data`.
import type { JsonValue } from "@earendil-works/chord/json";
import type { ToolExecutionResult } from "@earendil-works/pi-durable";
import { DeviceError } from "./pidroid/device.ts";

/**
 * The JSON text of `value` for the model. With `listPointer` (a list op's, `DeviceOp.listPointer`) naming an array in
 * `value`, each entry of that array is on its own line, and the keys on the way to it come after their siblings; it
 * is still the JSON of `value` (`JSON.parse` gives it back). Anything else is `JSON.stringify(value, null, 1)`, one property
 * or array element a line, so a single large value (a meeting with 600 participants) keeps whole lines of content
 * when Durable cuts it, not only the frame (final review I2). Durable keeps whole lines when it cuts a tool's output for
 * the model (`outputLimits`; chord `boundOutput` cuts inside a line only when no newline comes before the limit, and
 * the untrusted frame ends in one), so a cut list keeps its first whole entries and the fields beside the list
 * (`truncated`, `notes`) come before it. It is still the JSON of `value` either way.
 */
export function modelJson(value: JsonValue, listPointer?: string): string {
  if (listPointer === undefined || !listPointer.startsWith("/")) return lines(value);
  const tokens = listPointer.slice(1).split("/").map(t => t.replace(/~1/g, "/").replace(/~0/g, "~"));
  return listed(value, tokens) ?? lines(value);
}

/** `value` with a line to each property and array element (`undefined` stays `undefined`, as `JSON.stringify` gives it). */
function lines(value: JsonValue): string {
  return JSON.stringify(value, null, 1);
}

/** `value` with the array at `tokens` one entry a line and each key on the way last; `undefined` if none is there. */
function listed(value: JsonValue, tokens: string[]): string | undefined {
  if (tokens.length === 0) {
    if (!Array.isArray(value)) return undefined;
    return value.length === 0 ? "[]" : `[\n${value.map(v => JSON.stringify(v)).join(",\n")}\n]`;
  }
  if (value === null || typeof value !== "object" || Array.isArray(value) || !Object.hasOwn(value, tokens[0])) {
    return undefined;
  }
  const [key, ...rest] = tokens;
  const inner = listed(value[key] as JsonValue, rest);
  if (inner === undefined) return undefined;
  const others = Object.entries(value)
    .filter(([k, v]) => k !== key && v !== undefined)
    .map(([k, v]) => `${JSON.stringify(k)}:${JSON.stringify(v)}`);
  return `{${[...others, `${JSON.stringify(key)}:${inner}`].join(",")}}`;
}

/** `value` as a tool result: its JSON for the model (`modelJson`), the value for programs, and `details` for the app. */
function dataResult(value: JsonValue, isError: boolean, details?: JsonValue, listPointer?: string): ToolExecutionResult {
  return {
    output: [{ type: "text", text: modelJson(value, listPointer) }],
    structuredOutput: value,
    ...(isError ? { isError: true } : {}),
    ...(details === undefined ? {} : { details }),
  };
}

/** The error result of a typed device error `data`: exactly `{error: data}` (the `toolSchema` error branch). */
export function deviceErrorResult(data: DeviceError["data"]): ToolExecutionResult {
  return dataResult({ error: data as unknown as JsonValue }, true);
}

/**
 * Runs `run` (a device op) and returns its value as the tool's result, with `details(value)` as its details when
 * given; pass the op's `listPointer` for a list op, so the model's text has one list entry a line (`modelJson`). A
 * `DeviceError` becomes the error result `{error: {code, …}}`; any other error is thrown again.
 *
 * `T` is the op's generated result type, which allows additional properties (`[k: string]: unknown`) and so is not a
 * `JsonValue` to TypeScript; the value is JSON all the same, parsed from Rust's reply.
 */
export async function deviceToolResult<T>(
  run: () => Promise<T>,
  details?: (value: T) => JsonValue,
  listPointer?: string,
): Promise<ToolExecutionResult> {
  let value: T;
  try {
    value = await run();
  } catch (e) {
    if (e instanceof DeviceError) return deviceErrorResult(e.data);
    throw e;
  }
  return dataResult(value as JsonValue, false, details?.(value), listPointer);
}
