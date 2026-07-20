// WPT (Web Platform Tests) conformance harness for the Phase 2B guest fetch
// subset (Headers/Request/Response, non-streaming). Runs a vendored,
// unmodified-except-for-documented-trims subset of the real
// web-platform-tests/wpt fetch/api test suite through QuickJsEngine, using a
// minimal testharness.js-compatible shim as a guest prelude. See
// tests/wpt/README.md for the pinned commit and exactly what was trimmed
// (and why) from each vendored file.
import { describe, it, expect } from "vitest";
import { join } from "node:path";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi } from "../src/agent/js-engine/types";

// Use native Node.js require to bypass the Vite `fs` alias (which maps
// `import("fs")` to the OPFS stub) -- see tests/theme.test.ts for the same
// pattern. In vitest's forks pool, `require` is available as an unscoped
// identifier in the child process scope.
declare const require: (id: string) => unknown;
const nativeFs = require("fs") as typeof import("fs");

const WPT_DIR = join(__dirname, "wpt/fetch/api");

function walk(dir: string): string[] {
  return nativeFs
    .readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile() && entry.name.endsWith(".any.js"))
    .map((entry) => join(entry.parentPath, entry.name))
    .sort();
}

function mockHost(): JsHostApi {
  const notImpl = () => {
    throw new Error("not used");
  };
  return {
    readFile: notImpl as never,
    writeFile: notImpl as never,
    readdir: notImpl as never,
    stat: notImpl as never,
    exists: notImpl as never,
    mkdir: notImpl as never,
    glob: notImpl as never,
    // The vendored files under test construct Headers/Request/Response
    // objects and never call fetch() themselves, so the network path is
    // never exercised here -- only the guest classes are under test.
    fetch: async (): Promise<never> => {
      throw new Error("not used");
    },
    fetchOpen: notImpl as never,
    fetchRead: notImpl as never,
    fetchAbort: notImpl as never,
  };
}

// Minimal testharness.js-compatible shim, injected as a guest prelude ahead
// of each vendored WPT file. Implements exactly the `test`/`promise_test`
// entry points and `assert_*` functions the vendored subset uses (see the
// member list in tests/wpt/README.md). Failures are collected rather than
// thrown so a single vendored file's multiple `test()` calls all get to run
// and all report, matching testharness.js's own behavior of not aborting a
// suite on the first failed test.
const HARNESS_SHIM = `
  globalThis.__wpt_failures = [];
  globalThis.__wpt_pending = [];

  function __wpt_format(v) {
    if (typeof v === "string") return JSON.stringify(v);
    try { return JSON.stringify(v); } catch (e) { return String(v); }
  }
  function __wpt_fail(name, message) {
    globalThis.__wpt_failures.push({ name: name, message: message });
  }

  function test(fn, name) {
    try {
      fn();
    } catch (e) {
      __wpt_fail(name, (e && e.message) ? String(e.message) : String(e));
    }
  }

  function promise_test(fn, name) {
    const p = Promise.resolve().then(() => fn({})).catch((e) => {
      __wpt_fail(name, (e && e.message) ? String(e.message) : String(e));
    });
    globalThis.__wpt_pending.push(p);
  }

  function promise_rejects_js(test, constructor, promise, description) {
    return promise.then(
      () => { throw new Error((description || "promise_rejects_js") + ": did not reject"); },
      (e) => {
        if (!(e instanceof constructor)) {
          throw new Error((description || "promise_rejects_js") + ": rejected with wrong type, got " + (e && e.name));
        }
      }
    );
  }

  function assert_equals(actual, expected, description) {
    if (actual !== expected) {
      throw new Error((description || "assert_equals") + ": expected " + __wpt_format(expected) + " got " + __wpt_format(actual));
    }
  }
  function assert_not_equals(actual, expected, description) {
    if (actual === expected) {
      throw new Error((description || "assert_not_equals") + ": got disallowed value " + __wpt_format(actual));
    }
  }
  function assert_true(actual, description) {
    if (actual !== true) {
      throw new Error((description || "assert_true") + ": expected true, got " + __wpt_format(actual));
    }
  }
  function assert_false(actual, description) {
    if (actual !== false) {
      throw new Error((description || "assert_false") + ": expected false, got " + __wpt_format(actual));
    }
  }
  function assert_array_equals(actual, expected, description) {
    if (!actual || actual.length !== expected.length) {
      throw new Error((description || "assert_array_equals") + ": lengths differ, expected " + __wpt_format(expected) + " got " + __wpt_format(actual));
    }
    for (let i = 0; i < expected.length; i++) {
      if (actual[i] !== expected[i]) {
        throw new Error((description || "assert_array_equals") + ": index " + i + " expected " + __wpt_format(expected[i]) + " got " + __wpt_format(actual[i]));
      }
    }
  }
  function assert_unreached(description) {
    throw new Error("Reached unreachable code" + (description ? ": " + description : ""));
  }
  function assert_throws_js(constructor, fn, description) {
    let threw = false;
    try {
      fn();
    } catch (e) {
      threw = true;
      if (!(e instanceof constructor)) {
        throw new Error((description || "assert_throws_js") + ": threw wrong type, expected " + constructor.name + " got " + (e && e.name));
      }
    }
    if (!threw) {
      throw new Error((description || "assert_throws_js") + ": did not throw");
    }
  }
`;

describe("WPT fetch conformance (2B subset)", () => {
  for (const file of walk(WPT_DIR)) {
    const label = file.slice(WPT_DIR.length + 1);
    it(`WPT: ${label}`, async () => {
      // Return the failures array itself (not a pre-stringified string):
      // QuickJsEngine.exec's returnValue is already the JSON.stringify of
      // whatever the guest `return`s (see serializeCompletionValue in
      // quickjs-engine.ts) -- pre-stringifying here would double-encode it.
      const src =
        HARNESS_SHIM +
        "\n" +
        nativeFs.readFileSync(file, "utf-8") +
        "\nawait Promise.all(globalThis.__wpt_pending);\nreturn globalThis.__wpt_failures;";
      const engine = new QuickJsEngine();
      const r = await engine.exec(src, {
        host: mockHost(),
        timeout: 15000,
        signal: new AbortController().signal,
      });
      expect(r.error, r.error).toBeUndefined();
      expect(JSON.parse(r.returnValue!)).toEqual([]);
    });
  }
});
