// Jest's equality and the sandbox's `expect` and `vi.fn` (plan 2b Task 4). The helpers came from conformance.ts
// unchanged; they mirror pi-durable's createExpectAssertions adapter (testing/assertions.js), i.e. Jest's matchers.
// `expect` offers the subset in the plan's Test API table, with vitest's names (vitest 5.1.2, @vitest/expect
// `dist/index.d.ts` `JestAssertion`; @vitest/spy `dist/index.d.ts` `MockInstance`). A matcher outside it throws
// `expect(...).<name> is not a function`.

export function show(value: unknown): string {
  try {
    const s = JSON.stringify(value, (_k, v) => {
      if (typeof v === "bigint") return `${v}n`;
      if (v instanceof Uint8Array) return `Uint8Array[${Array.from(v).join(",")}]`;
      if (v instanceof Map) return { Map: [...v.entries()] };
      if (v instanceof Set) return { Set: [...v.values()] };
      if (v === undefined) return "<undefined>";
      return v;
    });
    return s === undefined ? String(value) : s;
  } catch {
    return String(value);
  }
}

export function fail(message: string): never {
  throw new Error(message);
}

type Obj = Record<PropertyKey, unknown>;

function isObject(v: unknown): v is Obj {
  return typeof v === "object" && v !== null;
}

/** Own enumerable keys (strings and symbols) whose value is not `undefined`. */
function definedKeys(o: Obj): PropertyKey[] {
  return [...Object.keys(o), ...Object.getOwnPropertySymbols(o).filter(s => Object.prototype.propertyIsEnumerable.call(o, s))]
    .filter(k => o[k as string] !== undefined);
}

/**
 * Jest `toEqual`: recursive equality that ignores `undefined`-valued properties and object types;
 * `Uint8Array` bytewise; `Date`, `Map`, `Set`, `RegExp` and `Error` by value; primitives by `Object.is`.
 */
export function equals(a: unknown, e: unknown): boolean {
  if (Object.is(a, e)) return true;
  if (!isObject(a) || !isObject(e)) return false;
  if (a instanceof Date || e instanceof Date) {
    return a instanceof Date && e instanceof Date && Object.is(a.getTime(), e.getTime());
  }
  if (a instanceof RegExp || e instanceof RegExp) {
    return a instanceof RegExp && e instanceof RegExp && String(a) === String(e);
  }
  if (a instanceof Error && e instanceof Error) {
    if (a.name !== e.name || a.message !== e.message) return false;
  }
  if (ArrayBuffer.isView(a) || ArrayBuffer.isView(e)) {
    if (!ArrayBuffer.isView(a) || !ArrayBuffer.isView(e) || a.constructor !== e.constructor) return false;
    const x = new Uint8Array(a.buffer, a.byteOffset, a.byteLength);
    const y = new Uint8Array(e.buffer, e.byteOffset, e.byteLength);
    return x.length === y.length && x.every((b, i) => b === y[i]);
  }
  if (a instanceof Map || e instanceof Map) {
    if (!(a instanceof Map && e instanceof Map) || a.size !== e.size) return false;
    for (const [k, v] of a) {
      if (e.has(k)) {
        if (!equals(v, e.get(k))) return false;
      } else if (![...e].some(([k2, v2]) => equals(k, k2) && equals(v, v2))) {
        return false;
      }
    }
    return true;
  }
  if (a instanceof Set || e instanceof Set) {
    if (!(a instanceof Set && e instanceof Set) || a.size !== e.size) return false;
    for (const v of a) if (!e.has(v) && ![...e].some(v2 => equals(v, v2))) return false;
    return true;
  }
  if (Array.isArray(a) !== Array.isArray(e)) return false;
  if (Array.isArray(a) && Array.isArray(e)) {
    if (a.length !== e.length) return false;
    for (let i = 0; i < a.length; i++) if (!equals(a[i], e[i])) return false;
    // Falls through: non-index properties are compared below too.
  }
  const ka = definedKeys(a);
  const ke = definedKeys(e);
  if (ka.length !== ke.length) return false;
  return ke.every(k => Object.prototype.hasOwnProperty.call(a, k) && equals(a[k as string], e[k as string]));
}

