// The fetch shim names a request's tool call by its signal (plan 2c Task 5, owner answer 8). The shim
// (core/pidroid-core/src/shims/globals.js) runs here in a fresh Node `vm` context with its own globals: the few Rust
// natives it reaches are stubbed with Node's equivalents, and `fetch_open` records what Rust would get and refuses.
// The same file runs in QuickJS in core/pidroid-core/tests/shims.rs.
import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import vm from "node:vm";

const SHIM = fs.readFileSync(new URL("../../core/pidroid-core/src/shims/globals.js", import.meta.url), "utf8");

/** The Rust natives the shim uses in these tests (shims/natives.rs), from Node. */
function natives() {
  let nextTimer = 1;
  const timers = new Map();
  return {
    log: () => {},
    randomFill: n => new Uint8Array(crypto.randomBytes(n)),
    urlParse: (url, base) => {
      const u = new URL(url, base);
      const { href, origin, protocol, username, password, host, hostname, port, pathname, search, hash } = u;
      return { href, origin, protocol, username, password, host, hostname, port, pathname, search, hash };
    },
    setTimer: ms => {
      const id = nextTimer++;
      const promise = new Promise(resolve => {
        const t = setTimeout(() => resolve(timers.delete(id)), ms);
        t.unref();
        timers.set(id, { t, resolve });
      });
      return { id, promise };
    },
    clearTimer: id => {
      const timer = timers.get(id);
      if (timer === undefined) return;
      clearTimeout(timer.t);
      timers.delete(id);
      timer.resolve(false);
    },
  };
}

/**
 * A fresh realm with the shim, its call lookup set as the bundle's approvals module sets it (`bindSignal(signal,
 * token)` binds a signal), and `fetch_open` recording its arguments. `run(body)` evaluates an async function body in
 * it.
 */
function realm() {
  const opened = [];
  const host = {
    fetch_open: async json => {
      opened.push(JSON.parse(json));
      throw new Error("CapabilityRequired: net:http://a.test");
    },
    fetch_abort: async () => ["{}", []],
  };
  const ctx = vm.createContext({ __native: natives(), __host: host });
  vm.runInContext(SHIM, ctx);
  // The bundle's approvals module: a WeakMap from each call's signal to its token.
  vm.runInContext(
    `const calls = new WeakMap();
     globalThis.bindSignal = (s, k) => calls.set(s, k);
     __pidroidSetCallLookup(s => calls.get(s));`,
    ctx,
  );
  const run = async body => vm.runInContext(`(async () => { ${body} })()`, ctx);
  return { opened, run };
}

/** Fetches `http://a.test/` with each init of the expression `inits` (an array); returns each request's `call`. */
async function namedCalls(prelude, inits) {
  const { opened, run } = realm();
  await run(`${prelude}
    for (const init of ${inits}) {
      try { await (init instanceof Request ? fetch(init) : fetch("http://a.test/", init)); } catch {}
    }`);
  return opened.map(o => o.call ?? null);
}

const TWO_CALLS = `
  const one = new AbortController();
  const two = new AbortController();
  bindSignal(one.signal, "k1");
  bindSignal(two.signal, "k2");`;

test("fetch_signal_names_the_call", async () => {
  const calls = await namedCalls(
    TWO_CALLS,
    `[{ signal: one.signal }, { signal: two.signal }, new Request("http://a.test/", { signal: one.signal }),
      new Request(new Request("http://a.test/", { signal: two.signal }))]`,
  );
  assert.deepEqual(calls, ["k1", "k2", "k1", "k2"]);
});

test("any_of_call_and_timeout_names_the_call", async () => {
  const calls = await namedCalls(
    TWO_CALLS,
    `[{ signal: AbortSignal.any([one.signal, AbortSignal.timeout(60000)]) },
      { signal: AbortSignal.any([AbortSignal.any([new AbortController().signal, one.signal])]) },
      { signal: AbortSignal.any([one.signal, one.signal]) },
      new Request("http://a.test/", { signal: AbortSignal.any([AbortSignal.timeout(60000), two.signal]) })]`,
  );
  assert.deepEqual(calls, ["k1", "k1", "k1", "k2"]);
});

test("two_calls_signals_name_none", async () => {
  const calls = await namedCalls(
    TWO_CALLS,
    `[{ signal: AbortSignal.any([one.signal, two.signal]) },
      { signal: AbortSignal.any([AbortSignal.any([one.signal]), AbortSignal.timeout(60000), two.signal]) }]`,
  );
  assert.deepEqual(calls, [null, null]);
});

test("no_signal_names_none", async () => {
  const calls = await namedCalls(
    TWO_CALLS,
    `[undefined, {}, { signal: null }, { signal: new AbortController().signal }, { signal: AbortSignal.timeout(60000) },
      { signal: { aborted: false, throwIfAborted() {}, addEventListener() {}, removeEventListener() {} } }]`,
  );
  assert.deepEqual(calls, [null, null, null, null, null, null]);
});

test("pidroidContext_ignored", async () => {
  // The Phase 2c removal: a Context (or anything) under `pidroidContext` names nothing, even one whose signal is bound.
  const calls = await namedCalls(
    `${TWO_CALLS}
     const context = { abortSignal: one.signal };
     bindSignal(context, "k3");`,
    `[{ pidroidContext: context }, { pidroidContext: one.signal }]`,
  );
  assert.deepEqual(calls, [null, null]);
});
