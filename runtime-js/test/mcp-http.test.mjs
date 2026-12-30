// The `mcp-http` built-in (plan 2e Task 5): connections, tool names, tools and results, ported from pi-coding-agent
// 1.8.0 (`dist/extensions/mcp/{runtime,tools,index}.js`). Bundled as `build.mjs` bundles the runtime (the Node shims and
// the `Buffer` inject), over a fake MCP `fetch` with `McpTestServer`'s behaviour (`core/test-support/src/mcp.rs`) and a
// fake `ExecutionEnv`. Rust's checks of the same requests are tested in core/pidroid-core/tests/mcp_egress.rs.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-mcp-http-"));
const out = path.join(tmp, "mcp-http.mjs");
await bundleNode({
  agent: true,
  contents: [
    'export * from "./src/core/mcp-http/servers.ts";',
    'export * from "./src/core/mcp-http/tools.ts";',
    'export * from "./src/core/mcp-http/fetch.ts";',
    'export * from "./src/core/mcp-http/section.ts";',
    'export * from "./src/core/mcp-http/wait.ts";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });

// --- A fake MCP server: `McpTestServer` in JS, as a `fetch` ----------------------------------------------------------

const tool = (name, extra = {}) => ({ name, inputSchema: { type: "object" }, ...extra });

const json = (msg, headers = {}) =>
  new Response(JSON.stringify(msg), { status: 200, headers: { "content-type": "application/json", ...headers } });
const result = (id, r) => ({ jsonrpc: "2.0", id, result: r });

/**
 * `tools` are listed; `echo`, `big`, `fail` and `slow` are callable. `session` issues `Mcp-Session-Id` on `initialize`
 * and answers 404 to any other id. `failures` answer the next requests in turn: a status, or `"network"` (fetch throws
 * a `TypeError`, as a network failure does). `status` answers every request until cleared.
 */
function mcpServer({ tools = [tool("echo")], session = true, instructions } = {}) {
  const s = { requests: [], calls: [], live: undefined, issued: 0, status: undefined, failures: [], expireEveryCall: false };
  s.methods = () => s.requests.map(r => r.rpc?.method ?? r.method);
  s.fetch = async (input, init = {}) => {
    const headers = new Headers(init.headers);
    const body = typeof init.body === "string" ? init.body : "";
    let rpc;
    try {
      rpc = JSON.parse(body);
    } catch {}
    s.requests.push({ method: init.method ?? "GET", headers, rpc, init, signal: init.signal });
    const failure = s.failures.shift() ?? s.status;
    if (failure === "network") throw new TypeError("fetch failed");
    if (failure !== undefined) return new Response(null, { status: failure });
    const sessionOk = !session || (s.live !== undefined && headers.get("mcp-session-id") === s.live);
    if (init.method === "DELETE") return new Response(null, { status: sessionOk ? 200 : 404 });
    if (init.method !== "POST") return new Response(null, { status: 405 });
    if (rpc.id === undefined) return new Response(null, { status: sessionOk || rpc.method === "notifications/initialized" ? 202 : 404 });
    if (rpc.method === "initialize") {
      const r = {
        protocolVersion: "2025-11-25",
        capabilities: tools === null ? {} : { tools: { listChanged: false } },
        serverInfo: { name: "fake-mcp", version: "1.0.0" },
        ...(instructions ? { instructions } : {}),
      };
      if (!session) return json(result(rpc.id, r));
      s.live = `test-session-${++s.issued}`;
      return json(result(rpc.id, r), { "mcp-session-id": s.live });
    }
    if (!sessionOk) return new Response(null, { status: 404 });
    if (rpc.method === "ping") return json(result(rpc.id, {}));
    if (rpc.method === "tools/list") return json(result(rpc.id, { tools }));
    if (rpc.method === "tools/call") {
      const { name, arguments: args, _meta } = rpc.params;
      if (s.expireEveryCall) {
        s.live = undefined;
        return new Response(null, { status: 404 });
      }
      s.calls.push([name, args]);
      if (name === "echo") return json(result(rpc.id, { content: [{ type: "text", text: args.text }] }));
      if (name === "big") return json(result(rpc.id, { content: [{ type: "text", text: "x".repeat(args.bytes) }] }));
      if (name === "garbage") return new Response("{not json", { status: 200, headers: { "content-type": "application/json" } });
      if (name === "fail") return json(result(rpc.id, { content: [{ type: "text", text: "the tool failed" }], isError: true }));
      if (name === "slow") {
        // One progress notification, then the result, as one SSE response.
        const events = [
          { jsonrpc: "2.0", method: "notifications/progress", params: { progressToken: _meta?.progressToken, progress: 1, total: 2 } },
          result(rpc.id, { content: [{ type: "text", text: "done" }] }),
        ];
        const text = events.map(e => `event: message\ndata: ${JSON.stringify(e)}\n\n`).join("");
        return new Response(text, { status: 200, headers: { "content-type": "text/event-stream" } });
      }
      return json({ jsonrpc: "2.0", id: rpc.id, error: { code: -32602, message: `unknown tool: ${name}` } });
    }
    return json({ jsonrpc: "2.0", id: rpc.id, error: { code: -32601, message: `method not found: ${rpc.method}` } });
  };
  return s;
}

/** A fake `ExecutionEnv` holding the files written. */
function fakeEnv() {
  const files = new Map();
  const dirs = new Set();
  return {
    files,
    dirs,
    async createDir(p, options) {
      assert.equal(options?.recursive, true);
      dirs.add(p);
      return { ok: true, value: undefined };
    },
    async writeFile(p, content) {
      files.set(p, content);
      return { ok: true, value: undefined };
    },
  };
}

const entry = (over = {}) => ({
  name: "docs",
  url: "https://mcp.example/mcp",
  description: "",
  headers: {},
  askAlways: false,
  localNetwork: false,
  ...over,
});

/** A connection to `server`, with every state it passed through. */
function connection(server, over = {}, fetch = server.fetch) {
  const states = [];
  const c = new m.McpConnection(entry(over), fetch, c => states.push(c.state));
  return { c, states };
}

const never = () => new AbortController().signal;

// --- Names (pi-coding-agent 1.8.0 `index.js` L292–305) ------------------------------------------------------------

test("names_match_upstream", () => {
  // pi-coding-agent 1.8.0 `registerTools` on the same lists (its L292–307 run over pi-mcp 1.8.0's createMcpToolName).
  const t80 = "t".repeat(80);
  const names = m.assignToolNames("docs", [tool("search"), tool("a-b"), tool("a_b"), tool(t80), tool("get.page")], new Map());
  assert.deepEqual([...names], [
    ["search", "mcp__docs__search"],
    ["a-b", "mcp__docs__a_b_4f33a9a2"],
    ["a_b", "mcp__docs__a_b_63617bb9"],
    [t80, "mcp__docs__tttttttttttttttttttttttttttttttttttttttttttt_83b8614f"],
    ["get.page", "mcp__docs__get_page"],
  ]);
  assert.equal(names.get(t80).length, 64);
  // A name another server's tool holds gets the hash suffix; a server's own names stay stable.
  const taken = new Map();
  assert.deepEqual([...m.assignToolNames("my-srv", [tool("x")], taken)], [["x", "mcp__my_srv__x"]]);
  assert.deepEqual([...m.assignToolNames("a", [tool("b__c")], taken)], [["b__c", "mcp__a__b__c"]]);
  assert.deepEqual([...m.assignToolNames("a__b", [tool("c")], taken)], [["c", "mcp__a__b__c_a92700ce"]]);
  assert.deepEqual([...m.assignToolNames("a", [tool("b__c")], taken)], [["b__c", "mcp__a__b__c"]]);
});

test("bad_tool_names_skipped_and_collisions_hashed", () => {
  const tools = [tool("has space"), tool("x/y"), tool(""), tool("l".repeat(129)), tool("ok"), tool("a-b"), tool("a_b"), tool("ok")];
  const names = m.assignToolNames("docs", tools, new Map());
  assert.deepEqual([...names], [
    ["ok", "mcp__docs__ok"],
    ["a-b", "mcp__docs__a_b_4f33a9a2"],
    ["a_b", "mcp__docs__a_b_63617bb9"],
  ]);
  assert.equal(tools.filter(t => !m.isSupportedTool(t)).length, 4, "skipped and counted");
  // However many the server lists: they are deferred behind `tool_search`.
  const many = Array.from({ length: 5000 }, (_, i) => tool(`t${i}`));
  const all = m.assignToolNames("docs", many, new Map());
  assert.equal(all.size, 5000);
  assert.equal(all.get("t4999"), "mcp__docs__t4999");
});

test("undeclarable_input_schemas_skipped", () => {
  const schema = properties => ({ type: "object", properties });
  const tools = [
    tool("ok", { inputSchema: schema({ "a.b-c_1": { type: "string", enum: ["$x"] } }) }),
    tool("dollar", { inputSchema: schema({ $filter: { type: "string" } }) }),
    tool("nested", { inputSchema: schema({ q: { type: "array", items: schema({ "StartTime<": {} }) } }) }),
    tool("long", { inputSchema: schema({ ["p".repeat(65)]: {} }) }),
  ];
  assert.deepEqual([...m.assignToolNames("docs", tools, new Map()).keys()], ["ok"]);
  assert.deepEqual(tools.filter(t => !m.isSupportedTool(t)).map(t => t.name), ["dollar", "nested", "long"]);
});

// --- Results (pi-coding-agent 1.8.0 `tools.js` L41–58) ------------------------------------------------------------

test("result_conversion_matches_upstream", async () => {
  const env = fakeEnv();
  const save = m.vfsOutputSaver(env, "docs");
  const convert = r => m.convertMcpResult("docs", "search", r, save);

  assert.deepEqual(await convert({ content: [{ type: "text", text: "hi" }] }), {
    output: [{ type: "text", text: "hi" }],
    structuredOutput: { content: [{ type: "text", text: "hi" }] },
    details: { server: "docs", tool: "search" },
  });
  const image = { type: "image", data: "iVBORw0K", mimeType: "image/png" };
  assert.deepEqual((await convert({ content: [image] })).output, [image]);
  const embedded = { type: "resource", resource: { uri: "file:///a.txt", mimeType: "text/plain", text: "inside" } };
  assert.deepEqual((await convert({ content: [embedded] })).output, [{ type: "text", text: "inside" }]);

  // A binary resource is saved under /workspace/.tmp/mcp/ and named in upstream's text.
  const blob = Buffer.from([1, 2, 3]).toString("base64");
  const binary = { type: "resource", resource: { uri: "file:///r/data.zip", mimeType: "application/zip", blob } };
  const saved = await convert({ content: [binary] });
  const [savedPath] = [...env.files.keys()];
  assert.match(savedPath, /^\/workspace\/\.tmp\/mcp\/docs-[0-9a-f-]{36}\.zip$/);
  assert.deepEqual([...env.files.get(savedPath)], [1, 2, 3]);
  assert.deepEqual([...env.dirs], ["/workspace/.tmp/mcp"]);
  assert.deepEqual(saved.output, [{ type: "text", text: `[Binary resource file:///r/data.zip (application/zip, 3B) saved to ${savedPath}]` }]);
  assert.deepEqual(saved.details, { server: "docs", tool: "search" }, "only truncated text sets fullOutputPath");

  // A resource link names no reader (decision 9: no resource tools).
  const link = { type: "resource_link", uri: "https://x.example/y", name: "y", mimeType: "text/plain", size: 2048, description: "a file" };
  assert.deepEqual((await convert({ content: [link] })).output, [{ type: "text", text: '[Resource https://x.example/y "y" (text/plain, 2.0KB): a file]' }]);

  // An error with no text gets upstream's text; `isError` is kept.
  assert.deepEqual(await convert({ content: [], isError: true }), {
    output: [{ type: "text", text: "MCP tool docs/search returned an error" }],
    structuredOutput: { content: [], isError: true },
    details: { server: "docs", tool: "search" },
    isError: true,
  });
  // `structuredContent` is kept for programs, `_meta` dropped; with no content blocks the model gets its JSON.
  const structured = await convert({ content: [], structuredContent: { a: 1 }, _meta: { trace: "t" } });
  assert.deepEqual(structured.structuredOutput, { content: [], structuredContent: { a: 1 } });
  assert.deepEqual(structured.output, [{ type: "text", text: '{\n  "a": 1\n}' }]);
});

test("large_text_cut_and_saved", async () => {
  const env = fakeEnv();
  const text = "line\n".repeat(200 * 1024) + "end"; // 1 MiB + 3 bytes
  const r = await m.convertMcpResult("docs", "big", { content: [{ type: "text", text }] }, m.vfsOutputSaver(env, "docs"));
  assert.equal(r.output.length, 1);
  const shown = r.output[0].text;
  assert.ok(shown.startsWith(`Warning: truncated output (original token count: ${Math.ceil(text.length / 4)})\nTotal output lines: ${200 * 1024 + 1}\n\n`), shown.slice(0, 120));
  const [savedPath] = [...env.files.keys()];
  assert.match(savedPath, /^\/workspace\/\.tmp\/mcp\/docs-[0-9a-f-]{36}\.txt$/);
  const where = `\n\n[Full output: ${savedPath} (read it with offset/limit)]`;
  assert.ok(shown.endsWith(where));
  assert.ok(Buffer.byteLength(shown) - Buffer.byteLength(where) <= 20 * 1024 + 200, `${Buffer.byteLength(shown)} bytes`);
  assert.match(shown, /…\d+ chars truncated…/);
  assert.equal(env.files.get(savedPath), text, "the saved file holds all of it");
  assert.deepEqual(r.details, { server: "docs", tool: "big", fullOutputPath: savedPath });
  assert.deepEqual(r.structuredOutput, { content: [{ type: "text", text }] }, "programs get the whole result");
});

// --- The call-naming fetch ----------------------------------------------------------------------------------------

test("call_naming_fetch_names_only_its_call", async () => {
  const server = mcpServer();
  const incoming = [];
  const namer = m.createCallNamingFetch(server.fetch);
  const { c } = connection(server, {}, (input, init) => {
    incoming.push(init);
    return namer.fetch(input, init);
  });
  await c.connect();
  const a = new AbortController();
  const b = new AbortController();
  const call = (ctl, text) => namer.during("echo", { text }, ctl.signal, () => c.callTool("echo", { text }, { signal: ctl.signal }));
  const [ra, rb] = await Promise.all([call(a, "a"), call(b, "b")]);
  assert.deepEqual([ra.content, rb.content], [[{ type: "text", text: "a" }], [{ type: "text", text: "b" }]]);
  // A tools/call no `during` names (other arguments) passes through.
  await c.callTool("echo", { text: "c" }, { signal: never() });

  const sent = server.requests;
  const callOf = text => sent.find(r => r.rpc?.method === "tools/call" && r.rpc.params.arguments.text === text);
  const [ca, cb, cc] = ["a", "b", "c"].map(callOf);
  assert.notEqual(ca.signal, incoming[sent.indexOf(ca)].signal, "the named call's signal is wrapped");
  assert.equal(cc.init, incoming[sent.indexOf(cc)], "an unnamed tools/call passes through unchanged");
  for (const r of sent.filter(r => r.rpc?.method !== "tools/call")) {
    assert.equal(r.init, incoming[sent.indexOf(r)], `${r.rpc?.method ?? r.method} passes through unchanged`);
  }
  assert.deepEqual(server.methods(), ["initialize", "notifications/initialized", "tools/list", "tools/call", "tools/call", "tools/call"]);

  // Each named fetch's signal follows its own call's signal, and only that one.
  a.abort();
  assert.equal(ca.signal.aborted, true);
  assert.equal(cb.signal.aborted, false);
  assert.equal(cc.signal.aborted, false);
  b.abort();
  assert.equal(cb.signal.aborted, true);
  assert.equal(cc.signal.aborted, false);

  // Once `run` settles, the call is no longer registered.
  await c.callTool("echo", { text: "a" }, { signal: never() });
  const late = server.requests.at(-1);
  assert.equal(late.init, incoming.at(-1));
  await c.close();
});

// --- Connections (pi-coding-agent 1.8.0 `runtime.js`) ----------------------------------------------------------

test("connects_lists_tools_and_closes", async () => {
  const server = mcpServer({ tools: [tool("echo"), tool("big")], instructions: "  Use docs.  " });
  const { c, states } = connection(server, { headers: { authorization: "pidroid-secret:mcp-docs" } });
  assert.equal(c.state, "connecting");
  await c.connect();
  assert.equal(c.state, "connected");
  assert.deepEqual(c.tools.map(t => t.name), ["echo", "big"]);
  assert.equal(c.instructions, "Use docs.");
  const init = server.requests[0];
  assert.equal(init.headers.get("authorization"), "pidroid-secret:mcp-docs");
  assert.equal(init.rpc.params.clientInfo.name, "pidroid");
  assert.equal(init.rpc.params.clientInfo.version, "1.0.0");
  assert.equal(init.rpc.params.capabilities.roots, undefined, "no roots advertised");
  await c.close();
  assert.equal(c.state, "closed");
  assert.deepEqual(states, ["connecting", "connected", "closed"]);
  assert.equal(server.requests.at(-1).method, "DELETE", "the session is ended");
  await assert.rejects(c.callTool("echo", { text: "x" }, { signal: never() }), /not connected/);

  // A server without the tools capability is not asked for tools.
  const bare = mcpServer({ tools: null });
  const { c: c2 } = connection(bare);
  await c2.connect();
  assert.deepEqual(c2.tools, []);
  assert.deepEqual(bare.methods(), ["initialize", "notifications/initialized"]);
  await c2.close();
});

test("session_expired_retried_once", async () => {
  const server = mcpServer();
  const { c } = connection(server);
  await c.connect();
  server.live = undefined; // the server forgets the session (restart, deploy)
  const r = await c.callTool("echo", { text: "again" }, { signal: never() });
  assert.deepEqual(r.content, [{ type: "text", text: "again" }]);
  assert.deepEqual(server.calls, [["echo", { text: "again" }]], "the tool ran once");
  assert.deepEqual(server.methods(), [
    "initialize", "notifications/initialized", "tools/list",
    "tools/call", // 404: the session expired
    "initialize", "notifications/initialized", "tools/list",
    "tools/call",
  ]);
  assert.equal(c.state, "connected");

  // Only once: a second 404 is the call's error.
  server.expireEveryCall = true;
  await assert.rejects(c.callTool("echo", { text: "x" }, { signal: never() }), err => err.status === 404);
  assert.equal(server.methods().filter(x => x === "tools/call").length, 4);
  await c.close();
});

test("session_scoped_server_does_not_retry_an_expired_session", async () => {
  const server = mcpServer();
  const { c } = connection(server, { kind: "anytype", sessionScoped: true });
  await c.connect();
  server.live = undefined; // the server forgets the session: the next call gets one 404
  await assert.rejects(
    c.callTool("echo", { text: "x" }, { signal: never() }),
    err => err.message === m.SESSION_RESTARTED && err.status !== 404,
  );
  assert.equal(m.SESSION_RESTARTED, "The Anytype connection restarted, so the numbers from earlier find results no longer work. Run find again, or use full object ids.");
  assert.equal(server.methods().filter(x => x === "tools/call").length, 1, "one tools/call, no retry");
  assert.deepEqual(server.calls, []);
  await c.close();
});

test("other_servers_still_retry_once", async () => {
  const server = mcpServer();
  const { c } = connection(server, { kind: "http", sessionScoped: false });
  await c.connect();
  server.live = undefined;
  const r = await c.callTool("echo", { text: "again" }, { signal: never() });
  assert.deepEqual(r.content, [{ type: "text", text: "again" }]);
  assert.equal(server.methods().filter(x => x === "tools/call").length, 2, "one retry");
  await c.close();
});

test("transient_connect_retried_on_upstream_delays", async () => {
  assert.deepEqual(m.CONNECT_RETRY_DELAYS_MS, [250, 1000]);
  // A 503 and a network failure are transient: retried after 250 ms, then 1000 ms.
  const server = mcpServer();
  server.failures = [503, "network"];
  const { c, states } = connection(server);
  const started = Date.now();
  await c.connect();
  const elapsed = Date.now() - started;
  assert.ok(elapsed >= 1250 - 20, `${elapsed} ms`);
  assert.equal(c.state, "connected");
  assert.deepEqual(server.methods().slice(0, 3), ["initialize", "initialize", "initialize"]);
  assert.deepEqual(states, ["connecting", "connected"]);
  await c.close();

  // Past the delays, the connection fails with the last error.
  const down = mcpServer();
  down.status = 503;
  const { c: c2, states: s2 } = connection(down);
  await assert.rejects(c2.connect(), /MCP server "docs" failed to connect: /);
  assert.equal(c2.state, "failed");
  assert.match(c2.error, /503/);
  assert.deepEqual(down.methods(), ["initialize", "initialize", "initialize"]);
  assert.deepEqual(s2, ["connecting", "failed"]);

  // Not transient (401, 404, 501): no retry.
  for (const status of [401, 404, 501]) {
    const s = mcpServer();
    s.status = status;
    const { c: c3 } = connection(s);
    await assert.rejects(c3.connect());
    assert.equal(s.requests.length, 1, `${status}`);
  }
});

test("call_not_retried_on_503", async () => {
  const server = mcpServer();
  const { c } = connection(server);
  await c.connect();
  server.failures = [503];
  await assert.rejects(c.callTool("echo", { text: "x" }, { signal: never() }), err => err.status === 503);
  assert.equal(server.methods().filter(x => x === "tools/call").length, 1, "a tool call may have run: not retried");
  assert.equal(c.state, "connected");
  // The next call goes through on the same connection.
  assert.deepEqual((await c.callTool("echo", { text: "y" }, { signal: never() })).content, [{ type: "text", text: "y" }]);
  assert.equal(server.methods().filter(x => x === "initialize").length, 1);
  await c.close();
});

// --- The tool (pi-coding-agent 1.8.0 `tools.js` L70–101) -----------------------------------------------------------

/** Runs `reg.execute` as Durable would, with the details it reported. */
async function run(reg, args, signal = never()) {
  const details = [];
  const api = { details: async v => details.push(v) };
  const r = await reg.execute(args, api, { abortSignal: signal });
  return { r, details };
}

test("mcp_tool_registration_and_execute", async () => {
  const server = mcpServer({ tools: [tool("echo"), tool("slow"), tool("big")] });
  const conn = connection(server).c;
  await conn.connect();
  const namer = m.createCallNamingFetch(server.fetch);
  const env = fakeEnv();
  const reg = (t, name) => m.mcpTool({ server: "docs", tool: t, name, connection: conn, namer, saveOutput: m.vfsOutputSaver(env, "docs") });

  const ro = reg(tool("echo", { description: "  Echo text  ", annotations: { readOnlyHint: true } }), "mcp__docs__echo");
  assert.equal(ro.name, "mcp__docs__echo");
  assert.equal(ro.description, "Echo text");
  assert.equal(ro.deferred, true);
  assert.equal(ro.replay, "safe");
  assert.deepEqual(ro.parameters, { type: "object", properties: {} });
  assert.equal(typeof ro.structuredOutputSchema, "object");
  assert.equal(reg(tool("x", { title: "The X" }), "n").description, "The X");
  assert.equal(reg(tool("x", { annotations: { title: "Annotated X" } }), "n").description, "Annotated X");
  assert.equal(reg(tool("x"), "n").description, "MCP tool x from server docs");
  assert.equal(reg(tool("x", { annotations: { readOnlyHint: "yes" } }), "n").replay, "unsafe");
  assert.equal(reg(tool("x", { annotations: { readOnlyHint: false } }), "n").replay, "unsafe");
  // "Ask before every tool": a read-only tool is not replayed either (Review Focus 5), so an Allow Once lease and a
  // process death mid-call never send its tools/call twice.
  const askConn = connection(server, { askAlways: true }).c;
  const asking = m.mcpTool({
    server: "docs",
    tool: tool("echo", { annotations: { readOnlyHint: true } }),
    name: "mcp__docs__echo",
    connection: askConn,
    namer,
    saveOutput: m.vfsOutputSaver(env, "docs"),
  });
  assert.equal(asking.replay, "unsafe");

  const { r } = await run(ro, { text: "hi" });
  assert.deepEqual(r.output, [{ type: "text", text: "hi" }]);
  assert.deepEqual(r.details, { server: "docs", tool: "echo" });

  // Progress goes to the call's details, in upstream's words.
  const slow = await run(reg(tool("slow"), "mcp__docs__slow"), {});
  assert.deepEqual(slow.details, [{ server: "docs", tool: "slow", progress: "Progress 1/2" }]);
  assert.deepEqual(slow.r.output, [{ type: "text", text: "done" }]);

  // Arguments absent are sent as {}.
  await run(reg(tool("echo"), "mcp__docs__echo"), undefined);
  assert.deepEqual(server.requests.at(-1).rpc.params.arguments, {});
  await conn.close();
});

test("not_connected_is_an_error_result", async () => {
  const server = mcpServer();
  server.status = "network";
  server.failures = [];
  const { c } = connection(server);
  await assert.rejects(c.connect());
  const reg = m.mcpTool({
    server: "docs",
    tool: tool("echo"),
    name: "mcp__docs__echo",
    connection: c,
    namer: m.createCallNamingFetch(server.fetch),
    saveOutput: m.vfsOutputSaver(fakeEnv(), "docs"),
  });
  const before = server.requests.length;
  const { r } = await run(reg, { text: "x" });
  assert.equal(server.requests.length - before, 3, "one more connect, with its retries");
  assert.deepEqual(r, {
    output: [{ type: "text", text: 'MCP server "docs" is not connected: fetch failed' }],
    details: { server: "docs", tool: "echo" },
    isError: true,
  });
});

test("anytype_call_ended_by_removal_gets_the_copy", async () => {
  // Final review I1 (b): Rust removes the Anytype server when its link leaves `Ready`; a call in flight then, and one
  // made after, end with the "Anytype is not connected" Copy, never pi-mcp's "MCP connection closed".
  assert.equal(m.ANYTYPE_NOT_CONNECTED, "Anytype is not connected: Reconnecting… Ask the user to check Settings → MCP servers.");
  const results = {};
  for (const kind of ["anytype", "http"]) {
    const server = mcpServer();
    let started;
    const sent = new Promise(resolve => (started = resolve));
    // `tools/call` hangs until its request is aborted, as a call to a listener that went away would.
    const fetch = async (input, init = {}) => {
      const body = typeof init.body === "string" ? init.body : "";
      if (body.includes('"tools/call"')) {
        started();
        return new Promise((_, reject) => init.signal?.addEventListener("abort", () => reject(init.signal.reason)));
      }
      return server.fetch(input, init);
    };
    const { c } = connection(server, { kind, sessionScoped: kind === "anytype" }, fetch);
    await c.connect();
    const reg = m.mcpTool({
      server: "docs",
      tool: tool("echo"),
      name: "mcp__docs__echo",
      connection: c,
      namer: m.createCallNamingFetch(fetch),
      saveOutput: m.vfsOutputSaver(fakeEnv(), "docs"),
    });
    const inFlight = run(reg, { text: "x" }).then(
      v => ({ ok: v.r }),
      e => ({ thrown: e.message }),
    );
    await sent;
    await c.close();
    const after = await run(reg, { text: "y" });
    results[kind] = { inFlight: await inFlight, after: after.r };
  }
  const copy = { output: [{ type: "text", text: m.ANYTYPE_NOT_CONNECTED }], details: { server: "docs", tool: "echo" }, isError: true };
  assert.deepEqual(results.anytype.inFlight, { ok: copy });
  assert.deepEqual(results.anytype.after, copy);
  // Another server keeps pi-mcp's own text.
  assert.ok(!JSON.stringify(results.http).includes("Anytype"), JSON.stringify(results.http));
  assert.equal(results.http.after.output[0].text, 'MCP server "docs" is not connected: closed');
});

test("mcp_tool_execute_names_its_call_end_to_end", async () => {
  // As the built-in builds it (index.ts `add`): the connection's fetch is the namer's, so `execute`'s `tools/call` is
  // sent with a signal that follows the calling tool's signal, and nothing else is.
  const server = mcpServer({ tools: [tool("echo"), tool("big"), tool("garbage")] });
  const namer = m.createCallNamingFetch(server.fetch);
  const { c } = connection(server, {}, namer.fetch);
  await c.connect();
  const reg = t => m.mcpTool({ server: "docs", tool: tool(t), name: `mcp__docs__${t}`, connection: c, namer, saveOutput: m.vfsOutputSaver(fakeEnv(), "docs") });
  const ctl = new AbortController();
  const { r } = await run(reg("echo"), { text: "named" }, ctl.signal);
  assert.deepEqual(r.output, [{ type: "text", text: "named" }]);
  const sent = server.requests.find(q => q.rpc?.method === "tools/call");
  assert.equal(sent.signal.aborted, false);
  ctl.abort();
  assert.equal(sent.signal.aborted, true, "the tools/call names the calling tool's signal");
  for (const q of server.requests.filter(q => q.rpc?.method !== "tools/call")) {
    assert.equal(q.signal?.aborted ?? false, false, `${q.rpc?.method ?? q.method} names no call`);
  }

  // Review Focus 4: an answer that is not JSON, and one past MAX_MESSAGE_BYTES, fail the call (Durable makes a thrown
  // error the call's error result) and leave the connection usable.
  await assert.rejects(run(reg("garbage"), {}));
  await assert.rejects(run(reg("big"), { bytes: m.MAX_MESSAGE_BYTES + 1024 }));
  const after = await run(reg("echo"), { text: "still" });
  assert.deepEqual(after.r.output, [{ type: "text", text: "still" }]);
  await c.close();
});

// --- The `mcp_servers` section (pi-coding-agent 1.8.0 `index.js` L77–128) --------------------------------------------

test("servers_section_matches_upstream", () => {
  const intro = "MCP servers whose tools are not declared to you. Load the tools of `tool_search` servers with `tool_search`.";
  assert.equal(m.renderServersSection([]), undefined);
  // Sorted by name; the description's first line, else the instructions'; no summary, no colon.
  assert.equal(
    m.renderServersSection([
      { name: "wiki", description: "", instructions: "Searches the wiki.\nMore." },
      { name: "docs", description: "Notes and docs\nsecond line" },
      { name: "bare", description: "" },
    ]),
    [intro, "- mcp__bare (tool_search)", "- mcp__docs (tool_search): Notes and docs", "- mcp__wiki (tool_search): Searches the wiki."].join("\n"),
  );
  // A long description is cut to 250 characters, ending in an ellipsis.
  const long = m.renderServersSection([{ name: "docs", description: "d".repeat(400) }]);
  assert.equal(long, `${intro}\n- mcp__docs (tool_search): ${"d".repeat(249)}…`);
  // Past the cap, descriptions shrink, then the last servers are counted in a closing line.
  const many = Array.from({ length: 200 }, (_, i) => ({ name: `server${String(i).padStart(3, "0")}`, description: "x".repeat(100) }));
  const capped = m.renderServersSection(many);
  assert.ok(capped.length <= m.MAX_SERVERS_SECTION_CHARS, `${capped.length}`);
  assert.match(capped.split("\n").at(-1), /^- … \d+ more servers; find their tools with api\(\)$/);
  assert.equal(capped.split("\n")[1], "- mcp__server000 (tool_search)");
});

// --- The wait of `tool_search` and `codemode`, and the background reconnect (decision 5; wait.ts) ------------------

/** Lets pending promise callbacks run (`setImmediate` is not faked). */
const flush = () => new Promise(resolve => setImmediate(resolve));

/** A server for the wait: `attempt` is counted and ends when `end` is called (never, unless it is). */
function waitTarget(state, over = {}) {
  const t = { state, lastAttempt: 0, lastWait: 0, attempts: 0, ...over };
  t.attempt = () => {
    t.attempts++;
    return new Promise((resolve, reject) => {
      t.end = resolve;
      t.fail = reject;
    });
  };
  return t;
}

/** Whether `p` has settled, after pending callbacks ran. */
async function isSettled(p) {
  let done = false;
  p.then(() => (done = true), () => (done = true));
  await flush();
  return done;
}

test("wait_is_capped_at_mcp_wait_ms", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  assert.equal(m.MCP_WAIT_MS, 10_000);
  const hung = waitTarget("failed");
  const wait = m.waitForServers([hung, waitTarget("connected")], undefined);
  assert.equal(hung.attempts, 1, "one more attempt");
  assert.equal(hung.lastWait, 1_000_000);
  t.mock.timers.tick(m.MCP_WAIT_MS - 1);
  assert.equal(await isSettled(wait), false, "still waiting just before the cap");
  t.mock.timers.tick(1);
  assert.equal(await isSettled(wait), true, "a server that hangs does not delay the call past MCP_WAIT_MS");
});

test("wait_ends_with_the_attempt_or_the_abort", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  const a = waitTarget("connecting");
  const b = waitTarget("failed");
  const both = m.waitForServers([a, b], undefined);
  a.end();
  assert.equal(await isSettled(both), false, "waits for every server");
  b.fail(new Error("down"));
  assert.equal(await isSettled(both), true, "a failed attempt ends the wait too");

  t.mock.timers.tick(m.MCP_RETRY_GAP_MS);
  const ctl = new AbortController();
  const aborted = m.waitForServers([waitTarget("failed")], ctl.signal);
  ctl.abort();
  assert.equal(await isSettled(aborted), true, "the call's abort ends the wait");
  // Nothing to wait for: no attempt, no wait.
  assert.equal(await isSettled(m.waitForServers([waitTarget("connected")], undefined)), true);
});

test("wait_is_throttled_per_server", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  const down = waitTarget("failed");
  const first = m.waitForServers([down], undefined);
  down.fail(new Error("down"));
  await first;
  assert.equal(down.attempts, 1);
  t.mock.timers.tick(m.MCP_RETRY_GAP_MS - 1);
  assert.equal(await isSettled(m.waitForServers([down], undefined)), true, "no wait inside the gap");
  assert.equal(down.attempts, 1, "no attempt inside the gap");
  // Another server is not throttled by the first.
  const other = waitTarget("failed");
  void m.waitForServers([down, other], undefined);
  assert.deepEqual([down.attempts, other.attempts], [1, 1]);
  t.mock.timers.tick(1);
  void m.waitForServers([down], undefined);
  assert.equal(down.attempts, 2, "waited for again once the gap passed");
  t.mock.timers.tick(m.MCP_WAIT_MS);
});

