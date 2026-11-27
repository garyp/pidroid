// The headless agent over Pi Durable: one Harness on host SQLite with a root conversation on the configured
// provider (v1: Anthropic), working in the VFS (`/workspace`) with the `approvals`, `fs-tools`,
// `request-grant`, `docs`, `a2ui`, `user-instructions`, `fs-search`, `web-fetch` and `device` built-ins (installed with `installBuiltin`, which stamps
// their tool results).
// The API key never enters JS: auth resolves `apiKeyEnv` to the placeholder, which Rust egress swaps for the key.
//
// Parking (spec §7.3): the Harness is opened with `onWake`, so it arms no timer for sleeps; the adapter keeps the
// latest `Wake` and arms one timer at its `at` that calls `resume()`. A `Wake` that is inactive with no sleep due
// within the grace window means nothing can run until a signal (an approval answer) arrives: the turn is parked.
import { AssistantEntry, Harness, ToolResultEntry, UserEntry, createRegistry } from "@earendil-works/pi-durable";
import type { Conversation, Cursor, EntryRecord, HarnessSettings, Report, UsageState, Wake } from "@earendil-works/pi-durable";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { createModels } from "@earendil-works/pi-ai/models";
import { anthropicProvider } from "@earendil-works/pi-ai/providers/anthropic";
import { BACKGROUND_CONTEXT, withCancel } from "@earendil-works/chord/context";
import { createSqliteTelemetry } from "@earendil-works/chord/telemetry-sqlite";
import type { SqliteTelemetry } from "@earendil-works/chord/telemetry-sqlite";
import { hostCall } from "./host.ts";
import { hostSqliteDatabase } from "./storage.ts";
import type { SqliteDatabase } from "@earendil-works/chord/sqlite";
import { vfsEnv } from "./vfs-env.ts";
import { FsTools } from "./builtins/fs-tools/index.ts";
import { Approvals } from "./builtins/approvals/index.ts";
import { RequestGrant } from "./builtins/request-grant/index.ts";
import { Docs } from "./builtins/docs/index.ts";
import { A2ui } from "./builtins/a2ui/index.ts";
import { UserInstructions } from "./builtins/user-instructions/index.ts";
import { FsSearch } from "./builtins/fs-search/index.ts";
import { WebFetch } from "./builtins/web-fetch/index.ts";
import { Device } from "./builtins/device/index.ts";
import { installBuiltin } from "./builtins/install.ts";
import approvalsPkg from "./builtins/approvals/package.json";
import fsToolsPkg from "./builtins/fs-tools/package.json";
import requestGrantPkg from "./builtins/request-grant/package.json";
import docsPkg from "./builtins/docs/package.json";
import a2uiPkg from "./builtins/a2ui/package.json";
import userInstructionsPkg from "./builtins/user-instructions/package.json";
import fsSearchPkg from "./builtins/fs-search/package.json";
import webFetchPkg from "./builtins/web-fetch/package.json";
import devicePkg from "./builtins/device/package.json";
import { bindHarness } from "./approvals.ts";
import { entriesBeforeIn, startUiFeed, stopUiFeed } from "./ui-feed.ts";
import type { FeedEntry } from "./ui-feed.ts";

/**
 * From Rust's `ProviderConfig`: `provider` and `modelId` pick the model, and pi-ai's auth lookup of `apiKeyEnv` gets
 * `placeholder` (`pidroid-secret:<provider>`). `retryBaseDelayMs` overrides Durable's retry backoff base (tests use a
 * small value); unset keeps its default.
 */
export type BootConfig = {
  dbName: string;
  modelId: string;
  provider: string;
  apiKeyEnv: string;
  placeholder: string;
  retryBaseDelayMs?: number;
  /** Test-only (Rust `AgentConfig::debug_cwd`): the root conversation's working directory; default `/workspace`. */
  cwd?: string;
  /** Test-only (Rust `AgentConfig::debug_ui_window_min`): the UI feed's window is `{min, max: 2 * min}`. */
  uiWindowMin?: number;
};
export type SubmitOutcome = { status: "answered" } | { status: "parked" };
export type TranscriptLine = { role: "user" | "assistant"; text: string };

