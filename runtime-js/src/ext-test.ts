// The test runner, `pidroid:*` mocks and test-only modules an extension's `pidroid.test` gets in the sandbox (spec
// §7.8; plan 2b Task 4). Rust serves `import … from "vitest"` (and the pi-ai test specs) as modules re-exporting
// `testModules["<spec>"]`, and `pidroid:<m>` as `pidroidMock("<m>", "<ext>")`; `describeDerived().importMap.test` lists
// their names (Rust keeps them in the build's `derived.json`). The test entry is evaluated once; then `runTests()` runs what it registered.
//
// Upstream: vitest needs Node, so this is a vitest-shaped subset (owner answer 2): `describe`, `it`/`test` with an
// optional `timeoutMs` (default 5,000 ms, vitest 5.1.2's `testTimeout`), `beforeEach`, `afterEach`, `expect`, `vi.fn`,
// and full names joined with " > " (vitest's `ancestorSeparator`). `{ describe, it, expect }` is also pi-durable's
// `StorageConformanceRunner` (`dist/testing/runner.d.ts`). The pi-ai test spec is the package's own
// `./providers/faux` (pi-ai README "Faux Provider for Tests"); `./models` is in the import map for every extension.
import * as piAiFaux from "@earendil-works/pi-ai/providers/faux";
import { bind as bindDevice, DeviceError } from "./pidroid/device.ts";
import { bind as bindSurface } from "./pidroid/surface.ts";
import { bind as bindUi, OLD_STYLE_MARK, oldStyleUse } from "./pidroid/ui.ts";
import { bind as bindHtml } from "./pidroid/html.ts";
import { bind as bindConversations } from "./pidroid/conversations.ts";
import { bind as bindSecrets } from "./pidroid/secrets.ts";
import { bind as bindModel } from "./pidroid/model.ts";
import { bind as bindPermissions } from "./pidroid/permissions.ts";
import { bind as bindExtension } from "./pidroid/extension.ts";
import { bind as bindFiles } from "./pidroid/files.ts";
import { bind as bindTime } from "./pidroid/time.ts";
import { bind as bindImages } from "./pidroid/images.ts";
import { bind as bindGit } from "./pidroid/git.ts";
import { refuseOldStyleExtension } from "./extensions.ts";
import { expect, vi } from "./expect.ts";

/** A case's timeout when `it` is given none (vitest's `testTimeout`). */
const CASE_TIMEOUT_MS = 5_000;
/** Most characters of a name or error in the report (Rust shows at most 300 and refuses a report over 1 MiB). */
const TEXT_CHARS = 300;

/** `s` cut to `TEXT_CHARS` UTF-16 units, never inside a surrogate pair (a lone surrogate's JSON escape is refused by
 * Rust's serde, which would turn the report into a spurious load failure). */
function cut(s: string): string {
  const t = s.slice(0, TEXT_CHARS);
  return /[\uD800-\uDBFF]$/.test(t) && s.length > TEXT_CHARS ? t.slice(0, -1) : t;
}

type Fn = () => unknown;
type Suite = { names: string[]; parent?: Suite; before: Fn[]; after: Fn[] };
type Case = { name: string; suite: Suite; fn: Fn; timeoutMs: number };

const root: Suite = { names: [], before: [], after: [] };
let current = root;
const cases: Case[] = [];

function describe(name: string, fn: () => void): void {
  const suite: Suite = { names: [...current.names, name], parent: current, before: [], after: [] };
  const parent = current;
  current = suite;
  let body: unknown;
  try {
    body = fn();
  } finally {
    current = parent;
  }
  // Cases an async body registers after its first `await` would land outside the suite, or after the run started.
  if (typeof (body as { then?: unknown } | null)?.then === "function") {
    throw new Error(`describe(${JSON.stringify(name)}) must not be async: register its cases synchronously`);
  }
}

function it(name: string, fn: Fn, timeoutMs?: number): void {
  cases.push({ name: [...current.names, name].join(" > "), suite: current, fn, timeoutMs: timeoutMs ?? CASE_TIMEOUT_MS });
}

function beforeEach(fn: Fn): void {
  current.before.push(fn);
}

function afterEach(fn: Fn): void {
  current.after.push(fn);
}

/** The `vitest` module: the subset of vitest's API the sandbox offers (`src/pidroid/modules.d.ts` types it). */
export const vitest = Object.freeze({ describe, it, test: it, beforeEach, afterEach, expect, vi });

/**
 * The modules tests import by spec, beside the 2a `virtualModules`. Their names are build.mjs's `VITEST_EXPORTS` and
 * `TEST_SPECS` (test/extensions.test.mjs compares them).
 */
export const testModules: Record<string, object> = Object.freeze({
  vitest,
  "@earendil-works/pi-ai/providers/faux": piAiFaux,
});

const mocks = new Map<string, object>();

