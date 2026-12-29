// Pi Durable's storage conformance suite over SqliteStorage on the host SQLite facade, its env
// conformance suite over VfsExecutionEnv on the host VFS, and pi-codemode's remote and deterministic cases over
// PiDroid's codemode remote.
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
import { envFs } from "./iso-fs.ts";
import { equals, errorMessage, expect, fail, matches, show } from "./expect.ts";
import {
  RemoteCodemodeSandbox,
  type CodemodeHostCall,
  type CodemodeOutcome,
  type CodemodeRemote,
  type CodemodeRun,
  type CodemodeRunOptions,
  type CodemodeSandboxBase,
  type CodemodeSandboxBaseOptions,
} from "@earendil-works/pi-codemode/portable";
import { CODEMODE_HEAP_BYTES, pidroidRemote } from "./codemode-remote.ts";
import { createMcpToolName, McpClient, StreamableHttpTransport } from "@earendil-works/pi-mcp";

/** Timeout of a case that sets no `timeoutMs` of its own. */
const CASE_TIMEOUT_MS = 30_000;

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

/** Durable's exec cases (pi-durable 1.8.0): `exec` is unsupported in v1, so they fail (owner answer 1). */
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
 * What `readFile` of each of `paths` gives when all are read at once, as UTF-8 when `text`: the length, or the error's
 * message.
 */
export async function probeReadFiles(paths: string[], text: boolean): Promise<(number | string)[]> {
  const { promises } = envFs(new VfsExecutionEnv("/workspace"), BACKGROUND_CONTEXT);
  const read = await Promise.allSettled(paths.map(p => (text ? promises.readFile(p, "utf8") : promises.readFile(p))));
  return read.map(r => (r.status === "fulfilled" ? r.value.length : errorMessage(r.reason)));
}

/** Copies `from` to `to` through two `FileHandle`s, `chunk` bytes at a time, and gives the bytes written. */
export async function probeCopyByHandle(from: string, to: string, chunk: number): Promise<number> {
  const { promises } = envFs(new VfsExecutionEnv("/workspace"), BACKGROUND_CONTEXT);
  const input = await promises.open(from);
  try {
    const output = await promises.open(to, "w");
    let written = 0;
    try {
      const buffer = new Uint8Array(chunk);
      for (;;) {
        const { bytesRead } = await input.read(buffer);
        if (bytesRead === 0) break;
        written += (await output.write(buffer, 0, bytesRead)).bytesWritten;
      }
    } finally {
      await output.close();
    }
    return written;
  } finally {
    await input.close();
  }
}

/** Reads `from` whole and writes it whole to `to`, with `readFile` and `writeFile`. */
export async function probeCopyWhole(from: string, to: string, text: boolean): Promise<number> {
  const { promises } = envFs(new VfsExecutionEnv("/workspace"), BACKGROUND_CONTEXT);
  const content = text ? await promises.readFile(from, "utf8") : await promises.readFile(from);
  await promises.writeFile(to, content);
  return content.length;
}

/** `flushDir(path)` on a `VfsExecutionEnv`: `"ok"` or the error code (`not_directory` for a file). */
export async function probeFlushDir(path: string): Promise<string> {
  const done = await new VfsExecutionEnv("/workspace").flushDir(path, BACKGROUND_CONTEXT);
  return done.ok ? "ok" : done.error.code;
}

// ---- pi-mcp 1.8.0 on QuickJS (plan 2e Task 1) ----

/**
 * Connects pi-mcp's `McpClient` to the MCP server at `url` over `StreamableHttpTransport` (no GET stream), lists its
 * tools, calls `echo {text:"hi"}`, and names a long tool as `createMcpToolName` does (the sha256 suffix runs `createHash`).
 * A failure is returned as `error`, with whatever was gathered before it.
 */
