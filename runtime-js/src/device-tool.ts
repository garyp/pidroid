// A device-backed tool's result (B47; plan 6b P5): the wrapper's typed value as data, for the model and for programs.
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

/** `value` as a tool result: its JSON for the model, the value for programs, and `details` for the app. */
function dataResult(value: JsonValue, isError: boolean, details?: JsonValue): ToolExecutionResult {
  return {
    output: [{ type: "text", text: JSON.stringify(value) }],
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
 * given. A `DeviceError` becomes the error result `{error: {code, …}}`; any other error is thrown again.
 *
 * `T` is the op's generated result type, which allows additional properties (`[k: string]: unknown`) and so is not a
 * `JsonValue` to TypeScript; the value is JSON all the same, parsed from Rust's reply.
 */
export async function deviceToolResult<T>(
  run: () => Promise<T>,
  details?: (value: T) => JsonValue,
): Promise<ToolExecutionResult> {
  let value: T;
  try {
    value = await run();
  } catch (e) {
    if (e instanceof DeviceError) return deviceErrorResult(e.data);
    throw e;
  }
  return dataResult(value as JsonValue, false, details?.(value));
}
