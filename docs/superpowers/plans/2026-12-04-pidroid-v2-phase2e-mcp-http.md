# PiDroid v2 Phase 2e (mcp-http Built-in) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The user connects remote MCP servers (Streamable HTTP) in Settings, and the agent finds and calls their tools, each tool asking on a card unless the server marks it read-only.

- A server is added in trusted Settings: a name, a URL, an optional description and an optional static token. The token is a sealed secret with the generic binding (spec §7.3 Secrets); JS only sees its placeholder.
- Each server is its own Durable extension with a code-mode `namespace`. Its tools are `mcp__<server>__<tool>` and **deferred**: the model loads them with upstream `tool_search` or calls them from `codemode` scripts.
- Each tool is its own capability, `mcp:<server>/<tool>`, `ask` unless the server annotates it `readOnlyHint` (spec §7.3 table L360). Rust enforces it at egress, on the `tools/call` request itself, and learns `readOnlyHint` from the server's `tools/list` answer as it passes through egress, never from JS.
- An unreachable server never blocks the agent: it is shown as not reachable in Settings, and the agent's other tools work.

**Architecture:**

- **Upstream client, unchanged (pi-mcp 1.8.0).** `McpClient` over `StreamableHttpTransport` with an injected `fetch`, `createMcpToolName`, `mcpNamespace`, `mcpServerSummary`, `normalizeMcpInputSchema`, `createMcpResultSchema`, `toMcpModelContent` and `limitMcpContent`. The global `fetch` is Rust egress (grants, SSRF filter, redirect checks, placeholder rule).
- **Upstream exposure, unchanged (pi-durable 1.8.0).** One extension per server with `namespace` (README L470: "for example one extension per MCP server"), tools `deferred: true`, and Durable's own `tool_search` extension (README L453: "Use it for large tool sets, such as an MCP server's"). Codemode scripts reach deferred tools too (`dist/codemode/codemode.js` L199), so this is pi-coding-agent's `deferred` exposure, which "can be reached through either indirect mechanism" (pi-coding-agent 1.8.0 `docs/mcp.md` L255).
- **Rust is the boundary.** Rust owns `config/mcp.json`, the token, and an **MCP-aware egress rule** for each configured endpoint URL:
  - the endpoint needs no `net:` card (configuring it in trusted Settings is the consent);
  - only an allowlist of JSON-RPC methods is sent;
  - a `tools/call` body is checked as `mcp:<server>/<tool>` with its `arguments`, against the fetch's tool call (its lease, or its card);
  - a `tools/list` answer is read as it streams to JS, and its `readOnlyHint`s become the broker's read-only defaults.
