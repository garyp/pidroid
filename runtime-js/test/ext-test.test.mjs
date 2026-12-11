// The sandbox's vitest-shaped test runner, `pidroid:*` mocks and test-only modules (plan 2b Task 4): src/ext-test.ts.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

// src/ext-test.ts bundled once for Node; each case imports its own copy (a fresh module state: no cases, no mocks).
const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-ext-test-")), "out.mjs");
await build({
  entryPoints: ["src/ext-test.ts"],
  outfile: out,
  bundle: true,
  format: "esm",
  platform: "node",
  logLevel: "silent",
});
let copies = 0;
/** A fresh instance of src/ext-test.ts, with `vitest`'s exports at the top level. */
async function fresh() {
  const m = await import(`${pathToFileURL(out).href}?${copies++}`);
  return { ...m, ...m.testModules.vitest };
}

test("runs_cases_in_order_with_names", async () => {
  const { describe, it, test: t, runTests } = await fresh();
  const order = [];
  describe("a", () => {
    it("x", () => order.push("x"));
    t("y", async () => order.push("y"));
  });
  it("z", () => order.push("z"));
  assert.deepEqual(order, [], "registering runs nothing");
  assert.deepEqual(await runTests(), { passed: ["a > x", "a > y", "z"], failed: [] });
  assert.deepEqual(order, ["x", "y", "z"]);
});

test("nested_describes_join_names", async () => {
  const { describe, it, runTests } = await fresh();
  describe("a", () => describe("b", () => it("c", () => {})));
  assert.deepEqual((await runTests()).passed, ["a > b > c"]);
});

test("async_describe_is_refused", async () => {
  const { describe, it, runTests } = await fresh();
  assert.throws(
    () => describe("a", async () => it("x", () => {})),
    { message: 'describe("a") must not be async: register its cases synchronously' },
  );
  // The suite was left: later cases are not named under it.
  it("y", () => {});
  assert.deepEqual((await runTests()).passed, ["a > x", "y"]);
});

test("failures_carry_the_message", async () => {
  const { describe, it, expect, runTests } = await fresh();
  describe("a", () => it("x", () => expect(1).toBe(2)));
  it("boom", () => {
    throw new Error("boom");
  });
  it("type", () => null.x);
  const { passed, failed } = await runTests();
  assert.deepEqual(passed, []);
  assert.deepEqual(failed.map(f => f.name), ["a > x", "boom", "type"]);
  assert.match(failed[0].error, /expected 1 to be 2/);
  assert.equal(failed[1].error, "boom");
  assert.match(failed[2].error, /^TypeError: /);
});

test("report_texts_are_cut", async () => {
  const { it, runTests } = await fresh();
  it("p".repeat(1000), () => {});
  it("f".repeat(1000), () => {
    throw new Error("e".repeat(1000));
  });
  const { passed, failed } = await runTests();
  assert.deepEqual(passed, ["p".repeat(300)]);
  assert.deepEqual(failed, [{ name: "f".repeat(300), error: "e".repeat(300) }]);
});

// Carry-over from Task 5: a cut inside a surrogate pair would leave a lone surrogate, whose JSON escape Rust's serde
// refuses (a spurious "failed to load"). The cut keeps whole code points.
test("report_texts_are_cut_on_code_points", async () => {
  const { it, runTests } = await fresh();
  const name = "n".repeat(299) + "😀" + "tail";
  it(name, () => {
    throw new Error(name);
  });
  const { failed } = await runTests();
  assert.deepEqual(failed, [{ name: "n".repeat(299), error: "n".repeat(299) }]);
  assert.ok(JSON.stringify(failed).isWellFormed());
  assert.doesNotMatch(JSON.stringify(failed), /\\ud/);
});

test("timeout_fails_the_case", async () => {
  const { it, runTests } = await fresh();
  it("slow", () => new Promise(() => {}), 50);
  it("next", () => {});
  const t0 = Date.now();
  assert.deepEqual(await runTests(), { passed: ["next"], failed: [{ name: "slow", error: "timed out after 50 ms" }] });
  assert.ok(Date.now() - t0 < 2000);
});

