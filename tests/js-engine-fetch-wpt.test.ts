// WPT (Web Platform Tests) conformance harness for the Phase 2B guest fetch
// subset (Headers/Request/Response, non-streaming). Runs a vendored,
// unmodified-except-for-documented-trims subset of the real
// web-platform-tests/wpt fetch/api test suite through QuickJsEngine, using a
// minimal testharness.js-compatible shim as a guest prelude. See
// tests/wpt/README.md for the pinned commit and exactly what was trimmed
// (and why) from each vendored file.
import { describe, it, expect } from "vitest";
import { dirname, join } from "node:path";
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

// testharness.js honors `// META: script=<path>` directives by loading each
// referenced helper before the test file. Our vendored files use them for the
// shared `resources/utils.js` helpers (validateStreamFromString etc.); resolve
// them relative to the test file and concatenate ahead of it, matching upstream
// load order (helpers, then the test body).
function metaScriptSources(file: string, src: string): string {
  const dir = dirname(file);
  let out = "";
  for (const line of src.split("\n")) {
    const m = /^\/\/\s*META:\s*script=(.+)$/.exec(line.trim());
    if (m) out += nativeFs.readFileSync(join(dir, m[1].trim()), "utf-8") + "\n";
  }
  return out;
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
  // WPT helper scripts (resources/utils.js) and some vendored files reference
  // \`self\` and \`TextDecoder\`. Provide a self alias and a minimal utf-8
  // TextDecoder (guest has no global TextDecoder; validateStreamFromPartialString
  // uses one to decode a multipart body back to text for a substring check).
  globalThis.self = globalThis;
  function TextDecoder(label) {}
  TextDecoder.prototype.decode = function(input) {
    var bytes = input instanceof Uint8Array
      ? input
      : new Uint8Array(input && input.buffer ? input.buffer : (input || []));
    var out = "";
    var i = 0;
    while (i < bytes.length) {
      var b0 = bytes[i++];
      if (b0 < 0x80) { out += String.fromCharCode(b0); continue; }
      var cp, need;
      if ((b0 & 0xe0) === 0xc0) { cp = b0 & 0x1f; need = 1; }
      else if ((b0 & 0xf0) === 0xe0) { cp = b0 & 0x0f; need = 2; }
      else { cp = b0 & 0x07; need = 3; }
      for (var k = 0; k < need; k++) cp = (cp << 6) | (bytes[i++] & 0x3f);
      if (cp > 0xffff) {
        cp -= 0x10000;
        out += String.fromCharCode(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff));
      } else {
        out += String.fromCharCode(cp);
      }
    }
    return out;
  };
  globalThis.TextDecoder = TextDecoder;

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
      const fileSrc = nativeFs.readFileSync(file, "utf-8");
      const src =
        HARNESS_SHIM +
        "\n" +
        metaScriptSources(file, fileSrc) +
        fileSrc +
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
