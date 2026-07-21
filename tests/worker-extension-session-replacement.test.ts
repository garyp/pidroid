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
 * `node:fs`/`fs` are aliased project-wide to an OPFS-backed stub (see
 * vite.config.ts), which pi-coding-agent's own AuthStorage/SettingsManager/
 * SessionManager also go through — so this in-memory Map stands in for disk
 * for everything in this test, not just OPFSResourceLoader.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import path from "node:path";
import {
  createAgentSessionRuntime,
  createAgentSessionFromServices,
  SessionManager,
  AuthStorage,
  ModelRegistry,
  SettingsManager,
  type ExtensionAPI,
  type CreateAgentSessionRuntimeFactory,
} from "@earendil-works/pi-coding-agent";

// ---------------------------------------------------------------------------
// In-memory filesystem — stands in for node:fs/OPFS for this whole test
// (pi-coding-agent's AuthStorage/SettingsManager/SessionManager and
// OPFSResourceLoader all go through the aliased ../src/stubs/node-fs module).
// ---------------------------------------------------------------------------
const memFs = new Map<string, string>();
const memDirs = new Set<string>(["/"]);

function memMkdir(dir: string): void {
  const parts = dir.replace(/^\/+/, "").split("/").filter(Boolean);
  let cur = "";
  for (const part of parts) {
    cur += "/" + part;
    memDirs.add(cur);
  }
}

vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn((p: string) => memFs.has(p) || memDirs.has(p)),
  readFileSync: vi.fn((p: string) => {
    const content = memFs.get(p);
    if (content === undefined) throw new Error(`ENOENT: no such file or directory, open '${p}'`);
    return content;
  }),
  writeFileSync: vi.fn((p: string, content: string) => {
    memMkdir(path.dirname(p));
    memFs.set(p, content);
  }),
  appendFileSync: vi.fn((p: string, content: string) => {
    memMkdir(path.dirname(p));
    memFs.set(p, (memFs.get(p) ?? "") + content);
  }),
  mkdirSync: vi.fn((p: string) => memMkdir(p)),
  readdirSync: vi.fn((p: string) => {
    if (!memDirs.has(p) && !memFs.has(p)) throw new Error(`ENOENT: no such file or directory, scandir '${p}'`);
    const prefix = p.endsWith("/") ? p : `${p}/`;
    const children = new Set<string>();
    for (const key of [...memFs.keys(), ...memDirs]) {
      if (key.startsWith(prefix) && key !== p) {
        children.add(key.slice(prefix.length).split("/")[0]!);
      }
    }
    return Array.from(children);
  }),
  statSync: vi.fn((p: string) => {
    if (memDirs.has(p)) return { size: 0, isDirectory: () => true, isFile: () => false };
    const content = memFs.get(p);
    if (content === undefined) throw new Error(`ENOENT: no such file or directory, stat '${p}'`);
    return { size: content.length, isDirectory: () => false, isFile: () => true };
  }),
  unlinkSync: vi.fn((p: string) => { memFs.delete(p); }),
  rmSync: vi.fn((p: string) => { memFs.delete(p); }),
  realpathSync: vi.fn((p: string) => p),
}));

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

const cwd = "/project";
const agentDir = "/project/.pi/agent";

describe("worker extension registration survives session replacement", () => {
  beforeEach(() => {
    memFs.clear();
    memDirs.clear();
    memDirs.add("/");
    memMkdir(agentDir);
  });

  /** Builds real pi-coding-agent services + an AgentSessionRuntime, given a factory. */
  async function boot(factory: CreateAgentSessionRuntimeFactory) {
    return createAgentSessionRuntime(factory, {
      cwd,
      agentDir,
      sessionManager: SessionManager.create(cwd),
    });
  }

  it("reproduces the bug: a resourceLoader loaded ONCE and reused breaks pi.sendMessage-calling tools after a session replacement", async () => {
    const resourceLoader = new OPFSResourceLoader(undefined, undefined, [
      { name: "web-fetch-like", factory: webFetchLikeFactory as never },
      { name: "todo-like", factory: todoLikeFactory as never },
    ]);
    // The OLD (buggy) pattern: load once, outside the factory.
    await resourceLoader.loadExtensionsAsync(cwd);

    const authStorage = AuthStorage.create(path.join(agentDir, "auth.json"));
    const settingsManager = SettingsManager.create(cwd, agentDir);
    const modelRegistry = ModelRegistry.create(authStorage, path.join(agentDir, "models.json"));

    const factory: CreateAgentSessionRuntimeFactory = async ({ cwd, agentDir, sessionManager, sessionStartEvent }) => {
      const services = { cwd, agentDir, authStorage, settingsManager, modelRegistry, resourceLoader, diagnostics: [] };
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
      { name: "web-fetch-like", factory: webFetchLikeFactory as never },
      { name: "todo-like", factory: todoLikeFactory as never },
    ]);

    const authStorage = AuthStorage.create(path.join(agentDir, "auth.json"));
    const settingsManager = SettingsManager.create(cwd, agentDir);
    const modelRegistry = ModelRegistry.create(authStorage, path.join(agentDir, "models.json"));

    // The FIXED pattern (matching worker.ts): load fresh inside the factory,
    // so every session (initial and every later replacement) gets its own
    // unpoisoned ExtensionRuntime.
    const factory: CreateAgentSessionRuntimeFactory = async ({ cwd, agentDir, sessionManager, sessionStartEvent }) => {
      await resourceLoader.loadExtensionsAsync(cwd);
      const services = { cwd, agentDir, authStorage, settingsManager, modelRegistry, resourceLoader, diagnostics: [] };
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
