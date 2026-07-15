// The `javascript` tool — spec §1. Registered through the same customTools
// array as the other seven tools (src/agent/worker.ts), wrapped by
// gateToolDef like write/edit. Talks only to JsEngineManager's run() method;
// no import of the underlying VM engine package or any engine-specific type
// (SC9 — the engine is swappable behind JsEngineManager without touching
// this file).
import { Type, type Static } from "typebox";
import type { AgentToolResult, AgentToolUpdateCallback } from "@earendil-works/pi-agent-core";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import { DEFAULT_TIMEOUT_MS, MAX_TIMEOUT_MS, type JsExecResult } from "./js-engine/types";
import type { JsEngineManager } from "./js-engine/manager";
import type { JavascriptToolResultDetails } from "../pi-rpc/types";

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

/**
 * Render the program's three output channels as labeled sections for the LLM,
 * so stdout, stderr, and the return value stay visually distinct. Empty
 * channels are omitted; when every channel is empty the caller substitutes a
 * placeholder. `returnValue` is only included when defined.
 */
function formatOutputSections(parts: {
  stdout: string;
  stderr: string;
  returnValue?: string;
}): string {
  const sections: string[] = [];
  if (parts.stdout.length > 0) sections.push(`stdout:\n${parts.stdout}`);
  if (parts.stderr.length > 0) sections.push(`stderr:\n${parts.stderr}`);
  if (parts.returnValue !== undefined) sections.push(`return value:\n${parts.returnValue}`);
  return sections.join("\n\n");
}

/** LLM-facing text for a completed run: labeled sections, or a placeholder. */
function formatFinalText(result: JsExecResult): string {
  const body = formatOutputSections(result);
  return body.length > 0 ? body : "(no output)";
}

/**
 * LLM-facing text for a failed run. Captured stdout/stderr are preserved ahead
 * of the error so the model keeps any progress the program printed before it
 * threw, timed out, or was killed. The return value is intentionally omitted —
 * a failed run has none.
 */
function formatErrorText(result: JsExecResult): string {
  const body = formatOutputSections({ stdout: result.stdout, stderr: result.stderr });
  const error = result.error ?? "execution failed";
  return body.length > 0 ? `${body}\n\n${error}` : error;
}

export function createJavascriptToolDefinition(
  cwd: string,
  opts: { manager: JsEngineManager },
): ToolDefinition<typeof javascriptToolSchema, JavascriptToolResultDetails> {
  return {
    name: "javascript",
    label: "javascript",
    description:
      "Execute a JavaScript program in a sandboxed environment with filesystem access via the `fs` " +
      "API. Use for computation, text/JSON transformation, and batch file operations. Top-level " +
      "`await` is supported (guest code runs inside an async function). The result reports three " +
      "channels separately: `stdout` (console.log/info/debug), `stderr` (console.warn/error), and " +
      "the `return value` — end your program with `return <value>;` to produce one (JSON-serialized). " +
      "Console output is streamed as it is produced, so long-running programs can log progress. " +
      "Available: ECMAScript built-ins (JSON, Math, RegExp, Promise, etc.), `console.{log,info,debug," +
      "warn,error}`, and `fs.{readFile,writeFile,readDir,stat,exists,mkdir,glob}` (all awaitable; " +
      "paths are POSIX-absolute or relative to the project root). Not available: fetch, WebAssembly, " +
      "Node built-ins, timers, or bash — that absence is the sandbox. Runaway or over-budget code is " +
      "terminated; the result's `error` field explains why (timeout, memory limit, or abort).",
    promptSnippet:
      "Execute JavaScript programs (computation, JSON/text transforms, batch file edits) with fs.* filesystem access.",
    promptGuidelines: [
      "Prefer the javascript tool over bash for computation, structured-data work, and multi-file " +
        "batch edits; prefer grep/find/ls for exploration.",
      "End javascript programs with `return <value>;` to produce a completion value — a bare trailing expression is not captured.",
    ],
    parameters: javascriptToolSchema,
    executionMode: "sequential",
    async execute(
      _toolCallId,
      params: JavascriptToolParams,
      signal,
      onUpdate: AgentToolUpdateCallback<JavascriptToolResultDetails> | undefined,
    ): Promise<AgentToolResult<JavascriptToolResultDetails>> {
      const timeout = clampTimeout(params.timeout);
      const effectiveSignal = signal ?? new AbortController().signal;
      const result = await opts.manager.run(cwd, params.code, {
        timeout,
        signal: effectiveSignal,
        // Stream console output as it arrives so the UI can show progress for
        // long-running programs. The completion value isn't known yet, so
        // partials carry stdout/stderr only and are flagged streaming:true.
        onOutput: onUpdate
          ? (snapshot) => {
              const details: JavascriptToolResultDetails = {
                stdout: snapshot.stdout,
                stderr: snapshot.stderr,
                streaming: true,
              };
              const text = formatOutputSections(snapshot);
              onUpdate({
                content: [{ type: "text", text: text.length > 0 ? text : "(no output yet)" }],
                details,
              });
            }
          : undefined,
      });
      if (result.error !== undefined) {
        // Thrown (not returned with isError set inline) so the agent loop's
        // standard catch path marks the tool result isError:true — the same
        // mechanism bash and gateToolDef rely on (there is no other way to
        // flag a tool result as an error from inside execute()). Captured
        // stdout/stderr are folded into the message so the model keeps any
        // output the program produced before it failed.
        throw new Error(formatErrorText(result));
      }
      const details: JavascriptToolResultDetails = {
        stdout: result.stdout,
        stderr: result.stderr,
        returnValue: result.returnValue,
      };
      return {
        content: [{ type: "text", text: formatFinalText(result) }],
        details,
      };
    },
  };
}
