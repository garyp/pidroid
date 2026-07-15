// The `javascript` tool — spec §1. Registered through the same customTools
// array as the other seven tools (src/agent/worker.ts), wrapped by
// gateToolDef like write/edit. Talks only to JsEngineManager's run() method;
// no import of the underlying VM engine package or any engine-specific type
// (SC9 — the engine is swappable behind JsEngineManager without touching
// this file).
import { Type, type Static } from "typebox";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import { DEFAULT_TIMEOUT_MS, MAX_TIMEOUT_MS } from "./js-engine/types";
import type { JsEngineManager } from "./js-engine/manager";

const javascriptToolSchema = Type.Object({
  code: Type.String({ description: "JavaScript program to execute." }),
  timeout: Type.Optional(
    Type.Number({
      description: `Timeout in ms (default ${DEFAULT_TIMEOUT_MS}, hard cap ${MAX_TIMEOUT_MS}).`,
    }),
  ),
});

type JavascriptToolParams = Static<typeof javascriptToolSchema>;

function clampTimeout(timeout: number | undefined): number {
  if (timeout === undefined || !Number.isFinite(timeout) || timeout <= 0) return DEFAULT_TIMEOUT_MS;
  return Math.min(timeout, MAX_TIMEOUT_MS);
}

export function createJavascriptToolDefinition(
  cwd: string,
  opts: { manager: JsEngineManager },
): ToolDefinition<typeof javascriptToolSchema, undefined> {
  return {
    name: "javascript",
    label: "javascript",
    description:
      "Execute a JavaScript program in a sandboxed environment with filesystem access via the `fs` " +
      "API. Use for computation, text/JSON transformation, and batch file operations. Top-level " +
      "`await` is supported (guest code runs inside an async function). End your program with " +
      "`return <value>;` to produce a completion value — it is JSON-serialized and included in the " +
      "result, after all console.log/warn/error output (returned in call order). Available: " +
      "ECMAScript built-ins (JSON, Math, RegExp, Promise, etc.), `console.{log,warn,error}`, and " +
      "`fs.{readFile,writeFile,readDir,stat,exists,mkdir,glob}` (all awaitable; paths are POSIX-" +
      "absolute or relative to the project root). Not available: fetch, WebAssembly, Node built-ins, " +
      "timers, or bash — that absence is the sandbox. Runaway or over-budget code is terminated; " +
      "the result's `error` field explains why (timeout, memory limit, or abort).",
    promptSnippet:
      "Execute JavaScript programs (computation, JSON/text transforms, batch file edits) with fs.* filesystem access.",
    promptGuidelines: [
      "Prefer the javascript tool over bash for computation, structured-data work, and multi-file " +
        "batch edits; prefer grep/find/ls for exploration.",
      "End javascript programs with `return <value>;` to produce a completion value — a bare trailing expression is not captured.",
    ],
    parameters: javascriptToolSchema,
    executionMode: "sequential",
    async execute(_toolCallId, params: JavascriptToolParams, signal) {
      const timeout = clampTimeout(params.timeout);
      const effectiveSignal = signal ?? new AbortController().signal;
      const result = await opts.manager.run(cwd, params.code, { timeout, signal: effectiveSignal });
      if (result.error !== undefined) {
        // Thrown (not returned with isError set inline) so the agent loop's
        // standard catch path marks the tool result isError:true — the same
        // mechanism bash and gateToolDef rely on (there is no other way to
        // flag a tool result as an error from inside execute()).
        throw new Error(result.error);
      }
      return {
        content: [{ type: "text", text: result.output.length > 0 ? result.output : "(no output)" }],
        details: undefined,
      };
    },
  };
}
