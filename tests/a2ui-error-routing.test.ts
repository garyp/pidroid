import { describe, it, expect, vi } from "vitest";
import type { A2uiErrorMessage } from "../src/ui/a2ui/protocol";
import { SurfaceRuntime } from "../src/agent/widgets/surface-runtime";
import type { A2uiWireMessage } from "../src/ui/a2ui/protocol";

describe("A2uiErrorMessage type (compile-time assertions)", () => {
  it("A2uiErrorMessage has code, surfaceId, path, message fields", () => {
    const err: A2uiErrorMessage = {
      code: "EXPRESSION_ERROR",
      surfaceId: "surface-abc",
      path: "/name",
      message: "Function 'unknownFn' not found",
    };
    expect(err.code).toBe("EXPRESSION_ERROR");
    expect(err.surfaceId).toBe("surface-abc");
    expect(err.path).toBe("/name");
    expect(err.message).toBe("Function 'unknownFn' not found");
  });

  it("VALIDATION_FAILED is also a valid code string", () => {
    const err: A2uiErrorMessage = {
      code: "VALIDATION_FAILED",
      surfaceId: "s1",
      path: "/x",
      message: "msg",
    };
    expect(err.code).toBe("VALIDATION_FAILED");
  });
});

describe("SurfaceRuntime.dispatchError()", () => {
  function makeRuntime() {
    const ops: A2uiWireMessage[] = [];
    const runtime = new SurfaceRuntime((m) => ops.push(m));
    return { runtime, ops };
  }

  it("logs error without throwing (D2: no session teardown)", () => {
    const { runtime } = makeRuntime();
    const consoleSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);

    expect(() =>
      runtime.dispatchError({
        code: "EXPRESSION_ERROR",
        surfaceId: "surface-abc",
        path: "/name",
        message: "Function 'unknownFn' not found",
      }),
    ).not.toThrow();

    expect(consoleSpy).toHaveBeenCalledWith(
      expect.stringContaining("EXPRESSION_ERROR"),
    );
    consoleSpy.mockRestore();
  });

  it("log message includes surfaceId, path, and message", () => {
    const { runtime } = makeRuntime();
    const logs: string[] = [];
    const spy = vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => {
      logs.push(args.map(String).join(" "));
    });

    runtime.dispatchError({
      code: "EXPRESSION_ERROR",
      surfaceId: "surface-test-1",
      path: "/email",
      message: "Bad function",
    });

    const log = logs[0] ?? "";
    expect(log).toContain("surface-test-1");
    expect(log).toContain("/email");
    expect(log).toContain("Bad function");
    spy.mockRestore();
  });

  it("log message includes customType when surface was materialized (SC6)", () => {
    const { runtime } = makeRuntime();
    const logs: string[] = [];
    const spy = vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => {
      logs.push(args.map(String).join(" "));
    });

    runtime.registerRenderer("form", (_message, surface) => {
      surface.create(
        { component: "Text", props: { text: "hi" } },
        {},
      );
      return { render: () => undefined, onAction: () => undefined };
    });
    runtime.materialize({
      entryId: "entry-1",
      customType: "form",
      display: true,
      content: "hi",
      details: {},
    });

    runtime.dispatchError({
      code: "EXPRESSION_ERROR",
      surfaceId: "surface-entry-1",
      path: "/name",
      message: "fn error",
    });

    const log = logs[0] ?? "";
    expect(log).toContain("form");
    spy.mockRestore();
  });

  it("dispatchError for unknown surfaceId still logs (surface may have been deleted)", () => {
    const { runtime } = makeRuntime();
    const spy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    expect(() =>
      runtime.dispatchError({
        code: "EXPRESSION_ERROR",
        surfaceId: "surface-does-not-exist",
        path: "/x",
        message: "oops",
      }),
    ).not.toThrow();
    expect(spy).toHaveBeenCalled();
    spy.mockRestore();
  });

  it("EXPRESSION_ERROR payload (expression, no path) is logged correctly", () => {
    const errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const { runtime } = makeRuntime();
      runtime.materialize({ entryId: "e1", display: true, customType: "form", content: "", details: {} });
      runtime.dispatchError({
        code: "EXPRESSION_ERROR",
        surfaceId: "surface-e1",
        message: "Unknown function 'unknownFn'",
        expression: "unknownFn",
        details: { stack: "Error at..." },
      });
      expect(errSpy).toHaveBeenCalledOnce();
      const msg = errSpy.mock.calls[0][0] as string;
      expect(msg).toContain("EXPRESSION_ERROR");
      expect(msg).toContain("expression='unknownFn'");
      expect(msg).not.toContain("path=");
    } finally {
      errSpy.mockRestore();
    }
  });
});