- **The ported glue (JS, PiDroid's own):** the connection manager (pi-coding-agent 1.8.0 `dist/extensions/mcp/runtime.js`: connect retries, session-expiry retry), the tool adapter (`tools.js` `createMcpToolDefinition`, `convertMcpResult`), the `mcp_servers` section (`index.js` `renderServersSection`), and a `fetch` wrapper that names a `tools/call` request's tool call by its signal (upstream sends no per-request signal: `client.js` L544, `streamable-http.js` L346).

**Tech Stack:**

- Rust 1.97.0; runtime-js on Pi Durable, pi-ai, pi-codemode, chord and pi-schema **1.8.0** (pinned, `runtime-js/package.json` L17–21);
- Flutter 3.50.1, frb 2.13.0;
- **new (runtime-js):** `@earendil-works/pi-mcp` **=1.8.0** (latest, 2026-12-03), `buffer` **=6.0.3**, `@noble/hashes` **=2.4.0**;
- **new (Rust):** `sse-stream` **=0.3.0** (crates.io latest, 2026-09-18). See "Dependencies".

**Spec:** [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md):

- §7.7 L535 (mcp-http: "MCP over Streamable HTTP … built on pi-mcp's primitives. Servers use static tokens through the generic secret binding … Each MCP tool is its own capability, `mcp:<server>/<tool>`, defaulting to `ask` unless the server annotates the tool read-only");
- §7.3: capability table L360, core-only set L362, Approvals L364–373 (steps 4, 5 and 7), Secrets L393–401 ("The same binding mechanism serves MCP servers", L401), Network egress L403–409;
- §7.6 L495 (an MCP tool row has no view: the fallback row);
- §9 L732 (risk: "An MCP server's tools all share one origin" → one capability per tool);
- §11 Phase 2 L811; Later L859–860 (MCP OAuth; pipe transports);
- §14 L922 (the Node shims pi-mcp needs on QuickJS);
- Appendix B L1007 (MCP client: "v1 built-in: mcp-http (Streamable HTTP only)").

**Inputs:**

- [Phase 2 overview](2026-11-28-pidroid-v2-phase2-overview.md) §2e (L94–104) and its cross-plan rules (L106–110);
- the [2c plan](2026-12-02-pidroid-v2-phase2c-codemode.md) (a call's `fetch` is named by its signal, Task 5; the core asks inside a call's host calls, Task 4; nested calls on the card, Task 6) and [rulings](2026-12-02-pidroid-v2-phase2c-codemode-rulings.md);
- the [2d plan](2026-12-04-pidroid-v2-phase2d-skills.md) and [rulings](2026-12-04-pidroid-v2-phase2d-skills-rulings.md) (format of this plan; `config/skills.json` as the model for `config/mcp.json`);
- the [Pi 1.8.0 upgrade plan](2026-12-04-pidroid-v2-pi-1.8-upgrade.md) (done before 2e);
- `CLAUDE.md` (upstream first, dependencies, pre-release data policy, testing cadence, autonomy).

---

## Decisions (owner may override)

The owner asked for this phase to be planned and started without review (`CLAUDE.md`, "Autonomy between phases"). Each open question is decided here; the owner sees this list at the end of the phase.

1. **How is a server configured?**
   - **Options:** (a) a Settings page in trusted UI, stored by Rust; (b) an `mcp.json` file the user or agent edits under `/files`, as pi-coding-agent reads `mcp.json`; (c) both.
   - **Chosen: (a).** Settings → MCP servers, stored in `config/mcp.json` (outside the VFS, written only by trusted UI, exported and restored like `config/skills.json`). Fields: name, URL, description, token, token header, On, "On my local network", "Ask before every tool". The token is the secret `mcp-<name>`, bound to the endpoint's origin, header `authorization` with prefix `Bearer ` (or a custom header with no prefix).
   - **Why:** adding a server widens what the agent reaches, so it is a core-only action (spec L362: "change grants or secrets … only through the trusted UI"). A file the agent can write would let a prompt-injected agent add a server. The fields are pi-mcp's shared `mcpServers` shape, minus stdio, OAuth and `env` (`dist/config.d.ts` L1–20), so a later import of a pi `mcp.json` maps onto it.
   - **Cost if wrong:** no copy-paste of a desktop `mcp.json`; an import action can be added later on the same store.
   - A server's **name cannot be changed** after it is added (delete and add again). That keeps its secret name, grants and tool names stable.
2. **How do `mcp:<server>/<tool>` and `readOnlyHint` map to ask/allow?**
   - **Chosen:**
     - Default `ask`; `allow` when Rust saw the server mark the tool `readOnlyHint: true` in its last `tools/list` answer **and** the server's "Ask before every tool" is off (the default).
     - The card shows the server, the tool and the call's **arguments** (a new `Params::Mcp { args }`). "Once" covers exactly those arguments. "1 hour" and "Always" cover the tool with any arguments, as `device:intents.open` lasting answers cover an origin (`broker/approvals.rs` L640–662).
     - Rust checks the `tools/call` request in egress (see 3), so the gate is only flow control (spec L370).
   - **Why:** spec L360 and L366 ("ask approvals bind concrete host-call parameters, shown to the user"). A card that says only "call `create_issue` on `github`" binds nothing the user can judge. The MCP spec says annotations are untrusted "unless they come from trusted servers" (MCP 2025-11-25 `server/tools.mdx` L212–215); a server the user configured is trusted for hints, and "Ask before every tool" withdraws that trust per server.
   - **Why Rust reads the hint itself:** taking it from JS would make an `allow` depend on JS behaving (spec §4 anti-goal, L128).
   - **Cost if wrong:** one more Rust module (the `tools/list` observer). Lasting grants per tool and arguments would be a one-line change in `approvals.rs`.
3. **Where is the capability enforced?**
   - **Chosen:** in egress, per request to a configured endpoint (Task 4). A `tools/call` that names no tool call, or whose arguments no grant or lease covers, asks on the call's card (spec L372, step 7) or is refused `CapabilityRequired`. Other methods go only through an allowlist: `initialize`, `ping`, `tools/list`, `server/discover`, `notifications/initialized`, `notifications/cancelled`, `notifications/progress`, and JSON-RPC responses (no `method`).
   - **Why:** the only host call an MCP tool makes is a `fetch`. Without this rule any extension could POST `tools/call` to the endpoint once `net:` allowed the origin (spec §9 L732 names exactly this risk).
   - **Cost if wrong:** egress learns one protocol. The rule is self-contained in `egress/mcp.rs`.
4. **Deferred behind `tool_search`?**
   - **Options:** (a) pi-coding-agent's default `codemode` exposure (only codemode reaches them); (b) `deferred` (tool_search loads them, codemode reaches them too); (c) `direct` (declared in every request).
   - **Chosen: (b).** Every MCP tool is `deferred: true`. Durable's `createToolSearchExtension()` is installed, unchanged, while at least one server is on. Codemode (on by default since 2c) reaches the same tools. The `mcp_servers` section is upstream's text with each server's reach `tool_search`.
   - **Why:** Durable, the framework PiDroid runs on, recommends exactly this for MCP (README L453, L470), and its `tool_search` description was written for it (`dist/tool-search/tool-search.js` L13: "For MCP tool discovery, always use `tool_search`"). A tool loaded by `tool_search` is called directly, so its approval card names the MCP tool, not a script. pi-coding-agent's default `codemode` differs from (b) only in which discovery tool it activates (`tools.js` L23–25).
   - **Cost if wrong:** switching to (a) is not installing `tool_search` and changing the section's reach word.
5. **A server unreachable at boot?**
   - **Chosen:**
     - Every server on is connected in the background after `boot`, without delaying `resume` or the first request, as upstream does for non-`direct` tools (`docs/mcp.md` L101).
     - Transient failures are retried with upstream's delays `[250, 1000]` ms (`runtime.js` L23).
     - The server's extension (namespace, no tools) stays installed and listed.
     - It shows `Not reachable: <reason>` in Settings, with **Reconnect**. One Inbox notice is filed per failure episode (cleared when it connects).
     - Upstream also waits for servers when the model needs them (`docs/mcp.md` L101). PiDroid's equivalent: a `beforeTool` hook on `tool_search` and `codemode` gives each server not connected one more attempt, waiting at most `MCP_WAIT_MS` (10 s, upstream `DEFAULT_STARTUP_WAIT_MS`, `index.js` L40) and at most once per `MCP_RETRY_GAP_MS` (30 s) per server.
     - A dropped connection reconnects on the next call; a 404 for an expired session is retried once on a new session (`runtime.js` L208–237).
   - **Why:** upstream behaviour; the phone may be offline at boot.
   - **Cost if wrong:** a server that keeps failing costs at most one 10 s wait per 30 s of tool searching.
6. **How are results size-limited?**
   - **Chosen:** upstream, unchanged. `toMcpModelContent` then `limitMcpContent` (text over `MCP_OUTPUT_MAX_BYTES` = 20 KiB is cut in the middle, `output-limit.js` L6–34). Full text and binary resources are saved under `/workspace/.tmp/mcp/` (the VFS temp dir, `vfs/ops.rs` L21) and the model is told the path, as pi-coding-agent saves them to temp files (`tools.js` L30–33).
   - Further caps: pi-mcp `maxMessageBytes` 4 MiB (default 16 MiB, `transport.js` L2), Rust's `tools/list` observation 4 MiB, and 256 tools per server.
   - **Cost if wrong:** saved outputs accumulate in `/workspace/.tmp` until the user or agent clears it.
7. **The test servers.**
   - **Chosen:**
     - **Desktop:** a small MCP responder in `core/test-support` (`McpTestServer`), on hyper like `ScriptedServer`. It answers `initialize`, `tools/list`, `tools/call` and `ping` by id, in JSON or SSE, with a session id, and records requests. Tests also make it expire a session, overflow a size, or answer 503.
     - **Emulator:** `MockServer.kt` gains `/mcp`, reached as `http://mcp.test/mcp` through the debug core's origin rewrite (`jni/mod.rs` L103–110, L193–197).
   - **Why not the official Rust SDK (`rmcp`):** tests need byte-level control (SSE vs JSON, bad annotations, oversize, 404 expiry) more than conformance breadth. pi-mcp is the conformance reference on the client side.
   - **Cost if wrong:** a protocol detail the hand-written responders get wrong. pi-mcp's own tests cover the client.
8. **Node shims for pi-mcp on QuickJS** (spec §14 L922).
   - **Chosen:**
     - `Buffer` from `buffer@6.0.3`, through esbuild `inject`, so free `Buffer` references in the bundle resolve to it and no global is defined. Only pi-mcp references `Buffer` today: pi-ai, pi-schema and pi-codemode have none, and pi-durable only in a comment, `images/thread.js` L101.
     - `createHash("sha256")` in `src/node-shims/crypto.ts` over `@noble/hashes` `sha256` (`createMcpToolName` hashes long names, `naming.js` L19).
     - Stub `node:process` and `cross-spawn` modules, for `StdioTransport`'s imports (`stdio.js` L1–3), which esbuild must resolve although the class is dropped (pi-mcp `package.json` `sideEffects: false`).
     - No loopback-server stub: `node:http` is imported only under the `./oauth` export (`oauth/callback.js` L1), which PiDroid does not import.
   - **Cost if wrong:** two small npm packages; replacing either with a native shim is local to `node-shims/`.
9. **Not in 2e** (recorded under "Known gaps"):
   - MCP OAuth (spec L859);
   - resources and prompts: no `list_mcp_resources`/`read_mcp_resource` tools, and egress refuses `resources/*` and `prompts/*`;
   - sampling, elicitation and roots (no client capabilities are advertised);
   - the server-to-client GET stream (`openGetStream: false`), so a `tools/list_changed` notification is seen only on the next connection;
   - stdio and pipe transports (spec L860).
10. **Plain `http://` URLs.** Allowed, as pi-mcp's schema allows them (`config-schema.js` L90–91). A token is sent only over `https` or to a server marked "On my local network", which is upstream's rule for credentials (`docs/mcp.md` L214: "`url` must use HTTPS, except on `localhost`, `127.0.0.1`, or `[::1]`"). Cost: none.
11. **Local-network servers.** "On my local network" lets egress connect to private, loopback and link-local addresses for **that endpoint URL only** (spec L407: "blocked unless explicitly granted"; configuring the server is the grant). Cost: a server on the LAN needs the switch.
12. **Deleting a server or changing its URL** revokes every `mcp:<server>/*` grant, forgets its read-only set and removes its token, so a later server under the same name inherits nothing. Cost: the user answers cards again after changing a URL.
13. **Tool names.** A tool whose name breaks the capability identifier rule (1–128 of `[A-Za-z0-9._-]`, `broker/capability.rs` L149–157, which is the MCP spec's own SHOULD set, `server/tools.mdx` L217–224) is left out and counted as skipped in Settings. Installed extensions may not name a tool `mcp__…` (manifest check), so they cannot shadow an MCP tool. Cost: a nonconforming server loses those tools.
14. **Replay.** A tool the server marks read-only is `replay: "safe"`; every other MCP tool is `"unsafe"`, so a restart ends it `interrupted` instead of calling twice. Cost: none.
15. **Client identity and protocol.** `clientInfo` is `{ name: "pidroid", version: <mcp-http package.json version> }`, with `protocol: "auto"` (pi-mcp's default: `initialize` first, the stateless 2026-07-28 revision only for servers that reject it, `protocol/types.d.ts` L16–20).

---

## Upstream cross-check (2026-12-04)

**Versions** (`npm view <pkg> version`, 2026-12-04): `@earendil-works/pi-mcp` **1.8.0** (2026-12-03), pi-coding-agent **1.8.0**, pi-durable **1.8.0** (pinned). The overview names pi-mcp and pi-coding-agent **1.7.0**; 1.8.0 changes the answer in two places (rows "1.7.0 → 1.8.0" and "Exposure"). Packed copies: `scratchpad/pi18/pimcp/package`, `scratchpad/pi18/picoding/package`, `scratchpad/pi18/pi-durable/package`. The MCP specification is cited from `modelcontextprotocol/modelcontextprotocol` `docs/specification/2025-11-25/` (fetched 2026-12-04).

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Public API | pi-mcp 1.8.0 `dist/index.js` L1–13 | `McpClient`, `StreamableHttpTransport`, `createMcpToolName`, `mcpNamespace`, `mcpServerSummary`, `normalizeMcpInputSchema`, `createMcpResultSchema`, `toMcpModelContent`, `limitMcpContent`, `MCP_OUTPUT_MAX_BYTES`, `McpSessionExpiredError`, `McpHttpError` are exported from `.`. `StdioTransport` is too, so its imports must resolve. | 1, 5 |
| Injected fetch | `dist/transports/streamable-http.d.ts` L26–36 (`fetch?: McpFetch`, `openGetStream`, `maxMessageBytes`, `headers`); `streamable-http.js` L237 (`options.fetch ?? globalThis.fetch`), L259–275 (POST, `accept: application/json, text/event-stream`, `body: JSON.stringify(message)`), L344–346 (signal is the transport's own, plus the request's only on the stateless revision) | The body is one JSON string, so a wrapper can read `method`, `params.name` and `params.arguments`. No request carries the caller's signal. | 5, 6 |
| Request signal | `dist/client.js` L517–556 (`requestInternal`: `sendController: new AbortController()` L544; `options.signal` only cancels, L552); L396–397 (`callTool` → `{ name, arguments }`) | A `fetch` made for `callTool` names no tool call unless PiDroid's wrapper names it (decision 3; 2c owner answer 8). | 6 |
| Naming | `dist/naming.js` L15–21 (`mcp__<server>__<tool>`, `[^A-Za-z0-9_]`→`_`, 64 chars, sha256 suffix), L26–28 (`mcpNamespace`), L33–36 (`mcpServerSummary`); L6 imports `createHash` from `node:crypto` | Used as is. | 1, 5 |
| Results | `dist/model-content.js` L10–14, L17–45 (resource links, blobs via `saveOutput`, `Buffer.from` L30); `dist/output-limit.js` L6 (20 KiB), L12–34 (`limitMcpContent`), L39–58 (`truncateMiddle`, `Buffer` L40) | Used as is with a `saveOutput` over the VFS. | 5 |
| Protocol | `dist/protocol/types.d.ts` L3 (`2025-11-25`), L8 (supported), L14 (`2026-07-28` stateless), L16–20 (`auto`); `client.js` L6 (30 s default timeout); `transport.js` L2 (16 MiB) | `auto` kept. Egress allows `server/discover` for stateless servers. | 4, 5 |
| Node imports | `dist/transports/stdio.js` L1–3 (`node:child_process`, `node:process`, `cross-spawn`), L10 (top-level `process.platform`); `oauth/callback.js` L1 (`node:http`, `./oauth` only); `protocol/http-headers.js` L24 (`Buffer`); `package.json` (`sideEffects: false`; deps `cross-spawn` 7.1.2, `pi-schema` 1.8.0) | PiDroid already aliases `child_process` (`src/node-shims/child_process.ts`); it lacks `process`, `cross-spawn`, `createHash` and `Buffer`. `TextDecoder` streaming, `AbortSignal.any`/`timeout`, `ReadableStream` bodies and `URL.canParse` already exist (`core/pidroid-core/src/shims/globals.js` L279–332, L366–396, L504, L1332–1424). | 1 |
| Config shape | `dist/config.d.ts` L1–20, L49; `config.js` L30 (server names: letters, digits, `_`, `-`); `config-schema.js` L90–91 (`url` `^https?://`) | PiDroid stores the HTTP subset. | 2 |
| Tool adapter | pi-coding-agent 1.8.0 `dist/extensions/mcp/tools.js` L41–58 (`convertMcpResult`: empty `isError` text L47–49; `structuredContent` without `_meta`), L59–69 (annotation hints), L70–101 (`createMcpToolDefinition`: description fallback L78, `normalizeMcpInputSchema` L80, `createMcpResultSchema` L82, `namespace` L84, `callTool(tool.name, params ?? {}, {signal, timeoutMs, onProgress})` L87–99) | Ported to Durable's `ToolRegistration` (`structuredOutputSchema`, `deferred`). | 5 |
| Registration | `index.js` L281–340 (`registerTools`: namespace L285–291, collision-safe names L292–305, tools a server dropped become hidden L336–340) | Ported: a server's extension is reinstalled with its current tools (Durable `Registry.install` replaces in place, `dist/harness/types.d.ts` L475–479). | 5 |
| Section | `index.js` L77–128 (`mcp_servers`, 250 chars per description, 4096 chars in all, intro L86–93) | Ported verbatim; every server's reach is `tool_search`. | 6 |
| Connections | `runtime.js` L20 (60 s timeout), L23 (`[250, 1000]`), L64–71 (`StreamableHttpTransport({url, headers, authProvider})`), L208–237 (`withClient`: session-expiry retry once; tool calls never retried for transient errors), L311–336 (`McpClient` options; `listTools` only when the server has the tools capability) | Ported. `roots` is not advertised (a phone path means nothing to a remote server). | 5 |
| Exposure | pi-coding-agent 1.8.0 `docs/mcp.md` L218–255 (default `codemode`; `deferred` loads via `tool_search`; both reach either way, L255), L101 (background connect; waits only when needed) | **Changed from the overview's reading:** pi-coding-agent's default is `codemode`, not deferred. PiDroid takes `deferred` (decision 4). | 6 |
| Durable | pi-durable 1.8.0 `dist/harness/types.d.ts` L365–376 (`callers`, `deferred`), L426–444 (`ToolNamespace`, `Extension.namespace`), L157–175 (`ToolExecutionResult`), L498–502 (`modelTools`); README L443–453, L470; `dist/codemode/codemode.js` L87 (section omits deferred), L199–214 (scripts call deferred tools; namespaces); `dist/harness/agent.d.ts` L16–22 (`addTools` by name: a reconnecting server's tool is offered once it is back); `dist/tool-search/tool-search.d.ts` L12–13, `tool-search.js` L12–13 | Upstream has the whole exposure model; PiDroid writes none of it. | 6 |
| Credentials | `docs/mcp.md` L204–216 (bearer `Authorization`; HTTPS except loopback) | Same header default and https rule (decision 10). | 2 |
| MCP spec | `server/tools.mdx` L212–215 (annotations untrusted unless from trusted servers), L217–224 (tool names); `basic/transports.mdx` L92 (Accept both types), L96–103 (202; JSON or SSE), L199–218 (`MCP-Session-Id`, 404 → new session) | Decisions 2 and 13; the test servers. | 2, 4, 7 |
| 1.7.0 → 1.8.0 | pi-mcp `CHANGELOG.md` 1.8.0 L3–20 | Adds the stateless 2026-07-28 revision (`server/discover`, `Mcp-Method`/`Mcp-Name`/`Mcp-Param-*` headers, `subscriptions/listen`), `McpInitializeRejectedError`, `connectTimeoutMs`. Egress's method allowlist includes `server/discover`; PiDroid never calls `listen`. | 4, 5 |
| SSE in Rust | `sse-stream` 0.3.0 `src/stream.rs` L67–80 (`SseStream::from_bytes_stream`) | Parses an observed `text/event-stream` body. | 4 |

**What upstream has no equivalent for, so PiDroid builds it:**

- the Rust store, Settings screens and token binding (pi-coding-agent edits `mcp.json` files);
- egress enforcement of `mcp:<server>/<tool>` and Rust's own reading of `readOnlyHint` (pi-coding-agent trusts its permission extensions in-process, `docs/mcp.md` L279–284);
- naming a `tools/call` request's tool call by its signal (the 2c fetch rule);
- the test servers.

**Where PiDroid differs from pi-coding-agent 1.8.0, and why:**

| pi-coding-agent 1.8.0 | PiDroid | Why |
|---|---|---|
| `mcp.json` files, user and project | Settings, `config/mcp.json`, trusted UI only | Spec L362 (core-only); the agent must not add servers. |
| stdio, HTTP, OAuth, `${ENV}` headers | Streamable HTTP; one static token as a sealed secret | Spec L535, L859; no processes on Android. |
| Default exposure `codemode`; `direct`, `hidden`, `toolExposure` | Always `deferred` (tool_search and codemode) | Durable's MCP pattern (README L453); decision 4. |
| Permission extensions read `annotations` in-process | Rust reads `readOnlyHint` from the server's answer, and checks every `tools/call` body | Spec §7.3: Rust is the boundary. |
| Resource tools (`list_mcp_resources`, …) | None; resource links shown without a reader | Decision 9. |
| GET stream open; follows `list_changed` | No GET stream; tools refreshed on (re)connect | Decision 9: one fewer long-lived request through egress. |
| Full output in OS temp files | `/workspace/.tmp/mcp/` | The VFS is what the model reads. |
| Not durable | `replay` from `readOnlyHint` | Decision 14. |
| Reports problems once after startup (TUI) | Settings status, one Inbox notice per failure episode | No TUI. |

## Security and prompt-injection exposure

- **Secrets never enter the runtime** (spec L324). JS sees `pidroid-secret:mcp-<name>` in the token header. Rust substitutes it only in that header and only toward the endpoint's origin (`egress/secrets.rs`). A redirect elsewhere drops it (existing cross-origin stripping). Restore leaves tokens out (spec L449), so a restored server shows `Token needed`.
- **Every non-read-only call shows a card with its arguments**, whether the model calls the tool directly, a codemode script calls it (spec L372), or an extension POSTs to the endpoint itself. Egress parses the body, so a declaration in JS that lies about the arguments still asks for the real ones.
- **Read-only hints are the server's**, as Rust saw them in the `tools/list` answer. JS cannot mark a tool read-only. A server the user configured can still mislabel a destructive tool, which the MCP spec warns about (`tools.mdx` L212–215). Settings shows each tool as `Runs without asking` or `Asks first`, and "Ask before every tool" turns hints off for that server.
- **Server text is untrusted model input:** tool names, descriptions, schemas, instructions and results reach the model like web content. In trusted UI they appear only inside `AgentContentFrame` with card-unsafe characters replaced (`broker/capability.rs` L171). The card's server and tool names are Rust's own, checked identifiers; the arguments are shown cut and cleaned.
- **Reach:** the endpoint URL needs no `net:` card, but only that exact URL, with the method allowlist. Every other path on the origin, and every redirect hop, goes through the ordinary `net:` rules and SSRF filter. Only "On my local network" opens private ranges, and only for that URL.
- **Durable replay:** unsafe calls end `interrupted` after a restart. A call parked on its card when the process dies is rerun through the gate after restart. If its server has not reconnected by then, Durable ends it `unavailable` (Known gaps).

## Scope decisions (made while writing this plan)

- **mcp-http is core-only by design** (preflight F15 style, as `skills`). It uses host calls `mcp_config` and `mcp_status`, installs extensions at run time, and declares capabilities per tool. It joins the 2c Audit list: `mcp_config`, `mcp_status`, `installRuntimeExtension`, `declareCapabilities`. It is not in `PUBLIC_BUILTINS` (`build-plugin.mjs` L87).
- **Stored format.** `config/mcp.json` is `{"version":1,"servers":[{"name","url","description","on","localNetwork","askAlways","auth":{"header","prefix"}|null}]}`. Any other `version` is refused with `mcp.json version <n> is not supported; delete the data directory` (CLAUDE.md). `policy.db` keeps `VERSION` 6: `Params::Mcp` and the notice kind `McpUnreachable` are additive, and no stored row changes meaning.
- **Observed tools live in memory** (per Rust process). After a process start every tool asks until its server's first `tools/list` passes egress, which happens before any of its tools is registered.
- **Extension names:** a server's extension is named `mcpNamespace(server)` (`mcp__<server>` with `-`→`_`). Installed extension names are `^[a-z0-9-]{1,64}$` (`ext/manifest.rs` L163), so they cannot collide. Two server names that differ only in `-`/`_` are refused (pi-coding-agent `config.js` L87).

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2d, the UX batch and the app-test fix-ups apply unchanged:**
  - exact pins;
  - build Rust from `core/`;
  - no real API keys in tests (`test-key` against loopback mocks);
  - the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`);
  - frb API without data enums or `u64`;
  - trusted UI rules: Rust text only on cards, agent and server text inside `AgentContentFrame`;
  - commits by explicit path, never `git add -A`.
- **Testing cadence (CLAUDE.md, owner 2026-12-04):** each task runs only the tests named in its steps. The full `scripts/test.sh` runs at the milestone (Task 6, step 6) and in Task 10, with the emulator `ui` and `all` suites.
- **Rust is the only security boundary** (spec §7.3, §4 L128). The gate, the `fetch` wrapper and the JS connection state are flow control.
- **"Secrets never enter the runtime"** (spec L324); **"Placeholders … only in its binding's header, toward its binding's origins"** (L397).
- **`mcp:<server>/<tool>`: "ask, unless the server annotates the tool read-only"** (spec L360).
- **Core-only** (spec L362): adding, editing, turning on or off and deleting MCP servers, and their tokens, change only through trusted UI.
- **No plan widens the capability model** (overview L108). `mcp` is an existing capability (`broker/capability.rs` L116). It gains parameters, as `device` has, and no new kind.
- **No migration code** (CLAUDE.md): see "Stored format".
- **Upstream first:** use pi-mcp's exports unchanged; port pi-coding-agent 1.8.0's glue with a comment naming each upstream file and lines; list every divergence in the table above.

### Caps and values

| What | Value |
|---|---|
| Servers (`MAX_MCP_SERVERS`) | 16 |
| Server name | `^[A-Za-z0-9_-]{1,32}$`; no two equal after `-`→`_` |
| URL | `http` or `https`, no userinfo or fragment, ≤ 2048 bytes, normalized by `url::Url`; unique |
| Description | ≤ 250 characters, one line (upstream `MAX_SERVER_DESCRIPTION_CHARS`, `index.js` L79) |
| Token | ≤ 8 KiB, visible ASCII; header a token name, not in egress's `FORBIDDEN_REQUEST_HEADERS` |
| Secret name | `mcp-<name>` |
| Tool names | capability identifier rule; tools per server ≤ 256 (`MAX_MCP_TOOLS`) |
| Request timeout / connect timeout | 60 s (`runtime.js` L20) / 15 s |
| Connect retries | `[250, 1000]` ms (`runtime.js` L23) |
| Wait for a server from `tool_search`/`codemode` (`MCP_WAIT_MS`) | 10 s (`index.js` L40); at most once per `MCP_RETRY_GAP_MS` = 30 s per server |
| `maxMessageBytes` | 4 MiB |
| Model-facing text | `MCP_OUTPUT_MAX_BYTES` 20 KiB (upstream) |
| Saved output dir | `/workspace/.tmp/mcp/` |
| `tools/list` observation (`MAX_OBSERVED_BYTES`) | 4 MiB per answer; past it the page is not observed (its tools ask) |
| Card arguments text | compact JSON, cut at 2000 characters with `…`, card-unsafe characters replaced |
| Section `mcp_servers` | 4096 characters (upstream `MAX_SERVERS_SECTION_CHARS`, `index.js` L84) |
| Namespace instructions | first 8 KiB of the server's `instructions` |

### Copy (exact)

| Where | Text |
|---|---|
| Settings tile | `MCP servers` (subtitle `Tools from servers you connect`) |
| Empty list | `No MCP servers yet. Add one to give the agent its tools.` |
| Add button / sheet titles | `Add server` / `Add MCP server`, `Edit <name>` |
| Fields | `Name`, `Server URL`, `Description (optional)`, `Token (optional)`, `Token header`; switches `On`, `On my local network`, `Ask before every tool` |
| Helpers | Name: `Letters, digits, - and _. Tools appear as mcp__<name>__<tool>.`; Token: `Sent only to this server, in the <header> header. Leave empty to keep the saved token.`; Description: `One line telling the agent what this server is for.`; Local network: `Lets PiDroid reach this URL on a private or local address.`; Ask: `Ignore the server's read-only marks and ask for every tool.` |
| Save errors (Rust `invalid` text) | `Name must be 1–32 letters, digits, - or _` / `Another server is named <name>` / `<name> and <other> would share tool names; rename one` / `Enter an http or https URL` / `Another server uses this URL` / `A token is sent only over https or to a server on your local network` / `At most 16 servers` / `Description must be one line of at most 250 characters` |
| States | `Connected · <n> tools`, `Connecting…`, `Not reachable: <reason>`, `Off`, `Token needed`, `Starts with PiDroid` (agent not running) |
| Skipped tools | `<n> tools skipped: their names are not supported` |
| Tool rows | `<name>` with `Runs without asking (the server marks it read-only)` or `Asks first` |
| Server actions | `Reconnect`, `Delete`; confirm `Delete <name>? Its token and permissions are removed too.` |
| Inbox notice | `MCP server <name> is not reachable: <reason>` |
| Card (schema description, unchanged) | `Call the tool {tool} on the MCP server {server}`; fields `server`, `tool`, `arguments` |
| Section `mcp_servers` | upstream `index.js` L86–128 verbatim, reach `tool_search`: `MCP servers whose tools are not declared to you. Load the tools of \`tool_search\` servers with \`tool_search\`.` then `- mcp__<ns> (tool_search): <summary>` lines |
| Tool errors | `MCP server "<name>" is not connected: <reason>` / upstream `MCP tool <server>/<tool> returned an error` (`tools.js` L48) |
| Egress refusals | `McpRefused: PiDroid does not send <method> to MCP servers` / `McpRefused: an MCP request body must be one JSON-RPC message` |
| Saved-output paths | upstream text: `[Full output: <path> (read it with offset/limit)]`, `[Binary resource <uri> (<kind>) saved to <path>]` |

## Review Focus

1. **A tool not marked read-only never runs without the user's answer**, by every route: a direct call after `tool_search`, a codemode script's nested call, an installed extension's raw `fetch` POST of `tools/call` with no signal, and a gate declaration whose arguments differ from the body's. *Task 4: `tools_call_without_call_is_refused`, `declared_args_differ_asks_for_real_args`; Task 6: `codemode_nested_mcp_call_asks_on_card`.*
2. **Read-only comes only from the server's answer as Rust saw it, and never outlives its server.** No JS host call can add a read-only tool. JSON and SSE answers and paginated lists are read. A changed URL, a deleted server, "Ask before every tool" and an oversize answer all fall back to ask. *Task 4: `read_only_from_json_and_sse_tools_list`, `oversize_tools_list_not_observed`; Task 2: `delete_or_url_change_revokes_grants_and_token`; Task 6: `ask_always_overrides_read_only`.*
3. **The token reaches only the endpoint.** It never appears in any JS-visible value (host call results, `mcp_config`, the feed, `ui_*`). It is not sent over plain http to a non-local server, nor after a redirect to another origin. *Task 2: `http_token_refused_unless_local`; Task 4: `redirect_off_endpoint_strips_token_and_asks`; Task 6: `token_reaches_server_never_js`.*
4. **A dead, slow or hostile server does not hurt the agent.** Boot with an unreachable server leaves the conversation answering and other servers' tools working. A 404 session expiry reconnects once. An oversize or garbage response is an error result, not a crash. A 1 MiB text result is cut to 20 KiB with the full text saved. Tool names with spaces are skipped. *Task 6: `unreachable_server_does_not_block_conversation`, `reconnects_after_session_expired`, `large_result_cut_and_saved`; Task 5: `bad_tool_names_skipped_and_collisions_hashed`.*
5. **A restart never repeats a side effect.** A non-read-only call running when the process dies ends `interrupted`, and the server saw exactly one `tools/call`. *Task 6: `restart_does_not_repeat_tool_call`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `runtime-js/package.json`, `package-lock.json` | `@earendil-works/pi-mcp` 1.8.0, `buffer` 6.0.3, `@noble/hashes` 2.4.0 | 1 |
| `runtime-js/src/node-shims/{crypto,process,cross-spawn}.ts`, `src/node-shims/buffer-inject.ts` | `createHash`; stubs; the `Buffer` inject | 1 |
| `runtime-js/build.mjs` | `inject`; bundle check (no stdio/cross-spawn/oauth code) | 1 |
| `runtime-js/src/conformance.ts`, `core/pidroid-core/tests/mcp_conformance.rs` (new), `runtime-js/test/mcp-shims.test.mjs` (new) | probe of pi-mcp on QuickJS | 1 |
| `core/test-support/src/{lib.rs,mcp.rs}` | `McpTestServer` | 1 |
| `core/pidroid-core/src/mcp/{mod.rs,config.rs,observe.rs}` (new) | store, validation, endpoints, observed tools | 2, 4 |
| `core/pidroid-core/src/{app.rs,agent.rs,lib.rs,datadir.rs}`, `src/ui/api/{mod.rs,types.rs}`, `frb_generated.rs`, `ui/lib/src/rust/**` | Settings API, host fns, push to JS | 2, 6 |
| `core/pidroid-core/tests/mcp_config.rs` (new) | | 2 |
| `core/schema/capabilities.schema.json`, `runtime-js/src/generated/capabilities.d.ts` | `McpRequest.args` | 3 |
| `core/pidroid-core/src/broker/{capability.rs,grants.rs,approvals.rs,mod.rs}`, `src/ext/manifest.rs`, `tests/{capabilities,broker,ext_manifest}.rs` | `Params::Mcp`, lasting answers, dynamic read-only defaults, card field, `mcp__` reserved | 3 |
| `core/pidroid-core/src/egress/{mod.rs,mcp.rs}`, `core/Cargo.toml`, `core/pidroid-core/Cargo.toml`, `tests/mcp_egress.rs` (new) | endpoint rule, observation | 4 |
| `runtime-js/src/builtins/mcp-http/{index.ts,servers.ts,tools.ts,section.ts,fetch.ts,package.json}` (new), `test/mcp-http.test.mjs` (new) | the built-in | 5, 6 |
| `runtime-js/src/{harness-adapter.ts,extensions.ts,entry.ts}`, `build.mjs` (`OTHER_EXTENSIONS` gets `tool-search`) | install, run-time extensions, `mcpChanged`/`mcpReconnect` | 6 |
| `core/pidroid-core/tests/mcp_http.rs` (new), `tests/tool_views.rs` | end to end | 6 |
| `core/pidroid-core/src/policy/*.rs`, `src/ui/inbox.rs` | notice kind `McpUnreachable` | 7 |
| `ui/lib/settings/{mcp_servers_page,mcp_server_sheet}.dart` (new), `settings_page.dart`, `ui/test/mcp_servers_page_test.dart` (new) | Settings → MCP servers | 7 |
| `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt`, `core/pidroid-core/src/jni/mod.rs` | `/mcp`; `http://mcp.test` rewrite | 8 |
| `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md` | J32, J33 | 8, 10 |
| `runtime-js/agent-docs/docs/{mcp.md (new),extensions.md,how-pi-works.md,codemode.md}`, `agent-docs/README.md`, `test/agent-docs.test.mjs` | agent docs | 9 |
| `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` | §7.3, §7.4, §7.7, §14, Appendix B | 9 |

---

### Task 1: pi-mcp on QuickJS: dependency, shims, bundle check, and a live probe

**Files:**
- Create:
  - `runtime-js/src/node-shims/process.ts`, `runtime-js/src/node-shims/cross-spawn.ts`, `runtime-js/src/node-shims/buffer-inject.ts`;
  - `runtime-js/test/mcp-shims.test.mjs`;
  - `core/test-support/src/mcp.rs`;
  - `core/pidroid-core/tests/mcp_conformance.rs`.
- Modify: `runtime-js/src/node-shims/crypto.ts`, `runtime-js/build.mjs`, `runtime-js/package.json`, `runtime-js/package-lock.json`, `runtime-js/src/conformance.ts`, `core/test-support/src/lib.rs`, `core/test-support/Cargo.toml` (only if `serde_json` is missing).

**Interfaces:**
- **Consumes:** the shim alias rule (`build.mjs` L17–23: each `src/node-shims/<n>.ts` aliases `<n>` and `node:<n>`); `unavailable` (`node-shims/_u.ts`).
- **Produces:**
  - `node-shims/crypto.ts`: `export function createHash(algorithm: "sha256"): { update(data: string | Uint8Array): this; digest(encoding: "hex"): string }`. Any other algorithm or encoding throws `node:crypto createHash(<x>) unavailable in PiDroid`. Built over `@noble/hashes/sha2.js` `sha256` and `utils.js` `bytesToHex`, with UTF-8 for strings.
  - `node-shims/process.ts`: `export default { platform: "android", env: {}, once: () => {}, kill: unavailable("process") }`. `node-shims/cross-spawn.ts`: `export default unavailable("cross-spawn")`.
  - `node-shims/buffer-inject.ts`: `export { Buffer } from "buffer";` used as esbuild `inject: ["src/node-shims/buffer-inject.ts"]`.
  - `build.mjs`: after the build, fail if the metafile's inputs include `pi-mcp/dist/transports/stdio.js`, `cross-spawn` or `pi-mcp/dist/oauth/` (as the prelude check at L181–183 does).
  - `test-support` `McpTestServer`:
    - `pub async fn start(cfg: McpTestConfig) -> Self`, `pub fn url(&self) -> String` (`<origin>/mcp`), `pub fn requests(&self) -> Vec<Recorded>`, `pub fn calls(&self) -> Vec<(String, serde_json::Value)>`;
    - `pub struct McpTestConfig { pub tools: Vec<serde_json::Value>, pub list_as_sse: bool, pub call_as_sse: bool, pub session: bool, pub require_bearer: Option<String>, pub page_size: Option<usize>, pub instructions: Option<String> }`;
    - handles `initialize` (protocol `2025-11-25`, `capabilities.tools`, `Mcp-Session-Id` when `session`), `notifications/*` (202), `tools/list` (with `nextCursor` paging), `tools/call` (tool `echo` returns `{content:[{type:"text",text:<args.text>}]}`; `big` returns `args.bytes` of text; `fail` returns `isError`), `ping`, and DELETE;
    - test knobs: `pub fn expire_session(&self)` (next request with the old id gets 404), `pub fn set_status(&self, Option<u16>)` (every request answers that status).
  - `conformance.ts`: `export async function mcpProbe(url: string): Promise<{ tools: string[]; echo: string; longName: string; error?: string }>`: connects `McpClient({name:"pidroid", version:"probe"})` over `StreamableHttpTransport({ url, openGetStream: false })`, lists tools, calls `echo {text:"hi"}`, and returns `createMcpToolName("s", "t".repeat(80))`.

- [ ] **Step 1: Write the failing tests.**
  - `runtime-js/test/mcp-shims.test.mjs`:
    - `createHash_matches_node`: for `""`, `"abc"`, `"s\0t"` and a 1 MiB string, the shim's hex equals `node:crypto`'s;
    - `pi_mcp_long_name_matches_node`: `createMcpToolName("s", "t".repeat(80))` bundled with the shims (esbuild to a temp file, as `build.mjs` L45–60 does) equals pi-mcp's in Node;
    - `bundle_excludes_stdio_and_oauth`: `dist/agent.meta.json` inputs include `pi-mcp/dist/client.js` and none of the three excluded paths.
  - `core/pidroid-core/tests/mcp_conformance.rs`:
    - `pi_mcp_json_and_sse_over_egress`: `McpTestServer` with `list_as_sse: true`, `call_as_sse: false`, then the reverse; the conformance runtime's `mcpProbe(url)` returns `tools == ["echo", …]` and `echo == "hi"`. The origin is granted `net:` in this task's test (`common::granted_broker`); Task 4 replaces that with the endpoint rule;
    - `pi_mcp_long_name_hash_on_quickjs`: `longName` equals the Node value recorded in the test as a literal.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && node --test test/mcp-shims.test.mjs` and `cd core && cargo nextest run -p pidroid-core --test mcp_conformance`. Expected: FAIL (`Cannot find package '@earendil-works/pi-mcp'`; `mcpProbe` is not exported).
- [ ] **Step 3: Implement.** Run `npm install --save-exact @earendil-works/pi-mcp@1.8.0 buffer@6.0.3 @noble/hashes@2.4.0`, write the shims and the `inject`, then add `mcpProbe` and `McpTestServer`. Import pi-mcp only from `.`, which its `exports` allow (`package.json`).
- [ ] **Step 4: Run the tests.** The same two commands, then `cd runtime-js && npm run build:conformance && node --test test/bundle.test.mjs`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/package.json runtime-js/package-lock.json runtime-js/build.mjs runtime-js/src/node-shims runtime-js/src/conformance.ts runtime-js/test/mcp-shims.test.mjs core/test-support core/pidroid-core/tests/mcp_conformance.rs && git commit -m "feat(mcp): pi-mcp 1.8.0 runs on QuickJS (Buffer, createHash, stdio stubs)"`.

---

### Task 2: MCP server store, token binding and the Settings API (decisions 1, 10–12)

**Files:**
- Create: `core/pidroid-core/src/mcp/mod.rs`, `core/pidroid-core/src/mcp/config.rs`, `core/pidroid-core/tests/mcp_config.rs`.
- Modify: `core/pidroid-core/src/{lib.rs,app.rs,datadir.rs}`, `src/ui/api/{mod.rs,types.rs}`, `src/frb_generated.rs` and `ui/lib/src/rust/**` (regenerated).

**Interfaces:**
- **Consumes:** `SecretStore::{set, remove, list}` (`secrets/mod.rs` L111–181); `SecretBinding` (`egress/secrets.rs` L22–37); `origin_of`; `GrantAdmin` (`broker/mod.rs` L832) to revoke grants; `card_unsafe`.
- **Produces** (`crate::mcp`):
  - `pub const CONFIG_VERSION: u32 = 1; pub const MAX_MCP_SERVERS: usize = 16;`
  - `pub struct McpAuth { pub header: String, pub prefix: String }`
  - `pub struct McpServer { pub name: String, pub url: String, pub description: String, pub on: bool, pub local_network: bool, pub ask_always: bool, pub auth: Option<McpAuth> }`
  - `pub struct McpStore`, which writes atomically (temp file and rename):
    - `open(config_dir: &Path) -> Result<Self, McpError>` refuses another version with the exact delete-the-data-directory text;
    - `servers() -> Vec<McpServer>`;
    - `save(&mut self, s: McpServer, original: Option<&str>) -> Result<SaveEffect, McpError>`, where `SaveEffect { url_changed: bool, removed_auth: bool }`;
    - `remove(&mut self, name: &str) -> Result<McpServer, McpError>`.
  - `pub fn secret_name(server: &str) -> String` (`mcp-<server>`) and `pub fn binding(s: &McpServer) -> Option<SecretBinding>` (origin of `url`; `provider: None`).
  - `pub enum McpError { Invalid(String), Version(u32), Io(String) }`; `Invalid` carries the Copy table's save-error texts.
  - `App` methods: `mcp_servers()`, `save_mcp_server(input)`, `remove_mcp_server(name)`, `reconnect_mcp_server(name)`. Save and remove do, in order: validate; write the store; set or remove the secret; on a URL change or removal, revoke `mcp:<name>/*` grants and forget the server's read-only set (Task 4's `McpState::forget`, a no-op stub here); push `mcp_changed` to a running agent (Task 6 wires the JS side; here a no-op when none runs).
  - **frb:**
    - `pub struct UiMcpServer { name, url, description, on: bool, local_network: bool, ask_always: bool, auth_header: Option<String>, has_token: bool, state: String, error: Option<String>, tools: Vec<UiMcpTool>, skipped: u32 }` and `pub struct UiMcpTool { name, title, description, read_only: bool }`. `state` and `tools` are filled from Task 4/6 data; here `state` is `off`, `stopped` or `token-needed`, and `tools` is empty.
    - `pub struct UiMcpServerInput { original_name: Option<String>, name, url, description, on: bool, local_network: bool, ask_always: bool, auth_header: Option<String>, token: Option<String>, clear_token: bool }`.
    - `pub async fn mcp_servers() -> Result<Vec<UiMcpServer>, UiError>`, `pub fn watch_mcp_servers(sink: StreamSink<Vec<UiMcpServer>>) -> Result<(), UiError>`, `pub async fn save_mcp_server(input: UiMcpServerInput) -> Result<(), UiError>`, `pub async fn remove_mcp_server(name: String) -> Result<(), UiError>`, `pub async fn reconnect_mcp_server(name: String) -> Result<(), UiError>`.
    - The token goes into `Zeroizing` at once, as `set_provider_key` does (`ui/api/mod.rs` L501–508).
  - `datadir.rs` doc: `<root>/config/mcp.json` (trusted UI only; exported and restored; tokens are in `keys/secrets.sealed`, which export excludes).

- [ ] **Step 1: Write the failing tests** in `tests/mcp_config.rs`:
  - `config_roundtrip_and_version_refused`: a version 2 file fails with `mcp.json version 2 is not supported; delete the data directory`.
  - `name_and_url_rules`: each save error of the Copy table, from inputs `a b`, a 33-character name, `ftp://x`, `https://u:p@x/`, a duplicate URL, `my-srv` next to `my_srv`, a 17th server and a two-line description.
  - `token_binding_origin_and_header`: saving `https://mcp.example.com/v1/mcp` with token `t` stores binding `{name:"mcp-docs", origins:["https://mcp.example.com"], header:"authorization", prefix:"Bearer "}`; a custom header `X-Api-Key` stores `x-api-key` with prefix `""`; `clear_token` removes the secret; `token: None` keeps it.
  - `http_token_refused_unless_local`: `http://x.example/mcp` with a token fails with `A token is sent only over https or to a server on your local network`; with `local_network: true` it succeeds.
  - `delete_or_url_change_revokes_grants_and_token`: an Always grant on `mcp:docs/search` is revoked by a URL change and by delete; delete also removes `mcp-docs`.
  - `config_exported_token_not`: export and restore bring `config/mcp.json` back, `has_token` is false, and `state` is `token-needed`.
  - `name_is_fixed`: a save with `original_name: "a"` and `name: "b"` fails `invalid`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo nextest run -p pidroid-core --test mcp_config`. Expected: FAIL (unresolved import `pidroid_core::mcp`).
- [ ] **Step 3: Implement** the signatures above. The store lives on `App` beside the skills record (`ui/api/mod.rs` L638–690).
- [ ] **Step 4: Run the tests.** Run `cd core && cargo nextest run -p pidroid-core --test mcp_config --test secrets --test export`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/mcp core/pidroid-core/src/lib.rs core/pidroid-core/src/app.rs core/pidroid-core/src/datadir.rs core/pidroid-core/src/ui/api core/pidroid-core/src/frb_generated.rs ui/lib/src/rust core/pidroid-core/tests/mcp_config.rs && git commit -m "feat(mcp): server store, token binding and Settings API"`.

---

### Task 3: The `mcp` capability with arguments; dynamic read-only defaults (decision 2)

**Files:**
- Modify:
  - `core/schema/capabilities.schema.json` (`McpRequest`: optional `args`, an object), then regenerate `runtime-js/src/generated/capabilities.d.ts` (`npm run gen:types`);
  - `core/pidroid-core/src/broker/{capability.rs,grants.rs,approvals.rs,mod.rs}`;
  - `core/pidroid-core/src/ext/manifest.rs`;
  - `core/pidroid-core/tests/{capabilities.rs,broker.rs,ext_manifest.rs}`.

**Interfaces:**
- **Consumes:** `Params`, `Target::covers` (`grants.rs` L40–68), the lasting-answer match (`approvals.rs` L640–662), `Defaults` (`capability.rs` L476–483).
- **Produces:**
  - `Params::Mcp { args: serde_json::Value }`, an object; validated in `CapabilityRequest::new` (an `mcp` request with no `args` is `Params::None`, capability scope). It is stored as `{"kind":"mcp","args":…}` in a grant's `exact` params.
  - `card_fields` for `mcp`: `server`, `tool`, then `arguments` (compact JSON, cut at 2000 characters with `…`, card-unsafe characters replaced).
  - Lasting answers (`1 hour`, `Always`) to an `mcp` request mint `Target::Any`; `Once` mints `Target::Exact(Params::Mcp { args })`. `Exact` compares `serde_json::Value`s, so key order does not matter.
  - `Broker::set_mcp_read_only(&self, server: &str, tools: Vec<String>)` replaces that server's entries, and `Broker::forget_mcp(&self, server: &str)` removes them. `Defaults.read_only_mcp_tools` moves behind a `RwLock`; `default_mode` reads it per check.
  - `ext/manifest.rs`: a tool name starting `mcp__` is refused with `"<field>: <tool> starts with mcp__, which PiDroid keeps for MCP tools"`.

- [ ] **Step 1: Write the failing tests:**
  - `capabilities.rs`:
    - `mcp_params_args_roundtrip`: `{kind:"mcp",server:"docs",tool:"search",args:{q:"x"}}` parses to `Params::Mcp`; `args: 3` is refused; no `args` is `Params::None`.
    - `card_shows_arguments_cut`: a 5000-character argument gives an `arguments` field of 2000 characters ending `…`; U+202E is replaced.
  - `broker.rs`:
    - `once_exact_args_lasting_any`: Once on `{q:"x"}` covers `{q:"x"}` and not `{q:"y"}`; Always covers both.
    - `read_only_defaults_dynamic`: `default_mode` is Ask, then Allow after `set_mcp_read_only("docs", ["search"])`, then Ask after `forget_mcp("docs")`.
  - `ext_manifest.rs`: `manifest_refuses_mcp_tool_names`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo nextest run -p pidroid-core --test capabilities --test broker --test ext_manifest`. Expected: FAIL (no `Params::Mcp`).
- [ ] **Step 3: Implement** the signatures above, then `cd runtime-js && npm run gen:types`.
- [ ] **Step 4: Run the tests.** The same command, plus `cd core && cargo nextest run -p pidroid-core --test approvals --test policy` and `cd runtime-js && node --test test/generated.test.mjs`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/schema/capabilities.schema.json runtime-js/src/generated/capabilities.d.ts core/pidroid-core/src/broker core/pidroid-core/src/ext/manifest.rs core/pidroid-core/tests/capabilities.rs core/pidroid-core/tests/broker.rs core/pidroid-core/tests/ext_manifest.rs && git commit -m "feat(broker): mcp requests carry their arguments; read-only defaults set at run time"`.

---

### Task 4: MCP-aware egress: the endpoint rule, `tools/call` checks, and `tools/list` observation (decisions 2, 3, 11)

**Files:**
- Create: `core/pidroid-core/src/egress/mcp.rs`, `core/pidroid-core/src/mcp/observe.rs`, `core/pidroid-core/tests/mcp_egress.rs`.
- Modify: `core/pidroid-core/src/egress/mod.rs`, `src/mcp/mod.rs`, `src/agent.rs` (pass the endpoints into `EgressConfig`), `core/Cargo.toml`, `core/pidroid-core/Cargo.toml`, `core/Cargo.lock`, `core/pidroid-core/tests/mcp_conformance.rs` (drop the `net:` grant).

**Interfaces:**
- **Consumes:** `Broker::ask` and leases (`egress/mod.rs` L28–40), the hop loop and SSRF filter, `McpStore::servers()` (Task 2), `set_mcp_read_only`/`forget_mcp` (Task 3).
- **Produces:**
  - **`crate::mcp::McpState`** (one per `App`, shared with egress), holding:
    - `endpoints: RwLock<Vec<Endpoint>>`, where `Endpoint { server: String, url: Url, local_network: bool, ask_always: bool }` lists servers that are on;
    - observed tools per server: `Vec<ObservedTool>`, where `ObservedTool { name, title, description, read_only }` has title and description cut to 256 characters;
    - the JS status per server (Task 6).

    Its methods:
    - `replace_endpoints(Vec<Endpoint>)`;
    - `endpoint_for(&Url) -> Option<Endpoint>`, matching the normalized URL exactly with its query (fragment ignored);
    - `observed(server) -> (Vec<ObservedTool>, skipped: u32)`;
    - `forget(server)`;
    - `record_page(server, first_page: bool, tools)`, which also calls `broker.set_mcp_read_only(server, …)` with the read-only names unless `ask_always`.
  - **`egress::mcp::classify(state: &McpState, method: &Method, url: &Url, body: Option<&[u8]>) -> Result<McpHop, EgressError>`**, where `pub enum McpHop { NotMcp, Plain(Endpoint), Call(Endpoint, CapabilityRequest), ListTools { endpoint: Endpoint, id: Value, first_page: bool } }`:
    - GET and DELETE give `Plain`;
    - a POST body that is not one JSON object with `jsonrpc: "2.0"` is `EgressError::McpRefused("an MCP request body must be one JSON-RPC message")`;
    - a body with no `method` (a response) gives `Plain`;
    - a method in the allowlist (decision 3) gives `Plain`; `tools/list` gives `ListTools` (`first_page` = no `params.cursor`);
    - `tools/call` gives `Call` with `mcp:<server>/<params.name>` and `Params::Mcp { args: params.arguments or {} }`; a name that is not an identifier is `McpRefused`;
    - every other method is `McpRefused("PiDroid does not send <method> to MCP servers")`.
  - **In the hop loop**, for a hop whose URL is an endpoint:
    - the `net:` rule is skipped;
    - `Call` goes through `Broker::ask(req, call)`, which may file the call's card (spec L372);
    - the SSRF block is lifted for that connect when `local_network`;
    - the placeholder and `secret:<name>:inject` rules apply as for any hop;
    - a redirect hop off the endpoint is an ordinary hop.
  - **Observation.** For `ListTools`, `fetch_read` also appends each chunk to a buffer of at most `MAX_OBSERVED_BYTES`; past it the buffer is dropped. At end of body, `observe::parse_tools_list(content_type, &buf, &id) -> Option<Vec<ObservedTool>>` reads the response with that id:
    - `application/json`: one object, or an array of objects;
    - `text/event-stream`: `sse_stream::SseStream::from_bytes_stream` over the buffer, each event's `data` parsed as JSON.

    It keeps `result.tools[].{name, title, description, annotations.readOnlyHint === true}`, at most `MAX_MCP_TOOLS`, and counts names that fail the identifier rule as skipped. A body JS never finishes reading is never observed.
  - **`EgressError::McpRefused(String)`**, which reaches JS as `McpRefused: <text>`.

- [ ] **Step 1: Write the failing tests** in `tests/mcp_egress.rs`, each with `McpTestServer` configured as server `docs`, raw `fetch_open` calls through the agent's host fns (as `tests/egress.rs` does), and leases from `common::lease`:
  - `endpoint_needs_no_net_card_other_paths_do`: `initialize` to the endpoint is sent with no grant; a GET of `<origin>/other` is `CapabilityRequired`.
  - `method_allowlist`: `resources/read` and `prompts/get` → `McpRefused`; `ping`, `server/discover` and a response object pass; a JSON array body → `McpRefused`.
  - `tools_call_without_call_is_refused` (Review Focus 1): a `tools/call` with no `call` is `CapabilityRequired`, and the server recorded no call.
  - `tools_call_args_bound_to_card`: a lease for `{args:{text:"a"}}` covers a body with `{"text":"a"}` written with other key order and whitespace; with `{"text":"b"}` the hop files the call's card with `arguments` `{"text":"b"}`.
  - `declared_args_differ_asks_for_real_args` (Review Focus 1): the gate declared `{text:"a"}` and was allowed Once; the body says `{text:"b"}`; a card for `b` is pending, and on Deny the fetch fails `CapabilityDenied` and the server recorded nothing.
  - `read_only_from_json_and_sse_tools_list` (Review Focus 2): with `echo` marked `readOnlyHint: true` and `note` unmarked, after a `tools/list` read to its end (JSON, then SSE) a `tools/call` of `echo` with no grant passes and `note` asks. `page_size: 1` (two pages) gives the same result. With `ask_always`, `echo` asks.
  - `oversize_tools_list_not_observed`: a 5 MiB list (padded descriptions) leaves `echo` asking.
  - `local_network_flag_opens_private_ranges_for_endpoint_only`: through `debug_set_dns` the host resolves to `10.0.0.5` (the test server); without the flag it gets `SsrfBlocked`, and with it the hop connects. `<origin>/other` stays blocked.
  - `redirect_off_endpoint_strips_token_and_asks`: the endpoint answers 307 to another origin; that hop asks `net:`, and its request carries no `authorization`.
  - `json_rpc_injection_in_tool_name_refused`: `params.name` `"a/b"` → `McpRefused`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo nextest run -p pidroid-core --test mcp_egress`. Expected: FAIL (the endpoint request asks `net:`).
- [ ] **Step 3: Implement.** Add `sse-stream = "=0.3.0"` (default features) to the workspace and crate. Write `classify`, the observer and the hop-loop changes; `App` builds `Endpoint`s from `McpStore` on start and after each save or remove.
- [ ] **Step 4: Run the tests.** Run `cd core && cargo nextest run -p pidroid-core --test mcp_egress --test mcp_conformance --test egress --test web_fetch`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/Cargo.toml core/Cargo.lock core/pidroid-core/Cargo.toml core/pidroid-core/src/egress core/pidroid-core/src/mcp core/pidroid-core/src/agent.rs core/pidroid-core/tests/mcp_egress.rs core/pidroid-core/tests/mcp_conformance.rs && git commit -m "feat(egress): MCP endpoints: tools/call checked per tool and arguments; read-only from the server's own list"`.

---

### Task 5: The `mcp-http` built-in: connections, tools and results (port of pi-coding-agent 1.8.0)

**Files:**
- Create: `runtime-js/src/builtins/mcp-http/{servers.ts,tools.ts,fetch.ts,package.json}`, `runtime-js/test/mcp-http.test.mjs`.

**Interfaces:**
- **Consumes:** pi-mcp exports (Task 1); `ToolRegistration`, `defineTool` (pi-durable); `VfsExecutionEnv` for saved outputs.
- **Produces:**
  - `package.json`: `{ "name": "mcp-http", "version": "1.0.0", "private": true }`.
  - `servers.ts`:
    - `export type McpServerEntry = { name: string; url: string; description: string; headers: Record<string, string> }`;
    - `export const REQUEST_TIMEOUT_MS = 60_000, CONNECT_TIMEOUT_MS = 15_000, CONNECT_RETRY_DELAYS_MS = [250, 1000], MAX_MESSAGE_BYTES = 4 * 1024 * 1024`;
    - `export class McpConnection`:
      - `constructor(entry: McpServerEntry, fetch: McpFetch, onChange: (c: McpConnection) => void)`;
      - `state: "connecting" | "connected" | "failed" | "closed"`, plus `error?: string`, `tools: Tool[]`, `instructions?: string`;
      - `connect(): Promise<void>` is `runtime.js` L250–336: transient errors (`isTransientError`, L42–48) are retried on the delays, and `listTools` runs only when the server offers tools;
      - `callTool(name, args, opts: { signal: AbortSignal; onProgress?: (text: string) => void }): Promise<CallToolResult>` is `withClient` L208–237: reconnects when closed; on `McpSessionExpiredError` it retries once on a new session; transient errors are not retried;
      - `close(): Promise<void>`.

      The transport is `new StreamableHttpTransport({ url, headers, fetch, openGetStream: false, maxMessageBytes: MAX_MESSAGE_BYTES })`, and the client `new McpClient({ name: "pidroid", version, requestTimeoutMs, connectTimeoutMs })`.
  - `fetch.ts`: `export function createCallNamingFetch(base: McpFetch): { fetch: McpFetch; during<T>(tool: string, args: object, signal: AbortSignal, run: () => Promise<T>): Promise<T> }`.
    - `during` registers `signal` under the key `` `${tool}\0${JSON.stringify(args)}` `` while `run` is pending.
    - `fetch` parses a string `init.body`. For `method === "tools/call"` whose key is registered, it passes `signal: AbortSignal.any([init.signal ?? never, registered])` (the fetch shim follows `AbortSignal.any` sources to the one bound call, `globals.js` L1286–1330). Anything else passes through unchanged.
    - This names the call to Rust only; Rust checks the body itself (Task 4).
  - `tools.ts`:
    - `export function assignToolNames(server: string, tools: Tool[], taken: Map<string, string>): Map<string, string>`, upstream `index.js` L292–305. Tools whose names fail `/^[A-Za-z0-9._-]{1,128}$/` are left out and counted. At most `MAX_MCP_TOOLS` = 256.
    - `export function mcpTool(o: { server: string; tool: Tool; name: string; connection: McpConnection; namer: ReturnType<typeof createCallNamingFetch>; saveOutput: McpOutputSaver }): ToolRegistration`, from `tools.js` L70–101:
      - `description`: the tool's own, else its title, else `MCP tool <tool> from server <server>`;
      - `parameters: normalizeMcpInputSchema(inputSchema)` and `structuredOutputSchema: createMcpResultSchema(outputSchema)`;
      - `deferred: true`, with `replay: "safe"` when `annotations.readOnlyHint === true` and `"unsafe"` otherwise;
      - `execute(args, api, context)` calls `namer.during(tool.name, args ?? {}, context.abortSignal, () => connection.callTool(tool.name, args ?? {}, …))`, sends progress through `api.details`, and returns `convertMcpResult`;
      - a server that is not connected (and fails one reconnect) gives an error result `MCP server "<name>" is not connected: <reason>`.
    - `export async function convertMcpResult(server: string, tool: string, result: CallToolResult, saveOutput: McpOutputSaver): Promise<ToolExecutionResult>`, from `tools.js` L41–58: `output` from `toMcpModelContent` then `limitMcpContent`; `structuredOutput` is the result without `_meta`; `details: { server, tool, fullOutputPath? }`; `isError` kept. Resource links get no `readResourceTool` (decision 9).
    - `export function vfsOutputSaver(env: ExecutionEnv, server: string): McpOutputSaver` writes `/workspace/.tmp/mcp/<server>-<uuid><ext>` and returns the path.

- [ ] **Step 1: Write the failing tests** in `test/mcp-http.test.mjs`, in Node, over a fake MCP `fetch` (a small handler with the `McpTestServer` behaviour in JS) and a fake `ExecutionEnv`:
  - `names_match_upstream`: `mcp__docs__search`; with `a-b` and `a_b` both get the hash suffix; an 80-character tool gets a 64-character name. These equal pi-coding-agent 1.8.0's `registerTools` output on the same lists (recorded in the test as literals).
  - `bad_tool_names_skipped_and_collisions_hashed` (Review Focus 4): `"has space"` and `"x/y"` are skipped and counted; 300 tools give 256.
  - `result_conversion_matches_upstream`: text, image, embedded text resource, binary resource (saved; upstream's text), resource link (no reader named), empty `isError` (upstream text), `structuredContent` kept without `_meta`.
  - `large_text_cut_and_saved`: 1 MiB of text gives upstream's truncation header, ≤ 20 KiB plus the `[Full output: /workspace/.tmp/mcp/…]` line, and the saved file holds all of it.
  - `call_naming_fetch_names_only_its_call`: two concurrent `during` calls with different args. Each `tools/call` fetch's signal follows to its own registered signal; `tools/list` and `initialize` get no registered signal.
  - `session_expired_retried_once`, `transient_connect_retried_on_upstream_delays`, `call_not_retried_on_503`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && node --test test/mcp-http.test.mjs`. Expected: FAIL (`Cannot find module …/builtins/mcp-http/servers.ts`).
- [ ] **Step 3: Implement** the signatures above. Each ported function carries a comment naming its upstream file and lines.
- [ ] **Step 4: Run the tests.** The same command, then `cd runtime-js && npm run typecheck`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/mcp-http runtime-js/test/mcp-http.test.mjs && git commit -m "feat(mcp): connections, tools and results, ported from pi-coding-agent 1.8.0"`.

---

### Task 6: Wire mcp-http into the agent: one extension per server, `tool_search`, the section, approvals and status (decisions 4, 5), with the milestone run

**Files:**
- Create: `runtime-js/src/builtins/mcp-http/{index.ts,section.ts}`, `core/pidroid-core/tests/mcp_http.rs`.
- Modify:
  - `runtime-js/src/harness-adapter.ts` (install after `extension-install`, L400; start connections after `boot`, stop them in `close`);
  - `runtime-js/src/extensions.ts` (`installRuntimeExtension`, `uninstallRuntimeExtension`);
  - `runtime-js/src/entry.ts` (export `mcpChanged`, `mcpReconnect`);
  - `runtime-js/build.mjs` (`OTHER_EXTENSIONS` gets `"tool-search": ["tool_search"]`);
  - `core/pidroid-core/src/{agent.rs,app.rs,mcp/mod.rs}`;
  - `core/pidroid-core/tests/tool_views.rs` (`registry_names_are_reserved` sees `mcp-http` and `tool-search`).

**Interfaces:**
- **Consumes:** Task 5's `McpConnection`, `mcpTool`, `assignToolNames`, `createCallNamingFetch`; `declareCapabilities`/`undeclareCapabilities` (`approvals.ts` L33–46); `stampTool`, `toolOwners` (`install.ts`); `createToolSearchExtension` (`@earendil-works/pi-durable/tool-search`); `mcpNamespace`, `mcpServerSummary`; Task 2's store and Task 4's `McpState`.
- **Produces:**
  - **Host fn `mcp_config`** `{}` → `{ servers: [{ name, url, description, headers }] }`. It lists servers that are on and not `token-needed`; `headers` is `{ <header>: "<prefix>pidroid-secret:mcp-<name>" }` when a token is set. Only the `mcp-http` built-in calls it (advisory `ext`).
  - **Host fn `mcp_status`** `{ server, state, error?, tools }`: display only. Rust keeps it for `UiMcpServer.state`/`error`. On `connected` it pushes `watch_mcp_servers` with Rust's observed tools. On a first `failed` after `connected`, boot or a config change, it files notice `McpUnreachable` (Task 7 renders it).
  - **Rust → JS:** `Agent::mcp_changed()` calls `mcpChanged()`, and `Agent::mcp_reconnect(name)` calls `mcpReconnect(name)`.
  - **`extensions.ts`:** `export function installRuntimeExtension(ext: Extension): void` and `export function uninstallRuntimeExtension(name: string): void`, which keep `Stamp` last as `installExtension` does.
  - **`section.ts`:** `export function renderServersSection(servers: readonly { name: string; description: string; instructions?: string }[]): string | undefined`, `index.js` L77–128 verbatim with reach `"tool_search"`.
  - **`index.ts`:**
    - `export const McpHttp: Extension`, named `mcp-http`, with:
      - section `mcp_servers` (rendered per request from the manager);
      - a `beforeTool` hook for task names `tool_search` and `codemode` that runs decision 5's wait;
      - a background reconnect for any server failed longer than `MCP_RETRY_GAP_MS` when the section renders.
    - `export async function startMcp(): Promise<void>` reads `mcp_config` and creates one `McpConnection` per server. For each server it installs `{ name: mcpNamespace(s), namespace: { name: mcpNamespace(s), description: mcpServerSummary(s.description, instructions) || "MCP server <s>", instructions: first 8 KiB }, tools }` with `installRuntimeExtension`, every tool stamped `mcp-http` and declared `args => [{ kind: "mcp", server, tool, args }]`. It installs `createToolSearchExtension()` (name `tool-search`) while any server is listed. It reinstalls a server's extension when its tools change (dropped tools are undeclared and gone), and reports `mcp_status` on each change.
    - `export function mcpChanged(): void` re-reads `mcp_config`: it closes and uninstalls removed or changed servers and starts new ones.
    - `export function mcpReconnect(name: string): void`.
    - `export async function stopMcp(): Promise<void>`.

- [ ] **Step 1: Write the failing tests** in `tests/mcp_http.rs`. The mock provider scripts tool calls (`common::tool_calls_sse`), `McpTestServer` provides server `docs` with `echo` (read-only) and `note` (not), and servers are added through `App::save_mcp_server`:
  - `tool_search_loads_mcp_tool_then_direct_call_asks`: request 1 offers `tool_search` and no `mcp__docs__*`, and the system prompt has the `mcp_servers` section with `- mcp__docs (tool_search)`. The model calls `tool_search {query:"docs note"}`; request 2 offers `mcp__docs__note`. The model calls it with `{text:"n"}`; a card shows `server docs`, `tool note`, `arguments {"text":"n"}`. On Allow Once the server recorded one call with those arguments.
  - `read_only_tool_runs_without_card`: `mcp__docs__echo` after `tool_search` runs with no pending approval.
  - `ask_always_overrides_read_only` (Review Focus 2): with "Ask before every tool" on, `echo` asks.
  - `codemode_nested_mcp_call_asks_on_card` (Review Focus 1): `codemode` with `return await tools.mcp__docs__note({text:"c"})` files a card for `note`; on Deny the script's call rejects and the server saw nothing.
  - `token_reaches_server_never_js` (Review Focus 3): with token `sekrit`, the server saw `authorization: Bearer sekrit`. No `mcp_config` result, tool result, `debugToolDetails` value or UI feed item contains `sekrit`.
  - `unreachable_server_does_not_block_conversation` (Review Focus 4): server `down` answers 503 and `docs` works. A plain turn answers, `docs`' tools are found, `UiMcpServer` for `down` has state `failed` and an error, and one `McpUnreachable` notice exists. Making `down` healthy and calling `reconnect_mcp_server("down")` gives `connected`.
  - `reconnects_after_session_expired`: `expire_session()` between two `echo` calls; the second succeeds after one new `initialize`.
  - `large_result_cut_and_saved`: `big {bytes: 1048576}` returns at most 20 KiB of text plus the `Full output` path, and `read` of that path returns 1 MiB.
  - `config_change_reinstalls_tools`: removing `docs` in Settings makes its tools unavailable and the section empty at the next request; adding it again brings them back.
  - `restart_does_not_repeat_tool_call` (Review Focus 5): `McpTestServer` gates `note`'s answer; the runtime is killed mid-call (`agent_lifecycle` pattern) and resumed. The call ends with Durable's interrupted error, and the server recorded exactly one `tools/call`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo nextest run -p pidroid-core --test mcp_http`. Expected: FAIL (no `tool_search` offered).
- [ ] **Step 3: Implement** the signatures above.
- [ ] **Step 4: Run the tests.** Run `cd core && cargo nextest run -p pidroid-core --test mcp_http --test tool_views --test codemode`, then `cd runtime-js && npm test`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/mcp-http runtime-js/src/harness-adapter.ts runtime-js/src/extensions.ts runtime-js/src/entry.ts runtime-js/build.mjs core/pidroid-core/src/agent.rs core/pidroid-core/src/app.rs core/pidroid-core/src/mcp core/pidroid-core/tests/mcp_http.rs core/pidroid-core/tests/tool_views.rs && git commit -m "feat(mcp): one extension per server, deferred tools behind tool_search, the mcp_servers section"`.
- [ ] **Step 6: Milestone.** Run `scripts/test.sh`. Expected: PASS. A failure here is fixed in this task before Task 7.

---

### Task 7: Settings → MCP servers, and the Inbox notice

**Files:**
- Create: `ui/lib/settings/mcp_servers_page.dart`, `ui/lib/settings/mcp_server_sheet.dart`, `ui/test/mcp_servers_page_test.dart`.
- Modify:
  - `ui/lib/settings/settings_page.dart` (tile after `Skills`);
  - `ui/lib/gateway/gateway.dart` (pass-throughs);
  - `core/pidroid-core/src/policy/*.rs` (notice kind `McpUnreachable { server, reason }`);
  - `core/pidroid-core/src/ui/inbox.rs` (its text, from the Copy table);
  - `core/pidroid-core/tests/ui_inbox.rs`.

**Interfaces:**
- **Consumes:** Task 2's frb API (`mcp_servers`, `watch_mcp_servers`, `save_mcp_server`, `remove_mcp_server`, `reconnect_mcp_server`); `AgentContentFrame` (`ui/lib/agent_frame.dart`); the Secrets page's patterns (`secrets_page.dart`).
- **Produces:**
  - **`McpServersPage`:**
    - one tile per server: name, URL, and state text (Copy table). Tapping a tile opens the server view: its tools, each with its `Runs without asking …` / `Asks first` line; the tool names and descriptions inside `AgentContentFrame`; the skipped count; and `Reconnect`, `Edit`, `Delete` (with confirm);
    - `Add server` (FAB) opens the sheet;
    - the empty-list text.
  - **`McpServerSheet`:**
    - the fields and switches of the Copy table. The name is read-only when editing. The token field is obscured, never prefilled, and shows `A token is saved` when `has_token`, with `Remove token` (sets `clear_token`);
    - `Token header` defaults to `Authorization`;
    - Save shows Rust's `invalid` text under the form.
  - `ui_inbox.rs`: `McpUnreachable` renders `MCP server <name> is not reachable: <reason>`, with the reason cut at 300 characters and cleaned.

- [ ] **Step 1: Write the failing tests:**
  - `mcp_servers_page_test.dart` (a fake gateway):
    - `lists_states_and_tools`: the five state texts render, and a read-only tool shows `Runs without asking (the server marks it read-only)`;
    - `add_sheet_validates_and_saves`: an `invalid` error from save shows its text; a good save pops;
    - `token_field_never_prefilled`;
    - `name_read_only_when_editing`;
    - `delete_confirms`.
  - `ui_inbox.rs`: `mcp_unreachable_notice_text`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/mcp_servers_page_test.dart` and `cd core && cargo nextest run -p pidroid-core --test ui_inbox`. Expected: FAIL.
- [ ] **Step 3: Implement** the screens and the notice.
- [ ] **Step 4: Run the tests.** The same commands, plus `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add ui/lib/settings ui/lib/gateway/gateway.dart ui/test/mcp_servers_page_test.dart core/pidroid-core/src/policy core/pidroid-core/src/ui/inbox.rs core/pidroid-core/tests/ui_inbox.rs && git commit -m "feat(ui): Settings → MCP servers; unreachable-server notice"`.

---

### Task 8: The emulator MCP server and journeys J32–J33 (decision 7)

**Files:**
- Modify: `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt`, `core/pidroid-core/src/jni/mod.rs`, `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:** `MockServer.serve` dispatch (L320–331); the debug origin rewrites (`jni/mod.rs` L103–110, L193–197); `callTool`, `cardWith`, `answerWithoutCard` in `app_test.dart`.
- **Produces:**
  - `jni/mod.rs`: `const MOCK_MCP_ORIGIN: &str = "http://mcp.test";`, rewritten to the mock like `MOCK_PAGE_ORIGIN`.
  - **`MockServer.kt`:** `/mcp` (POST, GET → 405, DELETE → 200) answers like `McpTestServer`:
    - `initialize` as JSON with `Mcp-Session-Id: j-<n>`;
    - `tools/list` as **SSE** (one `message` event), with `echo` (`readOnlyHint: true`, returns its `text`) and `add_note` (no hints, returns `Noted: <text>`);
    - `tools/call` as JSON.

    It answers 401 unless `Authorization: Bearer j32-token`. `/mcp-down` answers 503 always. Requests are recorded for a `pidroid-probe`-style check: the mock's answer `MCP calls: <n>` to the marker `pidroid-mcp-count`.
  - **J32 "Add an MCP server and use its tools"** (`ui:mcp_server_add_and_call`):
    - **Steps:**
      - Settings → MCP servers → Add server: `mocktest`, `http://mcp.test/mcp`, token `j32-token`, `On my local network` on; Save. The tile shows `Connected · 2 tools`; the server view shows `echo` as `Runs without asking …` and `add_note` as `Asks first`.
      - New conversation: `pidroid-call:tool_search {"query":"mocktest note"}`, then `pidroid-call:mcp__mocktest__echo {"text":"J32-ECHO"}`, which is answered with no card, `Tool result: J32-ECHO`.
      - Then `pidroid-call:mcp__mocktest__add_note {"text":"J32-NOTE"}`. The card shows `mocktest`, `add_note` and `{"text":"J32-NOTE"}`; Allow Once; `Tool result: Noted: J32-NOTE`.
    - **Expected:** the Inbox stays empty, and the token never shows in the app.
  - **J33 "An MCP server that is down"** (`ui:mcp_server_unreachable`):
    - **Steps:** add `down` at `http://mcp.test/mcp-down` (local network on); its tile shows `Not reachable: …`; the Inbox has `MCP server down is not reachable: …`; a plain turn in a new conversation is answered; Delete `down` and its tile is gone.

- [ ] **Step 1: Write the journeys** in `app_test.dart` and their rows (J32, J33, coverage "not (new in plan 2e; desktop `mcp_http.rs`, widget tests in `mcp_servers_page_test.dart`)") in `user-journeys.md`.
- [ ] **Step 2: Run them and confirm they fail.** Run `scripts/emulator-selftest.sh ui` (run.cloud API 36, runcloud CLI per `CLAUDE.md`). Expected: J32 and J33 FAIL (`/mcp` is 404 on the mock).
- [ ] **Step 3: Implement** the mock routes and the rewrite.
- [ ] **Step 4: Run the journeys.** Run `scripts/emulator-selftest.sh ui`. Expected: `failed=0`, with J32 and J33 among the passes.
- [ ] **Step 5: Commit.** Run `git add ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt core/pidroid-core/src/jni/mod.rs ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "test(android): MCP journeys J32–J33 against the in-app mock server"`.

---

### Task 9: Agent docs and spec text

**Files:**
- Create: `runtime-js/agent-docs/docs/mcp.md`.
- Modify: `runtime-js/agent-docs/docs/{extensions.md,how-pi-works.md,codemode.md}`, `runtime-js/agent-docs/README.md`, `runtime-js/test/agent-docs.test.mjs`, `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

- [ ] **Step 1: Write the failing test.** `agent-docs.test.mjs`: `mcp_doc_listed_and_linked`: `README.md` links `docs/mcp.md`, and `mcp.md` names `tool_search`, `mcp__<server>__<tool>`, `/workspace/.tmp/mcp/` and "the user adds servers in Settings".
- [ ] **Step 2: Run it and confirm it fails.** Run `cd runtime-js && node --test test/agent-docs.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Edit the docs and the spec.**
  - **`mcp.md`:** adapted from pi-coding-agent 1.8.0 `docs/mcp.md`, sections "Control tool exposure" (L218–255, PiDroid's one exposure), "Permissions" (L279–284, as cards) and the result rules (L265–277 for links), plus these PiDroid lines: `The user adds MCP servers in Settings; you cannot add or change them. Each server's tools are mcp__<server>__<tool>. Find them with tool_search (they are then offered to you) or call them from codemode scripts (tools.mcp__<server>__<tool>, searchTools(), describeNamespace("mcp__<server>")). A tool asks the user on a card, with its arguments, unless the server marks it read-only. Text over 20 KB is cut in the middle; the full text is saved under /workspace/.tmp/mcp/ (read it with offset/limit). PiDroid does not read MCP resources or prompts.`
  - **`extensions.md` L357 and `how-pi-works.md` L66:** the `mcp` row gains `args` (`{ kind: "mcp", server, tool, args? }`; "the card shows the arguments; Once covers those arguments, a lasting answer any"). It also says `Tool names starting mcp__ are reserved.`
  - **Spec:**
    - §7.3 table L360 becomes `| mcp:<server>/<tool> | ask, unless the server annotates the tool read-only (as Rust read it from the server's tools/list answer; per server, the user can turn this off). The card shows the call's arguments. |`. After L409 (Network egress) add: `An MCP server's endpoint URL, configured in Settings, needs no net: card; egress sends it only initialize, ping, tools/list, server/discover, notifications and responses, and checks each tools/call body as mcp:<server>/<tool> with its arguments (plan 2e).`
    - §7.3 Secrets L401 adds `(an MCP server's token is the secret mcp-<server>, bound to its endpoint's origin; sent only over https or to a local-network server)`.
    - §7.4 layout adds `config/mcp.json` (trusted UI only; exported; tokens are not).
    - §7.7 L535 becomes `**mcp-http:** MCP over Streamable HTTP (stdio is impossible on Android), on pi-mcp. Servers are added in Settings, with static tokens through the generic secret binding (MCP OAuth is Later). Each server is an extension with a code-mode namespace; its tools are deferred, found with tool_search or called from codemode. Each MCP tool is its own capability, mcp:<server>/<tool>, defaulting to ask unless the server annotates the tool read-only. Resources, prompts and the server-to-client stream are not used (plan 2e);`
    - §14 L922 becomes `The Node shims pi-mcp needs on QuickJS (settled in plan 2e: Buffer from the buffer package by esbuild inject, createHash over @noble/hashes, stub node:process and cross-spawn modules; the loopback server is only in pi-mcp's ./oauth export, which is not imported).`
    - Appendix B L1007 stays; the `tool_search` mention under "Used from upstream as-is" (L527) gains `(installed while an MCP server is on, plan 2e)`.
- [ ] **Step 4: Run the test.** Run `cd runtime-js && node --test test/agent-docs.test.mjs`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/agent-docs runtime-js/test/agent-docs.test.mjs docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "docs(mcp): agent docs from pi-coding-agent 1.8.0; spec follows plan 2e"`.

---

### Task 10: Full run and records

**Files:**
- Modify: `docs/testing/user-journeys.md` (the "Last runs" paragraph) and this plan (the "Entry record").

- [ ] **Step 1: Run the suites.** Run `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud, API 36, runcloud CLI per `CLAUDE.md`). Expected: PASS; `failed=0`, all drives OK, with J32 and J33 among the passes.
- [ ] **Step 2: Record** the counts, durations and dates in `user-journeys.md` and below.
- [ ] **Step 3: Commit.** Run `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-04-pidroid-v2-phase2e-mcp-http.md && git commit -m "test(android): phase 2e full run"`.

---

## Entry record

- 2026-12-05, at 2c81bd6 (after the final review's fix wave; the final review ran before Task 10 by a
  controller ruling): `scripts/test.sh` all steps passed in 17m37s (core 183 + 1238 tests, 2 skipped;
  runtime-js 244; Flutter 323; Android unit tests and release and debug APKs). Emulator (run.cloud,
  API 36): `ui` 41 of 41 in 11m26s, J32 and J33 pass; `all` 44 of 44 in 4m34s.

---

## Dependencies

- **`@earendil-works/pi-mcp` =1.8.0** (npm, runtime bundle). It is the upstream the spec names (L535, Appendix B L1007), at the same version as the other Pi packages. Its `cross-spawn` dependency is installed but aliased to a stub, so it is not bundled (checked by `build.mjs`).
- **`buffer` =6.0.3** (npm, latest). The de facto browser `Buffer`, pure JS, with dependencies `base64-js` and `ieee754`. It is injected only where `Buffer` is referenced (decision 8).
- **`@noble/hashes` =2.4.0** (npm, latest, 2026-08-27). Widely used, audited, dependency-free SHA-256 for `createHash`. The runtime's native digest is async only (`crypto.subtle.digest`, `globals.js` L589–594), and `createMcpToolName` is synchronous.
- **`sse-stream` =0.3.0** (Rust, crates.io latest 2026-09-18, about 26M recent downloads; the SSE parser of the official Rust MCP SDK). It parses observed `text/event-stream` answers (`src/stream.rs` L67–80).
- CLAUDE.md's dependency rules name Kotlin, Dart and Rust. The npm packages follow "don't reinvent the wheel" and the 2d precedent (`yaml`).
- **No new Kotlin or Dart dependency.**

## Known gaps after 2e

- **MCP OAuth** (spec L859). Only static tokens.
- **Resources and prompts:** resource links are shown as text with no reader; MCP Apps (`ui://`) are not rendered (spec L632).
- **Sampling, elicitation and roots:** a stateless-revision tool that asks for input fails, as in pi-coding-agent (`docs/mcp.md` L115).
- **`tools/list_changed`** is not followed without the GET stream. New tools appear on the next connection (Reconnect in Settings).
- **A call parked on its card across a process death,** whose server has not reconnected when Durable reruns it, ends `unavailable` instead of re-asking.
- **Observed read-only marks are per Rust process:** after a restart every tool asks until its server's list passes egress again. That happens before its tools are registered, so the user never sees it.
- **Saved outputs** accumulate in `/workspace/.tmp/mcp/`.
- **The `mcp_config` placeholder header** is visible to JS. That is by design: placeholders are not secrets.

## Self-review

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | §7.7 L535: Streamable HTTP on pi-mcp | 1, 5 |
  | §7.7 L535 and §7.3 L393–401: static tokens through the generic binding | 2 (`token_binding_origin_and_header`), 6 (`token_reaches_server_never_js`) |
  | §7.3 L360: `mcp:<server>/<tool>`, ask unless read-only | 3, 4, 6 |
  | §7.3 L366, L369–372: concrete parameters on the card; Rust matches host calls; asks inside a call | 3 (args), 4 (egress), 6 (codemode nested) |
  | §7.3 L362: core-only server changes | 2, 7 (trusted Settings only) |
  | §7.3 L403–409: egress grants, redirects, SSRF | 4 |
  | §7.4: config exported, secrets excluded (L449) | 2 (`config_exported_token_not`) |
  | §7.6 L495: MCP tool rows fall back to the generic view | 6 (stamped `mcp-http`, no view) |
  | §9 L732: one capability per MCP tool | 3, 4 |
  | §14 L922: Node shims | 1; Task 9 settles the text |
  | Appendix B L1007 | the whole plan |
  | Overview 2e: `createMcpToolName`, `toMcpModelContent`, `limitMcpContent`, namespace per server, deferred, `tool_search`, shims | 1, 5, 6 |
  | CLAUDE.md: upstream first, latest versions | cross-check table (pi-mcp 1.8.0; exposure default changed) |
  | CLAUDE.md: no migration | `mcp.json` version 1; `policy.db` additive |
  | CLAUDE.md: testing cadence | per-task commands; milestone Task 6 step 6; Task 10 |

- **Step scan:** every code step names its signature, file and values. Test steps name their assertions with the Copy table's texts. The body appears only for upstream text that must be verbatim (section, errors), and that is cited by file and lines instead of copied.
- **Type consistency:**
  - `McpServer`, `McpStore`, `secret_name`, `binding` (Task 2) are used by Tasks 4 and 6.
  - `Params::Mcp`, `set_mcp_read_only`, `forget_mcp` (Task 3) are used by Tasks 2 (revoke stub filled in Task 4), 4 and 6.
  - `McpState`, `Endpoint`, `ObservedTool`, `classify`, `McpHop`, `EgressError::McpRefused` (Task 4) are used by Task 6.
  - `McpConnection`, `createCallNamingFetch`, `mcpTool`, `assignToolNames`, `convertMcpResult`, `vfsOutputSaver` (Task 5) are used by Task 6.
  - `UiMcpServer`, `UiMcpTool`, `UiMcpServerInput` (Task 2) are used by Task 7.
  - `McpTestServer` (Task 1) is used by Tasks 4 and 6.
- **Review Focus:** each line has a test in its owning task: 1 → Tasks 4 and 6; 2 → Tasks 2, 4 and 6; 3 → Tasks 2, 4 and 6; 4 → Tasks 5 and 6; 5 → Task 6.
- **Proportion:** decisions, signatures, caps, copy and test names; no implementation bodies.
- **Spec gaps and conflicts found:**
  1. **No enforcement point for `mcp:`.** The spec names the capability but not where Rust checks it. The only host call of an MCP tool is a `fetch`, so without an egress rule any code with `net:` to the origin could call any tool. Decision 3 and Task 4 add the rule; Task 9 writes it into §7.3.
  2. **Who reports `readOnlyHint`.** The spec says "unless the server annotates the tool read-only" without saying who reads the annotation. Reading it in JS would put an `allow` on JS behaving (§4 L128). Decision 2: Rust reads the server's answer.
  3. **No concrete parameters for `mcp`.** Spec L366 requires approvals to bind concrete parameters and lists them for `net`, `fs` and `device` only. Task 3 adds the arguments.
  4. **`net:` for the endpoint.** The table would ask `net:<origin>` on first use, on top of the server's configuration. Decision 3 treats configuration as the consent for that one URL.
  5. **Versions and exposure.** The overview names 1.7.0. 1.8.0 adds the stateless MCP revision, which egress must allow (`server/discover`). It also reads pi-coding-agent's MCP extension as deferred-by-default, while its default is `codemode` (decision 4).
  6. **§14's "loopback-server imports"** do not need a stub: they are only in pi-mcp's `./oauth` export. `node:process` and `cross-spawn` do (decision 8).

- **Still for the owner** (decided above; the owner may override):
  1. Decision 4, `deferred` + `tool_search` over upstream pi-coding-agent's default `codemode` exposure.
  2. Decision 2, lasting answers covering any arguments of one tool.
  3. Decision 9, no resources or prompts in 2e.