test("section_render_reconnects_long_failed_servers", t => {
  t.mock.timers.enable({ apis: ["Date"], now: 1_000_000 });
  const gap = m.MCP_RETRY_GAP_MS;
  const recent = waitTarget("failed", { lastAttempt: 1_000_000 - gap + 1 });
  const old = waitTarget("failed", { lastAttempt: 1_000_000 - gap });
  const connecting = waitTarget("connecting", { lastAttempt: 0 });
  const connected = waitTarget("connected", { lastAttempt: 0 });
  m.reconnectFailed([recent, old, connecting, connected]);
  assert.deepEqual([recent, old, connecting, connected].map(s => s.attempts), [0, 1, 0, 0]);
});

// --- Phase 5 Task 11: the `AuthProvider` of a signed-in server (design "After a 401") ---------------------------------

const SIGN_IN_TEXT =
  "MCP server docs needs the user to sign in. Ask them to open Settings → MCP servers → docs and tap Sign in.";

/** A fake host's `mcp_unauthorized`: answers `answers` in turn (then the last), recording each server asked. */
function fakeHost(...answers) {
  const asked = [];
  const ask = async server => {
    asked.push(server);
    return answers[Math.min(asked.length - 1, answers.length - 1)];
  };
  return { asked, ask };
}

/** A connection to `server` whose 401s ask `host`. */
function signedIn(server, host, over = {}) {
  const c = new m.McpConnection(entry({ auth: "oauth", headers: { authorization: "Bearer pidroid-secret:mcp-docs" }, ...over }), server.fetch, () => {}, host.ask);
  return c;
}

