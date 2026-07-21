/**
 * Confirms the REAL web_fetch tool (the actual factory + net-host-api wiring
 * from src/extensions-default/web-fetch.ts and src/agent/js-engine/net-host-api.ts,
 * not a stand-in) keeps working across a real pi-coding-agent session
 * replacement (runtime.newSession()) — even under the OLD, pre-fix pattern of
 * loading extensions once outside the session factory.
 *
 * This complements tests/worker-extension-session-replacement.test.ts (which
 * proves the general "stale extension ctx" mechanism and the fix for it,
 * using lightweight tool stand-ins): web_fetch's execute() never touches
 * ctx/pi, so it was never vulnerable to that mechanism on its own. If this
 * test ever starts failing, something added a ctx/pi dependency to web_fetch
 * that would make it as fragile as e.g. todo.ts's pi.sendMessage usage.
 */
import { describe, it, expect, vi } from "vitest";
import path from "node:path";
import {
  createAgentSessionRuntime,
  createAgentSessionFromServices,
  SessionManager,
  AuthStorage,
  ModelRegistry,
  SettingsManager,
  type CreateAgentSessionRuntimeFactory,
} from "@earendil-works/pi-coding-agent";

const memFs = new Map<string, string>();
const memDirs = new Set<string>(["/"]);
function memMkdir(dir: string): void {
  const parts = dir.replace(/^\/+/, "").split("/").filter(Boolean);
  let cur = "";
  for (const part of parts) { cur += "/" + part; memDirs.add(cur); }
}
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn((p: string) => memFs.has(p) || memDirs.has(p)),
  readFileSync: vi.fn((p: string) => {
    const c = memFs.get(p);
    if (c === undefined) throw new Error(`ENOENT: '${p}'`);
    return c;
  }),
  writeFileSync: vi.fn((p: string, c: string) => { memMkdir(path.dirname(p)); memFs.set(p, c); }),
  appendFileSync: vi.fn((p: string, c: string) => { memMkdir(path.dirname(p)); memFs.set(p, (memFs.get(p) ?? "") + c); }),
  mkdirSync: vi.fn((p: string) => memMkdir(p)),
  readdirSync: vi.fn(() => []),
  statSync: vi.fn((p: string) => {
    if (memDirs.has(p)) return { size: 0, isDirectory: () => true, isFile: () => false };
    const c = memFs.get(p);
    if (c === undefined) throw new Error(`ENOENT: '${p}'`);
    return { size: c.length, isDirectory: () => false, isFile: () => true };
  }),
  unlinkSync: vi.fn(),
  rmSync: vi.fn(),
  realpathSync: vi.fn((p: string) => p),
}));

const { OPFSResourceLoader } = await import("../src/agent/opfs-resource-loader");
const { webFetchFactory } = await import("../src/extensions-default/web-fetch");
const { createNetHostApi } = await import("../src/agent/js-engine/net-host-api");
const { withApproval } = await import("../src/agent/pi-rpc-server");
const { encodeBinaryEnvelope } = await import("../src/lib/binary-envelope");

const cwd = "/project";
const agentDir = "/project/.pi/agent";

describe("real web_fetch tool across a real session replacement", () => {
  memMkdir(agentDir);

  // Exactly like worker.ts's wiring: fetchBuffered -> withApproval(rawOpen) -> invoke.
  // A real, successful net_fetch_open/net_fetch_read round trip, so any
  // failure can only come from the real ctx/pi machinery, not a mock error.
  const invoke = vi.fn(async (cmd: string) => {
    if (cmd === "net_fetch_open") {
      const meta = { status: 200, statusText: "OK", url: "https://example.com", headers: [], streamId: 1, responseType: "basic" };
      return encodeBinaryEnvelope(meta, new Uint8Array(0));
    }
    if (cmd === "net_fetch_read") {
      return encodeBinaryEnvelope({ done: true }, new TextEncoder().encode("hello"));
    }
    throw new Error(`unexpected invoke: ${cmd}`);
  });
  const requestUI = vi.fn(async () => ({ token: "t", lifetime: "once" as const }));
  const netHostApi = createNetHostApi({ invoke: invoke as never, requestUI, withApproval });

  async function boot() {
    const resourceLoader = new OPFSResourceLoader(undefined, undefined, [
      { name: "web-fetch", factory: webFetchFactory({ netFetch: netHostApi.fetchBuffered }) as never },
    ]);
    // Deliberately the OLD (pre-fix) pattern: load once, outside the factory.
    await resourceLoader.loadExtensionsAsync(cwd);
    const authStorage = AuthStorage.create(path.join(agentDir, "auth.json"));
    const settingsManager = SettingsManager.create(cwd, agentDir);
    const modelRegistry = ModelRegistry.create(authStorage, path.join(agentDir, "models.json"));
    const factory: CreateAgentSessionRuntimeFactory = async ({ cwd, agentDir, sessionManager, sessionStartEvent }) => {
      const services = { cwd, agentDir, authStorage, settingsManager, modelRegistry, resourceLoader, diagnostics: [] };
      const result = await createAgentSessionFromServices({ services, sessionManager, sessionStartEvent, noTools: "builtin" });
      return { ...result, services, diagnostics: services.diagnostics };
    };
    return createAgentSessionRuntime(factory, { cwd, agentDir, sessionManager: SessionManager.create(cwd) });
  }

  async function callWebFetch(session: unknown): Promise<string> {
    const tool = (session as { _toolRegistry: Map<string, { execute: (...a: unknown[]) => Promise<{ content: Array<{ text: string }> }> }> })
      ._toolRegistry.get("web_fetch")!;
    const result = await tool.execute("call-1", { url: "https://example.com" }, undefined, () => {});
    return result.content[0]!.text;
  }

  it("returns a normal fetch result — not a stale-ctx error — after runtime.newSession()", async () => {
    const runtime = await boot();
    await runtime.newSession();

    const text = await callWebFetch(runtime.session);

    expect(text).toContain("200 OK");
    expect(text).toContain("hello");
    expect(text).not.toMatch(/stale/i);
  });
});
