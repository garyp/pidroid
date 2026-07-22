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
 *
 * Filesystem: runs against a REAL OS temp directory — see the header of
 * tests/worker-extension-session-replacement.test.ts for why a real dir (not
 * an in-memory Map) is required for pi-coding-agent's real-disk cwd check.
 */
import { afterEach, beforeEach, describe, it, expect, vi } from "vitest";
import {
  createAgentSessionRuntime,
  createAgentSessionFromServices,
  SessionManager,
  ModelRuntime,
  SettingsManager,
  type CreateAgentSessionRuntimeFactory,
} from "@earendil-works/pi-coding-agent";
import { InMemoryCredentialStore } from "@earendil-works/pi-ai";

// vite.config.ts aliases node:fs/os/path to OPFS-backed browser stubs for the
// whole graph; Node 24's process.getBuiltinModule bypasses that to touch real
// disk. See tests/worker-extension-session-replacement.test.ts for the full
// rationale (a fake in-memory cwd is environment-fragile against
// pi-coding-agent's real-disk session-cwd check).
const realFs = process.getBuiltinModule("node:fs");
const realOs = process.getBuiltinModule("node:os");
const realPath = process.getBuiltinModule("node:path");

// The OPFS-backed node-fs stub is unusable in Node; delegate to real node:fs so
// OPFSResourceLoader and pi-coding-agent operate on the real temp dir.
vi.mock("../src/stubs/node-fs", () => {
  const real = process.getBuiltinModule("node:fs");
  return { ...real, default: real };
});

const { OPFSResourceLoader } = await import("../src/agent/opfs-resource-loader");
const { webFetchFactory } = await import("../src/extensions-default/web-fetch");
const { createNetHostApi } = await import("../src/agent/js-engine/net-host-api");
const { withApproval } = await import("../src/agent/pi-rpc-server");
const { encodeBinaryEnvelope } = await import("../src/lib/binary-envelope");

describe("real web_fetch tool across a real session replacement", () => {
  let cwd: string;
  let agentDir: string;
  let sessionDir: string;

  beforeEach(() => {
    cwd = realFs.mkdtempSync(realPath.join(realOs.tmpdir(), "pidroid-webfetch-repro-"));
    agentDir = realPath.join(cwd, ".pi", "agent");
    sessionDir = realPath.join(agentDir, "sessions");
    realFs.mkdirSync(sessionDir, { recursive: true });
  });

  afterEach(() => {
    realFs.rmSync(cwd, { recursive: true, force: true });
  });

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
    // web-fetch now calls pi.fetch (present only when the `network`
    // capability is granted — see wrapPiForExtension), so netFetch is wired
    // through extensionDeps here rather than as a webFetchFactory dep.
    const extensionDeps = { getHistory: () => [], registerCompactableType: () => {}, netFetch: netHostApi.fetchBuffered };
    const resourceLoader = new OPFSResourceLoader(undefined, extensionDeps, [
      { name: "web-fetch", factory: webFetchFactory() as never, capabilities: ["register-tool", "network"] },
    ]);
    // Deliberately the OLD (pre-fix) pattern: load once, outside the factory.
    await resourceLoader.loadExtensionsAsync(cwd);
    const settingsManager = SettingsManager.create(cwd, agentDir);
    const modelRuntime = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null });
    const factory: CreateAgentSessionRuntimeFactory = async ({ cwd, agentDir, sessionManager, sessionStartEvent }) => {
      const services = { cwd, agentDir, modelRuntime, settingsManager, resourceLoader, diagnostics: [] };
      const result = await createAgentSessionFromServices({ services, sessionManager, sessionStartEvent, noTools: "builtin" });
      return { ...result, services, diagnostics: services.diagnostics };
    };
    return createAgentSessionRuntime(factory, { cwd, agentDir, sessionManager: SessionManager.create(cwd, sessionDir) });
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

    await runtime.dispose();
  });
});