test("matchers", async () => {
  const { expect, vi } = await fresh();
  const fails = (f, message) => assert.throws(f, e => e instanceof Error && e.message.includes(message), message);
  const rejects = (p, message) => assert.rejects(p, e => e instanceof Error && e.message.includes(message), message);

  expect(1).toBe(1);
  expect({}).not.toBe({});
  fails(() => expect(1).toBe(2), "expected 1 to be 2");
  fails(() => expect(1).not.toBe(1), "expected 1 not to be 1");

  expect({ a: [1, { b: 2 }], u: undefined }).toEqual({ a: [1, { b: 2 }] });
  expect({ a: 1 }).not.toEqual({ a: 2 });
  fails(() => expect({ a: 1 }).toEqual({ a: 2 }), 'expected {"a":1} to equal {"a":2}');
  fails(() => expect([1]).not.toEqual([1]), "expected [1] not to equal [1]");

  expect({ a: 1, b: { c: 2, d: 3 } }).toMatchObject({ b: { c: 2 } });
  expect({ a: 1 }).not.toMatchObject({ a: 2 });
  fails(() => expect({ a: 1 }).toMatchObject({ b: 1 }), 'expected {"a":1} to match {"b":1}');
  fails(() => expect({ a: 1 }).not.toMatchObject({}), "not to match");

  expect(1).toBeTruthy();
  expect(0).not.toBeTruthy();
  fails(() => expect("").toBeTruthy(), 'expected "" to be truthy');
  expect(null).toBeFalsy();
  expect("x").not.toBeFalsy();
  fails(() => expect(1).toBeFalsy(), "expected 1 to be falsy");

  expect(null).toBeDefined();
  expect(undefined).not.toBeDefined();
  fails(() => expect(undefined).toBeDefined(), 'expected "<undefined>" to be defined');
  expect(undefined).toBeUndefined();
  expect(0).not.toBeUndefined();
  fails(() => expect(0).toBeUndefined(), "expected 0 to be undefined");

  expect("hello").toContain("ell");
  expect([1, 2]).toContain(2);
  expect([{ a: 1 }]).not.toContain({ a: 1 });
  fails(() => expect([1]).toContain(3), "expected [1] to contain 3");
  fails(() => expect("ab").not.toContain("a"), 'expected "ab" not to contain "a"');

  expect([1, 2]).toHaveLength(2);
  expect("abc").not.toHaveLength(2);
  fails(() => expect([1]).toHaveLength(2), "expected [1] to have length 2");

  expect(() => {
    throw new Error("bad thing");
  }).toThrow("bad");
  expect(() => {
    throw new Error("x");
  }).toThrow();
  expect(() => {}).not.toThrow();
  expect(() => {
    throw new Error("x");
  }).not.toThrow("y");
  fails(() => expect(() => {}).toThrow(), "expected the function to throw");
  fails(() => expect(() => {
    throw new Error("x");
  }).toThrow("y"), 'expected the function to throw an error containing "y", got "x"');
  fails(() => expect(() => {
    throw new Error("x");
  }).not.toThrow(), 'expected the function not to throw, got "x"');
  fails(() => expect(1).toThrow(), "expected 1 to be a function");

  const spy = vi.fn();
  expect(spy).not.toHaveBeenCalled();
  fails(() => expect(spy).toHaveBeenCalled(), "expected the spy to have been called");
  spy(1, { a: 2 });
  spy("b");
  expect(spy).toHaveBeenCalled();
  fails(() => expect(spy).not.toHaveBeenCalled(), "expected the spy not to have been called");
  expect(spy).toHaveBeenCalledTimes(2);
  expect(spy).not.toHaveBeenCalledTimes(1);
  fails(() => expect(spy).toHaveBeenCalledTimes(1), "expected the spy to have been called 1 time(s), got 2");
  expect(spy).toHaveBeenCalledWith(1, { a: 2 });
  expect(spy).not.toHaveBeenCalledWith(1);
  fails(() => expect(spy).toHaveBeenCalledWith("c"), 'expected the spy to have been called with ["c"]; calls: [[1,{"a":2}],["b"]]');
  fails(() => expect(() => {}).toHaveBeenCalled(), "to be a spy (vi.fn())");

  await expect(Promise.resolve(3)).resolves.toBe(3);
  await expect(Promise.resolve(3)).resolves.not.toBe(4);
  await rejects(expect(Promise.resolve(3)).resolves.toBe(4), "expected 3 to be 4");
  await rejects(expect(Promise.reject(new Error("no"))).resolves.toBe(3), 'expected the promise to resolve, but it rejected with "no"');
  await expect(Promise.reject(new Error("no"))).rejects.toThrow("no");
  await expect(Promise.reject(new Error("no"))).rejects.not.toThrow("yes");
  await expect(Promise.reject(5)).rejects.toBe(5);
  await rejects(expect(Promise.resolve(3)).rejects.toThrow(), "expected the promise to reject, but it resolved with 3");

  // A custom message is prefixed, as in vitest's `expect(value, message)`.
  fails(() => expect(1, "count").toBe(2), "count: expected 1 to be 2");
  // A matcher the sandbox does not offer fails clearly.
  fails(() => expect(1).toBeGreaterThan(0), "expect(...).toBeGreaterThan is not a function");
  fails(() => expect(Promise.resolve(1)).resolves.toStrictEqual(1), "expect(...).toStrictEqual is not a function");
});