/** What each mocked `pidroid:device` op settles with: a minimal valid value, or (`event`) a typed refusal. */
const DEVICE_MOCK_RESULTS: Record<string, () => Promise<unknown>> = {
  share: async () => ({ shown: "activity" }),
  notify: async () => ({ shown: "activity" }),
  open: async () => ({ shown: "activity" }),
  "calendar.list": async () => ({ calendars: [], notAllowed: 0, truncated: false, notes: [] }),
  "calendar.events": async () => ({ events: [], truncated: false, notes: [] }),
  "calendar.search": async () => ({ events: [], truncated: false, notes: [] }),
  "calendar.event": async () => {
    throw new DeviceError({ code: "device_error", detail: "mock" });
  },
};

/** The time every mocked `pidroid:time` function settles with: Monday 2027-01-04, 09:00 UTC. */
const MOCK_TIME = { ms: Date.UTC(2027, 0, 4, 9), local: "2027-01-04T09:00", zone: "UTC", offset: "+00:00" };

/** `real`'s op `name` as a `vi.fn` settling as `DEVICE_MOCK_RESULTS` says, keeping its real `request`, `schema` and
 * `toolSchema`. */
function mockDeviceOp(
  name: string,
  real: { request: unknown; schema: unknown; toolSchema: unknown; listPointer?: string },
): object {
  const result = DEVICE_MOCK_RESULTS[name];
  if (result === undefined) throw new Error(`pidroid:device ${name} has no mock result`);
  const { request, schema, toolSchema, listPointer } = real;
  return Object.assign(vi.fn(result), { request, schema, toolSchema, ...(listPointer === undefined ? {} : { listPointer }) });
}

/**
 * Extension `ext`'s mock of `pidroid:<module>`, one instance per (module, ext), so the extension's code and its test
 * share it. Its keys are the real binding's (`bind` makes no host call): `ext`, and a `vi.fn` per function resolving
 * `{ updated: 0 }` (surface) or `{ text: "", cut: false }` (html); `pidroid:model`'s `providerFetch` is a spy over the real tagging fetch and its `providerKey` returns `undefined` (no key stored). `pidroid:time`'s functions resolve `MOCK_TIME` (`now` with its
 * date and weekday), and `pidroid:images`' `prepare` gives the image back as it is. A device op settles as `DEVICE_MOCK_RESULTS` says
 * and keeps its real `request`, `schema`, `toolSchema` and `listPointer`; a source of several ops (`calendar`) is an object of them.
 */
export function pidroidMock(module: "extension" | "surface" | "device" | "html" | "model" | "ui" | "permissions" | "conversations" | "secrets" | "files" | "time" | "images" | "git", ext: string): object {
  const key = `${module}@${ext}`;
  const found = mocks.get(key);
  if (found !== undefined) return found;
  let mock: object;
  switch (module) {
    case "surface":
      mock = mockAll(bindSurface(ext), ext, () => ({ updated: 0 }));
      break;
    case "ui": {
      // The refused calls stay the real, throwing ones.
      const { onAction, registerCommand, ...calls } = bindUi(ext) as ReturnType<typeof bindUi> & Record<"onAction" | "registerCommand", () => never>;
      mock = { ...mockAll(calls, ext, () => ({})), onAction, registerCommand };
      break;
    }
    case "device":
      mock = Object.fromEntries(
        Object.entries(bindDevice(ext)).map(([k, v]) => [
          k,
          k === "ext"
            ? ext
            : k === "NotificationTapped"
              ? v
              : typeof v === "function"
              ? mockDeviceOp(k, v)
              : Object.freeze(Object.fromEntries(Object.entries(v).map(([op, f]) => [op, mockDeviceOp(`${k}.${op}`, f)]))),
        ]),
      );
      break;
    case "html":
      mock = mockAll(bindHtml(ext), ext, () => ({ text: "", cut: false }));
      break;
    case "conversations":
      // `isSpoken` and `said` only read their argument, so they stay real; `search` finds nothing, as `list` lists nothing.
      mock = { ext, list: vi.fn(async () => []), isSpoken: vi.fn(bindConversations(ext).isSpoken as (...a: unknown[]) => unknown), said: vi.fn(bindConversations(ext).said as (...a: unknown[]) => unknown), search: vi.fn(async () => ({ matches: [], more: false, unsearched: false })) };
      break;
    case "secrets":
      mock = {
        ext,
        redactSecrets: vi.fn(async (...a: unknown[]) => String(a[0])),
        redactTitle: vi.fn(async (...a: unknown[]) => String(a[0])),
      };
      break;
    case "model":
      {
        const real = bindModel(ext);
        mock = { ext, providerFetch: vi.fn((...a: unknown[]) => real.providerFetch(...(a as [string]))), providerKey: vi.fn(() => undefined) };
      }
      break;
    case "extension":
      // It only makes a value, so the test gets the real one, and can install `.extension` or call a command's handler.
      mock = { ...bindExtension(ext) };
      break;
    case "permissions":
      // Pure functions, which make no host call: the test gets the real ones.
      mock = { ...bindPermissions(ext) };
      break;
    case "time":
      mock = {
        ...bindTime(ext),
        now: vi.fn(async () => ({ ...MOCK_TIME, date: "2027-01-04", weekday: "Monday" })),
        local: vi.fn(async () => ({ ...MOCK_TIME })),
        resolve: vi.fn(async () => ({ ...MOCK_TIME })),
      };
      break;
    case "images":
      mock = {
        ...bindImages(ext),
        imageProcessor: Object.freeze({
          prepare: vi.fn(async (...a: unknown[]) => ({ data: Buffer.from(a[0] as Uint8Array).toString("base64"), mimeType: a[1] as string })),
        }),
      };
      break;
    case "files":
      // Over the environment the test passes, so the test gets the real ones.
      mock = { ...bindFiles(ext) };
      break;
    case "git":
      // A repository with nothing in it: `readObject` rejects as for an object it does not have.
      mock = {
        ...mockAll(bindGit(ext), ext, () => ({})),
        receive: vi.fn(async () => ({ preamble: new Uint8Array(0) })),
        readObject: vi.fn(async (_gitdir: unknown, oid: unknown) => {
          throw Object.assign(new Error(`object ${oid} is missing`), { code: "missing", oid });
        }),
        hasObject: vi.fn(async () => false),
        expandOid: vi.fn(async () => []),
        objectSizes: vi.fn(async (_gitdir: unknown, oids: unknown) => (oids as string[]).map(() => 0)),
        hashFile: vi.fn(async () => "0".repeat(40)),
        checkout: vi.fn(async () => ({ skipped: [] })),
      };
      break;
    default:
      throw new Error(`unknown module pidroid:${String(module)}`);
  }
  const frozen = Object.freeze(mock);
  mocks.set(key, frozen);
  return frozen;
}

