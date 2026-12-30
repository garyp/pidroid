// The headless agent over Pi Durable: one Harness on host SQLite with any number of ownerless conversations, each on its
// own provider's model (every built-in and saved custom provider is registered, C21), working in the VFS (each in
// its own folder, `conversation-folder.ts`) with the
// `approval-results`, `fs-tools`, `request-grant`, `docs`, `skills`, `a2ui`, `user-instructions`, `fs-search`, `web-fetch`, `codemode`,
// `device`, `calendar`, `conversation-meta`, `attachments`, `extension-install`, `source-edit`, `github`, `tinfoil`, `status-line` and `mcp-http` built-ins (installed with `installBuiltin`, which stamps their tool results),
// upstream's `fit-images` extension right after `approval-results` (plan 1d Task 11), and the gate (`approvals`) and
// `stamp` last (Task 13). The UI feed
// follows one selected conversation (`selectConversation`); the conversation list is conversation-meta's session
// document (plan 1d Task 10).
//
// Root (owner 2026-11-28, plan 2a Task 0): Durable's reserved root conversation (`ROOT_CONVERSATION_ID` = 1,
// pi-durable 1.6.1 `dist/types.d.ts`) is a hidden system conversation: never listed (`conversationCreated` skips it),
// selected or submitted to (`conversationFor` refuses it), and holding no messages. Nothing creates it: `Harness.root()`
// ("Return the reserved root conversation, creating it ... when absent", `dist/harness/types.d.ts`) is optional, id 1
// stays reserved without it (the id sequence starts at 2, `dist/storage/sqlite/migrations.js` `next_id`), and creating it
// would spend the next ids on its `pi.*` documents. Every visible conversation is a `Harness.createConversation()`
// one; when none is listed, `boot` creates one (on a fresh data dir: 2).
// No API key enters JS: a keyed provider's auth resolves its own placeholder (`ProviderSet`), which Rust egress swaps
// for the key only on that provider's route.
//
// Parking (spec §7.3): the Harness is opened with `onWake`, so it arms no timer for sleeps; the adapter keeps the
// latest `Wake` and arms one timer at its `at` that calls `resume()`. A `Wake` that is inactive with no sleep due
// within the grace window means nothing in the whole Harness can run until a signal arrives (`resume`). Whether one
// submission's turn is parked is read from its own conversation's `pi.live` instead (`isParked`, F11).
// Waiting on the user (plan 2c Task 7, owner answer 2): a host call waiting on a card, or a script awaiting parked nested
// calls, keeps its call `running`, so the Harness's wake stays active. The wake reported to Rust (`recheckWake`) is made
// inactive while every live task waits only on the user (`wake.ts` `isWaitingOnUser`), and `resume` resolves then too,
// so Rust lets the process stop and, with no UI, closes the agent cleanly at once (`close`). The report is
// re-checked on each event that can change it (a `Wake`, Rust's waiting set, an answer, a gate park) and polled every
// `WAKE_RECHECK_MS` as a backstop: upstream has no task-state event.
// Rust's awake cap (plan 2a Task 3) pauses the work with `setPaused` (and `BootConfig.paused` for a restarted
// runtime): no wake timer is armed and `resume` enables no scheduling, so sleeping tasks stay asleep until Keep going
// or an app open. pi-durable (1.6.1 through 1.8.0: `Harness` has `resume()` but no pause, 1.8.0
// `dist/harness/types.d.ts` L918–925) has no way to pause scheduling once `resume()` enabled it, so a task
// already running goes on until it sleeps, parks or ends, and so does a task whose approval the user answers meanwhile
// (a user action).
import { AgentDoc, AssistantEntry, ConversationBusy, Harness, InboxDoc, LiveDoc, ROOT_CONVERSATION_ID, ToolResultEntry, ToolTask, UserEntry, configure, createRegistry, defineExtension, defineTool, hook } from "@earendil-works/pi-durable";
import type { AgentChange, Conversation, ConversationId, ConversationWindow, Cursor, EntryId, EntryRecord, HarnessSettings, InputEntry, LiveState, Report, Registry, ReportInfo, Submission, SubmissionId, TaskId, UsageState, UserInput, Wake } from "@earendil-works/pi-durable";
import { createFitImagesExtension } from "@earendil-works/pi-durable/images/fit";
import { createToolSearchExtension } from "@earendil-works/pi-durable/tool-search";
import { obj, str } from "@earendil-works/pi-schema";
import { SqliteStorage } from "@earendil-works/pi-durable/storage/sqlite";
import { createModels, createProvider } from "@earendil-works/pi-ai/models";
import type { Provider } from "@earendil-works/pi-ai/models";
import type { ApiKeyAuth, AssistantImages, ClassifierModel, ClassifierResult, ImageModel, Usage } from "@earendil-works/pi-ai";
import { BACKGROUND_CONTEXT, withCancel } from "@earendil-works/chord/context";
import type { Context } from "@earendil-works/chord/context";
import type { AgentToRendererMessage } from "@a2ui/agent";
import { createSqliteTelemetry } from "@earendil-works/chord/telemetry-sqlite";
import type { SqliteTelemetry } from "@earendil-works/chord/telemetry-sqlite";
import { hostCall } from "./host.ts";
import { hostSqliteDatabase } from "./storage.ts";
import type { SqliteDatabase } from "@earendil-works/chord/sqlite";
import { conversationEnv, conversationFolder, isConversationFolder, localDate } from "./conversation-folder.ts";
import { DEFAULT_CWD, VfsExecutionEnv } from "./vfs-env.ts";
import { hostImageProcessor } from "./image-processor.ts";
import { createImageBudget } from "./image-budget.ts";
import { Attachments, USER_INPUT_KIND, imageTypeOf, refitAttachment, userContent } from "./core/attachments/index.ts";
import attachmentsPkg from "./core/attachments/package.json";
import { FsTools } from "./builtins/fs-tools/index.ts";
import { Approvals } from "./core/approvals/index.ts";
import { ApprovalResults } from "./core/approvals/results.ts";
import { RequestGrant } from "./core/request-grant/index.ts";
import { AskUser } from "./builtins/ask-user/index.ts";
import { Docs } from "./builtins/docs/index.ts";
import { Skills, primeSkills, setBuiltinSkills, stopSkills } from "./core/skills/index.ts";
import type { BuiltinSkillInfo } from "./core/skills/index.ts";
import {
  MAX_EXPANDED_BYTES,
  PromptTemplates,
  primeTemplates,
  stopTemplates,
  templateContent,
} from "./core/prompt-templates/index.ts";
import { expandTemplate } from "./core/prompt-templates/format.ts";
import { invocationContent } from "./core/skills/invoke.ts";
import { A2ui, errorTurnAllowed, latestRenderOf, pagedRenderHistory, setRenderHistory, uiTurn } from "./core/a2ui/index.ts";
import type { UserSideInput } from "./core/a2ui/index.ts";
import { UserInstructions } from "./core/user-instructions/index.ts";
import { FsSearch } from "./builtins/fs-search/index.ts";
import { WebFetch } from "./builtins/web-fetch/index.ts";
import { matchesBefore, searchMessages } from "./pidroid/conversations.ts";
import pastConversations from "./builtins/past-conversations/index.ts";
import { Codemode, closeCodemode } from "./core/codemode/index.ts";
import codemodePkg from "./core/codemode/package.json";
import device from "./builtins/device/index.ts";
import calendar from "./builtins/calendar/index.ts";
import { Schedule } from "./core/schedule/index.ts";
import {
  ConversationMetaExtension,
  ConversationsDoc,
  setOwnFolder,
  unarchive,
  DEFAULT_TITLE,
  conversationCreated,
  newest,
  setMeta,
  touch,
  listFull,
  unwatchConversations,
  watchConversations,
  type MetaPatch,
} from "./core/conversation-meta/index.ts";
import { recoverRows } from "./core/conversation-meta/recover.ts";
import { declareBuiltinSlots, installBuiltin } from "./core/install.ts";
import { Stamp } from "./core/stamp/index.ts";
import approvalsPkg from "./core/approvals/package.json";
import fsToolsPkg from "./builtins/fs-tools/package.json";
import requestGrantPkg from "./core/request-grant/package.json";
import askUserPkg from "./builtins/ask-user/package.json";
import docsPkg from "./builtins/docs/package.json";
import skillsPkg from "./core/skills/package.json";
import promptTemplatesPkg from "./core/prompt-templates/package.json";
import a2uiPkg from "./core/a2ui/package.json";
import userInstructionsPkg from "./core/user-instructions/package.json";
import fsSearchPkg from "./builtins/fs-search/package.json";
import webFetchPkg from "./builtins/web-fetch/package.json";
import pastConversationsPkg from "./builtins/past-conversations/package.json";
import devicePkg from "./builtins/device/package.json";
import calendarPkg from "./builtins/calendar/package.json";
import schedulePkg from "./core/schedule/package.json";
import conversationMetaPkg from "./core/conversation-meta/package.json";
import { ExtensionInstall } from "./core/extension-install/index.ts";
import extensionInstallPkg from "./core/extension-install/package.json";
import git from "./builtins/git/index.ts";
import gitPkg from "./builtins/git/package.json";
import github from "./builtins/github/index.ts";
import githubPkg from "./builtins/github/package.json";
import tickets from "./builtins/tickets/index.ts";
import ticketsPkg from "./builtins/tickets/package.json";
import tinfoil from "./builtins/tinfoil/index.ts";
import tinfoilPkg from "./builtins/tinfoil/package.json";
import { WorkingFolder } from "./core/working-folder/index.ts";
import workingFolderPkg from "./core/working-folder/package.json";
import { SourceEdit } from "./core/source-edit/index.ts";
import sourceEditPkg from "./core/source-edit/package.json";
import { McpHttp, rerunningCalls, startMcp, stopMcp } from "./core/mcp-http/index.ts";
import mcpHttpPkg from "./core/mcp-http/package.json";
import statusLine from "./builtins/status-line/index.ts";
import statusLinePkg from "./builtins/status-line/package.json";
import {
  EXT_RUN_TASK,
  failEndedRun,
  RunExtension,
  answerRun as answerRunTask,
  runRequest,
  runsWaitingOnCards,
  startRun,
} from "./runs/index.ts";
import type { Exchange } from "./runs/index.ts";
import { UiAnswerSignal } from "./runs/dialogs.ts";
import { ScheduledFailure } from "./scheduled-failure.ts";
import { bindHarness, deliverApproval as deliverSignal, deliverNotificationTap as deliverTap, onGatePark } from "./approvals.ts";
import { GRACE_MS, alarmAt, dueConversations, PARK_SETTLE_MS, WAKE_RECHECK_MS, holdsUnsafeCall, isWaitingOnUser, parkSettled, reportedWake } from "./wake.ts";
import { bindProviders, bindRegistry, isInstalledExtension } from "./extensions.ts";
import { setKeyLookup } from "./pidroid/model.ts";
import { REVIEW_NOTE_KIND, SCHEDULED_INPUT_KIND, SCHEDULED_NOTICE_KIND, UI_ACTION_KIND, UI_ERROR_KIND, entriesAfterIn, entriesBeforeIn, entryTextIn, feedConversation, isParked, setModelDescriber, startUiFeed, stopUiFeed, switchUiFeed, refreshUiFeed, setPendingSends } from "./ui-feed.ts";
import type { FeedEntry } from "./ui-feed.ts";
import { forgetSends, pendingSends, prepareSend, takeBackSend } from "./composer-sends.ts";
import type { PendingSend } from "./composer-sends.ts";
import { exportPages } from "./export-md.ts";
import { installOAuthStubs } from "./oauth-stubs.ts";
import { BACKGROUND_WAIT_MS, USER_WAIT_MS, bindModelWait, unlistedModel } from "./model-wait.ts";
import { MODELS_DB, createModelsStore } from "./models-store.ts";
import { PROVIDER_TAG, ProviderSet, chatModels, resolveChoice } from "./providers.ts";
import type { AgentChoice, BootProvider, ModelInfo } from "./providers.ts";

/**
 * From Rust (`Agent` boot, plan 2g Task 8): `providers` lists every shipped built-in and every saved custom provider
 * (Rust `Registry::boot_providers`), each keyed one with its placeholder (`pidroid-secret:provider-<id>`); all are
 * registered ([`ProviderSet`]). `retryBaseDelayMs` overrides Durable's retry backoff base (tests use a small value);
 * unset keeps its default.
 */
