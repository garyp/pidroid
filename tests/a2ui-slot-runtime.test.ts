import { describe, it, expect, vi } from "vitest";
import { SlotRuntime, surfaceIdForSlot } from "../src/agent/widgets/slot-runtime";
import type { SurfaceSlot } from "../src/pi-rpc/types";

function makeRuntime() {
  const emitOp = vi.fn();
  const emitClaim = vi.fn();
  const emitRelease = vi.fn();
  const rt = new SlotRuntime(emitOp, emitClaim, emitRelease);
  return { rt, emitOp, emitClaim, emitRelease };
}

describe("surfaceIdForSlot", () => {
  it("formats as slot:<slot>:<key>", () => {
    expect(surfaceIdForSlot("above-chat", "demo")).toBe("slot:above-chat:demo");
    expect(surfaceIdForSlot("overlay", "abc-123")).toBe("slot:overlay:abc-123");
  });
});

describe("SlotRuntime.setSlot", () => {
  it("calls factory, emits claim with correct surfaceId", () => {
    const { rt, emitClaim, emitRelease } = makeRuntime();
    const factory = vi.fn(() => ({}));
    rt.setSlot("above-chat" as SurfaceSlot, "demo", factory);
    expect(factory).toHaveBeenCalledOnce();
    expect(emitClaim).toHaveBeenCalledWith("above-chat", "demo", "slot:above-chat:demo");
    expect(emitRelease).not.toHaveBeenCalled();
  });

  it("replaces existing slot: calls dispose + release on old, claim on new", () => {
    const { rt, emitClaim, emitRelease } = makeRuntime();
    const dispose1 = vi.fn();
    const factory1 = vi.fn(() => ({ dispose: dispose1 }));
    const factory2 = vi.fn(() => ({}));
    rt.setSlot("header" as SurfaceSlot, "h", factory1);
    rt.setSlot("header" as SurfaceSlot, "h", factory2);
    expect(dispose1).toHaveBeenCalledOnce();
    expect(emitRelease).toHaveBeenCalledWith("header", "h");
    expect(emitClaim).toHaveBeenCalledTimes(2);
  });

  it("passes undefined to clear a slot: releases without re-claiming", () => {
    const { rt, emitClaim, emitRelease } = makeRuntime();
    const dispose = vi.fn();
    rt.setSlot("footer" as SurfaceSlot, "f", () => ({ dispose }));
    rt.setSlot("footer" as SurfaceSlot, "f", undefined);
    expect(dispose).toHaveBeenCalledOnce();
    expect(emitRelease).toHaveBeenCalledWith("footer", "f");
    expect(emitClaim).toHaveBeenCalledTimes(1);
  });

  it("no-op if slot is already empty and factory is undefined", () => {
    const { rt, emitClaim, emitRelease } = makeRuntime();
    rt.setSlot("above-input" as SurfaceSlot, "x", undefined);
    expect(emitClaim).not.toHaveBeenCalled();
    expect(emitRelease).not.toHaveBeenCalled();
  });
});

describe("SlotRuntime.custom", () => {
  it("resolves Promise when done() is called with the result", async () => {
    const { rt, emitClaim, emitRelease } = makeRuntime();
    let capturedDone: ((v: string) => void) | undefined;
    const factory = vi.fn((_surface, _theme, done: (v: string) => void) => {
      capturedDone = done;
      return {};
    });
    const p = rt.custom(factory);
    expect(emitClaim).toHaveBeenCalledOnce();
    const [slot, , surfaceId] = emitClaim.mock.calls[0] as [string, string, string];
    expect(slot).toBe("overlay");
    expect(surfaceId).toMatch(/^slot:overlay:/);
    capturedDone!("confirmed");
    await expect(p).resolves.toBe("confirmed");
    expect(emitRelease).toHaveBeenCalledOnce();
  });
});

describe("SlotRuntime.dispatchAction", () => {
  it("returns true and calls onAction for matching surfaceId", () => {
    const { rt } = makeRuntime();
    const onAction = vi.fn();
    rt.setSlot("above-chat" as SurfaceSlot, "d", (_surface) => ({ onAction }));
    const result = rt.dispatchAction({
      name: "inc",
      surfaceId: "slot:above-chat:d",
      sourceComponentId: "root.0",
      timestamp: "2026-01-01T00:00:00.000Z",
      context: {},
    });
    expect(result).toBe(true);
    expect(onAction).toHaveBeenCalledOnce();
  });

  it("returns false for unknown surfaceId", () => {
    const { rt } = makeRuntime();
    const result = rt.dispatchAction({
      name: "x",
      surfaceId: "slot:overlay:no-such",
      sourceComponentId: "root",
      timestamp: "2026-01-01T00:00:00.000Z",
      context: {},
    });
    expect(result).toBe(false);
  });
});

describe("SlotRuntime.reset", () => {
  it("disposes all widgets and emits release for each", () => {
    const { rt, emitRelease } = makeRuntime();
    const d1 = vi.fn();
    const d2 = vi.fn();
    rt.setSlot("header" as SurfaceSlot, "h", () => ({ dispose: d1 }));
    rt.setSlot("above-chat" as SurfaceSlot, "a", () => ({ dispose: d2 }));
    rt.reset();
    expect(d1).toHaveBeenCalledOnce();
    expect(d2).toHaveBeenCalledOnce();
    expect(emitRelease).toHaveBeenCalledTimes(2); // 2 from reset only (no prior conflicts)
  });

  it("after reset, dispatchAction returns false", () => {
    const { rt } = makeRuntime();
    rt.setSlot("above-input" as SurfaceSlot, "x", () => ({}));
    rt.reset();
    expect(rt.dispatchAction({
      name: "a", surfaceId: "slot:above-input:x",
      sourceComponentId: "c", timestamp: "2026-01-01T00:00:00.000Z", context: {},
    })).toBe(false);
  });
});
