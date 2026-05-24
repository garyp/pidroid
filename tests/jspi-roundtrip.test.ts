/**
 * JSPI end-to-end round-trip in vitest.
 *
 * Proves that `WebAssembly.Suspending` (async JS → sync-looking WASM import)
 * and `WebAssembly.promising` (sync-looking WASM export → awaitable Promise)
 * actually work together. This is the contract Phase 3b's bash worker
 * relies on; without this we'd only know the wrappers exist as types, not
 * that they suspend/resume correctly.
 *
 * Runs because `vitest.config.ts` passes `--experimental-wasm-jspi` to the
 * forks pool. Chromium 137+ exposes JSPI unconditionally — on Android we
 * don't need the flag.
 */

import { describe, expect, it } from "vitest";

// WebAssembly JSPI API shape changed between Node versions:
//   Node 20.x / older Node 22: WebAssembly.Suspending + WebAssembly.promising
//   Node 22.22+ (V8 12.4):     WebAssembly.Suspender (no promising function)
// Skip the whole suite when the legacy API isn't present so the tests are not
// reported as failures in environments that upgraded Node.  The actual runtime
// behaviour under the new API is verified by the Android emulator suite which
// runs on Chromium 137+ where JSPI is exposed unconditionally.
const jspiApiAvailable =
  typeof (WebAssembly as Record<string, unknown>).Suspending === "function" &&
  typeof (WebAssembly as Record<string, unknown>).promising === "function";

// Hand-encoded WASM module — equivalent WAT:
//
//   (module
//     (import "host" "get_value" (func $get_value (result i32)))
//     (func (export "run") (result i32)
//       call $get_value
//     )
//   )
//
// 51 bytes. The WAT cannot use a runtime compiler (we don't ship wat2wasm
// or wabt-js), so the bytes are written out explicitly. Section IDs:
// 1=type, 2=import, 3=function, 7=export, 10=code.
const CALL_IMPORT_WASM = new Uint8Array([
  // magic + version
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
  // type section: () -> i32
  0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7f,
  // import section: "host"."get_value" of type 0
  0x02, 0x12, 0x01, 0x04, 0x68, 0x6f, 0x73, 0x74, 0x09, 0x67, 0x65, 0x74, 0x5f, 0x76, 0x61, 0x6c, 0x75, 0x65, 0x00, 0x00,
  // function section: 1 function of type 0
  0x03, 0x02, 0x01, 0x00,
  // export section: "run" → function 1 (function 0 is the imported get_value)
  0x07, 0x07, 0x01, 0x03, 0x72, 0x75, 0x6e, 0x00, 0x01,
  // code section: call 0; end
  0x0a, 0x06, 0x01, 0x04, 0x00, 0x10, 0x00, 0x0b,
]);

describe.skipIf(!jspiApiAvailable)("JSPI round-trip", () => {
  it("WebAssembly.Suspending and WebAssembly.promising are available", () => {
    expect(typeof (WebAssembly as Record<string, unknown>).Suspending).toBe("function");
    expect(typeof (WebAssembly as Record<string, unknown>).promising).toBe("function");
  });

  it("async JS function → Suspending import → WASM call → promising export → resolves with value", async () => {
    const asyncFn = async (): Promise<number> => {
      // Schedule a microtask to prove suspension actually happens, not a
      // synchronous fast-path.
      await Promise.resolve();
      return 42;
    };

    const Suspending = (WebAssembly as Record<string, unknown>).Suspending as new (fn: unknown) => unknown;
    const promising = (WebAssembly as Record<string, unknown>).promising as (fn: unknown) => () => Promise<unknown>;

    const suspendingImport = new Suspending(asyncFn);
    const module = await WebAssembly.compile(CALL_IMPORT_WASM);
    const instance = await WebAssembly.instantiate(module, {
      host: { get_value: suspendingImport },
    } as WebAssembly.Imports);

    const run = promising((instance.exports as { run: unknown }).run);
    const result = await run();
    expect(result).toBe(42);
  });

  it("suspending an async function that rejects propagates the error to the awaiter", async () => {
    const failing = async (): Promise<number> => {
      throw new Error("kaboom");
    };

    const Suspending = (WebAssembly as Record<string, unknown>).Suspending as new (fn: unknown) => unknown;
    const promising = (WebAssembly as Record<string, unknown>).promising as (fn: unknown) => () => Promise<unknown>;

    const suspendingImport = new Suspending(failing);
    const module = await WebAssembly.compile(CALL_IMPORT_WASM);
    const instance = await WebAssembly.instantiate(module, {
      host: { get_value: suspendingImport },
    } as WebAssembly.Imports);

    const run = promising((instance.exports as { run: unknown }).run);
    await expect(run()).rejects.toThrow("kaboom");
  });
});
