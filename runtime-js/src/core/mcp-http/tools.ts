// MCP tools as Durable tools (plan 2e Task 5, decisions 4, 6, 9, 13 and 14), ported from pi-coding-agent 1.8.0
// `dist/extensions/mcp/tools.js` (`convertMcpResult`, `createMcpToolDefinition`) and `index.js` (`registerTools`' names).
// Every MCP tool is `deferred` (Durable's `tool_search` loads it; codemode reaches it too), and `replay` follows the
// server's read-only mark. Whether a call runs without asking is Rust's decision, from the server's `tools/list` answer
// as Rust saw it (Task 4); `annotations` here only choose the replay policy. Every MCP tool declares `untrustedContent`
// (B45): a server's answer is external content, so the `approvals` hook frames what the model sees of it.
import { BACKGROUND_CONTEXT, type Context } from "@earendil-works/chord/context";
import type { JsonValue } from "@earendil-works/chord/json";
import type { ToolExecutionResult, ToolRegistration } from "@earendil-works/pi-durable";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import {
  createMcpResultSchema,
  createMcpToolName,
  isMcpInputSchemaDeclarable,
  limitMcpContent,
  normalizeMcpInputSchema,
  toMcpModelContent,
  type CallToolResult,
  type McpOutputSaver,
  type Tool,
} from "@earendil-works/pi-mcp";
import { declareToolTraits } from "../../approvals.ts";
import type { createCallNamingFetch } from "./fetch.ts";
import { ANYTYPE_NOT_CONNECTED, McpNotConnectedError, McpSignInNeededError, type McpConnection } from "./servers.ts";

/** Most tools one server offers the agent; the rest are left out, in list order. */
export const MAX_MCP_TOOLS = 256;
/** Tool names PiDroid supports: the capability identifier rule (`broker/capability.rs` L149–157; MCP `tools.mdx` L217–224). */
const TOOL_NAME = /^[A-Za-z0-9._-]{1,128}$/;
/** Where full outputs and binary resources are saved (the VFS temp dir, `vfs/ops.rs` L21). */
const SAVED_OUTPUT_DIR = "/workspace/.tmp/mcp";

/**
 * Whether PiDroid offers `tool`: its name is one PiDroid supports, and every property name of its input schema is one
 * LLM tool APIs accept (pi-mcp `isMcpInputSchemaDeclarable`: a provider rejects the whole request over another, such as
 * `$filter`, so one tool would fail every request that declares it). The others are left out and counted as skipped.
 */
export function isSupportedTool(tool: Tool): boolean {
  return TOOL_NAME.test(tool.name) && isMcpInputSchemaDeclarable(normalizeMcpInputSchema(tool.inputSchema));
}

/**
 * Names `server`'s tools: tool name → `mcp__<server>__<tool>`, pi-mcp's `createMcpToolName`. `taken` maps each name
 * already given to its owner (`<server>\0<tool>`) across servers; it is updated, and a name stays its owner's. Tools
 * PiDroid does not offer (`isSupportedTool`) are left out, as are repeats of a name and tools past `MAX_MCP_TOOLS`.
 *
 * Upstream `registerTools`, pi-coding-agent 1.8.0 `index.js` L292–307: like Codex, all tools whose names sanitize to the
 * same name get the hash suffix, so which one would keep the plain name does not depend on the order of the list.
 */
export function assignToolNames(server: string, tools: Tool[], taken: Map<string, string>): Map<string, string> {
  const kept: string[] = [];
  for (const tool of tools) {
    if (kept.length === MAX_MCP_TOOLS) break;
    if (isSupportedTool(tool) && !kept.includes(tool.name)) kept.push(tool.name);
  }
  const plain = kept.map(tool => createMcpToolName(server, tool));
  const current = new Set<string>();
  const names = new Map<string, string>();
  for (const tool of kept) {
    const owner = `${server}\0${tool}`;
    const name = createMcpToolName(server, tool, candidate => {
      const existing = taken.get(candidate);
      return (
        (existing !== undefined && existing !== owner) ||
        current.has(candidate) ||
        plain.indexOf(candidate) !== plain.lastIndexOf(candidate)
      );
    });
    taken.set(name, owner);
    current.add(name);
    names.set(tool, name);
  }
  return names;
}

