/**
 * Unit tests for Phase 5 tree builder additions:
 * FunctionCallExpr type, call() helper, formatting helpers (Task 2);
 * openUrl() action, ButtonAction union, extension-host exports (Task 3).
 */
import { describe, expect, it } from "vitest";
import {
  add,
  and,
  bind,
  Button,
  call,
  contains,
  divide,
  endsWith,
  equals,
  flatten,
  formatCurrency,
  formatDate,
  formatNumber,
  formatString,
  greaterThan,
  lessThan,
  multiply,
  not,
  notEquals,
  openUrl,
  or,
  pluralize,
  startsWith,
  subtract,
  Text,
} from "../src/agent/widgets/tree";
import { wrapPiForExtension } from "../src/agent/extension-host";
import { ALL_CAPABILITIES, toGrant } from "../src/agent/extension-capabilities";

// This suite is not about capability gating — grant everything so the
// pre-existing pi.ui exposure assertions are unaffected.
const FULL_GRANT = toGrant(ALL_CAPABILITIES);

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

// ─── Boolean logic ───────────────────────────────────────────────────────────

describe("and()", () => {
  it("produces call:'and' with values array and returnType:'boolean'", () => {
    expect(and(true, false)).toEqual({ call: "and", args: { values: [true, false] }, returnType: "boolean" });
  });
  it("accepts data bindings in the values list", () => {
    expect(and(bind("/a"), bind("/b"))).toEqual({
      call: "and",
      args: { values: [{ path: "/a" }, { path: "/b" }] },
      returnType: "boolean",
    });
  });
});

describe("or()", () => {
  it("produces call:'or' with values array", () => {
    expect(or(true, false)).toEqual({ call: "or", args: { values: [true, false] }, returnType: "boolean" });
  });
});

describe("not()", () => {
  it("produces call:'not' with single value", () => {
    expect(not(bind("/active"))).toEqual({ call: "not", args: { value: { path: "/active" } }, returnType: "boolean" });
  });
});

// ─── Arithmetic ──────────────────────────────────────────────────────────────

describe("add() / subtract() / multiply() / divide()", () => {
  it("add produces call:'add' with a and b", () => {
    expect(add(bind("/x"), 1)).toEqual({ call: "add", args: { a: { path: "/x" }, b: 1 }, returnType: "number" });
  });
  it("subtract produces call:'subtract'", () => {
    expect(subtract(10, bind("/y"))).toEqual({ call: "subtract", args: { a: 10, b: { path: "/y" } }, returnType: "number" });
  });
  it("multiply produces call:'multiply'", () => {
    expect(multiply(bind("/a"), bind("/b"))).toMatchObject({ call: "multiply", returnType: "number" });
  });
  it("divide produces call:'divide'", () => {
    expect(divide(bind("/total"), 100)).toMatchObject({ call: "divide", returnType: "number" });
  });
});

// ─── Comparison ──────────────────────────────────────────────────────────────

describe("equals() / notEquals() / greaterThan() / lessThan()", () => {
  it("equals produces call:'equals'", () => {
    expect(equals(bind("/status"), "active")).toEqual({
      call: "equals",
      args: { a: { path: "/status" }, b: "active" },
      returnType: "boolean",
    });
  });
  it("notEquals uses registry name 'not_equals'", () => {
    expect(notEquals(bind("/x"), 0)).toMatchObject({ call: "not_equals", returnType: "boolean" });
  });
  it("greaterThan uses registry name 'greater_than'", () => {
    expect(greaterThan(bind("/score"), 50)).toMatchObject({ call: "greater_than", returnType: "boolean" });
  });
  it("lessThan uses registry name 'less_than'", () => {
    expect(lessThan(bind("/age"), 18)).toMatchObject({ call: "less_than", returnType: "boolean" });
  });
});

// ─── String predicates ───────────────────────────────────────────────────────

describe("contains() / startsWith() / endsWith()", () => {
  it("contains produces call:'contains' with string and substring args", () => {
    expect(contains(bind("/text"), "hello")).toEqual({
      call: "contains",
      args: { string: { path: "/text" }, substring: "hello" },
      returnType: "boolean",
    });
  });
  it("startsWith uses registry name 'starts_with' with prefix arg", () => {
    expect(startsWith(bind("/slug"), "user-")).toMatchObject({ call: "starts_with" });
    expect(startsWith(bind("/slug"), "user-").args).toMatchObject({ prefix: "user-" });
  });
  it("endsWith uses registry name 'ends_with' with suffix arg", () => {
    expect(endsWith(bind("/filename"), ".ts")).toMatchObject({ call: "ends_with" });
    expect(endsWith(bind("/filename"), ".ts").args).toMatchObject({ suffix: ".ts" });
  });
});

// ─── extension-host exports ───────────────────────────────────────────────────

describe("extension-host Phase 5 exports", () => {
  const mockPi = { registerMessageRenderer: () => {}, ui: {} } as never;

  it("exposes call, formatDate, formatString, formatNumber, formatCurrency, pluralize, openUrl on wrapped.ui", () => {
    const wrapped = wrapPiForExtension("test-ext", mockPi, undefined, FULL_GRANT) as unknown as {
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

  it("exposes boolean, arithmetic, comparison, and string helpers on wrapped.ui", () => {
    const wrapped = wrapPiForExtension("test-ext", mockPi, undefined, FULL_GRANT) as unknown as {
      ui: Record<string, unknown>;
    };
    const ui = wrapped.ui;
    for (const name of ["and", "or", "not", "add", "subtract", "multiply", "divide",
                        "equals", "notEquals", "greaterThan", "lessThan",
                        "contains", "startsWith", "endsWith"]) {
      expect(typeof ui[name], `ui.${name}`).toBe("function");
    }
  });
});
