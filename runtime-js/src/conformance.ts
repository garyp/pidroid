// Pi Durable's storage conformance suite over SqliteStorage on the host SQLite facade.
// Runs inside the embedded runtime (no test framework): the assertions mirror pi-durable's
// createExpectAssertions adapter (testing/assertions.js), i.e. Jest's matchers.
import { createStorageConformance, type StorageConformanceAssertions } from "@earendil-works/pi-durable/testing";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { hostSqliteDatabase } from "./storage.ts";

/** Storage cases set no `timeoutMs` of their own. */
const CASE_TIMEOUT_MS = 30_000;

function show(value: unknown): string {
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

function fail(message: string): never {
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
function equals(a: unknown, e: unknown): boolean {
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
function matches(a: unknown, e: unknown): boolean {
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

function errorMessage(error: unknown): string {
  if (isObject(error) && "message" in error) return String(error.message);
  return String(error);
}

export const assertions: StorageConformanceAssertions = {
  ok(value, message) {
    if (!value) fail(message ?? `expected ${show(value)} to be truthy`);
  },
  strictEqual(actual, expected) {
    if (!Object.is(actual, expected)) fail(`expected ${show(actual)} to be ${show(expected)}`);
  },
  deepEqual(actual, expected) {
    if (!equals(actual, expected)) fail(`expected ${show(actual)} to equal ${show(expected)}`);
  },
  partialDeepEqual(actual, expected) {
    if (!matches(actual, expected)) fail(`expected ${show(actual)} to match ${show(expected)}`);
  },
  greaterThan(actual, expected) {
    if (!(actual > expected)) fail(`expected ${show(actual)} to be greater than ${show(expected)}`);
  },
  async rejects(operation, messageIncludes) {
    try {
      await operation;
    } catch (e) {
      const message = errorMessage(e);
      if (!message.includes(messageIncludes)) {
        fail(`expected rejection including ${show(messageIncludes)}, got ${show(message)}`);
      }
      return;
    }
    fail(`expected rejection including ${show(messageIncludes)}, but it resolved`);
  },
};

async function withStorage(use: (storage: SqliteStorage) => Promise<void>): Promise<void> {
  const db = await hostSqliteDatabase(`case-${crypto.randomUUID()}.db`);
  const s = await SqliteStorage.open(db);
  try {
    await use(s);
  } finally {
    await s.close(BACKGROUND_CONTEXT).catch(() => {});
  }
}

/** Runs every case in order, each raced against a 30 s timer; a timeout counts as a failure. */
export async function runStorageConformance(): Promise<{ passed: number; failed: { name: string; error: string }[] }> {
  const cases = createStorageConformance({ assertions, withStorage });
  let passed = 0;
  const failed: { name: string; error: string }[] = [];
  for (const testCase of cases) {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error(`timed out after ${CASE_TIMEOUT_MS} ms`)), CASE_TIMEOUT_MS);
    });
    try {
      await Promise.race([testCase.run(), timeout]);
      passed++;
    } catch (error) {
      const detail = error instanceof Error ? `${error.message}${error.stack ? `\n${error.stack}` : ""}` : String(error);
      failed.push({ name: testCase.name, error: detail });
    } finally {
      clearTimeout(timer);
    }
  }
  return { passed, failed };
}
