/**
 * Regression test for the "stale extension ctx" bug reported against web_fetch.
 *
 * Root cause: worker.ts used to call OPFSResourceLoader.loadExtensionsAsync()
 * exactly once at boot, before any session existed, and reused the cached
 * result (and its single shared pi-coding-agent ExtensionRuntime) for every
 * session for the life of the worker. AgentSession.dispose() — invoked on
 * every /clear, session switch, or fork — permanently marks that shared
 * ExtensionRuntime "stale" (ExtensionRunner.invalidate() in
 * @earendil-works/pi-coding-agent's dist/core/extensions/runner.js). Because
 * the runtime object was never rebuilt, the first session replacement in a
 * worker's lifetime broke every extension-registered tool that later calls a
 * pi.* action method (pi.sendMessage, pi.appendEntry, pi.exec, ...) from
 * inside its execute()/handler — e.g. todo.ts's emitChecklist() — with:
 * "This extension ctx is stale after session replacement or reload."
 *
 * The fix: call resourceLoader.loadExtensionsAsync(cwd) again inside the
 * session factory, so every session (initial and every later replacement)
 * gets its own fresh, non-poisoned ExtensionRuntime.
 *
 * This test uses the REAL OPFSResourceLoader and the REAL (unmocked)
 * @earendil-works/pi-coding-agent session-replacement machinery — a fake/mock
 * ExtensionRunner would not exercise the actual staleness bug at all.
 *
 * Filesystem: everything runs against a REAL OS temp directory. The OPFS-backed
 * `../src/stubs/node-fs` stub (unusable in Node) is mocked to delegate to real
 * `node:fs`, and pi-coding-agent's own session machinery does a real-disk
 * `existsSync(cwd)` check (session-cwd.ts's assertSessionCwdExists) — an
 * in-memory Map for the cwd is environment-fragile (it only works if Vite
 * happens to route pi-coding-agent's `node:fs` import through the aliased stub;
 * when the dep is externalized instead, that check hits real disk and a fake
 * cwd throws MissingSessionCwdError). A real temp dir works down both paths.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  createAgentSessionRuntime,
  createAgentSessionFromServices,
  SessionManager,
  ModelRuntime,
  SettingsManager,
  type ExtensionAPI,
  type CreateAgentSessionRuntimeFactory,
} from "@earendil-works/pi-coding-agent";
import { InMemoryCredentialStore } from "@earendil-works/pi-ai";

// vite.config.ts aliases `node:fs`/`fs`/`node:os`/`node:path`/`node:module`
// to OPFS-backed browser stubs for the whole app+test graph — so a plain
// `import fs from "node:fs"` here would be the stub, not real disk, and even
// `import("node:fs")` inside the mock factory routes to the stub. Node 24's
// `process.getBuiltinModule` returns the genuine builtin, bypassing the Vite
// resolver entirely — the only reliable way to touch real disk in this suite.
const realFs = process.getBuiltinModule("node:fs");
const realOs = process.getBuiltinModule("node:os");
const realPath = process.getBuiltinModule("node:path");

// The OPFS-backed node-fs stub is unusable in Node (no OPFS). Delegate every
// call to real node:fs so OPFSResourceLoader (existsSync/readFileSync/
// readdirSync) operates on the real temp dir. Whether pi-coding-agent's own
// `node:fs` import routes here (Vite alias) or to real node:fs directly, both
// end up on real disk — so this test is not sensitive to how the dep resolves.
vi.mock("../src/stubs/node-fs", () => {
  const real = process.getBuiltinModule("node:fs");
  // Both named and default exports: the stub ships a `default` object (some
  // consumers do `import fs from "node:fs"`), so the mock must too.
  return { ...real, default: real };
});

const { OPFSResourceLoader } = await import("../src/agent/opfs-resource-loader");

// A web_fetch-shaped tool: execute() never touches ctx/pi, matching
// src/extensions-default/web-fetch.ts.
function webFetchLikeFactory(pi: ExtensionAPI): void {
  pi.registerTool({
    name: "web_fetch_like",
    label: "web-fetch-like",
    description: "fake web fetch",
    parameters: { type: "object", properties: { url: { type: "string" } }, required: ["url"] },
    async execute(_toolCallId: string, params: { url: string }) {
      return { content: [{ type: "text" as const, text: `fetched ${params.url}` }], details: null };
    },
  } as never);
}

// A todo-shaped tool: captures the outer `pi` and calls pi.sendMessage() from
// inside execute(), matching src/extensions-default/todo.ts's emitChecklist().
function todoLikeFactory(pi: ExtensionAPI): void {
  pi.registerTool({
    name: "todo_like",
    label: "todo-like",
    description: "fake todo",
    parameters: { type: "object", properties: {} },
    async execute() {
      pi.sendMessage({ customType: "checklist", content: "hi", display: true });
      return { content: [{ type: "text" as const, text: "ok" }], details: null };
    },
  } as never);
}

async function callTool(session: unknown, name: string) {
  const tool = (session as { _toolRegistry: Map<string, { execute: (...args: unknown[]) => Promise<unknown> }> })
    ._toolRegistry.get(name);
  if (!tool) throw new Error(`tool ${name} not registered`);
  return tool.execute("call-1", { url: "https://example.com" }, undefined, () => {});
}

describe("worker extension registration survives session replacement", () => {
  let cwd: string;
  let agentDir: string;
  let sessionDir: string;

  beforeEach(() => {
    cwd = realFs.mkdtempSync(realPath.join(realOs.tmpdir(), "pidroid-ext-repro-"));
    agentDir = realPath.join(cwd, ".pi", "agent");
    sessionDir = realPath.join(agentDir, "sessions");
    realFs.mkdirSync(sessionDir, { recursive: true });
  });

  afterEach(() => {
    realFs.rmSync(cwd, { recursive: true, force: true });
  });

  /**
   * Builds real pi-coding-agent services + an AgentSessionRuntime, given a
   * factory. An explicit sessionDir keeps session JSONL inside the temp dir
   * (newSession/switch/fork all inherit it via getSessionDir()) rather than
   * littering the real ~/.pi/agent.
   */
  async function boot(factory: CreateAgentSessionRuntimeFactory) {
    return createAgentSessionRuntime(factory, {
      cwd,
      agentDir,
      sessionManager: SessionManager.create(cwd, sessionDir),
    });
  }

  it("reproduces the bug: a resourceLoader loaded ONCE and reused breaks pi.sendMessage-calling tools after a session replacement", async () => {
    const resourceLoader = new OPFSResourceLoader(undefined, undefined, [
      { name: "web-fetch-like", factory: webFetchLikeFactory as never, capabilities: ["register-tool"] },
      { name: "todo-like", factory: todoLikeFactory as never, capabilities: ["register-tool"] },
    ]);
    // The OLD (buggy) pattern: load once, outside the factory.
    await resourceLoader.loadExtensionsAsync(cwd);

    const settingsManager = SettingsManager.create(cwd, agentDir);
    const modelRuntime = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null });

    const factory: CreateAgentSessionRuntimeFactory = async ({ cwd, agentDir, sessionManager, sessionStartEvent }) => {
      const services = { cwd, agentDir, modelRuntime, settingsManager, resourceLoader, diagnostics: [] };
      const result = await createAgentSessionFromServices({ services, sessionManager, sessionStartEvent, noTools: "builtin" });
      return { ...result, services, diagnostics: services.diagnostics };
    };

    const runtime = await boot(factory);

    // Sanity: both tools work before any replacement.
    await expect(callTool(runtime.session, "web_fetch_like")).resolves.toBeTruthy();
    await expect(callTool(runtime.session, "todo_like")).resolves.toBeTruthy();

    // A session replacement — /clear (new chat), switching sessions, or a
    // fork all go through this same runtime.newSession()-style path.
    await runtime.newSession();

    // The ctx-free tool survives (this is why web_fetch itself looked "safe"
    // under a narrow read of its own source).
    await expect(callTool(runtime.session, "web_fetch_like")).resolves.toBeTruthy();

    // The pi.sendMessage-calling tool is now permanently broken.
    await expect(callTool(runtime.session, "todo_like")).rejects.toThrow(
      /stale after session replacement or reload/,
    );

    await runtime.dispose();
  });

  it("fix: reloading extensions inside the factory keeps pi.sendMessage-calling tools working after a session replacement", async () => {
    const resourceLoader = new OPFSResourceLoader(undefined, undefined, [
      { name: "web-fetch-like", factory: webFetchLikeFactory as never, capabilities: ["register-tool"] },
      { name: "todo-like", factory: todoLikeFactory as never, capabilities: ["register-tool"] },
    ]);

    const settingsManager = SettingsManager.create(cwd, agentDir);
    const modelRuntime = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null });

    // The FIXED pattern (matching worker.ts): load fresh inside the factory,
    // so every session (initial and every later replacement) gets its own
    // unpoisoned ExtensionRuntime.
    const factory: CreateAgentSessionRuntimeFactory = async ({ cwd, agentDir, sessionManager, sessionStartEvent }) => {
      await resourceLoader.loadExtensionsAsync(cwd);
      const services = { cwd, agentDir, modelRuntime, settingsManager, resourceLoader, diagnostics: [] };
      const result = await createAgentSessionFromServices({ services, sessionManager, sessionStartEvent, noTools: "builtin" });
      return { ...result, services, diagnostics: services.diagnostics };
    };

    const runtime = await boot(factory);

    await expect(callTool(runtime.session, "web_fetch_like")).resolves.toBeTruthy();
    await expect(callTool(runtime.session, "todo_like")).resolves.toBeTruthy();

    await runtime.newSession();

    await expect(callTool(runtime.session, "web_fetch_like")).resolves.toBeTruthy();
    await expect(callTool(runtime.session, "todo_like")).resolves.toBeTruthy();

    // A second replacement, to make sure the fix isn't a one-shot fluke.
    await runtime.newSession();
    await expect(callTool(runtime.session, "todo_like")).resolves.toBeTruthy();

    await runtime.dispose();
  });
});