export async function mcpProbe(url: string): Promise<{ tools: string[]; echo: string; longName: string; error?: string }> {
  const out: { tools: string[]; echo: string; longName: string; error?: string } = {
    tools: [],
    echo: "",
    longName: createMcpToolName("s", "t".repeat(80)),
  };
  const client = new McpClient({ name: "pidroid", version: "probe" });
  try {
    await client.connect(new StreamableHttpTransport({ url, openGetStream: false }));
    out.tools = (await client.listTools()).map(t => t.name);
    const res = await client.callTool("echo", { text: "hi" });
    out.echo = res.content.map(c => (c.type === "text" ? c.text : "")).join("");
  } catch (e) {
    out.error = errorMessage(e);
  } finally {
    await client.close().catch(() => {});
  }
  return out;
}

/**
 * Writes `size` bytes (`i & 255`) to `path` with `writeFile`, from an environment serving tool call `call` when
 * given; `"ok"` or `"<code>: <message>"`.
 */
export async function probeWriteFile(path: string, size: number, call?: string | null): Promise<string> {
  const bytes = new Uint8Array(size);
  // One 256-byte period, then doubled in place: a fill of many MiB stays well inside one CPU slice.
  for (let i = 0; i < Math.min(size, 256); i++) bytes[i] = i;
  for (let filled = 256; filled < size; filled *= 2) bytes.copyWithin(filled, 0, Math.min(filled, size - filled));
  const done = await new VfsExecutionEnv("/workspace", call ?? undefined).writeFile(path, bytes, BACKGROUND_CONTEXT);
  return done.ok ? "ok" : `${done.error.code}: ${done.error.message}`;
}

// ---- pi-codemode's cases on PiDroid's remote (plan 2c Task 2) ----
//
// Upstream's tests are not in the npm package; these are ported from the pi repository at cf8c2dc (pi-codemode 1.7.0):
// `packages/codemode/test/deterministic.test.ts` L108–366 (every case, on the remote backend) and
// `packages/codemode/test/portable.test.ts` L60–130 (`RemoteCodemodeSandbox`). Both files are unchanged between the
// repository's tags v1.7.0 and v1.8.0 (867444a), so the cited lines hold for 1.8.0. 1.8.0 adds one case elsewhere,
// `packages/codemode/test/sandbox.test.ts` L97–122 (its fix to the VM wrapper, which PiDroid's VM follows), ported last
// as `sandbox:` on the remote backend. They run upstream's unmodified host
// class (`CodemodeSandboxBase`: `deliver()`'s checks, unique script names, `run.finished`, `result.calls`, abort) over
// `pidroidRemote`, the VM in a Rust-driven child process. Where PiDroid's remote differs, the case says so:
// - the fingerprint names PiDroid's native VM, and the budget is Rust's (`CODEMODE_INTERRUPT_BUDGET`);
// - the remote's caps are Rust's (budget 100,000, heap 64 MiB), not the test remote's options;
// - the agent runtime cannot set the host's `TZ`: the child runs with an empty environment, and the timezone layer is
//   checked under four timezones at the VM layer (spike record P3).

/** Rust's `wire::CODEMODE_INTERRUPT_BUDGET`: the remote's budget cap. */
const REMOTE_BUDGET = 100_000;
const STARTED_AT = Date.UTC(2026, 0, 15, 10, 0, 0);
/** The first two `Math.random()` values with seed 0 (deterministic.test.ts L407). */
const PINNED_SEED_ZERO = [0.6711372530266764, 0.7258461452833667];
/** The first `Math.random()` with seed 1 (deterministic.test.ts L410). */
const PINNED_FIRST_RANDOM = 0.34227450605335275;

function remoteSandbox(options: CodemodeSandboxBaseOptions = {}): RemoteCodemodeSandbox {
  return new RemoteCodemodeSandbox({ memoryLimitBytes: CODEMODE_HEAP_BYTES, ...options, remote: () => pidroidRemote });
}

type Recorded = {
  run: CodemodeRun;
  calls: CodemodeHostCall[];
  idles: [seq: number, issued: number][];
  events: string[];
  fingerprint: () => string | undefined;
};