/**
 * Jest `toMatchObject`: every property of `e` matches recursively in `a` (presence required);
 * arrays have equal length and match element by element; other values compare as `toEqual`.
 */
export function matches(a: unknown, e: unknown): boolean {
  if (Array.isArray(e)) {
    return Array.isArray(a) && a.length === e.length && e.every((v, i) => matches(a[i], v));
  }
  const special = (v: unknown) =>
    v instanceof Date || v instanceof RegExp || v instanceof Map || v instanceof Set || ArrayBuffer.isView(v);
  if (!isObject(e) || special(e) || !isObject(a) || special(a)) return equals(a, e);
  return definedKeysWithUndefined(e).every(k => k in a && matches(a[k as string], e[k as string]));
}

/** Own enumerable keys, `undefined`-valued ones included (toMatchObject requires their presence). */
function definedKeysWithUndefined(o: Obj): PropertyKey[] {
  return [...Object.keys(o), ...Object.getOwnPropertySymbols(o).filter(s => Object.prototype.propertyIsEnumerable.call(o, s))];
}

export function errorMessage(error: unknown): string {
  if (isObject(error) && "message" in error) return String(error.message);
  return String(error);
}

/** A `vi.fn()` spy: callable, recording each call's arguments. */
export type Spy = ((...args: unknown[]) => unknown) & {
  mock: { calls: unknown[][] };
  mockImplementation(impl: (...args: unknown[]) => unknown): Spy;
  mockResolvedValue(value: unknown): Spy;
  mockRejectedValue(error: unknown): Spy;
  /** Forgets the calls and restores the implementation `vi.fn` was given (vitest 3+ semantics). */
  mockReset(): Spy;
};

const spies = new WeakSet<object>();

/** vitest's `vi.fn(impl?)`: a spy calling `impl` (or returning `undefined`). */
function fn(impl?: (...args: unknown[]) => unknown): Spy {
  let current = impl;
  const spy = function (this: unknown, ...args: unknown[]): unknown {
    spy.mock.calls.push(args);
    return current?.apply(this, args);
  } as Spy;
  spy.mock = { calls: [] };
  spy.mockImplementation = f => {
    current = f;
    return spy;
  };
  spy.mockResolvedValue = value => spy.mockImplementation(() => Promise.resolve(value));
  spy.mockRejectedValue = error => spy.mockImplementation(() => Promise.reject(error));
  spy.mockReset = () => {
    spy.mock.calls = [];
    current = impl;
    return spy;
  };
  spies.add(spy);
  return spy;
}

export const vi = Object.freeze({ fn });

/** A matcher's verdict: whether it holds, and its message given `" not"` or `""`. */
type Verdict = { pass: boolean; message: (not: string) => string };
type Matcher = (actual: unknown, ...args: unknown[]) => Verdict;

const plain = (actual: unknown, pass: boolean, what: string): Verdict => ({
  pass,
  message: not => `expected ${show(actual)}${not} ${what}`,
});

function spyOf(actual: unknown): Spy {
  if (typeof actual !== "function" || !spies.has(actual)) fail(`expected ${show(actual)} to be a spy (vi.fn())`);
  return actual as Spy;
}

