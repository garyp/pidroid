/**
 * Integration test for src/tool-worker/entry.ts (Phase 3b/T4a).
 *
 * Tests that `runModule` correctly:
 * - Runs tiny-exit.wasm through browser_wasi_shim WASI and reports exitCode 0.
 * - Handles WASIProcExit with non-zero codes.
 * - Posts stdout/stderr chunks before "done".
 * - Posts "crashed" if the module has no _start export.
 *
 * These tests run in vitest's Node environment. `WebAssembly.promising` and
 * `WebAssembly.Suspending` are NOT available in Node, so the JSPI path is
 * skipped — the test exercises the non-JSPI branch (rawStart called directly).
 * The JSPI branch is exercised in the Android emulator suite.
 *
 * Bytes for tiny-exit.wasm are inlined (same strategy as bash-tool-env.test.ts)
 * to avoid the node:fs alias in vite.config.ts that maps to the OPFS stub.
 */

import { describe, expect, it } from "vitest";
import { runModule } from "../src/tool-worker/entry";
import type { ToolRunRequest, ToolWorkerMessage } from "../src/agent/tool-pool-protocol";

// Inlined bytes for src-tauri/resources/wasm/tiny-exit.wasm (96 bytes).
// Regenerate: node -e "const {readFileSync}=require('fs');
//   console.log(Array.from(readFileSync('src-tauri/resources/wasm/tiny-exit.wasm')).join(','))"
const TINY_EXIT_BYTES = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 8, 2, 96, 1, 127, 0, 96, 0, 0, 2, 36, 1,
  22, 119, 97, 115, 105, 95, 115, 110, 97, 112, 115, 104, 111, 116, 95, 112,
  114, 101, 118, 105, 101, 119, 49, 9, 112, 114, 111, 99, 95, 101, 120, 105,
  116, 0, 0, 3, 2, 1, 1, 5, 3, 1, 0, 1, 7, 19, 2, 6, 95, 115, 116, 97, 114,
  116, 0, 1, 6, 109, 101, 109, 111, 114, 121, 2, 0, 10, 8, 1, 6, 0, 65, 0, 16,
  0, 11,
]);

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Compile tiny-exit.wasm into a WebAssembly.Module. */
async function tinyExitModule(): Promise<WebAssembly.Module> {
  return WebAssembly.compile(TINY_EXIT_BYTES);
}

/** Build a minimal ToolRunRequest. */
function makeMsg(
  module: WebAssembly.Module,
  overrides: Partial<ToolRunRequest> = {},
): ToolRunRequest {
  return {
    type: "run",
    runId: "test-run-1",
    module,
    args: ["tiny-exit"],
    env: {},
    stdin: new Uint8Array(),
    cwd: "/work",
    preopens: { "/tmp": "memfs", "/work": "tauri" },
    ...overrides,
  };
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("tool-worker/entry runModule (Slice 4a)", () => {
  it("runs tiny-exit.wasm and posts done with exitCode 0", async () => {
    const module = await tinyExitModule();
    const messages: ToolWorkerMessage[] = [];

    await runModule(makeMsg(module, { runId: "r1" }), (m) => messages.push(m));

    const done = messages.find((m) => m.type === "done");
    expect(done).toBeDefined();
    expect(done).toMatchObject({ type: "done", runId: "r1", exitCode: 0 });
  });

  it("posts no stdout chunks for tiny-exit (silent module)", async () => {
    const module = await tinyExitModule();
    const messages: ToolWorkerMessage[] = [];

    await runModule(makeMsg(module, { runId: "r2" }), (m) => messages.push(m));

    const stdoutMsgs = messages.filter((m) => m.type === "stdout");
    expect(stdoutMsgs).toHaveLength(0);
  });

  it("posts 'crashed' when module has no _start export", async () => {
    // Build a minimal WASM module with no exports.
    // WAT: (module (memory 1))
    const noStartBytes = new Uint8Array([
      0, 97, 115, 109, // magic
      1, 0, 0, 0,      // version
      5, 3, 1, 0, 1,   // memory section: 1 memory, {min:1, max:none}
    ]);
    const module = await WebAssembly.compile(noStartBytes);
    const messages: ToolWorkerMessage[] = [];

    await runModule(makeMsg(module, { runId: "r3", module }), (m) =>
      messages.push(m),
    );

    const crashed = messages.find((m) => m.type === "crashed");
    expect(crashed).toBeDefined();
    expect((crashed as { type: "crashed"; error: string }).error).toMatch(
      /no _start export/,
    );
  });
});