export type BootConfig = {
  dbName: string;
  /**
   * The stored default (Rust `Agent::default_agent`), for a conversation `boot` creates; `null` when none is stored or
   * its provider fails Rust's checks: then boot creates none (nothing is guessed, spec C5).
   */
  default: AgentChoice | null;
  providers: BootProvider[];
  retryBaseDelayMs?: number;
  /** Test-only (Rust `AgentConfig::debug_cwd`): every new conversation's working directory; default: a folder of its own. */
  cwd?: string;
  /** Test-only (Rust `AgentConfig::debug_ui_window_min`): the UI feed's window is `{min, max: 2 * min}`. */
  uiWindowMin?: number;
  /**
   * Test-only (Rust `AgentConfig::debug_tools`): installs `debugTools` (`debug_image`, `debug_count`), registers
   * `debugModelProvider` and allows `debugFailSetProviders`.
   */
  debugTools?: boolean;
  /** Test-only (Rust `AgentConfig::debug_mcp_off`): the `mcp-http` built-in connects to no server (`startMcp` is skipped). */
  mcpOff?: boolean;
  /** Boots with the awake cap's pause on (`setPaused`). */
  paused?: boolean;
  /** Test-only (Rust `AgentConfig::debug_wake_recheck_ms`): the waiting re-check period instead of `WAKE_RECHECK_MS`. */
  wakeRecheckMs?: number;
  /**
   * The conversation the feed shows from boot (Rust's selection, kept across runtime restarts); absent, malformed or
   * not listed: the most recently updated listed conversation (one is created when none is listed); never root.
   */
  conversationId?: string;
  /**
   * The built-in skills' names and descriptions, from the build (`describeDerived().skills`, kept by Rust in the cache
   * entry): the `skills` built-in lists them, and Rust has installed their files under `/resources/skills`.
   */
  builtinSkills?: BuiltinSkillInfo[];
};
/** `withdrawn`: taken out of the queue (Stop, Take back) before it reached the transcript. */
export type SubmitOutcome = { status: "answered" } | { status: "parked" } | { status: "withdrawn" };
/** A renderer message that is no turn ([`submitUiMessage`]). */
export type Dropped = { status: "dropped" };
export type TranscriptLine = { role: "user" | "assistant"; text: string };
export type { AgentChoice, ModelInfo } from "./providers.ts";

let harness: Harness | undefined;
/** The registry `boot` filled (read by `debugExtensions`). */
let bootRegistry: Registry | undefined;
/**
 * What every ownerless conversation is created with: the stored default's model and level when boot had one pi-ai lists
 * (and a test's working directory, `BootConfig.cwd`). `createConversation` replaces the model and level with the choice Rust
 * passes.
 */
let agentOptions: AgentChange | undefined;
/** The registered providers (`boot`, `setProviders`). */
let providerSet: ProviderSet | undefined;
/** Ends the providers' model refreshes and closes the store of their lists. */
let closeProviders: () => Promise<void> = async () => {};
/** The Harness's models (`providerSet.models`: the model list, clamping, and each conversation's image limits). */
let bootModels: ReturnType<typeof createModels> | undefined;
/** The UI feed's window (test-only bounds; Durable's default otherwise). */
let feedWindow: ConversationWindow | undefined;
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

/** The timer armed for the latest `onWake` value's `at`. */
let wakeTimer: ReturnType<typeof setTimeout> | undefined;

/**
 * The tool tasks with a host call waiting on an approval card in Rust (`Broker::waiting_tasks`, plan 2c Task 4), as
 * Rust last pushed them with `waitingChanged`: the `blocked` set of `isParked` (Task 6) and `isWaitingOnUser` (Task 7).
 */
let waitingTasks: ReadonlySet<string> = new Set();
/** Called after each `waitingChanged`: a slot's park can change with no `pi.live` change (`outcomeOf`). */
const waitingListeners = new Set<() => void>();

/** Replaces the set and tells the listeners, with no wake re-check. */
function setWaitingTasks(taskIds: unknown): void {
  waitingTasks = new Set(Array.isArray(taskIds) ? taskIds.filter((t): t is string => typeof t === "string") : []);
  for (const listener of [...waitingListeners]) listener();
  // An extension run that asks gets its row in the chat, for its cards.
  runsWaitingOnCards(waitingTasks);
}

/** Rust's push: `taskIds` now have a host call waiting on a card (all of them; the set is replaced). */
export function waitingChanged(taskIds: unknown): void {
  setWaitingTasks(taskIds);
  void recheckWake();
}

/**
 * Rust's delivery of an approval answer (`deliver_answer`): first the tasks still waiting on a card, which the answer
 * already updated in Rust (so a call it released is not counted as waiting on the user once the delivery returned:
 * Task 6 M1), then the approval signal to a call parked at its gate (`approvals.ts`). The wake is re-checked only once
 * the signal is in: read before it, the woken call would still be `sleeping` and the report would wait on the user.
 * The woken call's run goes on to a model request, so its model is waited for before the signal, unless
 * `awaitPendingModels` waited for this answer already (`modelAwaited`).
 */
export async function deliverApproval(
  taskId: string,
  approvalId: string,
  decision: "allow" | "deny",
  waiting?: unknown,
  modelAwaited?: boolean,
) {
  if (waiting !== undefined) setWaitingTasks(waiting);
  try {
    if (modelAwaited !== true) await awaitTaskModel(taskId);
    return await deliverSignal(taskId, approvalId, decision);
  } finally {
    void recheckWake();
  }
}

/**
 * Waits, up to `BACKGROUND_WAIT_MS`, for the model of the conversation of task `taskId`, which an answer is about to
 * wake (`dueConversations`). It never rejects.
 */
async function awaitTaskModel(taskId: string): Promise<void> {
  const h = harness;
  if (h === undefined) return;
  try {
    const { tasks, ...rest } = await h.inspect(BACKGROUND_CONTEXT);
    const task = tasks.filter(({ record }) => String(record.id) === taskId);
    for (const id of dueConversations({ ...rest, tasks: task }, Date.now(), new Set([taskId]))) {
      await unlistedModel(h, id, BACKGROUND_WAIT_MS, BACKGROUND_CONTEXT);
    }
  } catch (e) {
    console.error(`pidroid: waiting for the model of task ${taskId}: ${e instanceof Error ? e.message : String(e)}`);
  }
}

/**
 * Rust's delivery of a tap on a notification (`Agent::notification_tapped`): the signal to the task that posted it. A
 * stale or forged tap resolves with Durable's answer (`not_found`, `closed`, `invalid`) and is no error. The wake is
 * re-checked once the signal is in, as for an approval.
 */
export async function deliverNotificationTap(taskId: string, key: string): Promise<string> {
  try {
    return await deliverTap(taskId, key);
  } finally {
    void recheckWake();
  }
}

/**
 * The wake as it stands now (Rust `Agent::wake_report`, plan 2c Task 11 fix round 1): evaluated after every evaluation
 * already queued, so after the re-check an answer's delivery started (`deliverApproval`). Rust closes an agent waiting
 * on the user only if this still says so, read with no call in flight.
 */
export async function wakeReport(): Promise<ReportedWake> {
  const { harness } = booted();
  return (await recheckWake()) ?? plainReport(harness.wake());
}

/**
 * The gate parked tool call `taskId` (`onGatePark`): re-checks the wake once the park has committed (`parkSettled`,
 * looked for at `PARK_SETTLE_MS`), so a nested call's park is reported in milliseconds, not at the next poll.
 */
async function recheckAfterPark(taskId: string): Promise<void> {
  const h = harness;
  if (!h) return;
  for (const delay of PARK_SETTLE_MS) {
    await new Promise(resolve => setTimeout(resolve, delay));
    if (harness !== h) return;
    if (parkSettled(await h.inspect(BACKGROUND_CONTEXT), taskId)) break;
  }
  if (harness === h) await recheckWake();
}

/** Set by the awake cap's pause (`setPaused`): no wake timer, and `resume` enables no scheduling. */
let schedulingPaused = false;
/** Called with every `onWake` value, after the timer is armed. */
const wakeListeners = new Set<(wake: Wake) => void>();

/** Whether nothing in the Harness can run before a signal or a sleep past the grace window (`resume`). */
function harnessParked(wake: Wake): boolean {
  return !wake.active && (wake.at === undefined || wake.at - Date.now() > GRACE_MS);
}

/** Arms one timer (replacing the last) that resumes the Harness at `at`; early firings arm it again. */
function armWakeTimer(at: number | undefined): void {
  if (wakeTimer !== undefined) clearTimeout(wakeTimer);
  wakeTimer = undefined;
  if (at === undefined || schedulingPaused) return;
  wakeTimer = setTimeout(() => {
    wakeTimer = undefined;
    if (Date.now() < at) return armWakeTimer(at);
    harness?.resume();
  }, Math.max(0, at - Date.now()));
}

/** Also reported to Rust (`wake_changed`, through `recheckWake`), which schedules the process's wakes from it. */
function onWake(wake: Wake): void {
  armWakeTimer(wake.at);
  for (const listener of [...wakeListeners]) listener(wake);
  void recheckWake();
}

/**
 * The wake PiDroid reports (plan 2c Task 7): the Harness's own, made inactive while it waits only on the user
 * (`reportedWake`), with `waitingOnUser` and whether a clean close is safe now (`suspendable`: no replay-unsafe call is
 * running, owner answer 6).
 */
export type ReportedWake = {
  active: boolean;
  at: number | null;
  /** The earliest sleep of a must-fire task (`alarmAt`), which Rust keeps armed under the awake cap. */
  alarmAt: number | null;
  waitingOnUser: boolean;
  suspendable: boolean;
};
/** How often the report is re-checked while the Harness is active (`BootConfig.wakeRecheckMs` in tests). */
let wakeRecheckMs = WAKE_RECHECK_MS;
/** The re-check timer, armed while the Harness's own wake is active. */
let recheckTimer: ReturnType<typeof setTimeout> | undefined;
/** Evaluations run one at a time, in order, so reports reach Rust in the order they were read. */
let recheckChain: Promise<unknown> = Promise.resolve();
/** Called with every report evaluated. */
const reportListeners = new Set<(report: ReportedWake) => void>();

/** `wake` as a report that waits on no one. */
function plainReport(wake: Wake): ReportedWake {
  return { active: wake.active, at: wake.at ?? null, alarmAt: null, waitingOnUser: false, suspendable: false };
}

/**
 * Evaluates the report now (`isWaitingOnUser` over `Harness.inspect()`, which only reads, with the `blocked` set Rust
 * pushed), sends it to Rust, and re-arms the re-check timer. Resolves with it, or `undefined` once
 * closed. Called on every `onWake`, every `waitingChanged`, after each answer's signal, once a gate park commits
 * (`recheckAfterPark`) and every `wakeRecheckMs` while the Harness is active (the backstop).
 */
function recheckWake(): Promise<ReportedWake | undefined> {
  const next = recheckChain.then(async () => {
    const h = harness;
    if (!h) return undefined;
    const wake = h.wake();
    const inspection = await h.inspect(BACKGROUND_CONTEXT);
    if (harness !== h) return undefined;
    const waiting = isWaitingOnUser(inspection, waitingTasks, Date.now());
    const reported = reportedWake(wake, waiting);
    const report: ReportedWake = {
      ...plainReport(reported),
      alarmAt: alarmAt(inspection),
      waitingOnUser: waiting,
      suspendable: waiting && !holdsUnsafeCall(inspection),
    };
    armRecheck(h.wake().active);
    // Sent every time, also unchanged: a report and `resume`'s value are not ordered in Rust, and the next one corrects.
    void hostCall("wake_changed", report).catch(() => {});
    for (const listener of [...reportListeners]) listener(report);
    return report;
  });
  recheckChain = next.catch(() => undefined);
  return next.catch(() => undefined);
}

/** Arms the re-check timer while the Harness is active (a nested park or a card changes no `Wake`); else clears it. */
function armRecheck(active: boolean): void {
  if (recheckTimer !== undefined) clearTimeout(recheckTimer);
  recheckTimer = undefined;
  if (!active || !harness) return;
  recheckTimer = setTimeout(() => {
    recheckTimer = undefined;
    void recheckWake();
  }, wakeRecheckMs);
}