/**
 * What the sandbox runs once extension `name`'s entries (`namespaces`) have loaded, before its tests: refuses a version
 * written for an older PiDroid (`refuseOldStyleExtension`), so a proposal and a re-test fail for one. A `setSlot` on
 * the mock by then was made while a module loaded. The mocks belong to no version, so neither do their refusals.
 */
export function checkExtensionStyle(name: string, version: string, namespaces: object[]): void {
  const setSlot = (mocks.get(`ui@${name}`) as { setSlot: { mock: { calls: unknown[] } } } | undefined)?.setSlot;
  if (setSlot !== undefined && setSlot.mock.calls.length > 0) {
    throw new Error(`${OLD_STYLE_MARK}setSlot while the module loads is refused: give \`slots\` to definePiDroidExtension`);
  }
  const used = oldStyleUse(name);
  if (used !== undefined) throw new Error(used);
  refuseOldStyleExtension(name, version, namespaces);
}

/** `real`'s keys: `ext`, and a `vi.fn` per function resolving `result()`. */
function mockAll(real: object, ext: string, result: () => object): object {
  return Object.fromEntries(Object.keys(real).map(k => [k, k === "ext" ? ext : vi.fn(async () => result())]));
}

/** `fn()` raced against `ms`; rejects `timed out after <ms> ms`. */
async function within(ms: number, fn: () => Promise<void>): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`timed out after ${ms} ms`)), ms);
  });
  try {
    await Promise.race([fn(), timeout]);
  } finally {
    clearTimeout(timer);
  }
}

function errorText(error: unknown): string {
  if (error instanceof Error) return error.name === "Error" ? error.message : `${error.name}: ${error.message}`;
  return String(error);
}

/**
 * Runs the registered cases in registration order. Each case runs its enclosing describes' `beforeEach` (outermost
 * first), then itself, raced against its timeout; then their `afterEach` (innermost first), raced again, even when it
 * failed. A throwing hook fails the case. Names and errors are cut to 300 characters.
 */
export async function runTests(): Promise<{ passed: string[]; failed: { name: string; error: string }[] }> {
  const passed: string[] = [];
  const failed: { name: string; error: string }[] = [];
  for (const c of cases) {
    const chain: Suite[] = [];
    for (let s: Suite | undefined = c.suite; s !== undefined; s = s.parent) chain.unshift(s);
    let error: { e: unknown } | undefined;
    try {
      await within(c.timeoutMs, async () => {
        for (const s of chain) for (const hook of s.before) await hook();
        await c.fn();
      });
    } catch (e) {
      error = { e };
    }
    try {
      await within(c.timeoutMs, async () => {
        for (const s of [...chain].reverse()) for (const hook of [...s.after].reverse()) await hook();
      });
    } catch (e) {
      error ??= { e };
    }
    const name = cut(c.name);
    if (error === undefined) passed.push(name);
    else failed.push({ name, error: cut(errorText(error.e)) });
  }
  return { passed, failed };
}
