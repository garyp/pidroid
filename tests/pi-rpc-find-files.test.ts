/**
 * Unit tests for the `find_files` RPC handler — the fs_bridge-backed replacement
 * for the composer's `@filename` autocomplete (previously `find . -name` over
 * the bash WASM shell). Covers the wire round-trip through PiRpcClient and the
 * handler's basename matching, sanitization, limit, and result-path shape.
 */
import { describe, expect, it, vi, beforeEach } from "vitest";
import { createPiRpcServer } from "../src/agent/pi-rpc-server";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { PiRpcClient } from "../src/pi-rpc/client";
import { invoke } from "@tauri-apps/api/core";

vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn().mockReturnValue(false),
  statSync: vi.fn(),
  unlinkSync: vi.fn(),
  readFileSync: vi.fn().mockReturnValue(new Uint8Array()),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  drainWriteBuffer: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

// A tiny in-memory tree the mocked fs_readdir walks. Keys are absolute dir
// paths; values are their entries. Root cwd is "/" (matches VIRTUAL_CWD).
const TREE: Record<string, Array<{ name: string; is_dir: boolean }>> = {
  "/": [
    { name: "src", is_dir: true },
    { name: "README.md", is_dir: false },
  ],
  "/src": [
    { name: "app.ts", is_dir: false },
    { name: "app.test.ts", is_dir: false },
    { name: "util", is_dir: true },
  ],
  "/src/util": [{ name: "strings.ts", is_dir: false }],
};

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: any) => {
    if (cmd === "fs_readdir") {
      const entries = TREE[args.path];
      if (!entries) throw new Error(`ENOENT: no such file or directory: ${args.path}`);
      return entries as any;
    }
    return undefined as any;
  });
});

function makeFakeRuntime() {
  const session = {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    messages: [],
    sessionManager: { getLeafId: vi.fn().mockReturnValue("entry-1"), getSessionDir: vi.fn() },
    subscribe: vi.fn().mockReturnValue(() => {}),
    getSessionStats: vi.fn().mockReturnValue({}),
    extensionRunner: { onError: vi.fn().mockReturnValue(() => {}), getRegisteredCommands: vi.fn().mockReturnValue([]) },
  } as any;
  return {
    session,
    cwd: "/",
    setRebindSession: vi.fn(),
    newSession: vi.fn().mockResolvedValue({ cancelled: false }),
    switchSession: vi.fn().mockResolvedValue({ cancelled: false }),
    fork: vi.fn().mockResolvedValue({ cancelled: false }),
  } as any;
}

function connect() {
  const { port1, port2 } = createInMemoryChannel();
  createPiRpcServer({ port: port2 as any, runtime: makeFakeRuntime() });
  return new PiRpcClient(port1 as any);
}

describe("find_files RPC handler", () => {
  it("matches the query against basenames and returns sandbox-relative paths", async () => {
    const client = connect();
    const { files } = await client.findFiles("app");
    // Both app.ts and app.test.ts contain "app"; paths are relative (no leading /).
    expect(files).toEqual(expect.arrayContaining(["src/app.ts", "src/app.test.ts"]));
    expect(files.every((f) => !f.startsWith("/"))).toBe(true);
  });

  it("honors maxResults", async () => {
    const client = connect();
    const { files } = await client.findFiles("app", 1);
    expect(files).toHaveLength(1);
  });

  it("returns empty for a query that sanitizes to nothing", async () => {
    const client = connect();
    const { files } = await client.findFiles("***");
    expect(files).toEqual([]);
  });

  it("finds deeply-nested matches", async () => {
    const client = connect();
    const { files } = await client.findFiles("strings");
    expect(files).toEqual(["src/util/strings.ts"]);
  });
});
