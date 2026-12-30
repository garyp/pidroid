// The `mcp_servers` system prompt section (plan 2e Task 6, decision 4): upstream's `renderServersSection`,
// pi-coding-agent 1.8.0 `dist/extensions/mcp/index.js` L77–128, with `serversSectionIntro` (L86–93), `truncate` (L94–98)
// and `sliceHead` (`dist/core/tools/truncate.js` L221–228). Every listed server's tools are deferred, so every server's
// reach is `tool_search` (upstream's `deferred` exposure, L118). PiDroid lists every server Rust's `mcp_config` lists
// (on, and not waiting for a token), connected or not, as upstream lists every enabled server.
import { mcpNamespace, mcpServerSummary } from "@earendil-works/pi-mcp";

/** Name of the system prompt section that lists the servers whose tools are not declared (upstream L76). */
export const MCP_SERVERS_SECTION = "mcp_servers";
/** Characters of a server description in the section (upstream `MAX_SERVER_DESCRIPTION_CHARS`, L79). */
const MAX_SERVER_DESCRIPTION_CHARS = 250;
/** Characters of the whole section (upstream `MAX_SERVERS_SECTION_CHARS`, L84). */
export const MAX_SERVERS_SECTION_CHARS = 4096;
/** How the tools of every listed server are reached. */
const REACH = "tool_search";

function isHighSurrogate(code: number): boolean {
  return code >= 0xd800 && code <= 0xdbff;
}

function isLowSurrogate(code: number): boolean {
  return code >= 0xdc00 && code <= 0xdfff;
}

/** At most the first `maxUnits` UTF-16 code units of `text`, without splitting a surrogate pair (upstream `sliceHead`). */
function sliceHead(text: string, maxUnits: number): string {
  const end = Math.max(0, maxUnits);
  return isHighSurrogate(text.charCodeAt(end - 1)) && isLowSurrogate(text.charCodeAt(end)) ? text.slice(0, end - 1) : text.slice(0, end);
}

/** Upstream `truncate` (L94–98). */
function truncate(text: string, max: number): string {
  if (text.length <= max) return text;
  return max <= 1 ? "" : `${sliceHead(text, max - 1).trimEnd()}…`;
}

/** Upstream `serversSectionIntro` (L86–93) for servers that are all reached with `tool_search`. */
const INTRO = "MCP servers whose tools are not declared to you. Load the tools of `tool_search` servers with `tool_search`.";

/**
 * The `mcp_servers` section: every server, by name, with how its tools are reached and a one-line summary (its
 * description, else the first line of its instructions). Descriptions shrink to fit the cap; when the server lines alone
 * do not fit, the last servers are left out and counted in a closing line. Undefined when there are no servers.
 */
export function renderServersSection(
  servers: readonly { name: string; description: string; instructions?: string }[],
): string | undefined {
  const listed = [...servers].sort((a, b) => a.name.localeCompare(b.name));
  if (listed.length === 0) return undefined;
  const heads = listed.map(server => `- ${mcpNamespace(server.name)} (${REACH})`);
  const omitted = (count: number): string[] =>
    count > 0 ? [`- … ${count} more server${count === 1 ? "" : "s"}; find their tools with api()`] : [];
  // Characters of the intro, the first `kept` server lines without descriptions, and the omission line.
  const size = (kept: number): number => [INTRO, ...heads.slice(0, kept), ...omitted(listed.length - kept)].join("\n").length;
  let kept = listed.length;
  while (kept > 0 && size(kept) > MAX_SERVERS_SECTION_CHARS) kept--;
  // Each description also takes a ": " separator.
  const perServer =
    kept === 0 ? 0 : Math.min(MAX_SERVER_DESCRIPTION_CHARS, Math.floor((MAX_SERVERS_SECTION_CHARS - size(kept)) / kept) - 2);
  const lines = listed.slice(0, kept).map((server, index) => {
    const summary = perServer > 0 ? truncate(mcpServerSummary(server.description, server.instructions), perServer) : "";
    return summary ? `${heads[index]}: ${summary}` : heads[index];
  });
  return [INTRO, ...lines, ...omitted(listed.length - kept)].join("\n");
}

/** Bytes of a server's instructions kept as its namespace's instructions. They reach the model. */
const MAX_INSTRUCTIONS_BYTES = 8 * 1024;

/** A server's instructions as its namespace's: at most `MAX_INSTRUCTIONS_BYTES`, a cut marked. */
export function namespaceInstructions(text: string): string {
  const bytes = new TextEncoder().encode(text);
  if (bytes.length <= MAX_INSTRUCTIONS_BYTES) return text;
  let end = MAX_INSTRUCTIONS_BYTES;
  while (end > 0 && (bytes[end] & 0xc0) === 0x80) end--;
  return `${new TextDecoder().decode(bytes.subarray(0, end))}\n[instructions cut at ${MAX_INSTRUCTIONS_BYTES / 1024} KiB]`;
}
