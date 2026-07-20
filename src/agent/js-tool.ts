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
      "API and network access via a WHATWG-style `fetch`. Use for computation, text/JSON " +
      "transformation, batch file operations, and HTTP requests. Top-level `await` is supported. The " +
      "result has three separate channels: `stdout` (`console.log`), `stderr` (`console.warn`/`.error`), " +
      "and a JSON-serialized return value — end your program with `return <value>;` to produce it (a " +
      "bare trailing expression is not captured); console output streams as the program runs. Available: ECMAScript " +
      "built-ins, `console.{log,warn,error}`, " +
      "`fs.{readFile,writeFile,readdir,stat,exists,mkdir,glob}` (Node fs/promises-style: `readFile(p)` " +
      "→ Uint8Array, `readFile(p, \"utf8\")` → string, `writeFile` accepts string/Uint8Array/ArrayBuffer, " +
      "`readdir(p, {withFileTypes})`, `stat` → `{size, isFile(), isDirectory()}`), " +
      "and `fetch(url, {method, headers, body, signal, redirect})` returning a Response (`.ok/.status/" +
      ".headers/.text()/.json()/.arrayBuffer()/.blob()/.formData()`); `Headers`/`Request`/`Response`/" +
      "`AbortController`/`AbortSignal`/`Blob`/`File`/`FormData` are available. `response.body` is a real " +
      "streaming `ReadableStream` (backpressured, no size cap); the buffered accessors (`.text()/.json()/" +
      ".arrayBuffer()/.blob()`) reject past a 10MB cap instead of truncating. `redirect: \"follow\"|" +
      "\"manual\"|\"error\"` is fully handled. Every request prompts the user for per-origin permission, " +
      "re-checked on every redirect hop. Not available: WebSocket, WebAssembly, Node built-ins, timers, " +
      "or bash — that absence is the sandbox. Runaway or over-budget code is terminated; the `error` " +
      "field explains why.",
    promptSnippet:
      "Execute JavaScript programs (computation, JSON/text transforms, batch file edits) with fs.* filesystem access.",
    promptGuidelines: [
      "Use the javascript tool for computation, structured-data work, and multi-file " +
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
        // mechanism gateToolDef relies on (there is no other way to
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