let harness: Harness | undefined;
let root: Conversation | undefined;
/** Span store in `telemetry.db` (spec §7.11); closed after the Harness in `close()`. */
let telemetry: { store: SqliteTelemetry; db: SqliteDatabase } | undefined;
/** The settings the Harness was opened with (read by `settingsForTest`). */
let settings: HarnessSettings | undefined;
/** Highest `restarts` among the `task_interrupted` reports since boot (tasks ended for crashes). */
let interruptedRestarts = 0;
/** Highest `restarts` among the live task records right after `Harness.open` recovered them. */
let bootRestarts = 0;

/** The telemetry database, in the host's database directory next to the Durable one. */
const TELEMETRY_DB = "telemetry.db";
/** How long spans are kept (chord's default, 7 days). */
const TELEMETRY_RETENTION_MS = 7 * 24 * 3_600_000;
/** How often in a row a task may be cut off before it ends (spec §7.1: a runtime discard counts like a crash). */
const RESTART_LIMIT = 10;

/** A sleep due within this long is not a park: the adapter's timer resumes it (spec §7.3, the 2-minute grace). */
const GRACE_MS = 120_000;
/** The timer armed for the latest `onWake` value's `at`. */
let wakeTimer: ReturnType<typeof setTimeout> | undefined;
/** Called with every `onWake` value, after the timer is armed. */
const wakeListeners = new Set<(wake: Wake) => void>();

function isParked(wake: Wake): boolean {
  return !wake.active && (wake.at === undefined || wake.at - Date.now() > GRACE_MS);
}

/** Arms one timer (replacing the last) that resumes the Harness at `at`; early firings arm it again. */
function armWakeTimer(at: number | undefined): void {
  if (wakeTimer !== undefined) clearTimeout(wakeTimer);
  wakeTimer = undefined;
  if (at === undefined) return;
  wakeTimer = setTimeout(() => {
    wakeTimer = undefined;
    if (Date.now() < at) return armWakeTimer(at);
    harness?.resume();
  }, Math.max(0, at - Date.now()));
}

/** Also reported to Rust (`wake_changed`), which schedules the process's wakes from it. */
function onWake(wake: Wake): void {
  armWakeTimer(wake.at);
  void hostCall("wake_changed", { active: wake.active, at: wake.at ?? null }).catch(() => {});
  for (const listener of [...wakeListeners]) listener(wake);
}

/** Resolves with the next `onWake` value that is a park. */
function nextPark(): { promise: Promise<Wake>; cancel: () => void } {
  let listener: (wake: Wake) => void = () => {};
  const promise = new Promise<Wake>(resolve => {
    listener = wake => {
      if (!isParked(wake)) return;
      wakeListeners.delete(listener);
      resolve(wake);
    };
    wakeListeners.add(listener);
  });
  return { promise, cancel: () => wakeListeners.delete(listener) };
}

/** Highest `restarts` among live task records (`Harness.inspect`: reads only, runs nothing). */
async function liveRestarts(h: Harness): Promise<number> {
  const { tasks } = await h.inspect(BACKGROUND_CONTEXT);
  return tasks.reduce((n, t) => Math.max(n, t.record.restarts ?? 0), 0);
}

function booted(): { harness: Harness; root: Conversation } {
  if (!harness || !root) throw new Error("not booted");
  return { harness, root };
}