/** Resolves with the next `onWake` value that is a park. */
function nextPark(): { promise: Promise<Wake>; cancel: () => void } {
  let listener: (wake: Wake) => void = () => {};
  const promise = new Promise<Wake>(resolve => {
    listener = wake => {
      if (!harnessParked(wake)) return;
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

function booted(): { harness: Harness } {
  if (!harness) throw new Error("not booted");
  return { harness };
}

/** Root's id as Rust and the UI carry it. */
const ROOT_ID = String(ROOT_CONVERSATION_ID);

/**
 * Boots; resolves with the conversation the feed shows (Rust keeps it as its selection), or `null` when none is listed
 * and the default model is unavailable.
 */
export async function boot(cfg: BootConfig): Promise<string | null> {
  if (harness) throw new Error("already booted");
  schedulingPaused = cfg.paused === true;
  pendingModelsAwaited = false;
  wakeRecheckMs = cfg.wakeRecheckMs ?? WAKE_RECHECK_MS;
  // Every shipped built-in and every saved custom provider, usable or not (spec "Registration"); Rust's admission
  // checks and egress decide what is used.
  installOAuthStubs();
  setBuiltinSkills(cfg.builtinSkills ?? []);
  const lists = createModelsStore(() => hostSqliteDatabase(MODELS_DB));
  const set = new ProviderSet({ modelsStore: lists.store });
  closeProviders = async () => {
    set.close();
    await lists.close().catch(() => {});
  };
  set.apply(cfg.providers);
  // Before any extension installs: the `Provider`s the built-ins and installed extensions export are offered to it.
  bindProviders(set);
  setKeyLookup((ext, id) => set.extensionPlaceholder(ext, id));
  const models = set.models;
  debugToolsOn = cfg.debugTools === true;
  failSetProviders = false;
  bootSeen = JSON.stringify(cfg);
  providersSeen = JSON.stringify(cfg.providers);
  // Test-only: a provider of a classifier and an image model, registered as a real one is (codemode `models.*`, Task 5m).
  if (cfg.debugTools === true) models.setProvider(debugModelProvider());
  const registry = createRegistry();
  bootRegistry = registry;
  // First, so a call's leases end before any other extension's hook sees its result.
  registry.install(ApprovalResults);
  // Right after: every later extension's `afterTool` sees a tool result's images fitted to the model's limits
  // (pi-durable README "Tools", `dist/images/fit.d.ts`), whichever tool made them.
  registry.install(createFitImagesExtension(hostImageProcessor));
  // Images stored as references, each request's put back within a budget (Task 11b); right after `fit-images`, so
  // its `afterTool` sees fitted images.
  registry.install(
    createImageBudget(async (path, maxBytes, conversationId) =>
      refitAttachment(path, maxBytes, await configuredModel(conversationId), new VfsExecutionEnv(DEFAULT_CWD), BACKGROUND_CONTEXT),
    ),
  );
  installBuiltin(registry, "fs-tools", fsToolsPkg, FsTools);
  installBuiltin(registry, "request-grant", requestGrantPkg, RequestGrant);
  installBuiltin(registry, "docs", docsPkg, Docs);
  // Right after `docs`, so the system prompt keeps its section order (`docs`, then `skills`, as in plan 1d).
  installBuiltin(registry, "skills", skillsPkg, Skills);
  // No tools and no section (plan 2f Decision 10): installed so its name is reserved like every built-in's.
  installBuiltin(registry, "prompt-templates", promptTemplatesPkg, PromptTemplates);
  installBuiltin(registry, "a2ui", a2uiPkg, A2ui);
  setRenderHistory(readRenderHistory);
  installBuiltin(registry, "user-instructions", userInstructionsPkg, UserInstructions);
  installBuiltin(registry, "fs-search", fsSearchPkg, FsSearch);
  installBuiltin(registry, "web-fetch", webFetchPkg, WebFetch);
  installBuiltin(registry, "ask-user", askUserPkg, AskUser);
  installBuiltin(registry, "past-conversations", pastConversationsPkg, pastConversations);
  // On by default (plan 2c Task 3): every model PiDroid offers is a cloud model.
  installBuiltin(registry, "codemode", codemodePkg, Codemode);
  installBuiltin(registry, "device", devicePkg, device);
  installBuiltin(registry, "calendar", calendarPkg, calendar);
  installBuiltin(registry, "schedule", schedulePkg, Schedule);
  installBuiltin(registry, "conversation-meta", conversationMetaPkg, ConversationMetaExtension);
  installBuiltin(registry, "attachments", attachmentsPkg, Attachments);
  installBuiltin(registry, "extension-install", extensionInstallPkg, ExtensionInstall);
  // `propose_source_change`.
  installBuiltin(registry, "source-edit", sourceEditPkg, SourceEdit);
  // `git`: isomorphic-git on a folder of the file system.
  installBuiltin(registry, "git", gitPkg, git);
  // `github`: pull requests through GitHub's API.
  installBuiltin(registry, "github", githubPkg, github);
  // `ticket_list`, `ticket_show` and `ticket_write`: the tickets of a repository folder, in the wedow/ticket format.
  installBuiltin(registry, "tickets", ticketsPkg, tickets);
  // The conversation's folder, when it is not `/workspace`, and where to put files that outlive it.
  installBuiltin(registry, "working-folder", workingFolderPkg, WorkingFolder);
  // The Tinfoil model provider and `tinfoil_status`.
  installBuiltin(registry, "tinfoil", tinfoilPkg, tinfoil);
  // The MCP servers' section and the wait of `tool_search` and `codemode` for servers not connected (plan 2e Task 6);
  // each server's extension is installed while the runtime runs (`startMcp`).
  installBuiltin(registry, "mcp-http", mcpHttpPkg, McpHttp);
  // The model segment of the status row; its surface is set at the end of `boot` (`declareBuiltinSlots`).
  installBuiltin(registry, "status-line", statusLinePkg, statusLine);
  // The `pidroid.ext-run` task kind (src/runs): taps on extensions' slot surfaces and their commands run their
  // handlers in it (`runExtension`). It is the runtime's, not an extension's, so it is installed with the registry
  // directly.
  registry.install(RunExtension);
  registry.install(ScheduledFailure);
  // Deferred tools cost no context until `tool_search` loads them: it is there whenever a built-in is deferred, whether
  // or not an MCP server is listed (Durable's `tool-search`, `dist/tool-search/tool-search.js`).
  if (registry.snapshot().tools().some(({ tool }) => tool.deferred === true)) registry.install(createToolSearchExtension());
  if (cfg.debugTools === true) registry.install(DebugTools);
  // The gate, after every other `beforeTool`, so it reads the input they left.
  installBuiltin(registry, "approvals", approvalsPkg, Approvals);
  // Last: its `afterTool` runs after every other (hooks run in install order; `fit-images` and `image-budget` change
  // only `output`), stamping the built-ins' results the Harness writes itself (Task 13).
  registry.install(Stamp);
  // Installed extensions (Rust loads them after `boot`, before `resume`) go in before the gate and `Stamp`, which stay
  // last.
  bindRegistry(registry, [Approvals, Stamp]);
  const storage = await SqliteStorage.open(await hostSqliteDatabase(cfg.dbName));
  const telDb = await hostSqliteDatabase(TELEMETRY_DB);
  const tel = await createSqliteTelemetry(telDb, { retentionMs: TELEMETRY_RETENTION_MS });
  const s: HarnessSettings = {
    restartLimit: RESTART_LIMIT,
    // Inputs queued behind a failed run stay in `pi.inbox` until Retry's continue (or the next input) places them
    // (README "Queued inputs after a failed run"); nothing is withdrawn silently.
    afterFailedRun: "keep",
    ...(cfg.retryBaseDelayMs === undefined ? {} : { retry: { baseDelayMs: cfg.retryBaseDelayMs } }),
  };
  let h: Harness;
  try {
    h = await Harness.open(
      storage,
      { models, registry, env: conversationEnv, settings: s, telemetry: tel, onReport, onWake, conversationCreated },
      BACKGROUND_CONTEXT,
    );
  } catch (e) {
    await closeProviders();
    await tel.close().catch(() => {});
    await telDb.close().catch(() => {});
    throw e;
  }
  telemetry = { store: tel, db: telDb };
  settings = s;
  providerSet = set;
  bindModelWait(set);
  bootModels = models;
  setPendingSends((conversation, busy, inbox) => pendingSends(h, conversation, busy, inbox));
  setModelDescriber((provider, modelId) => {
    const m = models.getModel(provider, modelId);
    return m ? { name: m.name, contextWindow: m.contextWindow, images: m.input.includes("image") } : undefined;
  });
  // Open recovers each task left `running` as `pending` with `restarts + 1`; read them before anything (a created
  // conversation included) can enable scheduling, which clears the count once a task progresses.
  bootRestarts = await liveRestarts(h);
  try {
    // Storage of a development build that used root (created it, or listed it) is refused. This assumes
    // pi-durable never creates root by itself (true for 1.6.1 through 1.8.0: only `Harness.root()` does, 1.8.0
    // `dist/harness/harness.js` L252–253, L288–289, the one caller of `createRootConversation`); re-check it on
    // every Pi Durable upgrade, or this refuses every data dir.
    const before = await h.snapshot(ConversationsDoc, BACKGROUND_CONTEXT);
    if (
      (await h.conversation(ROOT_CONVERSATION_ID, BACKGROUND_CONTEXT)) !== undefined ||
      before?.items.some(it => it.id === ROOT_ID)
    ) {
      throw new Error(
        "the agent's storage uses the root conversation (an older layout); clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage) and start again",
      );
    }
    // The stored default, when pi-ai lists its model. Without one (none stored, or one Rust or pi-ai refuses), no
    // conversation is created, by boot or by `createConversation` without a choice; nothing is guessed (spec C5).
    const stored = cfg.default ?? undefined;
    const defaultAvailable = stored !== undefined && (await set.waitForModel(stored.provider, stored.modelId, USER_WAIT_MS));
    agentOptions = {
      ...(defaultAvailable ? resolveChoice(models, stored) : {}),
      ...(cfg.cwd == null ? {} : { cwd: cfg.cwd }),
    };
    harness = h;
    bindHarness(h);
    onGatePark(taskId => void recheckAfterPark(taskId).catch(() => {}));
    feedWindow = cfg.uiWindowMin === undefined ? undefined : { min: cfg.uiWindowMin, max: 2 * cfg.uiWindowMin };
    // Rust's selection (a restarted runtime) wins; else the conversation updated last.
    const listed = async (id: string | undefined): Promise<Conversation | undefined> => {
      if (id === undefined || id === ROOT_ID || !before?.items.some(it => it.id === id)) return undefined;
      try {
        return await h.conversation(conversationIdOf(id), BACKGROUND_CONTEXT);
      } catch {
        return undefined;
      }
    };
    // Every visible conversation is a created one: when no listed row resolves (a fresh data dir, rows lost), a new
    // one is created (its commit makes the list document) and shown; while the default model is unavailable, none is,
    // and nothing is shown until the user picks a model and creates one.
    // A full list takes no new conversation: with no listed row resolving, nothing is shown.
    const mayCreate = defaultAvailable && !listFull(before?.items ?? []);
    const selected =
      (await listed(cfg.conversationId)) ??
      (await listed(newest(before))) ??
      (mayCreate ? await h.conversation(conversationIdOf(await createConversation()), BACKGROUND_CONTEXT) : undefined);
    if (!selected && mayCreate) throw new Error("the new conversation is gone");
    // The list document exists once a conversation is created; without one, made empty so the list can be watched.
    if (!selected) await h.commit(async tx => void (await tx.doc(ConversationsDoc)), BACKGROUND_CONTEXT);
    await watchConversations(h);
    // Conversations without a row are listed once the list is shown: the scan reads every conversation.
    stopRecovery = false;
    recovery = recoverRows(h, BACKGROUND_CONTEXT, () => stopRecovery).catch(e => {
      if (!stopRecovery) console.warn("listing conversations without a row:", e);
    });
    // Settings lists the skills from the start, not only after the first request (plan 2d Task 3); in the background.
    primeSkills();
    // The composer's Prompts list, scanned once in the background (plan 2f Task 2).
    primeTemplates();
    // Lists the configured MCP servers and connects them in the background: a server that is down blocks nothing.
    if (cfg.mcpOff !== true) await startMcp().catch(() => {});
    // Before the no-conversation return: the status row is the app's, not a conversation's. A refusal leaves the row
    // empty and blocks nothing.
    await declareBuiltinSlots().catch(() => {});
    if (!selected) return null;
    await startUiFeed(selected, feedWindow);
    return String(selected.id);
  } catch (e) {
    await stopUiFeed().catch(() => {});
    await endRecovery();
    await unwatchConversations().catch(() => {});
    await stopSkills().catch(() => {});
    await stopTemplates().catch(() => {});
    await stopMcp().catch(() => {});
    harness = undefined;
    bindHarness(undefined);
    onGatePark(undefined);
    armWakeTimer(undefined);
    telemetry = undefined;
    settings = undefined;
    await closeProviders();
    await h.close(BACKGROUND_CONTEXT).catch(() => {});
    await tel.close().catch(() => {});
    await telDb.close().catch(() => {});
    throw e;
  }
}

/** The running scan for conversations without a row (`recoverRows`), and what ends it. */
let recovery: Promise<void> = Promise.resolve();
let stopRecovery = false;

async function endRecovery(): Promise<void> {
  stopRecovery = true;
  await recovery;
}

/** Longest decimal conversation id (a Durable id: a safe integer). */
const MAX_ID_DIGITS = 16;

/** Conversation id `id` (decimal, as Rust and the UI carry it); throws `BadHandle: …` for anything else. */
function conversationIdOf(id: string): ConversationId {
  const n = Number(id);
  if (typeof id !== "string" || id.length > MAX_ID_DIGITS || !/^[0-9]+$/.test(id) || !Number.isSafeInteger(n) || n < 1) {
    throw new Error(`BadHandle: bad conversation id ${JSON.stringify(String(id).slice(0, 64))}`);
  }
  return n as ConversationId;
}

/**
 * Listed conversation `id` (default: the one the feed shows). Throws `NotFound: …` for another (root and task-owned
 * conversations are never listed), `BadHandle: …` for a malformed id.
 */
async function conversationFor(id?: string): Promise<Conversation> {
  const { harness } = booted();
  if (id === undefined) {
    const shown = feedConversation();
    if (!shown) throw new Error("NotFound: no conversation is shown");
    return shown;
  }
  const cid = conversationIdOf(id);
  if (cid === ROOT_CONVERSATION_ID) throw new Error(`NotFound: no conversation ${JSON.stringify(id)}`);
  const list = await harness.snapshot(ConversationsDoc, BACKGROUND_CONTEXT);
  const listed = list?.items.some(it => it.id === String(cid)) === true;
  const conversation = listed ? await harness.conversation(cid, BACKGROUND_CONTEXT) : undefined;
  if (!conversation) throw new Error(`NotFound: no conversation ${JSON.stringify(id)}`);
  return conversation;
}

/**
 * Tells listed conversation `conversationId` what became of a review it proposed (Rust's `review`): a write the model
 * reads on its next turn and that starts none (pi-durable README "Busy Conversations"), placed at the next boundary
 * while a run works, idempotent per `requestId`. `line`, when not empty, shows in the conversation.
 */
export async function noteReview(conversationId: string, requestId: string, text: string, line: string): Promise<void> {
  const conversation = await conversationFor(conversationId);
  const message = { role: "user" as const, content: text, timestamp: Date.now() };
  const entry = { kind: REVIEW_NOTE_KIND, data: (line === "" ? {} : { line }) as { [key: string]: string }, model: [message] };
  await conversation.submit({ type: "write", requestId, entry }, BACKGROUND_CONTEXT);
}

/**
 * A new ownerless conversation, listed by `conversationCreated`; its id. Its agent is the boot options with the provider,
 * model and level of `agent` (Rust passes the user's pick or its stored default on each call: owner answer A1), clamped
 * as `checkAgent` does; without `agent`, the boot default. A model pi-ai does not list for that provider, or no model at
 * all: `ModelUnavailable: <id>` (the user picks another; nothing falls back silently). `folder`, when given, is its
 * `cwd` (Rust checked its form and mount; [checkFolder] checks it is a folder); without one it gets a folder of its own
 * (`conversation-folder.ts`), named in the creating commit, which is the first to know the id.
 */
export async function createConversation(agent?: AgentChoice | null, folder?: string | null): Promise<string> {
  const { harness } = booted();
  const options: AgentChange | undefined = agent == null ? agentOptions : { ...agentOptions, ...(await available(agent)) };
  if (options?.model === undefined) throw new Error("ModelUnavailable: ");
  if (folder != null) await checkFolder(folder);
  const date = await localDate();
  const given = folder ?? options.cwd;
  const c = await harness.createConversation(
    {
      ownership: { kind: "ownerless" },
      agent: options,
      init: async (tx, id) => {
        const cwd = given ?? conversationFolder(date, String(id));
        await configure(tx, id, { cwd });
        if (given == null) await setOwnFolder(tx, String(id), cwd);
      },
    },
    BACKGROUND_CONTEXT,
  );
  return String(c.id);
}

/** Listed conversation `id`'s own folder, made or not; null when it has none. Unknown conversation: `NotFound: …`. */
export async function ownFolder(id: string): Promise<string | null> {
  const conversation = await conversationFor(id);
  const list = await booted().harness.snapshot(ConversationsDoc, BACKGROUND_CONTEXT);
  return list?.items.find(it => it.id === String(conversation.id))?.folder ?? null;
}

/**
 * Throws `invalid: <folder> is not a folder` unless `folder` is an existing directory of the VFS, or a conversation's
 * own folder that is missing: that one is made when it is used.
 */
async function checkFolder(folder: string): Promise<void> {
  const info = await new VfsExecutionEnv(DEFAULT_CWD).fileInfo(String(folder), BACKGROUND_CONTEXT);
  if (info.ok ? info.value.kind === "directory" : info.error.code === "not_found" && isConversationFolder(folder)) return;
  throw new Error(`invalid: ${folder} is not a folder`);
}

/**
 * Sets listed conversation `id`'s folder (its agent `cwd`, Pi Durable's `configure`): tools and sections use it from
 * the conversation's next request. Rust checked the path's form and mount. Refused while a run works (`Busy: …`): Pi
 * Durable reads the folder again for each request and each tool call, so a change would reach a turn under way. Not a
 * folder: `invalid: …`; unknown conversation: `NotFound: …`.
 */
export async function setConversationFolder(id: string, folder: string): Promise<void> {
  const { harness } = booted();
  const conversation = await conversationFor(id);
  const live = await harness.snapshot(LiveDoc, conversation.id, BACKGROUND_CONTEXT);
  if (live?.run !== undefined) throw new Error(BUSY);
  await checkFolder(folder);
  await conversation.configure({ cwd: String(folder) }, BACKGROUND_CONTEXT);
}

function bootedModels(): ReturnType<typeof createModels> {
  if (!bootModels) throw new Error("not booted");
  return bootModels;
}

/** pi-ai's chat models of every provider the runtime has, each with its provider and levels (`chatModels`). */
export function models(): ModelInfo[] {
  return chatModels(bootedModels());
}

/** `resolveChoice(choice)`, but a model pi-ai does not list is `ModelUnavailable: <id>` (a stored choice, not a pick). */
async function available(choice: AgentChoice): Promise<ReturnType<typeof resolveChoice>> {
  if (typeof choice?.modelId === "string" && !(await providerSet?.waitForModel(String(choice.provider), choice.modelId, USER_WAIT_MS))) {
    throw new Error(`ModelUnavailable: ${choice.modelId}`);
  }
  return resolveChoice(bootedModels(), choice);
}

/**
 * Refuses input to `conversation` while its configured model (`pi.agent`, pi-durable `AgentDoc`) is one pi-ai does not
 * list: `ModelUnavailable: <id>`, before anything is admitted, so no run fails inside Durable (`failNoModel`). The user
 * picks another with `configureConversation`. Check 3 of the no-fallback order; Rust ran checks 0–2 first.
 */
async function checkModel(conversation: Conversation): Promise<void> {
  const missing = await unlistedModel(booted().harness, conversation.id, USER_WAIT_MS, BACKGROUND_CONTEXT);
  if (missing !== undefined) throw new Error(`ModelUnavailable: ${missing}`);
}

/** Whether `awaitPendingModels` has run since the runtime booted or the awake cap last paused it. */
let pendingModelsAwaited = false;

/**
 * Waits, up to `BACKGROUND_WAIT_MS` for all of them together, for the models of the conversations with work that is
 * ready to run (`dueConversations`), and of the tasks `answered`, whose answers Rust delivers next. Durable has no hook
 * before it looks up a run's model, so this runs before scheduling is enabled: Rust calls it once per start, after the
 * extensions load (`finish_parts`), and `resume` when the awake cap lifts. After a Stop that had to restart the runtime,
 * the stopped conversation's abort has enabled scheduling already (`abortAfterDiscard`), so the other conversations' work
 * does not wait there. Work whose model is still missing runs and ends `no_model`, which the user can retry.
 */
export async function awaitPendingModels(answered: readonly string[] = []): Promise<void> {
  const { harness } = booted();
  const due = dueConversations(await harness.inspect(BACKGROUND_CONTEXT), Date.now(), new Set(answered));
  await Promise.all([...due].map(id => unlistedModel(harness, id, BACKGROUND_WAIT_MS, BACKGROUND_CONTEXT)));
  pendingModelsAwaited = true;
}

/**
 * Listed conversation `id`'s provider, model and level as Durable's `pi.agent` holds them (plan 2g Decision 4), or `null`
 * while it has no model; the level defaults to `off` as Durable's does. Rust uses it only to pick a refusal (C19).
 * Unknown conversation: `NotFound: …`.
 */
export async function conversationAgent(id: string): Promise<AgentChoice | null> {
  const { harness } = booted();
  const conversation = await conversationFor(id);
  const state = await harness.snapshot(AgentDoc, conversation.id, BACKGROUND_CONTEXT);
  const ref = state?.model;
  if (!ref) return null;
  return { provider: ref.provider, modelId: ref.modelId, thinkingLevel: state?.thinkingLevel ?? "off" };
}

/**
 * Test-only: sets conversation `id`'s stored model to `modelId` of `provider` (default: the conversation's provider, else
 * the default's) unchecked, as a model pi-ai later dropped would be.
 */
export async function debugConfigureModel(id: string, modelId: string, provider_?: string): Promise<void> {
  const conversation = await conversationFor(id);
  const provider = provider_ ?? (await conversationAgent(id))?.provider ?? agentOptions?.model?.provider;
  if (provider === undefined) throw new Error("invalid: no provider to keep");
  await conversation.configure({ model: { provider, modelId } }, BACKGROUND_CONTEXT);
}

/**
 * Test-only: a new ownerless conversation (listed by `conversationCreated`) with the boot options but no model, as
 * check 0 of the no-fallback order meets it (Rust's `admit_model`). Its id.
 */
export async function debugCreateModelless(): Promise<string> {
  debugOnly();
  const { harness } = booted();
  const { model: _model, ...rest } = agentOptions ?? {};
  const c = await harness.createConversation({ ownership: { kind: "ownerless" }, agent: rest }, BACKGROUND_CONTEXT);
  return String(c.id);
}

/**
 * Whether `boot` ran with `debugTools`. The provider debug exports (`debugFailSetProviders`, `debugCreateModelless`,
 * `debugBootConfig`, `debugConfiguredModel`) are refused otherwise ([`debugOnly`]), so a release runtime answers none.
 */
let debugToolsOn = false;

/** Throws `invalid: debug only` unless `boot` ran with `debugTools`. */
function debugOnly(): void {
  if (!debugToolsOn) throw new Error("invalid: debug only");
}
/** Test-only (`debugFailSetProviders`): `setProviders` throws before changing anything. */
let failSetProviders = false;
/** The boot config and the latest provider list as the runtime received them (`debugBootConfig`). */
let bootSeen: string | undefined;
let providersSeen: string | undefined;

/**
 * Makes the registered providers `list` (Rust `Registry::boot_providers`), live: Rust calls it after every key or
 * custom provider change (`Agent::apply_providers`, spec C4). A request already sent is unaffected; a turn's next request
 * resolves the new auth. Rust's routes and bindings are replaced first, so a failure here still leaves egress enforcing
 * the change.
 */
export function setProviders(list: BootProvider[]): void {
  if (!providerSet) throw new Error("not booted");
  if (failSetProviders) throw new Error("debug: setProviders fails");
  providerSet.apply(list);
  providersSeen = JSON.stringify(list);
}

/**
 * Refreshes provider `id`'s model list and resolves when it is done (`ProviderSet.refreshNow`): the Settings > Providers
 * button. Rejects with the provider's error when the fetch failed; its previous list stays.
 */
export async function refreshProviderModels(id: string): Promise<void> {
  if (!providerSet) throw new Error("not booted");
  await providerSet.refreshNow(String(id));
}

/** The ids of the registered providers whose model list can be fetched again (`refreshProviderModels` accepts them). */
export async function refreshableProviders(): Promise<string[]> {
  return providerSet ? providerSet.refreshable() : [];
}

/** Test-only (`BootConfig.debugTools`): makes `setProviders` throw (`on`) or work again. */
export function debugFailSetProviders(on: boolean): void {
  debugOnly();
  failSetProviders = on === true;
}

/** Test-only: the boot config and the latest `setProviders` list, as JSON text, as the runtime received them. */
export function debugBootConfig(): { boot: string | null; providers: string | null } {
  debugOnly();
  return { boot: bootSeen ?? null, providers: providersSeen ?? null };
}

/** `choice` as `configureConversation` would apply it (Rust stores the Settings default this way). */
export function checkAgent(choice: AgentChoice): AgentChoice {
  const c = resolveChoice(bootedModels(), choice);
  return { provider: c.model.provider, modelId: c.model.modelId, thinkingLevel: c.thinkingLevel };
}

/**
 * Sets listed conversation `id`'s model and thinking level with pi-durable's `Conversation.configure` (README
 * "Per-Conversation Agent": stored in `pi.agent` in one commit; "a change applies from the next request", so a run
 * parked on an approval goes on and its next request uses it). Resolves the applied pair (`checkAgent`). Unknown model:
 * `UnknownModel: <id>`; unknown conversation: `NotFound: …`.
 */
export async function configureConversation(id: string, change: AgentChoice): Promise<AgentChoice> {
  const conversation = await conversationFor(id);
  const c = resolveChoice(bootedModels(), change);
  await conversation.configure(c, BACKGROUND_CONTEXT);
  return { provider: c.model.provider, modelId: c.model.modelId, thinkingLevel: c.thinkingLevel };
}

/** Makes the UI feed show listed conversation `id` (its pushes carry that id). Unknown id: `NotFound: …`. */
export function selectConversation(id: string): Promise<void> {
  // One step of the feed's queue: overlapping selections run in call order, the last one wins.
  return switchUiFeed(() => conversationFor(id), feedWindow);
}

/** Renames, pins and/or archives listed conversation `id`. Unknown id: `NotFound: …`. */
export async function setConversationMeta(id: string, patch: MetaPatch): Promise<void> {
  const { harness } = booted();
  const cid = String(conversationIdOf(id));
  const p = patch ?? {};
  await harness.commit(
    tx =>
      setMeta(tx, cid, {
        ...(typeof p.title === "string" ? { title: p.title } : {}),
        ...(typeof p.pinned === "boolean" ? { pinned: p.pinned } : {}),
        ...(typeof p.archived === "boolean" ? { archived: p.archived } : {}),
      }),
    BACKGROUND_CONTEXT,
  );
}

/** The most conversations a search of the Chats list returns. */
const MAX_SEARCH_HITS = 50;
/** The number of the newest search; an older one stops. */
let newestSearch = 0;

/** The most matching messages one answer for a conversation holds. */
const MATCH_PAGE = 20;

const queryWords = (query: string): string[] => query.split(/\s+/).filter(word => word !== "");

/**
 * The message half of the Chats list's search (the list matches titles itself): the conversations with one message
 * holding every word of `query`, whether or not their title does, each with the latest such message's excerpt and
 * entry id and how many other entries match (`searchMessages`, which says when the excerpt is empty). The user's own
 * search, so nothing is redacted. A newer search ends an older one. `partial`: some conversations or some history are
 * left out.
 */
export async function searchConversations(query: string): Promise<{
  hits: { id: string; who: string; excerpt: string; entryId: string; others: number; uncounted: boolean }[];
  partial: boolean;
}> {
  const mine = ++newestSearch;
  const { hits, partial } = await searchMessages(booted().harness, queryWords(query), BACKGROUND_CONTEXT, {
    limit: MAX_SEARCH_HITS,
    superseded: () => mine !== newestSearch,
  });
  return {
    hits: hits.map(({ conversation, entryId, ...hit }) => ({ id: conversation.id, ...hit, entryId: String(entryId) })),
    partial,
  };
}

/**
 * The matches of a search's `query` in listed conversation `id` older than entry `before`, newest first, a page at a
 * time (`matchesBefore`). A newer search ends it.
 */
export async function conversationMatches(
  query: string,
  id: string,
  before: string,
): Promise<{ matches: { who: string; excerpt: string; entryId: string }[]; next?: string }> {
  const search = newestSearch;
  const { matches, next } = await matchesBefore(
    booted().harness,
    queryWords(query),
    String(conversationIdOf(id)),
    Number(before) as EntryId,
    BACKGROUND_CONTEXT,
    { limit: MATCH_PAGE, superseded: () => search !== newestSearch },
  );
  return {
    matches: matches.map(match => ({ ...match, entryId: String(match.entryId) })),
    ...(next === undefined ? {} : { next: String(next) }),
  };
}

/**
 * The UI's "Show older messages": the `limit` newest feed entries of conversation `conversationId` (default: the one
 * the feed shows) before entry `id`, oldest first, and whether more exist.
 */
export async function entriesBefore(
  id: string,
  limit: number,
  conversationId?: string,
): Promise<{ entries: FeedEntry[]; more: boolean }> {
  const conversation = await conversationFor(conversationId);
  return entriesBeforeIn(conversation, id, limit);
}

/** The `limit` feed entries of conversation `conversationId` after entry `id`, oldest first, and whether more exist. */
export async function entriesAfter(
  id: string,
  limit: number,
  conversationId?: string,
): Promise<{ entries: FeedEntry[]; more: boolean }> {
  const conversation = await conversationFor(conversationId);
  return entriesAfterIn(conversation, id, limit);
}

/** A piece of the whole text of an item of conversation `conversationId` (`ui-feed.ts` `entryTextIn`). */
export async function entryText(
  conversationId: string,
  entryIds: string[],
  callId: string | null | undefined,
  offset: number,
): Promise<{ text: string; next?: number }> {
  const conversation = await conversationFor(conversationId);
  return entryTextIn(conversation, entryIds, callId ?? undefined, offset);
}

/**
 * Listed conversation `conversationId` as one Markdown file (plan 2f Task 4, spec "Markdown export"): every raw entry,
 * paged ascending (`export-md.ts` `exportPages`), under its list title (`Conversation` when empty) and its configured
 * model (`pi.agent`, as `shapeAgent` reads it; `unknown` when none). `exportedAt`: the phone's local time,
 * `yyyy-mm-dd hh:mm` (Rust checks the shape). Unknown conversation: `NotFound: …`; past 8 MiB: `LimitExceeded: …`.
 */
export async function exportMarkdown(conversationId: string, exportedAt: string): Promise<{ title: string; markdown: string }> {
  const { harness } = booted();
  const conversation = await conversationFor(conversationId);
  const list = await harness.snapshot(ConversationsDoc, BACKGROUND_CONTEXT);
  const row = list?.items.find(it => it.id === String(conversation.id));
  const title = row && row.title.trim() !== "" ? row.title : "Conversation";
  const agent = await harness.snapshot(AgentDoc, conversation.id, BACKGROUND_CONTEXT);
  const modelId = agent?.model?.modelId ?? "unknown";
  const markdown = await exportPages({ title, modelId, exportedAt: String(exportedAt) }, (limit, cursor: Cursor | undefined) =>
    conversation.entries({ order: "ascending" }, limit, cursor, BACKGROUND_CONTEXT),
  );
  return { title, markdown };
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
 * Conversation `conversationId`'s model (`pi.agent`), else the stored default's (boot's `agentOptions`), for image
 * limits (plan 2g C10, superseding preflight Q11): providers' limits differ. `undefined` when pi-ai lists neither.
 */
async function configuredModel(conversationId?: string) {
  let ref = agentOptions?.model;
  if (conversationId !== undefined && harness) {
    try {
      const state = await harness.snapshot(AgentDoc, conversationIdOf(conversationId), BACKGROUND_CONTEXT);
      ref = state?.model ?? ref;
    } catch {
      // An unknown conversation keeps the default's limits.
    }
  }
  return ref ? bootModels?.getModel(ref.provider, ref.modelId) : undefined;
}

/** Test-only: the model whose image limits conversation `id` gets ([`configuredModel`]), or `null`. */
export async function debugConfiguredModel(id: string): Promise<{ provider: string; id: string } | null> {
  debugOnly();
  const m = await configuredModel(id);
  return m ? { provider: m.provider, id: m.id } : null;
}

/**
 * Submits user input to listed conversation `conversationId` (default: the one shown), idempotent per `requestId` there:
 * `answered` once it settles, `parked` once that conversation is parked (`isParked` on its own `pi.live`, F11) while
 * the submission is unsettled. An unanswered submission throws `Unanswered: …`; an unknown conversation `NotFound: …`.
 *
 * The admission and the list's title and `updatedMs`, and the end of an archived conversation's archiving, are one
 * commit (`Conversation.admit`, pi-durable README "Busy Conversations", example 34): both are stored or neither is.
 * Input admitted behind a parked run queues in Durable's inbox and changes nothing the watch would report, so the
 * conversation's live state right after the commit is checked first; a resubmitted `requestId` that has already settled
 * reports its outcome instead.
 *
 * With `skill` (plan 2d Task 4: a skill chosen in the composer, owner answer 6), the message is upstream's skill block
 * followed by the typed text (`invocationContent`: `NotFound: no skill named <name> is on` unless it is on now;
 * `LimitExceeded: …` past `MAX_INVOKE_BYTES`), then the attachments' lines and images as without one, and the entry is
 * `pidroid.user-input` with `data.skill`. The block is built before the commit, as attachments are fitted, and stored
 * in the admitted entry: a replay or a resumed run sends that entry, never reads the skill again.
 *
 * With `template` (plan 2f Task 2: a prompt template picked in the composer), the typed text is first replaced by the
 * template's expansion with it (`expandTemplate` over `/files/prompts/<template>.md` read now: `NotFound: no prompt
 * named <name>` when it is not there; `LimitExceeded: the prompt expands to <n> bytes; at most 262144`), and with a
 * skill too the expansion follows the skill block in the place of its arguments (spec "Prompt templates": upstream
 * expands a skill command before a template, `agent-session.js` L1782-1784). The entry then carries
 * `data.template: {name}`. The list title is the typed text when not blank, else `Prompt: <name>`, else
 * `Skill: <name>`.
 */
export async function submit(
  text: string,
  requestId: string,
  conversationId?: string,
  attachments?: string[],
  skill?: string | null,
  template?: string | null,
): Promise<SubmitOutcome> {
  return awaitSend(await admitSend(text, requestId, conversationId, attachments, skill, template));
}

/** The newest admission of each conversation, settled or not: sends are admitted one at a time, in call order. */
const admissions = new Map<string, Promise<unknown>>();
/** How often each conversation has been stopped. */
const stopCounts = new Map<string, number>();

/** An admitted composer send: what `awaitSend` waits for. */
export type Admitted = { conversationId: string; submissionId: string };

/** Waits for an admitted send as `submit` does. */
export async function awaitSend(admitted: Admitted): Promise<SubmitOutcome> {
  const conversation = await conversationFor(admitted.conversationId);
  const submission = await booted().harness.submission(Number(admitted.submissionId) as unknown as SubmissionId, BACKGROUND_CONTEXT);
  if (!submission) throw new Error(`Unanswered: submission ${admitted.submissionId} is gone`);
  return outcomeOf(conversation, submission, true);
}

/**
 * `submit`'s first half: everything up to and including the admission commit, which also records the send as composed
 * ([`prepareSend`]). Rust calls it and `awaitSend` apart, so that it knows when the message is stored.
 */
export function admitSend(
  text: string,
  requestId: string,
  conversationId?: string,
  attachments?: string[],
  skill?: string | null,
  template?: string | null,
): Promise<Admitted> {
  const key = conversationId ?? "";
  const stops = stopCounts.get(key) ?? 0;
  // A send still being prepared when Stop is tapped is refused, so it stays in the composer instead of starting a run.
  const checkStopped = () => {
    if ((stopCounts.get(key) ?? 0) !== stops) throw new Error("Stopped: the message was not sent");
  };
  const run = () => admitNow(checkStopped, text, requestId, conversationId, attachments, skill, template);
  const admitted = (admissions.get(key) ?? Promise.resolve()).then(run, run);
  admissions.set(key, admitted.catch(() => {}));
  return admitted;
}

async function admitNow(
  checkStopped: () => void,
  text: string,
  requestId: string,
  conversationId?: string,
  attachments?: string[],
  skill?: string | null,
  template?: string | null,
): Promise<Admitted> {
  const { harness } = booted();
  if (typeof text !== "string") throw new Error("invalid: text must be a string");
  const paths = attachments ?? [];
  if (!Array.isArray(paths) || paths.some(p => typeof p !== "string")) throw new Error("invalid: attachments must be paths");
  if (skill != null && (typeof skill !== "string" || skill === "")) throw new Error("invalid: skill must be a name");
  if (template != null && (typeof template !== "string" || template === "")) {
    throw new Error("invalid: template must be a name");
  }
  const conversation = await conversationFor(conversationId ?? undefined);
  await checkModel(conversation);
  // Built before the commit (it reads files and prepares images), as example 47 fits before it submits.
  let typed = text;
  if (template != null) {
    typed = expandTemplate((await templateContent(template, BACKGROUND_CONTEXT)).content, text);
    const bytes = new TextEncoder().encode(typed).length;
    if (bytes > MAX_EXPANDED_BYTES) {
      throw new Error(`LimitExceeded: the prompt expands to ${bytes} bytes; at most ${MAX_EXPANDED_BYTES}`);
    }
  }
  if (skill != null) typed = await invocationContent(skill, typed, BACKGROUND_CONTEXT);
  let content: UserInput = typed;
  let entry: InputEntry | undefined;
  if (paths.length > 0 || skill != null || template != null) {
    if (paths.length > 0) {
      content = await userContent(typed, paths, await configuredModel(String(conversation.id)), new VfsExecutionEnv(DEFAULT_CWD), BACKGROUND_CONTEXT);
    }
    entry = {
      kind: USER_INPUT_KIND,
      data: {
        attachments: [...paths],
        ...(skill == null ? {} : { skill: { name: skill } }),
        ...(template == null ? {} : { template: { name: template } }),
      },
    };
  }
  const title =
    text.trim() !== "" ? text : template != null ? `Prompt: ${template}` : skill != null ? `Skill: ${skill}` : text;
  const send = await prepareSend(harness, conversation, {
    text,
    attachments: [...paths],
    ...(skill == null ? {} : { skill }),
    ...(template == null ? {} : { template }),
  });
  const id = await harness.commit(async tx => {
    checkStopped();
    // Documents may be written before and after the admission; table writes may not come before it.
    await touch(tx, String(conversation.id), title);
    await unarchive(tx, String(conversation.id));
    const id = await conversation.admit(tx, { type: "input", content, requestId, ...(entry ? { entry } : {}) });
    await send.record(tx, id);
    return id;
  }, BACKGROUND_CONTEXT);
  return { conversationId: String(conversation.id), submissionId: String(id) };
}

/** Take back: withdraws waiting send `sendId` of listed conversation `id`; false when it has already been placed. */
export async function takeBack(id: string, sendId: string): Promise<boolean> {
  const conversation = await conversationFor(id);
  const taken = await takeBackSend(booted().harness, conversation, sendId);
  await refreshUiFeed(id);
  return taken;
}

/** The withdrawn sends of listed conversation `id`, in full and in send order: what goes back into its composer. */
export async function withdrawnSends(id: string): Promise<PendingSend[]> {
  const conversation = await conversationFor(id);
  return (await pendingSends(booted().harness, conversation, false)).filter(s => s.state === "returned");
}

/** Forgets the sends the composer has taken back into the draft of listed conversation `id`. */
export async function forgetWithdrawn(id: string, sendIds: string[]): Promise<void> {
  await forgetSends(booted().harness, await conversationFor(id), sendIds);
  await refreshUiFeed(id);
}

/**
 * Conversation `conversationId`'s earlier renders, as `render_ui` rebuilds its canvas from them (`setRenderHistory`):
 * `renderHistoryOf` its newest `RENDER_HISTORY_ENTRIES` entries, paged newest first until `RENDER_HISTORY_BYTES` is
 * reached (`pagedRenderHistory`, Final I3).
 */
async function readRenderHistory(conversationId: string, context: Context): Promise<AgentToRendererMessage[][]> {
  const { harness } = booted();
  const conversation = await harness.conversation(conversationIdOf(conversationId), context);
  if (!conversation) return [];
  return pagedRenderHistory<Cursor>((want, cursor) =>
    conversation.entries({ order: "descending" }, want, cursor, context),
  );
}

/**
 * The entry kinds of user-side inputs: the user's own, a surface's action and error turns, and the scheduled entries
 * (a delivered prompt, a reminder's notice).
 */
export const USER_SIDE = new Set<string>([
  UserEntry.kind,
  USER_INPUT_KIND,
  UI_ACTION_KIND,
  UI_ERROR_KIND,
  SCHEDULED_INPUT_KIND,
  SCHEDULED_NOTICE_KIND,
]);
/** How many of a conversation's newest entries the error-turn check reads. */
const ERROR_CHECK_ENTRIES = 100;

/**
 * What the error-turn check reads of `conversation`: its user-side inputs among its newest `ERROR_CHECK_ENTRIES`
 * entries, oldest first, then those still queued in `pi.inbox` (a surface's errors arrive while the run that drew it
 * goes on); and the newest `render_ui` call among those entries that drew `surfaceKey`.
 */
async function errorContext(
  conversation: Conversation,
  surfaceKey: string,
): Promise<{ inputs: UserSideInput[]; latestRender: string | undefined }> {
  const { harness } = booted();
  const page = await conversation.entries({ order: "descending" }, ERROR_CHECK_ENTRIES, undefined, BACKGROUND_CONTEXT);
  const placed = page.items.filter(e => USER_SIDE.has(e.kind)).map(e => ({ kind: e.kind, data: e.data })).reverse();
  const inbox = await harness.snapshot(InboxDoc, conversation.id, BACKGROUND_CONTEXT);
  const queued = (inbox?.items ?? []).flatMap(it =>
    it.mode === "write" ? [] : [{ kind: it.entry?.kind ?? UserEntry.kind, data: it.entry?.data }],
  );
  return { inputs: [...placed, ...queued], latestRender: latestRenderOf(page.items, surfaceKey) };
}

/** Admissions of surface messages, one at a time, so each error-turn check sees the inputs admitted before it. */
let uiAdmissions: Promise<unknown> = Promise.resolve();

/**
 * Submits renderer message `message` (an A2UI v1.0 `ActionMessage` or `ErrorMessage`, checked by Rust) from surface
 * `surfaceKey` (an error: as render `renderId`, a `render_ui` result's entry id, drew it) to listed conversation `conversationId`
 * (`null`: the one shown) as a turn ([`uiTurn`]: upstream's renderer→agent path, framed
 * as data), queued as a follow-up while a run works (pi-durable README "Busy Conversations"), idempotent per
 * `requestId`; waits like `submit`. `dropped`: no turn, for a message the processor refuses or answers itself, and
 * for an error `errorTurnAllowed` refuses (a stale render, one already reported, past the cap).
 */
export async function submitUiMessage(
  conversationId: string | null,
  surfaceKey: string,
  message: unknown,
  requestId: string,
  renderId?: string | null,
): Promise<SubmitOutcome | Dropped> {
  const { harness } = booted();
  if (typeof surfaceKey !== "string" || typeof requestId !== "string") throw new Error("invalid: bad arguments");
  const conversation = await conversationFor(conversationId ?? undefined);
  await checkModel(conversation);
  const turn = await uiTurn(surfaceKey, message, typeof renderId === "string" ? renderId : "");
  if (turn === undefined) return { status: "dropped" };
  const admit = async (): Promise<Submission | undefined> => {
    if (turn.entry.kind === UI_ERROR_KIND) {
      const { inputs, latestRender } = await errorContext(conversation, surfaceKey);
      if (!errorTurnAllowed(inputs, latestRender, turn.entry.data)) return undefined;
    }
    const id = await harness.commit(async tx => {
      const shown = turn.entry.kind === UI_ACTION_KIND ? (turn.entry.data.userMessage ?? `Action: ${turn.entry.data.name}`) : "";
      await touch(tx, String(conversation.id), shown);
      return conversation.admit(tx, {
        type: "input",
        content: turn.content,
        entry: turn.entry,
        whenBusy: "followUp",
        requestId,
      });
    }, BACKGROUND_CONTEXT);
    return harness.submission(id, BACKGROUND_CONTEXT);
  };
  const next = uiAdmissions.then(admit, admit);
  uiAdmissions = next.catch(() => {});
  const submission = await next;
  if (submission === undefined) return { status: "dropped" };
  return outcomeOf(conversation, submission);
}

/**
 * Starts a run of an extension handler (src/runs, spec §5.6 "One runner task") in listed conversation
 * `conversationId`: `request` is Rust's `RunRequest` (a tap on a slot surface, or a command) with the extension's
 * version, `routeToken` the route Rust recorded for it, which the run's gate presents. Resolves with the run's task id
 * as soon as the task is stored, without waiting for the handler; Rust shows what the run reports. A run is a user's
 * action, as a submit is: it starts the scheduler (a no-op once started). `NotFound: …` for an unlisted conversation,
 * `invalid: …` for a malformed request.
 */
export async function runExtension(
  conversationId: string,
  request: unknown,
  routeToken: string,
): Promise<{ taskId: string }> {
  const { harness } = booted();
  if (typeof routeToken !== "string" || routeToken === "") throw new Error("invalid: a run needs its route token");
  const r = runRequest(request);
  const conversation = await conversationFor(conversationId);
  const taskId = await startRun(harness, conversation.id, r, routeToken);
  harness.resume();
  return { taskId: String(taskId) };
}

/**
 * Delivers the answer to run `taskId`'s dialog `n` (src/runs' `answerRun`): `action` is the tapped component's action
 * (`{name, context}`), or `null` for a cancel. Rust checked that the dialog is the one its conversation shows. Returns
 * Durable's result (`delivered`, `duplicate`, `closed`, `not_found`); an error means that nothing was stored, so nothing
 * may fail after the answer is stored. Answering starts the scheduler itself, as a submit does. The task may be a tool
 * call, whose turn goes on to a model request: its model is waited for first, as for an approval (`deliverApproval`).
 * `exchange`: the entry that tells a tool's question and this answer in the chat, stored with the answer.
 */
export async function answerRun(
  taskId: string,
  n: number,
  action: unknown,
  modelAwaited?: boolean,
  exchange?: Exchange | null,
): Promise<string> {
  booted();
  const id = Number(taskId);
  if (!Number.isSafeInteger(id) || id < 1) throw new Error("invalid: a run's task id is a positive integer");
  let answer: { value?: { name: string; context: Record<string, unknown> }; cancelled: boolean } = { cancelled: true };
  if (action !== null) {
    const a = action as { name?: unknown; context?: unknown };
    if (typeof a !== "object" || typeof a.name !== "string") throw new Error("invalid: an answer is an action with a name");
    const context = a.context !== null && typeof a.context === "object" && !Array.isArray(a.context) ? a.context : {};
    answer = { value: { name: a.name, context: context as Record<string, unknown> }, cancelled: false };
  }
  if (modelAwaited !== true) await awaitTaskModel(String(id));
  const { harness } = booted();
  return answerRunTask(harness, id as TaskId, n, answer, exchange ?? undefined);
}

/**
 * Aborts runs `taskIds` (Rust's: their extension was turned off or replaced, or Stop) with upstream
 * `Harness.abortTask()`; their abort handlers end their leases. An unknown or ended one is skipped.
 */
export async function abortRuns(taskIds: string[]): Promise<void> {
  const { harness } = booted();
  for (const t of taskIds) {
    try {
      await harness.abortTask(Number(t) as TaskId, BACKGROUND_CONTEXT);
    } catch {
      // Gone already (`Task <id> does not exist`).
    }
  }
}

/**
 * The live tool calls, for Rust's sweep of their dialogs at boot: each one's task id, and whether it sleeps on a
 * dialog's answer.
 */
export async function liveToolCalls(): Promise<{ taskId: string; asking: boolean }[]> {
  const { harness } = booted();
  const { tasks } = await harness.inspect(BACKGROUND_CONTEXT);
  return tasks
    .filter(t => t.record.kind === ToolTask.definition.name && t.record.state.status !== "terminal")
    .map(t => {
      const state = t.record.state;
      const signals = state.status === "sleeping" ? JSON.stringify(state.signals ?? []) : "";
      return { taskId: String(t.record.id), asking: signals.includes(UiAnswerSignal.name) };
    });
}

/**
 * The live `pidroid.ext-run` tasks, for Rust's sweep at boot: each one's task id, extension and version, and whether it
 * sleeps (on a dialog).
 */
export async function liveRuns(): Promise<{ taskId: string; ext: string; version: string; sleeping: boolean }[]> {
  const { harness } = booted();
  const { tasks } = await harness.inspect(BACKGROUND_CONTEXT);
  return tasks
    .filter(t => t.record.kind === EXT_RUN_TASK && t.record.state.status !== "terminal")
    .map(t => {
      const r = (t.record.input as { request?: { ext?: unknown; version?: unknown } }).request;
      return {
        taskId: String(t.record.id),
        ext: String(r?.ext ?? ""),
        version: String(r?.version ?? ""),
        sleeping: t.state.kind === "sleeping",
      };
    });
}

/**
 * Waits for `submission` to `conversation`: `answered` once it settles, `parked` once that conversation is parked
 * (`isParked` on its own `pi.live`, F11, with the tasks blocked on a card, plan 2c Task 6) while it is unsettled; an
 * unanswered one throws `Unanswered: …`. A host call that starts waiting on a card changes no `pi.live` (its slot stays
 * `running`), so the latest value is checked again on each `waitingChanged` too.
 */
async function outcomeOf(conversation: Conversation, submission: Submission, composed = false): Promise<SubmitOutcome> {
  const { harness } = booted();
  const live = await harness.watchDoc(LiveDoc, conversation.id, BACKGROUND_CONTEXT);
  // Cancelled once parked, so the wait does not linger.
  const wait = withCancel(BACKGROUND_CONTEXT);
  let stopChecks = () => {};
  try {
    let parked: () => void = () => {};
    const park = new Promise<{ parked: true }>(resolve => {
      parked = () => resolve({ parked: true });
    });
    if (live) {
      if (isParked(live.value as Readonly<LiveState>, waitingTasks, rerunningCalls())) {
        const { status } = await submission.status(BACKGROUND_CONTEXT);
        if (status !== "done" && status !== "unanswered") return { status: "parked" };
      }
      let latest = live.value as Readonly<LiveState>;
      const check = () => {
        if (isParked(latest, waitingTasks, rerunningCalls())) parked();
        // A message queued behind a run that failed waits for Retry or Take back, not for this call.
        else if (composed && latest.run === undefined && latest.runFailure !== undefined) {
          void submission.status(BACKGROUND_CONTEXT).then(
            record => {
              if (record.status === "queued") parked();
            },
            () => {},
          );
        }
      };
      waitingListeners.add(check);
      if (composed) check();
      stopChecks = () => waitingListeners.delete(check);
      live.start(async call => {
        if (call.kind !== "value") return;
        latest = call.value as Readonly<LiveState>;
        check();
      });
    }
    const outcome = await Promise.race([submission.wait(wait.context).then(settled => ({ settled })), park]);
    if ("parked" in outcome) return { status: "parked" };
    if (outcome.settled.status === "unanswered") {
      // Never in the transcript: it goes back to the composer, so this is no failure.
      if (composed && outcome.settled.entry === undefined && outcome.settled.reason === "aborted") {
        return { status: "withdrawn" };
      }
      const cause = outcome.settled.reason === "model_error" ? await lastModelError(conversation) : undefined;
      throw new Error(`Unanswered: ${outcome.settled.reason}${cause ? `: ${cause}` : ""}`);
    }
    return { status: "answered" };
  } finally {
    stopChecks();
    wait.cancel();
    await live?.stop().catch(() => {});
  }
}

/** Why a run ended that the conversation page and the Inbox offer to retry: crashes or a fault (Task 12). */
const RETRYABLE = new Set<string>(["interrupted", "restart_limit", "faulted"]);

/**
 * Retries listed conversation `conversationId`'s failed run, as pi-durable's README "Busy Conversations" does: when
 * its `pi.live` has no run and a `runFailure`, submits `{type: "continue"}` (idempotent per `requestId`), which places
 * the inputs kept in `pi.inbox` (`afterFailedRun: "keep"`) first, and waits like `submit`. Throws `Busy: …` while a
 * run works, `Nothing to retry` without a failure, `NotFound: …` for an unlisted conversation.
 */
export async function retryConversation(conversationId: string, requestId: string): Promise<SubmitOutcome> {
  const { harness } = booted();
  if (typeof requestId !== "string") throw new Error("invalid: requestId must be a string");
  const conversation = await conversationFor(conversationId);
  await checkModel(conversation);
  const live = await harness.snapshot(LiveDoc, conversation.id, BACKGROUND_CONTEXT);
  if (live?.run !== undefined) throw new Error(BUSY);
  if (live?.runFailure === undefined) throw new Error("Nothing to retry");
  let submission: Submission;
  try {
    submission = await conversation.submit({ type: "continue", requestId }, BACKGROUND_CONTEXT);
  } catch (e) {
    if (e instanceof ConversationBusy) throw new Error(BUSY);
    throw e;
  }
  return outcomeOf(conversation, submission);
}

const BUSY = "Busy: the conversation is busy";

/**
 * For a `task_interrupted` or `task_faulted` report naming listed conversation `c`: when `c`'s run ended with a
 * retryable `runFailure` (Durable reports a crash-looping run as `task_interrupted` on `pi.generation`, after the commit
 * that records it), tells Rust (`run_failed`), which adds one Inbox notice per failed run. Anything else (a crash-looping
 * tool, whose run goes on) adds nothing.
 */
async function reportRunFailure(r: ReportInfo): Promise<void> {
  if (r.kind !== "task_interrupted" && r.kind !== "task_faulted") return;
  const conversationId = String(r.task.conversationId);
  const conversation = await conversationFor(conversationId);
  const live = await booted().harness.snapshot(LiveDoc, conversation.id, BACKGROUND_CONTEXT);
  const failure = live?.runFailure;
  if (live?.run !== undefined || failure === undefined || !RETRYABLE.has(failure.reason)) return;
  await hostCall("run_failed", { conversationId, taskId: String(failure.taskId), reason: failure.reason });
}

/**
 * For a repeated fault of an installed extension's task (`task_faulted` or `task_interrupted` with `restart_limit`,
 * whose `extension` names the extension that installed the task's definition: pi-durable `ReportInfo`, `dist/types.d.ts`;
 * built-in tasks, tool calls among them, carry none): tells Rust (`ext_faulted`), which keeps the name only if it is
 * an installed active extension and adds a notice that can turn it off (spec §7.10 step 5). Built-ins are never sent.
 */
async function reportExtensionFault(r: ReportInfo): Promise<void> {
  if (r.kind !== "task_faulted" && r.kind !== "task_interrupted") return;
  if (r.reason !== "restart_limit" || r.extension === undefined || !isInstalledExtension(r.extension)) return;
  await hostCall("ext_faulted", { extension: r.extension, taskId: String(r.task.id) });
}

/** Test-only: what `onReport` does with report `r` about a run failure or an extension's fault, awaited. */
export async function debugReport(r: ReportInfo): Promise<void> {
  await reportExtensionFault(r);
  await reportRunFailure(r);
  await failEndedRun(booted().harness, r);
}

/**
 * Enables scheduling and resolves once nothing can run: the Harness is idle or parked, or it waits only on the user
 * (`isWaitingOnUser`, plan 2c Task 7: a host call waiting on a card keeps its call running, so the Harness's own wake
 * stays active). Resolves with the report (`recheckWake`). `onWake` reports changes only, so the current value is
 * checked first.
 */
export async function resume(): Promise<ReportedWake> {
  const { harness } = booted();
  // Paused by the awake cap: refused; what the Harness needs is answered as it stands.
  if (schedulingPaused) return (await recheckWake()) ?? plainReport(harness.wake());
  // The cap has just lifted: work it held for hours may meet a model list that never came.
  if (!pendingModelsAwaited) {
    await awaitPendingModels();
    if (schedulingPaused) return (await recheckWake()) ?? plainReport(harness.wake());
  }
  harness.resume();
  const park = nextPark();
  let stopWaiting = () => {};
  const waiting = new Promise<ReportedWake>(resolve => {
    const listener = (report: ReportedWake) => {
      if (report.waitingOnUser) resolve(report);
    };
    reportListeners.add(listener);
    stopWaiting = () => reportListeners.delete(listener);
  });
  try {
    const first = recheckWake();
    const now = harness.wake();
    if (harnessParked(now)) return (await first) ?? plainReport(now);
    const outcome = await Promise.race([park.promise.then(wake => ({ wake })), waiting.then(report => ({ report }))]);
    if ("report" in outcome) return outcome.report;
    return (await recheckWake()) ?? plainReport(outcome.wake);
  } finally {
    park.cancel();
    stopWaiting();
  }
}

/**
 * The awake cap's pause (Rust `Agent::set_scheduling_paused`): `true` disarms the wake timer and makes `resume` refuse;
 * `false` arms it again from the Harness's wake (the resume that follows enables scheduling).
 */
export function setPaused(paused: boolean): void {
  schedulingPaused = paused;
  if (paused) pendingModelsAwaited = false;
  armWakeTimer(harness?.wake().at);
}

/**
 * The live tasks that cannot run because no registered definition takes their kind (plan 2a P21): `blocked` with
 * reason `missing_task` (pi-durable `Harness.inspect()`, `TaskInspection.state`, `dist/harness/types.d.ts`), and also
 * those `sleeping` or `waiting` with an unregistered kind, which `inspect()` shows as blocked only once they wake. A
 * `running` one finishes under its old definition, and a `completing` one needs none. A kind is unregistered for any
 * reason, an extension that is on but not loaded yet included: Rust adds the notice and lets `abortBlockedTasks` run
 * only while every extension that is on is loaded (`all_active_loaded`, agent.rs).
 */
async function missingTasks(): Promise<TaskId[]> {
  const { harness } = booted();
  const snapshot = bootRegistry!.snapshot();
  const { tasks } = await harness.inspect(BACKGROUND_CONTEXT);
  return tasks
    .filter(({ record, state }) =>
      state.kind === "blocked"
        ? state.reason === "missing_task"
        : state.kind !== "running" && state.kind !== "completing" && snapshot.task(record.kind) === undefined,
    )
    .map(t => t.record.id);
}

/** How many live tasks cannot run because their definition is missing (`missingTasks`). */
export async function blockedTasks(): Promise<number> {
  return (await missingTasks()).length;
}

/**
 * Aborts every task `blockedTasks` counts with upstream `Harness.abortTask()`, which settles a task no definition can
 * take as `orphaned` (once the work it owns has ended). Returns how many were marked or ended; one that ended meanwhile
 * is skipped.
 */
export async function abortBlockedTasks(): Promise<number> {
  const { harness } = booted();
  let n = 0;
  for (const id of await missingTasks()) {
    try {
      await harness.abortTask(id, BACKGROUND_CONTEXT);
      n++;
    } catch {
      // Gone already (`Task <id> does not exist`).
    }
  }
  return n;
}

/** Test-only: task `id`'s status, and its outcome's once terminal (`terminal:orphaned`); `gone` when not stored. */
export async function debugTaskStatus(id: string): Promise<string> {
  const record = await booted().harness.getTask(Number(id) as TaskId, BACKGROUND_CONTEXT);
  if (record === undefined) return "gone";
  const { state } = record;
  return state.status === "terminal" ? `terminal:${state.outcome.status}` : state.status;
}

/** Test-only: each installed extension's tool names, `{ "<name>": ["<tool>", …] }`, in install order. */
export function debugExtensions(): Record<string, string[]> {
  if (!bootRegistry) throw new Error("not booted");
  return Object.fromEntries(bootRegistry.snapshot().installed().map(e => [e.name, (e.tools ?? []).map(t => t.name)]));
}

/** Test-only: the awake cap's pause flag as this runtime holds it. */
export function debugSchedulingPaused(): boolean {
  return schedulingPaused;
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

/** `(role, text)` of each user-side entry (a surface's action and error turns included) and each answered assistant entry of conversation `conversationId` (default: the one shown). */
export async function transcript(conversationId?: string): Promise<TranscriptLine[]> {
  const conversation = await conversationFor(conversationId ?? undefined);
  const out: TranscriptLine[] = [];
  let cursor: Cursor | undefined;
  do {
    const page = await conversation.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      // A reminder's notice has no model content: the model never saw it, so it is not a line of the transcript.
      if (USER_SIDE.has(e.kind) && e.model !== undefined) {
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

/** Test-only: the text of every tool result in conversation `conversationId` (default: the one shown), oldest first. */
export async function debugToolResults(conversationId?: string): Promise<string[]> {
  const conversation = await conversationFor(conversationId ?? undefined);
  const out: string[] = [];
  let cursor: Cursor | undefined;
  do {
    const page = await conversation.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT);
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

/** Test-only: whether each tool result in the conversation shown is marked an error (`isError`), oldest first. */
export async function debugToolErrors(): Promise<boolean[]> {
  const conversation = await conversationFor();
  const out: boolean[] = [];
  let cursor: Cursor | undefined;
  do {
    const page = await conversation.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT);
    for (const e of page.items) {
      if (!ToolResultEntry.is(e)) continue;
      for (const m of e.model ?? []) {
        if (m.role === "toolResult") out.push(m.isError === true);
      }
    }
    cursor = page.next;
  } while (cursor);
  return out;
}

/** Test-only: the `details` of every tool result in the conversation shown, oldest first (`null` when absent). */
export async function debugToolDetails(): Promise<unknown[]> {
  const conversation = await conversationFor();
  const out: unknown[] = [];
  let cursor: Cursor | undefined;
  do {
    const page = await conversation.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT);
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

/**
 * Test-only: forks listed conversation `conversationId` (default: the one shown) at its newest entry, ownerless; the fork is
 * listed by `conversationCreated`. Returns its id.
 */
export async function debugFork(conversationId?: string): Promise<string> {
  const conversation = await conversationFor(conversationId ?? undefined);
  const page = await conversation.entries({ order: "descending" }, 1, undefined, BACKGROUND_CONTEXT);
  const at = page.items[0]?.id;
  if (at === undefined) throw new Error("invalid: nothing to fork");
  const fork = await conversation.fork(at, { ownership: { kind: "ownerless" } }, BACKGROUND_CONTEXT);
  return String(fork.id);
}

/**
 * Test-only: creates a conversation owned by a live task (a tool call parked on an approval, say), through a raw
 * `tx.createConversation()` as a tool creating a subagent would; `conversationCreated` leaves it out of the list.
 * Returns its id.
 */
export async function debugCreateTaskOwned(): Promise<string> {
  const { harness } = booted();
  const { tasks } = await harness.inspect(BACKGROUND_CONTEXT);
  const taskId = tasks[0]?.record.id;
  if (taskId === undefined) throw new Error("invalid: no live task");
  const record = await harness.commit(tx => tx.createConversation({ ownership: { kind: "task", taskId } }), BACKGROUND_CONTEXT);
  return String(record.id);
}

/**
 * Stop: aborts listed conversation `id`'s work (its run and the tool calls in it). Rust's `Agent::stop_turn` calls it
 * and discards this runtime when the turn has not ended within about 10 s (Phase 4b carry a), so the stop does not
 * rest on this runtime's cooperation. `NotFound: …` for a conversation that is not listed.
 */
export async function stopConversation(id: string): Promise<void> {
  stopCounts.set(id, (stopCounts.get(id) ?? 0) + 1);
  await (await conversationFor(id)).abort(BACKGROUND_CONTEXT);
}

/**
 * Stop, finished in a fresh runtime: aborts listed conversation `id`'s work, as `stopConversation` does. Rust calls it
 * while bringing up the runtime that replaces one a Stop discarded (`Agent::stop_turn`), before anything else calls
 * this runtime: the discarded child never aborted the work, so `Harness.open` recovered its run as pending, and without
 * this the first `resume` would run it again (another model request). Durable's own `Conversation.abort()` (pi-durable
 * 1.8.0 README "Abort and Subagents") commits the abort mark first, so the recovered run ends `aborted` without running.
 */
export async function abortAfterDiscard(id: string): Promise<void> {
  await (await conversationFor(id)).abort(BACKGROUND_CONTEXT);
}

/** Test-only: aborts the work of the conversation shown, as a user cancelling the turn. */
export async function debugAbort(): Promise<void> {
  await (await conversationFor()).abort(BACKGROUND_CONTEXT);
}

/**
 * Test-only: replaces the conversation list's rows with fresh ones for `ids` (rows lost, or written by an older build
 * that listed root). The conversations themselves stay.
 */
export async function debugSetConversationRows(ids: string[]): Promise<void> {
  const { harness } = booted();
  await harness.commit(async tx => {
    const doc = await tx.doc(ConversationsDoc);
    const now = Date.now();
    doc.items.splice(0, doc.items.length, ...ids.map(id => ({ id, title: DEFAULT_TITLE, createdMs: now, updatedMs: now, pinned: false })));
  }, BACKGROUND_CONTEXT);
}

/**
 * Counted for `restartCount` (a `task_interrupted` one), and forwarded to Rust (`diag_report`), which stores it in the report ring and recovers
 * storage on `storage_failed`. The error crosses as its message. Reports are fire-and-forget diagnostics that Durable
 * does not persist; one about a task may also add a failed-run notice (`reportRunFailure`, read from `pi.live`), and
 * one about a repeated fault of an installed extension's task an `ExtensionFaulted` notice (`reportExtensionFault`). A run
 * Durable ended itself is marked failed on its row (`failEndedRun`).
 */
function onReport(r: Report): void {
  if (r.kind === "task_interrupted") interruptedRestarts = Math.max(interruptedRestarts, r.restarts);
  const { error, ...info } = r;
  const report = { ...info, error: error instanceof Error ? `${error.name}: ${error.message}` : String(error) };
  hostCall("diag_report", { report }).catch(() => {});
  reportRunFailure(info).catch(() => {});
  reportExtensionFault(info).catch(() => {});
  failEndedRun(booted().harness, info).catch(() => {});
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
  await endRecovery();
  await unwatchConversations().catch(() => {});
  await stopSkills().catch(() => {});
  await stopTemplates().catch(() => {});
  await stopMcp().catch(() => {});
  const h = harness;
  harness = undefined;
  agentOptions = undefined;
  providerSet = undefined;
  bindModelWait(undefined);
  bootModels = undefined;
  setModelDescriber(undefined);
  feedWindow = undefined;
  bindHarness(undefined);
  onGatePark(undefined);
  armWakeTimer(undefined);
  armRecheck(false);
  // Rust releases every waiting host call as the runtime closes.
  waitingTasks = new Set();
  const tel = telemetry;
  telemetry = undefined;
  settings = undefined;
  try {
    // First: a script still running is aborted, which Durable leaves to replay in the next runtime (pi-durable README
    // "Code Mode": "Closing the sandbox while a script runs (for example when shutting down) is not an outcome").
    await closeCodemode().catch(() => {});
    if (h) await h.close(BACKGROUND_CONTEXT);
  } finally {
    // Drains the spans the close recorded, then closes their database.
    await closeProviders();
    if (tel) await tel.store.close().finally(() => tel.db.close());
  }
}

/** Standard base64 of `bytes`, 8 KiB at a time (as pi-durable's `toBase64`, which its package does not export). */
function base64Of(bytes: Uint8Array): string {
  const parts: string[] = [];
  for (let i = 0; i < bytes.length; i += 8192) parts.push(String.fromCharCode(...bytes.subarray(i, i + 8192)));
  return btoa(parts.join(""));
}

/** Where `debug_count` counts. */
const DEBUG_COUNT_PATH = "/workspace/debug-count.txt";

/**
 * Test-only (`BootConfig.debugTools`): `debug_image {path}` returns the VFS file at `path` as one image block, as it
 * is, as a screenshot tool would; the `fit-images` extension fits it. `debug_count {}` appends a line to
 * `/workspace/debug-count.txt` and returns the file's line count: a call with an effect, so a test can see how often
 * it ran (it is not replay-safe). Its `beforeTool` records the conversation of each codemode model call for the test
 * provider ([`debugTarget`]).
 */
const DebugTools = defineExtension({
  name: "debug-tools",
  tools: [
    defineTool({
      name: "debug_image",
      description: "Test-only: a file as an image block, unfitted.",
      parameters: obj({ path: str() }),
      execute: async (args, api, context) => {
        const env = api.env;
        if (!env) throw new Error("no environment");
        const bytes = await env.readBinaryFile(args.path, context);
        if (!bytes.ok) throw new Error(bytes.error.message);
        const mimeType = imageTypeOf(args.path) ?? "image/png";
        return { output: [{ type: "image", data: base64Of(bytes.value), mimeType }] };
      },
    }),
    defineTool({
      name: "debug_count",
      description: "Test-only: appends a line to /workspace/debug-count.txt and returns its line count.",
      parameters: obj({}),
      replay: "unsafe",
      execute: async (_args, api, context) => {
        const env = api.env;
        if (!env) throw new Error("no environment");
        const appended = await env.appendFile(DEBUG_COUNT_PATH, "counted\n", context);
        if (!appended.ok) throw new Error(appended.error.message);
        const text = await env.readTextFile(DEBUG_COUNT_PATH, context);
        if (!text.ok) throw new Error(text.error.message);
        const lines = text.value.split("\n").length - 1;
        return { output: [{ type: "text", text: String(lines) }] };
      },
    }),
  ],
  hooks: [
    // The test provider follows the conversation of the codemode model call it serves (`debugTarget`).
    hook(ToolTask, {
      beforeTool: (call, api) => {
        if (call.name.startsWith("pi.codemode.models.")) debugModelConversation = String(api.conversationId);
        return undefined;
      },
    }),
  ],
});

/** The test provider's id. */
const DEBUG_PROVIDER = "pidroid-test";
/** Its classifier and image APIs (its own names: pi-ai dispatches `classify`/`generateImages` on `model.api`). */
const DEBUG_CLASSIFIER_API = "pidroid-test-classify";
const DEBUG_IMAGE_API = "pidroid-test-images";
const NO_COST = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };

/** pi-ai `Usage` from the test provider's `{ input, output }` counts. */
function debugUsage(counts: unknown): Usage | undefined {
  if (typeof counts !== "object" || counts === null) return undefined;
  const { input, output } = counts as { input?: unknown; output?: unknown };
  if (typeof input !== "number" || typeof output !== "number") return undefined;
  return { input, output, cacheRead: 0, cacheWrite: 0, totalTokens: input + output, cost: { ...NO_COST, total: 0 } };
}

/**
 * The header and prefix each API sends its key in, as Rust's header presets (`secrets/presets.rs` `ApiPreset::slot`):
 * the test provider sends the conversation's placeholder where that provider's binding accepts it.
 */
const DEBUG_SLOTS: Readonly<Record<string, readonly [string, string]>> = Object.freeze({
  "anthropic-messages": ["x-api-key", ""],
  "google-generative-ai": ["x-goog-api-key", ""],
  "mistral-conversations": ["authorization", "Bearer "],
  "openai-completions": ["authorization", "Bearer "],
  "openai-responses": ["authorization", "Bearer "],
});

/** Test-only: the conversation of the latest `pi.codemode.models.*` call (`DebugTools`' `beforeTool`). */
let debugModelConversation: string | undefined;

/**
 * Where the test provider's next call goes (C19): the provider of the conversation that made it (its `pi.agent`, else
 * the stored default's), with that provider's base URL, key slot (its model's API) and placeholder.
 */
async function debugTarget(): Promise<{ baseUrl: string; header: string; prefix: string; placeholder: string | undefined; tag: string }> {
  const choice = debugModelConversation === undefined ? null : await conversationAgent(debugModelConversation).catch(() => null);
  const ref = choice ? { provider: choice.provider, modelId: choice.modelId } : agentOptions?.model;
  const model = ref ? bootModels?.getModel(ref.provider, ref.modelId) : undefined;
  if (!ref || !model) throw new Error("the test provider has no conversation provider to follow");
  const slot = DEBUG_SLOTS[model.api];
  if (!slot) throw new Error(`no key slot for ${model.api}`);
  return { baseUrl: model.baseUrl, header: slot[0], prefix: slot[1], placeholder: providerSet?.placeholder(ref.provider), tag: ref.provider };
}

/** POSTs `body` as JSON to [`debugTarget`]'s `path` with its placeholder in its slot; resolves with the JSON reply. */
async function debugProviderPost(path: string, body: unknown, signal: AbortSignal | undefined): Promise<Record<string, unknown>> {
  const t = await debugTarget();
  const res = await fetch(`${t.baseUrl.replace(/\/+$/u, "")}${path}`, {
    method: "POST",
    headers: { "content-type": "application/json", [PROVIDER_TAG]: t.tag, ...(t.placeholder === undefined ? {} : { [t.header]: `${t.prefix}${t.placeholder}` }) },
    body: JSON.stringify(body),
    ...(signal === undefined ? {} : { signal }),
  });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as Record<string, unknown>;
}

/**
 * Test-only (`BootConfig.debugTools`): a pi-ai provider built with `createProvider` (pi-ai 1.8.0 `dist/models.d.ts`
 * L222–263, as `typesafeProvider()` builds its classifier, `dist/providers/typesafe.js`) and registered with
 * `Models.setProvider`, as a built-in factory's provider is: one classifier model and one image model. It follows the
 * calling conversation's provider (spec C19, [`debugTarget`]): it POSTs to `<that provider's model base URL>/v1/
 * pidroid-test/{classify,images}` with that provider's placeholder in that provider's key slot, which its model route
 * in Rust egress reaches and its binding substitutes; with the call's signal. Its own auth resolves a fixed non-secret
 * marker (the key travels only in the request it builds). A classifier reply is `{ answers, usage? }`; an image reply
 * `{ images: [<base64 PNG>], usage? }`.
 */
function debugModelProvider(): Provider {
  const auth: ApiKeyAuth = {
    name: "PiDroid test provider",
    resolve: async ({ signal }) => {
      signal.throwIfAborted();
      return { auth: { apiKey: "follows-the-conversation" }, source: "debug" };
    },
  };
  // Never sent: each call goes to the conversation's provider.
  const baseUrl = "https://pidroid-test.invalid";
  const base = { provider: DEBUG_PROVIDER, baseUrl, cost: NO_COST };
  const classifier: ClassifierModel<string> = {
    ...base,
    type: "classifier",
    id: "test-classifier",
    name: "Test classifier",
    api: DEBUG_CLASSIFIER_API,
    input: ["text"],
    contextWindow: 4096,
  };
  const painter: ImageModel<string> = {
    ...base,
    type: "image",
    id: "test-image",
    name: "Test image model",
    api: DEBUG_IMAGE_API,
    input: ["text"],
    output: ["image"],
  };
  return createProvider({
    id: DEBUG_PROVIDER,
    name: "PiDroid test provider",
    baseUrl,
    auth: { apiKey: auth },
    models: [classifier, painter],
    classifiers: {
      [DEBUG_CLASSIFIER_API]: {
        classify: async (model, context, options): Promise<ClassifierResult> => {
          const reply = await debugProviderPost("/v1/pidroid-test/classify", context, options?.signal);
          const usage = debugUsage(reply.usage);
          return {
            api: model.api,
            provider: model.provider,
            model: model.id,
            answers: reply.answers as ClassifierResult["answers"],
            ...(usage === undefined ? {} : { usage }),
            stopReason: "stop",
            timestamp: Date.now(),
          };
        },
      },
    },
    images: {
      [DEBUG_IMAGE_API]: {
        generateImages: async (model, context, options): Promise<AssistantImages> => {
          const reply = await debugProviderPost("/v1/pidroid-test/images", context, options?.signal);
          const usage = debugUsage(reply.usage);
          const images = Array.isArray(reply.images) ? reply.images.filter((d): d is string => typeof d === "string") : [];
          return {
            api: model.api,
            provider: model.provider,
            model: model.id,
            output: images.map(data => ({ type: "image" as const, data, mimeType: "image/png" })),
            ...(usage === undefined ? {} : { usage }),
            stopReason: "stop",
            timestamp: Date.now(),
          };
        },
      },
    },
  });
}