test("auth_provider_only_for_oauth", async () => {
  // Only an `auth: "oauth"` entry that is not Anytype's asks Rust about a 401 (the Anytype amendment).
  for (const [over, asks] of [
    [{ auth: "oauth" }, true],
    [{}, false],
    [{ auth: "oauth", kind: "anytype", sessionScoped: true }, false],
  ]) {
    const server = mcpServer();
    server.failures = [401];
    const host = fakeHost({ retry: true });
    const c = new m.McpConnection(entry(over), server.fetch, () => {}, host.ask);
    if (asks) {
      await c.connect();
      assert.equal(c.state, "connected");
      assert.deepEqual(host.asked, ["docs"], JSON.stringify(over));
    } else {
      await assert.rejects(c.connect());
      assert.deepEqual(host.asked, [], JSON.stringify(over));
      assert.equal(server.methods().filter(x => x === "initialize").length, 1, "no retry without the hook");
    }
    await c.close();
  }
  // Without an `unauthorized` function (no host), an `oauth` entry has none either.
  const server = mcpServer();
  server.failures = [401];
  const c = new m.McpConnection(entry({ auth: "oauth" }), server.fetch, () => {});
  await assert.rejects(c.connect(), /requires authentication/);
});

test("token_is_undefined", async () => {
  const host = fakeHost({ retry: true });
  assert.equal(await m.createAuthProvider("docs", host.ask).token(), undefined);
  // The entry's placeholder header goes out unchanged on every request, the retried one included.
  const server = mcpServer();
  server.failures = [401];
  const c = signedIn(server, host);
  await c.connect();
  await c.callTool("echo", { text: "hi" }, { signal: never() });
  assert.ok(server.requests.length >= 4);
  for (const r of server.requests) {
    assert.equal(r.headers.get("authorization"), "Bearer pidroid-secret:mcp-docs", r.rpc?.method ?? r.method);
  }
  await c.close();
});