export async function boot(cfg: BootConfig): Promise<void> {
  if (harness) throw new Error("already booted");
  // v1 bundles the Anthropic provider only (OD-30).
  if (cfg.provider !== "anthropic") throw new Error(`unsupported provider ${cfg.provider}`);
  const models = createModels({
    authContext: {
      env: async n => (n === cfg.apiKeyEnv ? cfg.placeholder : undefined),
      fileExists: async () => false,
    },
  });
  models.setProvider(anthropicProvider());
  const registry = createRegistry();
  // First, so no other extension's hook sees a call before the gate does.
  installBuiltin(registry, "approvals", approvalsPkg.version, Approvals);
  installBuiltin(registry, "fs-tools", fsToolsPkg.version, FsTools);
  installBuiltin(registry, "request-grant", requestGrantPkg.version, RequestGrant);
  installBuiltin(registry, "docs", docsPkg.version, Docs);
  installBuiltin(registry, "a2ui", a2uiPkg.version, A2ui);
  installBuiltin(registry, "user-instructions", userInstructionsPkg.version, UserInstructions);
  installBuiltin(registry, "fs-search", fsSearchPkg.version, FsSearch);
  installBuiltin(registry, "web-fetch", webFetchPkg.version, WebFetch);
  installBuiltin(registry, "device", devicePkg.version, Device);
  const storage = await SqliteStorage.open(await hostSqliteDatabase(cfg.dbName));
  const telDb = await hostSqliteDatabase(TELEMETRY_DB);
  const tel = await createSqliteTelemetry(telDb, { retentionMs: TELEMETRY_RETENTION_MS });
  const s: HarnessSettings = {
    restartLimit: RESTART_LIMIT,
    ...(cfg.retryBaseDelayMs === undefined ? {} : { retry: { baseDelayMs: cfg.retryBaseDelayMs } }),
  };
  let h: Harness;
  try {
    h = await Harness.open(
      storage,
      { models, registry, env: vfsEnv, settings: s, telemetry: tel, onReport, onWake },
      BACKGROUND_CONTEXT,
    );
  } catch (e) {
    await tel.close().catch(() => {});
    await telDb.close().catch(() => {});
    throw e;
  }
  telemetry = { store: tel, db: telDb };
  settings = s;
  // Open recovers each task left `running` as `pending` with `restarts + 1`; read them before anything (root
  // included) can enable scheduling, which clears the count once a task progresses.
  bootRestarts = await liveRestarts(h);
  root = await h.root(BACKGROUND_CONTEXT, {
    agent: { model: { provider: cfg.provider, modelId: cfg.modelId }, cwd: cfg.cwd ?? "/workspace" },
  });
  harness = h;
  bindHarness(h);
  await startUiFeed(
    root,
    cfg.uiWindowMin === undefined ? undefined : { min: cfg.uiWindowMin, max: 2 * cfg.uiWindowMin },
  );
}

/** The UI's "Load earlier": the `limit` newest feed entries before entry `id`, oldest first, and whether more exist. */
export async function entriesBefore(id: string, limit: number): Promise<{ entries: FeedEntry[]; more: boolean }> {
  const { root } = booted();
  return entriesBeforeIn(root, id, limit);
}

/**
 * The error message of the newest assistant entry, when it ended in an error (a failed request, such as one Rust egress
 * refused with `BudgetExceeded: …`).
 */
async function lastModelError(conversation: Conversation): Promise<string | undefined> {
  const page = await conversation.entries({ order: "descending" }, 20, undefined, BACKGROUND_CONTEXT);
  for (const e of page.items) {
    if (!AssistantEntry.is(e)) continue;
    const m = e.model?.[0];
    return m && m.role === "assistant" && m.stopReason === "error" ? m.errorMessage : undefined;
  }
  return undefined;
}

/**
 * Submits user input (idempotent per `requestId`): `answered` once it settles, `parked` at the first park reported
 * after it was admitted while it is still unsettled. An unanswered submission throws `Unanswered: …`.
 * Input admitted behind a parked turn queues in Durable's inbox and changes no `Wake`, so `onWake` would never report
 * that park: the current `wake()` is checked first. It is synchronous, and an idle Harness that admits input already
 * reports `active`, so only input left behind a park is reported `parked` here. A resubmitted `requestId` that has
 * already settled leaves an idle Harness idle, which is no park: its outcome is reported instead.
 */
export async function submit(text: string, requestId: string): Promise<SubmitOutcome> {
  const { harness, root } = booted();
  const submission = await root.submit({ type: "input", content: text, requestId }, BACKGROUND_CONTEXT);
  if (isParked(harness.wake())) {
    const { status } = await submission.status(BACKGROUND_CONTEXT);
    if (status !== "done" && status !== "unanswered") return { status: "parked" };
  }
  // Admitted: only reports from now on count.
  const park = nextPark();
  // Cancelled once parked, so the wait does not linger.
  const wait = withCancel(BACKGROUND_CONTEXT);
  try {
    const outcome = await Promise.race([
      submission.wait(wait.context).then(settled => ({ settled })),
      park.promise.then(() => ({ parked: true as const })),
    ]);
    if ("parked" in outcome) return { status: "parked" };
    if (outcome.settled.status === "unanswered") {
      const cause = outcome.settled.reason === "model_error" ? await lastModelError(root) : undefined;
      throw new Error(`Unanswered: ${outcome.settled.reason}${cause ? `: ${cause}` : ""}`);
    }
    return { status: "answered" };
  } finally {
    park.cancel();
    wait.cancel();
  }
}

/**
 * Enables scheduling and resolves once nothing can run: the Harness is idle or parked. `onWake` reports changes only,
 * so the current value is checked first.
 */
export async function resume(): Promise<Wake> {
  const { harness } = booted();
  harness.resume();
  const now = harness.wake();
  if (isParked(now)) return now;
  const park = nextPark();
  try {
    return await park.promise;
  } finally {
    park.cancel();
  }
}

