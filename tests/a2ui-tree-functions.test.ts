/**
 * Unit tests for Phase 5 tree builder additions:
 * FunctionCallExpr type, call() helper, formatting helpers (Task 2);
 * openUrl() action, ButtonAction union, extension-host exports (Task 3).
 */
import { describe, expect, it } from "vitest";
import {
  bind,
  Button,
  call,
  flatten,
  formatCurrency,
  formatDate,
  formatNumber,
  formatString,
  openUrl,
  pluralize,
  Text,
} from "../src/agent/widgets/tree";
import { wrapPiForExtension } from "../src/agent/extension-host";

// ─── FunctionCallExpr type + call() ──────────────────────────────────────────

describe("call()", () => {
  it("produces FunctionCallExpr with call and args", () => {
    const expr = call("formatNumber", { value: { path: "/count" }, grouping: true });
    expect(expr).toEqual({ call: "formatNumber", args: { value: { path: "/count" }, grouping: true } });
  });

  it("includes returnType when provided", () => {
    const expr = call("openUrl", { url: "https://a2ui.org" }, "void");
    expect(expr).toEqual({ call: "openUrl", args: { url: "https://a2ui.org" }, returnType: "void" });
  });

  it("omits returnType when not provided", () => {
    const expr = call("formatDate", { value: "2026-06-02", format: "yyyy" });
    expect(Object.keys(expr)).not.toContain("returnType");
  });
});

// ─── formatDate ──────────────────────────────────────────────────────────────

describe("formatDate()", () => {
  it("uses formatDate function name with value and format args", () => {
    const expr = formatDate(bind("/timestamp"), "MMMM d, yyyy");
    expect(expr).toEqual({
      call: "formatDate",
      args: { value: { path: "/timestamp" }, format: "MMMM d, yyyy" },
    });
  });

  it("accepts a literal string value", () => {
    const expr = formatDate("2026-06-02T00:00:00.000Z", "yyyy");
    expect(expr.args.value).toBe("2026-06-02T00:00:00.000Z");
  });
});

// ─── formatString ────────────────────────────────────────────────────────────

describe("formatString()", () => {
  it("uses formatString function name with template as value arg", () => {
    const expr = formatString("Count: ${/count}");
    expect(expr).toEqual({
      call: "formatString",
      args: { value: "Count: ${/count}" },
    });
  });
});

// ─── formatNumber ────────────────────────────────────────────────────────────

describe("formatNumber()", () => {
  it("uses formatNumber function name with value binding", () => {
    const expr = formatNumber(bind("/count"), { grouping: true });
    expect(expr).toEqual({
      call: "formatNumber",
      args: { value: { path: "/count" }, grouping: true },
    });
  });

  it("omits opts fields when not provided", () => {
    const expr = formatNumber(bind("/n"));
    expect(expr.args).toEqual({ value: { path: "/n" } });
  });

  it("passes decimals when provided", () => {
    const expr = formatNumber(bind("/n"), { decimals: 2 });
    expect(expr.args.decimals).toBe(2);
  });
});

// ─── formatCurrency ──────────────────────────────────────────────────────────

describe("formatCurrency()", () => {
  it("uses formatCurrency function name with value and currency args", () => {
    const expr = formatCurrency(bind("/price"), "USD");
    expect(expr).toEqual({
      call: "formatCurrency",
      args: { value: { path: "/price" }, currency: "USD" },
    });
  });

  it("passes optional decimals and grouping", () => {
    const expr = formatCurrency(bind("/price"), "EUR", { decimals: 2, grouping: false });
    expect(expr.args).toMatchObject({ currency: "EUR", decimals: 2, grouping: false });
  });
});

// ─── pluralize ───────────────────────────────────────────────────────────────

describe("pluralize()", () => {
  it("uses pluralize function name with required other arg", () => {
    const expr = pluralize(bind("/count"), { other: "items" });
    expect(expr).toEqual({
      call: "pluralize",
      args: { value: { path: "/count" }, other: "items" },
    });
  });

  it("includes optional plural categories when provided", () => {
    const expr = pluralize(bind("/count"), { one: "item", other: "items" });
    expect(expr.args).toMatchObject({ one: "item", other: "items" });
    expect(Object.keys(expr.args)).not.toContain("zero");
  });
});

// ─── TextValue accepts FunctionCallExpr ──────────────────────────────────────

describe("Text() with FunctionCallExpr", () => {
  it("accepts a FunctionCallExpr as text value and flattens it into the component node", () => {
    const node = Text(formatNumber(bind("/count"), { grouping: true }));
    const components = flatten(node);
    const root = components.find((c) => c.id === "root");
    expect(root).toBeDefined();
    expect(root!.text).toEqual({
      call: "formatNumber",
      args: { value: { path: "/count" }, grouping: true },
    });
  });
});

// ─── openUrl() ───────────────────────────────────────────────────────────────

describe("openUrl()", () => {
  it("produces a ButtonAction with functionCall shape", () => {
    const action = openUrl("https://a2ui.org");
    expect(action).toEqual({
      functionCall: { call: "openUrl", args: { url: "https://a2ui.org" }, returnType: "void" },
    });
  });
});

// ─── ButtonAction union — functionCall variant ───────────────────────────────

describe("Button() with functionCall action", () => {
  it("accepts openUrl action and produces correct component node", () => {
    const node = Button({ child: Text("Open"), action: openUrl("https://a2ui.org") });
    const components = flatten(node);
    const root = components.find((c) => c.id === "root");
    expect(root?.action).toEqual({
      functionCall: { call: "openUrl", args: { url: "https://a2ui.org" }, returnType: "void" },
    });
  });

  it("does not throw for a functionCall action with no event name", () => {
    expect(() =>
      Button({
        child: Text("Open"),
        action: { functionCall: { call: "openUrl", args: { url: "https://a2ui.org" } } },
      }),
    ).not.toThrow();
  });

  it("still throws if event action has no name", () => {
    expect(() =>
      Button({
        child: Text("Broken"),
        action: { event: { name: "" } },
      }),
    ).toThrow(/event.name/);
  });

  it("still accepts valid event action", () => {
    expect(() =>
      Button({
        child: Text("Submit"),
        action: { event: { name: "submit" } },
      }),
    ).not.toThrow();
  });
});

// ─── extension-host exports ───────────────────────────────────────────────────

describe("extension-host Phase 5 exports", () => {
  const mockPi = { registerMessageRenderer: () => {}, ui: {} } as never;

  it("exposes call, formatDate, formatString, formatNumber, formatCurrency, pluralize, openUrl on wrapped.ui", () => {
    const wrapped = wrapPiForExtension("test-ext", mockPi) as unknown as {
      ui: Record<string, unknown>;
    };
    const ui = wrapped.ui;
    expect(typeof ui.call).toBe("function");
    expect(typeof ui.formatDate).toBe("function");
    expect(typeof ui.formatString).toBe("function");
    expect(typeof ui.formatNumber).toBe("function");
    expect(typeof ui.formatCurrency).toBe("function");
    expect(typeof ui.pluralize).toBe("function");
    expect(typeof ui.openUrl).toBe("function");
  });
});