/** deterministic.test.ts L58–98: tools `echo` and `wait`; every call but `wait` answered at once, result `seq` at `STARTED_AT + 1000 * seq`. */
function startRun(
  sandbox: CodemodeSandboxBase,
  code: string,
  options: Partial<CodemodeRunOptions> & { answer?: (call: CodemodeHostCall) => CodemodeOutcome } = {},
): Recorded {
  const calls: CodemodeHostCall[] = [];
  const idles: [number, number][] = [];
  const events: string[] = [];
  let fingerprint: string | undefined;
  let seq = 0;
  const answer = options.answer ?? ((call: CodemodeHostCall) => ({ ok: true, value: call.args }) as CodemodeOutcome);
  const run: CodemodeRun = sandbox.start(code, {
    startedAt: STARTED_AT,
    seed: 1,
    tools: [{ name: "echo" }, { name: "wait" }],
    timeoutMs: 20_000,
    ...options,
    onStarted: value => {
      fingerprint = value;
      events.push("started");
    },
    onCall: call => {
      calls.push(call);
      events.push(`call ${call.id}`);
      if (call.name === "wait") return;
      queueMicrotask(() => {
        seq++;
        run.deliver(seq, STARTED_AT + 1000 * seq, call.id, answer(call));
      });
    },
    onIdle: (seq, issued) => {
      idles.push([seq, issued]);
      events.push(`idle ${seq}`);
    },
  });
  return { run, calls, idles, events, fingerprint: () => fingerprint };
}

/** deterministic.test.ts L398–404. */
async function waitFor(check: () => boolean): Promise<void> {
  const deadline = Date.now() + 5000;
  while (!check()) {
    if (Date.now() > deadline) throw new Error("Condition was not reached");
    await new Promise(resolve => setTimeout(resolve, 5));
  }
}

/** portable.test.ts L15–34: counts each exchange's messages and keeps each execution's promise. */
function recordingRemote() {
  const exchanges: number[] = [];
  const served: Promise<void>[] = [];
  const remote: CodemodeRemote = {
    execute(request, exchange) {
      const done = pidroidRemote.execute(request, async messages => {
        exchanges.push(messages.length);
        return exchange(messages);
      });
      served.push(done);
      return done;
    },
  };
  return { remote, exchanges, served };
}

