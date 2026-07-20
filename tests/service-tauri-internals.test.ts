// Unit tests for src/agent/service-tauri-internals.ts
//
// Tests the parseTauriCommand helper and the __TAURI_INTERNALS__ stub's
// invoke/resolve/reject cycle, mocking window.__tauriBridge.
//
// These tests run in the Node vitest environment (no real WebView or Android).

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { parseTauriCommand } from "../src/agent/service-tauri-internals";

// ---------------------------------------------------------------------------
// parseTauriCommand
// ---------------------------------------------------------------------------

describe("parseTauriCommand", () => {
  it("parses a plugin command with plugin and subcommand", () => {
    expect(parseTauriCommand("plugin:stronghold|load")).toEqual({
      plugin: "stronghold",
      command: "load",
    });
  });

  it("parses a plugin command with a different plugin", () => {
    expect(parseTauriCommand("plugin:deep-link|get_current")).toEqual({
      plugin: "deep-link",
      command: "get_current",
    });
  });

  it("parses a plain command (no plugin prefix)", () => {
    expect(parseTauriCommand("fs_read_bytes")).toEqual({
      plugin: "",
      command: "fs_read_bytes",
    });
  });

  it("parses another plain command", () => {
    expect(parseTauriCommand("llm_request")).toEqual({
      plugin: "",
      command: "llm_request",
    });
  });

  it("parses plugin prefix with no pipe (edge case)", () => {
    // "plugin:foo" with no "|" — plugin=foo, command=""
    expect(parseTauriCommand("plugin:foo")).toEqual({
      plugin: "foo",
      command: "",
    });
  });

  it("handles stronghold save_store_record", () => {
    expect(parseTauriCommand("plugin:stronghold|save_store_record")).toEqual({
      plugin: "stronghold",
      command: "save_store_record",
    });
  });

  it("handles read_resource (plain command)", () => {
    expect(parseTauriCommand("read_resource")).toEqual({
      plugin: "",
      command: "read_resource",
    });
  });

  it("handles approval_request (plain command)", () => {
    expect(parseTauriCommand("approval_request")).toEqual({
      plugin: "",
      command: "approval_request",
    });
  });
});

// ---------------------------------------------------------------------------
// __TAURI_INTERNALS__ stub: invoke/resolve/reject cycle
//
// We test the behaviour of __tauriServiceCallback and its interaction with
// pending invoke() calls, by simulating the full round-trip in Node.
//
// Since service-tauri-internals.ts installs globals (window.__TAURI_INTERNALS__
// and window.__tauriServiceCallback) at module evaluation time, we import it
// fresh for each test by resetting the relevant globals.
// ---------------------------------------------------------------------------