test("retry_once_on_true", async () => {
  const server = mcpServer();
  const host = fakeHost({ retry: true });
  const c = signedIn(server, host);
  await c.connect();
  server.failures = [401];
  const before = server.requests.length;
  const r = await c.callTool("echo", { text: "hi" }, { signal: never() });
  assert.deepEqual(r.content, [{ type: "text", text: "hi" }]);
  const sent = server.requests.slice(before);
  assert.deepEqual(sent.map(x => x.rpc?.method), ["tools/call", "tools/call"], "the request, then its retry");
  assert.deepEqual(host.asked, ["docs"]);
  assert.deepEqual(server.calls, [["echo", { text: "hi" }]]);
  // Retried once only: a second 401 on the retry fails the call without asking again.
  server.failures = [401, 401];
  await assert.rejects(c.callTool("echo", { text: "again" }, { signal: never() }), /requires authentication/);
  assert.deepEqual(host.asked, ["docs", "docs"]);
  // A 403 `insufficient_scope` asks too; a plain 403 does not.
  server.failures = [403];
  await assert.rejects(c.callTool("echo", { text: "x" }, { signal: never() }));
  assert.equal(host.asked.length, 2);
  await c.close();
});

test("fails_with_text_on_false", async () => {
  // A tool call: the tool error is Rust's text, exactly.
  const server = mcpServer();
  const host = fakeHost({ retry: true }, { retry: false, text: SIGN_IN_TEXT });
  const c = signedIn(server, host);
  server.failures = [401];
  await c.connect();
  server.failures = [401];
  const reg = m.mcpTool({
    server: "docs",
    tool: tool("echo"),
    name: "mcp__docs__echo",
    connection: c,
    namer: m.createCallNamingFetch(server.fetch),
    saveOutput: m.vfsOutputSaver(fakeEnv(), "docs"),
  });
  const before = server.requests.length;
  const { r } = await run(reg, { text: "x" });
  assert.deepEqual(r, { output: [{ type: "text", text: SIGN_IN_TEXT }], details: { server: "docs", tool: "echo" }, isError: true });
  assert.equal(server.requests.length - before, 1, "not retried");
  assert.deepEqual(server.calls, []);
  // Rust drops the server before it answers (`mcpChanged`), closing the connection under the call: still the text.
  const s2 = mcpServer();
  const host2 = fakeHost({ retry: false, text: SIGN_IN_TEXT });
  const c2 = new m.McpConnection(entry({ auth: "oauth" }), s2.fetch, () => {}, async server => {
    await c2.close();
    return host2.ask(server);
  });
  await c2.connect();
  s2.failures = [401];
  await assert.rejects(c2.callTool("echo", { text: "x" }, { signal: never() }), e => e instanceof m.McpSignInNeededError && e.message === SIGN_IN_TEXT);

  // A connect: it fails with the text alone, which the status reports, and so does the tool error.
  const s3 = mcpServer();
  s3.status = 401;
  const c3 = signedIn(s3, fakeHost({ retry: false, text: SIGN_IN_TEXT }));
  await assert.rejects(c3.connect(), e => e instanceof m.McpNotConnectedError && e.message === SIGN_IN_TEXT);
  assert.equal(c3.state, "failed");
  assert.equal(c3.error, SIGN_IN_TEXT);
  const reg3 = m.mcpTool({
    server: "docs",
    tool: tool("echo"),
    name: "mcp__docs__echo",
    connection: c3,
    namer: m.createCallNamingFetch(s3.fetch),
    saveOutput: m.vfsOutputSaver(fakeEnv(), "docs"),
  });
  const { r: r3 } = await run(reg3, { text: "x" });
  assert.deepEqual(r3.output, [{ type: "text", text: SIGN_IN_TEXT }]);
  assert.equal(r3.isError, true);

  // `retry: false` without text: the request fails as it would without the hook.
  const s4 = mcpServer();
  s4.status = 401;
  const c4 = signedIn(s4, fakeHost({ retry: false }));
  await assert.rejects(c4.connect(), /failed to connect: MCP server requires authentication/);
});