const CODEMODE_CASES: { name: string; run(): Promise<void> }[] = [
  {
    name: "deterministic: makes the same calls and output for the same start, seed, and results",
    async run() {
      const code = `
        const values = [Date.now(), performance.now(), Math.random(), Math.random(), new Date().toISOString()];
        const first = await tools.echo(values);
        text(JSON.stringify([Date.now(), performance.now(), Math.random()]));
        return await tools.echo(first.concat(Math.random()));
      `;
      const sandbox = remoteSandbox();
      const one = startRun(sandbox, code);
      const two = startRun(sandbox, code);
      const [a, b] = await Promise.all([one.run.result, two.run.result]);
      const timeless = (result: typeof a) => ({ ...result, calls: result.calls.map(({ name, status }) => ({ name, status })) });
      expect(timeless(a)).toEqual(timeless(b));
      expect(one.calls).toEqual(two.calls);
      const [now, elapsed, random] = one.calls[0]!.args as number[];
      expect([now, elapsed]).toEqual([STARTED_AT, 0]);
      expect((one.calls[0]!.args as unknown[])[4]).toBe("2026-01-15T10:00:00.000Z");
      const printed = JSON.parse(a.ok ? (a.output[0] as { text: string }).text : "[]") as number[];
      expect(printed.slice(0, 2)).toEqual([STARTED_AT + 1000, 1000]);
      expect(random).toBe(PINNED_FIRST_RANDOM);
      const later = startRun(sandbox, code, { startedAt: STARTED_AT + 5000 });
      const reseeded = startRun(sandbox, code, { seed: 2 });
      await Promise.all([later.run.result, reseeded.run.result]);
      expect((later.calls[0]!.args as number[])[2]).toBe(random);
      expect((reseeded.calls[0]!.args as number[])[2]).not.toBe(random);
      const zero = startRun(sandbox, "return [Math.random(), Math.random()]", { seed: 0 });
      const zeroResult = await zero.run.result;
      expect(zeroResult).toMatchObject({ ok: true, value: PINNED_SEED_ZERO });
      expect((zeroResult.ok ? zeroResult.value : []) as number[]).not.toContain(random);
    },
  },
  {
    // Upstream sets the host's TZ to Asia/Kolkata first; the agent runtime cannot (see the section's notes).
    name: "deterministic: runs in UTC whatever the host's timezone, and without WeakRef or FinalizationRegistry",
    async run() {
      const code =
        "return [new Date(0).getHours(), new Date(0).getTimezoneOffset(), typeof WeakRef, typeof FinalizationRegistry]";
      const sandbox = remoteSandbox();
      const { run } = startRun(sandbox, code);
      expect(await run.result).toMatchObject({ ok: true, value: [0, 0, "undefined", "undefined"] });
      // execute() is unchanged: every intrinsic (and the host's timezone, which is not set here).
      const executed = await sandbox.execute(code);
      expect(executed).toMatchObject({ ok: true });
      expect((executed.ok ? (executed.value as unknown[]) : []).slice(2)).toEqual(["function", "function"]);
    },
  },
  {
    name: "deterministic: applies results in seq order, whatever order they are delivered in",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(
        sandbox,
        `const order = [];
        await Promise.all([tools.wait("a").then(() => order.push("a")), tools.wait("b").then(() => order.push("b"))]);
        return order;`,
      );
      await waitFor(() => recorded.calls.length === 2 && recorded.idles.length === 1);
      const [a, b] = recorded.calls;
      recorded.run.deliver(2, STARTED_AT + 2000, a!.id, { ok: true, value: null });
      recorded.run.deliver(1, STARTED_AT + 1000, b!.id, { ok: true, value: null });
      expect(await recorded.run.result).toMatchObject({ ok: true, value: ["b", "a"] });
      expect(recorded.idles).toEqual([
        [0, 2],
        [1, 2],
      ]);
    },
  },
  {
    name: "deterministic: reports the fingerprint before any call and the calls issued after each result",
    async run() {
      const sandbox = remoteSandbox({ memoryLimitBytes: 64 * 1024 * 1024 });
      const recorded = startRun(sandbox, "await tools.echo(1); await Promise.all([tools.echo(2), tools.echo(3)]);");
      expect(await recorded.run.result).toMatchObject({ ok: true });
      expect(recorded.events.slice(0, 3)).toEqual(["started", "call 1", "idle 0"]);
      expect(recorded.idles).toEqual([
        [0, 1],
        [1, 3],
        [2, 3],
      ]);
      expect(recorded.calls.map(call => [call.id, call.target, call.name, call.args])).toEqual([
        [1, "tool", "echo", 1],
        [2, "tool", "echo", 2],
        [3, "tool", "echo", 3],
      ]);
      const fingerprint = recorded.fingerprint()!;
      // Upstream: /^quickjs-wasi \S+, quickjs \S+, prelude [0-9a-f]{8}, deterministic \d+, stack \d+, heap 67108864, budget \S+$/.
      const pattern =
        /^pidroid-native rquickjs \S+, quickjs-ng \S+, prelude [0-9a-f]{8}, layer [0-9a-f]{8}, deterministic \d+, stack \d+, heap 67108864, budget \S+$/;
      if (!pattern.test(fingerprint)) fail(`fingerprint ${show(fingerprint)} does not match ${pattern}`);
      expect(fingerprint.endsWith(`budget ${REMOTE_BUDGET}`)).toBe(true);
      const same = startRun(sandbox, "return 1");
      const other = startRun(remoteSandbox({ memoryLimitBytes: 32 * 1024 * 1024 }), "return 1");
      await Promise.all([same.run.result, other.run.result]);
      expect(same.fingerprint()).toBe(fingerprint);
      expect(other.fingerprint()).not.toBe(fingerprint);
    },
  },
  {
    name: "deterministic: numbers calls to globals with tools, and answers errors as rejections",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(
        sandbox,
        `const found = await search("x", 2);
        try { await tools.echo("fail"); } catch (error) { text(error.message); }
        return found;`,
        {
          globals: [{ name: "search", spread: true }],
          answer: call =>
            call.args === "fail"
              ? { ok: false, message: "no" }
              : { ok: true, value: call.name === "search" ? ["found"] : call.args },
        },
      );
      const result = await recorded.run.result;
      expect(recorded.calls[0]).toEqual({ id: 1, target: "global", name: "search", args: ["x", 2] });
      expect(result).toMatchObject({ ok: true, value: ["found"], output: [{ type: "text", text: "no" }] });
      expect(recorded.calls[1]).toMatchObject({ id: 2, target: "tool", name: "echo" });
      expect(recorded.idles.slice(0, 2)).toEqual([
        [0, 1],
        [1, 2],
      ]);
      expect(result.calls).toMatchObject([{ name: "echo", status: "error" }]);
    },
  },
  {
    name: "deterministic: keeps the clock monotonic and rejects a clock value that is not finite",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(
        sandbox,
        "const before = Date.now(); await tools.wait(1); return [before, Date.now(), performance.now()]",
      );
      await waitFor(() => recorded.calls.length === 1);
      expect(() => recorded.run.deliver(1, Number.NaN, 1, { ok: true, value: null })).toThrow("not a finite number");
      recorded.run.deliver(1, STARTED_AT - 2000, 1, { ok: true, value: null });
      expect(await recorded.run.result).toMatchObject({ ok: true, value: [STARTED_AT, STARTED_AT, 0] });
    },
  },
  {
    name: "deterministic: reports the result the VM was processing when the script ended",
    async run() {
      const sandbox = remoteSandbox();
      const returned = startRun(sandbox, "await tools.echo(1); return await tools.echo(2)");
      const thrown = startRun(
        sandbox,
        "await tools.echo(1); await Promise.all([tools.echo(2), tools.echo(3)]); throw new Error('x')",
      );
      const first = startRun(sandbox, "return 1");
      expect(await returned.run.result).toMatchObject({ ok: true, value: 2, during: { seq: 2, issued: 2 } });
      expect(await thrown.run.result).toMatchObject({ ok: false, during: { seq: 3, issued: 3 } });
      expect(await first.run.result).toMatchObject({ ok: true, during: { seq: 0, issued: 0 } });
      expect("during" in (await sandbox.execute("return 1"))).toBe(false);
    },
  },
  {
    name: "deterministic: leaves a call waiting when its answer cannot be serialized",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(sandbox, "return await tools.wait(1)");
      await waitFor(() => recorded.calls.length === 1);
      expect(() => recorded.run.deliver(1, STARTED_AT, 1, { ok: true, value: 1n })).toThrow();
      expect(() =>
        recorded.run.deliver(1, STARTED_AT, 1, { ok: false, message: "x", properties: { big: 1n } }),
      ).toThrow();
      recorded.run.deliver(1, STARTED_AT, 1, { ok: true, value: "fine" });
      expect(await recorded.run.result).toMatchObject({ ok: true, value: "fine" });
    },
  },
  {
    name: "deterministic: rejects with an Error carrying the answer's properties",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(
        sandbox,
        "try { await tools.echo(1); } catch (e) { return [e instanceof Error, e.message, e.name, e.structuredOutput]; }",
        {
          answer: () => ({
            ok: false,
            message: "denied",
            properties: { structuredOutput: { code: 7 }, name: "Ignored", message: "ignored" },
          }),
        },
      );
      expect(await recorded.run.result).toMatchObject({ ok: true, value: [true, "denied", "Error", { code: 7 }] });
    },
  },
  {
    name: "deterministic: rejects rejection properties that are not an object, and tools sharing a script name",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(sandbox, "return await tools.wait(1)");
      await waitFor(() => recorded.calls.length === 1);
      for (const properties of [null, [1]] as unknown as Record<string, unknown>[]) {
        expect(() => recorded.run.deliver(1, STARTED_AT, 1, { ok: false, message: "x", properties })).toThrow(
          "not an object",
        );
      }
      recorded.run.deliver(1, STARTED_AT, 1, { ok: true, value: 1 });
      expect(await recorded.run.result).toMatchObject({ ok: true, value: 1 });
      expect(() =>
        sandbox.start("", {
          startedAt: STARTED_AT,
          seed: 1,
          tools: [{ name: "a-b" }, { name: "a_b" }],
          onCall: () => {},
        }),
      ).toThrow("script names must be unique");
    },
  },
  {
    name: "deterministic: uses the script names the run passes",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(sandbox, "return [typeof tools.renamed, Object.keys(tools), ALL_TOOLS.map((tool) => tool.name)]", {
        tools: [{ name: "my-tool", jsName: "renamed" }],
      });
      expect(await recorded.run.result).toMatchObject({
        ok: true,
        value: ["function", ["renamed", "my-tool"], ["renamed"]],
      });
    },
  },
  {
    name: "deterministic: ends with an error the script cannot catch when the caller aborts",
    async run() {
      const sandbox = remoteSandbox();
      const controller = new AbortController();
      const recorded = startRun(
        sandbox,
        `try { await tools.wait(1); } catch { text("caught"); }
        text("after");`,
        { signal: controller.signal },
      );
      await waitFor(() => recorded.calls.length === 1);
      controller.abort(new Error("diverged"));
      const result = await recorded.run.result;
      expect(result).toMatchObject({ ok: false, error: { kind: "aborted", message: "diverged" }, output: [] });
      expect(() => recorded.run.deliver(1, STARTED_AT, 1, { ok: true, value: null })).not.toThrow();
    },
  },
  {
    name: "deterministic: is finished once it has its outcome",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(sandbox, "await tools.wait(1); return 2");
      await waitFor(() => recorded.calls.length === 1);
      expect(recorded.run.finished).toBe(false);
      recorded.run.deliver(1, STARTED_AT, 1, { ok: true, value: null });
      await recorded.run.result;
      expect(recorded.run.finished).toBe(true);
    },
  },
  {
    name: "deterministic: rejects a call that is not waiting and a result number used twice",
    async run() {
      const sandbox = remoteSandbox();
      const recorded = startRun(sandbox, "await Promise.all([tools.wait(1), tools.wait(2)])");
      await waitFor(() => recorded.calls.length === 2);
      const { run } = recorded;
      expect(() => run.deliver(1, STARTED_AT, 99, { ok: true, value: null })).toThrow("Call 99 is not waiting");
      run.deliver(1, STARTED_AT, 1, { ok: true, value: null });
      expect(() => run.deliver(1, STARTED_AT, 2, { ok: true, value: null })).toThrow("used once");
      expect(() => run.deliver(0, STARTED_AT, 2, { ok: true, value: null })).toThrow("used once");
      run.deliver(2, STARTED_AT, 2, { ok: true, value: null });
      expect(await run.result).toMatchObject({ ok: true });
    },
  },
  {
    name: "remote: runs tools in the caller and the script on the remote",
    async run() {
      const { remote, served } = recordingRemote();
      const seen: unknown[] = [];
      const sandbox = new RemoteCodemodeSandbox({
        remote: () => remote,
        tools: [
          {
            name: "add",
            execute: args => {
              seen.push(args);
              return (args as { a: number }).a + 1;
            },
          },
        ],
      });
      const result = await sandbox.execute("text('hi'); return await tools.add({ a: 1 })", { store: { k: 1 } });
      expect(result).toMatchObject({ ok: true, value: 2, output: [{ type: "text", text: "hi" }] });
      expect(seen).toEqual([{ a: 1 }]);
      expect(result.calls).toMatchObject([{ name: "add", status: "ok" }]);
      await Promise.all(served);
    },
  },
  {
    name: "remote: batches output instead of making one exchange per line",
    async run() {
      const { remote, exchanges } = recordingRemote();
      const sandbox = new RemoteCodemodeSandbox({ remote: () => remote });
      const result = await sandbox.execute("for (let i = 0; i < 5000; i++) console.log(i); return 'ok'");
      expect(result).toMatchObject({ ok: true, value: "ok" });
      expect(result.output).toHaveLength(5000);
      expect(result.output[4999]).toEqual({ type: "text", text: "4999", console: true });
      if (!(exchanges.length <= 6)) fail(`expected at most 6 exchanges, got ${exchanges.length}`);
    },
  },
  {
    // Upstream's test remote caps at 1,000 and 8 MiB; PiDroid's at Rust's 100,000 and 64 MiB.
    name: "remote: caps the interrupt budget and memory at the remote's limits",
    async run() {
      const { remote } = recordingRemote();
      const sandbox = new RemoteCodemodeSandbox({
        remote: () => remote,
        interruptBudget: 1e9,
        memoryLimitBytes: 1024 * 1024 * 1024,
      });
      expect(await sandbox.execute("while (true) {}")).toMatchObject({
        ok: false,
        error: { kind: "timeout", message: `Execution exceeded its interrupt budget of ${REMOTE_BUDGET}` },
      });
      const memory = await sandbox.execute("const parts = []; for (;;) parts.push('x'.repeat(1 << 20) + parts.length);");
      expect(memory).toMatchObject({ ok: false });
      expect(JSON.stringify(memory)).toContain("out of memory");
    },
  },
  {
    name: "remote: tells the remote to stop when the caller aborts",
    async run() {
      const { remote, served } = recordingRemote();
      let started: () => void = () => {};
      const call = new Promise<void>(resolve => {
        started = resolve;
      });
      const sandbox = new RemoteCodemodeSandbox({
        remote: () => remote,
        tools: [
          {
            name: "hang",
            execute: () => {
              started();
              return new Promise(() => {});
            },
          },
        ],
      });
      const controller = new AbortController();
      const pending = sandbox.execute("await tools.hang(); return 'never'", { signal: controller.signal });
      await call;
      controller.abort();
      expect(await pending).toMatchObject({ ok: false, error: { kind: "aborted" } });
      await Promise.all(served);
    },
  },
  // sandbox.test.ts L97–122 (1.8.0): `tools` and `console` are globals, not wrapper parameters, so a script may
  // declare its own; one `it.each` row per case.
  ...(
    [
      ["const", "tools"],
      ["let", "tools"],
      ["const", "console"],
      ["let", "console"],
    ] as const
  ).map(([declaration, name]) => ({
    name: `sandbox: allows a local ${declaration} ${name} declaration`,
    async run() {
      const sandbox = remoteSandbox({ tools: [{ name: "echo", execute: args => args }], timeoutMs: 10_000 });
      const result = await sandbox.execute(`
        ${declaration} ${name} = await globalThis.tools.echo("local");
        text(${name});
        globalThis.console.log("global");
        return await globalThis.tools.echo("global");
      `);
      expect(result).toMatchObject({
        ok: true,
        value: "global",
        output: [
          { type: "text", text: "local" },
          { type: "text", text: "global", console: true },
        ],
        calls: [
          { name: "echo", status: "ok" },
          { name: "echo", status: "ok" },
        ],
      });
    },
  })),
];

/**
 * pi-codemode's deterministic, remote and sandbox cases (above) on PiDroid's remote, in order, each raced against a 30 s timer:
 * `{generated, passed, failed: [{name, error}]}`.
 */
export async function codemodeConformance(): Promise<{
  generated: string[];
  passed: string[];
  failed: { name: string; error: string }[];
}> {
  const out = {
    generated: CODEMODE_CASES.map(c => c.name),
    passed: [] as string[],
    failed: [] as { name: string; error: string }[],
  };
  for (const testCase of CODEMODE_CASES) {
    const error = await runCase(testCase);
    if (error === undefined) out.passed.push(testCase.name);
    else out.failed.push({ name: testCase.name, error });
  }
  return out;
}