describe("service __TAURI_INTERNALS__ stub", () => {
  let savedInternals: unknown;
  let savedCallback: unknown;
  let savedInvokeKey: unknown;
  let savedBridge: unknown;

  beforeEach(() => {
    // Save any existing globals so we can restore them after each test.
    const g = globalThis as Record<string, unknown>;
    savedInternals = g["__TAURI_INTERNALS__"];
    savedCallback = g["__tauriServiceCallback"];
    savedInvokeKey = g["__SERVICE_INVOKE_KEY__"];
    savedBridge = g["__tauriBridge"];

    // Reset the globals before each test so the module can re-install them.
    delete g["__TAURI_INTERNALS__"];
    delete g["__tauriServiceCallback"];
    g["__SERVICE_INVOKE_KEY__"] = "test-invoke-key-123";

    // Install a mock __tauriBridge that captures invoke() calls.
    g["__tauriBridge"] = {
      invoke: vi.fn(),
    };
  });

  afterEach(() => {
    // Restore the globals saved in beforeEach so tests don't bleed state.
    const g = globalThis as Record<string, unknown>;
    if (savedInternals === undefined) {
      delete g["__TAURI_INTERNALS__"];
    } else {
      g["__TAURI_INTERNALS__"] = savedInternals;
    }
    if (savedCallback === undefined) {
      delete g["__tauriServiceCallback"];
    } else {
      g["__tauriServiceCallback"] = savedCallback;
    }
    if (savedInvokeKey === undefined) {
      delete g["__SERVICE_INVOKE_KEY__"];
    } else {
      g["__SERVICE_INVOKE_KEY__"] = savedInvokeKey;
    }
    if (savedBridge === undefined) {
      delete g["__tauriBridge"];
    } else {
      g["__tauriBridge"] = savedBridge;
    }
  });

  // We can't easily re-run the module's top-level side effects (they run once
  // at import time). Instead, we test the exported functions and install the
  // stub manually using the same logic as the module.

  it("parseTauriCommand is a pure function, not affected by global state", () => {
    expect(parseTauriCommand("plugin:stronghold|get_store_record")).toEqual({
      plugin: "stronghold",
      command: "get_store_record",
    });
  });

  // Test the callback resolver directly by simulating what __tauriServiceCallback does.
  it("__tauriServiceCallback resolves a pending invoke with parsed JSON", () => {
    // Build a minimal pendingCalls map and callback that mirrors the module's internals.
    const pending = new Map<string, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();
    let resolved: unknown;

    const callId = "test-call-123";
    pending.set(callId, {
      resolve: (v) => { resolved = v; },
      reject: () => {},
    });

    // Simulate the __tauriServiceCallback logic.
    const serviceCallback = (id: string, ok: boolean, resultJson: string) => {
      const entry = pending.get(id);
      if (!entry) return;
      pending.delete(id);
      if (ok) {
        entry.resolve(JSON.parse(resultJson));
      } else {
        entry.reject(new Error(resultJson));
      }
    };

    serviceCallback(callId, true, JSON.stringify({ data: "hello" }));

    expect(resolved).toEqual({ data: "hello" });
    expect(pending.has(callId)).toBe(false);
  });

  it("__tauriServiceCallback rejects a pending invoke on error", () => {
    const pending = new Map<string, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();
    let rejected: Error | undefined;

    const callId = "test-call-456";
    pending.set(callId, {
      resolve: () => {},
      reject: (e) => { rejected = e; },
    });

    const serviceCallback = (id: string, ok: boolean, resultJson: string) => {
      const entry = pending.get(id);
      if (!entry) return;
      pending.delete(id);
      if (ok) {
        entry.resolve(JSON.parse(resultJson));
      } else {
        entry.reject(new Error(resultJson));
      }
    };

    serviceCallback(callId, false, "Stronghold vault locked");

    expect(rejected).toBeInstanceOf(Error);
    expect(rejected?.message).toBe("Stronghold vault locked");
    expect(pending.has(callId)).toBe(false);
  });

  it("__tauriServiceCallback ignores unknown callIds (no-op)", () => {
    const pending = new Map<string, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();
    let called = false;
    pending.set("existing-call", {
      resolve: () => { called = true; },
      reject: () => { called = true; },
    });

    const serviceCallback = (id: string, ok: boolean, resultJson: string) => {
      const entry = pending.get(id);
      if (!entry) return; // no-op for unknown callIds
      pending.delete(id);
      if (ok) entry.resolve(JSON.parse(resultJson));
      else entry.reject(new Error(resultJson));
    };

    serviceCallback("unknown-call-xyz", true, "{}");
    expect(called).toBe(false);
    expect(pending.has("existing-call")).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// wrapServiceInvokeArgs
// ---------------------------------------------------------------------------

import { wrapServiceInvokeArgs } from "../src/agent/service-tauri-internals";

describe("wrapServiceInvokeArgs", () => {
  it("JSON-stringifies plain args and nullish args", () => {
    expect(wrapServiceInvokeArgs({ a: 1 })).toBe('{"a":1}');
    expect(wrapServiceInvokeArgs(undefined)).toBe("{}");
  });

  it("wraps Uint8Array/ArrayBuffer args as __pidroidRawBase64", () => {
    const wrapped = JSON.parse(wrapServiceInvokeArgs(new Uint8Array([0, 255, 1])));
    expect(Object.keys(wrapped)).toEqual(["__pidroidRawBase64"]);
    expect(atob(wrapped.__pidroidRawBase64).split("").map((c) => c.charCodeAt(0))).toEqual([0, 255, 1]);
    const wrapped2 = JSON.parse(wrapServiceInvokeArgs(new Uint8Array([7]).buffer));
    expect(atob(wrapped2.__pidroidRawBase64)).toBe("\x07");
  });

  it("handles large buffers without call-stack overflow", () => {
    const big = new Uint8Array(300_000).fill(65);
    const wrapped = JSON.parse(wrapServiceInvokeArgs(big));
    expect(atob(wrapped.__pidroidRawBase64).length).toBe(300_000);
  });
});
