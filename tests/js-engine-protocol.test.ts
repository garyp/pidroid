import { describe, expect, it } from "vitest";
import {
  parseJsEngineWireMessage,
  type JsRunMessage,
  type JsResultMessage,
  type JsHostCallMessage,
  type JsHostResultMessage,
  type JsAbortMessage,
} from "../src/agent/js-engine/types";

// SC8 — the four engine-worker protocol messages (js_run/js_result/
// js_host_call/js_host_result) plus js_abort must have shape tests: a
// round-trip through structuredClone (proves the shape is transferable over
// a real MessagePort, not just JSON-serializable) and rejection of unknown
// `kind`s by the parser helper.

describe("js-engine wire protocol", () => {
  it("round-trips js_run through structuredClone and the parser", () => {
    const msg: JsRunMessage = { kind: "js_run", id: 1, code: "1 + 1", timeout: 60_000 };
    const cloned = structuredClone(msg);
    expect(parseJsEngineWireMessage(cloned)).toEqual(msg);
  });

  it("round-trips js_result (success) through structuredClone and the parser", () => {
    const msg: JsResultMessage = { kind: "js_result", id: 2, output: "hello\n" };
    const cloned = structuredClone(msg);
    expect(parseJsEngineWireMessage(cloned)).toEqual(msg);
  });

  it("round-trips js_result (error) through structuredClone and the parser", () => {
    const msg: JsResultMessage = { kind: "js_result", id: 3, output: "", error: "boom" };
    const cloned = structuredClone(msg);
    expect(parseJsEngineWireMessage(cloned)).toEqual(msg);
  });

  it("round-trips js_host_call through structuredClone and the parser", () => {
    const msg: JsHostCallMessage = {
      kind: "js_host_call",
      id: 4,
      method: "readFile",
      args: ["/work/foo.ts"],
    };
    const cloned = structuredClone(msg);
    expect(parseJsEngineWireMessage(cloned)).toEqual(msg);
  });

  it("round-trips js_host_result through structuredClone and the parser", () => {
    const success: JsHostResultMessage = { kind: "js_host_result", id: 5, value: "file contents" };
    const failure: JsHostResultMessage = { kind: "js_host_result", id: 6, error: "NeedsApproval: write to /ext" };
    expect(parseJsEngineWireMessage(structuredClone(success))).toEqual(success);
    expect(parseJsEngineWireMessage(structuredClone(failure))).toEqual(failure);
  });

  it("round-trips js_abort through structuredClone and the parser", () => {
    const msg: JsAbortMessage = { kind: "js_abort", id: 7 };
    const cloned = structuredClone(msg);
    expect(parseJsEngineWireMessage(cloned)).toEqual(msg);
  });

  it("rejects unknown kinds", () => {
    expect(parseJsEngineWireMessage({ kind: "js_bogus", id: 1 })).toBeUndefined();
    expect(parseJsEngineWireMessage({ kind: "invoke", id: 1 })).toBeUndefined(); // __tauri proxy kind
  });

  it("rejects non-objects and objects without a kind", () => {
    expect(parseJsEngineWireMessage(null)).toBeUndefined();
    expect(parseJsEngineWireMessage(undefined)).toBeUndefined();
    expect(parseJsEngineWireMessage("js_run")).toBeUndefined();
    expect(parseJsEngineWireMessage(42)).toBeUndefined();
    expect(parseJsEngineWireMessage({})).toBeUndefined();
    expect(parseJsEngineWireMessage({ id: 1 })).toBeUndefined();
  });
});