test("bundle_has_no_oauth_code", async () => {
  // `npm run build`, then its modules.json (the modules with bytes in each output): pi-mcp's OAuth flow (and
  // `node:http`, its callback server's) stays out of the agent bundle, while the transport that takes the `AuthProvider`
  // is in. The build itself fails on the banned ones (checks.rs).
  const { execFileSync } = await import("node:child_process");
  execFileSync(process.execPath, ["build.mjs"], { stdio: "pipe" });
  const manifest = JSON.parse(fs.readFileSync("dist/agent/manifest.json", "utf8"));
  const sources = [manifest.entry, ...manifest.chunks].map(f => fs.readFileSync(`dist/agent/${f}`, "utf8"));
  const paths = Object.values(JSON.parse(fs.readFileSync("dist/agent/modules.json", "utf8"))).flatMap(o => Object.keys(o.modules));
  assert.deepEqual(paths.filter(p => p.includes("pi-mcp/dist/oauth/")), []);
  assert.ok(paths.some(p => p.endsWith("pi-mcp/dist/transports/streamable-http.js")));
  const imports = sources.flatMap(src => [...src.matchAll(/^import\b[^\n]*?\bfrom\s*"([^"]+)";$/gm)].map(m => m[1]));
  assert.ok(!imports.some(p => p === "node:http" || p === "http"), JSON.stringify(imports));
});

test("insufficient_scope_gets_text_even_when_dropped_first", async () => {
  // Task 11 review I1: egress marks a 403 `insufficient_scope` itself, so Rust's `mcpChanged` can close the connection
  // before the transport hands the 403 to `onUnauthorized`. The call still ends with Rust's text, asked once.
  const insufficient = () =>
    new Response(null, { status: 403, headers: { "www-authenticate": 'Bearer error="insufficient_scope", scope="mcp.write"' } });
  const toolError = async c => {
    const reg = m.mcpTool({
      server: "docs",
      tool: tool("echo"),
      name: "mcp__docs__echo",
      connection: c,
      namer: m.createCallNamingFetch(async () => new Response(null, { status: 500 })),
      saveOutput: m.vfsOutputSaver(fakeEnv(), "docs"),
    });
    return (await run(reg, { text: "x" })).r;
  };
  const expected = { output: [{ type: "text", text: SIGN_IN_TEXT }], details: { server: "docs", tool: "echo" }, isError: true };

  // The ordinary order: the 403 reaches `onUnauthorized`.
  const s1 = mcpServer();
  const h1 = fakeHost({ retry: false, text: SIGN_IN_TEXT });
  const c1 = new m.McpConnection(entry({ auth: "oauth" }), async (input, init) => {
    if (typeof init?.body === "string" && init.body.includes('"tools/call"')) return insufficient();
    return s1.fetch(input, init);
  }, () => {}, h1.ask);
  await c1.connect();
  assert.deepEqual(await toolError(c1), expected);
  assert.deepEqual(h1.asked, ["docs"]);

  // Dropped first: the connection closes while the 403 is on its way.
  const s2 = mcpServer();
  const h2 = fakeHost({ retry: false, text: SIGN_IN_TEXT });
  let c2;
  c2 = new m.McpConnection(entry({ auth: "oauth" }), async (input, init) => {
    if (typeof init?.body === "string" && init.body.includes('"tools/call"')) {
      await c2.close();
      return insufficient();
    }
    return s2.fetch(input, init);
  }, () => {}, h2.ask);
  await c2.connect();
  assert.deepEqual(await toolError(c2), expected);
  // Asked after the close (and again by the transport if the 403 still reaches it: Rust's answer is the same).
  assert.ok(h2.asked.length >= 1 && h2.asked.every(x => x === "docs"), JSON.stringify(h2.asked));

  // A server that is not signed in never asks, closed or not.
  const s3 = mcpServer();
  const h3 = fakeHost({ retry: false, text: SIGN_IN_TEXT });
  let c3;
  c3 = new m.McpConnection(entry(), async (input, init) => {
    if (typeof init?.body === "string" && init.body.includes('"tools/call"')) {
      await c3.close();
      return insufficient();
    }
    return s3.fetch(input, init);
  }, () => {}, h3.ask);
  await c3.connect();
  // pi-mcp's own close error, as before.
  await assert.rejects(toolError(c3), /MCP connection closed/);
  assert.deepEqual(h3.asked, []);
});

test("insufficient_scope_after_earlier_renewal_gets_text_when_dropped_first", async () => {
  // Task 11 re-review I1: an earlier ask on the same connection (a 401 that Rust renewed with `{retry: true}`) must not
  // stop a later 403 that loses the race from asking after the close.
  const s = mcpServer();
  const h = fakeHost({ retry: true }, { retry: false, text: SIGN_IN_TEXT });
  let calls = 0;
  let c;
  c = new m.McpConnection(entry({ auth: "oauth" }), async (input, init) => {
    if (typeof init?.body === "string" && init.body.includes('"tools/call"')) {
      calls++;
      // Call 1's first request: a 401 that Rust renews; its retry succeeds.
      if (calls === 1) return new Response(null, { status: 401, headers: { "www-authenticate": "Bearer" } });
      // Call 2: Rust drops the server before the 403 reaches the transport.
      if (calls === 3) {
        await c.close();
        return new Response(null, {
          status: 403,
          headers: { "www-authenticate": 'Bearer error="insufficient_scope", scope="mcp.write"' },
        });
      }
    }
    return s.fetch(input, init);
  }, () => {}, h.ask);
  await c.connect();
  const toolRun = () =>
    run(
      m.mcpTool({
        server: "docs",
        tool: tool("echo"),
        name: "mcp__docs__echo",
        connection: c,
        namer: m.createCallNamingFetch(async () => new Response(null, { status: 500 })),
        saveOutput: m.vfsOutputSaver(fakeEnv(), "docs"),
      }),
      { text: "x" },
    );
  const first = (await toolRun()).r;
  assert.notEqual(first.isError, true, JSON.stringify(first));
  assert.deepEqual(h.asked, ["docs"]);
  assert.deepEqual((await toolRun()).r, {
    output: [{ type: "text", text: SIGN_IN_TEXT }],
    details: { server: "docs", tool: "echo" },
    isError: true,
  });
  // Asked after the close at most once more (and again by the transport only if the 403 still reaches it).
  assert.ok(h.asked.length >= 2 && h.asked.length <= 3 && h.asked.every(x => x === "docs"), JSON.stringify(h.asked));
});


test("instructions_past_8_kib_are_marked_as_cut", () => {
  assert.equal(m.namespaceInstructions("Use docs."), "Use docs.");
  const whole = "i".repeat(8192);
  assert.equal(m.namespaceInstructions(whole), whole);
  // Cut between characters, never inside one.
  assert.equal(m.namespaceInstructions(`${"i".repeat(8191)}\u00e9 more`), `${"i".repeat(8191)}\n[instructions cut at 8 KiB]`);
});