function textOf(entry: EntryRecord): string {
  return (entry.model ?? [])
    .map(m => {
      if (m.role !== "user" && m.role !== "assistant") return "";
      if (typeof m.content === "string") return m.content;
      return m.content.map(b => (b.type === "text" ? b.text : "")).join("");
    })
    .join("");
}

export async function transcript(): Promise<TranscriptLine[]> {
  const { root } = booted();
  const out: TranscriptLine[] = [];
  let cursor: Cursor | undefined;
  do {
    const page = await root.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      if (UserEntry.is(e)) {
        out.push({ role: "user", text: textOf(e) });
      } else if (AssistantEntry.is(e)) {
        const m = e.model?.[0];
        const stop = m && m.role === "assistant" ? m.stopReason : undefined;
        if (stop !== "aborted" && stop !== "error") out.push({ role: "assistant", text: textOf(e) });
      }
    }
    cursor = page.next;
  } while (cursor);
  return out;
}

/** Test-only: the text of every tool result in the root conversation, oldest first. */
export async function debugToolResults(): Promise<string[]> {
  const { root } = booted();
  const out: string[] = [];
  let cursor: Cursor | undefined;
  do {
    const page = await root.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      if (!ToolResultEntry.is(e)) continue;
      for (const m of e.model ?? []) {
        if (m.role === "toolResult") out.push(m.content.map(b => (b.type === "text" ? b.text : "")).join(""));
      }
    }
    cursor = page.next;
  } while (cursor);
  return out;
}

/** Test-only: the `details` of every tool result in the root conversation, oldest first (`null` when absent). */
export async function debugToolDetails(): Promise<unknown[]> {
  const { root } = booted();
  const out: unknown[] = [];
  let cursor: Cursor | undefined;
  do {
    const page = await root.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      if (!ToolResultEntry.is(e)) continue;
      for (const m of e.model ?? []) {
        if (m.role === "toolResult") out.push(m.details ?? null);
      }
    }
    cursor = page.next;
  } while (cursor);
  return out;
}

/** Test-only: aborts the root conversation's work, as a user cancelling the turn. */
export async function debugAbort(): Promise<void> {
  const { root } = booted();
  await root.abort(BACKGROUND_CONTEXT);
}

/**
 * Counted for `restartCount` (a `task_interrupted` one), and forwarded to Rust (`diag_report`), which stores it in the report ring and recovers
 * storage on `storage_failed`. The error crosses as its message.
 */
function onReport(r: Report): void {
  if (r.kind === "task_interrupted") interruptedRestarts = Math.max(interruptedRestarts, r.restarts);
  const { error, ...info } = r;
  const report = { ...info, error: error instanceof Error ? `${error.name}: ${error.message}` : String(error) };
  hostCall("diag_report", { report }).catch(() => {});
}

/** Test-only: the settings the Harness was opened with. */
export function settingsForTest(): HarnessSettings | undefined {
  return settings;
}

export async function restartCount(): Promise<number> {
  const { harness } = booted();
  return Math.max(bootRestarts, interruptedRestarts, await liveRestarts(harness));
}

/**
 * The session's spend from Durable (`harness.usage()`): `models` keyed `provider/modelId`, `tools` keyed by tool name.
 * Rust parses no provider's usage itself (spec §7.5).
 */
export async function usage(): Promise<UsageState> {
  const { harness } = booted();
  return harness.usage(BACKGROUND_CONTEXT);
}

/** Set by `debugHangClose`: the next `close()` never settles. */
let hangClose = false;

/** Test-only: makes the next `close()` await a promise that never settles (Rust's close timeout). */
export function debugHangClose(): void {
  hangClose = true;
}

/** Closes the harness and with it its storage. Later calls fail with "not booted"; a no-op when not booted. */
export async function close(): Promise<void> {
  if (hangClose) {
    hangClose = false;
    await new Promise<never>(() => {});
  }
  await stopUiFeed().catch(() => {});
  const h = harness;
  harness = undefined;
  root = undefined;
  bindHarness(undefined);
  armWakeTimer(undefined);
  const tel = telemetry;
  telemetry = undefined;
  settings = undefined;
  try {
    if (h) await h.close(BACKGROUND_CONTEXT);
  } finally {
    // Drains the spans the close recorded, then closes their database.
    if (tel) await tel.store.close().finally(() => tel.db.close());
  }
}