const MATCHERS: Record<string, Matcher> = {
  toBe: (a, e) => plain(a, Object.is(a, e), `to be ${show(e)}`),
  toEqual: (a, e) => plain(a, equals(a, e), `to equal ${show(e)}`),
  toMatchObject: (a, e) => plain(a, matches(a, e), `to match ${show(e)}`),
  toBeTruthy: a => plain(a, !!a, "to be truthy"),
  toBeFalsy: a => plain(a, !a, "to be falsy"),
  toBeDefined: a => plain(a, a !== undefined, "to be defined"),
  toBeUndefined: a => plain(a, a === undefined, "to be undefined"),
  toContain: (a, item) => {
    const pass =
      typeof a === "string" ? typeof item === "string" && a.includes(item) : Array.from(a as Iterable<unknown>).includes(item);
    return plain(a, pass, `to contain ${show(item)}`);
  },
  toHaveLength: (a, n) => plain(a, (a as { length?: unknown } | null)?.length === n, `to have length ${show(n)}`),
  toThrow: (a, substring) => {
    if (typeof a !== "function") fail(`expected ${show(a)} to be a function`);
    let thrown: { error: unknown } | undefined;
    try {
      a();
    } catch (error) {
      thrown = { error };
    }
    const got = thrown === undefined ? "" : `, got ${show(errorMessage(thrown.error))}`;
    if (substring === undefined) {
      return { pass: thrown !== undefined, message: not => `expected the function${not} to throw${got}` };
    }
    const pass = thrown !== undefined && errorMessage(thrown.error).includes(String(substring));
    return {
      pass,
      message: not => `expected the function${not} to throw an error containing ${show(substring)}${got}`,
    };
  },
  toHaveBeenCalled: a => {
    const n = spyOf(a).mock.calls.length;
    return { pass: n > 0, message: not => `expected the spy${not} to have been called` };
  },
  toHaveBeenCalledTimes: (a, times) => {
    const n = spyOf(a).mock.calls.length;
    return { pass: n === times, message: not => `expected the spy${not} to have been called ${show(times)} time(s), got ${n}` };
  },
  toHaveBeenCalledWith: (a, ...args) => {
    const calls = spyOf(a).mock.calls;
    return {
      pass: calls.some(c => equals(c, args)),
      message: not => `expected the spy${not} to have been called with ${show(args)}; calls: ${show(calls)}`,
    };
  },
};

type Matchers<R> = Record<string, (...args: unknown[]) => R>;
export type Assertion = Matchers<void> & {
  not: Matchers<void>;
  resolves: Matchers<Promise<void>> & { not: Matchers<Promise<void>> };
  rejects: Matchers<Promise<void>> & { not: Matchers<Promise<void>> };
};

/** An assertion object: each matcher, applied by `apply`, and the `modifiers` (`not`, `resolves`, `rejects`). */
function assertion<R>(
  apply: (name: string, matcher: Matcher, args: unknown[]) => R,
  modifiers: Record<string, unknown> = {},
): Matchers<R> {
  return new Proxy({} as Matchers<R>, {
    get(_t, name) {
      if (typeof name !== "string") return undefined;
      if (Object.hasOwn(modifiers, name)) return modifiers[name];
      if (Object.hasOwn(MATCHERS, name)) return (...args: unknown[]) => apply(name, MATCHERS[name], args);
      // Only matcher-shaped names throw, so `await` (`then`) and other probes see `undefined`.
      if (/^to[A-Z]/.test(name)) throw new TypeError(`expect(...).${name} is not a function`);
      return undefined;
    },
  });
}

/** vitest's `expect(actual, message?)`: `message` prefixes a failure. */
export function expect(actual: unknown, message?: string): Assertion {
  const check = (value: unknown, negate: boolean, matcher: Matcher, args: unknown[]): void => {
    const verdict = matcher(value, ...args);
    if (verdict.pass === negate) {
      fail(`${message === undefined ? "" : `${message}: `}${verdict.message(negate ? " not" : "")}`);
    }
  };
  // `.resolves` / `.rejects`: the matcher applies to what `actual` settles with.
  const settled = (rejects: boolean, negate: boolean) => async (name: string, matcher: Matcher, args: unknown[]) => {
    let outcome: { ok: boolean; value: unknown };
    try {
      outcome = { ok: true, value: await actual };
    } catch (error) {
      outcome = { ok: false, value: error };
    }
    const { ok, value } = outcome;
    if (ok === rejects) {
      const how = ok ? `resolved with ${show(value)}` : `rejected with ${show(errorMessage(value))}`;
      fail(`expected the promise to ${rejects ? "reject" : "resolve"}, but it ${how}`);
    }
    // `.rejects.toThrow` applies to the rejection reason, as vitest's does.
    const thrower = () => {
      throw value;
    };
    check(rejects && name === "toThrow" ? thrower : value, negate, matcher, args);
  };
  const promised = (rejects: boolean) => assertion(settled(rejects, false), { not: assertion(settled(rejects, true)) });
  return assertion((_n, matcher, args) => check(actual, false, matcher, args), {
    not: assertion((_n, matcher, args) => check(actual, true, matcher, args)),
    resolves: promised(false),
    rejects: promised(true),
  }) as Assertion;
}
