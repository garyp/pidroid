// Pi Durable's storage conformance suite over SqliteStorage on the host SQLite facade, and its env
// conformance suite over VfsExecutionEnv on the host VFS.
// Runs inside the embedded runtime (no test framework): the assertions mirror pi-durable's
// createExpectAssertions adapter (testing/assertions.js), i.e. Jest's matchers.
import {
  createEnvConformance,
  createStorageConformance,
  type StorageConformanceAssertions,
} from "@earendil-works/pi-durable/testing";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { hostSqliteDatabase } from "./storage.ts";
import { hostCall } from "./host.ts";
import { VfsExecutionEnv } from "./vfs-env.ts";

/** Timeout of a case that sets no `timeoutMs` of its own. */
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
  const db = await hostSqliteDatabase({ name: `case-${crypto.randomUUID()}.db` });
  const s = await SqliteStorage.open(db);
  try {
    await use(s);
  } finally {
    await s.close(BACKGROUND_CONTEXT).catch(() => {});
  }
}

/** Runs `testCase`, raced against its `timeoutMs` (default 30 s); the error text when it fails or times out. */
async function runCase(testCase: { timeoutMs?: number; run(): Promise<void> }): Promise<string | undefined> {
  const ms = testCase.timeoutMs ?? CASE_TIMEOUT_MS;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`timed out after ${ms} ms`)), ms);
  });
  try {
    await Promise.race([testCase.run(), timeout]);
    return undefined;
  } catch (error) {
    return error instanceof Error ? `${error.message}${error.stack ? `\n${error.stack}` : ""}` : String(error);
  } finally {
    clearTimeout(timer);
  }
}

/** Runs every case in order, each raced against a 30 s timer; a timeout counts as a failure. */
export async function runStorageConformance(): Promise<{ passed: number; failed: { name: string; error: string }[] }> {
  const cases = createStorageConformance({ assertions, withStorage });
  let passed = 0;
  const failed: { name: string; error: string }[] = [];
  for (const testCase of cases) {
    const error = await runCase(testCase);
    if (error === undefined) passed++;
    else failed.push({ name: testCase.name, error });
  }
  return { passed, failed };
}

/** Durable's exec cases (pi-durable 1.6.0): `exec` is unsupported in v1, so they fail (owner answer 1). */
export const EXEC_CASES: readonly string[] = [
  "argv exec passes arguments to the program without shell parsing",
  "exec reports the stream of every chunk in both forms",
  "argv exec honors cwd and exit codes",
  "argv exec reports missing programs and empty argv as spawn errors",
  "windowed exec keeps the exact tail and counts what it skips",
  "argv exec distinguishes timeout from abort",
];

/** Cases the suite does not generate with `symlinks: false`: each makes links with `ln -s` through `exec` (ruling R-a). */
export const SYMLINK_CASES: readonly string[] = [
  "listFiles lists symbolic links without following them",
  "binary reader follows symlinks unless noFollow refuses the final one",
  "watch reports changes to the file a watched symbolic link points to",
];

/** Runs `use` with an environment whose `cwd` is a fresh `/workspace/.conformance/<uuid>`, then removes it. */
async function withEnv(use: (env: ExecutionEnv) => Promise<void>): Promise<void> {
  const cwd = `/workspace/.conformance/${crypto.randomUUID()}`;
  const made = await hostCall<{ ok: boolean; error?: { message: string } }>("vfs_mkdir", { path: cwd, recursive: true });
  if (!made.ok) throw new Error(`cannot create ${cwd}: ${made.error?.message}`);
  const env = new VfsExecutionEnv(cwd);
  try {
    await use(env);
  } finally {
    await env.cleanup(BACKGROUND_CONTEXT);
    await hostCall("vfs_remove", { path: cwd, recursive: true, force: true }).catch(() => {});
  }
}

/**
 * Durable's env conformance suite, every case in order. A case in `EXEC_CASES` that fails is an expected failure
 * and one that passes is a failure ("unexpected pass"). Without `watch`, the `watch ` cases are skipped (Task 11).
 */
export async function runEnvConformance(options: { watch: boolean }): Promise<{
  generated: string[];
  passed: string[];
  failed: { name: string; error: string }[];
  expectedFailures: string[];
  skipped: string[];
}> {
  const cases = createEnvConformance({ assertions, withEnv, symlinks: false, listFiles: true });
  const out = {
    generated: cases.map(c => c.name),
    passed: [] as string[],
    failed: [] as { name: string; error: string }[],
    expectedFailures: [] as string[],
    skipped: [] as string[],
  };
  for (const testCase of cases) {
    if (!options.watch && testCase.name.startsWith("watch ")) {
      out.skipped.push(testCase.name);
      continue;
    }
    const error = await runCase(testCase);
    const expectedToFail = EXEC_CASES.includes(testCase.name);
    if (error === undefined) {
      if (expectedToFail) out.failed.push({ name: testCase.name, error: "unexpected pass" });
      else out.passed.push(testCase.name);
    } else if (expectedToFail) {
      out.expectedFailures.push(testCase.name);
    } else {
      out.failed.push({ name: testCase.name, error });
    }
  }
  return out;
}

/** The error code of `exec` on a `VfsExecutionEnv` (`shell_unavailable`). */
export async function probeExecErrorCode(): Promise<string | undefined> {
  const res = await new VfsExecutionEnv("/workspace").exec(["true"], undefined, BACKGROUND_CONTEXT);
  return res.ok ? undefined : res.error.code;
}

/** The byte count one `BinaryReader.read(offset, length)` of `path` returns (ruling V4: past Rust's 32 MiB per call). */
export async function probeReaderRead(path: string, offset: number, length: number): Promise<number> {
  const env = new VfsExecutionEnv("/workspace");
  const reader = await env.openBinaryReader(path, undefined, BACKGROUND_CONTEXT);
  if (!reader.ok) throw reader.error;
  try {
    const bytes = await reader.value.read(offset, length, BACKGROUND_CONTEXT);
    if (!bytes.ok) throw bytes.error;
    return bytes.value.length;
  } finally {
    await reader.value.close(BACKGROUND_CONTEXT);
  }
}

/** The byte count `readBinaryFile(path)` returns, or its error code. */
export async function probeReadBinaryFile(path: string): Promise<number | string> {
  const bytes = await new VfsExecutionEnv("/workspace").readBinaryFile(path, BACKGROUND_CONTEXT);
  return bytes.ok ? bytes.value.length : bytes.error.code;
}

/**
 * Writes `size` bytes (`i & 255`) to `path` with one `writeFile`, from an environment serving tool call `call` when
 * given; `"ok"` or `"<code>: <message>"`.
 */
export async function probeWriteFile(path: string, size: number, call?: string | null): Promise<string> {
  const bytes = new Uint8Array(size);
  // One 256-byte period, then doubled in place: a 32 MiB fill stays well inside one CPU slice.
  for (let i = 0; i < Math.min(size, 256); i++) bytes[i] = i;
  for (let filled = 256; filled < size; filled *= 2) bytes.copyWithin(filled, 0, Math.min(filled, size - filled));
  const done = await new VfsExecutionEnv("/workspace", call ?? undefined).writeFile(path, bytes, BACKGROUND_CONTEXT);
  return done.ok ? "ok" : `${done.error.code}: ${done.error.message}`;
}