/** Saves into `env` under `/workspace/.tmp/mcp/<server>-<uuid><ext>` and returns the path (upstream `saveToTempFile`, `tools.js` L31–33). */
export function vfsOutputSaver(env: ExecutionEnv, server: string): McpOutputSaver {
  return async (data, extension) => {
    const made = await env.createDir(SAVED_OUTPUT_DIR, { recursive: true }, BACKGROUND_CONTEXT);
    if (!made.ok) throw made.error;
    const path = `${SAVED_OUTPUT_DIR}/${server}-${crypto.randomUUID()}${extension}`;
    const written = await env.writeFile(path, data, BACKGROUND_CONTEXT);
    if (!written.ok) throw written.error;
    return path;
  };
}

type McpDetails = { server: string; tool: string; fullOutputPath?: string };

function textOf(content: { type: string; text?: string }[]): string {
  return content
    .filter(block => block.type === "text")
    .map(block => block.text)
    .join("\n");
}

/**
 * The tool result of an MCP result, upstream `convertMcpResult`, pi-coding-agent 1.8.0 `tools.js` L41–58: the model's
 * output from `toMcpModelContent` then `limitMcpContent`; programs get the whole result without `_meta`; an `isError`
 * result stays one. Resource links name no reader (decision 9: no resource tools).
 */
export async function convertMcpResult(
  server: string,
  tool: string,
  result: CallToolResult,
  saveOutput: McpOutputSaver,
): Promise<ToolExecutionResult> {
  const converted = await toMcpModelContent(server, result, { saveOutput });
  if (result.isError && textOf(converted) === "") {
    converted.push({ type: "text", text: `MCP tool ${server}/${tool} returned an error` });
  }
  const { content, fullOutputPath } = await limitMcpContent(converted, saveOutput);
  const { _meta: _ignored, ...scriptResult } = result;
  const details: McpDetails = { server, tool, ...(fullOutputPath ? { fullOutputPath } : {}) };
  return {
    output: content,
    structuredOutput: scriptResult as unknown as JsonValue,
    details,
    ...(result.isError ? { isError: true } : {}),
  };
}

/**
 * The Durable tool for `tool` of `server`, named `name`. Upstream `createMcpToolDefinition`, pi-coding-agent 1.8.0
 * `tools.js` L70–101 (description L78, schemas L80–82, call L87–98), with Durable's `structuredOutputSchema`,
 * `deferred` and `replay` (decision 14) for upstream's `outputSchema` and `exposure`. The call is made inside
 * `namer.during`, so its `tools/call` request names this tool call to Rust.
 */
export function mcpTool(o: {
  server: string;
  tool: Tool;
  name: string;
  connection: McpConnection;
  namer: ReturnType<typeof createCallNamingFetch>;
  saveOutput: McpOutputSaver;
}): ToolRegistration {
  const { server, tool, connection, namer, saveOutput } = o;
  // Undeclared with its capabilities when the tool is gone (`undeclareCapabilities`, index.ts `forgetTools`).
  declareToolTraits(o.name, { untrustedContent: true });
  const title = tool.title ?? tool.annotations?.title;
  return {
    name: o.name,
    description: tool.description?.trim() || title || `MCP tool ${tool.name} from server ${server}`,
    parameters: normalizeMcpInputSchema(tool.inputSchema),
    structuredOutputSchema: createMcpResultSchema(tool.outputSchema),
    deferred: true,
    // A read-only tool may be run again after a crash, unless its server asks before every tool: then a lease granted
    // for one call must not send it twice (Review Focus 5).
    replay: !connection.entry.askAlways && tool.annotations?.readOnlyHint === true ? "safe" : "unsafe",
    async execute(args, api, context: Context) {
      const params = (args ?? {}) as Record<string, unknown>;
      const signal = context.abortSignal ?? new AbortController().signal;
      let result: CallToolResult;
      try {
        result = await namer.during(tool.name, params, signal, () =>
          connection.callTool(tool.name, params, {
            signal,
            onProgress: progress => void api.details({ server, tool: tool.name, progress }, context).catch(() => {}),
          }),
        );
      } catch (error) {
        if (!(error instanceof McpNotConnectedError) && !(error instanceof McpSignInNeededError)) throw error;
        // The Anytype server's Copy and Rust's sign-in text stand alone (servers.ts).
        const text =
          error instanceof McpSignInNeededError || error.standalone || error.message === ANYTYPE_NOT_CONNECTED
            ? error.message
            : `MCP server "${server}" is not connected: ${error.reason}`;
        return {
          output: [{ type: "text", text }],
          details: { server, tool: tool.name },
          isError: true,
        };
      }
      return convertMcpResult(server, tool.name, result, saveOutput);
    },
  };
}