test("vi_fn", async () => {
  const { vi } = await fresh();
  const f = vi.fn(x => x * 2);
  assert.equal(f(2), 4);
  assert.deepEqual(f.mock.calls, [[2]]);
  f.mockImplementation(x => x + 1);
  assert.equal(f(2), 3);
  f.mockResolvedValue("r");
  assert.equal(await f(), "r");
  f.mockRejectedValue(new Error("e"));
  await assert.rejects(f(), { message: "e" });
  assert.equal(f.mockReset(), f);
  assert.deepEqual(f.mock.calls, []);
  assert.equal(f(5), 10, "mockReset restores vi.fn's own implementation (vitest 3+)");
  assert.equal(vi.fn()(1), undefined);
});

test("hooks_run_around_each_case", async () => {
  const { describe, it, beforeEach, afterEach, expect, runTests } = await fresh();
  const log = [];
  let count = 0;
  beforeEach(() => log.push("B0"));
  describe("d", () => {
    beforeEach(async () => {
      count++;
      log.push("B1");
    });
    afterEach(() => log.push("A1"));
    it("one", () => log.push("one"));
    it("two", () => log.push("two"));
  });
  afterEach(() => log.push("A0"));
  describe("bad", () => {
    afterEach(() => {
      throw new Error("after failed");
    });
    it("case", () => {});
  });
  it("outside", () => expect(count).toBe(2));
  const { passed, failed } = await runTests();
  assert.deepEqual(passed, ["d > one", "d > two", "outside"]);
  assert.deepEqual(failed, [{ name: "bad > case", error: "after failed" }]);
  assert.deepEqual(log.slice(0, 10), ["B0", "B1", "one", "A1", "A0", "B0", "B1", "two", "A1", "A0"]);
});

test("a_failing_case_still_runs_after_each", async () => {
  const { it, afterEach, runTests } = await fresh();
  let after = 0;
  afterEach(() => after++);
  it("x", () => {
    throw new Error("first");
  });
  assert.deepEqual(await runTests(), { passed: [], failed: [{ name: "x", error: "first" }] });
  assert.equal(after, 1);
});

test("mocks_are_spies_shared_per_extension", async () => {
  const { pidroidMock, expect } = await fresh();
  const device = pidroidMock("device", "x");
  assert.equal(pidroidMock("device", "x"), device);
  assert.notEqual(pidroidMock("device", "y"), device);
  assert.deepEqual(Object.keys(device), ["ext", "share", "notify", "open", "calendar"]);
  assert.equal(device.ext, "x");
  assert.deepEqual(await device.share({ path: "/a" }), { shown: "activity" });
  assert.deepEqual(device.share.mock.calls, [[{ path: "/a" }]]);
  expect(device.share).toHaveBeenCalledWith({ path: "/a" });
  device.share.mockResolvedValue({ shown: "notification" });
  assert.deepEqual(await device.share({ path: "/b" }), { shown: "notification" });
  assert.deepEqual(await device.notify({ title: "t", text: "x" }), { shown: "activity" });
  assert.deepEqual(await device.open({ url: "https://example.com" }), { shown: "activity" });

  const surface = pidroidMock("surface", "x");
  // `apply` is the a2ui built-in's (Rust refuses it to every other extension, P7), mocked like the rest.
  assert.deepEqual(Object.keys(surface), ["ext", "update", "apply"]);
  assert.equal(surface.ext, "x");
  assert.deepEqual(await surface.update("s", "/", {}), { updated: 0 });
  assert.equal(surface.update.mock.calls.length, 1);
  assert.deepEqual(await surface.apply([], { conversationId: "2" }), { updated: 0 });
  assert.throws(() => pidroidMock("fs", "x"), /unknown module pidroid:fs/);
});

test("no_cases_is_reported", async () => {
  const { runTests } = await fresh();
  assert.deepEqual(await runTests(), { passed: [], failed: [] });
});

test("test_modules", async () => {
  const { testModules } = await fresh();
  assert.deepEqual(Object.keys(testModules), [
    "vitest",
    "@earendil-works/pi-ai/models",
    "@earendil-works/pi-ai/providers/faux",
  ]);
  for (const spec of ["@earendil-works/pi-ai/models", "@earendil-works/pi-ai/providers/faux"]) {
    assert.deepEqual(Object.keys(testModules[spec]).sort(), Object.keys(await import(spec)).sort(), spec);
  }
  // The faux provider answers through a Models collection (pi-ai README "Faux Provider for Tests").
  const { fauxProvider, fauxAssistantMessage } = testModules["@earendil-works/pi-ai/providers/faux"];
  const faux = fauxProvider();
  const models = testModules["@earendil-works/pi-ai/models"].createModels();
  models.setProvider(faux.provider);
  faux.setResponses([fauxAssistantMessage("hi")]);
  assert.equal(faux.getPendingResponseCount(), 1);
});
